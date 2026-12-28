//! V3-11 · 固定颜色／亮度范围的服务层：从显影底图生成候选、确认入档、解析附件。
//!
//! 普通图固定走 0 EV 显影底图取样（与用户曝光脱钩）；RAW 使用当前有效显影（设计 §3 / 审阅 R2）。
//! V4-16：候选绑定请求代次、激活、确认基线修订、目标蒙版／组成区与显影前缀；采用时
//! 在同一档库事务内写入范围对象、新修订与历史，失败保留上一完整修订；确认回执丢失可
//! 按原请求身份查询已接纳结算。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    AnalysisRequestKey, ColorRangeRule, CoverageMap, CoverageRect, LuminanceRangeRule,
    RANGE_GEOMETRY_VERSION, RANGE_MAX_SAMPLES, RANGE_OBJECT_SCHEMA_VERSION, RangeKind,
    RangeObjectBinding, RangeObjectRef, RangeRecipe,
};
use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::analysis::canonical_request;
use crate::archive::{HistoryPosition, HistoryStepRecord, StoredRangeObject};
use crate::error::ServiceError;

/// 范围选择规则的序列化形式；前端传规则，服务按类型求值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RangeRuleWire {
    Color {
        sample_rgb: [f32; 3],
        hue_width: f32,
        softness: f32,
        chroma_gate: bool,
    },
    Luminance {
        low: f32,
        high: f32,
        soft_low: f32,
        soft_high: f32,
    },
}

impl RangeRuleWire {
    fn kind(&self) -> RangeKind {
        match self {
            Self::Color { .. } => RangeKind::Color,
            Self::Luminance { .. } => RangeKind::Luminance,
        }
    }

    /// 规则输入校验：空值、非法与倒置在服务侧同样拒绝。
    ///
    /// # Errors
    ///
    /// 数值非有限、色相范围越界或亮度区间倒置／为负。
    pub fn validate(&self) -> Result<(), ServiceError> {
        let code = match self {
            Self::Color {
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
            } => ColorRangeRule {
                sample_rgb: *sample_rgb,
                hue_width: *hue_width,
                softness: *softness,
                chroma_gate: *chroma_gate,
            }
            .validate(),
            Self::Luminance {
                low,
                high,
                soft_low,
                soft_high,
            } => LuminanceRangeRule {
                low: *low,
                high: *high,
                soft_low: *soft_low,
                soft_high: *soft_high,
            }
            .validate(),
        };
        code.map_err(|reason| {
            ServiceError::Fault(match reason {
                "range.rule_not_finite" => "range.rule_not_finite",
                "range.rule_version" => "range.rule_version",
                _ => "range.rule_range",
            })
        })
    }

    /// 规则内容摘要串，进入候选请求键的 provider 字段以便过期候选失效。
    fn signature(&self) -> String {
        match self {
            Self::Color {
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
            } => format!(
                "color:{},{},{},{},{},{}",
                sample_rgb[0].to_bits(),
                sample_rgb[1].to_bits(),
                sample_rgb[2].to_bits(),
                hue_width.to_bits(),
                softness.to_bits(),
                u8::from(*chroma_gate)
            ),
            Self::Luminance {
                low,
                high,
                soft_low,
                soft_high,
            } => format!(
                "luma:{},{},{},{}",
                low.to_bits(),
                high.to_bits(),
                soft_low.to_bits(),
                soft_high.to_bits()
            ),
        }
    }

    /// 随组成区保存的规则记录（颜色带取样点）。
    fn recipe(&self, sample: Option<[f32; 2]>) -> Result<RangeRecipe, ServiceError> {
        match self {
            Self::Color {
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
            } => {
                let point = sample.ok_or(ServiceError::Fault("range.sample_missing"))?;
                Ok(RangeRecipe::color(
                    point,
                    &ColorRangeRule {
                        sample_rgb: *sample_rgb,
                        hue_width: *hue_width,
                        softness: *softness,
                        chroma_gate: *chroma_gate,
                    },
                ))
            }
            Self::Luminance {
                low,
                high,
                soft_low,
                soft_high,
            } => Ok(RangeRecipe::luminance(&LuminanceRangeRule {
                low: *low,
                high: *high,
                soft_low: *soft_low,
                soft_high: *soft_high,
            })),
        }
    }
}

/// 显影底图取色回执：线性工作 RGB、显示色样与近灰判定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeSampleWire {
    pub x: u32,
    pub y: u32,
    pub source_size: (u32, u32),
    /// 显影底图上的线性工作 RGB（规则样本）。
    pub sample_rgb: [f32; 3],
    /// 转 sRGB 显示的 8 位色样例。
    pub display_rgb: [u8; 3],
    pub near_gray: bool,
}

/// 生成候选的遥测回执，供右栏展示与原覆盖对照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeCandidateWire {
    pub request_id: String,
    pub kind: RangeKind,
    /// 生成时的显影前缀（追溯用，不进已确认对象校验）。
    pub develop_prefix: String,
    pub revision: u64,
    pub mask_id: u32,
    /// 既有组成区 ID；`None` 表示采用时新建组件。
    pub component_id: Option<u32>,
    pub width: u32,
    pub height: u32,
    pub source_size: (u32, u32),
    /// 覆盖栅格是否按源比例缩到可存上限以下。
    pub reduced: bool,
    pub rect: CoverageRect,
    /// 候选内容摘要，确认时按它核对，防止确认到另一份候选。
    pub content_id: String,
    /// 近灰样本提示：改用亮度或换取样点（该次不能采用为颜色范围）。
    pub near_gray_sample: bool,
}

/// 确认回执：调用方据此把范围组件挂到蒙版并走正常提交（自动/人物等其他对象共用）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeConfirmWire {
    pub object_id: String,
    pub develop_prefix: String,
    pub content_id: String,
}

/// V4-16：范围候选采用回执：落成的修订与组件身份。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeAdoptWire {
    pub request_id: String,
    pub object_id: String,
    pub develop_prefix: String,
    pub content_id: String,
    pub revision: u64,
    pub mask_id: u32,
    pub component_id: u32,
}

/// 范围候选请求：绑定激活、确认基线、请求代次与目标组成区。
#[derive(Debug, Clone, PartialEq)]
pub struct RangeCandidateRequest {
    pub request_id: String,
    pub activation: u64,
    /// 候选所依据的确认基线修订。
    pub revision: u64,
    pub mask_id: u32,
    /// `Some(id)` 替换指定组成区；`None` 在蒙版末尾新建组件。
    pub component_id: Option<u32>,
    pub rule: RangeRuleWire,
    /// 颜色样本的源网格位置（亮度规则忽略）。
    pub sample: Option<[f32; 2]>,
}

/// 采用范围候选的请求：携带用户所见的同一身份与目标。
#[derive(Debug, Clone, PartialEq)]
pub struct RangeConfirmRequest {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub mask_id: u32,
    pub component_id: Option<u32>,
}

/// 生成候选后暂存在服务内的候选；确认消费后清槽。
#[derive(Debug, Clone)]
pub(crate) struct RangeCandidate {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub source_hex: String,
    pub source_size: (u32, u32),
    pub develop_prefix: String,
    pub mask_id: u32,
    pub component_id: Option<u32>,
    pub recipe: RangeRecipe,
    pub wire: RangeCandidateWire,
    pub coverage: CoverageMap,
}

/// 范围候选覆盖预览：RGBA 网格 + 覆盖矩形（源像素），供画布对照。
#[derive(Debug, Clone)]
pub struct RangeCandidatePreview {
    pub request_id: String,
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rect_x0: u32,
    pub rect_y0: u32,
    pub rect_x1: u32,
    pub rect_y1: u32,
}

/// 范围对象 ID 的进程内单调源（与时间组合成唯一 ID）。
static RANGE_OBJECT_SEQ: AtomicU64 = AtomicU64::new(1);

/// 采用结算记录：回执丢失时按原请求身份查回同一结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeAdoptSettlement {
    pub wire: RangeAdoptWire,
    pub activation: u64,
}

/// 候选生成时使用的显影底图快照与键。
struct RangeBase {
    key: AnalysisRequestKey,
    image: Arc<crate::cache::CachedImage>,
    size: (u32, u32),
}

/// 等待在途首次保存落定，避免并发高负载下把尚未完成的保存误报为采用失败。
/// 保存失败仍立即拒绝，不放宽失败语义。
fn settle_save_queue(
    queue: &crate::save::SaveQueue,
    binding: &crate::SourceBinding,
    revision: u64,
) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1200);
    loop {
        if queue.failed_for_binding(binding, revision).is_some() {
            return false;
        }
        if queue.settle(std::time::Duration::ZERO) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn rule_canonical_version(rule: &RangeRuleWire) -> u32 {
    match rule {
        RangeRuleWire::Color { .. } => lumicraft_core::COLOR_RANGE_RULE_VERSION,
        RangeRuleWire::Luminance { .. } => lumicraft_core::LUMINANCE_RANGE_RULE_VERSION,
    }
}

/// 候选栅格尺寸：全源像素格超出可存上限时按源比例生成有界格。
fn range_grid_size(sw: u32, sh: u32) -> (u32, u32, bool) {
    let total = u64::from(sw) * u64::from(sh);
    if total <= RANGE_MAX_SAMPLES {
        return (sw, sh, false);
    }
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "源尺寸远小于 f64 精度上限，缩放后的网格边长为正且落在源尺寸内"
    )]
    let scale = (RANGE_MAX_SAMPLES as f64 / total as f64).sqrt();
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "同上：floor 后的网格边长至少为 1"
    )]
    let gw = ((f64::from(sw) * scale).floor() as u32).max(1);
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "同上：floor 后的网格边长至少为 1"
    )]
    let gh = ((f64::from(sh) * scale).floor() as u32).max(1);
    (gw, gh, true)
}

/// 在显影底图上按源坐标双线性取样（用于缩格后的格点与真实点击像素读取）。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "图像尺寸受工作预算约束，远小于 2^24；坐标钳到有效范围"
)]
fn sample_working(image: &lumicraft_core::WorkingImage, x: f32, y: f32) -> [f32; 4] {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "图像尺寸受工作预算约束，远小于 2^24；坐标钳到有效范围"
    )]
    let max_x = image.width().saturating_sub(1) as f32;
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "同上：y 轴同理由工作图上界钳制"
    )]
    let max_y = image.height().saturating_sub(1) as f32;
    let px = (x - 0.5).clamp(0.0, max_x);
    let py = (y - 0.5).clamp(0.0, max_y);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "px/py 已钳在有效像素范围内，floor 后为非负整数"
    )]
    let x0 = px.floor() as u32;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "px/py 已钳在有效像素范围内，floor 后为非负整数"
    )]
    let y0 = py.floor() as u32;
    let x1 = (x0 + 1).min(image.width().saturating_sub(1));
    let y1 = (y0 + 1).min(image.height().saturating_sub(1));
    let tx = px - x0 as f32;
    let ty = py - y0 as f32;
    let p00 = image.pixel(x0, y0).unwrap_or([0.0; 4]);
    let p10 = image.pixel(x1, y0).unwrap_or([0.0; 4]);
    let p01 = image.pixel(x0, y1).unwrap_or([0.0; 4]);
    let p11 = image.pixel(x1, y1).unwrap_or([0.0; 4]);
    let mut out = [0.0f32; 4];
    for (i, value) in out.iter_mut().enumerate() {
        let top = p00[i] * (1.0 - tx) + p10[i] * tx;
        let bottom = p01[i] * (1.0 - tx) + p11[i] * tx;
        *value = top * (1.0 - ty) + bottom * ty;
    }
    out
}

impl EditorService {
    /// 从生成覆盖的同一份显影底图读真实点的线性工作 RGB。
    ///
    /// 普通图走 0 EV 显影底图；RAW 使用当前有效显影。全透明或越界像素不可取样。
    ///
    /// # Errors
    ///
    /// 无会话、取点超出源尺寸、像素透明或预算不足。
    pub fn sample_range_color_at(&self, x: u32, y: u32) -> Result<RangeSampleWire, ServiceError> {
        let base = self.range_base()?;
        if x >= base.size.0 || y >= base.size.1 {
            return Err(ServiceError::Fault("range.sample_outside"));
        }
        let pixel = base
            .image
            .image
            .pixel(x, y)
            .ok_or(ServiceError::Fault("range.sample_outside"))?;
        if pixel[3] <= 0.0 {
            return Err(ServiceError::Fault("range.sample_transparent"));
        }
        let sample_rgb = [pixel[0], pixel[1], pixel[2]];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "sRGB 显示色已钳到 0..1，乘 255 后 cast 安全"
        )]
        let display_rgb = [0, 1, 2].map(|channel| {
            (lumicraft_core::srgb_encode(sample_rgb[channel].clamp(0.0, 1.0)) * 255.0).round() as u8
        });
        Ok(RangeSampleWire {
            x,
            y,
            source_size: base.size,
            sample_rgb,
            display_rgb,
            near_gray: ColorRangeRule::rgb_near_gray(sample_rgb),
        })
    }

    fn range_base(&self) -> Result<RangeBase, ServiceError> {
        let (source, bytes, snapshot) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (session.source().clone(), session.verified()?, snapshot)
        };
        let mut snapshot = snapshot;
        // 普通图固定用 0 EV 显影底图；RAW 保留当前有效显影。
        if snapshot.source_kind == lumicraft_core::SourceKind::Ordinary {
            snapshot.params.remove_many(&["exposure.ev".to_string()]);
        }
        let upstream = snapshot.upstream_only();
        upstream.validate_params()?;
        let mut key = canonical_request(
            upstream.source.as_hex(),
            &upstream.develop_key(),
            source.effective_size,
            "manual-range",
        );
        key.result_type = "manual.range".to_string();
        let plan =
            lumicraft_core::RenderPlan::compile(&upstream, lumicraft_core::RenderTarget::Full)?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("range.develop"));
        }
        let working = self.working_for(&source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("range.source_size"));
        }
        Ok(RangeBase {
            key,
            image: working,
            size,
        })
    }

    /// 读取当前范围候选的覆盖权重作预览（青色=权重）。不写编辑、不进存档。
    /// 无候选或请求代次不符时返回空预览，前端据此清空。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "覆盖权重已钳到 0..1，乘 255 后 cast 安全"
    )]
    pub fn range_candidate_preview(
        &self,
        request_id: Option<&str>,
    ) -> Option<RangeCandidatePreview> {
        let slot = crate::batch_export::lock(&self.range_slot).ok()?;
        let candidate = slot.as_ref()?;
        if let Some(wanted) = request_id
            && candidate.request_id != wanted
        {
            return None;
        }
        let cov = &candidate.coverage;
        let (width, height) = (cov.width(), cov.height());
        if width == 0 || height == 0 {
            return None;
        }
        let rect = cov.rect();
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for &weight in cov.samples() {
            let w = weight.clamp(0.0, 1.0);
            let a = (w * 255.0).round() as u8;
            rgba.extend_from_slice(&[0, 200, 235, a]);
        }
        Some(RangeCandidatePreview {
            request_id: candidate.request_id.clone(),
            rgba,
            width,
            height,
            rect_x0: rect.x0,
            rect_y0: rect.y0,
            rect_x1: rect.x1,
            rect_y1: rect.y1,
        })
    }

    /// 从当前显影底图按规则生成范围候选；不写编辑、不进存档。
    ///
    /// 候选绑定照片源、激活、确认基线修订、目标蒙版／组成区与请求代次；
    /// 任何依赖变化后采用都会被拒绝。
    ///
    /// # Errors
    ///
    /// 无会话、规则非法、基线过期、目标不存在、预算不足或候选代次失效。
    #[allow(
        clippy::too_many_lines,
        clippy::needless_pass_by_value,
        reason = "取样按规则展开、缩格、逐类型求值与候选封装集中一处，请求只读不消费"
    )]
    pub fn request_range_candidate(
        &self,
        req: RangeCandidateRequest,
    ) -> Result<RangeCandidateWire, ServiceError> {
        req.rule.validate()?;
        if req.request_id.is_empty() {
            return Err(ServiceError::Fault("range.request_id"));
        }
        let generation = {
            *crate::batch_export::lock(&self.range_active)? = Some(req.request_id.clone());
            self.range_generation.fetch_add(1, Ordering::SeqCst) + 1
        };
        let recipe = req.rule.recipe(req.sample)?;
        recipe
            .validate()
            .map_err(|_| ServiceError::Fault("range.rule_range"))?;
        let base = self.range_base()?;
        // 绑定确认基线、激活与目标：确认前任何依赖实际变化都使候选失效。
        {
            let state = crate::batch_export::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if state.activation_id != req.activation || ledger.revision() != req.revision {
                return Err(ServiceError::Stale("range.baseline"));
            }
            if ledger.gesture_owned() || ledger.has_draft() {
                return Err(ServiceError::Stale("range.baseline"));
            }
            let mask = ledger
                .confirmed()
                .manual_masks
                .as_ref()
                .and_then(|seg| seg.masks.iter().find(|mask| mask.id == req.mask_id))
                .ok_or(ServiceError::Fault("range.target_missing"))?;
            if let Some(component_id) = req.component_id {
                let component = mask
                    .components
                    .iter()
                    .find(|component| component.id == component_id)
                    .ok_or(ServiceError::Fault("range.target_missing"))?;
                let matches = matches!(
                    (&component.geometry, req.rule.kind()),
                    (
                        lumicraft_core::ComponentGeometry::ColorRange { .. },
                        RangeKind::Color
                    ) | (
                        lumicraft_core::ComponentGeometry::LuminanceRange { .. },
                        RangeKind::Luminance
                    )
                );
                if !matches {
                    return Err(ServiceError::Fault("range.target_kind"));
                }
            } else if mask.components.len() >= lumicraft_core::MAX_MASK_COMPONENTS {
                return Err(ServiceError::Fault("range.component_limit"));
            }
        }
        let mut key = base.key.clone();
        key.provider_version = format!(
            "manual-range-{}-{}",
            rule_canonical_version(&req.rule),
            req.rule.signature()
        );
        key.result_type = req.rule.kind().result_type().to_string();
        let (sw, sh) = base.size;
        let (gw, gh, reduced) = range_grid_size(sw, sh);
        // 预算不足则保留原范围，可稍后重试（先租后算）。
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(gw) * u64::from(gh) * 8 + 64 * 1024,
        )?;
        let samples = match &req.rule {
            RangeRuleWire::Color {
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
            } => {
                let spec = ColorRangeRule {
                    sample_rgb: *sample_rgb,
                    hue_width: *hue_width,
                    softness: *softness,
                    chroma_gate: *chroma_gate,
                };
                range_samples(
                    gw,
                    gh,
                    sw,
                    sh,
                    &base.image.image,
                    |px| spec.weight(px),
                    &|| {
                        use std::sync::atomic::Ordering;
                        self.range_generation.load(Ordering::SeqCst) != generation
                    },
                )?
            }
            RangeRuleWire::Luminance {
                low,
                high,
                soft_low,
                soft_high,
            } => {
                let spec = LuminanceRangeRule {
                    low: *low,
                    high: *high,
                    soft_low: *soft_low,
                    soft_high: *soft_high,
                };
                range_samples(
                    gw,
                    gh,
                    sw,
                    sh,
                    &base.image.image,
                    |px| spec.weight(px),
                    &|| {
                        use std::sync::atomic::Ordering;
                        self.range_generation.load(Ordering::SeqCst) != generation
                    },
                )?
            }
        };
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: sw,
            y1: sh,
        };
        let object_version = rule_canonical_version(&req.rule);
        let coverage = lumicraft_core::build_range_coverage(
            &RangeObjectRef {
                object_id: String::new(),
                kind: req.rule.kind(),
                schema: RANGE_OBJECT_SCHEMA_VERSION,
                source_hex: base.key.source_hex.clone(),
                source_size: base.size,
                rect,
                width: gw,
                height: gh,
                content_id: String::new(),
                geometry_interpretation: RANGE_GEOMETRY_VERSION,
                object_version,
            },
            gw,
            gh,
            samples.into(),
        )
        .map_err(|_| ServiceError::Fault("range.coverage"))?;
        let near_gray = matches!(
            &req.rule,
            RangeRuleWire::Color { sample_rgb, .. } if ColorRangeRule::rgb_near_gray(*sample_rgb)
        );
        let wire = RangeCandidateWire {
            request_id: req.request_id.clone(),
            kind: req.rule.kind(),
            develop_prefix: key.develop_key.clone(),
            revision: req.revision,
            mask_id: req.mask_id,
            component_id: req.component_id,
            width: gw,
            height: gh,
            source_size: base.size,
            reduced,
            rect,
            content_id: coverage.content_id().to_string(),
            near_gray_sample: near_gray,
        };
        let activation = crate::batch_export::lock(&self.state)?.activation_id;
        if activation != req.activation {
            return Err(ServiceError::Stale("range.baseline"));
        }
        {
            let active = crate::batch_export::lock(&self.range_active)?;
            if active.as_deref() != Some(req.request_id.as_str()) {
                return Err(ServiceError::Cancelled("range.cancelled"));
            }
        }
        *crate::batch_export::lock(&self.range_slot)? = Some(RangeCandidate {
            request_id: req.request_id.clone(),
            activation,
            revision: req.revision,
            source_hex: base.key.source_hex.clone(),
            source_size: base.size,
            develop_prefix: key.develop_key.clone(),
            mask_id: req.mask_id,
            component_id: req.component_id,
            recipe,
            wire: wire.clone(),
            coverage,
        });
        Ok(wire)
    }

    /// 取消指定代次（或当前激活代）的候选；只清匹配的那一份，不影响更新候选。
    ///
    /// # Errors
    ///
    /// 状态锁不可用。
    pub fn cancel_range_candidate(
        &self,
        request_id: Option<&str>,
        activation: Option<u64>,
    ) -> Result<bool, ServiceError> {
        let mut slot = crate::batch_export::lock(&self.range_slot)?;
        let matched = slot.as_ref().is_some_and(|candidate| {
            request_id.is_none_or(|id| candidate.request_id == id)
                && activation.is_none_or(|value| candidate.activation == value)
        });
        if matched {
            *slot = None;
        }
        drop(slot);
        // 正在后台求值的同一代次请求：取消或新请求可让其提前停止并回收租约。
        let mut active = crate::batch_export::lock(&self.range_active)?;
        let computing = active.as_ref().is_some_and(|id| {
            request_id.is_none_or(|wanted| id == wanted)
                && activation.is_none_or(|value| {
                    crate::batch_export::lock(&self.state)
                        .is_ok_and(|state| state.activation_id == value)
                })
        });
        if computing {
            *active = None;
            self.range_generation.fetch_add(1, Ordering::SeqCst);
        }
        Ok(matched || computing)
    }

    /// 采用当前候选：一次事务写入范围对象、引用它的修订与历史，成功后发布确认状态。
    ///
    /// 失败保留上一完整修订；回执丢失时按原请求身份查询已接纳结算。
    ///
    /// # Errors
    ///
    /// 无候选、身份／基线／目标不符、账本冻结、存档写失败或预算忙碌。
    #[allow(
        clippy::too_many_lines,
        clippy::needless_pass_by_value,
        reason = "采用需在同一处核对身份、组装文档、写对象与历史；请求逐字段核对读取"
    )]
    pub fn confirm_range_candidate(
        &self,
        req: RangeConfirmRequest,
    ) -> Result<RangeAdoptWire, ServiceError> {
        self.confirm_range_candidate_inner(req, None)
    }

    /// 带完整确认上下文的采用：在写入边界统一核对工作区、照片、版本、激活、基线与令牌。
    ///
    /// # Errors
    ///
    /// 同 [`Self::confirm_range_candidate`]；上下文任一身份或基线不符返回 `service.stale.*`。
    pub fn confirm_range_candidate_checked(
        &self,
        req: RangeConfirmRequest,
        ctx: &crate::confirm::ConfirmContext,
    ) -> Result<RangeAdoptWire, ServiceError> {
        let mut merged = ctx.clone();
        if let Some(activation) = ctx.activation
            && activation != req.activation
        {
            return Err(ServiceError::Stale("activation"));
        }
        if let Some(revision) = ctx.revision
            && revision != req.revision
        {
            return Err(ServiceError::Stale("revision"));
        }
        merged.activation = Some(req.activation);
        merged.revision = Some(req.revision);
        self.confirm_range_candidate_inner(req, Some(&merged))
    }

    #[allow(
        clippy::too_many_lines,
        clippy::needless_pass_by_value,
        reason = "采用需在同一处核对身份、组装文档、写对象与历史；请求逐字段核对读取"
    )]
    fn confirm_range_candidate_inner(
        &self,
        req: RangeConfirmRequest,
        confirm: Option<&crate::confirm::ConfirmContext>,
    ) -> Result<RangeAdoptWire, ServiceError> {
        if let Some(settled) = self.find_range_adopt(&req.request_id, Some(req.activation)) {
            return Ok(settled.wire);
        }
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            crate::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let (
            candidate,
            source,
            revision,
            variant_id,
            document,
            versions,
            previous,
            export,
            binding,
            archive,
            expected_token,
        ) = {
            let state = crate::batch_export::lock(&self.state)?;
            let slot = crate::batch_export::lock(&self.range_slot)?;
            let candidate = slot
                .as_ref()
                .filter(|candidate| {
                    candidate.request_id == req.request_id
                        && candidate.activation == req.activation
                        && candidate.revision == req.revision
                        && candidate.mask_id == req.mask_id
                        && candidate.component_id == req.component_id
                })
                .cloned()
                .ok_or(ServiceError::Stale("range.candidate"))?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != req.revision
                || ledger.gesture_owned()
                || ledger.has_draft()
            {
                return Err(ServiceError::Stale("range.adopt_revision"));
            }
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            // 先等已确认修订落定再读方案头：否则后台首存与本次采用交错时，
            // 空方案标识会被当成无档首存，插入冲突被误报为基线过期。
            if !settle_save_queue(&self.queue, &binding, req.revision) {
                return Err(ServiceError::Busy("range.adopt_save"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let expected_token = archive.variant_revision_token(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
            )?;
            let source = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source()
                .clone();
            let previous = ledger.confirmed_record().clone();
            let export = ledger.history_export();
            if let Some(confirm) = confirm {
                self.validate_confirm_locked(&state, confirm)?;
            }
            (
                candidate,
                source,
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                ledger.confirmed_record().versions.clone(),
                previous,
                export,
                binding,
                archive,
                expected_token,
            )
        };
        // 组装新文档：只改目标组成区（或追加），保留其余蒙版、工具与局部参数。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "range-{nanos:016x}-{}",
            RANGE_OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let mut confirmed = document.clone();
        let placed_component;
        {
            let segment = confirmed
                .manual_masks
                .as_mut()
                .ok_or(ServiceError::Fault("range.target_missing"))?;
            let mask = segment
                .masks
                .iter_mut()
                .find(|mask| mask.id == candidate.mask_id)
                .ok_or(ServiceError::Fault("range.target_missing"))?;
            let geometry = match candidate.wire.kind {
                RangeKind::Color => lumicraft_core::ComponentGeometry::ColorRange {
                    object_id: object_id.clone(),
                    develop_prefix: candidate.develop_prefix.clone(),
                    recipe: Some(candidate.recipe.clone()),
                },
                RangeKind::Luminance => lumicraft_core::ComponentGeometry::LuminanceRange {
                    object_id: object_id.clone(),
                    develop_prefix: candidate.develop_prefix.clone(),
                    recipe: Some(candidate.recipe.clone()),
                },
                RangeKind::Auto(_) => return Err(ServiceError::Fault("range.target_kind")),
            };
            if let Some(component_id) = candidate.component_id {
                let component = mask
                    .components
                    .iter_mut()
                    .find(|component| component.id == component_id)
                    .ok_or(ServiceError::Fault("range.target_missing"))?;
                let matches = matches!(
                    (&component.geometry, &geometry),
                    (
                        lumicraft_core::ComponentGeometry::ColorRange { .. },
                        lumicraft_core::ComponentGeometry::ColorRange { .. }
                    ) | (
                        lumicraft_core::ComponentGeometry::LuminanceRange { .. },
                        lumicraft_core::ComponentGeometry::LuminanceRange { .. }
                    )
                );
                if !matches {
                    return Err(ServiceError::Fault("range.target_kind"));
                }
                component.geometry = geometry;
                placed_component = component.id;
            } else {
                if mask.components.len() >= lumicraft_core::MAX_MASK_COMPONENTS {
                    return Err(ServiceError::Fault("range.component_limit"));
                }
                let id = mask
                    .components
                    .iter()
                    .map(|component| component.id)
                    .max()
                    .unwrap_or(0)
                    + 1;
                mask.components.push(lumicraft_core::MaskComponent {
                    id,
                    enabled: true,
                    blend: lumicraft_core::BlendOp::Add,
                    inverted: false,
                    geometry,
                });
                placed_component = id;
            }
        }
        confirmed.schema = confirmed.effective_schema();
        let source_kind = source.source_kind();
        confirmed.validate(candidate.source_size, source_kind)?;
        let save_versions = versions.for_document(&confirmed);
        let reference = RangeObjectRef {
            object_id: object_id.clone(),
            kind: candidate.wire.kind,
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: candidate.source_hex.clone(),
            source_size: candidate.source_size,
            rect: candidate.wire.rect,
            width: candidate.wire.width,
            height: candidate.wire.height,
            content_id: candidate.coverage.content_id().to_string(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: match candidate.wire.kind {
                RangeKind::Luminance => lumicraft_core::LUMINANCE_RANGE_RULE_VERSION,
                _ => lumicraft_core::COLOR_RANGE_RULE_VERSION,
            },
        };
        let stored = StoredRangeObject::new(reference, &candidate.coverage);
        // 预测采用后的历史：新确认步 + 旧当前与撤销栈；redo 清空。
        let new_step_id = format!("s{}", export.next_step);
        let mut steps: Vec<HistoryStepRecord> = vec![HistoryStepRecord {
            step_id: new_step_id.clone(),
            revision: revision + 1,
            document: confirmed.clone(),
            versions: save_versions.clone(),
            content_key: confirmed.content_key(),
        }];
        let mut seen = std::collections::BTreeSet::new();
        seen.insert(new_step_id.clone());
        let mut push_step = |record: &crate::gesture::RevisionRecord| {
            if seen.insert(record.step_id.clone()) {
                steps.push(HistoryStepRecord {
                    step_id: record.step_id.clone(),
                    revision: record.revision,
                    document: record.document.clone(),
                    versions: record.versions.clone(),
                    content_key: record.content_key.clone(),
                });
            }
        };
        push_step(&previous);
        for record in &export.undo {
            push_step(record);
        }
        let mut undo: Vec<String> = export
            .undo
            .iter()
            .map(|record| record.step_id.clone())
            .collect();
        undo.push(export.current_step_id.clone());
        let overflow = undo.len().saturating_sub(crate::gesture::MAX_UNDO_HISTORY);
        undo.drain(..overflow);
        let position = HistoryPosition {
            current_step_id: new_step_id,
            undo,
            redo: Vec::new(),
            next_step: export.next_step.saturating_add(1),
        };
        let saved = {
            let mut state = crate::batch_export::lock(&self.state)?;
            let candidate_slot = crate::batch_export::lock(&self.range_slot)?;
            if state.activation_id != candidate.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || !candidate_slot.as_ref().is_some_and(|active| {
                    active.request_id == candidate.request_id
                        && active.activation == candidate.activation
                })
            {
                return Err(ServiceError::Stale("range.adopt_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.has_draft()
                || ledger.confirmed() != &document
            {
                return Err(ServiceError::Stale("range.adopt_revision"));
            }
            if let Some(confirm) = confirm {
                self.validate_confirm_locked(&state, confirm)?;
            }
            if !settle_save_queue(&self.queue, &binding, revision) {
                return Err(ServiceError::Busy("range.adopt_save"));
            }
            let saved = archive
                .save_range_adopt_confirmation(
                    &binding,
                    (!variant_id.is_empty()).then_some(variant_id.as_str()),
                    expected_token.as_ref().map(|_| revision),
                    revision + 1,
                    &confirmed,
                    &save_versions,
                    &stored,
                    Some((&steps, &position)),
                )
                .map_err(|_| ServiceError::Stale("range.adopt_revision"))?;
            let snapshot =
                lumicraft_io::snapshot_with_document(&source, &confirmed, saved.revision);
            snapshot.validate_params()?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            ledger.set_versions(save_versions);
            ledger.publish_exact(confirmed, saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            drop(candidate_slot);
            state.committed = Some(snapshot);
            self.queue.attach(binding, Some(saved.revision), variant_id);
            saved
        };
        // 成功后清候选并记录可按原请求查回的结算。
        *crate::batch_export::lock(&self.range_slot)? = None;
        self.sync_preview_generations();
        let wire = RangeAdoptWire {
            request_id: candidate.request_id.clone(),
            object_id,
            develop_prefix: candidate.develop_prefix.clone(),
            content_id: candidate.wire.content_id.clone(),
            revision: saved.revision,
            mask_id: candidate.mask_id,
            component_id: placed_component,
        };
        if let Ok(mut log) = self.range_adopt_log.lock() {
            if log.len() >= 32 {
                log.remove(0);
            }
            log.push(RangeAdoptSettlement {
                wire: wire.clone(),
                activation: candidate.activation,
            });
        }
        permit.settle(true);
        Ok(wire)
    }

    /// 按原请求身份查询已接纳的范围采用结算（提交成功丢回执时核对）。
    #[must_use]
    pub fn query_range_adopt(
        &self,
        request_id: &str,
        activation: Option<u64>,
    ) -> Option<RangeAdoptWire> {
        self.find_range_adopt(request_id, activation)
            .map(|entry| entry.wire)
    }

    fn find_range_adopt(
        &self,
        request_id: &str,
        activation: Option<u64>,
    ) -> Option<RangeAdoptSettlement> {
        let active = self.activation_id();
        let wanted = activation.unwrap_or(active);
        if wanted != active {
            return None;
        }
        let log = self.range_adopt_log.lock().ok()?;
        log.iter()
            .rev()
            .find(|entry| entry.wire.request_id == request_id && entry.activation == active)
            .cloned()
    }
}

/// 按候选栅格尺寸求规则权重；格点按源比例对应显影底图双线性取样。
fn range_samples(
    gw: u32,
    gh: u32,
    sw: u32,
    sh: u32,
    image: &lumicraft_core::WorkingImage,
    weight: impl Fn([f32; 4]) -> f32,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<f32>, ServiceError> {
    let mut out = Vec::with_capacity((gw as usize) * (gh as usize));
    #[allow(
        clippy::cast_precision_loss,
        reason = "网格与源尺寸受上限约束，转 f32 精确"
    )]
    let scale_x = sw as f32 / gw as f32;
    #[allow(clippy::cast_precision_loss, reason = "同上：y 轴同理由上限约束")]
    let scale_y = sh as f32 / gh as f32;
    for gy in 0..gh {
        if gy % 16 == 0 && cancelled() {
            return Err(ServiceError::Cancelled("range.cancelled"));
        }
        for gx in 0..gw {
            #[allow(
                clippy::cast_precision_loss,
                reason = "格点坐标在网格上限内，转 f32 足够精确"
            )]
            let sx = (gx as f32 + 0.5) * scale_x;
            #[allow(clippy::cast_precision_loss, reason = "同上：格点坐标转 f32")]
            let sy = (gy as f32 + 0.5) * scale_y;
            let pixel = sample_working(image, sx, sy);
            out.push(weight(pixel).clamp(0.0, 1.0));
        }
    }
    Ok(out)
}

/// 从快照解析并转成执行侧范围绑定；供预览、出片接纳、重试与续跑共用，
/// 保证所有路径按同一组对象编身份（审阅 R3）。
///
/// # Errors
/// 档库不可用、对象缺失／损坏或绑定不符。
pub(crate) fn resolve_range_bindings(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    source_size: (u32, u32),
) -> Result<Vec<lumicraft_core::RangeBinding>, ServiceError> {
    let objects = resolve_range_attachments(service, snapshot, source_size)?;
    Ok(objects.iter().map(lumicraft_core::range_binding).collect())
}

/// 从确切快照解析手动蒙版引用的固定范围附件；坏对象 fail closed。
///
/// # Errors
///
/// 档库不可用、对象缺失／损坏或源身份／尺寸／几何／版本／内容不符。
pub(crate) fn resolve_range_attachments(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    source_size: (u32, u32),
) -> Result<Vec<RangeObjectBinding>, ServiceError> {
    resolve_range_attachments_with(service, snapshot, source_size, &[])
}

pub(crate) fn resolve_range_attachments_with(
    service: &EditorService,
    snapshot: &lumicraft_core::ImagingSnapshot,
    source_size: (u32, u32),
    staged: &[StoredRangeObject],
) -> Result<Vec<RangeObjectBinding>, ServiceError> {
    let wanted = snapshot.range_object_ids();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let mut bindings = Vec::new();
    for object_id in wanted {
        let stored = if let Some(stored) = staged
            .iter()
            .find(|row| row.reference.object_id == object_id)
        {
            stored.clone()
        } else {
            archive
                .load_range_object(object_id)?
                .ok_or(ServiceError::Fault("range.mask_missing"))?
        };
        if stored.reference.source_hex != snapshot.source.as_hex()
            || stored.reference.source_size != source_size
        {
            return Err(ServiceError::Fault("range.mask_binding"));
        }
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("range.mask_mismatch"))?;
        if !bindings
            .iter()
            .any(|used: &RangeObjectBinding| used.object_id() == binding.object_id())
        {
            bindings.push(binding);
        }
    }
    Ok(bindings)
}
