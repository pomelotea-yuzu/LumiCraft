//! C16 · 形变附件解析（服务层）。
//!
//! 对象几何本体在有版本档库，可编辑值（开关、五值、笔迹）随确切方案存在文档槽。
//! 本模块按槽引用解析已确认对象，与槽编辑值合成执行用绑定；缺件／错绑一律
//! fail closed。真正的分析供应者（人脸／人体关键点）由调用方按 D1 提供规范锚点，
//! 这里只消费已核对的几何，不推理、不读像素。

use lumicraft_core::{WarpBinding, WarpSlot};

use crate::archive;
use crate::lock;

/// 供服务复用的已核对形变附件。几何本体小且受硬容量约束，无需驻留租约。
#[derive(Debug, Clone)]
pub struct WarpAttachment {
    pub(crate) binding: WarpBinding,
}

/// C16-02 · 既有源坐标工具的点投影方向。
///
/// 画面显示的是形变后的 `W` 网格，工具锚点存在形变前的 `S` 网格：
/// 落点入库要把画面点 `W → S`（`ToSource`，走复合逆映射），
/// 标记显示要把源锚点 `S → W`（`ToWarp`，走有界正向投影）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpProjectDirection {
    ToSource,
    ToWarp,
}

impl PartialEq for WarpAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}

/// 从当前方案槽解析确认形变对象；缺件或上游人物不符一律报错。
///
/// 禁用或全中性槽返回 `None`：此时成像不读无关形变对象，身份不追加形变。
///
/// # Errors
/// 档库不可用、对象缺失损坏、上游人物对象不符或源／显影不匹配。
pub(crate) fn resolve_warp_attachment(
    service: &crate::EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: Option<&WarpSlot>,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<Option<WarpAttachment>, crate::ServiceError> {
    let Some(slot) = slot else { return Ok(None) };
    if slot.neutral() {
        return Ok(None);
    }
    if !slot.uses_automatic() {
        let manual = WarpSlot::manual(slot.strokes.clone());
        let mut object = lumicraft_core::WarpObject::neutral();
        object.interpretation = slot.interpretation;
        object.strokes.clone_from(&manual.strokes);
        object
            .compile()
            .map_err(|_| crate::ServiceError::Fault("warp.object"))?;
        return Ok(Some(WarpAttachment {
            binding: WarpBinding::new(
                object,
                manual.expected_ref(snapshot.source.as_hex(), &snapshot.develop_key()),
            ),
        }));
    }
    let stored = load_auto_geometry(service, snapshot, slot, person)?;
    let binding = archive::assemble_warp_binding(
        &stored,
        slot,
        snapshot.source.as_hex(),
        &snapshot.develop_key(),
    );
    // 合成后再核一次：编辑值不得把已确认几何带成非法或不可逆场。
    binding
        .object()
        .compile()
        .map_err(|_| crate::ServiceError::Fault("warp.object"))?;
    Ok(Some(WarpAttachment { binding }))
}

fn load_auto_geometry(
    service: &crate::EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    slot: &WarpSlot,
    person: Option<&crate::person::PersonAttachment>,
) -> Result<archive::StoredWarpObject, crate::ServiceError> {
    let person = person.ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
    if slot.person_object_id != person.binding.reference().object_id {
        return Err(crate::ServiceError::Fault("warp.person_binding"));
    }
    let archive = service
        .archive_handle()
        .ok_or(crate::ServiceError::Fault("archive.detached"))?;
    let expected = archive::WarpExpectedRef {
        object_id: slot.object_id.clone(),
        interpretation: slot.interpretation,
        source_hex: snapshot.source.as_hex().to_string(),
        develop_key: snapshot.develop_key(),
        person_object_id: slot.person_object_id.clone(),
        person_content_id: person.binding.reference().content_id.clone(),
    };
    archive
        .resolve_warp_binding(&slot.object_id, &expected)
        .map_err(Into::into)
}

impl crate::EditorService {
    /// 当前确认对象真实可用部位。冷开不调用分析，坏对象单独给原因，不堵文档读取。
    ///
    /// # Errors
    /// 上下文、上游覆盖或形变对象不一致。
    pub fn confirmed_warp_parts(
        &self,
        activation: u64,
        revision: u64,
    ) -> Result<Vec<String>, crate::ServiceError> {
        let (snapshot, slot) = {
            let state = lock(&self.state)?;
            let session = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            if state.activation_id != activation || ledger.revision() != revision {
                return Err(crate::ServiceError::Stale("warp.parts"));
            }
            let doc = ledger.confirmed();
            (
                lumicraft_io::snapshot_with_document(&session.source, doc, revision),
                doc.warp.clone(),
            )
        };
        let Some(slot) = slot.filter(|slot| slot.enabled && !slot.object_id.is_empty()) else {
            return Ok(Vec::new());
        };
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let stored = load_auto_geometry(self, &snapshot, &slot, person.as_ref())?;
        let state = lock(&self.state)?;
        if state.activation_id != activation
            || state
                .ledger
                .as_ref()
                .map(crate::gesture::EditLedger::revision)
                != Some(revision)
        {
            return Err(crate::ServiceError::Stale("warp.parts"));
        }
        Ok(stored
            .object
            .anchors
            .iter()
            .map(|a| feature_name(a.feature).to_string())
            .collect())
    }

    /// 确认后编辑形变槽：走现有手势事务，撤销／重开与其他编辑同源。
    ///
    /// # Errors
    /// 令牌过期、槽内容非法或档库冻结。
    pub fn apply_warp_slot(
        &self,
        slot: WarpSlot,
    ) -> Result<crate::CommitOutcome, crate::ServiceError> {
        let token = self.begin_gesture()?;
        let apply = (|| {
            if slot.uses_automatic() {
                let snapshot = self.snapshot_of_confirmed()?;
                let person = crate::person::resolve_person_attachment(self, &snapshot)?;
                resolve_warp_attachment(self, &snapshot, Some(&slot), person.as_ref())?;
            }
            self.draft_apply(token, &[crate::EditPatch::Warp(Some(slot))])
        })();
        if let Err(error) = apply {
            let _ = self.draft_cancel(token);
            return Err(error);
        }
        self.draft_commit(token)
    }

    /// 只停用自动形变；保留确切对象引用、参数和手推笔迹。
    ///
    /// # Errors
    /// 令牌过期或档库冻结。
    pub fn disable_warp(&self) -> Result<crate::CommitOutcome, crate::ServiceError> {
        let token = self.begin_gesture()?;
        let slot = self
            .document()
            .and_then(|document| document.warp)
            .map(|mut slot| {
                slot.enabled = false;
                slot
            });
        if let Err(error) = self.draft_apply(token, &[crate::EditPatch::Warp(slot)]) {
            let _ = self.draft_cancel(token);
            return Err(error);
        }
        self.draft_commit(token)
    }

    /// C16-02 · 把一批点按当帧确认形变在 `W`/`S` 间投影，供既有源坐标工具命中与显示。
    ///
    /// 画面显示形变后的 `W`，工具锚点存在形变前的 `S`：落点入库走 `ToSource`
    /// （复合逆映射），标记显示走 `ToWarp`（有界正向投影）。凭据取当前确切确认
    /// 帧，激活或修订任一不符即不接落点；中性形变逐点恒等且不读档库。正向投影
    /// 在迭代上限内不收敛时拒绝整批，不返回猜测坐标。
    ///
    /// # Errors
    /// 会话缺失、激活或修订过期、对象失配损坏、点非有限或正向不收敛。
    pub fn project_warp_points(
        &self,
        activation: u64,
        revision: u64,
        direction: WarpProjectDirection,
        points: &[(f64, f64)],
    ) -> Result<Vec<(f64, f64)>, crate::ServiceError> {
        use lumicraft_core::Point;
        if points
            .iter()
            .any(|&(x, y)| !x.is_finite() || !y.is_finite())
        {
            return Err(crate::ServiceError::Fault("warp.project_point"));
        }
        let (snapshot, slot) = {
            let state = lock(&self.state)?;
            let session = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            if state.activation_id != activation || ledger.revision() != revision {
                return Err(crate::ServiceError::Stale("warp.project"));
            }
            (
                lumicraft_io::snapshot_with_document(&session.source, ledger.confirmed(), revision),
                ledger.confirmed().warp.clone(),
            )
        };
        let Some(slot) = slot.filter(|slot| !slot.neutral()) else {
            return Ok(points.to_vec());
        };
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let Some(attachment) =
            resolve_warp_attachment(self, &snapshot, Some(&slot), person.as_ref())?
        else {
            return Ok(points.to_vec());
        };
        let projected = {
            let field = attachment
                .binding
                .object()
                .compile()
                .map_err(|_| crate::ServiceError::Fault("warp.object"))?;
            points
                .iter()
                .map(|&(x, y)| {
                    let point = Point::new(x, y);
                    let q = match direction {
                        WarpProjectDirection::ToSource => field.inverse(point),
                        WarpProjectDirection::ToWarp => field
                            .forward(point)
                            .map_err(|_| crate::ServiceError::Fault("warp.forward"))?,
                    };
                    Ok((q.x, q.y))
                })
                .collect::<Result<Vec<_>, crate::ServiceError>>()?
        };
        // 投影期间不得切换、提交或推进代次：旧映射不能接到新落点。
        {
            let state = lock(&self.state)?;
            if state.activation_id != activation
                || state
                    .ledger
                    .as_ref()
                    .map(crate::gesture::EditLedger::revision)
                    != Some(revision)
            {
                return Err(crate::ServiceError::Stale("warp.project"));
            }
        }
        Ok(projected)
    }
}

/// 有界地沿输入路径累计弧长，取间距一致的采样点并保留末点。
/// 额度内缩所请求的新增笔力，不改变以往已确认的任何笔迹。
pub(crate) fn prepare_manual_stroke(
    raw: &lumicraft_core::LiquifyStroke,
    slot: &WarpSlot,
    extent: (u32, u32),
) -> Result<Option<lumicraft_core::LiquifyStroke>, lumicraft_core::DocumentError> {
    use lumicraft_core::{DocumentError, LiquifyStroke, Point, WARP_MAX_STROKE_POINTS, WarpError};
    raw.validate().map_err(DocumentError::Warp)?;
    let inside = |p: &Point| {
        (0.0..f64::from(extent.0)).contains(&p.x) && (0.0..f64::from(extent.1)).contains(&p.y)
    };
    if raw.radius > 256.0 || !raw.points.iter().all(inside) {
        return Err(DocumentError::Warp(WarpError::InvalidValue));
    }
    let first = raw.points[0];
    if raw.strength == 0.0 || raw.points.iter().all(|point| *point == first) {
        return Ok(None);
    }
    let mut points = vec![first];
    let spacing = (raw.radius * 0.5).max(1.0);
    let mut next_distance = spacing;
    for pair in raw.points.windows(2) {
        let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
        let length = dx.hypot(dy);
        while next_distance <= length {
            if points.len() == WARP_MAX_STROKE_POINTS {
                return Err(DocumentError::Warp(WarpError::Capacity));
            }
            let t = next_distance / length;
            points.push(Point::new(pair[0].x + dx * t, pair[0].y + dy * t));
            next_distance += spacing;
        }
        next_distance -= length;
    }
    let last = raw.points[raw.points.len() - 1];
    if points.last() != Some(&last) {
        if points.len() == WARP_MAX_STROKE_POINTS {
            return Err(DocumentError::Warp(WarpError::Capacity));
        }
        points.push(last);
    }
    let used: f64 = slot
        .strokes
        .iter()
        .map(LiquifyStroke::lipschitz_bound)
        .sum();
    let mut stroke = LiquifyStroke {
        radius: raw.radius,
        strength: 1.0,
        points,
    };
    let bound = stroke.lipschitz_bound();
    if bound == 0.0 {
        return Ok(None);
    }
    // 给自动叠加和正向求解留余量。自动是否可再叠加仍由组合场校验。
    let available = 0.6 - used;
    if available <= 1e-6 {
        return Err(DocumentError::Warp(WarpError::NotInvertible));
    }
    stroke.strength = raw.strength.min(available.min(0.23) / bound);
    Ok(Some(stroke))
}

// ---- 分析候选与确认事务（D1 归属门 + 分项验收） ----

use crate::analysis;
use crate::analysis::AnalysisTicket as SlotTicket;
use crate::budget::{BudgetKind, BudgetLease};
use crate::warp_analysis::{SharedWarpProvider, VisionWarpProvider, WarpProvider};

/// 当前代次的形变候选；确认提交成功后才转成档库对象。
#[derive(Debug, Default)]
pub struct WarpSlotState {
    pub(crate) candidate: Option<WarpCandidateSet>,
    generation: u64,
    in_flight: Option<SlotTicket>,
}

#[derive(Debug, Clone)]
pub(crate) struct WarpCandidateSet {
    pub(crate) ticket: SlotTicket,
    provider_version: String,
    pub(crate) key: lumicraft_core::AnalysisRequestKey,
    pub(crate) object: lumicraft_core::WarpObject,
    pub(crate) _leases: Vec<std::sync::Arc<BudgetLease>>,
}

/// 供 UI 展示的形变几何候选摘要；`handle` 只在本代候选内有效。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpCandidateWire {
    pub handle: String,
    pub anchors: Vec<WarpAnchorWire>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpAnchorWire {
    pub feature: String,
    pub x: f64,
    pub y: f64,
    pub inner: f64,
    pub outer: f64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpDetectionWire {
    pub candidates: Vec<WarpCandidateWire>,
    pub reason: String,
    pub provider: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpConfirmWire {
    pub object_id: String,
    pub revision: u64,
    pub document: lumicraft_core::EditDocument,
}

impl crate::EditorService {
    /// 供隔离测试注入合成形变供应者；产品路径没有安装者。
    #[doc(hidden)]
    pub fn set_warp_provider_for_test(&self, provider: SharedWarpProvider) {
        if let Ok(mut slot) = self.warp_provider.lock() {
            *slot = Some(provider);
        }
    }

    fn warp_provider(&self) -> Option<SharedWarpProvider> {
        self.warp_provider.lock().ok().and_then(|slot| slot.clone())
    }

    pub(crate) fn drop_stale_warp_candidate(&self, state: &crate::ServiceState) {
        if let Ok(mut slot) = self.warp_slot.lock()
            && slot.candidate.as_ref().is_some_and(|candidate| {
                candidate.ticket.activation != state.activation_id
                    || live_warp_key(state, &candidate.provider_version)
                        .ok()
                        .as_ref()
                        != Some(&candidate.key)
            })
        {
            slot.candidate = None;
        }
    }

    /// 请求形变几何候选：单人归属门 + 代次门，命中即复用，不重复分析。
    ///
    /// # Errors
    /// 无会话、无确认人物、分析忙或平台不可用。
    #[allow(
        clippy::too_many_lines,
        reason = "候选临界区按代次、门控、落事务三段展开"
    )]
    pub fn request_warp_candidates(&self) -> Result<WarpDetectionWire, crate::ServiceError> {
        let (person_id, person) = self.confirmed_person_object_for_warp()?;
        let base_version = self
            .warp_provider()
            .map_or_else(crate::warp_analysis::vision_version, |provider| {
                provider.version()
            });
        let provider_version = format!("{base_version}|source-coords.3|partial-geometry.1");
        let (key, ticket, session) = {
            let state = lock(&self.state)?;
            let session = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .clone();
            let key = live_warp_key(&state, &provider_version)?;
            let reference = person.binding.reference();
            if key.source_hex != reference.source_hex
                || key.develop_key != reference.develop_key
                || !key
                    .provider_version
                    .contains(&format!("|person={person_id}|"))
            {
                return Err(crate::ServiceError::Stale("warp.person"));
            }
            let mut slot = lock(&self.warp_slot)?;
            if let Some(candidate) = slot
                .candidate
                .as_ref()
                .filter(|c| c.ticket.activation == state.activation_id && c.key == key)
            {
                return Ok(candidate_wire(candidate, &key));
            }
            if slot.in_flight.is_some() {
                return Err(crate::ServiceError::Busy("warp.analysis"));
            }
            slot.candidate = None;
            slot.generation += 1;
            let ticket = SlotTicket {
                activation: state.activation_id,
                generation: slot.generation,
                key: key.clone(),
            };
            slot.in_flight = Some(ticket.clone());
            (key, ticket, session)
        };
        let admit_key = format!("warp:{}", key.identity());
        let permit = self.admit_task(
            crate::TaskClass::Analysis,
            admit_key,
            Vec::new(),
            crate::TaskPriority::Normal,
            std::time::Duration::from_secs(2),
        );
        let outcome = permit.and_then(|permit| {
            let work = self.prepare_warp_work(&session, &ticket, &person);
            drop(permit);
            work
        });
        // 各类分析仍共享 C32 工作位；候选有自己的确切输入账本，不被无关肤质请求重置。
        let state = lock(&self.state)?;
        let mut slot = lock(&self.warp_slot)?;
        if slot.in_flight.as_ref() != Some(&ticket) {
            return Err(crate::ServiceError::Stale("warp.analysis"));
        }
        slot.in_flight = None;
        if state.activation_id != ticket.activation
            || live_warp_key(&state, &provider_version).ok().as_ref() != Some(&key)
        {
            return Err(crate::ServiceError::Stale("warp.analysis"));
        }
        match outcome {
            Ok((object, leases)) => {
                let candidate = WarpCandidateSet {
                    ticket,
                    provider_version: provider_version.clone(),
                    key: key.clone(),
                    object,
                    _leases: leases,
                };
                let wire = candidate_wire(&candidate, &key);
                slot.candidate = Some(candidate);
                Ok(wire)
            }
            Err(error) => Ok(WarpDetectionWire {
                candidates: Vec::new(),
                reason: error.stable_code(),
                provider: provider_version,
                key: key.identity(),
            }),
        }
    }

    fn prepare_warp_work(
        &self,
        session: &crate::Session,
        ticket: &SlotTicket,
        person: &crate::person::PersonAttachment,
    ) -> Result<(lumicraft_core::WarpObject, Vec<std::sync::Arc<BudgetLease>>), crate::ServiceError>
    {
        let snapshot = {
            let state = lock(&self.state)?;
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            )
        };
        let plan = lumicraft_core::RenderPlan::compile(
            &snapshot.upstream_only(),
            lumicraft_core::RenderTarget::Full,
        )?;
        if plan.develop_key() != ticket.key.develop_key {
            return Err(crate::ServiceError::Stale("warp.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != ticket.key.source_size {
            return Err(crate::ServiceError::Stale("warp.source_size"));
        }
        let proxy_size = crate::person::proxy_extent(size);
        let image_bytes = |(w, h)| {
            u64::from(w)
                .checked_mul(u64::from(h))
                .and_then(|n| n.checked_mul(4))
                .ok_or(crate::ServiceError::Budget("warp_proxy_overflow"))
        };
        let preparation = self.budget.reserve(&[
            (BudgetKind::Work, image_bytes(size)?),
            (
                BudgetKind::External,
                image_bytes(proxy_size)?
                    .checked_add(3072)
                    .ok_or(crate::ServiceError::Budget("warp_proxy_overflow"))?,
            ),
        ])?;
        let mut preparation = preparation;
        let candidate_lease = std::sync::Arc::new(preparation.take(BudgetKind::External, 2048)?);
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        drop(srgb);
        let observations = match self.warp_provider() {
            Some(provider) => provider.observe(&proxy)?,
            None => VisionWarpProvider.observe(&proxy)?,
        };
        // 桥输出的是全代理归一化观测，不是代理像素。按真实源宽高分别回投，
        // 不能把小代理上的锚点直接当 S；尤其 Fit 取整后两轴比例不一定相同。
        let mut object = crate::warp_analysis::derive_anchors(&observations, size)
            .map_err(|failure| crate::ServiceError::Fault(failure.0))?;
        // D1：腰缘由有效覆盖与实际像素边缘交叉核对，不直接用肩髋中点。
        // 以方向已校正的工作图亮度与已确认人物覆盖定位可见腰缘；证据不足时保留粗锚。
        let coverage = person.binding.coverage();
        #[allow(
            clippy::cast_possible_truncation,
            reason = "扫描坐标来自有限 S 像素尺寸，f64→f32 不损失定位所需精度"
        )]
        let coverage_at = |x: f64, y: f64| coverage.weight_at(x as f32, y as f32);
        let _ = crate::warp_analysis::refine_waist_anchor(
            &mut object,
            &observations,
            size,
            coverage_at,
            |x, y| {
                working
                    .image
                    .pixel(x, y)
                    .map_or(0.0, |p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
            },
        );
        restrict_to_confirmed_person(
            &mut object,
            &observations,
            size,
            &snapshot.local_regions,
            person,
        )?;
        Ok((object, vec![candidate_lease]))
    }

    /// 本地服务夹具的确认入口；产品使用带确切候选凭据和头修订的入口。
    ///
    /// # Errors
    /// 候选失效或档库拒绝。
    pub fn confirm_warp(
        &self,
        enabled: bool,
        controls: [f64; lumicraft_core::WARP_FEATURE_COUNT],
        _strokes: Vec<lumicraft_core::LiquifyStroke>,
    ) -> Result<WarpConfirmWire, crate::ServiceError> {
        self.confirm_warp_checked(enabled, controls, None)
    }

    /// 确认几何：初验与落档前两次检查候选，松手笔迹从确切确认头取得，不信任 UI 副本。
    ///
    /// # Errors
    /// 候选、激活或修订过期，普通保存尚未结算，控制值非法或条件写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "初验、规范对象构造与提交边界需要分别核对"
    )]
    pub fn confirm_warp_checked(
        &self,
        enabled: bool,
        controls: [f64; lumicraft_core::WARP_FEATURE_COUNT],
        expected_context: Option<(u64, u64, &str)>,
    ) -> Result<WarpConfirmWire, crate::ServiceError> {
        use std::time::{SystemTime, UNIX_EPOCH};
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        // 首次保存的方案标识可能仍需回填；实际身份在同一次权威读取中取得。
        let _ = self.variant_info();

        // 读候选与全部权威状态，随后释放锁再落事务。
        let base_version = self
            .warp_provider()
            .map_or_else(crate::warp_analysis::vision_version, |p| p.version());
        let provider_version = format!("{base_version}|source-coords.3|partial-geometry.1");
        let (
            candidate,
            binding,
            revision,
            variant_id,
            document,
            source_kind,
            versions,
            archive,
            expected,
            person_id,
        ) = {
            let state = lock(&self.state)?;
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(crate::ServiceError::Stale("frozen"));
            }
            let slot = lock(&self.warp_slot)?;
            let candidate = slot
                .candidate
                .as_ref()
                .filter(|set| {
                    set.ticket.activation == state.activation_id
                        && live_warp_key(&state, &provider_version).ok().as_ref() == Some(&set.key)
                })
                .cloned()
                .ok_or(crate::ServiceError::Stale("warp.candidates"))?;
            if expected_context.is_some_and(|(activation, revision, handle)| {
                activation != state.activation_id
                    || revision != ledger.revision()
                    || handle != candidate_handle(&candidate)
            }) {
                return Err(crate::ServiceError::Stale("warp.candidate_handle"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let session_source = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .source
                .clone();
            let document = ledger.confirmed().clone();
            let mut ids =
                document
                    .local_regions
                    .iter()
                    .filter_map(|region| match &region.geometry {
                        lumicraft_core::RegionGeometry::Person { object_id, .. }
                            if region.enabled =>
                        {
                            Some(object_id.clone())
                        }
                        _ => None,
                    });
            let person_id = ids
                .next()
                .ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
            if ids.next().is_some() {
                return Err(crate::ServiceError::Fault("warp.person_multiple"));
            }
            let archive = self
                .archive_handle()
                .ok_or(crate::ServiceError::Fault("archive.detached"))?;
            let binding = state
                .binding
                .clone()
                .ok_or(crate::ServiceError::Fault("archive.detached"))?;
            let archived = archive
                .variant_revision_token(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                )
                .map_err(crate::ServiceError::from)?;
            let expected = archived.map(|_| ledger.revision());
            let snapshot =
                lumicraft_io::snapshot_with_document(&session_source, &document, ledger.revision());
            let person_content_id = crate::person::resolve_person_attachment(self, &snapshot)?
                .map(|attachment| attachment.binding.reference().content_id.clone())
                .ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
            (
                candidate,
                binding,
                ledger.revision(),
                variant_id,
                document,
                session_source.source_kind(),
                snapshot.versions.clone(),
                archive,
                expected,
                (person_id, person_content_id),
            )
        };

        let object_id = format!(
            "warp-{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let stored = crate::archive::StoredWarpObject::new(
            &object_id,
            &candidate.object,
            &candidate.key.source_hex,
            &candidate.key.develop_key,
            candidate.key.source_size,
            &person_id.0,
            &person_id.1,
        );
        let strokes = document
            .warp
            .as_ref()
            .map_or_else(Vec::new, |slot| slot.strokes.clone());
        let mut effective = stored.object.clone();
        effective.controls = controls;
        effective.strokes.clone_from(&strokes);
        effective
            .compile()
            .map_err(|_| crate::ServiceError::Fault("warp.object"))?;

        let slot = WarpSlot {
            object_id: object_id.clone(),
            interpretation: stored.object.interpretation,
            person_object_id: person_id.0.clone(),
            enabled,
            controls,
            strokes,
        };
        let mut confirmed_doc = document.clone();
        confirmed_doc.warp = Some(slot.clone());
        confirmed_doc.schema = confirmed_doc.effective_schema();
        confirmed_doc.validate(candidate.key.source_size, source_kind)?;
        let save_versions = versions.for_document(&confirmed_doc);
        // 共享账本边界：旧保存尚未结算则拒绝本次确认。最后核对后才允许 DB 原子写，
        // 其间不能越过切换、替换候选或普通手势的权威状态边界。
        let saved = {
            let mut state = lock(&self.state)?;
            let mut slot = lock(&self.warp_slot)?;
            if state.activation_id != candidate.ticket.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || live_warp_key(&state, &provider_version).ok().as_ref() != Some(&candidate.key)
                || slot
                    .candidate
                    .as_ref()
                    .is_none_or(|active| active.ticket != candidate.ticket)
            {
                return Err(crate::ServiceError::Stale("warp.confirm_context"));
            }
            let ledger = state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?;
            if ledger.is_frozen() || ledger.revision() != revision || ledger.gesture_owned() {
                return Err(crate::ServiceError::Stale("warp.confirm_revision"));
            }
            if !self.queue.settle(std::time::Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(crate::ServiceError::Busy("warp.confirm_save"));
            }
            let source = state
                .session
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .source
                .clone();
            let snapshot =
                lumicraft_io::snapshot_with_document(&source, &confirmed_doc, revision + 1);
            snapshot.validate_params()?;
            let saved = archive.save_warp_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected,
                revision + 1,
                &confirmed_doc,
                &save_versions,
                &stored,
            )?;
            state
                .ledger
                .as_mut()
                .ok_or(crate::ServiceError::NoSession)?
                .publish_exact(confirmed_doc.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            slot.candidate = None;
            drop(slot);
            state.committed = Some(snapshot);
            self.queue
                .attach(binding.clone(), Some(saved.revision), variant_id.clone());
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        self.sync_preview_generations();
        Ok(WarpConfirmWire {
            object_id,
            revision: saved.revision,
            document: confirmed_doc,
        })
    }

    fn confirmed_person_object_for_warp(
        &self,
    ) -> Result<(String, crate::person::PersonAttachment), crate::ServiceError> {
        let state = lock(&self.state)?;
        let session_source = state
            .session
            .as_ref()
            .ok_or(crate::ServiceError::NoSession)?
            .source
            .clone();
        let document = state
            .ledger
            .as_ref()
            .ok_or(crate::ServiceError::NoSession)?
            .confirmed();
        let mut ids = document
            .local_regions
            .iter()
            .filter_map(|region| match &region.geometry {
                lumicraft_core::RegionGeometry::Person { object_id, .. } if region.enabled => {
                    Some(object_id.clone())
                }
                _ => None,
            });
        let Some(id) = ids.next() else {
            return Err(crate::ServiceError::Fault("warp.person_missing"));
        };
        if ids.next().is_some() {
            return Err(crate::ServiceError::Fault("warp.person_multiple"));
        }
        let snapshot = lumicraft_io::snapshot_with_document(
            &session_source,
            document,
            state
                .ledger
                .as_ref()
                .ok_or(crate::ServiceError::NoSession)?
                .revision(),
        );
        let person = crate::person::resolve_person_attachment(self, &snapshot)?
            .ok_or(crate::ServiceError::Fault("warp.person_missing"))?;
        Ok((id, person))
    }
}

fn live_warp_key(
    state: &crate::ServiceState,
    provider: &str,
) -> Result<lumicraft_core::AnalysisRequestKey, crate::ServiceError> {
    let session = state
        .session
        .as_ref()
        .ok_or(crate::ServiceError::NoSession)?;
    let ledger = state
        .ledger
        .as_ref()
        .ok_or(crate::ServiceError::NoSession)?;
    let document = ledger.confirmed();
    let changes = document
        .local_regions
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| {
            if let lumicraft_core::RegionGeometry::Person { object_id, .. } = &r.geometry {
                let mut coverage = r.clone();
                coverage.params = lumicraft_core::ParamSet::default();
                Some((object_id, coverage))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let [(id, coverage)] = changes.as_slice() else {
        return Err(crate::ServiceError::Stale("warp.person"));
    };
    let geometry =
        lumicraft_core::local::canonical_regions(std::slice::from_ref(coverage), false, false);
    let upstream =
        lumicraft_io::snapshot_with_document(&session.source, document, ledger.revision())
            .upstream_only();
    upstream.validate_params()?;
    // 确认人物对象不可变，ID 锁定有效原始对象；修边实际规范值另入键。
    let mut key = analysis::canonical_request(
        upstream.source.as_hex(),
        &upstream.develop_key(),
        session.source.effective_size,
        &format!(
            "{provider}|person={id}|coverage={}",
            lumicraft_core::digest(&[geometry])
        ),
    );
    key.result_type = "warp.geometry.v1".to_string();
    Ok(key)
}

/// 原始点和控制中心须由同一份实际确认覆盖支撑。局部调色为零不会禁止归属；
/// 修边按实际笔序生效，但不能用补画在全无原始人物证据处伪造归属。
#[allow(
    clippy::cast_possible_truncation,
    reason = "归一化点按有界源大小换算到覆盖图像素"
)]
fn restrict_to_confirmed_person(
    object: &mut lumicraft_core::WarpObject,
    observations: &[crate::warp_analysis::WarpObservation],
    size: (u32, u32),
    regions: &[lumicraft_core::LocalRegion],
    person: &crate::person::PersonAttachment,
) -> Result<(), crate::ServiceError> {
    use crate::warp_analysis::{
        P_JAW, P_LEFT_EYE, P_LEFT_HIP, P_LEFT_SHOULDER, P_LIPS, P_NOSE, P_RIGHT_EYE, P_RIGHT_HIP,
        P_RIGHT_SHOULDER,
    };
    use lumicraft_core::WarpFeature;
    let reference = person.binding.reference();
    let strokes = regions
        .iter()
        .find_map(|r| match &r.geometry {
            lumicraft_core::RegionGeometry::Person { object_id, strokes }
                if r.enabled && *object_id == reference.object_id =>
            {
                Some(strokes)
            }
            _ => None,
        })
        .ok_or(crate::ServiceError::Stale("warp.person"))?;
    let coverage = person.binding.coverage();
    let inside = |x: f64, y: f64| {
        let (x, y) = (x as f32, y as f32);
        let raw = coverage.weight_at(x, y);
        raw >= 0.5 && lumicraft_core::local::compose_strokes_from(raw, strokes, x, y) >= 0.5
    };
    let owns = |part| {
        observations
            .iter()
            .find(|o| o.part == part)
            .is_some_and(|o| inside(o.x * f64::from(size.0), (1.0 - o.y) * f64::from(size.1)))
    };
    object.anchors.retain(|anchor| {
        let parts: &[u32] = match anchor.feature {
            WarpFeature::EyeSize => &[P_LEFT_EYE, P_RIGHT_EYE],
            WarpFeature::NoseWidth => &[P_LEFT_EYE, P_RIGHT_EYE, P_NOSE],
            WarpFeature::MouthWidth => &[P_LEFT_EYE, P_RIGHT_EYE, P_LIPS],
            WarpFeature::JawWidth => &[P_LEFT_EYE, P_RIGHT_EYE, P_JAW],
            WarpFeature::WaistWidth => {
                &[P_LEFT_SHOULDER, P_RIGHT_SHOULDER, P_LEFT_HIP, P_RIGHT_HIP]
            }
        };
        inside(anchor.center.x, anchor.center.y) && parts.iter().copied().all(owns)
    });
    if object.anchors.is_empty() {
        return Err(crate::ServiceError::Fault("warp.person_ownership"));
    }
    Ok(())
}

fn candidate_handle(set: &WarpCandidateSet) -> String {
    format!(
        "{}:{}:{}",
        set.ticket.activation,
        set.ticket.generation,
        set.key.identity()
    )
}

fn candidate_wire(
    set: &WarpCandidateSet,
    key: &lumicraft_core::AnalysisRequestKey,
) -> WarpDetectionWire {
    let anchors = set
        .object
        .anchors
        .iter()
        .map(|anchor| WarpAnchorWire {
            feature: feature_name(anchor.feature).to_string(),
            x: anchor.center.x,
            y: anchor.center.y,
            inner: anchor.inner,
            outer: anchor.outer,
        })
        .collect();
    WarpDetectionWire {
        candidates: vec![WarpCandidateWire {
            handle: candidate_handle(set),
            anchors,
        }],
        reason: String::new(),
        provider: key.provider_version.clone(),
        key: key.identity(),
    }
}

fn feature_name(feature: lumicraft_core::WarpFeature) -> &'static str {
    use lumicraft_core::WarpFeature;
    match feature {
        WarpFeature::EyeSize => "eyeSize",
        WarpFeature::NoseWidth => "noseWidth",
        WarpFeature::MouthWidth => "mouthWidth",
        WarpFeature::JawWidth => "jawWidth",
        WarpFeature::WaistWidth => "waistWidth",
    }
}
