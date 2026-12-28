//! C18 · 主体／天空候选的离线供给、权威确认与正式附件解析。
//!
//! 候选只活在代次槽里，不写文档；确认与切换、手势、普通保存共用同一权威段。
//! Core 只收规范覆盖与引用，不认识平台张量、实例序号或模型版本。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "预览网格固定 64×64，源尺寸与 BLOB 长度在读取前已限量核对"
)]

#[cfg(target_os = "macos")]
use std::ffi::c_char;
use std::ffi::{c_uint, c_void};
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AnalysisRequestKey, AutoMaskBinding, AutoMaskRef, AutoRegionKind,
    AutoSelectKind, AutoStroke, CoverageMap, CoverageRect, LocalRegion, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, RegionGeometry, RenderPlan,
    RenderTarget, background_weight,
};
use serde::{Deserialize, Serialize};

use crate::analysis::{self, AnalysisDecision, AnalysisTicket as SlotTicket};
use crate::archive::StoredAutoMask;
use crate::archive::StoredRangeObject;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::manual_mask_range::RangeConfirmWire;
use crate::person::{ProxyImage, downscale};
use crate::{EditorService, TaskClass, TaskPriority, lock};

/// 候选预览网格：只用于右栏覆盖显示，不进文档或出片。
const PREVIEW_GRID: u32 = 64;
/// T01 锁定的天空固定后处理：低阈值归零，高阈值饱和，中间线性软过渡。
const SKY_SOFT_LOW: f32 = 0.2;
const SKY_SOFT_HIGH: f32 = 0.8;
/// 可信天空的面积与峰值下限；无天空图必须明确「未找到可靠天空」。
const SKY_MIN_CONFIDENT: f32 = 0.9;
const SKY_MIN_AREA: f32 = 0.01;
/// 随包模型的固定输入／输出边长；与 `scripts/c18_sky_model.json` 同源。
const SKY_MODEL_EDGE: u32 = 384;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ForegroundRaster {
    width: c_uint,
    height: c_uint,
}

#[allow(unsafe_code)]
type MaskCallback = unsafe extern "C" fn(c_uint, c_uint, c_uint, *const f32, *mut c_void);

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[link(name = "lc_vision_bridge", kind = "static")]
unsafe extern "C" {
    fn lc_foreground_capabilities(
        version_out: *mut c_char,
        cap: usize,
        revision: *mut c_uint,
    ) -> i32;
    fn lc_vision_foreground(
        rgba: *const u8,
        width: c_uint,
        height: c_uint,
        callback: MaskCallback,
        ctx: *mut c_void,
        out_width: *mut c_uint,
        out_height: *mut c_uint,
    ) -> i32;
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn lc_sky_capabilities(version_out: *mut c_char, cap: usize) -> i32;
    fn lc_sky_segment(
        model_path: *const c_char,
        rgba: *const u8,
        width: c_uint,
        height: c_uint,
        callback: MaskCallback,
        ctx: *mut c_void,
    ) -> i32;
}

#[derive(Debug, Clone)]
pub struct RawAuto {
    pub kind: AutoRegionKind,
    pub width: u32,
    pub height: u32,
    pub rect: CoverageRect,
    pub samples: Vec<f32>,
    pub fraction: f32,
}

/// 两类离线供应者共用的窄接口；产品构建只有系统 Vision 与随包 Core ML。
pub trait AutoProvider: Send + Sync + Debug {
    fn version(&self) -> String;
    /// # Errors
    /// `no_result`／`unavailable`／`failed` 三种稳定状态，不能退化成空覆盖。
    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError>;
}

#[derive(Debug, Clone, Copy)]
pub struct VisionAutoProvider;

impl VisionAutoProvider {
    #[must_use]
    pub fn subject_version() -> String {
        let mut buffer = [0u8; 256];
        #[cfg(target_os = "macos")]
        {
            let mut revision = 0u32;
            #[allow(unsafe_code)]
            unsafe {
                let _ = lc_foreground_capabilities(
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
        let base = String::from_utf8_lossy(&buffer[..end]);
        format!("foreground.rev1/{base}")
    }

    #[must_use]
    pub fn sky_version() -> String {
        let mut buffer = [0u8; 256];
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = lc_sky_capabilities(buffer.as_mut_ptr().cast::<c_char>(), buffer.len());
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let text = b"coreml.unsupported-platform\0";
            buffer[..text.len()].copy_from_slice(text);
        }
        let end = buffer
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(buffer.len());
        let base = String::from_utf8_lossy(&buffer[..end]);
        format!("skyseg.u2netp.coreml.rev1/{base}")
    }

    #[must_use]
    pub fn version(kind: AutoRegionKind) -> String {
        match kind {
            AutoRegionKind::Subject => Self::subject_version(),
            AutoRegionKind::Sky => Self::sky_version(),
        }
    }

    #[must_use]
    pub fn available(kind: AutoRegionKind) -> bool {
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                match kind {
                    AutoRegionKind::Subject => {
                        let mut revision = 0u32;
                        lc_foreground_capabilities(
                            std::ptr::null_mut(),
                            0,
                            std::ptr::from_mut(&mut revision),
                        ) == 0
                            && revision == 1
                    }
                    AutoRegionKind::Sky => {
                        let mut buffer = [0u8; 256];
                        lc_sky_capabilities(buffer.as_mut_ptr().cast::<c_char>(), buffer.len()) == 0
                    }
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = kind;
            false
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn collect_sky(
    _instance: c_uint,
    width: c_uint,
    height: c_uint,
    samples: *const f32,
    ctx: *mut c_void,
) {
    if samples.is_null() || ctx.is_null() {
        return;
    }
    let ctx = unsafe { &mut *(ctx.cast::<Vec<f32>>()) };
    let count = (width as usize).saturating_mul(height as usize);
    let borrowed = unsafe { std::slice::from_raw_parts(samples, count) };
    ctx.clear();
    ctx.extend_from_slice(borrowed);
}

impl AutoProvider for VisionAutoProvider {
    fn version(&self) -> String {
        Self::sky_version()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        Self::segment_at(proxy, kind, None)
    }
}

impl VisionAutoProvider {
    /// 非 macOS 无 Vision/CoreML 桥接，候选不可得；编译期也不引用平台符号。
    #[cfg(not(target_os = "macos"))]
    fn segment_at(
        _proxy: &ProxyImage,
        _kind: AutoRegionKind,
        _path: Option<&std::path::Path>,
    ) -> Result<RawAuto, ServiceError> {
        Err(ServiceError::Fault("auto.provider_unavailable"))
    }

    #[cfg(target_os = "macos")]
    #[allow(unsafe_code, reason = "平台桥接只在受界缓冲上调用")]
    fn segment_at(
        proxy: &ProxyImage,
        kind: AutoRegionKind,
        path: Option<&std::path::Path>,
    ) -> Result<RawAuto, ServiceError> {
        if path.is_none() && !Self::available(kind) {
            return Err(ServiceError::Fault("auto.provider_unavailable"));
        }
        let path = path
            .map(crate::local_models_flow::native_path)
            .transpose()?;
        let mut samples: Vec<f32> = Vec::new();
        let (width, height, code) = unsafe {
            match kind {
                AutoRegionKind::Subject => {
                    let mut raster = ForegroundRaster {
                        width: 0,
                        height: 0,
                    };
                    let code = lc_vision_foreground(
                        proxy.rgba.as_ptr(),
                        proxy.width,
                        proxy.height,
                        collect_sky,
                        std::ptr::from_mut(&mut samples).cast::<c_void>(),
                        std::ptr::from_mut(&mut raster.width),
                        std::ptr::from_mut(&mut raster.height),
                    );
                    (raster.width, raster.height, code)
                }
                AutoRegionKind::Sky => {
                    let code = lc_sky_segment(
                        path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                        proxy.rgba.as_ptr(),
                        proxy.width,
                        proxy.height,
                        collect_sky,
                        std::ptr::from_mut(&mut samples).cast::<c_void>(),
                    );
                    (SKY_MODEL_EDGE, SKY_MODEL_EDGE, code)
                }
            }
        };
        match code {
            0 => {}
            1 => return Err(ServiceError::Fault("auto.provider_unavailable")),
            2 => return Err(ServiceError::Fault("auto.no_result")),
            5 => return Err(ServiceError::Fault("auto.invalid_result")),
            _ => return Err(ServiceError::Fault("auto.provider_failed")),
        }
        if width == 0 || height == 0 || samples.len() != (width as usize) * (height as usize) {
            if std::env::var("LUMICRAFT_C18_SKY_DEBUG").as_deref() == Ok("1") {
                eprintln!("auto-dims: {width}x{height} samples={}", samples.len());
            }
            return Err(ServiceError::Fault("auto.invalid_result"));
        }
        if samples.iter().any(|value| !value.is_finite()) {
            if std::env::var("LUMICRAFT_C18_SKY_DEBUG").as_deref() == Ok("1") {
                eprintln!("auto-finite: non-finite");
            }
            return Err(ServiceError::Fault("auto.invalid_result"));
        }
        if kind == AutoRegionKind::Sky {
            let peak = samples.iter().copied().fold(0.0f32, f32::max);
            let confident = samples
                .iter()
                .filter(|value| **value >= SKY_SOFT_HIGH)
                .count() as f32
                / samples.len() as f32;
            if peak < SKY_MIN_CONFIDENT || confident < SKY_MIN_AREA {
                return Err(ServiceError::Fault("auto.no_result"));
            }
            // 不做逐图 min/max 拉伸；固定阈值解释随结果版本冻结。
            for value in &mut samples {
                *value = if *value <= SKY_SOFT_LOW {
                    0.0
                } else if *value >= SKY_SOFT_HIGH {
                    1.0
                } else {
                    (*value - SKY_SOFT_LOW) / (SKY_SOFT_HIGH - SKY_SOFT_LOW)
                };
            }
        }
        Ok(RawAuto {
            kind,
            width,
            height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            fraction: samples.iter().filter(|value| **value >= 0.5).count() as f32
                / samples.len() as f32,
            samples,
        })
    }
}

/// 给 UI 的只读候选：不上传样点，只给范围、来源与缩略覆盖预览。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoCandidateWire {
    pub kind: AutoRegionKind,
    pub provider: String,
    pub key: String,
    pub candidate_id: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub coverage: f32,
    /// 64×64 的灰度预览，行序左上；只用于显示候选，不参与成像。
    pub preview: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoDetectionWire {
    pub kind: AutoRegionKind,
    pub candidates: Vec<AutoCandidateWire>,
    /// 区分无结果、功能不可用与数据失败；成功时为空串。
    pub reason: String,
    pub provider: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoConfirmWire {
    pub object_id: String,
    pub region_id: u32,
    pub revision: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct AutoCandidate {
    pub(crate) ticket: SlotTicket,
    pub(crate) key: AnalysisRequestKey,
    pub(crate) raw: RawAuto,
    pub(crate) coverage: CoverageMap,
    model_generation: Option<u64>,
    pub(crate) _leases: Vec<Arc<BudgetLease>>,
}

#[derive(Debug, Default)]
pub(crate) struct AutoSlot {
    pub(crate) candidate: Option<AutoCandidate>,
}

#[derive(Debug, Clone)]
pub struct AutoAttachment {
    pub(crate) bindings: Vec<AutoMaskBinding>,
    /// 只用于持有租约直到最后一张票退出。
    #[allow(dead_code)]
    pub(crate) leases: Vec<Arc<BudgetLease>>,
}

impl PartialEq for AutoAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.bindings == other.bindings
    }
}

fn provider_version(service: &EditorService, kind: AutoRegionKind) -> String {
    service
        .auto_provider
        .lock()
        .ok()
        .and_then(|provider| provider.as_ref().map(|p| p.version()))
        .unwrap_or_else(|| VisionAutoProvider::version(kind))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "预览网格固定为 64×64，样点值已钳到 [0,255]"
)]
fn preview_grid(coverage: &CoverageMap) -> Vec<u8> {
    let rect = coverage.rect();
    let mut out = Vec::with_capacity((PREVIEW_GRID * PREVIEW_GRID) as usize);
    for y in 0..PREVIEW_GRID {
        for x in 0..PREVIEW_GRID {
            let sx = rect.x0 as f32 + (x as f32 + 0.5) * rect.width() as f32 / PREVIEW_GRID as f32;
            let sy = rect.y0 as f32 + (y as f32 + 0.5) * rect.height() as f32 / PREVIEW_GRID as f32;
            out.push((coverage.weight_at(sx, sy).clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

fn candidate_identity(candidate: &AutoCandidate) -> String {
    format!(
        "{}:{}:{}",
        candidate.ticket.activation,
        candidate.ticket.generation,
        candidate.key.identity()
    )
}

fn candidate_wire(candidate: &AutoCandidate) -> AutoCandidateWire {
    let rect = candidate.raw.rect;
    AutoCandidateWire {
        kind: candidate.raw.kind,
        provider: candidate.key.provider_version.clone(),
        key: candidate.key.identity(),
        candidate_id: candidate_identity(candidate),
        x0: rect.x0,
        y0: rect.y0,
        x1: rect.x1,
        y1: rect.y1,
        coverage: candidate.raw.fraction,
        preview: preview_grid(&candidate.coverage),
    }
}

fn failure_wire(
    kind: AutoRegionKind,
    version: &str,
    key: &AnalysisRequestKey,
    error: &ServiceError,
) -> AutoDetectionWire {
    let reason = match error {
        ServiceError::Fault("auto.no_result") => "auto.no_result".to_string(),
        ServiceError::Fault("auto.provider_unavailable") => "auto.unavailable".to_string(),
        ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_) => "auto.budget".to_string(),
        _ => error.stable_code(),
    };
    AutoDetectionWire {
        kind,
        candidates: Vec::new(),
        reason,
        provider: version.to_string(),
        key: key.identity(),
    }
}

fn request_key(
    service: &EditorService,
    kind: AutoRegionKind,
    version: &str,
) -> Result<(AnalysisRequestKey, AnalysisDecision, Arc<crate::Session>), ServiceError> {
    let mut state = lock(&service.state)?;
    let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
    let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
    let snapshot = lumicraft_io::snapshot_with_document(
        &session.source,
        ledger.confirmed(),
        ledger.revision(),
    );
    let upstream = snapshot.upstream_only();
    upstream.validate_params()?;
    let mut key = analysis::canonical_request(
        upstream.source.as_hex(),
        &upstream.develop_key(),
        session.source.effective_size,
        version,
    );
    key.result_type = kind.result_type().to_string();
    let activation = state.activation_id;
    let decision = state.analysis.request(key.clone(), activation);
    Ok((key, decision, session))
}

impl EditorService {
    /// V3-14 · 取消当前自动识别：清候选槽并推进分析代次，使任何迟到回执
    /// 与所见候选都不能写入（设计 §4「取消/失败/过期」）。不修改文档、不入档。
    /// 返回是否有候选被清掉；无会话时可安全调用。
    ///
    /// # Errors
    ///
    /// 服务状态锁不可用时返回错误。
    pub fn cancel_auto_analysis(&self) -> Result<bool, ServiceError> {
        let mut state = lock(&self.state)?;
        let had = lock(&self.auto_slot)?.candidate.take().is_some();
        // 推进代次：在途票退出时 finish 因 generation 不符被拒，迟到结果无法安装。
        state.analysis.reset();
        Ok(had)
    }

    /// 隔离测试注入合成供应者；产品构建没有安装者。
    #[doc(hidden)]
    pub fn set_auto_provider_for_test(
        &self,
        provider: Arc<dyn AutoProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.auto_provider)? = Some(provider);
        Ok(())
    }

    /// 按需为当前工具求一个主体／天空候选。浏览不写编辑、不进存档。
    ///
    /// # Errors
    /// 无会话、预算不足或代次失效；供应者的三种业务状态走 wire 的 `reason`。
    #[allow(clippy::too_many_lines, reason = "明确分开接纳、识别与提交三个阶段")]
    pub fn request_auto_candidates(
        &self,
        kind: AutoRegionKind,
    ) -> Result<AutoDetectionWire, ServiceError> {
        let injected = lock(&self.auto_provider)?.is_some();
        let model = if kind == AutoRegionKind::Sky && !injected {
            Some(self.sky_resource()?)
        } else {
            None
        };
        let version = model.as_ref().map_or_else(
            || provider_version(self, kind),
            |model| {
                format!(
                    "{}/{}:{}",
                    VisionAutoProvider::sky_version(),
                    model.version,
                    model.generation
                )
            },
        );
        let (key, decision, session) = request_key(self, kind, &version)?;
        let ticket = match decision {
            AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.auto_slot)?;
                let candidate = slot
                    .candidate
                    .as_ref()
                    .filter(|candidate| candidate.ticket == ticket)
                    .ok_or(ServiceError::Stale("auto.candidates"))?;
                return Ok(AutoDetectionWire {
                    kind,
                    candidates: vec![candidate_wire(candidate)],
                    reason: String::new(),
                    provider: key.provider_version.clone(),
                    key: key.identity(),
                });
            }
            AnalysisDecision::BusyTicket(_) | AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("auto.analysis"));
            }
            AnalysisDecision::Start(ticket) => ticket,
        };
        let admit_key = format!("auto:{}:{}", kind.as_str(), key.identity());
        let _permit = match self.admit_task(
            TaskClass::Analysis,
            admit_key,
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        ) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(error.stable_code()));
                return Err(error);
            }
        };
        let version = key.provider_version.clone();
        let outcome = self.prepare_auto_work(&session, &ticket, &key, kind, model.as_deref());
        match outcome {
            Ok(candidate) => {
                let accepted = {
                    let mut state = lock(&self.state)?;
                    let models = self.lock_models()?;
                    let current = candidate
                        .model_generation
                        .is_none_or(|g| g == models.generation());
                    let accepted = state.analysis.finish(
                        &ticket,
                        if current {
                            Ok(())
                        } else {
                            Err("auto.model_changed".into())
                        },
                    ) && current;
                    if accepted {
                        lock(&self.auto_slot)?.candidate = Some(candidate);
                    }
                    accepted
                };
                if !accepted {
                    return Err(ServiceError::Stale("auto.generation"));
                }
                let wire = candidate_wire(
                    &lock(&self.auto_slot)?
                        .candidate
                        .clone()
                        .ok_or(ServiceError::Stale("auto.candidates"))?,
                );
                Ok(AutoDetectionWire {
                    kind,
                    candidates: vec![wire],
                    reason: String::new(),
                    provider: version,
                    key: key.identity(),
                })
            }
            Err(error) => {
                let stable = error.stable_code();
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(stable.clone()));
                Ok(failure_wire(kind, &version, &key, &error))
            }
        }
    }

    fn prepare_auto_work(
        &self,
        session: &Arc<crate::Session>,
        ticket: &SlotTicket,
        key: &AnalysisRequestKey,
        kind: AutoRegionKind,
        model: Option<&crate::local_models_flow::SkyResource>,
    ) -> Result<AutoCandidate, ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        self.recognize_auto_work(session, &snapshot, ticket, key, kind, model)
    }

    /// V3-14/4.2：在给定会话与快照上按意图识别覆盖（与调用方的当前会话解耦）。
    /// 同步预检用它对**目标照片的显影输入与取景**重新识别，不复用参考轮廓。
    pub(crate) fn recognize_auto_work(
        &self,
        session: &Arc<crate::Session>,
        snapshot: &lumicraft_core::ImagingSnapshot,
        ticket: &SlotTicket,
        key: &AnalysisRequestKey,
        kind: AutoRegionKind,
        model: Option<&crate::local_models_flow::SkyResource>,
    ) -> Result<AutoCandidate, ServiceError> {
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("auto.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("auto.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = downscale(&srgb);
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("auto_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let raw = match self.auto_provider.lock().ok().and_then(|p| p.clone()) {
            Some(provider) => provider.segment(&proxy, kind),
            None => {
                VisionAutoProvider::segment_at(&proxy, kind, model.and_then(|m| m.path.as_deref()))
            }
        }?;
        let result_bytes = u64::from(raw.width)
            .checked_mul(u64::from(raw.height))
            .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64))
            .ok_or(ServiceError::Budget("auto_result_overflow"))?;
        let result_lease = Arc::new(
            self.budget
                .try_acquire(BudgetKind::External, result_bytes)?,
        );
        let rect = rect_from_proxy(raw.rect, (raw.width, raw.height), size);
        let coverage = CoverageMap::new(
            key.clone(),
            raw.width,
            raw.height,
            rect,
            raw.samples.clone().into(),
        )
        .map_err(|error| {
            if std::env::var("LUMICRAFT_C18_SKY_DEBUG").as_deref() == Ok("1") {
                eprintln!(
                    "auto-map: {error:?} raw={}x{} rect={rect:?}",
                    raw.width, raw.height
                );
            }
            ServiceError::Fault("auto.invalid_result")
        })?;
        Ok(AutoCandidate {
            ticket: ticket.clone(),
            key: key.clone(),
            raw: RawAuto { rect, ..raw },
            coverage,
            model_generation: model.map(|m| m.generation),
            _leases: vec![proxy_lease, result_lease],
        })
    }

    /// 用户显式应用／替换当前候选：与切换、手势、普通保存共用最终权威段。
    ///
    /// # Errors
    /// 候选代次失效、已有同类区未声明替换、方案并发更新或档库写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "权威段按初验、构造、锁内复核三段展开"
    )]
    pub fn confirm_auto(
        &self,
        kind: AutoRegionKind,
        replace: bool,
    ) -> Result<AutoConfirmWire, ServiceError> {
        self.confirm_auto_candidate(kind, replace, None)
    }

    /// # Errors
    /// 所见候选、输入或生效资源已变化时拒绝确认。
    pub fn confirm_seen_auto(
        &self,
        kind: AutoRegionKind,
        replace: bool,
        seen: &str,
    ) -> Result<AutoConfirmWire, ServiceError> {
        self.confirm_auto_candidate(kind, replace, Some(seen))
    }

    #[allow(clippy::too_many_lines)]
    fn confirm_auto_candidate(
        &self,
        kind: AutoRegionKind,
        replace: bool,
        seen: Option<&str>,
    ) -> Result<AutoConfirmWire, ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        let (candidate, live, revision, variant_id, document, versions, archive, expected, binding) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.auto_slot)?;
            let candidate = slot
                .candidate
                .as_ref()
                .filter(|candidate| {
                    candidate.raw.kind == kind
                        && seen.is_none_or(|seen| seen == candidate_identity(candidate))
                        && candidate.ticket.activation == state.activation_id
                        && candidate.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&candidate.key)
                })
                .cloned()
                .ok_or(ServiceError::Stale("auto.candidates"))?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let token = archive.variant_revision_token(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
            )?;
            let upstream = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                ledger.confirmed(),
                ledger.revision(),
            )
            .upstream_only();
            upstream.validate_params()?;
            let provider = if candidate.model_generation.is_some() {
                candidate.key.provider_version.clone()
            } else {
                provider_version(self, kind)
            };
            let mut key = analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source
                    .effective_size,
                &provider,
            );
            key.result_type = kind.result_type().to_string();
            (
                candidate,
                key,
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                upstream.versions.clone(),
                archive,
                token.map(|_| ledger.revision()),
                binding,
            )
        };
        if candidate.key != live {
            return Err(ServiceError::Stale("auto.input"));
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "auto-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let mut confirmed = document.clone();
        let previous = confirmed
            .local_regions
            .iter()
            .find(|region| matches!(region.geometry, RegionGeometry::Auto { auto_kind, .. } if auto_kind == kind))
            .cloned();
        if previous.is_some() && !replace {
            return Err(ServiceError::Stale("auto.replace_required"));
        }
        let region_id = if let Some(existing) = &previous {
            existing.id
        } else {
            confirmed
                .local_regions
                .iter()
                .map(|region| region.id)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or(ServiceError::Document(
                    lumicraft_core::DocumentError::LocalRegionId,
                ))?
        };
        let params = previous
            .as_ref()
            .map_or_else(lumicraft_core::ParamSet::default, |region| {
                region.params.clone()
            });
        if let Some(existing) = &previous {
            confirmed
                .local_regions
                .retain(|region| region.id != existing.id);
        }
        confirmed.local_regions.push(LocalRegion {
            id: region_id,
            enabled: previous.as_ref().is_none_or(|region| region.enabled),
            geometry: RegionGeometry::Auto {
                auto_kind: kind,
                object_id: object_id.clone(),
                inverted: false,
                strokes: Vec::<AutoStroke>::new(),
            },
            params,
        });
        confirmed.schema = confirmed.effective_schema();
        let source_kind = lock(&self.state)?
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .source_kind();
        confirmed.validate(
            (candidate.key.source_size.0, candidate.key.source_size.1),
            source_kind,
        )?;
        let save_versions = versions.for_document(&confirmed);
        let reference = AutoMaskRef {
            object_id: object_id.clone(),
            kind,
            schema: lumicraft_core::AUTO_MASK_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.raw.rect,
            width: candidate.coverage.width(),
            height: candidate.coverage.height(),
            content_id: candidate.coverage.content_id().to_string(),
            mapping_version: lumicraft_core::AUTO_MAPPING_VERSION,
            result_version: lumicraft_core::AUTO_RESULT_VERSION,
            provider_version: candidate.key.provider_version.clone(),
            os_version: VisionAutoProvider::version(kind),
        };
        let stored = StoredAutoMask::new(reference, &candidate.coverage);
        let saved = {
            let mut state = lock(&self.state)?;
            let models = self.lock_models()?;
            let mut slot = lock(&self.auto_slot)?;
            if candidate
                .model_generation
                .is_some_and(|g| g != models.generation())
            {
                return Err(ServiceError::Stale("auto.model_changed"));
            }
            if state.activation_id != candidate.ticket.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || !slot.candidate.as_ref().is_some_and(|active| {
                    active.ticket == candidate.ticket && active.key == candidate.key
                })
                || state.analysis.key.as_ref() != Some(&live)
            {
                return Err(ServiceError::Stale("auto.confirm_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.confirmed() != &document
            {
                return Err(ServiceError::Stale("auto.confirm_revision"));
            }
            if !self.queue.settle(Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("auto.confirm_save"));
            }
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &confirmed,
                revision + 1,
            );
            snapshot.validate_params()?;
            let saved = archive.save_auto_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &confirmed,
                &save_versions,
                &stored,
            )?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .publish_exact(confirmed, saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            slot.candidate = None;
            drop(slot);
            state.committed = Some(snapshot);
            self.queue.attach(binding, Some(saved.revision), variant_id);
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        self.sync_preview_generations();
        Ok(AutoConfirmWire {
            object_id,
            region_id,
            revision: saved.revision,
        })
    }

    /// V3-14 · 把当前主体／天空候选确认成**自动选区覆盖对象**，供调用方挂到
    /// `ComponentGeometry::Automatic`。与 [`Self::confirm_auto`] 的旧路径并存：
    /// 旧路径写 `auto_mask` 表并挂 `local_regions`，本路径只写 `range_object` 表、
    /// **不改文档**，返回引用供调用方经 `set_manual_masks` 一步挂载并提交。
    ///
    /// 若候选代次、激活、输入或生效模型已变（乱序回执），或所见标识不符，拒绝确认。
    /// 成功即消费候选并放行下一次识别；调用方挂载失败可用已返回的 `object_id` 重试，
    /// 不依赖候选槽。
    ///
    /// # Errors
    /// 无候选、候选代次失效、无档库或档库写失败。
    pub fn confirm_auto_range_candidate(
        &self,
        selection: AutoSelectKind,
        seen: Option<&str>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        let (stored, develop_prefix) =
            self.prepare_auto_range(selection, seen, crate::archive::new_id("auto-range-"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("auto_range.persist"))?;
        {
            let mut state = lock(&self.state)?;
            lock(&self.auto_slot)?.candidate = None;
            self.analysis_invalidate_locked(&mut state);
        }
        Ok(RangeConfirmWire {
            object_id: stored.reference.object_id,
            develop_prefix,
            content_id: stored.reference.content_id,
        })
    }

    pub(crate) fn prepare_auto_range(
        &self,
        selection: AutoSelectKind,
        seen: Option<&str>,
        object_id: String,
    ) -> Result<(StoredRangeObject, String), ServiceError> {
        let kind = match selection {
            AutoSelectKind::Subject | AutoSelectKind::Background => AutoRegionKind::Subject,
            AutoSelectKind::Sky => AutoRegionKind::Sky,
            _ => return Err(ServiceError::Fault("auto_range.unsupported")),
        };
        let candidate = {
            let state = lock(&self.state)?;
            let slot = lock(&self.auto_slot)?;
            slot.candidate
                .as_ref()
                .filter(|c| {
                    c.raw.kind == kind
                        && seen.is_none_or(|seen| seen == candidate_identity(c))
                        && c.ticket.activation == state.activation_id
                        && c.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&c.key)
                })
                .cloned()
                .ok_or(ServiceError::Stale("auto_range.candidates"))?
        };
        let current_generation = self.lock_models().map_or(0, |models| models.generation());
        if candidate
            .model_generation
            .is_some_and(|generation| generation != current_generation)
        {
            return Err(ServiceError::Stale("auto_range.model_changed"));
        }
        // 背景取有效画面内主体的软补集。主体候选只在确实检出前景时存在（供应者
        // 无结果会返回 no_result），但仍需防住「主体几乎为空→补集成整张背景」：
        // 检查主体覆盖的峰值与面积，不足则拒绝，不能把识别失败当成全图背景。
        let samples: Vec<f32> = if selection == AutoSelectKind::Background {
            let subject = candidate.coverage.samples();
            let peak = subject.iter().copied().fold(0.0f32, f32::max);
            let covered =
                subject.iter().filter(|v| **v >= 0.5).count() as f32 / subject.len() as f32;
            if peak < SKY_MIN_CONFIDENT || covered < SKY_MIN_AREA {
                return Err(ServiceError::Fault("auto_range.no_subject"));
            }
            subject
                .iter()
                .map(|&value| background_weight(value, true))
                .collect()
        } else {
            candidate.coverage.samples().to_vec()
        };
        let mut reference = RangeObjectRef {
            object_id,
            kind: RangeKind::Auto(selection),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            source_size: candidate.key.source_size,
            rect: candidate.coverage.rect(),
            width: candidate.coverage.width(),
            height: candidate.coverage.height(),
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        // 用候选样点、按新种类重建规范覆盖与内容摘要；读回时按同一引用校验，自洽。
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            reference.width,
            reference.height,
            samples.clone().into(),
        )
        .map_err(|_| ServiceError::Fault("auto_range.coverage"))?;
        reference.content_id = coverage.content_id().to_string();
        Ok((
            StoredRangeObject {
                reference,
                samples: samples.into(),
            },
            candidate.key.develop_key.clone(),
        ))
    }
}

fn rect_from_proxy(rect: CoverageRect, proxy: (u32, u32), source: (u32, u32)) -> CoverageRect {
    let (pw, ph) = proxy;
    CoverageRect {
        x0: (u64::from(rect.x0) * u64::from(source.0) / u64::from(pw)) as u32,
        y0: (u64::from(rect.y0) * u64::from(source.1) / u64::from(ph)) as u32,
        x1: (((u64::from(rect.x1) * u64::from(source.0) + u64::from(pw) - 1) / u64::from(pw))
            as u32)
            .min(source.0),
        y1: (((u64::from(rect.y1) * u64::from(source.1) + u64::from(ph) - 1) / u64::from(ph))
            as u32)
            .min(source.1),
    }
}

/// 从确切快照解析启用且非中性的主体／天空附件；坏对象 fail closed。
///
/// # Errors
/// 档库不可用、对象缺失／损坏、类型／源／显影不符或预算不足。
pub(crate) fn resolve_auto_attachments(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
) -> Result<Option<AutoAttachment>, ServiceError> {
    let cutout_needs_subject = snapshot
        .composition
        .as_ref()
        .is_some_and(lumicraft_core::CompositionStack::subject_cutout);
    let mut wanted = Vec::new();
    for region in snapshot.local_regions.iter().filter(|region| {
        region.enabled
            && region.geometry.is_effective()
            && (!region.params_are_neutral()
                || (cutout_needs_subject
                    && matches!(
                        region.geometry,
                        RegionGeometry::Auto {
                            auto_kind: AutoRegionKind::Subject,
                            ..
                        }
                    )))
    }) {
        if let RegionGeometry::Auto {
            auto_kind,
            object_id,
            ..
        } = &region.geometry
        {
            wanted.push((*auto_kind, object_id.clone()));
        }
    }
    if wanted.is_empty() {
        return Ok(None);
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let mut bindings = Vec::new();
    let mut leases = Vec::new();
    for (kind, object_id) in wanted {
        let (stored, lease) = archive
            .load_auto_mask_metered(&object_id, &service.budget)?
            .ok_or(ServiceError::Fault("auto.mask_missing"))?;
        if stored.reference.kind != kind
            || stored.reference.source_hex != snapshot.source.as_hex()
            || stored.reference.develop_key != snapshot.develop_key()
        {
            drop(lease);
            return Err(ServiceError::Fault("auto.mask_binding"));
        }
        let expected = stored.reference.expected_request();
        let binding = stored
            .binding(&expected)
            .map_err(|_| ServiceError::Fault("auto.mask_mismatch"))?;
        bindings.push(binding);
        leases.push(Arc::new(lease));
    }
    Ok(Some(AutoAttachment { bindings, leases }))
}

/// 右栏恢复入口用的只读状态：不依赖准确帧，也不把坏对象当空覆盖。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoRegionStatusWire {
    pub kind: AutoRegionKind,
    pub region_id: u32,
    pub object_id: String,
    /// `ok`／`inactive`／稳定错误码。
    pub reason: String,
}

impl EditorService {
    /// 从确认文档直接核对自动区附件，供坏档恢复提示；不发布预览或出票。
    ///
    /// # Errors
    /// 无会话、档库不可用或预算不足。
    pub fn auto_region_status(&self) -> Result<Vec<AutoRegionStatusWire>, ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut out = Vec::new();
        for region in &snapshot.local_regions {
            let RegionGeometry::Auto {
                auto_kind,
                object_id,
                ..
            } = &region.geometry
            else {
                continue;
            };
            let reason = if region.is_effective() {
                match archive.load_auto_mask_metered(object_id, &self.budget) {
                    Err(error) => error.stable_code(),
                    Ok(None) => "auto.mask_missing".to_string(),
                    Ok(Some((stored, lease))) => {
                        drop(lease);
                        if stored.reference.kind != *auto_kind
                            || stored.reference.source_hex != snapshot.source.as_hex()
                            || stored.reference.develop_key != snapshot.develop_key()
                        {
                            "auto.mask_binding".to_string()
                        } else {
                            match stored.binding(&stored.reference.expected_request()) {
                                Ok(_) => "ok".to_string(),
                                Err(_) => "auto.mask_mismatch".to_string(),
                            }
                        }
                    }
                }
            } else {
                "inactive".to_string()
            };
            out.push(AutoRegionStatusWire {
                kind: *auto_kind,
                region_id: region.id,
                object_id: object_id.clone(),
                reason,
            });
        }
        Ok(out)
    }
}
