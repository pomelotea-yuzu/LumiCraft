//! C20 · 胶片效果：胶片质感、辉光、颗粒三项可编辑设置与自研 CPU 算子。
//!
//! 分工：本模块只定义"设置是什么、怎样校验、怎样进身份、怎样算像素"。
//! 不打开任何资源、不读源路径；颗粒种子由调用方从已核对的原片内容指纹派生。
//!
//! 工作域为扩展线性 sRGB 的非预乘 f32 RGBA；`Y` 为线性亮度。
//! 顺序固定为 质感 → 辉光 → 颗粒（见设计 §D2），只施于完整 O 格。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_lossless,
    clippy::many_single_char_names,
    clippy::manual_clamp,
    clippy::bool_to_int_with_if,
    clippy::unreadable_literal,
    clippy::too_many_arguments,
    clippy::needless_range_loop,
    reason = "噪声格点、核索引与坐标换算都由有界 O 尺寸钳制；数值换算集中在算子实现"
)]

use serde::{Deserialize, Serialize};

use crate::plan::digest;

/// C20 写出的存档 schema：带合法 `film_style` 段（含全关自定义值）时写 v12。
/// 与 C13～C19 槽共存时优先，版本组按本号派生；无段仍走既有按槽派生。
pub const FILM_DOCUMENT_SCHEMA_VERSION: u32 = 12;
/// C20 的存档引擎标签。只是持久标签，成像／显影身份仍按基础语义计算。
pub const FILM_ENGINE_VERSION: &str = "0.13.0";
/// 段内版本：未知版本即使全关也拒绝（先校验后归一）。
pub const FILM_SEGMENT_VERSION: u32 = 1;
/// 算子语义版本；实现变化要递增并推进 `imaging_engine()` 的归一口径。
pub const FILM_OPERATOR_VERSION: u32 = 1;

/// 三项的默认值（新方案三项全关，但保留建议强度供单项复位）。
pub const DEFAULT_TEXTURE_PERCENT: u8 = 35;
pub const DEFAULT_GRAIN_PERCENT: u8 = 25;
pub const DEFAULT_GLOW_PERCENT: u8 = 30;
/// 强度上限（整数百分比）。
pub const FILM_STRENGTH_MAX: u8 = 100;

/// 三项强度在稳定选择键里的名字，供预设／同步共用同一套投影。
pub const FILM_TEXTURE_KEY: &str = "style.film_texture";
pub const FILM_GRAIN_KEY: &str = "style.film_grain";
pub const FILM_GLOW_KEY: &str = "style.film_glow";
/// 全部胶片选择键，顺序即呈现顺序；与三星选择表同源。
pub const FILM_SELECT_KEYS: [&str; 3] = [FILM_TEXTURE_KEY, FILM_GRAIN_KEY, FILM_GLOW_KEY];

/// 胶片段字段的校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilmError {
    AllocationFailed,
    /// 段版本未知。
    UnsupportedVersion(u32),
    /// 强度越出 0…100。
    StrengthOutOfRange,
    /// 分段值非有限（辉光／颗粒的派生产物）。
    NonFinite,
}

impl core::fmt::Display for FilmError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::AllocationFailed => f.write_str("film.allocation"),
            Self::UnsupportedVersion(v) => write!(f, "film.version ({v})"),
            Self::StrengthOutOfRange => f.write_str("film.strength"),
            Self::NonFinite => f.write_str("film.non_finite"),
        }
    }
}

impl std::error::Error for FilmError {}

/// 一个分量：开关 + 整数强度。关闭保留数值；零强度保留开关状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilmComponent {
    pub enabled: bool,
    pub strength_percent: u8,
}

impl FilmComponent {
    const fn suggested(strength_percent: u8) -> Self {
        Self {
            enabled: false,
            strength_percent,
        }
    }

    /// 有效分量才会装入配方、进成像步骤与块键。
    #[must_use]
    pub const fn is_effective(self) -> bool {
        self.enabled && self.strength_percent > 0
    }

    #[must_use]
    pub const fn strength(self) -> f32 {
        self.strength_percent as f32 / FILM_STRENGTH_MAX as f32
    }

    #[must_use]
    pub fn reset(self) -> Self {
        Self {
            enabled: false,
            strength_percent: self.strength_percent,
        }
    }
}

/// 方案里的胶片段。版本独立于持久 schema；整段等于初值时归一为缺段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilmStyle {
    pub version: u32,
    pub texture: FilmComponent,
    pub grain: FilmComponent,
    pub glow: FilmComponent,
}

impl FilmStyle {
    /// 初值：三项全关、建议强度。整段等于它时归一为缺段。
    #[must_use]
    pub const fn initial() -> Self {
        Self {
            version: FILM_SEGMENT_VERSION,
            texture: FilmComponent::suggested(DEFAULT_TEXTURE_PERCENT),
            grain: FilmComponent::suggested(DEFAULT_GRAIN_PERCENT),
            glow: FilmComponent::suggested(DEFAULT_GLOW_PERCENT),
        }
    }

    /// 严格校验：版本必须认识、三项强度都在 0…100。先于任何归一执行。
    ///
    /// # Errors
    ///
    /// 未知版本或越界强度。
    pub fn validate(&self) -> Result<(), FilmError> {
        if self.version != FILM_SEGMENT_VERSION {
            return Err(FilmError::UnsupportedVersion(self.version));
        }
        for strength in [
            self.texture.strength_percent,
            self.grain.strength_percent,
            self.glow.strength_percent,
        ] {
            if strength > FILM_STRENGTH_MAX {
                return Err(FilmError::StrengthOutOfRange);
            }
        }
        Ok(())
    }

    /// 整段初值时归一为缺段。
    #[must_use]
    pub fn normalized(self) -> Option<Self> {
        (self != Self::initial()).then_some(self)
    }

    /// 是否至少有一个有效分量（决定要不要进成像步骤与块键）。
    #[must_use]
    pub const fn has_effective(&self) -> bool {
        self.texture.is_effective() || self.glow.is_effective() || self.grain.is_effective()
    }

    /// 分量按稳定选择键取值。
    #[must_use]
    pub fn component(self, key: &str) -> Option<FilmComponent> {
        match key {
            FILM_TEXTURE_KEY => Some(self.texture),
            FILM_GRAIN_KEY => Some(self.grain),
            FILM_GLOW_KEY => Some(self.glow),
            _ => None,
        }
    }

    /// 按选择键写回一个分量。
    #[must_use]
    pub fn with_component(mut self, key: &str, component: FilmComponent) -> Self {
        match key {
            FILM_TEXTURE_KEY => self.texture = component,
            FILM_GRAIN_KEY => self.grain = component,
            FILM_GLOW_KEY => self.glow = component,
            _ => {}
        }
        self
    }

    /// 编辑身份：字段完整进档，含关闭与零值，使不同设置产生不同修订。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "film_style".to_string(),
            format!("v:{}", self.version),
            format!(
                "texture:{}:{:03}",
                self.texture.enabled as u8, self.texture.strength_percent
            ),
            format!(
                "grain:{}:{:03}",
                self.grain.enabled as u8, self.grain.strength_percent
            ),
            format!(
                "glow:{}:{:03}",
                self.glow.enabled as u8, self.glow.strength_percent
            ),
        ]
    }

    /// 有效成像身份：只有开启且非零的分量进成像／块键，含算子版本。
    /// 关闭或零值即使设置入档也不改变成像身份。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "film".to_string(),
            format!("operand:{}", FILM_OPERATOR_VERSION),
        ];
        if self.texture.is_effective() {
            parts.push(format!("texture:{:03}", self.texture.strength_percent));
        }
        if self.glow.is_effective() {
            parts.push(format!("glow:{:03}", self.glow.strength_percent));
        }
        if self.grain.is_effective() {
            parts.push(format!("grain:{:03}", self.grain.strength_percent));
        }
        parts
    }

    #[must_use]
    pub fn imaging_identity(&self) -> String {
        digest(&self.imaging_canonical())
    }
}

/// 从原片内容指纹（sha256 十六进制串）取前 8 字节大端作颗粒种子。
///
/// 只接受至少 16 个十六进制字符；不足时零填充。调用方保证传入的是已核对的源摘要。
#[must_use]
pub fn grain_seed(source_hex: &str) -> u64 {
    fn nibble(byte: u8) -> u8 {
        match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => 0,
        }
    }
    let bytes = source_hex.as_bytes();
    let mut seed = 0u64;
    for index in 0..8 {
        let hi = bytes.get(index * 2).map_or(0, |b| nibble(*b));
        let lo = bytes.get(index * 2 + 1).map_or(0, |b| nibble(*b));
        seed = (seed << 8) | u64::from((hi << 4) | lo);
    }
    seed
}

/// `SplitMix64` 的 64 位混合终结器（不推进状态），乘法按 `u64` 环绕。
#[must_use]
pub const fn splitmix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[inline]
const fn linear_luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 质感：以等价增益乘 RGB，保持通道比例；0<Y<1 才作用，黑白锚点不动。
#[inline]
fn texture_gain(y: f32, u: f32) -> f32 {
    if y <= 0.0 || y >= 1.0 {
        return 1.0;
    }
    let t = y + 0.45 * u * y * (1.0 - y) * (2.0 * y - 1.0);
    t / y
}

/// 辉光半径与 sigma：随 O 短边，夹在 [1,48]，sigma 不小于 0.5。
#[must_use]
pub fn glow_radius(width: u32, height: u32) -> u32 {
    let short = width.min(height);
    let scaled = (0.006 * short as f32).round() as u32;
    scaled.clamp(1, 48)
}

#[must_use]
pub fn glow_sigma(radius: u32) -> f32 {
    (radius as f32 / 3.0).max(0.5)
}

/// 颗粒噪声格边长：随 O 短边，夹在 [1,8]。
#[must_use]
pub fn grain_step(width: u32, height: u32) -> u32 {
    let short = width.min(height);
    (short as f32 / 1800.0).round().max(1.0).min(8.0) as u32
}

#[inline]
fn lattice_noise(seed: u64, i: i64, j: i64) -> f32 {
    let key = seed ^ (((i as u64) << 32) | (j as u64 & 0xffff_ffff));
    let n = splitmix64(key) >> 40;
    n as f32 / 8388608.0 - 1.0
}

#[inline]
fn grain_noise(seed: u64, step: u32, x: u32, y: u32) -> f32 {
    let fx = x as f32 / step as f32;
    let fy = y as f32 / step as f32;
    let i = fx.floor() as i64;
    let j = fy.floor() as i64;
    let tx = fx - i as f32;
    let ty = fy - j as f32;
    let a = lattice_noise(seed, i, j);
    let b = lattice_noise(seed, i + 1, j);
    let c = lattice_noise(seed, i, j + 1);
    let d = lattice_noise(seed, i + 1, j + 1);
    (a * (1.0 - tx) + b * tx) * (1.0 - ty) + (c * (1.0 - tx) + d * tx) * ty
}

/// 一行高斯核（归一化）；半径之外按零贡献，不在块边重新归一。
fn gaussian_kernel(sigma: f32, radius: u32) -> Vec<f32> {
    let mut kernel = Vec::with_capacity((2 * radius + 1) as usize);
    let mut total = 0.0f32;
    for offset in -(radius as i32)..=(radius as i32) {
        let value = (-(offset as f32) * offset as f32 / (2.0 * sigma * sigma)).exp();
        kernel.push(value);
        total += value;
    }
    for value in &mut kernel {
        *value /= total;
    }
    kernel
}

/// 生成辉光亮度场：`alpha · smoothstep(0.60,1.00,Y) · clamp(Y-0.60,0,1)`。
/// 透明 RGB 不发光（alpha 乘子）；非有限输入按零贡献旁路。
fn glow_field(px: &[f32], index: usize) -> f32 {
    let alpha = px[index + 3];
    if alpha <= 0.0 || !alpha.is_finite() {
        return 0.0;
    }
    let y = linear_luma(px[index], px[index + 1], px[index + 2]);
    if !y.is_finite() {
        return 0.0;
    }
    alpha * smoothstep(0.60, 1.00, y) * (y - 0.60).clamp(0.0, 1.0)
}

/// 可分离有限高斯：先在 Y 方向卷积成 `tmp`，再在 X 方向卷积回 `field`。
/// 画幅外按零贡献，块边只裁权重，不重新归一。
fn blur_separable(
    field: &[f32],
    tmp: &mut [f32],
    out: &mut [f32],
    width: u32,
    height: u32,
    radius: u32,
) {
    let kernel = gaussian_kernel(glow_sigma(radius), radius);
    let w = width as usize;
    let h = height as usize;
    let r = radius as i32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            for (k, weight) in kernel.iter().enumerate() {
                let sy = y as i32 + k as i32 - r;
                if sy >= 0 && (sy as usize) < h {
                    sum += field[sy as usize * w + x] * weight;
                }
            }
            tmp[y * w + x] = sum;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            for (k, weight) in kernel.iter().enumerate() {
                let sx = x as i32 + k as i32 - r;
                if sx >= 0 && (sx as usize) < w {
                    sum += tmp[y * w + sx as usize] * weight;
                }
            }
            out[y * w + x] = sum;
        }
    }
}

/// 已解释的、可直接执行的胶片参数。只由 `FilmStyle` 的有效分量派生。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilmOps {
    pub texture: Option<f32>,
    pub glow: Option<f32>,
    pub grain: Option<(f32, u64)>, // (u, seed)
}

impl FilmOps {
    #[must_use]
    pub fn from_style(style: &FilmStyle, seed: u64) -> Self {
        Self {
            texture: style
                .texture
                .is_effective()
                .then(|| style.texture.strength()),
            glow: style.glow.is_effective().then(|| style.glow.strength()),
            grain: style
                .grain
                .is_effective()
                .then(|| (style.grain.strength(), seed)),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.texture.is_none() && self.glow.is_none() && self.grain.is_none()
    }
}

/// 辉光在完整 O 格上的临时量：亮度场、两遍卷积各一份 f32 缓冲。
/// 供分配前计费；质感与颗粒逐像素、不另占整图临时量。
///
/// # Errors
///
/// 尺寸换算溢出。
pub fn film_scratch_bytes(width: u32, height: u32, ops: &FilmOps) -> Result<u64, FilmError> {
    if ops.glow.is_none() {
        return Ok(0);
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(FilmError::NonFinite)?;
    pixels.checked_mul(3 * 4).ok_or(FilmError::NonFinite)
}

/// 逐分量选择：未选项为 `None`（保留目标），选中项写确切开关与强度。
/// 供会话补丁 / 正式应用单次合并文档，避免整段覆盖未选分量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilmPatchParts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<FilmComponent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain: Option<FilmComponent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow: Option<FilmComponent>,
}

impl FilmPatchParts {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.texture.is_none() && self.grain.is_none() && self.glow.is_none()
    }

    /// 按稳定选择键取选中分量。
    #[must_use]
    pub fn selected(&self, key: &str) -> Option<FilmComponent> {
        match key {
            FILM_TEXTURE_KEY => self.texture,
            FILM_GRAIN_KEY => self.grain,
            FILM_GLOW_KEY => self.glow,
            _ => None,
        }
    }

    /// 把选中分量合并进基段；未选保留基段原值。
    #[must_use]
    pub fn merge(self, base: FilmStyle) -> FilmStyle {
        let mut out = base;
        if let Some(component) = self.texture {
            out.texture = component;
        }
        if let Some(component) = self.grain {
            out.grain = component;
        }
        if let Some(component) = self.glow {
            out.glow = component;
        }
        out
    }
}

/// 已解释的胶片绑定：只从快照的有效分量与已核对源指纹派生，进配方后执行侧只从这里取值。
/// 不含任何源路径或时刻；颗粒种子按源内容指纹固定。
#[derive(Debug, Clone, PartialEq)]
pub struct FilmBinding {
    ops: FilmOps,
    canonical: Vec<String>,
    identity: String,
}

impl FilmBinding {
    /// 无有效分量时不产生绑定（调用方先判 `style.has_effective()`）。
    #[must_use]
    pub fn new(style: &FilmStyle, source_hex: &str) -> Self {
        let seed = grain_seed(source_hex);
        let ops = FilmOps::from_style(style, seed);
        let mut canonical = vec!["film.binding".to_string(), format!("seed:{seed:016x}")];
        canonical.extend(style.imaging_canonical());
        let identity = digest(&canonical);
        Self {
            ops,
            canonical,
            identity,
        }
    }

    #[must_use]
    pub const fn ops(&self) -> &FilmOps {
        &self.ops
    }

    #[must_use]
    pub fn canonical(&self) -> &[String] {
        &self.canonical
    }

    #[must_use]
    pub fn identity(&self) -> &str {
        &self.identity
    }
}

/// 在完整 O 格上按 质感 → 辉光 → 颗粒 顺序施加效果。
///
/// `frame` 为长度 `w*h*4` 的非预乘 f32 RGBA；alpha 全程不变。非有限结果按旁路处理，
/// 不发布坏帧。此函数是小夹具的整图参考实现；正式分带／块执行在 T04 复用同一算子。
///
/// # Errors
///
/// 出现非有限中间结果时返回 [`FilmError::NonFinite`]。
pub fn apply_film(
    frame: &mut [f32],
    width: u32,
    height: u32,
    ops: &FilmOps,
) -> Result<(), FilmError> {
    apply_film_at(frame, width, height, width, height, ops, 0, 0)
}

/// 带全局 O 原点的施加：供分带／块执行复用，颗粒相位与辉光 halo 都按全局 O 坐标。
///
/// `origin_x/origin_y` 是 `frame` 第 0 行 0 列在完整 O 格中的坐标；调用方负责让 frame
/// 携带足够的 halo 行（辉光半径）以使输出行不被截断。phi 与颗粒种子只依赖全局坐标，
/// 因此视口移动与块序不改变噪声图样。
///
/// # Errors
///
/// 出现非有限中间结果时返回 [`FilmError::NonFinite`]。
pub fn apply_film_at(
    frame: &mut [f32],
    width: u32,
    height: u32,
    full_width: u32,
    full_height: u32,
    ops: &FilmOps,
    origin_x: u32,
    origin_y: u32,
) -> Result<(), FilmError> {
    if ops.is_empty() {
        return Ok(());
    }
    let w = width as usize;
    let h = height as usize;
    if frame.len() < w * h * 4 {
        return Err(FilmError::NonFinite);
    }
    // 1) 质感：逐像素等价增益。
    if let Some(u) = ops.texture {
        for index in 0..w * h {
            let base = index * 4;
            let y = linear_luma(frame[base], frame[base + 1], frame[base + 2]);
            let gain = texture_gain(y, u);
            for channel in 0..3 {
                frame[base + channel] *= gain;
            }
        }
    }
    // 2) 辉光：提取可见高光场 → 可分离高斯 → 等量加到可见接收像素 RGB。
    if let Some(u) = ops.glow {
        let radius = glow_radius(full_width, full_height);
        let size = w * h;
        let zeroed = || {
            crate::work::storage::FloatSamples::filled(size, 0.0)
                .map_err(|_| FilmError::AllocationFailed)
        };
        let mut field = zeroed()?;
        let mut tmp = zeroed()?;
        let mut blurred = zeroed()?;
        for index in 0..size {
            field[index] = glow_field(frame, index * 4);
        }
        blur_separable(&field, &mut tmp, &mut blurred, width, height, radius);
        for index in 0..size {
            let add = 0.45 * u * blurred[index];
            if !add.is_finite() {
                return Err(FilmError::NonFinite);
            }
            if frame[index * 4 + 3] > 0.0 && add != 0.0 {
                for channel in 0..3 {
                    frame[index * 4 + channel] += add;
                }
            }
        }
    }
    // 3) 颗粒：辉光后的 t 包络 + O 坐标确定性噪声，alpha 不变。
    if let Some((u, seed)) = ops.grain {
        // 颗粒尺度与相位只由完整 O 短边和全局坐标决定，不随带高／块形状变化。
        let step = grain_step(full_width, full_height).max(1);
        for y in 0..height {
            for x in 0..width {
                let base = (y as usize * w + x as usize) * 4;
                let t = linear_luma(frame[base], frame[base + 1], frame[base + 2]).clamp(0.0, 1.0);
                let envelope = 0.035 * u * 4.0 * t * (1.0 - t);
                let noise = grain_noise(seed, step, x + origin_x, y + origin_y);
                let delta = envelope * noise;
                if !delta.is_finite() {
                    return Err(FilmError::NonFinite);
                }
                for channel in 0..3 {
                    frame[base + channel] += delta;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_normalizes_to_none() {
        assert_eq!(FilmStyle::initial().normalized(), None);
    }

    #[test]
    fn custom_all_off_keeps_segment() {
        let mut style = FilmStyle::initial();
        style.grain.strength_percent = 42;
        assert!(style.normalized().is_some());
        assert!(!style.has_effective());
    }

    #[test]
    fn validate_rejects_unknown_version_before_normalize() {
        let mut style = FilmStyle::initial();
        style.version = 99;
        assert_eq!(style.validate(), Err(FilmError::UnsupportedVersion(99)));
    }

    #[test]
    fn validate_rejects_out_of_range_strength() {
        let mut style = FilmStyle::initial();
        style.texture.strength_percent = 101;
        assert_eq!(style.validate(), Err(FilmError::StrengthOutOfRange));
    }

    #[test]
    fn imaging_identity_only_counts_effective_components() {
        let base = FilmStyle::initial();
        let mut off_high = base;
        off_high.grain.strength_percent = 99;
        assert_eq!(base.imaging_identity(), off_high.imaging_identity());
        let mut on = base;
        on.grain.enabled = true;
        assert_ne!(base.imaging_identity(), on.imaging_identity());
    }

    #[test]
    fn grain_seed_takes_first_eight_bytes_big_endian() {
        assert_eq!(grain_seed("0102030405060708abcdef"), 0x0102_0304_0506_0708);
        assert_eq!(grain_seed("01"), 0x0100_0000_0000_0000);
    }

    #[test]
    fn texture_curve_anchors_and_direction() {
        assert_eq!(texture_gain(0.0, 1.0), 1.0);
        assert_eq!(texture_gain(1.0, 1.0), 1.0);
        assert!(texture_gain(0.1, 1.0) < 1.0, "暗部趾应压低");
        assert!(texture_gain(0.9, 1.0) > 1.0, "高光肩应抬起");
    }

    #[test]
    fn glow_field_requires_visible_highlight() {
        let mut px = [0.0f32, 0.0, 0.0, 0.0];
        assert_eq!(glow_field(&px, 0), 0.0, "透明 RGB 不发光");
        px = [1.0, 1.0, 1.0, 1.0];
        assert!(glow_field(&px, 0) > 0.0);
        px = [0.3, 0.3, 0.3, 1.0];
        assert_eq!(glow_field(&px, 0), 0.0, "非高光不发光");
    }

    #[test]
    fn grain_is_deterministic_per_source_and_coordinate() {
        let seed = grain_seed("0011223344556677");
        let a = grain_noise(seed, 1, 37, 19);
        let b = grain_noise(seed, 1, 37, 19);
        let c = grain_noise(seed, 1, 38, 19);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn apply_texture_preserves_alpha_and_channel_ratio() {
        let mut frame = vec![0.2f32, 0.4, 0.6, 0.5, 0.9, 0.9, 0.9, 0.25];
        let mut style = FilmStyle::initial();
        style.texture.enabled = true;
        style.texture.strength_percent = 100;
        let ops = FilmOps::from_style(&style, 0);
        apply_film(&mut frame, 2, 1, &ops).expect("texture");
        assert_eq!(frame[3], 0.5);
        assert_eq!(frame[7], 0.25);
        // 同一像素三路乘相同增益，比例保持（白色锚点 0.9 附近变化很小）。
        let ratio_before = 0.6 / 0.2;
        let ratio_after = frame[2] / frame[0];
        assert!((ratio_before - ratio_after).abs() < 1e-5);
    }

    #[test]
    fn apply_glow_spreads_to_neighbor_without_touching_alpha() {
        let width = 16u32;
        let height = 16u32;
        let mut frame = vec![0.0f32; (width * height * 4) as usize];
        // 整幅可见（alpha=1）、四周黑；中心一个亮点。透明像素不是可见接收者。
        for index in 0..(width * height) as usize {
            frame[index * 4 + 3] = 1.0;
        }
        let center = (8usize * width as usize + 8) * 4;
        frame[center] = 1.0;
        frame[center + 1] = 1.0;
        frame[center + 2] = 1.0;
        frame[center + 3] = 1.0;
        let mut style = FilmStyle::initial();
        style.glow.enabled = true;
        style.glow.strength_percent = 100;
        let ops = FilmOps::from_style(&style, 0);
        apply_film(&mut frame, width, height, &ops).expect("glow");
        let neighbor = (8usize * width as usize + 9) * 4;
        assert!(frame[neighbor] > 0.0, "亮源应向邻域扩散");
        assert_eq!(frame[neighbor + 3], 1.0, "alpha 不变");
    }

    #[test]
    fn empty_ops_leaves_frame_untouched() {
        let mut frame = vec![0.3f32, 0.4, 0.5, 1.0];
        let ops = FilmOps::from_style(&FilmStyle::initial(), 0);
        apply_film(&mut frame, 1, 1, &ops).expect("noop");
        assert_eq!(frame, vec![0.3, 0.4, 0.5, 1.0]);
    }
}
