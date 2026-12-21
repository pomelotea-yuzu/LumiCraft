//! C21 · 镜头虚化：一个方案一个确认深度，焦点存源坐标，强度可独立调整。
//!
//! 分工：本模块只定义"设置与确认对象是什么、怎样严格校验、怎样进身份、怎样取深度"。
//! 不打开资源、不调用模型、不读源路径；模型解释版本与对象内容摘要由调用方绑定。
//!
//! 工作域：焦点与深度格坐标都是方向校正后的源网格 S；深度为相对逆深度（数值越大越近），
//! 取值 [0,1]，0 仅用于无效格。虚化算子在完整照片格 P 上执行（见设计 §D3）。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    clippy::too_many_arguments,
    reason = "格点/坐标换算与定点深度编码由有界 P/S 尺寸钳制，集中在本模块"
)]

use serde::{Deserialize, Serialize};

use crate::plan::digest;

/// C21 写出的存档 schema：含合法 `lens_blur` 段（含合法全关）时写 v13。
/// 与 C20 及更早槽共存时优先，版本组按本号派生；无段仍走既有按槽派生。
pub const LENS_DOCUMENT_SCHEMA_VERSION: u32 = 13;
/// C21 的存档引擎标签。只是持久标签，成像／显影身份仍按基础语义计算。
pub const LENS_ENGINE_VERSION: &str = "0.14.0";
/// 段内版本：未知版本即使全关也拒绝（先校验后归一）。
pub const LENS_SEGMENT_VERSION: u32 = 1;
/// 算子语义版本；实现变化要递增并推进 `imaging_engine()` 归一口径。
pub const LENS_OPERATOR_VERSION: u32 = 1;
/// 深度对象的规范格式版本：解释、栅格布局或编码变化都要递增。
pub const DEPTH_OBJECT_VERSION: u32 = 1;
/// 每格最大边长：D1 固定 518×518 上限。
pub const DEPTH_MAX_SIDE: u32 = 518;
/// 强度上限（整数百分比）。
pub const LENS_STRENGTH_MAX: u8 = 100;
/// 首次确认的默认强度。
pub const DEFAULT_LENS_STRENGTH: u8 = 50;
/// 亮度引导权重用的线性亮度尺度（与 D3 的 0.10 匹配，仅记版本，不在此计算）。
pub const LENS_LUMA_SCALE: f32 = 0.10;

/// 段或对象的校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LensError {
    /// 段版本未知。
    UnsupportedSegmentVersion(u32),
    /// 深度对象版本未知。
    UnsupportedObjectVersion(u32),
    /// 强度越出 0…100。
    StrengthOutOfRange,
    /// 焦点坐标非有限或越出 [0,1]。
    FocusOutOfRange,
    /// 焦深越出 [0,1]。
    FocusDepthOutOfRange,
    /// 对象尺寸为 0 或超过 518。
    BadRasterSize,
    /// BLOB 实长与 width×height×3 不符（深度 u16 + 引导 u8）。
    RasterLengthMismatch,
    /// 对象解释／模型版本不匹配。
    InterpretationMismatch,
    /// 对象来源／显影键与文档引用不符。
    BindingMismatch,
}

impl core::fmt::Display for LensError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedSegmentVersion(v) => write!(f, "lens.segment_version ({v})"),
            Self::UnsupportedObjectVersion(v) => write!(f, "lens.object_version ({v})"),
            Self::StrengthOutOfRange => f.write_str("lens.strength"),
            Self::FocusOutOfRange => f.write_str("lens.focus"),
            Self::FocusDepthOutOfRange => f.write_str("lens.focus_depth"),
            Self::BadRasterSize => f.write_str("lens.raster_size"),
            Self::RasterLengthMismatch => f.write_str("lens.raster_length"),
            Self::InterpretationMismatch => f.write_str("lens.interpretation"),
            Self::BindingMismatch => f.write_str("lens.binding"),
        }
    }
}

impl std::error::Error for LensError {}

/// 一个方案一个确认深度的设置槽。对象本体在档库，不内联在文档里。
///
/// 焦点是方向校正 S 上的归一化定点坐标，焦深是该点的相对逆深度；换焦只改这两个值，
/// 不重写深度栅格。解释版本在确认时冻结，与当前安装的供应者版本分离。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LensBlurSlot {
    pub version: u32,
    /// 确认深度对象 ID（档库对象）；参与成像身份。
    pub object_id: String,
    /// 确认时冻结的深度解释版本（模型 + 预处理 + 归一化 + 代理映射）。
    pub interpretation: u32,
    /// 焦点在方向校正 S 上的归一化坐标。
    pub focus_x: f32,
    pub focus_y: f32,
    /// 焦点处的相对逆深度 [0,1]。
    pub focus_depth: f32,
    pub enabled: bool,
    /// 整数强度百分比 0…100；0 强度时成像旁路。
    pub strength_percent: u8,
}

impl LensBlurSlot {
    /// 合法全关的初值（首次确认前的占位，正常不落库）。
    #[must_use]
    pub const fn initial() -> Self {
        Self {
            version: LENS_SEGMENT_VERSION,
            object_id: String::new(),
            interpretation: LENS_OPERATOR_VERSION,
            focus_x: 0.5,
            focus_y: 0.5,
            focus_depth: 0.5,
            enabled: false,
            strength_percent: DEFAULT_LENS_STRENGTH,
        }
    }

    /// 严格校验：段版本、坐标、焦深、强度。先于任何归一或旁路判断。
    ///
    /// # Errors
    ///
    /// 任一字段非法时返回对应 [`LensError`]。
    pub fn validate(&self) -> Result<(), LensError> {
        if self.version != LENS_SEGMENT_VERSION {
            return Err(LensError::UnsupportedSegmentVersion(self.version));
        }
        if self.strength_percent > LENS_STRENGTH_MAX {
            return Err(LensError::StrengthOutOfRange);
        }
        if !self.focus_x.is_finite()
            || !self.focus_y.is_finite()
            || !(0.0..=1.0).contains(&self.focus_x)
            || !(0.0..=1.0).contains(&self.focus_y)
        {
            return Err(LensError::FocusOutOfRange);
        }
        if !self.focus_depth.is_finite() || !(0.0..=1.0).contains(&self.focus_depth) {
            return Err(LensError::FocusDepthOutOfRange);
        }
        Ok(())
    }

    /// 实际生效且需要解析深度对象：启用、强度非零且引用了对象。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled && self.strength_percent > 0 && !self.object_id.is_empty()
    }

    /// 合法停用（含零强度或全关自定义值）：保留设置但不消费深度对象。
    #[must_use]
    pub fn is_legal_bypass(&self) -> bool {
        !self.is_effective()
    }

    /// 整段等于初值时归一为缺段。
    #[must_use]
    pub fn normalized(self) -> Option<Self> {
        (self != Self::initial()).then_some(self)
    }

    /// 身份规范串：字段完整进档，含停用与零值，使不同设置产生不同修订；
    /// 但持久引擎标签不进这里，旁路不污染成像身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "lens_blur".to_string(),
            format!("v:{}", self.version),
            self.object_id.clone(),
            format!("i:{}", self.interpretation),
            format!("f:{:.6},{:.6}", self.focus_x, self.focus_y),
            format!("fd:{:.6}", self.focus_depth),
            format!("e:{}", self.enabled as u8),
            format!("s:{:03}", self.strength_percent),
        ]
    }

    /// 编辑身份摘要。
    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }

    /// 期望引用：从确切方案推导，随配方核对附件，不由附件自证。
    #[must_use]
    pub fn expected_ref(&self, source_hex: &str, develop_key: &str) -> LensBlurRef {
        LensBlurRef {
            object_id: self.object_id.clone(),
            interpretation: self.interpretation,
            focus_x: self.focus_x,
            focus_y: self.focus_y,
            focus_depth: self.focus_depth,
            enabled: self.enabled,
            strength_percent: self.strength_percent,
            source_hex: source_hex.to_string(),
            develop_key: develop_key.to_string(),
        }
    }
}

/// 期望引用：方案设置 + 源/显影绑定；核对确认对象时逐字段比对。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LensBlurRef {
    pub object_id: String,
    pub interpretation: u32,
    pub focus_x: f32,
    pub focus_y: f32,
    pub focus_depth: f32,
    pub enabled: bool,
    pub strength_percent: u8,
    pub source_hex: String,
    pub develop_key: String,
}

/// 确认深度对象：规范栅格 + 来源/显影/解释绑定 + 有效格映射 + 内容摘要。
/// 对象本体（栅格字节）在档库 BLOB；这里是与方案引用核对的元数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthObjectRef {
    /// 确认对象 ID（档库对象主键），同时在方案槽里引用。
    pub object_id: String,
    pub version: u32,
    /// 解释版本，与方案槽直接核对（模型 + 预处理 + 归一化 + 代理映射的整体版本）。
    pub interpretation: u32,
    /// 模型 + 权重 + 运行配置的签名摘要，随解释版本一并冻结、进身份。
    pub model_signature: String,
    /// 规范源内容摘要。
    pub source_hex: String,
    /// 实际显影键（分析输入身份）。
    pub develop_key: String,
    /// 规范深度栅格尺寸（模型输出分辨率，如 518×392）；`rect` 在此坐标系内。
    pub source_width: u32,
    pub source_height: u32,
    /// 有效格映射矩形（深度栅格坐标，格边坐标；铺边区不在其中）。
    pub rect: crate::analysis::CoverageRect,
    /// 规范栅格字节摘要（u16 深度 + u8 引导，按 rect 有效区）。
    pub content_hex: String,
}

impl DepthObjectRef {
    /// 严格校验对象元数据（不读 BLOB 本体，长度由服务侧按 rect 核）。
    ///
    /// # Errors
    ///
    /// 版本、尺寸或映射非法时返回对应 [`LensError`]。
    pub fn validate(&self) -> Result<(), LensError> {
        if self.version != DEPTH_OBJECT_VERSION && self.version != crate::DEPTH_OBJECT_VERSION_V2 {
            return Err(LensError::UnsupportedObjectVersion(self.version));
        }
        if self.source_width == 0
            || self.source_height == 0
            || self.source_width > DEPTH_MAX_SIDE
            || self.source_height > DEPTH_MAX_SIDE
        {
            return Err(LensError::BadRasterSize);
        }
        if self.rect.x0 >= self.rect.x1 || self.rect.y0 >= self.rect.y1 {
            return Err(LensError::BadRasterSize);
        }
        if self.rect.x1 > self.source_width || self.rect.y1 > self.source_height {
            return Err(LensError::BadRasterSize);
        }
        Ok(())
    }

    /// 有效区格数（checked，服务据此预租 BLOB 实长）。
    #[must_use]
    pub fn cell_count(&self) -> Option<u64> {
        u64::from(self.rect.width()).checked_mul(u64::from(self.rect.height()))
    }

    /// 每格字节数：u16 深度 + u8 引导。
    pub const BYTES_PER_CELL: u64 = 3;

    /// 规范对象 BLOB 实长（checked）。
    #[must_use]
    pub fn byte_len(&self) -> Option<u64> {
        self.cell_count()
            .and_then(|n| n.checked_mul(Self::BYTES_PER_CELL))
    }

    /// 与方案期望引用核对绑定与解释。
    ///
    /// # Errors
    ///
    /// 解释、来源或显影键不符时返回 [`LensError`]。
    pub fn matches(&self, expected: &LensBlurRef) -> Result<(), LensError> {
        if self.interpretation != expected.interpretation {
            return Err(LensError::InterpretationMismatch);
        }
        if self.source_hex != expected.source_hex || self.develop_key != expected.develop_key {
            return Err(LensError::BindingMismatch);
        }
        Ok(())
    }

    /// 对象身份摘要，进成像身份；不含本机路径或引用别名。
    #[must_use]
    pub fn identity(&self) -> String {
        digest(&[
            "depth-object".to_string(),
            self.object_id.clone(),
            self.version.to_string(),
            self.interpretation.to_string(),
            self.model_signature.clone(),
            self.source_hex.clone(),
            self.develop_key.clone(),
            format!("{}x{}", self.source_width, self.source_height),
            self.rect.canonical(),
            self.content_hex.clone(),
        ])
    }
}

/// 把定点深度码解为 [0,1] 相对逆深度；0 保留给无效格。
#[must_use]
pub const fn decode_depth(code: u16) -> Option<f32> {
    if code == 0 {
        return None;
    }
    Some((code as f32 - 1.0) / 65534.0)
}

/// 把 [0,1] 相对逆深度编码为 u16 定点；0 表示无效，1.0 饱和到 65535。
#[must_use]
pub fn encode_depth(depth: f32) -> u16 {
    if !depth.is_finite() {
        return 0;
    }
    let d = depth.clamp(0.0, 1.0);
    if d <= 0.0 {
        return 0;
    }
    (d * 65534.0).round() as u16 + 1
}

/// smoothstep(a,b,x)：clamp((x-a)/(b-a)) 后 3t²-2t³。
#[must_use]
pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let span = b - a;
    if span == 0.0 {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 虚化核的最大半径（P 格像素）：D3 锁定的 0.010×min(P宽,P高)，夹到 1…48。
#[must_use]
pub fn max_blur_radius(width: u32, height: u32) -> u32 {
    let raw = (0.010 * width.min(height) as f32).round() as i64;
    raw.clamp(1, 48) as u32
}

/// 在相对逆深度 `d`、焦点 `f`、强度比例 `u` 下的散景半径：
/// `r(d)=u*Rmax*smoothstep(0.025,0.70,|d-f|)`。
#[must_use]
pub fn blur_radius(d: f32, focus: f32, strength: f32, rmax: u32) -> f32 {
    strength * rmax as f32 * smoothstep(0.025, 0.70, (d - focus).abs())
}

#[derive(Debug, Clone, Copy)]
struct SubTap {
    x: usize,
    y: usize,
    b: f32,
}

/// 把一个盘点（P 格浮点坐标）展开为至多四个双线性子 tap，写入定长数组并返回个数。
///
/// 全尺寸散景是逐像素 17 盘点热循环，内层不再做任何堆分配。
fn expand_disk_point(
    px: f32,
    py: f32,
    width: usize,
    height: usize,
    out: &mut [SubTap; 4],
) -> usize {
    let gx = px.floor();
    let gy = py.floor();
    let fx = px - gx;
    let fy = py - gy;
    let x0 = gx as isize;
    let y0 = gy as isize;
    let mut n = 0;
    // 行优先四子 tap，权重为双线性系数 b。
    for (dx, dy, b) in [
        (0isize, 0isize, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let x = x0 + dx;
        let y = y0 + dy;
        if b <= 0.0 || x < 0 || y < 0 || x >= width as isize || y >= height as isize {
            continue;
        }
        out[n] = SubTap {
            x: x as usize,
            y: y as usize,
            b,
        };
        n += 1;
    }
    n
}

/// 盘采样方向的单位偏移（不含半径）：0.35(相位0°)/0.80(相位22.5°) 各八点，
/// 从 +X 沿 +Y 方向每 45° 递增。半径缩放放到逐像素内层，三角函数每帧只算一次。
fn unit_disk() -> [(f32, f32); 16] {
    let mut out = [(0.0f32, 0.0f32); 16];
    let mut k = 0;
    for (scale, phase_deg) in [(0.35f32, 0.0f32), (0.80, 22.5)] {
        let phase = phase_deg.to_radians();
        for i in 0..8 {
            let angle = phase + (i as f32) * (PI / 4.0);
            out[k] = (scale * angle.cos(), scale * angle.sin());
            k += 1;
        }
    }
    out
}

use core::f32::consts::PI;

/// 在完整照片格 P 上执行一次镜头虚化（D3）。
///
/// `src` 是前置几何/调色之后、C19 照片层放置之前的非预乘线性 RGBA（P 格，按行优先）。
/// `depth` 是同一 P 格的相对逆深度（越大越近，<0 表示该点无有效深度）。
/// `guide` 是 SDR 线性引导亮度（仅作诊断/版本，本核的方向门控用 `depth`）。
/// 输出写回 `src`：颜色在线性域预乘混色，alpha 保持接收点原值；全透明 RGBA 清零。
/// 强度为 0 或所有点深度无效时旁路（原样不变）。
pub fn apply_lens_blur(
    src: &mut [f32],
    depth: &[f32],
    guide: &[f32],
    width: u32,
    height: u32,
    focus: f32,
    strength_percent: u8,
) {
    let (w, h) = (width as usize, height as usize);
    if src.len() != w * h * 4 || depth.len() != w * h || guide.len() != w * h {
        return;
    }
    let u = f32::from(strength_percent) / LENS_STRENGTH_MAX as f32;
    if u <= 0.0 {
        return;
    }
    let rmax = max_blur_radius(width, height);
    let original = src.to_vec();
    // 近侧遮挡半径与方向表是整帧不变量，热循环内只做缩放。
    let r_near = blur_radius(1.0, focus, u, rmax);
    let do_near = r_near >= 0.5;
    let units = unit_disk();
    for py in 0..h {
        for px in 0..w {
            let pi = py * w + px;
            let p_alpha = original[pi * 4 + 3];
            if p_alpha <= 0.0 {
                // 全透明接收点：RGBA 清零。
                src[pi * 4..pi * 4 + 4].fill(0.0);
                continue;
            }
            let d_p = depth[pi];
            if d_p < 0.0 {
                continue; // 无有效深度：该点不做准确虚化。
            }
            let r_p = blur_radius(d_p, focus, u, rmax);
            // 收集底色子 tap 与近侧遮挡子 tap。
            let mut base_w = 0.0f32;
            let mut base_rgb = [0.0f32; 3];
            let mut near_w = 0.0f32;
            let mut near_rgb = [0.0f32; 3];
            for k in 0..17 {
                // 中心盘恒在；环点按当前半径缩放单位方向。
                let (ox, oy) = if k == 0 {
                    (0.0f32, 0.0f32)
                } else {
                    (r_p * units[k - 1].0, r_p * units[k - 1].1)
                };
                let mut taps = [SubTap { x: 0, y: 0, b: 0.0 }; 4];
                let count = expand_disk_point(px as f32 + ox, py as f32 + oy, w, h, &mut taps);
                for tap in &taps[..count] {
                    let qi = tap.y * w + tap.x;
                    let a_q = original[qi * 4 + 3];
                    if a_q <= 0.0 {
                        continue;
                    }
                    let d_q = depth[qi];
                    if d_q < 0.0 {
                        continue;
                    }
                    let b = tap.b;
                    // 底色：按深度接近度门控（保焦内、去远色混入）。
                    let gate = 1.0 - smoothstep(0.035, 0.10, (d_q - d_p).abs());
                    let wb = b * a_q * gate;
                    if wb > 0.0 {
                        let q = qi * 4;
                        base_rgb[0] += wb * original[q];
                        base_rgb[1] += wb * original[q + 1];
                        base_rgb[2] += wb * original[q + 2];
                        base_w += wb;
                    }
                    // 近侧遮挡：仅收比接收点/焦平面更近的样点，距离在样点自身半径内。
                    if do_near && d_q > (d_p + 0.035).max(focus + 0.025) {
                        let rq = blur_radius(d_q, focus, u, rmax);
                        let distance = ox.hypot(oy);
                        if rq > 0.0 {
                            let v = b * a_q * (1.0 - smoothstep(0.0, 1.0, distance / rq));
                            if v > 0.0 {
                                let q = qi * 4;
                                near_rgb[0] += v * original[q];
                                near_rgb[1] += v * original[q + 1];
                                near_rgb[2] += v * original[q + 2];
                                near_w += v;
                            }
                        }
                    }
                }
            }
            let mut rgb = if base_w > 0.0 && r_p >= 0.5 {
                [
                    base_rgb[0] / base_w,
                    base_rgb[1] / base_w,
                    base_rgb[2] / base_w,
                ]
            } else {
                [original[pi * 4], original[pi * 4 + 1], original[pi * 4 + 2]]
            };
            if near_w > 0.0 {
                let cover = (2.0 * near_w / 17.0).clamp(0.0, 1.0);
                let near = [
                    near_rgb[0] / near_w,
                    near_rgb[1] / near_w,
                    near_rgb[2] / near_w,
                ];
                for c in 0..3 {
                    rgb[c] = rgb[c] * (1.0 - cover) + near[c] * cover;
                }
            }
            src[pi * 4] = rgb[0];
            src[pi * 4 + 1] = rgb[1];
            src[pi * 4 + 2] = rgb[2];
            src[pi * 4 + 3] = p_alpha;
        }
    }
}

/// 执行侧的镜头虚化算子：规范深度栅格 + 确认焦点/强度 + 算子版本。
/// 由窄编译入口从已核对的深度对象与方案槽装配；进成像身份，不含本机路径。
#[derive(Debug, Clone, PartialEq)]
pub struct LensOps {
    /// 规范深度对象栅格（每格 u16 深度 + u8 引导，按 rect 行优先）。
    pub raster: std::sync::Arc<[u8]>,
    pub rect: crate::analysis::CoverageRect,
    pub source_width: u32,
    pub source_height: u32,
    pub focus_x: f32,
    pub focus_y: f32,
    pub focus_depth: f32,
    pub strength_percent: u8,
    pub interpretation: u32,
    /// 深度对象内容身份，进成像身份；不含焦点/强度（那两项另计）。
    pub content_identity: String,
}

impl LensOps {
    /// 执行身份：规范映射、深度内容、算子版本、焦点与强度；目标只进执行身份。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        vec![
            "lens_blur".to_string(),
            format!("op:{LENS_OPERATOR_VERSION}"),
            format!("interp:{}", self.interpretation),
            self.content_identity.clone(),
            format!("{}x{}", self.source_width, self.source_height),
            self.rect.canonical(),
            format!("f:{:.6},{:.6}", self.focus_x, self.focus_y),
            format!("fd:{:.6}", self.focus_depth),
            format!("s:{:03}", self.strength_percent),
        ]
    }

    /// 是否实际生效（启用且强度非零由槽保证；这里只确认栅格非空）。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.strength_percent > 0 && !self.raster.is_empty()
    }
}

/// 从规范深度对象栅格按格坐标双线性采样相对逆深度。
///
/// `raster` 每格 3 字节（u16 小端深度码 + u8 SDR 线性引导亮度），按 `rect` 行优先。
/// `gx`/`gy` 是深度栅格坐标（像素中心）；四邻中无效格（码 0）不参与，权重为双线性
/// 系数 × `1/(1+((Y_s−Y格)/LENS_LUMA_SCALE)^2)`（D3 的引导亮度门控）；`Y_s` 是
/// 实际显影前缀在接收点的 SDR 线性亮度，不从后置颜色取。无有效邻域返回 `None`。
#[must_use]
pub fn sample_depth_grid(
    raster: &[u8],
    rect: crate::analysis::CoverageRect,
    gx: f32,
    gy: f32,
    y_source: f32,
) -> Option<f32> {
    let (rw, rh) = (rect.width() as usize, rect.height() as usize);
    if rw == 0 || rh == 0 || raster.len() < rw * rh * 3 {
        return None;
    }
    let x = gx - rect.x0 as f32 - 0.5;
    let y = gy - rect.y0 as f32 - 0.5;
    let fx = x.floor();
    let fy = y.floor();
    let ax = x - fx;
    let ay = y - fy;
    let x0 = fx as isize;
    let y0 = fy as isize;
    let mut sum_w = 0.0f32;
    let mut sum_d = 0.0f32;
    for (dx, dy, b) in [
        (0isize, 0isize, (1.0 - ax) * (1.0 - ay)),
        (1, 0, ax * (1.0 - ay)),
        (0, 1, (1.0 - ax) * ay),
        (1, 1, ax * ay),
    ] {
        if b <= 0.0 {
            continue;
        }
        let cx = x0 + dx;
        let cy = y0 + dy;
        if cx < 0 || cy < 0 || cx >= rw as isize || cy >= rh as isize {
            continue;
        }
        let cell = (cy as usize * rw + cx as usize) * 3;
        let code = u16::from_le_bytes([raster[cell], raster[cell + 1]]);
        let Some(depth) = decode_depth(code) else {
            continue; // 无效格（码 0）不参与。
        };
        let guide_luma = f32::from(raster[cell + 2]) / 255.0;
        let luma_gate = 1.0 / (1.0 + ((y_source - guide_luma) / LENS_LUMA_SCALE).powi(2));
        let weight = b * luma_gate;
        sum_d += weight * depth;
        sum_w += weight;
    }
    if sum_w <= 0.0 {
        None
    } else {
        Some(sum_d / sum_w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot() -> LensBlurSlot {
        LensBlurSlot {
            object_id: "obj-1".into(),
            focus_x: 0.4,
            focus_y: 0.6,
            focus_depth: 0.7,
            enabled: true,
            strength_percent: 65,
            ..LensBlurSlot::initial()
        }
    }

    #[test]
    fn slot_validate_and_effective() {
        let s = slot();
        assert!(s.validate().is_ok());
        assert!(s.is_effective());
        assert!(!s.is_legal_bypass());
        assert_ne!(s.identity(), LensBlurSlot::initial().identity());
    }

    #[test]
    fn slot_rejects_bad_fields_before_bypass() {
        let mut s = slot();
        s.version = 99;
        assert_eq!(s.validate(), Err(LensError::UnsupportedSegmentVersion(99)));
        let mut s = slot();
        s.enabled = false;
        s.focus_x = 2.0;
        // 即使旁路，也先校验失败，不把坏段当全关。
        assert_eq!(s.validate(), Err(LensError::FocusOutOfRange));
        let mut s = slot();
        s.strength_percent = 101;
        assert_eq!(s.validate(), Err(LensError::StrengthOutOfRange));
    }

    #[test]
    fn legal_bypass_keeps_settings_but_no_object() {
        let mut s = slot();
        s.enabled = false;
        assert!(s.validate().is_ok());
        assert!(s.is_legal_bypass());
        assert!(!s.is_effective());
        let mut s = slot();
        s.strength_percent = 0;
        assert!(s.is_legal_bypass());
    }

    #[test]
    fn depth_roundtrip_and_invalid() {
        assert_eq!(decode_depth(0), None);
        for code in [1u16, 100, 32768, 65535] {
            let d = decode_depth(code).unwrap();
            let back = encode_depth(d);
            assert!(
                (i32::from(back) - i32::from(code)).abs() <= 1,
                "code {code} -> {back}"
            );
        }
        assert_eq!(encode_depth(f32::NAN), 0);
    }

    #[test]
    fn depth_object_raster_len_and_identity() {
        let obj = DepthObjectRef {
            object_id: "obj-1".into(),
            version: DEPTH_OBJECT_VERSION,
            interpretation: LENS_OPERATOR_VERSION,
            model_signature: "dadiv2s.f16.518x392.r1".into(),
            source_hex: "aa".into(),
            develop_key: "bb".into(),
            source_width: 518,
            source_height: 392,
            rect: crate::analysis::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 100,
                y1: 50,
            },
            content_hex: "cc".into(),
        };
        assert!(obj.validate().is_ok());
        assert_eq!(obj.byte_len(), Some(100 * 50 * 3));

        let mut bad = obj.clone();
        bad.rect.x1 = 519;
        assert_eq!(bad.validate(), Err(LensError::BadRasterSize));
    }

    #[test]
    fn canonical_distinguishes_focus_and_strength() {
        let a = slot();
        let mut b = a.clone();
        b.focus_x = 0.41;
        let mut c = a.clone();
        c.strength_percent = 66;
        assert_ne!(a.identity(), b.identity());
        assert_ne!(a.identity(), c.identity());
    }

    #[test]
    fn radius_and_smoothstep_contract() {
        assert_eq!(smoothstep(0.0, 1.0, -0.5), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 1.5), 1.0);
        assert!((smoothstep(0.0, 1.0, 0.5) - 0.5).abs() < 1e-6);
        assert_eq!(max_blur_radius(100, 80), 1); // 0.8 -> round 1
        assert_eq!(max_blur_radius(10000, 10000), 48); // 100 -> clamp 48
        let rmax = max_blur_radius(1000, 1000);
        assert_eq!(blur_radius(0.5, 0.5, 1.0, rmax), 0.0); // 焦点处无离焦
        assert!(blur_radius(0.0, 0.5, 1.0, rmax) > 0.0); // 远离焦点有离焦
        assert_eq!(blur_radius(0.0, 0.5, 0.0, rmax), 0.0); // 零强度
    }

    /// 构造竖直条纹（列交替黑白）的 P 格，测焦内/离焦的相邻差。
    fn stripes(w: usize, h: usize) -> Vec<f32> {
        let mut src = vec![0.0f32; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let v = if x % 2 == 0 { 0.9 } else { 0.1 };
                src[i] = v;
                src[i + 1] = v;
                src[i + 2] = v;
                src[i + 3] = 1.0;
            }
        }
        src
    }

    fn texture(src: &[f32], w: usize, h: usize) -> f32 {
        let mut sum = 0.0;
        let mut n = 0;
        for y in 0..h {
            for x in 0..w - 1 {
                let a = (y * w + x) * 4;
                sum += (src[a] - src[a + 4]).abs();
                n += 1;
            }
        }
        sum / n as f32
    }

    #[test]
    fn in_focus_keeps_texture_off_focus_blurs() {
        let (w, h) = (64usize, 64usize);
        let focus = 0.7;
        // 上半区深度=焦点（焦内），下半区深度=0.1（离焦），中间隔开避免边界串扰。
        let mut depth = vec![focus; w * h];
        for y in (h / 2 + 8)..h {
            for x in 0..w {
                depth[y * w + x] = 0.1;
            }
        }
        let guide = vec![0.5f32; w * h];
        let mut src = stripes(w, h);
        let before_focus = texture(&src[..w * h / 2 * 4], w, h / 2);
        apply_lens_blur(&mut src, &depth, &guide, w as u32, h as u32, focus, 100);
        // 焦内纹理保留（>90% 原值），离焦纹理明显下降。
        let after_focus = texture(&src[..w * h / 2 * 4], w, h / 2);
        let after_off = texture(&src[w * h / 2 * 4..], w, h / 2);
        assert!(
            after_focus > before_focus * 0.9,
            "焦内应保纹理: {after_focus} vs {before_focus}"
        );
        assert!(
            after_off < before_focus * 0.6,
            "离焦应模糊: {after_off} vs {before_focus}"
        );
    }

    #[test]
    fn transparent_pixels_zero_and_alpha_preserved() {
        let (w, h) = (16usize, 16usize);
        let mut src = stripes(w, h);
        // 中央一像素全透明
        src[(8 * w + 8) * 4 + 3] = 0.0;
        src[(8 * w + 8) * 4] = 0.7;
        let depth = vec![0.5f32; w * h];
        let guide = vec![0.5f32; w * h];
        apply_lens_blur(&mut src, &depth, &guide, w as u32, h as u32, 0.9, 100);
        let i = (8 * w + 8) * 4;
        assert_eq!(&src[i..i + 4], &[0.0, 0.0, 0.0, 0.0]);
        // 不透明点 alpha 不变
        let j = (4 * w + 4) * 4;
        assert_eq!(src[j + 3], 1.0);
    }

    #[test]
    fn zero_strength_is_bypass() {
        let (w, h) = (16usize, 16usize);
        let mut src = stripes(w, h);
        let before = src.clone();
        let depth = vec![0.1f32; w * h];
        let guide = vec![0.5f32; w * h];
        apply_lens_blur(&mut src, &depth, &guide, w as u32, h as u32, 0.9, 0);
        assert_eq!(src, before);
    }

    #[test]
    fn depth_grid_sample_bilinear_and_invalid() {
        let rect = crate::analysis::CoverageRect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };
        // 2×2：左上深 0.2/亮度高，右上深 0.8/亮度高，左下无效，右下深 0.6/亮度高。
        let mut raster = Vec::new();
        for (d, luma) in [(0.2f32, 200u8), (0.8, 200), (0.0, 0), (0.6, 200)] {
            raster.extend_from_slice(&encode_depth(d).to_le_bytes());
            raster.push(luma);
        }
        // 采样左上格点中心 (0.5,0.5)，Y_s 与引导亮度接近 -> 取该格深度 0.2。
        let d = sample_depth_grid(&raster, rect, 0.5, 0.5, 200.0 / 255.0).unwrap();
        assert!((d - 0.2).abs() < 0.01, "d={d}");
        // 采样中心 (1.0,1.0)：左下无效剔除，用其余三格双线性。
        let center = sample_depth_grid(&raster, rect, 1.0, 1.0, 200.0 / 255.0).unwrap();
        assert!(center > 0.2 && center < 0.8, "center={center}");
        // 全无效邻域 -> None
        let empty = vec![0u8; 2 * 2 * 3];
        assert!(sample_depth_grid(&empty, rect, 0.5, 0.5, 0.5).is_none());
    }
}
