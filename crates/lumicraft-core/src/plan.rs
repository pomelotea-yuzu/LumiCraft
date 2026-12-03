//! 成像快照与渲染计划（任务 4.1）。
//!
//! 设计稿 §4 的分工在这里被钉成类型：**快照只描述"这张图被修成什么样"，目标只描述
//! "这一次要交付多大一片"**。视口尺寸、区域、DPR 一律留在目标侧，不进编辑状态——否则
//! 同一个编辑会因为窗口拖拽产生新快照，缓存与存档都会被拖成无意义的分叉。
//!
//! 两层身份：
//! - [`ImagingSnapshot::imaging_id`]：源内容 + 参数 + 源类型 + 四个版本标记。
//!   同一快照请求 100% 裁片与全尺寸成片时，这个值**必须相同**（V11 的断言对象）。
//! - [`RenderPlan::plan_id`]：再叠上执行目标。目标不同 ⇒ 值不同。
//!
//! 摘要用带长度前缀的 FNV-1a，是**可对照身份**而不是防篡改指纹：它只需要做到
//! "输入变了就一定能看出来、输入没变就一定相同"，不承诺抗碰撞。

use crate::grid::PixelRegion;
use crate::param::{ParamSet, ParamValue, SourceKind};

/// 已核对源内容的摘要身份。由 `lumicraft-io` 在字节进、SHA-256 算完之后交进来，
/// core 自己从不打开文件——这条边界让"按计划重开路径"在类型上不可能出现。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceIdentity(String);

impl SourceIdentity {
    #[must_use]
    pub fn new(hex: impl Into<String>) -> Self {
        Self(hex.into())
    }

    #[must_use]
    pub fn as_hex(&self) -> &str {
        &self.0
    }

    /// 日志／IPC 用的短标识，不含路径也不含完整摘要。
    #[must_use]
    pub fn short_label(&self) -> String {
        self.0.chars().take(12).collect()
    }
}

/// 版本标记（选型 §7）：四项互相独立，任一变化都要能在身份上区分出来。
///
/// 存档里带这份标记（C04 任务 1.3）：成像语义变了就必须能在读档时区分出来，
/// 不能拿旧文档配新语义渲染。
///
/// 这是 I/O 与核心共用的唯一定义：`lumicraft-io::VersionTags` 是本类型的别名，
/// 免得两处各写一份字段然后悄悄漂移。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImageVersions {
    /// 成像语义／参数映射变化（含 `exposure.ev` 基准变更）。
    pub engine: String,
    /// 方向、色彩声明分流、RAW 判定的解释策略变化。
    pub source_interpretation: String,
    /// RAW 参数映射表版本；非 RAW 源为 `None`。
    pub raw_mapping: Option<String>,
    /// 编码器固定设置与输出标记变化。
    pub codec_policy: String,
}

/// 一次成像的输入契约。**不含**任何目标几何。
#[derive(Debug, Clone, PartialEq)]
pub struct ImagingSnapshot {
    pub source: SourceIdentity,
    pub source_kind: SourceKind,
    /// 已提交的有效调整值。顺序无关（内部按 key 有序）。
    pub params: ParamSet,
    pub versions: ImageVersions,
    /// 提交代次：只用于把在途任务与其输入对上（V14、5.3），
    /// **不进** [`ImagingSnapshot::imaging_id`]——同一组值换个代次不该改观感。
    pub revision: u64,
}

/// 交付目标。尺寸都是**物理像素**，DPR 在调用方折算完就丢掉，不留进计划。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    /// 全尺寸成片（导出走这条）。
    Full,
    /// 适窗预览：缩到给定的物理像素框内。
    Fit { width: u32, height: u32 },
    /// 100% 物理像素裁片：半开区间，与工作图网格一致。
    Region(PixelRegion),
}

/// 目标自身不合法（与图像边界无关的那部分）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    /// 宽或高为 0。
    Empty,
    /// 起点或右下角越出 `u32` 可表达范围（区域按图像边界另判）。
    Overflow,
}

impl RenderTarget {
    /// 输出缓冲的像素尺寸；`Full` 需要实际工作图才能定，故返回 `None`。
    #[must_use]
    pub const fn size(self) -> Option<(u32, u32)> {
        match self {
            Self::Full => None,
            Self::Fit { width, height } => Some((width, height)),
            Self::Region(r) => Some((r.width, r.height)),
        }
    }

    /// 目标侧的内在校验。是否越出图像边界要等拿到工作图再判（任务 4.2、V12）。
    ///
    /// # Errors
    ///
    /// 宽高为 0 或坐标相加溢出。
    pub fn validate(&self) -> Result<(), TargetError> {
        match self {
            Self::Full => Ok(()),
            Self::Fit { width, height } => {
                if *width == 0 || *height == 0 {
                    return Err(TargetError::Empty);
                }
                u64::from(*width)
                    .checked_mul(u64::from(*height))
                    .ok_or(TargetError::Overflow)?;
                Ok(())
            }
            Self::Region(r) => {
                if r.width == 0 || r.height == 0 {
                    return Err(TargetError::Empty);
                }
                r.x.checked_add(r.width).ok_or(TargetError::Overflow)?;
                r.y.checked_add(r.height).ok_or(TargetError::Overflow)?;
                Ok(())
            }
        }
    }
}

/// 成像侧的一个步骤。目标侧的取片／缩放由 4.2 追加，只进 `plan_id` 不进这里。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanStep {
    /// 普通图：已核对字节 → 规范化工作图（色彩分流 + 方向至多一次）。
    NormalizeInput,
    /// RAW：已核对字节 → 显影工作图。曝光与两轴偏移都在显影里生效，
    /// 因此 RAW **不会**再出现 [`PlanStep::WorkingLinearGain`]（3.5 的规则）。
    DevelopRaw {
        ev: f32,
        temperature_offset: f32,
        tint_offset: f32,
    },
    /// 普通图工作图上的一次线性增益。
    WorkingLinearGain { ev: f32 },
}

impl PlanStep {
    /// 阶段名，用于 6.3 的阶段追踪与 V08 的"只调一次"审计。
    #[must_use]
    pub const fn stage(self) -> &'static str {
        match self {
            Self::NormalizeInput => "io.normalize",
            Self::DevelopRaw { .. } => "raw.develop",
            Self::WorkingLinearGain { .. } => "working.linear_gain",
        }
    }
}

/// 编译失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Target(TargetError),
    /// RAW 专用参数被提交给普通图源。
    ParameterNotApplicable(String),
    /// 快照里出现校验表之外的 key。
    UnknownParameter(String),
}

impl core::fmt::Display for PlanError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Target(TargetError::Empty) => write!(f, "geometry.invalid_region"),
            Self::Target(TargetError::Overflow) => write!(f, "geometry.dimension_overflow"),
            // key 是稳定标识，可以进日志；用户数值不进
            Self::ParameterNotApplicable(k) => write!(f, "param.unsupported_for_source ({k})"),
            Self::UnknownParameter(k) => write!(f, "param.unknown_key ({k})"),
        }
    }
}

impl std::error::Error for PlanError {}

impl ImagingSnapshot {
    /// 成像身份：同一快照不管要交付多大一片，这个值都一样（V11）。
    ///
    /// 参数自洽性由 [`RenderPlan::compile`] 与 [`Self::validate_params`] 负责，
    /// 身份函数本身只保证"同样的输入得到同样的串"。
    #[must_use]
    pub fn imaging_id(&self) -> String {
        digest(&self.canonical())
    }

    /// 身份的规范文本。抽出来是为了让测试能直接断言"顺序无关"，而不是只看摘要相等。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "source".to_string(),
            self.source.as_hex().to_string(),
            "kind".to_string(),
            match self.source_kind {
                SourceKind::Ordinary => "ordinary",
                SourceKind::Raw => "raw",
            }
            .to_string(),
            "engine".to_string(),
            self.versions.engine.clone(),
            "interpretation".to_string(),
            self.versions.source_interpretation.clone(),
            "raw_mapping".to_string(),
            self.versions.raw_mapping.clone().unwrap_or_default(),
            "codec".to_string(),
            self.versions.codec_policy.clone(),
        ];
        // ParamSet 内部按 key 有序，因此写入顺序不会影响这里
        for (key, value) in self.params.iter() {
            parts.push("param".to_string());
            parts.push(key.to_string());
            parts.push(canonical_value(value));
        }
        parts
    }

    /// 编译出成像侧步骤序列。RAW 的曝光只出现在 `DevelopRaw` 里。
    #[must_use]
    pub fn steps(&self) -> Vec<PlanStep> {
        let ev = self.param_ev();
        let mut steps = Vec::with_capacity(2);
        match self.source_kind {
            SourceKind::Ordinary => {
                steps.push(PlanStep::NormalizeInput);
                if ev != 0.0 {
                    steps.push(PlanStep::WorkingLinearGain { ev });
                }
            }
            SourceKind::Raw => steps.push(PlanStep::DevelopRaw {
                ev,
                temperature_offset: self
                    .params
                    .f32(&crate::ParamKey::new(crate::Domain::Color, "temperature")),
                tint_offset: self
                    .params
                    .f32(&crate::ParamKey::new(crate::Domain::Color, "tint")),
            }),
        }
        steps
    }

    fn param_ev(&self) -> f32 {
        self.params
            .f32(&crate::ParamKey::new(crate::Domain::Exposure, "ev"))
    }
}

/// 一份可执行的计划：成像侧身份 + 目标。
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    pub snapshot: ImagingSnapshot,
    pub target: RenderTarget,
    /// 成像侧步骤（同序、可对照）。
    pub steps: Vec<PlanStep>,
    /// 跨目标恒定。
    pub imaging_id: String,
    /// 目标相关。
    pub plan_id: String,
}

impl RenderPlan {
    /// 编译计划。
    ///
    /// 走一遍 [`crate::ExposurePlan`]：曝光该落在哪一层由 3.5 那**唯一**的分流点决定，
    /// 本模块不再自己判源类型，免得出现两套规则。
    ///
    /// # Errors
    ///
    /// 目标几何不合法，或参数与源类型不匹配。
    pub fn compile(snapshot: &ImagingSnapshot, target: RenderTarget) -> Result<Self, PlanError> {
        target.validate().map_err(PlanError::Target)?;
        snapshot.validate_params()?;
        let steps = snapshot.steps();
        // 与 3.5 共用规则：非零 EV 必须恰好有一个步骤负责它
        let ev = snapshot.param_ev();
        if ev != 0.0 && !steps.iter().any(|s| s.touches_exposure()) {
            return Err(PlanError::ParameterNotApplicable("exposure.ev".to_string()));
        }
        let imaging_id = snapshot.imaging_id();
        let mut parts = snapshot.canonical();
        parts.push("target".to_string());
        parts.push(canonical_target(&target));
        let plan_id = digest(&parts);
        Ok(Self {
            snapshot: snapshot.clone(),
            target,
            steps,
            imaging_id,
            plan_id,
        })
    }

    /// 阶段名序列，供诊断与"只调一次"审计使用。
    #[must_use]
    pub fn stages(&self) -> Vec<&'static str> {
        self.steps.iter().map(|s| s.stage()).collect()
    }
}

impl PlanStep {
    /// 本步骤是否会施加用户曝光。
    #[must_use]
    pub const fn touches_exposure(self) -> bool {
        matches!(
            self,
            Self::WorkingLinearGain { .. } | Self::DevelopRaw { .. }
        )
    }
}

impl ImagingSnapshot {
    /// 参数与源类型是否自洽：表外 key 直接拒绝，RAW 专用参数落到普通图上也拒绝。
    ///
    /// # Errors
    ///
    /// 见 [`PlanError`]。
    pub fn validate_params(&self) -> Result<(), PlanError> {
        for (key, value) in self.params.iter() {
            let spec = crate::spec_for_str(key)
                .ok_or_else(|| PlanError::UnknownParameter(key.to_string()))?;
            spec.validate(value, self.source_kind)
                .map_err(|e| match e {
                    crate::ParamError::UnsupportedForSource { .. } => {
                        PlanError::ParameterNotApplicable(key.to_string())
                    }
                    _ => PlanError::UnknownParameter(key.to_string()),
                })?;
        }
        Ok(())
    }
}

/// `ParamValue` 的规范文本：覆盖全部变体，避免以后新增参数时身份把它漏掉。
///
/// 文档身份（[`crate::document::EditDocument::canonical_parts`]）与快照身份共用这一份，
/// 否则同一个值会在两套身份里被写成不同文本，缓存与存档就对不上了。
pub(crate) fn canonical_value(value: &ParamValue) -> String {
    match value {
        ParamValue::F32(v) => format!("f32:{}", canonical_f32(*v)),
        ParamValue::I32(v) => format!("i32:{v}"),
        ParamValue::Bool(v) => format!("bool:{}", u8::from(*v)),
        ParamValue::Enum(v) => format!("enum:{v}"),
        ParamValue::Color(c) => format!(
            "color:{},{},{}",
            canonical_f32(c[0]),
            canonical_f32(c[1]),
            canonical_f32(c[2])
        ),
        ParamValue::Text(t) => format!("text:{}:{}", t.len(), t),
    }
}

/// 浮点取位模式做身份：与十进制打印格式无关，也不会把 `-0.0` 当成另一种请求。
pub(crate) fn canonical_f32(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

fn canonical_target(target: &RenderTarget) -> String {
    match target {
        RenderTarget::Full => "full".to_string(),
        RenderTarget::Fit { width, height } => format!("fit:{width}x{height}"),
        RenderTarget::Region(r) => format!("region:{},{},{},{}", r.x, r.y, r.width, r.height),
    }
}

/// 带长度前缀的 FNV-1a/64。输入是"字段名+值"的交替序列。
#[must_use]
pub fn digest(parts: &[String]) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for part in parts {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(PRIME);
        }
        // 分隔符：避免 "ab"+"c" 与 "a"+"bc" 撞在一起
        hash ^= 0xFF;
        hash = hash.wrapping_mul(PRIME);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::{
        ImageVersions, ImagingSnapshot, PlanError, PlanStep, RenderPlan, RenderTarget,
        SourceIdentity, TargetError, digest,
    };
    use crate::grid::PixelRegion;
    use crate::param::{C03_KEYS, Domain, ParamKey, ParamSet, ParamValue, SourceKind, c03_specs};

    fn versions() -> ImageVersions {
        ImageVersions {
            engine: "0.1.0".into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "1".into(),
        }
    }

    fn params(pairs: &[(&str, f32)], kind: SourceKind) -> ParamSet {
        let mut set = ParamSet::new();
        for (key, value) in pairs {
            let (domain, name) = key.split_once('.').unwrap();
            let domain = match domain {
                "exposure" => Domain::Exposure,
                "color" => Domain::Color,
                "skin" => Domain::Skin,
                other => panic!("测试里没有 {other} 域"),
            };
            let key = ParamKey::new(domain, name);
            // 表外 key 走手工拼装分支（下面专门有一条测试覆盖它）
            if c03_specs().iter().any(|s| s.key == key) {
                set.insert(&key, ParamValue::F32(*value), kind).unwrap();
            } else {
                set.insert_unchecked(&key, ParamValue::F32(*value));
            }
        }
        set
    }

    fn snapshot(kind: SourceKind, pairs: &[(&str, f32)]) -> ImagingSnapshot {
        let mut v = versions();
        v.raw_mapping = match kind {
            SourceKind::Raw => Some("1".into()),
            SourceKind::Ordinary => None,
        };
        ImagingSnapshot {
            source: SourceIdentity::new("a".repeat(64)),
            source_kind: kind,
            params: params(pairs, kind),
            versions: v,
            revision: 7,
        }
    }

    #[test]
    fn identity_survives_across_targets_but_plans_differ() {
        // V11 的核心断言：100% 裁片与全尺寸成片必须来自同一成像身份，而不是"复用了同一个参数对象"
        let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let targets = [
            RenderTarget::Full,
            RenderTarget::Fit {
                width: 1200,
                height: 800,
            },
            RenderTarget::Region(PixelRegion {
                x: 40,
                y: 60,
                width: 800,
                height: 600,
            }),
        ];
        let plans: Vec<RenderPlan> = targets
            .iter()
            .map(|t| RenderPlan::compile(&s, *t).unwrap())
            .collect();
        let base = &plans[0];
        assert_eq!(base.imaging_id, s.imaging_id());
        for other in &plans[1..] {
            assert_eq!(
                other.imaging_id, base.imaging_id,
                "换了目标，成像身份不该变"
            );
            assert_eq!(other.steps, base.steps, "成像侧步骤序列必须同序一致");
            assert_ne!(other.plan_id, base.plan_id, "目标不同则计划身份必须可区分");
        }
        // 同目标重编译：两层身份都稳定
        let again = RenderPlan::compile(&s, targets[1]).unwrap();
        assert_eq!(again.plan_id, plans[1].plan_id);
        assert_eq!(again.imaging_id, plans[1].imaging_id);
    }

    #[test]
    fn parameter_insertion_order_does_not_change_the_identity() {
        let a = snapshot(
            SourceKind::Raw,
            &[
                ("exposure.ev", 0.5),
                ("color.temperature", -0.25),
                ("color.tint", 0.75),
            ],
        );
        let b = snapshot(
            SourceKind::Raw,
            &[
                ("color.tint", 0.75),
                ("exposure.ev", 0.5),
                ("color.temperature", -0.25),
            ],
        );
        assert_eq!(a.canonical(), b.canonical());
        assert_eq!(a.imaging_id(), b.imaging_id());
    }

    #[test]
    fn every_version_tag_and_source_change_is_distinguishable() {
        let base = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let base_id = base.imaging_id();
        let mut change = base.clone();
        change.versions.engine = "0.2.0".into();
        assert_ne!(
            change.imaging_id(),
            base_id,
            "engine_version 变化必须可区分"
        );
        let mut change = base.clone();
        change.versions.source_interpretation = "2".into();
        assert_ne!(change.imaging_id(), base_id, "源解释策略变化必须可区分");
        let mut change = base.clone();
        change.versions.codec_policy = "2".into();
        assert_ne!(change.imaging_id(), base_id, "编码政策变化必须可区分");
        let mut change = base.clone();
        change.source = SourceIdentity::new("b".repeat(64));
        assert_ne!(change.imaging_id(), base_id, "换了原片必须可区分");
        let mut change = base.clone();
        change.params = params(&[("exposure.ev", 1.000_000_1)], SourceKind::Ordinary);
        assert_ne!(change.imaging_id(), base_id, "参数末位变化也要能分辨");
        // 代次与负零不算新的成像：同一组值不该因为换个修订号就改观感
        let mut same = base.clone();
        same.revision = 9_999;
        assert_eq!(same.imaging_id(), base_id);
        let minus_zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", -0.0)]);
        let plus_zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
        assert_eq!(
            minus_zero.imaging_id(),
            plus_zero.imaging_id(),
            "-0.0 与 0.0 是同一个请求"
        );
    }

    #[test]
    fn same_values_on_different_source_kinds_are_not_the_same_imaging() {
        // 同一组值在 NEF 与 JPG 上不等价（13 §4）：身份必须分开，缓存才不能串
        let ordinary = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let raw = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        assert_ne!(ordinary.imaging_id(), raw.imaging_id());
        assert_eq!(
            ordinary.steps(),
            vec![
                PlanStep::NormalizeInput,
                PlanStep::WorkingLinearGain { ev: 1.0 }
            ]
        );
        assert_eq!(
            raw.steps(),
            vec![PlanStep::DevelopRaw {
                ev: 1.0,
                temperature_offset: 0.0,
                tint_offset: 0.0,
            }],
            "RAW 不得再产生工作图增益步骤"
        );
        assert_eq!(raw.imaging_id(), raw.imaging_id());
        let zero = snapshot(SourceKind::Ordinary, &[("exposure.ev", 0.0)]);
        assert_eq!(
            zero.steps(),
            vec![PlanStep::NormalizeInput],
            "零 EV 不该有增益步骤"
        );
    }

    #[test]
    fn compiled_plan_owns_its_snapshot() {
        // V14 的类型层保证：导出拿到的是快照副本，之后再改草稿也动不了在途任务
        let s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        let plan = RenderPlan::compile(&s, RenderTarget::Full).unwrap();
        let frozen = plan.plan_id.clone();
        let mut moved = s.clone();
        moved.params = params(&[("exposure.ev", 4.0)], SourceKind::Ordinary);
        assert_eq!(plan.plan_id, frozen, "原快照变了不得改写已编译的计划");
        assert_ne!(
            RenderPlan::compile(&moved, RenderTarget::Full)
                .unwrap()
                .plan_id,
            frozen
        );
    }

    #[test]
    fn targets_are_validated_before_any_work() {
        let s = snapshot(SourceKind::Ordinary, &[]);
        let e = RenderPlan::compile(
            &s,
            RenderTarget::Fit {
                width: 0,
                height: 600,
            },
        )
        .unwrap_err();
        assert_eq!(e, PlanError::Target(TargetError::Empty));
        let e = RenderPlan::compile(
            &s,
            RenderTarget::Region(PixelRegion {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 2,
            }),
        )
        .unwrap_err();
        assert_eq!(e, PlanError::Target(TargetError::Overflow));
        // Full 永远合法；Region 的边界包含与否属于 4.2（需要真实图像尺寸）
        assert!(RenderPlan::compile(&s, RenderTarget::Full).is_ok());
        assert_eq!(
            RenderTarget::Region(PixelRegion {
                x: 1,
                y: 2,
                width: 3,
                height: 4
            })
            .size(),
            Some((3, 4))
        );
        assert_eq!(RenderTarget::Full.size(), None);
    }

    #[test]
    fn stale_or_mismatched_parameters_are_refused() {
        // 真实场景：按 RAW 校验通过的参数被塞进一个普通图快照（换源、迁移、缓存串用都可能造成）
        let mut s = snapshot(SourceKind::Ordinary, &[("exposure.ev", 1.0)]);
        s.params = params(
            &[("exposure.ev", 1.0), ("color.temperature", 0.5)],
            SourceKind::Raw,
        );
        let e = RenderPlan::compile(&s, RenderTarget::Full).unwrap_err();
        assert_eq!(
            e,
            PlanError::ParameterNotApplicable("color.temperature".to_string())
        );
        // 校验表之外的 key：今天进不来，但迁移期旧快照可能带着已下线或尚未上线的 key
        let mut stale = snapshot(SourceKind::Raw, &[("exposure.ev", 1.0)]);
        stale.params = params(&[("skin.smooth", 0.5)], SourceKind::Raw);
        let e = RenderPlan::compile(&stale, RenderTarget::Full).unwrap_err();
        assert_eq!(e, PlanError::UnknownParameter("skin.smooth".to_string()));
        assert_eq!(e.to_string(), "param.unknown_key (skin.smooth)");
    }

    #[test]
    fn identity_covers_every_frozen_key() {
        // 三个稳定 key 都要参与身份，漏一个就等于那个参数改了也不刷新缓存
        let mut all = Vec::new();
        for key in C03_KEYS {
            all.push((key, 0.25f32));
        }
        let base = snapshot(SourceKind::Raw, &all);
        for i in 0..all.len() {
            let mut moved = all.clone();
            moved[i].1 = -0.25;
            assert_ne!(
                base.imaging_id(),
                snapshot(SourceKind::Raw, &moved).imaging_id(),
                "{} 的变化没有反映到身份里",
                C03_KEYS[i]
            );
        }
    }

    #[test]
    fn digest_is_not_confusable_by_field_boundaries() {
        // "ab"+"c" 不能与 "a"+"bc" 撞同一个身份
        assert_ne!(
            digest(&["ab".to_string(), "c".to_string()]),
            digest(&["a".to_string(), "bc".to_string()])
        );
        assert_eq!(
            digest(&["ab".to_string(), "c".to_string()]),
            digest(&["ab".to_string(), "c".to_string()])
        );
        assert_eq!(digest(&[]).len(), 16);
    }

    #[test]
    fn golden_identity_pins_the_canonical_format() {
        // 身份格式变了就等于所有缓存与存档对照失效：这条断言把它钉住
        let s = snapshot(
            SourceKind::Raw,
            &[("exposure.ev", 1.0), ("color.tint", -0.5)],
        );
        assert_eq!(s.imaging_id(), golden::RAW_ID);
        assert_eq!(
            RenderPlan::compile(&s, RenderTarget::Full).unwrap().plan_id,
            golden::RAW_FULL
        );
        assert_eq!(
            RenderPlan::compile(
                &s,
                RenderTarget::Fit {
                    width: 800,
                    height: 600
                }
            )
            .unwrap()
            .plan_id,
            golden::RAW_FIT
        );
    }

    mod golden {
        // 由本机实测填入：改动规范文本或字段顺序都会让这三条同时红
        pub const RAW_ID: &str = "fd87b61cfa202dbd";
        pub const RAW_FULL: &str = "76b12857826584e1";
        pub const RAW_FIT: &str = "3e4d5a4c325988e1";
    }
}
