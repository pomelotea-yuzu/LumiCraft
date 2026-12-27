//! V3-21 · 景深与动态模糊的像素求值（设计 §4）。
//!
//! 两项都在扩展线性工作空间求值，作用于完整照片格 P（照片层放置之前）。
//! 输入 `src` 是非预乘线性 RGBA（按行优先），输出写回 `src`：
//! - 邻域权重计入样本 alpha、作用范围与未保护比例；
//! - 先判子样本再按双线性插值，略过画外与全透明样本，按有效权重归一；
//! - 无可用邻域时保留接收点输入，保留接收点 alpha，透明区域不填色；
//! - 负通道与 HDR 超白不提前截断。
//!
//! 调用方负责从深度对象、修正笔迹与覆盖对象算出 `DofFields`（四分量权重、深度、
//! 范围、保护）；本模块只按这些场做像素求值，不认识对象、笔迹或模型。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    clippy::too_many_arguments,
    clippy::needless_range_loop,
    clippy::too_many_lines,
    clippy::missing_errors_doc,
    clippy::chunks_exact_to_as_chunks,
    clippy::struct_excessive_bools,
    reason = "格点/半径/采样换算由有界 P 格钳制，热循环内不分配；快路判定布尔集中在本模块"
)]

use core::f32::consts::PI;

use crate::photo_blur::{BokehShape, MotionMode, PhotoBlurError, PhotoBlurSegment};

/// 自动景深在深度 `d` 处的基础 `(近侧, 远侧)` 虚化权重（设计 §3）。
///
/// 远端 `a=focus−far_width`、近端 `b=focus+near_width`（`a≤b`）；`d` 在区间内清晰，
/// 近侧按 `d−b`、远侧按 `a−d` 从零平滑增长，`transition` 决定到达全量的深度差；
/// `transition=0` 用明确内外判定。无有效深度（`d<0`）返回 `(0,0)` 保持清楚。
#[must_use]
pub fn auto_dof_weights(
    d: f32,
    focus: f32,
    far_width: f32,
    near_width: f32,
    transition: f32,
) -> (f32, f32) {
    if d < 0.0 {
        return (0.0, 0.0);
    }
    let a = focus - far_width;
    let b = focus + near_width;
    let near = if d <= b {
        0.0
    } else if transition <= 0.0 {
        1.0
    } else {
        smoothstep01(0.0, transition, d - b)
    };
    let far = if d >= a {
        0.0
    } else if transition <= 0.0 {
        1.0
    } else {
        smoothstep01(0.0, transition, a - d)
    };
    (near, far)
}

/// 从确认段派生的可执行算子参数（不含外部覆盖对象本体）。
///
/// 作用范围/保护若在段里引用了覆盖对象，由服务层按引用求值成逐像素场后传入；
/// 本结构只携带段内参数与"是否全图无保护"的判定，供执行分派决定是否走直通快路。
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoBlurOps {
    /// 确认段的克隆，供执行层构造逐像素场（深度区间、笔迹、范围/保护）。
    pub segment: PhotoBlurSegment,
    pub dof: Option<DofParams>,
    pub motion: Option<MotionParams>,
    /// 景深是否自动来源（需要深度对象场）。
    pub dof_needs_depth: bool,
    /// V4-15：修正解释（段版本 2）——旧镜头虚化先于拖影、采用新景深才替换旧槽。
    pub corrected: bool,
    /// 景深作用范围是否全图且无覆盖副本/补擦（可直接用常数场）。
    pub dof_range_whole: bool,
    pub dof_protection_whole: bool,
    /// 动态模糊作用范围是否全图且无覆盖副本/补擦。
    pub motion_range_whole: bool,
    pub motion_protection_whole: bool,
}

impl PhotoBlurOps {
    /// 从段派生算子参数；无生效子项时返回 `None`。
    #[must_use]
    pub fn from_segment(segment: &PhotoBlurSegment) -> Option<Self> {
        let dof = segment.depth.as_ref().and_then(|d| {
            if !d.is_effective() {
                return None;
            }
            Some((
                DofParams {
                    bokeh_shape: d.bokeh_shape,
                    foreground: f32::from(d.foreground_strength) / 100.0,
                    background: f32::from(d.background_strength) / 100.0,
                },
                d.needs_depth(),
                !d.range.is_constrained(),
                !d.protection.is_constrained(),
            ))
        });
        let motion = segment.motion.as_ref().and_then(|m| {
            if !m.is_effective() {
                return None;
            }
            Some((
                MotionParams {
                    mode: m.mode,
                    angle_degrees: m.angle_degrees,
                    center_x: m.center_x,
                    center_y: m.center_y,
                    length: f32::from(m.length) / crate::BLUR_TICKS as f32,
                    falloff: f32::from(m.falloff) / crate::BLUR_TICKS as f32,
                },
                !m.range.is_constrained(),
                !m.protection.is_constrained(),
            ))
        });
        if dof.is_none() && motion.is_none() {
            return None;
        }
        let (dof_params, dof_needs_depth, dof_range_whole, dof_protection_whole) = match dof {
            Some(v) => (Some(v.0), v.1, v.2, v.3),
            None => (None, false, true, true),
        };
        let (motion_params, motion_range_whole, motion_protection_whole) = match motion {
            Some(v) => (Some(v.0), v.1, v.2),
            None => (None, true, true),
        };
        Some(Self {
            segment: segment.clone(),
            dof: dof_params,
            motion: motion_params,
            corrected: segment.is_corrected(),
            dof_needs_depth,
            dof_range_whole,
            dof_protection_whole,
            motion_range_whole,
            motion_protection_whole,
        })
    }

    /// 是否需要深度对象场（自动景深且生效）。
    #[must_use]
    pub const fn needs_depth(&self) -> bool {
        self.dof_needs_depth
    }

    /// 构造景深四分量场（SoA）。
    ///
    /// `depth` 是与 O 格同尺寸的已采样深度场（`<0` 无效）。`source` 提供 O 格像素到
    /// 源图 S 像素坐标的同一映射（含翻转/裁剪/透视/形变）与范围绑定。`weights` 每像素
    /// `[auto_near, auto_far, manual_fg, manual_bg]`：
    /// - 自动分量先由深度区间算基础权重；
    /// - 按落笔序的修正以覆盖权重替代该点判断：前景/背景/清晰同时衰减自动分量并写入
    ///   手工分量（清晰把两者都清零）；擦除把自动分量拉回基础深度、手工分量回到清晰初值；
    /// - 作用范围与保护按实际覆盖（冻结副本含反选、复制后仅新增的边缘与补擦）在源坐标求值。
    #[must_use]
    pub fn build_dof_fields(
        &self,
        width: u32,
        height: u32,
        depth: &[f32],
        source: &BlurFieldSource<'_>,
    ) -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>) {
        use crate::photo_blur::CorrectionKind;
        let (w, h) = (width as usize, height as usize);
        let pixels = w * h;
        let mut weights = vec![0.0f32; pixels * 4];
        let mut range = vec![1.0f32; pixels];
        let mut protection = vec![0.0f32; pixels];
        let Some(dof) = self.segment.depth.as_ref() else {
            return (weights, depth.to_vec(), range, protection);
        };
        let auto = dof.source == crate::DepthSource::Auto;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (sx, sy) = (source.source_at)(x, y);
                let base = if auto {
                    auto_dof_weights(
                        depth.get(i).copied().unwrap_or(-1.0),
                        dof.focus_depth,
                        dof.far_width,
                        dof.near_width,
                        dof.transition,
                    )
                } else {
                    (0.0, 0.0)
                };
                let mut auto_near = base.0;
                let mut auto_far = base.1;
                let mut manual_near = 0.0f32;
                let mut manual_far = 0.0f32;
                for correction in &dof.corrections {
                    let cover = if let Some(stroke) = correction.stroke.as_ref() {
                        // 修正的语义由 kind 决定；笔迹只提供覆盖权重（擦除笔也按覆盖混合）。
                        crate::local::brush_coverage(stroke, sx, sy)
                    } else if let Some(coverage) = correction.coverage.as_ref() {
                        coverage_weight_at(coverage, source.range_bindings, sx, sy)
                    } else {
                        0.0
                    };
                    let wgt = if cover.is_finite() {
                        cover.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    if wgt <= 0.0 {
                        continue;
                    }
                    let keep = 1.0 - wgt;
                    match correction.kind {
                        CorrectionKind::Foreground => {
                            auto_near *= keep;
                            auto_far *= keep;
                            manual_near = manual_near * keep + wgt;
                            manual_far *= keep;
                        }
                        CorrectionKind::Background => {
                            auto_near *= keep;
                            auto_far *= keep;
                            manual_near *= keep;
                            manual_far = manual_far * keep + wgt;
                        }
                        CorrectionKind::Clear => {
                            auto_near *= keep;
                            auto_far *= keep;
                            manual_near *= keep;
                            manual_far *= keep;
                        }
                        CorrectionKind::Erase => {
                            auto_near = auto_near * keep + base.0 * wgt;
                            auto_far = auto_far * keep + base.1 * wgt;
                            manual_near *= keep;
                            manual_far *= keep;
                        }
                    }
                }
                weights[i * 4] = auto_near;
                weights[i * 4 + 1] = auto_far;
                weights[i * 4 + 2] = manual_near;
                weights[i * 4 + 3] = manual_far;
                range[i] = coverage_weight_at(&dof.range, source.range_bindings, sx, sy);
                protection[i] =
                    protection_weight_at(&dof.protection, source.range_bindings, sx, sy);
            }
        }
        (weights, depth.to_vec(), range, protection)
    }

    /// 构造动态模糊范围/保护场：按源图坐标与同一套覆盖求值。
    #[must_use]
    pub fn build_motion_fields(
        &self,
        width: u32,
        height: u32,
        source: &BlurFieldSource<'_>,
    ) -> (Vec<f32>, Vec<f32>) {
        let (w, h) = (width as usize, height as usize);
        let mut range = vec![1.0f32; w * h];
        let mut protection = vec![0.0f32; w * h];
        let Some(motion) = self.segment.motion.as_ref() else {
            return (range, protection);
        };
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (sx, sy) = (source.source_at)(x, y);
                range[i] = coverage_weight_at(&motion.range, source.range_bindings, sx, sy);
                protection[i] =
                    protection_weight_at(&motion.protection, source.range_bindings, sx, sy);
            }
        }
        (range, protection)
    }
}

/// V4-15/8 · 当前求值格的源图映射与固定范围绑定。
pub struct BlurFieldSource<'a> {
    /// 每像素的源图 S 像素坐标（含构图、翻转/透视/裁剪与形变反查）。
    pub source_at: &'a dyn Fn(usize, usize) -> (f32, f32),
    pub range_bindings: &'a [crate::manual_mask::RangeBinding],
}

/// 一层覆盖（范围或保护）在源图坐标上的权重。
///
/// 基础：全图 1、局部无副本 0；有冻结副本时取副本（软边已冻结在副本里只算一次，
/// 反选按副本取补）。随后只对复制之后新增的边缘调节与补擦笔迹求值。
#[must_use]
pub fn coverage_weight_at(
    coverage: &crate::BlurCoverage,
    range_bindings: &[crate::manual_mask::RangeBinding],
    x: f32,
    y: f32,
) -> f32 {
    coverage_weight_with_base(coverage, range_bindings, x, y, 1.0)
}

/// 清晰保护的权重：全图未保护为 0，局部/复制副本才产生保护（范围全图为 1）。
#[must_use]
pub fn protection_weight_at(
    coverage: &crate::BlurCoverage,
    range_bindings: &[crate::manual_mask::RangeBinding],
    x: f32,
    y: f32,
) -> f32 {
    coverage_weight_with_base(coverage, range_bindings, x, y, 0.0)
}

fn coverage_weight_with_base(
    coverage: &crate::BlurCoverage,
    range_bindings: &[crate::manual_mask::RangeBinding],
    x: f32,
    y: f32,
    whole_base: f32,
) -> f32 {
    let cover_map = coverage.cover.as_ref().and_then(|cover| {
        range_bindings
            .iter()
            .find(|binding| binding.object_id == cover.object_id)
            .map(|binding| &binding.coverage)
    });
    let base_at = |px: f32, py: f32| -> f32 {
        let base = match (&coverage.cover, cover_map) {
            (Some(_), Some(map)) => map.weight_at(px, py),
            (Some(_), None) => 0.0,
            (None, _) => {
                if coverage.mode == crate::CoverageMode::Local {
                    0.0
                } else {
                    whole_base
                }
            }
        };
        if coverage.invert { 1.0 - base } else { base }
    };
    let base = base_at(x, y);
    let edged = apply_coverage_edge(coverage, base_at, base, x, y);
    let refined = crate::compose_strokes_from(edged, &coverage.refine.strokes, x, y);
    refined.clamp(0.0, 1.0)
}

/// 边缘调节的 8 方向采样（与蒙版求值同一组单位方向）。
const COVERAGE_EDGE_SAMPLES: [(f32, f32); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.707_106_77, 0.707_106_77),
    (-0.707_106_77, 0.707_106_77),
    (0.707_106_77, -0.707_106_77),
    (-0.707_106_77, -0.707_106_77),
];

fn apply_coverage_edge(
    coverage: &crate::BlurCoverage,
    base_at: impl Fn(f32, f32) -> f32,
    base: f32,
    x: f32,
    y: f32,
) -> f32 {
    let edge = coverage.refine.edge;
    if edge == crate::EdgeAdjust::NEUTRAL {
        return base;
    }
    let inset = f32::from(edge.inset);
    let smooth = f32::from(edge.smooth);
    let feather = f32::from(edge.feather);
    let mut w = (base - 0.5) * (1.0 + inset / 128.0) + 0.5;
    let blend = ((smooth + feather) / (smooth + feather + 8.0)).clamp(0.0, 0.9);
    if blend > 0.0 {
        let radius = (smooth.max(feather) / 4.0).max(1.0);
        let mut sum = 0.0f32;
        for (dx, dy) in COVERAGE_EDGE_SAMPLES {
            sum += base_at(x + dx * radius, y + dy * radius);
        }
        let avg = sum / COVERAGE_EDGE_SAMPLES.len() as f32;
        w = w * (1.0 - blend) + avg * blend;
    }
    w.clamp(0.0, 1.0)
}

/// 景深求值所需的逐像素场（SoA，长度均为 `w*h`，`weights` 为 `w*h*4`）。
///
/// `weights` 每像素四个分量依次为：`auto_near, auto_far, manual_fg, manual_bg`。
/// 自动分量由深度区间求值产生，手工分量由有序修正笔迹产生；求值侧分开累计。
#[derive(Debug, Clone, Copy)]
pub struct DofFields<'a> {
    pub weights: &'a [f32],
    /// 相对逆深度（越大越近），`< 0` 表示无有效深度。
    pub depth: &'a [f32],
    /// 作用范围权重 0…1（局部空范围为 0）。
    pub range: &'a [f32],
    /// 清晰保护权重 0…1（全保护为 1）。
    pub protection: &'a [f32],
}

/// 景深求值参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DofParams {
    pub bokeh_shape: BokehShape,
    /// 前景强度比例 0…1；0 时该侧直接跳过。
    pub foreground: f32,
    /// 背景强度比例 0…1；0 时该侧直接跳过。
    pub background: f32,
}

/// 动态模糊求值所需的逐像素场。
#[derive(Debug, Clone, Copy)]
pub struct MotionFields<'a> {
    pub range: &'a [f32],
    pub protection: &'a [f32],
}

/// 动态模糊求值参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionParams {
    pub mode: MotionMode,
    /// 方向角（度），水平向右 0°、顺时针为正。
    pub angle_degrees: f32,
    /// 径向中心（构图后完整照片归一化坐标）。
    pub center_x: f32,
    pub center_y: f32,
    /// 拖影两端总距离，按短边比例（0…1）；0 直通。
    pub length: f32,
    /// 衰减 0…1；0 等权，越大越偏重原位置。
    pub falloff: f32,
}

#[derive(Debug, Clone, Copy)]
struct Tap {
    x: usize,
    y: usize,
    /// 双线性系数 × 样本 alpha × (作用范围 × 未保护比例)。
    b: f32,
}

/// 展开一个盘点（照片格浮点坐标）为至多四个双线性子 tap；画外/全透明/零门控略过。
fn expand(
    px: f32,
    py: f32,
    width: usize,
    height: usize,
    src: &[f32],
    range: &[f32],
    protection: &[f32],
    out: &mut [Tap; 4],
) -> usize {
    let gx = px.floor();
    let gy = py.floor();
    let fx = px - gx;
    let fy = py - gy;
    let x0 = gx as isize;
    let y0 = gy as isize;
    let mut n = 0;
    for (dx, dy, b) in [
        (0isize, 0isize, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        if b <= 0.0 {
            continue;
        }
        let x = x0 + dx;
        let y = y0 + dy;
        if x < 0 || y < 0 || x >= width as isize || y >= height as isize {
            continue;
        }
        let xi = x as usize;
        let yi = y as usize;
        let pi = yi * width + xi;
        let a = src[pi * 4 + 3];
        if a <= 0.0 {
            continue;
        }
        let gate = range[pi] * (1.0 - protection[pi]);
        if gate <= 0.0 {
            continue;
        }
        out[n] = Tap {
            x: xi,
            y: yi,
            b: b * a * gate,
        };
        n += 1;
    }
    n
}

/// 散景采样方向（单位偏移，不含半径）。中心 + 两圈；圆形与六边形各一组。
/// 分布固定在照片坐标，不随像素平移，避免细节闪动。
fn bokeh_units(shape: BokehShape) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    match shape {
        BokehShape::Circle => {
            // 两圈各 8 点，相位错开以覆盖中心与边缘。
            for (scale, phase) in [(0.40f32, 0.0f32), (0.85, PI / 8.0)] {
                for i in 0..8 {
                    let angle = phase + (i as f32) * (PI / 4.0);
                    out.push((scale * angle.cos(), scale * angle.sin()));
                }
            }
        }
        BokehShape::Hexagon => {
            // 六边形顶点 + 边中点，两圈；同一外接半径内按光圈区域采样。
            for scale in [0.45f32, 0.88f32] {
                for i in 0..6 {
                    let angle = (i as f32) * (PI / 3.0);
                    out.push((scale * angle.cos(), scale * angle.sin()));
                    let edge_angle = angle + PI / 6.0;
                    let edge_scale = scale * (PI / 6.0).cos();
                    out.push((edge_scale * edge_angle.cos(), edge_scale * edge_angle.sin()));
                }
            }
        }
    }
    out
}

/// 该侧最大模糊半径（照片格像素）：强度 × 短边的 1%（夹到 1…96）。
fn side_radius(strength: f32, width: u32, height: u32) -> f32 {
    let rmax = (0.010 * width.min(height) as f32).round().clamp(1.0, 96.0);
    strength * rmax
}

/// 四个分量的索引。
const AUTO_FG: usize = 0;
const AUTO_BG: usize = 1;
const MANUAL_FG: usize = 2;
const MANUAL_BG: usize = 3;

/// 执行一次景深散景，结果写回 `src`。
///
/// 前后景分别从同一输入取样，只让同侧邻居贡献颜色。接收点自动分量按原散景核的
/// 深度邻近系数选样；手工分量按指定归属选样（不受原深度阻挡）。每个非零分量用
/// 自身权重乘该分量散景色与输入之差，增量相加后乘 `范围 × (1−保护)` 加回输入。
pub fn apply_depth_of_field(
    src: &mut [f32],
    width: u32,
    height: u32,
    fields: &DofFields<'_>,
    params: &DofParams,
) -> Result<(), PhotoBlurError> {
    apply_depth_of_field_with_cancel(src, width, height, fields, params, None)
}

/// V4-15/13：带分段取消检查的景深散景（每 32 行检查一次；取消以 `Cancelled` 返回）。
///
/// # Errors
/// 同 [`apply_depth_of_field`]，含调用方取消（`PhotoBlurError::Cancelled` 诊断码）。
pub fn apply_depth_of_field_with_cancel(
    src: &mut [f32],
    width: u32,
    height: u32,
    fields: &DofFields<'_>,
    params: &DofParams,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<(), PhotoBlurError> {
    let (w, h) = (width as usize, height as usize);
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(PhotoBlurError::BadRaster)?;
    if src.len() != pixels * 4
        || fields.weights.len() != pixels * 4
        || fields.depth.len() != pixels
        || fields.range.len() != pixels
        || fields.protection.len() != pixels
    {
        return Err(PhotoBlurError::BadRaster);
    }
    let mut strength = [params.foreground, params.background];
    for s in &mut strength {
        if !s.is_finite() || *s < 0.0 || *s > 1.0 {
            return Err(PhotoBlurError::StrengthOutOfRange);
        }
    }
    if strength[0] <= 0.0 && strength[1] <= 0.0 {
        return Ok(());
    }
    let original = src.to_vec();
    let units = bokeh_units(params.bokeh_shape);
    let radius = [
        side_radius(strength[0], width, height),
        side_radius(strength[1], width, height),
    ];
    // 侧索引 0=前景(近)、1=背景(远)；自动/手工分量索引分别对应。
    let auto_idx = [AUTO_FG, AUTO_BG];
    let manual_idx = [MANUAL_FG, MANUAL_BG];

    for py in 0..h {
        // V4-15/13：长循环分段取消检查（按行分块，避免只在算子前后检查）。
        if py % 32 == 0 && cancel.is_some_and(|check| check()) {
            return Err(PhotoBlurError::Cancelled);
        }
        for px in 0..w {
            let pi = py * w + px;
            let p_alpha = original[pi * 4 + 3];
            if p_alpha <= 0.0 {
                src[pi * 4..pi * 4 + 4].fill(0.0);
                continue;
            }
            let p_gate = fields.range[pi] * (1.0 - fields.protection[pi]);
            if p_gate <= 0.0 {
                continue; // 范围外或全保护：本项直通。
            }
            let d_p = fields.depth[pi];
            let mut delta = [0.0f32; 3];

            for side in 0..2 {
                if radius[side] < 0.5 {
                    continue;
                }
                let ai = auto_idx[side];
                let mi = manual_idx[side];
                let recv_auto = fields.weights[pi * 4 + ai];
                let recv_manual = fields.weights[pi * 4 + mi];
                if recv_auto <= 0.0 && recv_manual <= 0.0 {
                    continue; // 该侧完全清晰或异侧：权重为零。
                }

                // 自动分量散景色：邻点自动量 × 深度邻近系数 + 邻点手工量。
                // 手工分量散景色：邻点自动量 + 邻点手工量，无需原深度。
                let mut auto_sum = 0.0f32;
                let mut auto_rgb = [0.0f32; 3];
                let mut manual_sum = 0.0f32;
                let mut manual_rgb = [0.0f32; 3];
                for (ux, uy) in &units {
                    let sx = px as f32 + ux * radius[side];
                    let sy = py as f32 + uy * radius[side];
                    let mut taps = [Tap { x: 0, y: 0, b: 0.0 }; 4];
                    let count = expand(
                        sx,
                        sy,
                        w,
                        h,
                        &original,
                        fields.range,
                        fields.protection,
                        &mut taps,
                    );
                    for tap in &taps[..count] {
                        let qi = tap.y * w + tap.x;
                        let q_auto = fields.weights[qi * 4 + ai];
                        let q_manual = fields.weights[qi * 4 + mi];
                        let q = qi * 4;
                        // 手工分量：按指定归属选样，不受原深度阻挡。
                        let w_manual = tap.b * (q_auto + q_manual);
                        if w_manual > 0.0 {
                            manual_rgb[0] += w_manual * original[q];
                            manual_rgb[1] += w_manual * original[q + 1];
                            manual_rgb[2] += w_manual * original[q + 2];
                            manual_sum += w_manual;
                        }
                        // 自动分量：仍需原深度，按深度邻近系数门控。
                        if d_p >= 0.0 && fields.depth[qi] >= 0.0 {
                            let gate =
                                1.0 - smoothstep01(0.035, 0.10, (fields.depth[qi] - d_p).abs());
                            let w_auto = tap.b * (q_auto * gate + q_manual);
                            if w_auto > 0.0 {
                                auto_rgb[0] += w_auto * original[q];
                                auto_rgb[1] += w_auto * original[q + 1];
                                auto_rgb[2] += w_auto * original[q + 2];
                                auto_sum += w_auto;
                            }
                        }
                    }
                }
                // 每个非零分量用自身权重乘该分量散景色与输入之差。
                if recv_manual > 0.0 && manual_sum > 0.0 {
                    for c in 0..3 {
                        delta[c] +=
                            recv_manual * (manual_rgb[c] / manual_sum - original[pi * 4 + c]);
                    }
                }
                if recv_auto > 0.0 && auto_sum > 0.0 {
                    for c in 0..3 {
                        delta[c] += recv_auto * (auto_rgb[c] / auto_sum - original[pi * 4 + c]);
                    }
                }
            }
            // 所有分量增量相加后只乘一次本项范围 × (1−保护)。
            for c in 0..3 {
                src[pi * 4 + c] = original[pi * 4 + c] + delta[c] * p_gate;
            }
            src[pi * 4 + 3] = p_alpha;
        }
    }
    Ok(())
}

/// 执行一次动态模糊（方向或径向），结果写回 `src`。
///
/// 方向沿固定轴做直线对称取样；径向沿中心到当前像素的射线取样，中心保持原值，
/// 拖影从零线性增长、在短边一半处达到设定长度。衰减从等权过渡到偏重原位置。
/// 最终按本项 `范围 × (1−保护)` 混合一次。
pub fn apply_motion_blur(
    src: &mut [f32],
    width: u32,
    height: u32,
    fields: &MotionFields<'_>,
    params: &MotionParams,
) -> Result<(), PhotoBlurError> {
    apply_motion_blur_with_cancel(src, width, height, fields, params, None)
}

/// V4-15/13：带分段取消检查的动态模糊（每 32 行检查一次）。
///
/// # Errors
/// 同 [`apply_motion_blur`]，含调用方取消。
pub fn apply_motion_blur_with_cancel(
    src: &mut [f32],
    width: u32,
    height: u32,
    fields: &MotionFields<'_>,
    params: &MotionParams,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<(), PhotoBlurError> {
    let (w, h) = (width as usize, height as usize);
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(PhotoBlurError::BadRaster)?;
    if src.len() != pixels * 4 || fields.range.len() != pixels || fields.protection.len() != pixels
    {
        return Err(PhotoBlurError::BadRaster);
    }
    if !params.length.is_finite() || params.length <= 0.0 {
        return Ok(());
    }
    if !params.falloff.is_finite() || !(0.0..=1.0).contains(&params.falloff) {
        return Err(PhotoBlurError::StrengthOutOfRange);
    }
    let short = width.min(height) as f32;
    let total = params.length * short;
    let original = src.to_vec();
    let angle = params.angle_degrees.to_radians();
    let (dir_x, dir_y) = (angle.cos(), angle.sin());
    let cx = params.center_x * width as f32;
    let cy = params.center_y * height as f32;
    // 采样密度按拖影长度自适应，避免长拖影离散重影；上限防止极端开销。
    let taps = ((total * 2.0).ceil() as usize).clamp(9, 257);

    for py in 0..h {
        if py % 32 == 0 && cancel.is_some_and(|check| check()) {
            return Err(PhotoBlurError::Cancelled);
        }
        for px in 0..w {
            let pi = py * w + px;
            let p_alpha = original[pi * 4 + 3];
            if p_alpha <= 0.0 {
                src[pi * 4..pi * 4 + 4].fill(0.0);
                continue;
            }
            let p_gate = fields.range[pi] * (1.0 - fields.protection[pi]);
            if p_gate <= 0.0 {
                continue;
            }

            // 每像素的射线：起点、单位方向、有效半长。方向/距离都用等比例像素坐标，
            // 宽画幅不把圆变成椭圆。方向模式沿固定轴；径向沿中心到当前像素。
            let (ux, uy, dist) = match params.mode {
                MotionMode::Directional => (dir_x, dir_y, 0.0f32),
                MotionMode::Radial => {
                    let dx = px as f32 - cx;
                    let dy = py as f32 - cy;
                    let dist = dx.hypot(dy);
                    if dist <= 0.5 {
                        continue; // 中心保持原值。
                    }
                    (dx / dist, dy / dist, dist)
                }
            };
            // 径向拖影从中心零线性增长，在短边一半处达到设定长度，之后保持；
            // 向内采样段止于中心。方向模式沿固定轴居中取样。
            let (start_x, start_y, span) = match params.mode {
                MotionMode::Directional => (px as f32, py as f32, total * 0.5),
                MotionMode::Radial => {
                    let local = (total * (dist / (short * 0.5))).min(total);
                    let r_start = (dist - local * 0.5).max(0.0);
                    (cx + ux * r_start, cy + uy * r_start, local * 0.5)
                }
            };

            let mut sum = 0.0f32;
            let mut acc = [0.0f32; 3];
            for k in 0..taps {
                let t = (k as f32 / (taps - 1) as f32) * 2.0 - 1.0; // [−1,1]
                let offset = t * span;
                let (sx, sy) = (start_x + ux * offset, start_y + uy * offset);
                let mut samples = [Tap { x: 0, y: 0, b: 0.0 }; 4];
                let count = expand(
                    sx,
                    sy,
                    w,
                    h,
                    &original,
                    fields.range,
                    fields.protection,
                    &mut samples,
                );
                // 衰减权重：对称偏重原位置（t=0 附近）。
                let decay = 1.0 - params.falloff * t.abs();
                for tap in &samples[..count] {
                    let weight = tap.b * decay;
                    let q = tap.y * w + tap.x;
                    acc[0] += weight * original[q * 4];
                    acc[1] += weight * original[q * 4 + 1];
                    acc[2] += weight * original[q * 4 + 2];
                    sum += weight;
                }
            }
            if sum > 0.0 {
                for c in 0..3 {
                    let blurred = acc[c] / sum;
                    src[pi * 4 + c] =
                        original[pi * 4 + c] + (blurred - original[pi * 4 + c]) * p_gate;
                }
            }
            src[pi * 4 + 3] = p_alpha;
        }
    }
    Ok(())
}

/// 一处修正对当前 `(前, 后)` 权重的作用（设计 §3）。
///
/// 覆盖为 `w` 时以 `(1−w)×原权重 + w×目标` 更新。前景目标 `(1,0)`、
/// 背景目标 `(0,1)`、清晰 `(0,0)`；擦除以该点当前基础判断（自动权重）为目标，
/// 且只作用于手工分量，保留自动分量。返回更新后的 `(前, 后)`。
#[must_use]
pub const fn apply_correction(
    base: (f32, f32),
    w: f32,
    kind: crate::CorrectionKind,
    erase_target: (f32, f32),
) -> (f32, f32) {
    let w = if w.is_finite() {
        w.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if w <= 0.0 {
        return base;
    }
    let target = match kind {
        crate::CorrectionKind::Foreground => (1.0, 0.0),
        crate::CorrectionKind::Background => (0.0, 1.0),
        crate::CorrectionKind::Clear => (0.0, 0.0),
        // 擦除：把手工分量拉回当前基础判断，这里以传入的目标表达。
        crate::CorrectionKind::Erase => erase_target,
    };
    (
        base.0 * (1.0 - w) + target.0 * w,
        base.1 * (1.0 - w) + target.1 * w,
    )
}

/// smoothstep(a,b,x)：clamp((x−a)/(b−a)) 后 3t²−2t³。
fn smoothstep01(a: f32, b: f32, x: f32) -> f32 {
    let span = b - a;
    if span == 0.0 {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_fields(w: usize, h: usize) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        (vec![0.0; w * h * 4], vec![1.0; w * h], vec![0.0; w * h])
    }

    #[test]
    fn dof_manual_farground_blurs_bright_dot() {
        let (w, h) = (48usize, 48usize);
        let mut src = vec![0.02f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        // 中央一个亮点。
        let center = (h / 2) * w + (w / 2);
        src[center * 4] = 1.0;
        src[center * 4 + 1] = 1.0;
        src[center * 4 + 2] = 1.0;
        let (mut weights, depth, range, protection) = {
            let (weights, range, protection) = flat_fields(w, h);
            (weights, vec![0.5f32; w * h], range, protection)
        };
        // 除中心外全部指定为背景（手工），中心是亮点也指定为背景。
        for i in 0..w * h {
            weights[i * 4 + MANUAL_BG] = 1.0;
        }
        let fields = DofFields {
            weights: &weights,
            depth: &depth,
            range: &range,
            protection: &protection,
        };
        let params = DofParams {
            bokeh_shape: BokehShape::Circle,
            foreground: 0.0,
            background: 1.0,
        };
        apply_depth_of_field(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        // 亮点能量扩散到邻域：离中心 3 像素处应比底色更亮。
        let near = ((h / 2) * w + (w / 2 + 3)) * 4;
        assert!(src[near] > 0.02, "亮点应扩散: {}", src[near]);
        // 中心亮度被摊薄。
        assert!(src[center * 4] < 1.0);
    }

    #[test]
    fn dof_zero_strength_is_bypass() {
        let (w, h) = (16usize, 16usize);
        let mut src = vec![0.5f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let before = src.clone();
        let (weights, range, protection) = flat_fields(w, h);
        let depth = vec![0.5f32; w * h];
        let fields = DofFields {
            weights: &weights,
            depth: &depth,
            range: &range,
            protection: &protection,
        };
        let params = DofParams {
            bokeh_shape: BokehShape::Circle,
            foreground: 0.0,
            background: 0.0,
        };
        apply_depth_of_field(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        assert_eq!(src, before);
    }

    #[test]
    fn dof_full_protection_is_bypass() {
        let (w, h) = (16usize, 16usize);
        let mut src = vec![0.5f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let before = src.clone();
        let (mut weights, range, _) = flat_fields(w, h);
        for i in 0..w * h {
            weights[i * 4 + MANUAL_BG] = 1.0;
        }
        let protection = vec![1.0f32; w * h];
        let depth = vec![0.5f32; w * h];
        let fields = DofFields {
            weights: &weights,
            depth: &depth,
            range: &range,
            protection: &protection,
        };
        let params = DofParams {
            bokeh_shape: BokehShape::Circle,
            foreground: 0.0,
            background: 1.0,
        };
        apply_depth_of_field(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        assert_eq!(src, before);
    }

    #[test]
    fn dof_manual_ignores_depth_gate() {
        // 手工指定的缝隙即使深度相反，也应从相邻背景取色（审阅 R2）。
        let (w, h) = (32usize, 32usize);
        let mut src = vec![0.1f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let (mut weights, range, protection) = flat_fields(w, h);
        let mut depth = vec![0.9f32; w * h]; // 邻域都是"近景"
        let target = (h / 2) * w + (w / 2);
        for i in 0..w * h {
            weights[i * 4 + MANUAL_BG] = 1.0; // 全部刷成背景
        }
        // 目标点深度远离邻域（模拟误判），手工仍应取邻域色。
        depth[target] = 0.1;
        // 让邻域颜色明显不同。
        let neighbor = target + 2;
        src[neighbor * 4] = 0.9;
        src[neighbor * 4 + 1] = 0.9;
        src[neighbor * 4 + 2] = 0.9;
        let fields = DofFields {
            weights: &weights,
            depth: &depth,
            range: &range,
            protection: &protection,
        };
        let params = DofParams {
            bokeh_shape: BokehShape::Circle,
            foreground: 0.0,
            background: 1.0,
        };
        apply_depth_of_field(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        assert!(src[target * 4] > 0.1, "手工背景应从邻域取亮色");
    }

    #[test]
    fn motion_directional_drags_along_axis() {
        let (w, h) = (48usize, 24usize);
        let mut src = vec![0.0f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let center = (h / 2) * w + (w / 2);
        src[center * 4] = 1.0;
        src[center * 4 + 1] = 1.0;
        src[center * 4 + 2] = 1.0;
        let (range, protection) = (vec![1.0f32; w * h], vec![0.0f32; w * h]);
        let fields = MotionFields {
            range: &range,
            protection: &protection,
        };
        let params = MotionParams {
            mode: MotionMode::Directional,
            angle_degrees: 0.0,
            center_x: 0.5,
            center_y: 0.5,
            length: 0.6,
            falloff: 0.0,
        };
        apply_motion_blur(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        // 水平方向被拉开，竖直方向不应有明显拖影。
        let right = (h / 2) * w + (w / 2 + 5);
        let above = (h / 2 - 5) * w + (w / 2);
        assert!(src[right * 4] > 0.05, "水平拖影: {}", src[right * 4]);
        assert!(src[above * 4] < 0.02, "竖直不应拖影: {}", src[above * 4]);
    }

    #[test]
    fn motion_radial_keeps_center_and_protection() {
        let (w, h) = (40usize, 40usize);
        let mut src = vec![0.0f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let cx = w / 2;
        let cy = h / 2;
        let ring = (cy - 8) * w + cx;
        src[ring * 4] = 1.0;
        let (range, mut protection) = (vec![1.0f32; w * h], vec![0.0f32; w * h]);
        // 保护亮点所在处，应完全保留原值。
        protection[ring] = 1.0;
        let fields = MotionFields {
            range: &range,
            protection: &protection,
        };
        let params = MotionParams {
            mode: MotionMode::Radial,
            angle_degrees: 0.0,
            center_x: 0.5,
            center_y: 0.5,
            length: 0.4,
            falloff: 0.5,
        };
        let before = src.clone();
        apply_motion_blur(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        assert_eq!(src[ring * 4], before[ring * 4], "全保护处保留原值");
        assert_eq!(src[(cy * w + cx) * 4], 0.0, "径向中心保持原值");
    }

    #[test]
    fn ops_from_segment_and_whole_range_fast_path() {
        use crate::photo_blur::{DepthOfFieldItem, MotionBlurItem, PhotoBlurSegment};
        // 空段无算子。
        assert!(PhotoBlurOps::from_segment(&PhotoBlurSegment::default()).is_none());

        // 手工景深 + 动态模糊，全图无保护 → 走常数场快路，无需深度。
        let mut dof = DepthOfFieldItem::manual_initial();
        dof.enabled = true;
        let mut motion = MotionBlurItem::initial();
        motion.enabled = true;
        motion.length = 200;
        let seg = PhotoBlurSegment {
            version: crate::PHOTO_BLUR_SEGMENT_VERSION,
            depth: Some(dof),
            motion: Some(motion),
        };
        let ops = PhotoBlurOps::from_segment(&seg).unwrap();
        assert!(ops.dof.is_some());
        assert!(ops.motion.is_some());
        assert!(!ops.needs_depth());
        assert!(ops.dof_range_whole && ops.dof_protection_whole);
        assert!(ops.motion_range_whole && ops.motion_protection_whole);

        // 自动景深需要深度场。
        let mut dof = DepthOfFieldItem::manual_initial();
        dof.enabled = true;
        dof.source = crate::DepthSource::Auto;
        dof.depth_ref = Some(crate::DepthObjectRefV2 {
            object_id: "obj".into(),
            version: crate::DEPTH_OBJECT_VERSION_V2,
            interpretation: crate::DEPTH_INTERPRETATION_V2,
            model_signature: "m".into(),
            source_hex: "a".into(),
            develop_key: "b".into(),
            source_width: 8,
            source_height: 8,
            rect: crate::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 8,
                y1: 8,
            },
            content_hex: "c".into(),
        });
        let seg = PhotoBlurSegment {
            version: crate::PHOTO_BLUR_SEGMENT_VERSION,
            depth: Some(dof),
            motion: None,
        };
        let ops = PhotoBlurOps::from_segment(&seg).unwrap();
        assert!(ops.needs_depth());
    }

    #[test]
    fn correction_blends_by_coverage_and_order() {
        use crate::CorrectionKind;
        // 基础判断为背景 (0,1)。
        let base = (0.0f32, 1.0f32);
        // 前景目标半覆盖：前 0.5、后 0.5。
        let fg = apply_correction(base, 0.5, CorrectionKind::Foreground, base);
        assert!((fg.0 - 0.5).abs() < 1e-6 && (fg.1 - 0.5).abs() < 1e-6);
        // 再刷清晰全覆盖：归零。
        let clear = apply_correction(fg, 1.0, CorrectionKind::Clear, base);
        assert_eq!(clear, (0.0, 0.0));
        // 擦除回到基础判断（自动权重）：半覆盖时从清晰回到 (0,0.5)。
        let erased = apply_correction(clear, 0.5, CorrectionKind::Erase, base);
        assert!((erased.0 - 0.0).abs() < 1e-6 && (erased.1 - 0.5).abs() < 1e-6);
        // 零覆盖不变。
        assert_eq!(
            apply_correction(base, 0.0, CorrectionKind::Background, base),
            base
        );
    }

    #[test]
    fn source_mapping_clear_overrides_and_coverage_fields() {
        use crate::photo_blur::{
            CorrectionKind, DepthOfFieldItem, DepthSource, DofCorrection, PhotoBlurSegment,
        };
        // 手工景深：一处前景修正覆盖源坐标 (4,4) 附近；O 像素按 source_at 映射到源坐标。
        let mut dof = DepthOfFieldItem::manual_initial();
        dof.enabled = true;
        dof.corrections.push(DofCorrection {
            kind: CorrectionKind::Foreground,
            stroke: Some(crate::BrushStroke {
                erase: false,
                radius: 8.0,
                feather: 0.0,
                paths: vec![vec![crate::GradientEnd { x: 4.0, y: 4.0 }]],
            }),
            coverage: None,
        });
        let seg = PhotoBlurSegment {
            version: 2,
            depth: Some(dof),
            motion: None,
        };
        let ops = PhotoBlurOps::from_segment(&seg).unwrap();
        let empty: Vec<crate::manual_mask::RangeBinding> = Vec::new();
        // O 像素 0 → 源 (4,4)（命中）；像素 1 → 源 (40,4)（未命中）。
        let map =
            |x: usize, _y: usize| -> (f32, f32) { if x == 0 { (4.0, 4.0) } else { (40.0, 4.0) } };
        let source = BlurFieldSource {
            source_at: &map,
            range_bindings: &empty,
        };
        let (weights, _depth, range, protection) =
            ops.build_dof_fields(2, 1, &[-1.0, -1.0], &source);
        assert!(
            weights[2] > 0.9,
            "命中源坐标应写入手工前景权重: {}",
            weights[2]
        );
        assert!(weights[6] < 0.01, "未命中源坐标不加权重: {}", weights[6]);
        assert_eq!(range, vec![1.0, 1.0]);
        assert_eq!(protection, vec![0.0, 0.0]);

        // 自动景深：清晰修正完全清除自动虚化权重；局部擦除按软边恢复基础判断。
        let mut auto = DepthOfFieldItem::manual_initial();
        auto.enabled = true;
        auto.source = DepthSource::Auto;
        auto.focus_depth = 0.5;
        auto.far_width = 0.1;
        auto.near_width = 0.1;
        auto.transition = 0.1;
        auto.depth_ref = Some(crate::DepthObjectRefV2 {
            object_id: "obj".into(),
            version: crate::DEPTH_OBJECT_VERSION_V2,
            interpretation: crate::DEPTH_INTERPRETATION_V2,
            model_signature: "m".into(),
            source_hex: "a".into(),
            develop_key: "b".into(),
            source_width: 8,
            source_height: 8,
            rect: crate::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 8,
                y1: 8,
            },
            content_hex: "c".into(),
        });
        auto.corrections.push(DofCorrection {
            kind: CorrectionKind::Clear,
            stroke: Some(crate::BrushStroke {
                erase: false,
                radius: 6.0,
                feather: 0.0,
                paths: vec![vec![crate::GradientEnd { x: 8.0, y: 8.0 }]],
            }),
            coverage: None,
        });
        auto.corrections.push(DofCorrection {
            kind: CorrectionKind::Erase,
            stroke: Some(crate::BrushStroke {
                erase: true,
                radius: 2.0,
                feather: 0.0,
                paths: vec![vec![crate::GradientEnd { x: 8.0, y: 8.0 }]],
            }),
            coverage: None,
        });
        let seg = PhotoBlurSegment {
            version: 2,
            depth: Some(auto),
            motion: None,
        };
        let ops = PhotoBlurOps::from_segment(&seg).unwrap();
        // 像素 0 落在清晰+擦除中心（恢复基础），像素 1 只在清晰笔内（自动权重清零）。
        let map =
            |x: usize, _y: usize| -> (f32, f32) { if x == 0 { (8.0, 8.0) } else { (10.0, 8.0) } };
        let source = BlurFieldSource {
            source_at: &map,
            range_bindings: &empty,
        };
        // 深度 0.9 比近侧清晰区间更近 → 自动前景权重非零。
        let (weights, _depth, _range, _protection) =
            ops.build_dof_fields(2, 1, &[0.9, 0.9], &source);
        let fg_weight = |i: usize| weights[i * 4];
        let bg_weight = |i: usize| weights[i * 4 + 1];
        assert!(
            fg_weight(0) > 0.5,
            "擦除中心恢复基础自动权重: {}",
            fg_weight(0)
        );
        assert!(
            fg_weight(1) < 0.01 && bg_weight(1) < 0.01,
            "清晰笔内自动权重清零"
        );

        // 范围/保护：局部范围从 0 起按软边笔刷求值；反选取补。
        let mut cov = crate::BlurCoverage::whole();
        cov.mode = crate::CoverageMode::Local;
        cov.refine.strokes.push(crate::BrushStroke {
            erase: false,
            radius: 4.0,
            feather: 0.5,
            paths: vec![vec![crate::GradientEnd { x: 10.0, y: 10.0 }]],
        });
        let inside = coverage_weight_at(&cov, &empty, 10.0, 10.0);
        let outside = coverage_weight_at(&cov, &empty, 30.0, 30.0);
        assert!(
            inside > 0.9 && outside < 0.01,
            "局部范围按源坐标: {inside}/{outside}"
        );
        cov.invert = true;
        let inverted = coverage_weight_at(&cov, &empty, 30.0, 30.0);
        assert!(
            inverted > 0.99,
            "反选取补（局部笔触覆盖外为 1−0）: {inverted}"
        );
        let whole = crate::BlurCoverage::whole();
        assert_eq!(coverage_weight_at(&whole, &empty, 5.0, 5.0), 1.0);
    }

    #[test]
    fn motion_zero_length_is_bypass() {
        let (w, h) = (16usize, 16usize);
        let mut src = vec![0.5f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let before = src.clone();
        let (range, protection) = (vec![1.0f32; w * h], vec![0.0f32; w * h]);
        let fields = MotionFields {
            range: &range,
            protection: &protection,
        };
        let params = MotionParams {
            mode: MotionMode::Directional,
            angle_degrees: 90.0,
            center_x: 0.5,
            center_y: 0.5,
            length: 0.0,
            falloff: 0.0,
        };
        apply_motion_blur(&mut src, w as u32, h as u32, &fields, &params).unwrap();
        assert_eq!(src, before);
    }

    #[test]
    fn v415_segmented_cancel_stops_long_loops() {
        use std::cell::Cell;

        let (w, h) = (48usize, 96usize);
        let mut src = vec![0.2f32; w * h * 4];
        for v in src.chunks_exact_mut(4) {
            v[3] = 1.0;
        }
        let range = vec![1.0f32; w * h];
        let protection = vec![0.0f32; w * h];
        let motion = MotionParams {
            mode: MotionMode::Directional,
            angle_degrees: 0.0,
            center_x: 0.5,
            center_y: 0.5,
            length: 1.0,
            falloff: 0.2,
        };
        let fields = MotionFields {
            range: &range,
            protection: &protection,
        };
        let checks = Cell::new(0usize);
        let cancel = || {
            checks.set(checks.get() + 1);
            checks.get() >= 3
        };
        assert_eq!(
            apply_motion_blur_with_cancel(
                &mut src,
                w as u32,
                h as u32,
                &fields,
                &motion,
                Some(&cancel)
            ),
            Err(PhotoBlurError::Cancelled)
        );
        assert_eq!(checks.get(), 3, "应在行分块边界取消而非只查入口");

        let mut weights = vec![0.0f32; w * h * 4];
        for i in 0..w * h {
            weights[i * 4 + 3] = 1.0;
        }
        let depth = vec![0.5f32; w * h];
        let dof = DofParams {
            bokeh_shape: BokehShape::Circle,
            foreground: 0.0,
            background: 1.0,
        };
        let dof_fields = DofFields {
            weights: &weights,
            depth: &depth,
            range: &range,
            protection: &protection,
        };
        let checks = Cell::new(0usize);
        let cancel = || {
            checks.set(checks.get() + 1);
            checks.get() >= 3
        };
        assert_eq!(
            apply_depth_of_field_with_cancel(
                &mut src,
                w as u32,
                h as u32,
                &dof_fields,
                &dof,
                Some(&cancel),
            ),
            Err(PhotoBlurError::Cancelled)
        );
        assert_eq!(checks.get(), 3, "景深长循环亦按行分块取消");
    }
}
