//! V3-07 · 构图扩展段：在直角转＋细转得到的未裁构图网格 G0 上，再叠加
//! 水平／垂直翻转、双轴透视、长宽比例微调、统一缩放与位移，最后由成片裁框裁出 O。
//!
//! 变换只作用在**固定**的未裁网格上（不重新包围图像），因此放大并右移后超出网格的
//! 内容可靠减小缩放或位移找回。归一化坐标以网格中心为原点、半边为 1：
//! `u = (x - w/2) / (w/2)`、`v = (y - h/2) / (h/2)`。
//!
//! 变换链（正向 G0→G，画覆盖层用）：
//!   翻转 → 透视 `(u,v)/(1+p·u+q·v)` → 长宽(`u *= aspect`) → 缩放(两轴 *= zoom) → 位移。
//! 逆变换（G→G0，取样用）按相反顺序、逆参数：
//!   逆位移 → 逆缩放 → 逆长宽 → 透视 `(u,v)/(1-p·u-q·v)` → 逆翻转。
//!
//! 透视是射影变换：分母在有效区域同号时保直线与凸性，有效源四边形仍是四边形。
//! 校验拒绝分母穿越零、逆映射非有限或面积退化的配置；极点可落在保留的空白区。
//!
//! 段中性时由文档归一为缺段，所有路径退回旧 `framing`＋`crop` 行为，逐字节等价。

use serde::{Deserialize, Serialize};

use crate::geometry::{Extent, Point};
use crate::grid::PixelRegion;

/// V3-07 写出的存档 schema：带合法 `frame_extras` 段时写 v15。
pub const FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION: u32 = 15;
/// V3-07 的存档引擎标签。只标"文档带构图扩展段"；成像与显影语义仍归一到基础版本，
/// 构图内容由段自身的版本与参数解释并另行追加身份。
pub const FRAME_EXTRAS_ENGINE_VERSION: &str = "0.16.0";
/// 段版本。未知版本先校验后拒绝，不"尽力解释"。
pub const FRAME_EXTRAS_SEGMENT_VERSION: u32 = 1;
/// 透视单轴千分上限（±0.350）。
pub const PERSPECTIVE_LIMIT_MILLI: i32 = 350;
/// 透视两轴绝对值合计上限（0.500）。
pub const PERSPECTIVE_SUM_LIMIT_MILLI: i32 = 500;
/// 长宽微调范围（0.300…3.000）。
pub const ASPECT_MIN_MILLI: u32 = 300;
pub const ASPECT_MAX_MILLI: u32 = 3000;
/// 统一缩放范围（0.250…4.000）。
pub const ZOOM_MIN_MILLI: u32 = 250;
pub const ZOOM_MAX_MILLI: u32 = 4000;
/// 位移范围（±1.000 个半边）。
pub const OFFSET_LIMIT_MILLI: i32 = 1000;
/// 有效分母下界：远离零，避免近奇异取样。
const DENOM_MIN: f64 = 0.25;
/// 变换后有效四边形的最小面积（G 像素²）。
const MIN_AREA: f64 = 1.0;
const EPS: f64 = 1e-9;
const UNIT: f64 = 1000.0;

/// 空白策略：裁切空白（默认）把裁框限制在有效画面内；保留空白允许框越出有效画面。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlankPolicy {
    #[default]
    CropBlank,
    KeepBlank,
}

/// 构图扩展段。字段全是整数刻度，避免重开与身份比对依赖浮点打印。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameExtras {
    pub version: u32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    /// 左右收敛，千分之一，范围 ±350，且 `|p|+|q| ≤ 500`。
    #[serde(default)]
    pub perspective_p_milli: i32,
    /// 上下收敛，千分之一。
    #[serde(default)]
    pub perspective_q_milli: i32,
    /// 长宽微调（横向缩放），千分之一，1000 为不变。
    #[serde(default = "unit")]
    pub aspect_milli: u32,
    /// 统一缩放，千分之一，1000 为不变。
    #[serde(default = "unit")]
    pub zoom_milli: u32,
    /// 位移：网格半边的千分之一。
    #[serde(default)]
    pub offset_x_milli: i32,
    #[serde(default)]
    pub offset_y_milli: i32,
    /// 空白策略。
    #[serde(default)]
    pub blank: BlankPolicy,
}

fn unit() -> u32 {
    1000
}

impl Default for FrameExtras {
    fn default() -> Self {
        Self {
            version: FRAME_EXTRAS_SEGMENT_VERSION,
            flip_h: false,
            flip_v: false,
            perspective_p_milli: 0,
            perspective_q_milli: 0,
            aspect_milli: 1000,
            zoom_milli: 1000,
            offset_x_milli: 0,
            offset_y_milli: 0,
            blank: BlankPolicy::CropBlank,
        }
    }
}

/// 段自身的校验错误。稳定码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameExtrasError {
    UnknownVersion(u32),
    PerspectiveRange,
    AspectRange,
    ZoomRange,
    OffsetRange,
    /// 透视分母在有效区域内穿越零或过近。
    SingularPerspective,
    /// 变换后有效四边形面积退化。
    DegenerateArea,
    /// 变换后出现非有限坐标。
    NotFinite,
}

impl std::fmt::Display for FrameExtrasError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownVersion(v) => write!(f, "frame_extras.version ({v})"),
            Self::PerspectiveRange => f.write_str("frame_extras.perspective_range"),
            Self::AspectRange => f.write_str("frame_extras.aspect_range"),
            Self::ZoomRange => f.write_str("frame_extras.zoom_range"),
            Self::OffsetRange => f.write_str("frame_extras.offset_range"),
            Self::SingularPerspective => f.write_str("frame_extras.singular"),
            Self::DegenerateArea => f.write_str("frame_extras.degenerate"),
            Self::NotFinite => f.write_str("frame_extras.not_finite"),
        }
    }
}

impl std::error::Error for FrameExtrasError {}

impl FrameExtras {
    /// 段字段自身的合法性（不含网格相关的分母/面积判定）。
    ///
    /// # Errors
    ///
    /// 未知版本、透视/长宽/缩放/位移越界，或两轴透视合计越界。
    pub fn validate(&self) -> Result<(), FrameExtrasError> {
        if self.version != FRAME_EXTRAS_SEGMENT_VERSION {
            return Err(FrameExtrasError::UnknownVersion(self.version));
        }
        let (p, q) = (self.perspective_p_milli, self.perspective_q_milli);
        if p.abs() > PERSPECTIVE_LIMIT_MILLI
            || q.abs() > PERSPECTIVE_LIMIT_MILLI
            || p.unsigned_abs() + q.unsigned_abs() > PERSPECTIVE_SUM_LIMIT_MILLI as u32
        {
            return Err(FrameExtrasError::PerspectiveRange);
        }
        if !(ASPECT_MIN_MILLI..=ASPECT_MAX_MILLI).contains(&self.aspect_milli) {
            return Err(FrameExtrasError::AspectRange);
        }
        if !(ZOOM_MIN_MILLI..=ZOOM_MAX_MILLI).contains(&self.zoom_milli) {
            return Err(FrameExtrasError::ZoomRange);
        }
        if self.offset_x_milli.abs() > OFFSET_LIMIT_MILLI
            || self.offset_y_milli.abs() > OFFSET_LIMIT_MILLI
        {
            return Err(FrameExtrasError::OffsetRange);
        }
        Ok(())
    }

    /// 是否完全中性（归一后应被省略为缺段）。
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        !self.flip_h
            && !self.flip_v
            && self.perspective_p_milli == 0
            && self.perspective_q_milli == 0
            && self.aspect_milli == 1000
            && self.zoom_milli == 1000
            && self.offset_x_milli == 0
            && self.offset_y_milli == 0
            && self.blank == BlankPolicy::CropBlank
    }

    /// 内容身份的规范片段。中性段贡献空串，缺段与显式中性落到同一身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.is_neutral() {
            return Vec::new();
        }
        vec![
            "frame_extras".to_string(),
            format!(
                "{}:{}:{}:{}:{}:{}:{}:{}:{}",
                self.version,
                u8::from(self.flip_h),
                u8::from(self.flip_v),
                self.perspective_p_milli,
                self.perspective_q_milli,
                self.aspect_milli,
                self.zoom_milli,
                self.offset_x_milli,
                self.offset_y_milli,
            ),
            "blank".to_string(),
            match self.blank {
                BlankPolicy::CropBlank => "crop".to_string(),
                BlankPolicy::KeepBlank => "keep".to_string(),
            },
        ]
    }

    fn params(&self) -> TransformParams {
        TransformParams {
            flip_h: self.flip_h,
            flip_v: self.flip_v,
            p: f64::from(self.perspective_p_milli) / UNIT,
            q: f64::from(self.perspective_q_milli) / UNIT,
            aspect: f64::from(self.aspect_milli) / UNIT,
            zoom: f64::from(self.zoom_milli) / UNIT,
            ox: f64::from(self.offset_x_milli) / UNIT,
            oy: f64::from(self.offset_y_milli) / UNIT,
        }
    }

    /// 正向：未裁网格 G0 上的点 → 变换后网格 G 上的点（画覆盖层用）。
    #[must_use]
    pub fn map_forward(&self, point: Point, grid: Extent) -> Point {
        self.params().forward(point, grid)
    }

    /// 逆向：变换后网格 G 上的点 → 未裁网格 G0 上的点（取样用）。
    #[must_use]
    pub fn map_inverse(&self, point: Point, grid: Extent) -> Point {
        self.params().inverse(point, grid)
    }

    /// 校验分母在有效四边形上同号且远离零，变换后面积不退化，返回变换后的四边形。
    /// `base_quad` 是未裁网格 G0 中的有效源四边形四角（顺时针）。
    ///
    /// # Errors
    ///
    /// 段非法、透视分母在有效四边形上穿越零/近奇异、变换非有限或面积退化。
    pub fn effective_quad(
        &self,
        base_quad: &[Point; 4],
        grid: Extent,
    ) -> Result<[Point; 4], FrameExtrasError> {
        self.validate()?;
        let t = self.params();
        // 正向分母在四边形角上必须同号且远离零。
        for corner in base_quad {
            let (u, v) = to_unit(*corner, grid);
            let (fu, fv) = t.flip(u, v);
            let den = 1.0 + t.p * fu + t.q * fv;
            if !den.is_finite() || den < DENOM_MIN {
                return Err(FrameExtrasError::SingularPerspective);
            }
        }
        let mut quad = [Point::new(0.0, 0.0); 4];
        for (index, corner) in base_quad.iter().enumerate() {
            quad[index] = t.forward(*corner, grid);
            if !quad[index].x.is_finite() || !quad[index].y.is_finite() {
                return Err(FrameExtrasError::NotFinite);
            }
            // 逆分母同样不得穿越零（保证逆映射处处有限）。
            let (u, v) = to_unit(quad[index], grid);
            let den = 1.0 - t.p * u - t.q * v;
            if !den.is_finite() || den < DENOM_MIN {
                return Err(FrameExtrasError::SingularPerspective);
            }
        }
        let mut twice_area = 0.0;
        for index in 0..4 {
            let a = quad[index];
            let b = quad[(index + 1) % 4];
            twice_area += a.x * b.y - b.x * a.y;
        }
        if !twice_area.is_finite() || twice_area.abs() < MIN_AREA {
            return Err(FrameExtrasError::DegenerateArea);
        }
        Ok(quad)
    }
}

#[derive(Debug, Clone, Copy)]
struct TransformParams {
    flip_h: bool,
    flip_v: bool,
    p: f64,
    q: f64,
    aspect: f64,
    zoom: f64,
    ox: f64,
    oy: f64,
}

impl TransformParams {
    fn flip(self, u: f64, v: f64) -> (f64, f64) {
        (
            if self.flip_h { -u } else { u },
            if self.flip_v { -v } else { v },
        )
    }

    fn forward(self, point: Point, grid: Extent) -> Point {
        let (w, h) = (f64::from(grid.width), f64::from(grid.height));
        if w <= 0.0 || h <= 0.0 {
            return point;
        }
        let (mut u, mut v) = to_unit(point, grid);
        (u, v) = self.flip(u, v);
        let den = 1.0 + self.p * u + self.q * v;
        u /= den;
        v /= den;
        u *= self.aspect;
        u *= self.zoom;
        v *= self.zoom;
        u += self.ox;
        v += self.oy;
        from_unit(u, v, w, h)
    }

    fn inverse(self, point: Point, grid: Extent) -> Point {
        let (w, h) = (f64::from(grid.width), f64::from(grid.height));
        if w <= 0.0 || h <= 0.0 {
            return point;
        }
        let (mut u, mut v) = to_unit(point, grid);
        u -= self.ox;
        v -= self.oy;
        u /= self.zoom;
        v /= self.zoom;
        u /= self.aspect;
        let den = 1.0 - self.p * u - self.q * v;
        u /= den;
        v /= den;
        (u, v) = self.flip(u, v); // 翻转自逆
        from_unit(u, v, w, h)
    }
}

fn to_unit(point: Point, grid: Extent) -> (f64, f64) {
    let (w, h) = (f64::from(grid.width), f64::from(grid.height));
    (
        (point.x - w / 2.0) / (w / 2.0),
        (point.y - h / 2.0) / (h / 2.0),
    )
}

fn from_unit(u: f64, v: f64, w: f64, h: f64) -> Point {
    Point::new(w / 2.0 + u * w / 2.0, h / 2.0 + v * h / 2.0)
}

/// 用轴对齐矩形 `region` 裁剪有效四边形 `quad`（Sutherland–Hodgman），返回落在矩形内的
/// 凸多边形顶点（G 坐标）。空结果表示该块是纯空白，取样可直接给透明。
#[must_use]
pub fn clip_region_to_quad(region: PixelRegion, quad: &[Point; 4]) -> Vec<Point> {
    if region.width == 0 || region.height == 0 {
        return Vec::new();
    }
    let x0 = f64::from(region.x);
    let y0 = f64::from(region.y);
    let x1 = x0 + f64::from(region.width);
    let y1 = y0 + f64::from(region.height);
    let mut poly = vec![quad[0], quad[1], quad[2], quad[3]];
    for (axis, bound, keep_greater) in
        [(0, x0, true), (0, x1, false), (1, y0, true), (1, y1, false)]
    {
        if poly.is_empty() {
            break;
        }
        poly = clip_half_plane(&poly, axis, bound, keep_greater);
    }
    poly
}

fn clip_half_plane(poly: &[Point], axis: usize, bound: f64, keep_greater: bool) -> Vec<Point> {
    let value = |p: Point| if axis == 0 { p.x } else { p.y };
    let inside = |p: Point| {
        if keep_greater {
            value(p) >= bound - EPS
        } else {
            value(p) <= bound + EPS
        }
    };
    let mut out = Vec::with_capacity(poly.len() + 1);
    for index in 0..poly.len() {
        let current = poly[index];
        let next = poly[(index + 1) % poly.len()];
        let current_in = inside(current);
        let next_in = inside(next);
        if current_in {
            out.push(current);
        }
        if current_in != next_in {
            let cv = value(current);
            let nv = value(next);
            let den = nv - cv;
            if den.abs() > EPS {
                let t = (bound - cv) / den;
                out.push(Point::new(
                    current.x + t * (next.x - current.x),
                    current.y + t * (next.y - current.y),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::float_cmp, clippy::unwrap_used)]

    use super::{
        BlankPolicy, Extent, FrameExtras, FrameExtrasError, PERSPECTIVE_LIMIT_MILLI, Point,
        clip_region_to_quad,
    };
    use crate::grid::PixelRegion;

    const GRID: Extent = Extent::new(200, 100);

    fn assert_close(a: Point, b: (f64, f64), eps: f64) {
        assert!(
            (a.x - b.0).abs() < eps && (a.y - b.1).abs() < eps,
            "got ({}, {}), want ({}, {})",
            a.x,
            a.y,
            b.0,
            b.1
        );
    }

    #[test]
    fn neutral_is_identity_and_omitted() {
        let extras = FrameExtras::default();
        assert!(extras.is_neutral());
        assert!(extras.canonical().is_empty(), "中性段无身份字节");
        for point in [
            Point::new(0.0, 0.0),
            Point::new(77.0, 33.0),
            Point::new(200.0, 100.0),
        ] {
            assert_close(extras.map_forward(point, GRID), (point.x, point.y), 1e-9);
            assert_close(extras.map_inverse(point, GRID), (point.x, point.y), 1e-9);
        }
    }

    #[test]
    fn round_trip_under_all_transforms() {
        let extras = FrameExtras {
            flip_h: true,
            flip_v: false,
            perspective_p_milli: 120,
            perspective_q_milli: -80,
            aspect_milli: 1300,
            zoom_milli: 1500,
            offset_x_milli: 200,
            offset_y_milli: -150,
            blank: BlankPolicy::KeepBlank,
            ..FrameExtras::default()
        };
        extras.validate().unwrap();
        for point in [
            Point::new(50.0, 20.0),
            Point::new(100.0, 50.0),
            Point::new(160.0, 80.0),
        ] {
            let forward = extras.map_forward(point, GRID);
            let back = extras.map_inverse(forward, GRID);
            assert_close(back, (point.x, point.y), 1e-6);
        }
    }

    #[test]
    fn effective_quad_validates_denominator_and_area() {
        let base = [
            Point::new(10.0, 10.0),
            Point::new(190.0, 10.0),
            Point::new(190.0, 90.0),
            Point::new(10.0, 90.0),
        ];
        let extras = FrameExtras {
            perspective_p_milli: 200,
            perspective_q_milli: -100,
            zoom_milli: 1100,
            ..FrameExtras::default()
        };
        let quad = extras.effective_quad(&base, GRID).unwrap();
        assert_eq!(quad.len(), 4);
        assert!(quad.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }

    #[test]
    fn rejects_out_of_range_perspective() {
        let extras = FrameExtras {
            perspective_p_milli: PERSPECTIVE_LIMIT_MILLI + 10,
            ..FrameExtras::default()
        };
        assert_eq!(extras.validate(), Err(FrameExtrasError::PerspectiveRange));
        let extras = FrameExtras {
            perspective_p_milli: 400,
            perspective_q_milli: 200,
            ..FrameExtras::default()
        };
        assert_eq!(extras.validate(), Err(FrameExtrasError::PerspectiveRange));
    }

    #[test]
    fn clip_empty_for_pure_blank_region() {
        let quad = [
            Point::new(10.0, 10.0),
            Point::new(190.0, 10.0),
            Point::new(190.0, 90.0),
            Point::new(10.0, 90.0),
        ];
        let far = PixelRegion {
            x: 300,
            y: 300,
            width: 20,
            height: 20,
        };
        assert!(
            clip_region_to_quad(far, &quad).is_empty(),
            "纯空白块交集为空"
        );
        let overlap = PixelRegion {
            x: 0,
            y: 0,
            width: 50,
            height: 50,
        };
        assert!(
            !clip_region_to_quad(overlap, &quad).is_empty(),
            "重叠块应有交集"
        );
    }

    #[test]
    fn canonical_is_stable_and_distinguishes_values() {
        let a = FrameExtras {
            zoom_milli: 1200,
            ..FrameExtras::default()
        };
        let b = FrameExtras {
            zoom_milli: 1200,
            ..FrameExtras::default()
        };
        assert_eq!(a.canonical(), b.canonical());
        let c = FrameExtras {
            zoom_milli: 1300,
            ..FrameExtras::default()
        };
        assert_ne!(a.canonical(), c.canonical());
    }
}
