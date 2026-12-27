//! C14 · 本地人物候选的真实离线供给与规范候选集。
//!
//! 平台适配只吃方向已校正的显影工作图导出的 SDR 代理，只交付低分辨率单实例
//! 覆盖。Vision 对象不进文档、不进 IPC；候选集与 BR03 的代次仲裁共用一个
//! 在途位，真正的确认覆盖由 [`crate::archive`] 有版本保存。

#[cfg(target_os = "macos")]
use std::ffi::c_char;
use std::ffi::{c_uint, c_void};
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AUTO_REGION_RULE_VERSION, AnalysisRequestKey, AutoSelectKind,
    CoverageMap, CoverageRect, ImagingSnapshot, LocalRegion, PERSON_COVERAGE_RESULT_TYPE,
    PERSON_MAPPING_VERSION, PERSON_MASK_SCHEMA_VERSION, PersonMaskBinding, PersonMaskRef,
    RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, RegionGeometry,
    RenderPlan, RenderTarget,
};
use lumicraft_io::AlphaHandling;
use serde::{Deserialize, Serialize};

use crate::analysis::{self, AnalysisDecision, AnalysisTicket as SlotTicket};
use crate::archive::{StoredPersonMask, StoredRangeObject};
use crate::budget::{BudgetKind, BudgetLease};
use crate::manual_mask_range::RangeConfirmWire;
use crate::{EditorService, ServiceError, TaskClass, TaskPriority, lock};

/// V3-14 · 逐人候选上限（有界，不随照片人数无限增长）；脸↔人归属与逐人分区在此上限内工作。
const MAX_CANDIDATES: u32 = 8;
const MAX_PROXY_EDGE: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
struct VisionCandidate {
    instance: c_uint,
    width: c_uint,
    height: c_uint,
    x0: c_uint,
    y0: c_uint,
    x1: c_uint,
    y1: c_uint,
    coverage: f32,
}

#[allow(unsafe_code)]
type MaskCallback = unsafe extern "C" fn(c_uint, c_uint, c_uint, *const f32, *mut c_void);

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[link(name = "lc_vision_bridge", kind = "static")]
unsafe extern "C" {
    fn lc_vision_capabilities(version_out: *mut c_char, cap: usize, revision: *mut c_uint) -> i32;
    fn lc_vision_segment(
        rgba: *const u8,
        width: c_uint,
        height: c_uint,
        max_candidates: c_uint,
        callback: MaskCallback,
        ctx: *mut c_void,
        out: *mut VisionCandidate,
        out_count: *mut c_uint,
    ) -> i32;
}

#[derive(Debug, Clone)]
pub(crate) struct PersonCandidate {
    pub(crate) instance: u32,
    pub(crate) coverage: CoverageMap,
    pub(crate) rect: CoverageRect,
    pub(crate) fraction: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct CandidateSet {
    pub(crate) ticket: SlotTicket,
    pub(crate) key: AnalysisRequestKey,
    pub(crate) candidates: Vec<PersonCandidate>,
    /// 候选样点与代理的租约随最后一位持有者归还。
    pub(crate) _leases: Vec<Arc<BudgetLease>>,
}

#[derive(Debug, Default)]
pub(crate) struct PersonSlot {
    pub(crate) candidates: Option<CandidateSet>,
}

/// 一个供 UI 点选的候选；`handle` 只在本代候选集内有效，不进存档。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonCandidateWire {
    pub handle: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub coverage: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonDetectionWire {
    pub candidates: Vec<PersonCandidateWire>,
    pub provider: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonConfirmWire {
    pub object_id: String,
    pub region_id: u32,
    pub revision: u64,
}

/// 供应者只接收有界代理；平台状态用可区分的稳定码表达，不把失败变成空蒙版。
pub trait PersonProvider: Send + Sync + Debug {
    #[allow(dead_code)]
    fn version(&self) -> String;
    /// 从代理提取人物覆盖；首版只接受零个或一个实例。
    ///
    /// # Errors
    ///
    /// 平台不可用、失败、未检出、多实例或蒙版不可用。
    fn segment(
        &self,
        proxy: &ProxyImage,
        max_candidates: u32,
    ) -> Result<Vec<RawCandidate>, ServiceError>;
}

#[derive(Debug, Clone)]
pub struct ProxyImage {
    pub width: u32,
    pub height: u32,
    /// 紧凑 RGBA8，左上原点。
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct RawCandidate {
    pub instance: u32,
    pub width: u32,
    pub height: u32,
    pub rect: CoverageRect,
    pub samples: Vec<f32>,
    pub fraction: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct VisionProvider;

/// 给桌面壳显示功能状态的只读探针；不打开图像、不分配候选。
#[must_use]
pub fn capabilities() -> (bool, String, u32) {
    let provider = VisionProvider::version();
    (VisionProvider::available(), provider, 1)
}

impl VisionProvider {
    #[cfg_attr(
        not(target_os = "macos"),
        allow(unused_mut, unused_assignments, unused_variables)
    )]
    #[must_use]
    pub(crate) fn version() -> String {
        let mut buffer = [0u8; 256];
        let mut revision = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = lc_vision_capabilities(
                    buffer.as_mut_ptr().cast::<c_char>(),
                    buffer.len(),
                    std::ptr::from_mut(&mut revision),
                );
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let text = b"vision.unsupported-platform\0";
            buffer[..text.len()].copy_from_slice(text);
        }
        let end = buffer
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(buffer.len());
        let base = String::from_utf8_lossy(&buffer[..end]).into_owned();
        if base.is_empty() {
            "vision.unknown".to_string()
        } else {
            format!("{base}.revision{revision}")
        }
    }

    /// 可用性只做最小探针，不在导入时强加载旧系统缺失的类。
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut, unused_variables))]
    #[must_use]
    pub(crate) fn available() -> bool {
        let mut revision = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                lc_vision_capabilities(std::ptr::null_mut(), 0, std::ptr::from_mut(&mut revision))
                    == 0
                    && revision == 1
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = revision;
            false
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn collect_mask(
    instance: c_uint,
    width: c_uint,
    height: c_uint,
    samples: *const f32,
    ctx: *mut c_void,
) {
    if samples.is_null() || ctx.is_null() {
        return;
    }
    let ctx = unsafe { &mut *(ctx.cast::<Vec<RawCandidate>>()) };
    let count = (width as usize).saturating_mul(height as usize);
    let borrowed = unsafe { std::slice::from_raw_parts(samples, count) };
    ctx.push(RawCandidate {
        instance,
        width,
        height,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: width,
            y1: height,
        },
        samples: borrowed.to_vec(),
        fraction: 0.0,
    });
}

impl PersonProvider for VisionProvider {
    fn version(&self) -> String {
        Self::version()
    }

    #[cfg_attr(
        not(target_os = "macos"),
        allow(unused_mut, unused_variables, unreachable_code)
    )]
    fn segment(
        &self,
        proxy: &ProxyImage,
        max_candidates: u32,
    ) -> Result<Vec<RawCandidate>, ServiceError> {
        if !Self::available() {
            return Err(ServiceError::Fault("person.provider_unavailable"));
        }
        let mut declared = vec![
            VisionCandidate {
                instance: 0,
                width: 0,
                height: 0,
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
                coverage: 0.0,
            };
            max_candidates as usize
        ];
        let mut masks: Vec<RawCandidate> = Vec::with_capacity(max_candidates as usize);
        let mut count = 0u32;
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            let code = unsafe {
                lc_vision_segment(
                    proxy.rgba.as_ptr(),
                    proxy.width,
                    proxy.height,
                    max_candidates,
                    collect_mask,
                    std::ptr::from_mut(&mut masks).cast::<c_void>(),
                    declared.as_mut_ptr(),
                    std::ptr::from_mut(&mut count),
                )
            };
            match code {
                0 => {}
                1 => return Err(ServiceError::Fault("person.provider_unavailable")),
                2 => return Err(ServiceError::Fault("person.no_person")),
                4 => return Err(ServiceError::Fault("person.multiple_people")),
                5 => return Err(ServiceError::Fault("person.invalid_mask")),
                _ => return Err(ServiceError::Fault("person.provider_failed")),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = &mut declared;
            let _ = count;
            return Err(ServiceError::Fault("person.provider_unavailable"));
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut result = Vec::with_capacity(count as usize);
        for meta in declared.iter().take(count as usize) {
            let Some(mask) = masks
                .iter()
                .find(|candidate| candidate.instance == meta.instance)
                .cloned()
            else {
                return Err(ServiceError::Fault("person.mask_missing"));
            };
            if mask.width != meta.width || mask.height != meta.height {
                return Err(ServiceError::Fault("person.mask_shape"));
            }
            result.push(RawCandidate {
                instance: meta.instance,
                width: meta.width,
                height: meta.height,
                rect: CoverageRect {
                    x0: meta.x0,
                    y0: meta.y0,
                    x1: meta.x1,
                    y1: meta.y1,
                },
                samples: mask.samples,
                fraction: meta.coverage,
            });
        }
        Ok(result)
    }
}

fn synthetic_provider(service: &EditorService) -> Option<Arc<dyn PersonProvider>> {
    service
        .person_provider
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(Arc::clone))
}

fn provider_version(service: &EditorService) -> String {
    synthetic_provider(service).map_or_else(VisionProvider::version, |provider| provider.version())
}

pub(crate) fn segment(
    service: &EditorService,
    proxy: &ProxyImage,
) -> Result<Vec<RawCandidate>, ServiceError> {
    match synthetic_provider(service) {
        Some(provider) => provider.segment(proxy, MAX_CANDIDATES),
        None => VisionProvider.segment(proxy, MAX_CANDIDATES),
    }
}

/// 与 BR03 同一前缀身份，只把结果类型换成人物覆盖；下游参数不进键。
fn person_request_key(
    service: &EditorService,
    expected_activation: Option<u64>,
) -> Result<(AnalysisRequestKey, AnalysisDecision, Arc<crate::Session>), ServiceError> {
    let version = provider_version(service);
    let mut state = lock(&service.state)?;
    if expected_activation.is_some_and(|expected| expected != state.activation_id) {
        return Err(ServiceError::Stale("activation"));
    }
    let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
    let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
    let snapshot = lumicraft_io::snapshot_with_document(
        &session.source,
        ledger.confirmed(),
        ledger.revision(),
    );
    // 分析只绑定实际显影前缀：不能要求先有有效人物区、LUT 或外部附件才能重新选人。
    let upstream = snapshot.upstream_only();
    upstream.validate_params()?;
    let mut key = analysis::canonical_request(
        upstream.source.as_hex(),
        &upstream.develop_key(),
        session.source.effective_size,
        &version,
    );
    key.result_type = PERSON_COVERAGE_RESULT_TYPE.to_string();
    let activation = state.activation_id;
    let decision = state.analysis.request(key.clone(), activation);
    Ok((key, decision, session))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "代理尺寸与源窗口都已按边界钳制，整数换算在范围内"
)]
pub(crate) fn proxy_extent((sw, sh): (u32, u32)) -> (u32, u32) {
    let long = sw.max(sh).max(1);
    let scale = if long <= MAX_PROXY_EDGE {
        1.0f64
    } else {
        f64::from(MAX_PROXY_EDGE) / f64::from(long)
    };
    let width = ((f64::from(sw) * scale).round() as u32).clamp(1, MAX_PROXY_EDGE);
    let height = ((f64::from(sh) * scale).round() as u32).clamp(1, MAX_PROXY_EDGE);
    (width, height)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "代理尺寸与源窗口都已按边界钳制，整数换算在范围内"
)]
pub(crate) fn downscale(source: &lumicraft_io::Srgb8) -> ProxyImage {
    let (sw, sh) = (source.width, source.height);
    let (width, height) = proxy_extent((sw, sh));
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    for y in 0..height {
        let y0 = ((u64::from(y) * u64::from(sh)) / u64::from(height)) as u32;
        let y1 = (((u64::from(y) + 1) * u64::from(sh)) / u64::from(height)).max(u64::from(y0) + 1)
            as u32;
        for x in 0..width {
            let x0 = ((u64::from(x) * u64::from(sw)) / u64::from(width)) as u32;
            let x1 = (((u64::from(x) + 1) * u64::from(sw)) / u64::from(width))
                .max(u64::from(x0) + 1) as u32;
            let mut sums = [0u64; 4];
            for row in y0..y1 {
                let base = (row as usize) * (sw as usize) * 4;
                for col in x0..x1 {
                    let at = base + (col as usize) * 4;
                    for (channel, sum) in sums.iter_mut().enumerate() {
                        *sum += u64::from(source.rgba[at + channel]);
                    }
                }
            }
            let pixels = u64::from(x1 - x0) * u64::from(y1 - y0);
            let out = (y as usize) * (width as usize) * 4 + (x as usize) * 4;
            for (channel, sum) in sums.iter().enumerate() {
                rgba[out + channel] = u8::try_from(sum / pixels).unwrap_or(u8::MAX);
            }
        }
    }
    ProxyImage {
        width,
        height,
        rgba,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "代理矩形先按源尺寸钳制，投射后仍在 u32 范围内"
)]
pub(crate) fn map_rect(rect: CoverageRect, proxy: (u32, u32), source: (u32, u32)) -> CoverageRect {
    let (pw, ph) = proxy;
    let (sw, sh) = source;
    CoverageRect {
        x0: (u64::from(rect.x0) * u64::from(sw) / u64::from(pw)) as u32,
        y0: (u64::from(rect.y0) * u64::from(sh) / u64::from(ph)) as u32,
        x1: (((u64::from(rect.x1) * u64::from(sw) + u64::from(pw) - 1) / u64::from(pw)) as u32)
            .min(sw),
        y1: (((u64::from(rect.y1) * u64::from(sh) + u64::from(ph) - 1) / u64::from(ph)) as u32)
            .min(sh),
    }
}

/// 一次确切修订上的确认附件与其驻留租约；随预览票或出片票一起持有。
#[derive(Debug, Clone)]
pub struct PersonAttachment {
    pub(crate) binding: PersonMaskBinding,
    /// 只用于持有租约直到最后一张票退出，不参与比较。
    #[allow(dead_code)]
    pub(crate) lease: Arc<BudgetLease>,
}

impl PartialEq for PersonAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}

/// 从确切快照解析人物覆盖。期望绑定由快照独立推导，附件不能自证；
/// 没有人物区时返回 `None`，有引用却无法核验时 fail closed。
///
/// # Errors
///
/// 档库不可用、对象缺失／损坏、版本或前缀不匹配、预算不足。
pub(crate) fn resolve_person_attachment(
    service: &EditorService,
    snapshot: &ImagingSnapshot,
) -> Result<Option<PersonAttachment>, ServiceError> {
    let mut object_ids =
        snapshot
            .local_regions
            .iter()
            .filter_map(|region| match &region.geometry {
                RegionGeometry::Person { object_id, .. } if region.enabled => {
                    Some(object_id.clone())
                }
                _ => None,
            });
    let Some(object_id) = object_ids.next() else {
        return Ok(None);
    };
    if object_ids.next().is_some() {
        return Err(ServiceError::Fault("person.multiple_regions"));
    }
    resolve_person_attachment_by_id(service, snapshot, &object_id).map(Some)
}

/// V3-14/2.6：按指定人物对象 ID 解析其规范覆盖附件，供逐人部位（皮肤等）使用。
///
/// 与单人入口共用身份/版本/绑定校验，但不再要求文档里只有一个人物区；
/// 调用方须保证 `object_id` 来自当前快照的启用人物区。
///
/// # Errors
/// 档库不可用、对象缺失或源身份/版本/绑定不符。
pub(crate) fn resolve_person_attachment_by_id(
    service: &EditorService,
    snapshot: &ImagingSnapshot,
    object_id: &str,
) -> Result<PersonAttachment, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let stored = archive
        .load_person_mask(object_id)?
        .ok_or(ServiceError::Fault("person.mask_missing"))?;
    if stored.reference.schema != PERSON_MASK_SCHEMA_VERSION
        || stored.reference.mapping_version != PERSON_MAPPING_VERSION
        || stored.reference.source_hex != snapshot.source.as_hex()
        || stored.reference.develop_key != snapshot.develop_key()
    {
        return Err(ServiceError::Fault("person.mask_binding"));
    }
    let expected = AnalysisRequestKey {
        source_hex: snapshot.source.as_hex().to_string(),
        develop_key: snapshot.develop_key(),
        source_size: stored.reference.source_size,
        result_type: PERSON_COVERAGE_RESULT_TYPE.to_string(),
        provider_version: stored.reference.provider_version.clone(),
        spec_version: ANALYSIS_SPEC_VERSION,
    };
    let binding = stored
        .binding(&expected)
        .map_err(|_| ServiceError::Fault("person.mask_mismatch"))?;
    let lease = Arc::new(archive.person_binding_lease(&stored, &service.budget)?);
    Ok(PersonAttachment { binding, lease })
}

/// 所有正式目标共用的一条配方编译窄入口：只在确切附件存在时装配人物，
/// 并装配固定范围对象绑定（V3-11）。出片与预览必须用同一组范围绑定编身份。
///
/// # Errors
///
/// 目标几何、外部绑定、LUT、人物附件或固定范围对象与快照不符。
#[allow(clippy::too_many_arguments, reason = "正式计划必须一次冻结全部依赖")]
pub(crate) fn compile_plan_with_deps(
    snapshot: &ImagingSnapshot,
    target: RenderTarget,
    inputs: &[Arc<lumicraft_core::BoundInput>],
    lut: Option<&[lumicraft_core::VerifiedLut]>,
    person: Option<&PersonAttachment>,
    skin: Option<&lumicraft_core::SkinBinding>,
    warp: Option<&lumicraft_core::WarpBinding>,
    makeup: Option<&lumicraft_core::MakeupBinding>,
    autos: Option<&crate::auto_mask::AutoAttachment>,
    composition: Option<&crate::compositing::CompositionBinding>,
    lens: Option<&lumicraft_core::LensOps>,
    ranges: &[lumicraft_core::RangeBinding],
    portrait_doc: Option<&lumicraft_core::EditDocument>,
) -> Result<RenderPlan, ServiceError> {
    // V3-15：逐人精修绑定从冻结文档 + 冻结范围纯构造，出片与重开续跑共用同一解释。
    let portrait = portrait_doc
        .map(|doc| lumicraft_core::binding_from_document_ranges(doc, ranges))
        .transpose()
        .map_err(|_| ServiceError::Fault("portrait.range_missing"))?
        .flatten();
    let autos_slice = autos.map_or(&[][..], |attachment| attachment.bindings.as_slice());
    if portrait.is_some() {
        Ok(RenderPlan::compile_with_portrait(
            snapshot,
            target,
            inputs,
            person.map(|attachment| &attachment.binding),
            lut,
            skin,
            warp,
            makeup,
            portrait.as_ref(),
            autos_slice,
            composition,
            lens,
            ranges,
        )?)
    } else {
        Ok(RenderPlan::compile_with_ranges(
            snapshot,
            target,
            inputs,
            person.map(|attachment| &attachment.binding),
            lut,
            skin,
            warp,
            makeup,
            autos_slice,
            composition,
            lens,
            ranges,
        )?)
    }
}

fn candidate_wire(set: &CandidateSet) -> Vec<PersonCandidateWire> {
    set.candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| PersonCandidateWire {
            handle: format!("person-{}", index + 1),
            x0: candidate.rect.x0,
            y0: candidate.rect.y0,
            x1: candidate.rect.x1,
            y1: candidate.rect.y1,
            coverage: candidate.fraction,
        })
        .collect()
}

impl EditorService {
    /// C14：按需检测当前照片的独立人物候选。浏览候选不提交编辑、不进存档；
    /// 同键就绪复用，同键在途只回报同一张票，异键直接忙。
    ///
    /// # Errors
    ///
    /// 无会话、供应者不可用、预算不足、系统不支持或代次失效。
    pub fn request_person_candidates(&self) -> Result<PersonDetectionWire, ServiceError> {
        self.request_person_candidates_at(None)
    }

    /// Request against the user's original activation, even when a worker starts later.
    ///
    /// # Errors
    /// The activation changed or preparation/detection failed (as for `request_person_candidates`).
    pub fn request_person_candidates_at(
        &self,
        activation: Option<u64>,
    ) -> Result<PersonDetectionWire, ServiceError> {
        let (key, decision, session) = person_request_key(self, activation)?;
        let ticket = match decision {
            AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.person_slot)?;
                let set = slot
                    .candidates
                    .as_ref()
                    .filter(|set| set.ticket == ticket)
                    .ok_or(ServiceError::Stale("person.candidates"))?;
                return Ok(PersonDetectionWire {
                    candidates: candidate_wire(set),
                    provider: key.provider_version.clone(),
                    key: key.identity(),
                });
            }
            AnalysisDecision::BusyTicket(_) | AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("person.analysis"));
            }
            AnalysisDecision::Start(ticket) => ticket,
        };
        // C32：分析类工作位准入。同键复用与唯一在途位已由 AnalysisState 仲裁；这里
        // 额外把它纳入三类共享协调，使分析不阻塞交互浏览/编辑/出片，且分析工作有界。
        // demand 不预留字节：人物代理与蒙版的分配前计费沿用 C14/C31 既有路径。
        let admit_key = format!("person:{}", key.identity());
        let permit = match self.admit_task(
            TaskClass::Analysis,
            admit_key,
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        ) {
            Ok(permit) => permit,
            Err(error) => {
                // 准入失败必须回滚已登记的在途票，否则同键后续请求永远 Busy。
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(error.stable_code()));
                return Err(error);
            }
        };
        let start = self.observe_log().start_work();
        let prepared = self.prepare_person_work(&session, &ticket, permit.id().get());
        let outcome = match prepared {
            Ok((set, leases)) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    if accepted {
                        let mut slot = lock(&self.person_slot)?;
                        slot.candidates = Some(CandidateSet {
                            ticket: ticket.clone(),
                            key: key.clone(),
                            candidates: set,
                            _leases: leases,
                        });
                    }
                    accepted
                };
                if accepted {
                    Ok(())
                } else {
                    Err(ServiceError::Stale("person.generation"))
                }
            }
            Err(error) => {
                let mut state = lock(&self.state)?;
                let _ = state.analysis.finish(&ticket, Err(error.stable_code()));
                Err(error)
            }
        };
        outcome?;
        self.observe_log().finish_work("person.completed", start, || serde_json::json!({
            "sourceId": session.source.log_label(), "taskId": permit.id().get(), "key": key.identity(),
        }));
        Ok(PersonDetectionWire {
            candidates: candidate_wire(
                &lock(&self.person_slot)?
                    .candidates
                    .as_ref()
                    .ok_or(ServiceError::Stale("person.candidates"))?
                    .clone(),
            ),
            provider: key.provider_version.clone(),
            key: key.identity(),
        })
    }

    fn prepare_person_work(
        &self,
        session: &Arc<crate::Session>,
        ticket: &SlotTicket,
        task_id: u64,
    ) -> Result<(Vec<PersonCandidate>, Vec<Arc<BudgetLease>>), ServiceError> {
        let work_trace = self.observe_log();
        let proxy_start = work_trace.start_work();
        let snapshot = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            )
        };
        // 上游身份只含源解释与实际显影语义；不编下游蒙版或 LUT，避免「先有有效
        // 人物区才能重新选人」的循环。
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != ticket.key.develop_key {
            return Err(ServiceError::Stale("person.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != ticket.key.source_size {
            return Err(ServiceError::Stale("person.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(&working.image, AlphaHandling::FlattenOnLinearWhite);
        let proxy = downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("person_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let identity =
            || serde_json::json!({"sourceId": session.source.log_label(), "taskId": task_id});
        work_trace.finish_work("person.proxy", proxy_start, identity);
        let provider_start = work_trace.start_work();
        let raw = segment(self, &proxy)?;
        work_trace.finish_work("person.provider", provider_start, identity);
        if raw.is_empty() {
            drop(proxy_lease);
            return Err(ServiceError::Fault("person.no_person"));
        }
        // V3-14 · 2.5：逐实例保留候选，多实例不再整体拒绝。旧调用（肤质/美妆）
        // 仍按 handle 确认其中一人，不改其单人语义；脸归属与逐人分区另在后续接。
        let mut leases = vec![proxy_lease];
        let mut candidates = Vec::with_capacity(raw.len());
        for candidate in raw {
            // Vision 的实例蒙版栅格可以比代理小；回投必须用蒙版自身尺寸作源网格，
            // 否则确认覆盖会被压到左上象限，人脸落在有效区外。
            let rect = map_rect(candidate.rect, (candidate.width, candidate.height), size);
            if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
                continue;
            }
            let bytes = u64::from(candidate.width)
                .checked_mul(u64::from(candidate.height))
                .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64))
                .ok_or(ServiceError::Budget("person_mask_overflow"))?;
            let lease = Arc::new(self.budget.try_acquire(BudgetKind::External, bytes)?);
            let coverage = CoverageMap::new(
                ticket.key.clone(),
                candidate.width,
                candidate.height,
                rect,
                candidate.samples.into(),
            )
            .map_err(|_| ServiceError::Fault("person.invalid_mask"))?;
            candidates.push(PersonCandidate {
                instance: candidate.instance,
                coverage,
                rect,
                fraction: candidate.fraction,
            });
            leases.push(lease);
        }
        if candidates.is_empty() {
            drop(leases);
            return Err(ServiceError::Fault("person.invalid_mask"));
        }
        Ok((candidates, leases))
    }

    /// 用户明确选人后，把规范覆盖与方案引用在同一事务提交；提交失败不改内存头。
    ///
    /// V3-14/2.6：把某个前景实例候选写成独立 `auto_person` 范围对象。
    ///
    /// 与旧 `confirm_person`（单人区、替换语义）不同，这里只写不可变范围对象，不碰
    /// `local_regions`——多人各建一张命名蒙版时分别调用，稳定标识是写出的 `object_id`。
    /// 候选 `handle` 只在本代有效，重开后需重新归属确认。
    ///
    /// # Errors
    /// handle 非法、候选代次失效、无会话/档库或写失败。
    pub fn confirm_person_range(&self, handle: &str) -> Result<RangeConfirmWire, ServiceError> {
        self.confirm_person_range_seen(handle, None)
    }

    /// Confirm the person from the exact displayed candidate set.
    ///
    /// # Errors
    /// The candidate is stale or cannot be saved.
    pub fn confirm_person_range_seen(
        &self,
        handle: &str,
        seen: Option<&str>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        let index = handle
            .strip_prefix("person-")
            .and_then(|text| text.parse::<usize>().ok())
            .ok_or(ServiceError::Fault("person.handle"))?
            .checked_sub(1)
            .ok_or(ServiceError::Fault("person.handle"))?;
        let (candidate, key, develop_prefix) = {
            let state = lock(&self.state)?;
            let set = lock(&self.person_slot)?;
            let set = set
                .candidates
                .as_ref()
                .filter(|set| {
                    set.ticket.generation == state.analysis.generation
                        && set.ticket.activation == state.activation_id
                        && seen.is_none_or(|seen| seen == set.key.identity())
                })
                .ok_or(ServiceError::Stale("person.candidates"))?;
            let candidate = set
                .candidates
                .get(index)
                .ok_or(ServiceError::Stale("person.candidate"))?
                .clone();
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                state
                    .ledger
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .confirmed(),
                state
                    .ledger
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .revision(),
            );
            (candidate, set.key.clone(), snapshot.develop_key())
        };
        let coverage = &candidate.coverage;
        let source_size = key.source_size;
        let rect = coverage.rect();
        if rect.x1 > source_size.0 || rect.y1 > source_size.1 {
            return Err(ServiceError::Fault("person_range.outside_source"));
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "auto-person-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let mut reference = RangeObjectRef {
            object_id,
            kind: RangeKind::Auto(AutoSelectKind::Person),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: key.source_hex.clone(),
            source_size,
            rect,
            width: coverage.width(),
            height: coverage.height(),
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let built = lumicraft_core::build_range_coverage(
            &reference,
            coverage.width(),
            coverage.height(),
            coverage.samples().into(),
        )
        .map_err(|_| ServiceError::Fault("person_range.coverage"))?;
        reference.content_id = built.content_id().to_string();
        let stored = StoredRangeObject {
            reference: reference.clone(),
            samples: coverage.samples().into(),
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("person_range.persist"))?;
        Ok(RangeConfirmWire {
            object_id: reference.object_id,
            develop_prefix,
            content_id: reference.content_id,
        })
    }

    /// # Errors
    ///
    /// 候选代次失效、方案并发更新、档库条件写失败或参数不合法。
    #[allow(
        clippy::too_many_lines,
        reason = "确认临界区按读取、事务提交、发布三段展开，不拆散原子顺序"
    )]
    pub fn confirm_person(
        &self,
        handle: &str,
        exposure_ev: f32,
    ) -> Result<PersonConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};

        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let index = handle
            .strip_prefix("person-")
            .and_then(|text| text.parse::<usize>().ok())
            .ok_or(ServiceError::Fault("person.handle"))?
            .checked_sub(1)
            .ok_or(ServiceError::Fault("person.handle"))?;

        // 首次保存后会话里的方案 ID 可能仍为空；按存档当前指针补齐，不能用空串
        // 当成 LEGACY 方案去条件写，否则第二次确认会被正确判为陈旧。
        let variant_id = self
            .variant_info()
            .map(|variant| variant.variant_id)
            .unwrap_or_default();
        let (candidate, key, ticket, binding, revision, document, versions, archive, expected) = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let set = lock(&self.person_slot)?;
            let set = set
                .candidates
                .as_ref()
                .filter(|set| set.ticket.generation == state.analysis.generation)
                .ok_or(ServiceError::Stale("person.candidates"))?;
            if set.ticket.activation != state.activation_id
                || set.key.identity()
                    != state
                        .analysis
                        .key
                        .as_ref()
                        .map_or_else(String::new, lumicraft_core::AnalysisRequestKey::identity)
            {
                return Err(ServiceError::Stale("person.generation"));
            }
            let candidate = set
                .candidates
                .get(index)
                .ok_or(ServiceError::Stale("person.candidate"))?
                .clone();
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let key = set.key.clone();
            let ticket = set.ticket.clone();
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let archived = archive
                .variant_revision_token(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                )
                .map_err(ServiceError::from)?;
            let expected = archived.map(|_| ledger.revision());
            (
                candidate,
                key,
                ticket,
                binding,
                ledger.revision(),
                ledger.confirmed().clone(),
                snapshot.versions.clone(),
                archive,
                expected,
            )
        };
        let _ = ticket;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let serial = OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let object_id = format!("pm-{nanos:016x}-{serial:x}-{}", candidate.instance);
        let mut document = document;
        let previous = document
            .local_regions
            .iter()
            .find(|region| matches!(region.geometry, RegionGeometry::Person { .. }))
            .cloned();
        let region_id = document
            .local_regions
            .iter()
            .map(|region| region.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(ServiceError::Document(
                lumicraft_core::DocumentError::LocalRegionId,
            ))?;
        document
            .local_regions
            .retain(|region| !matches!(region.geometry, RegionGeometry::Person { .. }));
        let mut params = previous.map(|region| region.params).unwrap_or_default();
        if exposure_ev != 0.0 {
            let template = LocalRegion::linear(
                0,
                lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
                lumicraft_core::GradientEnd { x: 1.0, y: 0.0 },
                exposure_ev,
            );
            params = template.params;
        }
        document.local_regions.push(LocalRegion {
            id: region_id,
            enabled: true,
            geometry: RegionGeometry::Person {
                object_id: object_id.clone(),
                strokes: Vec::new(),
            },
            params,
        });
        document.schema = document.effective_schema();
        let versions = versions.for_document(&document);
        let reference = PersonMaskRef {
            object_id: object_id.clone(),
            schema: PERSON_MASK_SCHEMA_VERSION,
            source_hex: key.source_hex.clone(),
            develop_key: key.develop_key.clone(),
            source_size: key.source_size,
            rect: candidate.rect,
            width: candidate.coverage.width(),
            height: candidate.coverage.height(),
            content_id: candidate.coverage.content_id().to_string(),
            mapping_version: PERSON_MAPPING_VERSION,
            provider_version: key.provider_version.clone(),
            os_version: VisionProvider::version(),
        };
        let stored = StoredPersonMask::new(reference, &candidate.coverage);
        let saved = archive
            .save_person_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &document,
                &versions,
                &stored,
            )
            .map_err(ServiceError::from)?;
        {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            ledger.publish_exact(document, saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            self.analysis_invalidate_locked(&mut state);
        }
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot);
        lock(&self.person_slot)?.candidates = None;
        self.sync_preview_generations();
        Ok(PersonConfirmWire {
            object_id,
            region_id,
            revision: saved.revision,
        })
    }

    /// V3-14 · 供脸↔人归属读取当前代次的人物覆盖（按候选序号）。
    /// 只暴露只读覆盖引用，不改槽、不进存档；代次/激活失效时返回空集避免误归属。
    pub(crate) fn current_person_coverages(&self, seen: Option<&str>) -> Vec<Arc<CoverageMap>> {
        let Ok(state) = lock(&self.state) else {
            return Vec::new();
        };
        let Ok(slot) = lock(&self.person_slot) else {
            return Vec::new();
        };
        let Some(set) = slot.candidates.as_ref() else {
            return Vec::new();
        };
        if set.ticket.activation != state.activation_id
            || set.ticket.generation != state.analysis.generation
            || seen.is_some_and(|key| key != set.key.identity())
        {
            return Vec::new();
        }
        set.candidates
            .iter()
            .map(|candidate| Arc::new(candidate.coverage.clone()))
            .collect()
    }

    /// 供定向测试注入合成供应者；产品构建没有安装者。
    #[doc(hidden)]
    pub fn install_person_provider_for_test(
        &self,
        provider: Arc<dyn PersonProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.person_provider)? = Some(provider);
        Ok(())
    }
}
