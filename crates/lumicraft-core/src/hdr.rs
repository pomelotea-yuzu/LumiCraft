//! V3-19 · 单张 HDR：输入解释、HDR 高光与共享目标亮度／色域变换。
//!
//! 分工：本模块只定义「一次 HDR 编辑解释是什么、怎样严格校验、怎样进身份、怎样算像素」。
//! 不打开资源、不读源路径、不碰屏幕或编码器；平台侧只消费这里导出的纯函数与常量。
//!
//! 工作域是扩展线性 sRGB 的非预乘 f32 RGBA。`Y` 为线性亮度（Rec.709 权重），
//! 允许 `>1`（超白）与负通道（广色域转换副产物），两者都要活到共享输出变换。
//!
//! 三条固定口径（设计 §2、§3）：
//! 1. **HDR 高光**：落在曝光与白平衡之后、基础光色之前；`Y ≤ 1` 直通，超白
//!    按 `Y′ = 1 + x·2^(EV·x/(x+0.25))` 单调抬升，`x = Y−1`、`EV ∈ [−2,2]`；
//!    RGB 乘 `Y′/Y`，alpha 直通。零 EV 完全旁路，一次按键只确认末值。
//! 2. **软肩映射**：固定膝点 `K`、上界 `H`，`Y ≤ K` 原样通过，超出按
//!    `K + (H−K)·d/(H−K+d)`（`d = Y−K`）压入；同一函数供 SDR、PQ 与 EDR 使用，
//!    只换 `K`/`H`，保证整图、局部、分带与重开一致。
//! 3. **目标色域**：亮度变换按比例缩放线性 RGB，再把越界色向同亮度中性色收敛，
//!    有限浮点校验与量化限幅留在边界层。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::many_single_char_names,
    reason = "亮度/色域数值换算的 f32 精度与有界钳制集中在算子实现"
)]

use serde::{Deserialize, Serialize};

/// V3-19 写出的存档 schema：含合法 `hdr` 段时写 v23，为当前最高版本。
pub const HDR_DOCUMENT_SCHEMA_VERSION: u32 = 23;
/// V3-19 的存档引擎标签。成像语义跟随 `engine_version`，段内解释版本另记。
pub const HDR_ENGINE_VERSION: &str = "0.25.0";
/// 段内版本：未知版本即使全关也拒绝（先校验后归一）。
pub const HDR_SEGMENT_VERSION: u32 = 1;
/// 算子语义版本：高光曲线、软肩或色域映射变化要递增并推进 `imaging_engine()` 归一口径。
pub const HDR_OPERATOR_VERSION: u32 = 1;

/// HDR 高光 EV 的闭区间（设计 §2）。超出拒绝，不替用户钳制提交。
pub const HDR_HIGHLIGHT_EV_MIN: f32 = -2.0;
pub const HDR_HIGHLIGHT_EV_MAX: f32 = 2.0;

/// PQ 成片的工作白亮度（`cd/m²`）与目标峰值亮度（`cd/m²`）。
pub const PQ_REFERENCE_WHITE_NITS: f32 = 203.0;
pub const PQ_TARGET_PEAK_NITS: f32 = 1000.0;

/// SDR 软肩膝点：普通亮度段保持到 0.75，之上压入 1.0。
pub const SDR_SHOULDER_KNEE: f32 = 0.75;
pub const SDR_SHOULDER_CEILING: f32 = 1.0;

/// EDR 显示软肩膝点比例：以当前可用 headroom `H` 按 `K = 1 + 0.75·(H−1)` 进入肩部。
pub const EDR_SHOULDER_FRACTION: f32 = 0.75;

/// HDR 输入解释失配／校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrError {
    /// 段版本未知（含全关）。
    UnsupportedSegmentVersion(u32),
    /// 高光 EV 非有限或越出 `[−2,2]`。
    HighlightOutOfRange,
    /// 输入解释版本未知。
    UnsupportedInputRule(u32),
    /// 输入分支标识为空或非法。
    InvalidBranch,
    /// 已冻结的解释缺少依赖（增益图／辅助项失联）。
    DependencyMissing,
}

impl core::fmt::Display for HdrError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedSegmentVersion(v) => write!(f, "hdr.segment_version ({v})"),
            Self::HighlightOutOfRange => f.write_str("hdr.highlight"),
            Self::UnsupportedInputRule(v) => write!(f, "hdr.input_rule ({v})"),
            Self::InvalidBranch => f.write_str("hdr.branch"),
            Self::DependencyMissing => f.write_str("hdr.dependency"),
        }
    }
}

impl std::error::Error for HdrError {}

/// HDR 输入分支：首次自动选择顺序为 PQ 主项 → ISO 增益图 → Apple 增益图（设计 §1）。
/// 冻结后始终请求原分支，不随系统能力自动切换。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrBranch {
    /// 带明确 PQ 声明的静态主图（BT.2020 PQ HEIC）。
    PqMaster,
    /// ISO 增益图（HEIC 或 JPEG 基底，按容器再分）。
    IsoGainMap,
    /// Apple 增益图（HEIC）。
    AppleGainMap,
}

impl HdrBranch {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PqMaster => "pq",
            Self::IsoGainMap => "iso_gain_map",
            Self::AppleGainMap => "apple_gain_map",
        }
    }
}

/// SDR 基底可否作为该分支的退路（增益图失联时按基底打开）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SdrBase {
    /// 有独立且已核实的 SDR 基底，可按 SDR 打开。
    Verified,
    /// 没有可核实的基底，失联时只能受阻。
    None,
}

/// 持久化的 HDR 输入解释：请求分支、规则版本与基底可用性。
///
/// 每次请求从「实际选中的文档」派生同一份解释，用于解码、底图缓存、快照与冻结修订；
/// 显示模式、屏幕与当前亮度都不进这里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdrInput {
    pub branch: HdrBranch,
    /// 输入规则版本：解码展开规则变化要递增（配准、归一、方向）。
    pub input_rule: u32,
    /// 该分支的 SDR 基底可用性；失联时据此提示能否按 SDR 打开。
    pub sdr_base: SdrBase,
}

impl HdrInput {
    #[must_use]
    pub const fn new(branch: HdrBranch, input_rule: u32, sdr_base: SdrBase) -> Self {
        Self {
            branch,
            input_rule,
            sdr_base,
        }
    }

    /// 复制语义：同源版本复制保留原分支与规则；跨照片不复制（由调用方排除）。
    #[must_use]
    pub fn canonical(&self) -> String {
        format!(
            "{}:{}:{}",
            self.branch.as_str(),
            self.input_rule,
            self.sdr_base.as_str()
        )
    }
}

impl SdrBase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::None => "none",
        }
    }
}

/// V3-19：HDR 高光补丁的意图部分。前端只提交高光 EV 与开关，
/// 冻结的输入解释、版本与受阻状态由服务层从已确认段继承，绝不由前端回填。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdrPatchParts {
    /// 目标高光 EV；`Some` 才覆盖冻结段的值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight_ev: Option<i32>,
    /// 段开关；`Some` 才覆盖。复位走 `highlight_ev = Some(0)`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl HdrPatchParts {
    /// 整数刻度到 EV：百分之一 EV（`150` → `1.5`），前端按同一口径构造。
    pub const EV_SCALE: f32 = 100.0;

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.highlight_ev.is_none() && self.enabled.is_none()
    }

    /// 把意图合并进冻结段；未给出的字段保留原值，解释/版本/受阻状态原样不动。
    /// 合并后的 EV 仍由 `HdrSegment::validate` 把关（越界不落地）。
    #[must_use]
    pub fn merge(self, base: &HdrSegment) -> HdrSegment {
        let mut out = base.clone();
        if let Some(ev) = self.highlight_ev {
            out.highlight_ev = ev as f32 / Self::EV_SCALE;
        }
        if let Some(enabled) = self.enabled {
            out.enabled = enabled;
        }
        out
    }
}

/// 一个方案一个确认的 HDR 编辑段。空段（零高光、未启用）归一为缺段，旧文档缺段沿用原解释。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdrSegment {
    pub version: u32,
    /// 冻结的输入解释：本版本始终按此分支与规则读写。
    pub input: HdrInput,
    /// HDR 高光 EV；零为中性旁路。
    pub highlight_ev: f32,
    /// 该段是否启用。关闭时保留解释与数值，成像按无高光旁路。
    pub enabled: bool,
    /// 输入解释失联时记录的受阻原因（稳定诊断码）。`None` 表示当前可用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<HdrBlocked>,
}

/// 输入解释失联的具体原因，供界面显示与续跑判定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrBlocked {
    /// 增益图或辅助项损坏。
    AuxiliaryCorrupt,
    /// 当前系统不能展开该分支。
    DecoderUnavailable,
    /// 冻结的解释依赖在当前环境缺失。
    DependencyMissing,
}

impl HdrSegment {
    /// 合法初值：PQ 主项、规则 1、有可核实基底、零高光、启用。
    #[must_use]
    pub fn initial(branch: HdrBranch, sdr_base: SdrBase) -> Self {
        Self {
            version: HDR_SEGMENT_VERSION,
            input: HdrInput::new(branch, HDR_OPERATOR_VERSION, sdr_base),
            highlight_ev: 0.0,
            enabled: true,
            blocked: None,
        }
    }

    /// 严格校验：先版本与解释规则，再高光 EV 与分支标识。
    /// `blocked` 是运行状态，不影响设置合法性。
    ///
    /// # Errors
    ///
    /// 版本、规则、EV 或分支非法时返回对应稳定诊断码。
    pub fn validate(&self) -> Result<(), HdrError> {
        if self.version != HDR_SEGMENT_VERSION {
            return Err(HdrError::UnsupportedSegmentVersion(self.version));
        }
        if self.input.input_rule != HDR_OPERATOR_VERSION {
            return Err(HdrError::UnsupportedInputRule(self.input.input_rule));
        }
        if !self.highlight_ev.is_finite()
            || !(HDR_HIGHLIGHT_EV_MIN..=HDR_HIGHLIGHT_EV_MAX).contains(&self.highlight_ev)
        {
            return Err(HdrError::HighlightOutOfRange);
        }
        // 三分支都是合法标识；保留显式判定以免日后加分支时漏校验。
        match self.input.branch {
            HdrBranch::PqMaster | HdrBranch::IsoGainMap | HdrBranch::AppleGainMap => {}
        }
        Ok(())
    }

    /// 输入解释是否失联（失联时不能据旁路效果交付成片）。
    #[must_use]
    pub const fn is_blocked(&self) -> bool {
        self.blocked.is_some()
    }

    /// 有效高光 EV：关闭或零值一律视为旁路。
    #[must_use]
    pub const fn effective_highlight_ev(&self) -> f32 {
        if self.enabled { self.highlight_ev } else { 0.0 }
    }

    /// 是否产生实际成像效果（进成像身份的条件）。
    #[must_use]
    pub const fn is_effective(&self) -> bool {
        self.enabled && self.highlight_ev != 0.0
    }

    /// 归一：关闭或零高光时保留解释但成像旁路；整段仍存在（它承载 HDR 解释身份）。
    #[must_use]
    pub fn normalized(mut self) -> Self {
        if !self.enabled {
            self.highlight_ev = 0.0;
        }
        self
    }

    /// 进内容与成像身份的规范串：只有生效部分与冻结解释。
    #[must_use]
    pub fn imaging_canonical(&self) -> String {
        if self.enabled {
            format!(
                "hdr/{}:{}",
                self.input.canonical(),
                canonical_f32(self.highlight_ev)
            )
        } else {
            format!("hdr/{}:off", self.input.canonical())
        }
    }

    /// 进成像身份的规范片段（与 `Vec<String>` 身份拼接同口径）。
    /// 输入解释已在 `source_interpretation` 里影响底图键，这里只补高光语义；
    /// 与既有「停用值不进成像身份」一致：只有生效高光才贡献字节，
    /// 停用／零值返回空串，与无段落同一成像身份，不制造假修订。
    #[must_use]
    pub fn imaging_canonical_parts(&self) -> Vec<String> {
        if self.is_effective() {
            vec!["hdr".to_string(), canonical_f32(self.highlight_ev)]
        } else {
            Vec::new()
        }
    }

    /// 进内容身份：含停用保留值、开关与失联原因（诊断变化也算一次修订）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "hdr".to_string(),
            self.input.canonical(),
            canonical_f32(self.highlight_ev),
            self.enabled.to_string(),
            match self.blocked {
                None => "ok".to_string(),
                Some(HdrBlocked::AuxiliaryCorrupt) => "aux_corrupt".to_string(),
                Some(HdrBlocked::DecoderUnavailable) => "decoder_unavailable".to_string(),
                Some(HdrBlocked::DependencyMissing) => "dependency_missing".to_string(),
            },
        ]
    }
}

/// 线性亮度（Rec.709 权重），与 `tone_ops` 的 `luma` 同口径。
#[must_use]
pub fn luma(rgb: &[f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// 固定软肩：膝点以下原样，膝点以上以有理函数压入上界，单调且在 `K` 处连续。
///
/// 对 `Y ≤ K` 直通；`d = Y−K`，`Y′ = K + (H−K)·d/(H−K+d)`，`H > K`。
/// 负亮度（负通道组合）直通，不反射为正。
#[must_use]
pub fn shoulder(y: f32, k: f32, h: f32) -> f32 {
    if !y.is_finite() || y <= k {
        return y;
    }
    let span = h - k;
    if span <= 0.0 {
        return y;
    }
    let d = y - k;
    k + span * d / (span + d)
}

/// HDR 高光算子：仅调整工作白以上的亮度，普通亮度段与中间调旁路。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdrHighlightOps {
    ev: f32,
}

impl HdrHighlightOps {
    /// 供计划步骤携带 EV（配方与执行侧同源，不各自重读快照）。
    #[must_use]
    pub const fn ev_for_plan(self) -> f32 {
        self.ev
    }

    /// 零 EV 或非法值不建算子，调用方直接走旁路。
    #[must_use]
    pub fn from_ev(ev: f32) -> Option<Self> {
        if ev == 0.0
            || !ev.is_finite()
            || !(HDR_HIGHLIGHT_EV_MIN..=HDR_HIGHLIGHT_EV_MAX).contains(&ev)
        {
            None
        } else {
            Some(Self { ev })
        }
    }

    /// 对一个 RGB 施加高光。alpha 由调用方直通，这里只动三通道。
    pub fn apply(&self, rgb: &mut [f32; 3]) {
        let y = luma(rgb);
        if y <= 1.0 {
            // 工作白及普通亮度段完全旁路；负亮度也不动。
            return;
        }
        let x = y - 1.0;
        let yp = 1.0 + x * 2.0_f32.powf(self.ev * x / (x + 0.25));
        let gain = yp / y;
        for channel in rgb.iter_mut() {
            *channel *= gain;
        }
    }
}

/// 单像素高光值（供数值夹具与执行侧复用同一公式）。
#[must_use]
pub fn highlight_luma(y: f32, ev: f32) -> f32 {
    if y <= 1.0 || ev == 0.0 {
        return y;
    }
    let x = y - 1.0;
    1.0 + x * 2.0_f32.powf(ev * x / (x + 0.25))
}

/// SDR 软肩：膝点 0.75，上界 1.0。
#[must_use]
pub fn sdr_shoulder(y: f32) -> f32 {
    shoulder(y, SDR_SHOULDER_KNEE, SDR_SHOULDER_CEILING)
}

/// PQ 成片软肩：以工作白归一后的上界 `H = 1000/203`，
/// `K = 1 + 0.75·(H−1)`；工作白与普通亮度段直通。
#[must_use]
pub fn pq_params() -> (f32, f32) {
    let h = PQ_TARGET_PEAK_NITS / PQ_REFERENCE_WHITE_NITS;
    let k = 1.0 + EDR_SHOULDER_FRACTION * (h - 1.0);
    (k, h)
}

#[must_use]
pub fn pq_shoulder(y: f32) -> f32 {
    let (k, h) = pq_params();
    shoulder(y, k, h)
}

/// EDR 显示软肩：以当前可用 headroom `H` 为上界，`K = 1 + 0.75·(H−1)`。
/// `H ≤ 1` 时退化为 SDR 直出（无超白空间）。
#[must_use]
pub fn edr_params(headroom: f32) -> (f32, f32) {
    let h = headroom.max(1.0);
    let k = 1.0 + EDR_SHOULDER_FRACTION * (h - 1.0);
    (k, h)
}

#[must_use]
pub fn edr_shoulder(y: f32, headroom: f32) -> f32 {
    let (k, h) = edr_params(headroom);
    shoulder(y, k, h)
}

/// 目标色域约束：把越界色朝**同亮度中性色**收敛到目标线性通道范围 `[0, ceiling]`。
///
/// 亮度变换（软肩）由调用方先做；这里在目标线性 RGB 上，以同亮度灰色
/// `neutral = clamp(Y, 0, ceiling)` 为轴，找最大 `t ∈ [0,1]` 使
/// `neutral + t·(rgb − neutral)` 的每个通道都落在 `[0, ceiling]`。
/// 这样亮度保持不变（灰色与输入同 Y），色度方向按同一比例收缩，负通道被消除。
/// 非有限输入整体归零，避免把 NaN 带进编码器。
#[must_use]
pub fn gamut_map(rgb: &[f32; 3], ceiling: f32) -> [f32; 3] {
    gamut_map_at_luma(rgb, luma(rgb), ceiling)
}

/// Bound linear RGB around the supplied neutral luminance in the target gamut.
#[must_use]
pub fn gamut_map_at_luma(rgb: &[f32; 3], y: f32, ceiling: f32) -> [f32; 3] {
    if !y.is_finite() || rgb.iter().any(|c| !c.is_finite()) {
        return [0.0; 3];
    }
    let ceiling = ceiling.max(0.0);
    let neutral = y.clamp(0.0, ceiling);
    let mut t = 1.0_f32;
    for &c in rgb {
        let d = c - neutral;
        if d > 0.0 {
            t = t.min((ceiling - neutral) / d);
        } else if d < 0.0 {
            t = t.min((0.0 - neutral) / d);
        }
    }
    t = t.clamp(0.0, 1.0);
    [
        neutral + t * (rgb[0] - neutral),
        neutral + t * (rgb[1] - neutral),
        neutral + t * (rgb[2] - neutral),
    ]
}

/// 将 `-0.0` 归一为 `0.0`，供身份串稳定化。
fn canonical_f32(v: f32) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    format!("{v}")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const CLOSE: f32 = 1e-4;

    #[test]
    fn highlight_is_identity_at_zero_ev_and_below_white() {
        assert_eq!(highlight_luma(0.0, 1.0), 0.0);
        assert_eq!(highlight_luma(0.5, 1.0), 0.5);
        assert_eq!(highlight_luma(1.0, 1.0), 1.0);
        assert_eq!(highlight_luma(4.0, 0.0), 4.0);
        assert!(HdrHighlightOps::from_ev(0.0).is_none());
        assert!(HdrHighlightOps::from_ev(f32::NAN).is_none());
        assert!(HdrHighlightOps::from_ev(3.0).is_none());
    }

    #[test]
    fn highlight_is_monotonic_in_y_and_ev_above_white() {
        let mut prev = 1.0;
        for step in 1..=40 {
            let y = 1.0 + step as f32 * 0.25;
            let v = highlight_luma(y, 1.0);
            assert!(v > 1.0, "超白应保持超白: {y} -> {v}");
            assert!(v > prev, "对 Y 单调: {y} -> {v}, prev {prev}");
            prev = v;
        }
        // 同一 Y 上 EV 越大越亮
        assert!(highlight_luma(2.0, 2.0) > highlight_luma(2.0, 1.0));
        assert!(highlight_luma(2.0, 1.0) > highlight_luma(2.0, -1.0));
        // 负 EV 在超白段压低，但不低于 1
        assert!(highlight_luma(2.0, -2.0) >= 1.0);
    }

    #[test]
    fn highlight_preserves_ratios_and_alpha_is_untouched_by_ops() {
        let ops = HdrHighlightOps::from_ev(1.0).unwrap();
        let mut rgb = [2.0, 1.0, 1.0];
        let before_ratio = rgb[0] / rgb[1];
        ops.apply(&mut rgb);
        assert!((rgb[0] / rgb[1] - before_ratio).abs() < CLOSE);
        // 普通亮度段的三通道都不动
        let mut low = [0.2, 0.3, 0.4];
        ops.apply(&mut low);
        assert_eq!(low, [0.2, 0.3, 0.4]);
    }

    #[test]
    fn shoulder_is_continuous_monotonic_and_bounded() {
        for (k, h) in [
            (SDR_SHOULDER_KNEE, SDR_SHOULDER_CEILING),
            pq_params(),
            edr_params(2.0),
        ] {
            assert!((shoulder(k, k, h) - k).abs() < CLOSE, "膝点连续");
            assert!(shoulder(h, k, h) < h, "上界渐近不可达");
            let mut prev = f32::NEG_INFINITY;
            for i in 0..=100 {
                let y = k - 0.5 + i as f32 * (h * 2.0) / 100.0;
                let v = shoulder(y, k, h);
                assert!(v >= prev - CLOSE, "单调: {y} -> {v}");
                prev = v;
            }
            // 膝点以下原样，包括负值
            assert_eq!(shoulder(-1.0, k, h), -1.0);
            assert_eq!(shoulder(k * 0.9, k, h), k * 0.9);
        }
    }

    #[test]
    fn pq_peak_maps_203_nits_to_white_and_1000_nits_below_ceiling() {
        let (k, h) = pq_params();
        assert!((h - PQ_TARGET_PEAK_NITS / PQ_REFERENCE_WHITE_NITS).abs() < 1e-6);
        // 工作白 1.0 在膝点以下，直通
        assert_eq!(pq_shoulder(1.0), 1.0);
        assert!(k > 1.0, "PQ 膝点在工作白之上");
        assert!(pq_shoulder(h) > 1.0 && pq_shoulder(h) < h);
        // 超白阶梯可区分
        assert!(pq_shoulder(2.0) > pq_shoulder(1.5));
    }

    #[test]
    fn edr_headroom_one_degrades_to_sdr_bypass() {
        let (k, h) = edr_params(1.0);
        assert_eq!(h, 1.0);
        assert_eq!(k, 1.0);
        assert_eq!(edr_shoulder(1.5, 1.0), shoulder(1.5, 1.0, 1.0));
        // headroom 越大，同一超白越亮
        assert!(edr_shoulder(2.0, 3.0) > edr_shoulder(2.0, 2.0));
    }

    #[test]
    fn gamut_convergence_pulls_out_of_range_back_into_target() {
        // 范围内原样
        assert_eq!(gamut_map(&[0.2, 0.4, 0.6], 1.0), [0.2, 0.4, 0.6]);
        // 超白通道收敛到范围内，亮度轴（同亮度中性色）保持
        let hi = gamut_map(&[2.0, 1.0, 0.5], 1.0);
        assert!(hi.iter().all(|c| (0.0..=1.0 + CLOSE).contains(c)));
        // 负通道（广色域副产物）被消除，其余通道仍有效
        let neg = gamut_map(&[-0.5, 0.2, 0.4], 1.0);
        assert!(neg.iter().all(|c| (0.0..=1.0 + CLOSE).contains(c)));
        assert!(neg[1] > 0.0 && neg[2] > 0.0);
        // 非有限输入归零
        assert_eq!(gamut_map(&[f32::NAN, 0.2, 0.3], 1.0), [0.0; 3]);
        // 更宽的 ceiling 保留更多亮度
        let pq = gamut_map(&[2.0, 1.6, 0.5], 4.9);
        assert!(pq[0] > gamut_map(&[2.0, 1.6, 0.5], 1.0)[0]);
    }

    #[test]
    fn segment_validation_and_normalization() {
        let mut seg = HdrSegment::initial(HdrBranch::PqMaster, SdrBase::Verified);
        assert!(seg.validate().is_ok());
        assert!(!seg.is_effective());
        seg.highlight_ev = 1.5;
        assert!(seg.validate().is_ok());
        assert!(seg.is_effective());
        seg.enabled = false;
        seg = seg.normalized();
        assert_eq!(seg.highlight_ev, 0.0);
        assert!(!seg.is_effective());

        seg.version = 99;
        assert_eq!(seg.validate(), Err(HdrError::UnsupportedSegmentVersion(99)));
        seg.version = HDR_SEGMENT_VERSION;
        seg.highlight_ev = 3.0;
        assert_eq!(seg.validate(), Err(HdrError::HighlightOutOfRange));
        seg.highlight_ev = f32::NAN;
        assert_eq!(seg.validate(), Err(HdrError::HighlightOutOfRange));
    }

    #[test]
    fn segment_canonical_separates_branches_ev_and_off() {
        let pq = HdrSegment::initial(HdrBranch::PqMaster, SdrBase::Verified);
        let apple = HdrSegment::initial(HdrBranch::AppleGainMap, SdrBase::Verified);
        assert_ne!(pq.imaging_canonical(), apple.imaging_canonical());
        let mut edited = pq.clone();
        edited.highlight_ev = 1.0;
        assert_ne!(pq.imaging_canonical(), edited.imaging_canonical());
        let mut off = edited.clone();
        off.enabled = false;
        off = off.normalized();
        assert!(off.imaging_canonical().ends_with(":off"));
    }

    #[test]
    fn blocked_segment_is_flagged() {
        let mut seg = HdrSegment::initial(HdrBranch::IsoGainMap, SdrBase::Verified);
        assert!(!seg.is_blocked());
        seg.blocked = Some(HdrBlocked::AuxiliaryCorrupt);
        assert!(seg.is_blocked());
    }
}
