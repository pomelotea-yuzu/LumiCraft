//! 构图几何：S／B／G／O 四层坐标与一次性变换（C06 T02，设计 §D1）。
//!
//! 四层坐标，转换只做一次：
//!
//! - **S** 方向校正后的未裁源网格。渐变端点、权重与质感邻域始终在 S；
//! - **B** S 顺时针四分之一转后的整数基准网格：只交换宽高，不插值；
//! - **G** 绕 B 中心细转后、包住旋转边界矩形的未裁构图网格：取景与裁框都在这里；
//! - **O** G 内裁框减去左上角后的成片网格：视口、100% 与分带输出都在这层之上再缩放。
//!
//! 本模块只做纯几何：不读像素、不认识视口／DPR／CSS，也不写文档。存档只存
//! [`Framing`] 与 [`CropRect`]，其余尺寸与全部映射都由它们加源尺寸重新算出来——
//! 因此重开、切视图与导出不可能各用一套坐标。
//!
//! 约定与 `grid` 模块一致：原点左上、`x` 向右、`y` 向下，像素索引整数，取样中心
//! `(i+0.5, j+0.5)`，矩形半开区间。正角在屏幕上顺时针。

use serde::{Deserialize, Serialize};

use crate::document::{
    CropRect, DocumentError, FINE_ANGLE_LIMIT_TENTHS, Framing, MAX_QUARTER_TURNS,
};
use crate::frame_extras::{BlankPolicy, FrameExtras, clip_region_to_quad};
use crate::grid::PixelRegion;

/// 几何容差。源单边上限 32 768、双精度相对误差 ~1e-16，绝对误差在 1e-11 量级；
/// 取 1e-9 既吸收旋转舍入，又远小于 1 个像素，不会把真正越界的框放进来。
const EPS: f64 = 1e-9;

/// 两点拉水平时视为退化的线段长度（G 像素）。
const DEGENERATE_LENGTH: f64 = 1e-6;

/// 像素网格尺寸。四层坐标各自的宽高都用它表达，避免到处传裸元组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Extent {
    pub width: u32,
    pub height: u32,
}

impl Extent {
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// 交换宽高：四分之一转对网格的唯一影响。
    #[must_use]
    pub const fn swapped(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
        }
    }

    #[must_use]
    pub const fn as_tuple(self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

impl From<(u32, u32)> for Extent {
    fn from((width, height): (u32, u32)) -> Self {
        Self { width, height }
    }
}

impl From<Extent> for (u32, u32) {
    fn from(extent: Extent) -> Self {
        extent.as_tuple()
    }
}

/// 连续坐标点（像素边界坐标）。同一类型用于四层网格，落在哪一层由调用的映射决定。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// 工具内的比例锁：**只约束当前操作，不入档**（设计 §D1）。
///
/// 转 90° 时由工具自己 [`AspectRatio::swapped`] 交换横竖；文档里没有它的位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AspectRatio {
    pub width: u32,
    pub height: u32,
}

impl AspectRatio {
    pub const SQUARE: Self = Self {
        width: 1,
        height: 1,
    };
    pub const FOUR_THREE: Self = Self {
        width: 4,
        height: 3,
    };
    pub const THREE_TWO: Self = Self {
        width: 3,
        height: 2,
    };
    pub const SIXTEEN_NINE: Self = Self {
        width: 16,
        height: 9,
    };

    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// 宽／高。调用方保证两轴非零。
    #[must_use]
    pub fn ratio(self) -> f64 {
        f64::from(self.width) / f64::from(self.height)
    }

    /// 转 90° 后的同一比例。
    #[must_use]
    pub const fn swapped(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
        }
    }

    /// 约分成最简整数比：整数框上的比例约束按它求倍数，原值太大会让倍数恒为 0。
    #[must_use]
    pub fn reduced(self) -> Self {
        let divisor = gcd(self.width, self.height);
        if divisor <= 1 {
            self
        } else {
            Self {
                width: self.width / divisor,
                height: self.height / divisor,
            }
        }
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    let (mut a, mut b) = (a, b);
    while b != 0 {
        let next = a % b;
        a = b;
        b = next;
    }
    a
}

/// 一次构图的四层尺寸、裁框与源四边形（设计 §D1）。
///
/// 它同时是发给前端的"同代映射描述"：前端据 `grid`／`output` 取片、据 `quad` 画源范围，
/// 不自己从角度重算旋转。所有字段都是派生的，可由 [`FrameGeometry::new`] 从
/// `source + framing + crop` 完整重建。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameGeometry {
    source: Extent,
    framing: Framing,
    base: Extent,
    grid: Extent,
    crop: Option<CropRect>,
    output: Extent,
    /// 有效源四边形在 G 中的四个角，顺时针：左上、右上、右下、左下。
    /// 带扩展段时这是叠加变换后的四边形；缺段时就是直角转＋细转的结果。
    quad: [Point; 4],
    /// 细转余弦／正弦（屏幕坐标，y 向下；正角顺时针）。
    cos: f64,
    sin: f64,
    /// V3-07 构图扩展段。`None` 表示旧构图路径，所有映射逐字节等价。
    extras: Option<FrameExtras>,
}

impl FrameGeometry {
    /// 只算网格与映射，不带裁框。用于求解候选裁框（此刻还没有合法裁框可校验）。
    ///
    /// # Errors
    ///
    /// 构图角越界（四分之一转 0…3、细转 ±45.0°）。
    pub fn grid_of(source: Extent, framing: Framing) -> Result<Self, DocumentError> {
        Self::grid_of_extras(source, framing, None)
    }

    /// 带 V3-07 扩展段的网格构造。扩展段全中性时等价于 [`Self::grid_of`]。
    ///
    /// # Errors
    ///
    /// 构图角越界，或扩展段非法（未知版本、越界、透视分母穿越零或面积退化）。
    pub fn grid_of_extras(
        source: Extent,
        framing: Framing,
        extras: Option<FrameExtras>,
    ) -> Result<Self, DocumentError> {
        framing.validate()?;
        let base = if framing.quarter_turns.is_multiple_of(2) {
            source
        } else {
            source.swapped()
        };
        let (cos, sin) = if framing.angle_tenths == 0 {
            (1.0, 0.0)
        } else {
            let radians = (f64::from(framing.angle_tenths) / 10.0).to_radians();
            (radians.cos(), radians.sin())
        };
        let grid = if framing.angle_tenths == 0 {
            base
        } else {
            grid_bounds(base, cos, sin)
        };
        let base_quad = quad_in_grid(base, grid, cos, sin);
        let extras = extras.filter(|extras| !extras.is_neutral());
        let quad = match &extras {
            Some(extras) => extras
                .effective_quad(&base_quad, grid)
                .map_err(|_| DocumentError::FrameExtras)?,
            None => base_quad,
        };
        Ok(Self {
            source,
            framing,
            base,
            grid,
            crop: None,
            output: grid,
            quad,
            cos,
            sin,
            extras,
        })
    }

    /// 完整构图：网格 + 裁框，并复核裁框落在有效源四边形内。
    ///
    /// # Errors
    ///
    /// 构图角越界、非零细转缺裁框（[`DocumentError::CropRequiredForAngle`]）、
    /// 裁框为空／溢出／越出 G（[`DocumentError::CropOutOfBounds`]）或越出源四边形
    /// （[`DocumentError::CropOutsideSource`]）。
    pub fn new(
        source: Extent,
        framing: Framing,
        crop: Option<CropRect>,
    ) -> Result<Self, DocumentError> {
        Self::new_extras(source, framing, crop, None)
    }

    /// 带 V3-07 扩展段的完整构图。扩展段全中性时等价于 [`Self::new`]。
    ///
    /// # Errors
    ///
    /// 同 [`Self::new`]，外加扩展段非法。
    pub fn new_extras(
        source: Extent,
        framing: Framing,
        crop: Option<CropRect>,
        extras: Option<FrameExtras>,
    ) -> Result<Self, DocumentError> {
        let mut geometry = Self::grid_of_extras(source, framing, extras)?;
        if framing.angle_tenths != 0 && crop.is_none() {
            return Err(DocumentError::CropRequiredForAngle);
        }
        if let Some(crop) = crop {
            geometry.check_crop(crop)?;
            geometry.crop = Some(crop);
            geometry.output = Extent::new(crop.width, crop.height);
        }
        Ok(geometry)
    }

    /// 构图身份：只由源尺寸、构图角、扩展段与裁框决定（不含颜色、目标与代次）。
    ///
    /// 前端拿它把"这一帧属于哪份几何"钉在协议上：帧、覆盖层映射和 100% 取片请求
    /// 必须携带同一个值，任何一项变了就必须重新取尺寸（设计 §D4）。
    #[must_use]
    pub fn composition_id(&self) -> String {
        let crop = self.crop.map_or_else(
            || "none".to_string(),
            |crop| format!("{},{},{},{}", crop.x, crop.y, crop.width, crop.height),
        );
        let mut parts = vec![
            "source".to_string(),
            format!("{}x{}", self.source.width, self.source.height),
            "framing".to_string(),
            format!(
                "{}:{}",
                self.framing.quarter_turns % 4,
                self.framing.angle_tenths
            ),
            "grid".to_string(),
            format!("{}x{}", self.grid.width, self.grid.height),
            "crop".to_string(),
            crop,
        ];
        if let Some(extras) = &self.extras {
            parts.extend(extras.canonical());
        }
        crate::plan::digest(&parts)
    }

    #[must_use]
    pub const fn source(&self) -> Extent {
        self.source
    }

    #[must_use]
    pub const fn framing(&self) -> Framing {
        self.framing
    }

    /// 四分之一转后的整数基准网格 B。
    #[must_use]
    pub const fn base(&self) -> Extent {
        self.base
    }

    /// 未裁构图网格 G。
    #[must_use]
    pub const fn grid(&self) -> Extent {
        self.grid
    }

    /// 成片网格 O：裁框尺寸；无裁框时等于 G。
    #[must_use]
    pub const fn output(&self) -> Extent {
        self.output
    }

    #[must_use]
    pub const fn crop(&self) -> Option<CropRect> {
        self.crop
    }

    /// 有效源四边形在 G 中的四角（顺时针）。
    #[must_use]
    pub const fn quad(&self) -> [Point; 4] {
        self.quad
    }

    #[must_use]
    pub const fn cos(&self) -> f64 {
        self.cos
    }

    #[must_use]
    pub const fn sin(&self) -> f64 {
        self.sin
    }

    /// 是否可用纯整数四分之一转取样快路。带扩展段（翻转/透视/缩放/位移）时映射
    /// 不再是整数格对齐，必须走双线性并逐点判源域，否则空白区会被错当成不透明。
    #[must_use]
    pub const fn quarter_only(&self) -> bool {
        self.framing.angle_tenths == 0 && self.extras.is_none()
    }

    /// V3-07 构图扩展段；`None` 表示旧构图路径。
    #[must_use]
    pub const fn extras(&self) -> Option<&FrameExtras> {
        self.extras.as_ref()
    }

    /// 空白策略：缺段时恒为裁切空白。
    #[must_use]
    pub const fn blank_policy(&self) -> BlankPolicy {
        match &self.extras {
            Some(extras) => extras.blank,
            None => BlankPolicy::CropBlank,
        }
    }

    // ---- 映射：S ↔ B ↔ G ↔ O ----

    /// S → B：整数四分之一转（顺时针），只交换、不插值。
    #[must_use]
    pub fn source_to_base(&self, point: Point) -> Point {
        let (sw, sh) = (f64::from(self.source.width), f64::from(self.source.height));
        match self.framing.quarter_turns % 4 {
            1 => Point::new(sh - point.y, point.x),
            2 => Point::new(sw - point.x, sh - point.y),
            3 => Point::new(point.y, sw - point.x),
            _ => point,
        }
    }

    /// B → S：上面那条的解析逆。
    #[must_use]
    pub fn base_to_source(&self, point: Point) -> Point {
        let (sw, sh) = (f64::from(self.source.width), f64::from(self.source.height));
        match self.framing.quarter_turns % 4 {
            1 => Point::new(point.y, sh - point.x),
            2 => Point::new(sw - point.x, sh - point.y),
            3 => Point::new(sw - point.y, point.x),
            _ => point,
        }
    }

    /// B → G：绕 B 中心细转，B 中心对齐到 G 中心。
    #[must_use]
    pub fn base_to_grid(&self, point: Point) -> Point {
        if self.framing.angle_tenths == 0 {
            return point;
        }
        let dx = point.x - f64::from(self.base.width) / 2.0;
        let dy = point.y - f64::from(self.base.height) / 2.0;
        Point::new(
            f64::from(self.grid.width) / 2.0 + self.cos * dx - self.sin * dy,
            f64::from(self.grid.height) / 2.0 + self.sin * dx + self.cos * dy,
        )
    }

    /// G → B：细转的解析逆。
    #[must_use]
    pub fn grid_to_base(&self, point: Point) -> Point {
        if self.framing.angle_tenths == 0 {
            return point;
        }
        let dx = point.x - f64::from(self.grid.width) / 2.0;
        let dy = point.y - f64::from(self.grid.height) / 2.0;
        Point::new(
            f64::from(self.base.width) / 2.0 + self.cos * dx + self.sin * dy,
            f64::from(self.base.height) / 2.0 - self.sin * dx + self.cos * dy,
        )
    }

    /// S → G：正变换（画源坐标覆盖层用）。
    ///
    /// 先直角转＋细转到未裁网格 G0，再叠加 V3-07 扩展变换；缺段时退化为旧路径。
    #[must_use]
    pub fn source_to_grid(&self, point: Point) -> Point {
        let in_base_grid = self.base_to_grid(self.source_to_base(point));
        match &self.extras {
            Some(extras) => extras.map_forward(in_base_grid, self.grid),
            None => in_base_grid,
        }
    }

    /// G → S：逆变换（画布落点回源坐标用）。
    ///
    /// 先逆 V3-07 扩展变换回未裁网格 G0，再逆细转＋直角转回源；缺段时退化为旧路径。
    #[must_use]
    pub fn grid_to_source(&self, point: Point) -> Point {
        let in_base_grid = match &self.extras {
            Some(extras) => extras.map_inverse(point, self.grid),
            None => point,
        };
        self.base_to_source(self.grid_to_base(in_base_grid))
    }

    /// G 像素中心的源坐标：细转取样就按它反投。
    #[must_use]
    pub fn grid_pixel_center_to_source(&self, x: u32, y: u32) -> Point {
        self.grid_to_source(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5))
    }

    /// O 像素中心的源坐标。
    #[must_use]
    pub fn output_pixel_center_to_source(&self, x: u32, y: u32) -> Point {
        self.output_point_to_source(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5))
    }

    /// O 连续坐标（像素中心口径）的源坐标；缩放工作格按法线化坐标复用同一几何。
    #[must_use]
    pub fn output_point_to_source(&self, point: Point) -> Point {
        self.grid_to_source(self.output_to_grid(point))
    }

    /// O 坐标 → G 坐标（连续值，含平移）。
    #[must_use]
    pub fn output_to_grid(&self, point: Point) -> Point {
        let origin = self.crop_origin();
        Point::new(point.x + origin.0, point.y + origin.1)
    }

    /// G 坐标 → O 坐标（连续值，含平移）。
    #[must_use]
    pub fn grid_to_output(&self, point: Point) -> Point {
        let origin = self.crop_origin();
        Point::new(point.x - origin.0, point.y - origin.1)
    }

    /// O 上的整数区域平移到 G（同尺寸、同宽高）。
    #[must_use]
    pub fn output_region_to_grid(&self, region: PixelRegion) -> PixelRegion {
        let origin = self.crop_origin();
        PixelRegion {
            x: to_u32(f64::from(region.x) + origin.0),
            y: to_u32(f64::from(region.y) + origin.1),
            width: region.width,
            height: region.height,
        }
    }

    // ---- 判据 ----

    /// G 上的点是否落在有效源四边形内（含边界）。
    ///
    /// 四边形是 S 旋转后的形状，判"点是否在四边形内"与判"反投点是否在 S 内"等价；
    /// 这里直接判四边形，省一次逆变换。
    #[must_use]
    pub fn contains(&self, point: Point) -> bool {
        let mut positive = false;
        let mut negative = false;
        for index in 0..4 {
            let a = self.quad[index];
            let b = self.quad[(index + 1) % 4];
            let cross = (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x);
            if cross > EPS {
                positive = true;
            } else if cross < -EPS {
                negative = true;
            }
        }
        !(positive && negative)
    }

    /// 裁框是否可确认：至少 1×1，且四角（含边界）都在源四边形内。
    #[must_use]
    pub fn contains_crop(&self, crop: CropRect) -> bool {
        self.check_crop(crop).is_ok()
    }

    /// 反投点是否在源域内。取样前先判它，域外点不得混入颜色（设计 §D4）。
    #[must_use]
    pub fn is_inside_source(&self, point: Point) -> bool {
        let source = self.grid_to_source(point);
        let width = f64::from(self.source.width);
        let height = f64::from(self.source.height);
        source.x >= -EPS && source.y >= -EPS && source.x <= width + EPS && source.y <= height + EPS
    }

    /// G 上一块可见区域在 S 上的足迹（含双线性所需 1 像素 tap）。
    ///
    /// 返回的是 S 轴对齐外接框（保守超集）：旋转后的一块矩形在 S 上是斜的，外接框必然
    /// 略大。质感 halo 不在这里加——它属于调度侧，按现有规则扩同一块足迹。
    ///
    /// 完全落在源四边形之外时返回 `None`。
    ///
    /// V3-07（审阅 R2）：带透视时先把读取块与有效四边形求交，只对交集顶点反投。
    /// 否则目标块跨过有效边和逆映射极点时，直接反投四角会低估所需源范围，
    /// 导致 100% 裁片或分带边缘丢像素；空交集直接返回 `None`（纯空白块）。
    #[must_use]
    pub fn source_footprint(&self, region: PixelRegion) -> Option<PixelRegion> {
        if region.width == 0 || region.height == 0 {
            return None;
        }
        let vertices: Vec<Point> = if self.extras.is_some() {
            clip_region_to_quad(region, &self.quad)
        } else {
            let x0 = f64::from(region.x);
            let y0 = f64::from(region.y);
            let x1 = x0 + f64::from(region.width);
            let y1 = y0 + f64::from(region.height);
            vec![
                Point::new(x0, y0),
                Point::new(x1, y0),
                Point::new(x1, y1),
                Point::new(x0, y1),
            ]
        };
        if vertices.is_empty() {
            return None;
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for vertex in vertices {
            let source = self.grid_to_source(vertex);
            min_x = min_x.min(source.x);
            min_y = min_y.min(source.y);
            max_x = max_x.max(source.x);
            max_y = max_y.max(source.y);
        }
        if !min_x.is_finite() || !max_x.is_finite() {
            return None;
        }
        let width = f64::from(self.source.width);
        let height = f64::from(self.source.height);
        let left = (min_x.floor() - 1.0).max(0.0);
        let top = (min_y.floor() - 1.0).max(0.0);
        let right = (max_x.ceil() + 1.0).min(width);
        let bottom = (max_y.ceil() + 1.0).min(height);
        if right <= left || bottom <= top {
            return None;
        }
        Some(PixelRegion {
            x: to_u32(left),
            y: to_u32(top),
            width: to_u32(right - left),
            height: to_u32(bottom - top),
        })
    }

    fn crop_origin(&self) -> (f64, f64) {
        self.crop
            .map_or((0.0, 0.0), |crop| (f64::from(crop.x), f64::from(crop.y)))
    }

    fn check_crop(&self, crop: CropRect) -> Result<(), DocumentError> {
        crop.validate_shape()?;
        // 裁框始终必须在固定的未裁网格 G 内。
        crop.validate(self.grid.as_tuple())?;
        // 没有细转、没有扩展段时走旧整数快路（逐字节等价）。
        if self.framing.angle_tenths == 0 && self.extras.is_none() {
            return Ok(());
        }
        let x0 = f64::from(crop.x);
        let y0 = f64::from(crop.y);
        let x1 = x0 + f64::from(crop.width);
        let y1 = y0 + f64::from(crop.height);
        let corners = [
            Point::new(x0, y0),
            Point::new(x1, y0),
            Point::new(x1, y1),
            Point::new(x0, y1),
        ];
        match self.blank_policy() {
            // 裁切空白：四角都必须落在有效源四边形内（与旧细转规则一致）。
            BlankPolicy::CropBlank => {
                if !corners.iter().all(|corner| self.contains(*corner)) {
                    return Err(DocumentError::CropOutsideSource);
                }
            }
            // 保留空白：裁框越出有效画面也可，但必须包含至少一个有效源点，
            // 否则就是全空白成片（无解）。
            BlankPolicy::KeepBlank => {
                let center = Point::new(f64::midpoint(x0, x1), f64::midpoint(y0, y1));
                let meaningful = self.contains(center)
                    || corners.iter().any(|corner| self.contains(*corner))
                    || self.quad.iter().any(|corner| {
                        corner.x >= x0 && corner.x <= x1 && corner.y >= y0 && corner.y <= y1
                    });
                if !meaningful {
                    return Err(DocumentError::CropOutsideSource);
                }
            }
        }
        Ok(())
    }

    fn grid_center(&self) -> Point {
        Point::new(
            f64::from(self.grid.width) / 2.0,
            f64::from(self.grid.height) / 2.0,
        )
    }
}

/// 细转后的网格：宽高向上取整包住旋转后的边界矩形（设计 §D1）。
fn grid_bounds(base: Extent, cos: f64, sin: f64) -> Extent {
    let width = f64::from(base.width) * cos.abs() + f64::from(base.height) * sin.abs();
    let height = f64::from(base.width) * sin.abs() + f64::from(base.height) * cos.abs();
    Extent::new(to_u32(width.ceil()), to_u32(height.ceil()))
}

/// 有效源四边形在 G 中的四角：B 的四角绕 B 中心细转，中心对齐到 G 中心。
fn quad_in_grid(base: Extent, grid: Extent, cos: f64, sin: f64) -> [Point; 4] {
    let bw = f64::from(base.width);
    let bh = f64::from(base.height);
    let bcx = bw / 2.0;
    let bcy = bh / 2.0;
    let gcx = f64::from(grid.width) / 2.0;
    let gcy = f64::from(grid.height) / 2.0;
    let map = |x: f64, y: f64| {
        let dx = x - bcx;
        let dy = y - bcy;
        Point::new(gcx + cos * dx - sin * dy, gcy + sin * dx + cos * dy)
    };
    [map(0.0, 0.0), map(bw, 0.0), map(bw, bh), map(0.0, bh)]
}

/// 两个点拉成水平所需的细转角度（单位 0.1°），已抵消当前候选角度。
///
/// 取线段方向折到 `(-90°, 90°]` 后再消角，因此**反向画线结果相同**（设计 §D1）。
/// 返回 `None` 表示不提交：线段退化（长度近零），或结果越出 ±45.0°。
///
/// 两个点都在**当前候选的 G** 里——取景层显示的是 G（裁框之外的内容也看得见）。
#[must_use]
pub fn level_angle(current_angle_tenths: i16, from: Point, to: Point) -> Option<i16> {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    if dx.hypot(dy) < DEGENERATE_LENGTH {
        return None;
    }
    let mut degrees = dy.atan2(dx).to_degrees();
    while degrees > 90.0 {
        degrees -= 180.0;
    }
    while degrees <= -90.0 {
        degrees += 180.0;
    }
    let candidate = (f64::from(current_angle_tenths) - degrees * 10.0).round();
    // 上限与文档层同一份定义，避免两处各写一个 450。
    if candidate.abs() > f64::from(FINE_ANGLE_LIMIT_TENTHS) {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "上面已把候选夹在 ±450，i16 足够"
    )]
    Some(candidate as i16)
}

/// 转 90° 后的裁框：G 内整数转框并交换宽高（设计 §D1）。
///
/// 不做浮点、不向外凑整；G 的宽高在转 90° 前后严格互换，所以连续四次回到原框。
#[must_use]
pub fn rotate_crop_clockwise(crop: CropRect, grid: Extent) -> CropRect {
    CropRect {
        // 合法裁框不会越界；这里仍用饱和减法，坏输入交给后续校验拒绝而不是 panic。
        x: grid
            .height
            .saturating_sub(crop.y.saturating_add(crop.height)),
        y: crop.x,
        width: crop.height,
        height: crop.width,
    }
}

/// 逆时针转 90° 的裁框。
#[must_use]
pub fn rotate_crop_counterclockwise(crop: CropRect, grid: Extent) -> CropRect {
    CropRect {
        x: crop.y,
        y: grid.width.saturating_sub(crop.x.saturating_add(crop.width)),
        width: crop.height,
        height: crop.width,
    }
}

/// 转 90°：四分之一转加减一次，裁框随整数转框交换宽高，细转保留。
///
/// # Errors
///
/// 新构图角不合法（源尺寸极端时 G 可能溢出），或转框后裁框越界。
pub fn rotate_composition(
    source: Extent,
    framing: Framing,
    crop: Option<CropRect>,
    clockwise: bool,
) -> Result<(Framing, Option<CropRect>), DocumentError> {
    let next = Framing {
        quarter_turns: if clockwise {
            (framing.quarter_turns + 1) % (MAX_QUARTER_TURNS + 1)
        } else {
            (framing.quarter_turns + MAX_QUARTER_TURNS) % (MAX_QUARTER_TURNS + 1)
        },
        angle_tenths: framing.angle_tenths,
    };
    let before = FrameGeometry::grid_of(source, framing)?;
    let crop = crop.map(|crop| {
        if clockwise {
            rotate_crop_clockwise(crop, before.grid)
        } else {
            rotate_crop_counterclockwise(crop, before.grid)
        }
    });
    FrameGeometry::new(source, next, crop)?;
    Ok((next, crop))
}

/// 把候选裁框收回有效源四边形内：优先缩小、尽量保中心，最后向内落到整数框。
///
/// 零细转（G 是矩形）按边收回，保住用户已经拖出来的那部分；有细转时绕中心等比缩小，
/// 请求的中心连 1 像素都放不下才移到图心（设计 §D1）。比例锁只在整数框上成立：
/// 按最简整数比取最大倍数，不向外凑整。
#[must_use]
pub fn fit_crop(
    geometry: &FrameGeometry,
    desired: CropRect,
    aspect: Option<AspectRatio>,
) -> Option<CropRect> {
    if desired.width == 0 || desired.height == 0 {
        return None;
    }
    if geometry.framing().angle_tenths == 0 && geometry.extras().is_none() {
        return fit_axis_aligned(geometry, desired, aspect);
    }
    // 有细转或扩展段：先按比例锁收缩到同一比例，再绕中心等比缩到四边形内。
    let mut width = f64::from(desired.width);
    let mut height = f64::from(desired.height);
    if let Some(aspect) = aspect {
        // 只收缩不放大：锁比例不等于替用户放大裁框。
        height = height.min(width / aspect.ratio());
        width = height * aspect.ratio();
    }
    let center = Point::new(
        f64::from(desired.x) + f64::from(desired.width) / 2.0,
        f64::from(desired.y) + f64::from(desired.height) / 2.0,
    );
    fit_about(geometry, center, width, height, aspect)
        .or_else(|| fit_about(geometry, geometry.grid_center(), width, height, aspect))
}

/// 零细转：G 是矩形，按边收回即可（等价于"优先缩小"且保住已拖出的部分）。
///
/// 比例锁不在这一步收缩：直接把候选框交给整数框求解，锁定后的框会在收回的区域里居中，
/// 不会因为先缩宽或先缩高而偏向一角。
fn fit_axis_aligned(
    geometry: &FrameGeometry,
    desired: CropRect,
    aspect: Option<AspectRatio>,
) -> Option<CropRect> {
    let grid_width = f64::from(geometry.grid().width);
    let grid_height = f64::from(geometry.grid().height);
    let left_f = f64::from(desired.x);
    let top_f = f64::from(desired.y);
    if left_f >= grid_width || top_f >= grid_height {
        return None;
    }
    let left = left_f.max(0.0);
    let top = top_f.max(0.0);
    let right = (left_f + f64::from(desired.width)).min(grid_width);
    let bottom = (top_f + f64::from(desired.height)).min(grid_height);
    integer_box(geometry, left, top, right, bottom, aspect)
}

/// 有细转：绕中心等比缩到四边形内；缩放不出来时返回 `None`（由调用方换中心重试）。
fn fit_about(
    geometry: &FrameGeometry,
    center: Point,
    width: f64,
    height: f64,
    aspect: Option<AspectRatio>,
) -> Option<CropRect> {
    if !geometry.contains(center) {
        return None;
    }
    let scale = scale_to_fit(geometry, center, width, height);
    if scale <= 0.0 {
        return None;
    }
    let half_w = width * scale / 2.0;
    let half_h = height * scale / 2.0;
    integer_box(
        geometry,
        center.x - half_w,
        center.y - half_h,
        center.x + half_w,
        center.y + half_h,
        aspect,
    )
}

/// 二分求最大等比缩放，使以 `center` 为中心、`width × height` 的框四角都在四边形内。
fn scale_to_fit(geometry: &FrameGeometry, center: Point, width: f64, height: f64) -> f64 {
    if contains_rect(geometry, center, width, height) {
        return 1.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..60 {
        let middle = f64::midpoint(low, high);
        if contains_rect(geometry, center, width * middle, height * middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

fn contains_rect(geometry: &FrameGeometry, center: Point, width: f64, height: f64) -> bool {
    let half_w = width / 2.0;
    let half_h = height / 2.0;
    [
        Point::new(center.x - half_w, center.y - half_h),
        Point::new(center.x + half_w, center.y - half_h),
        Point::new(center.x + half_w, center.y + half_h),
        Point::new(center.x - half_w, center.y + half_h),
    ]
    .into_iter()
    .all(|corner| geometry.contains(corner))
}

/// 内向落整数框：四边向内取整，再按比例锁取最简整数倍、在框内居中放置。
fn integer_box(
    geometry: &FrameGeometry,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    aspect: Option<AspectRatio>,
) -> Option<CropRect> {
    let left_i = to_u32(left.ceil().max(0.0));
    let top_i = to_u32(top.ceil().max(0.0));
    let right_i = to_u32(right.floor().min(f64::from(geometry.grid().width)));
    let bottom_i = to_u32(bottom.floor().min(f64::from(geometry.grid().height)));
    if right_i <= left_i || bottom_i <= top_i {
        return None;
    }
    let mut width = right_i - left_i;
    let mut height = bottom_i - top_i;
    let Some(aspect) = aspect.map(AspectRatio::reduced) else {
        return Some(CropRect {
            x: left_i,
            y: top_i,
            width,
            height,
        });
    };
    let steps = (width / aspect.width).min(height / aspect.height);
    if steps == 0 {
        return None;
    }
    width = steps * aspect.width;
    height = steps * aspect.height;
    let x = left_i + (right_i - left_i - width) / 2;
    let y = top_i + (bottom_i - top_i - height) / 2;
    Some(CropRect {
        x,
        y,
        width,
        height,
    })
}

/// 细转角度变化后，从手势起始框重算候选裁框。
///
/// 把起始框中心经 S 映到新 G，尽量保留中心与已有宽高比，再收回新四边形
/// （设计 §D1「细调从本次手势起始框重算」）。起始无裁框时从起点构图的全幅开始。
///
/// 返回 `None` 表示这一候选无解，调用方应拒绝本次手势而不是写入半个状态。
#[must_use]
pub fn reframe_crop(
    source: Extent,
    start_framing: Framing,
    start_crop: Option<CropRect>,
    next_framing: Framing,
    aspect: Option<AspectRatio>,
) -> Option<CropRect> {
    let before = FrameGeometry::grid_of(source, start_framing).ok()?;
    let start = start_crop.unwrap_or_else(|| CropRect::full(before.grid.width, before.grid.height));
    let next = FrameGeometry::grid_of(source, next_framing).ok()?;
    let center = before.grid_to_source(Point::new(
        f64::from(start.x) + f64::from(start.width) / 2.0,
        f64::from(start.y) + f64::from(start.height) / 2.0,
    ));
    let center = next.source_to_grid(center);
    // 用一个"以映射中心为中点、与原框同尺寸"的候选，交给同一套收回逻辑。
    let half_w = f64::from(start.width) / 2.0;
    let half_h = f64::from(start.height) / 2.0;
    let desired = CropRect {
        x: to_u32(center.x - half_w),
        y: to_u32(center.y - half_h),
        width: start.width,
        height: start.height,
    };
    // 比例锁：调用方给了锁就**只认这条锁**（锁不上就拒绝，不悄悄放宽）；
    // 没给锁时先试着按起始框的比例落整数框，退一步才是"等比缩小 + 向内取整"。
    // 后者是必要的：未裁全幅细转时起始框比例可能是 447:365 这种粗比，
    // 整数倍收缩一档就归零，只有精确锁会必然无解（T08 拉水平踩到）。
    let mut locks: Vec<Option<AspectRatio>> =
        vec![aspect.or(Some(AspectRatio::new(start.width, start.height)))];
    if aspect.is_none() {
        locks.push(None);
    }
    let mut fitted = None;
    'search: for lock in locks {
        for center in [center, next.grid_center()] {
            // 原中心无解时向图心移动后重试（设计 §D1）。
            let candidate = if next.framing().angle_tenths == 0 {
                fit_crop(&next, desired, lock)
            } else {
                fit_about(
                    &next,
                    center,
                    f64::from(start.width),
                    f64::from(start.height),
                    lock,
                )
            };
            if candidate.is_some() {
                fitted = candidate;
                break 'search;
            }
        }
    }
    fitted.filter(|crop| next.contains_crop(*crop))
}

/// f64 → u32。几何量都在 [0, 46341]（源单边 ≤ 32768，旋转后 ≤ 46341），调用方保证非负。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "几何量已夹在 0…46341，u32 足够"
)]
fn to_u32(value: f64) -> u32 {
    value as u32
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::{
        AspectRatio, Extent, FrameGeometry, Point, fit_crop, level_angle, reframe_crop,
        rotate_composition,
    };
    use crate::document::{CropRect, DocumentError, Framing};
    use crate::frame_extras::{BlankPolicy, FrameExtras};
    use crate::grid::PixelRegion;

    const SOURCE: Extent = Extent::new(100, 50);
    const TOLERANCE: f64 = 1e-9;

    /// 一次四分之一转的期望：转数、四个源角落到的 B 坐标、基准网格尺寸。
    type TurnCase = (u8, [(f64, f64); 4], Extent);

    fn framing(quarter_turns: u8, angle_tenths: i16) -> Framing {
        Framing {
            quarter_turns,
            angle_tenths,
        }
    }

    fn close(left: f64, right: f64) -> bool {
        (left - right).abs() <= TOLERANCE
    }

    fn assert_point(actual: Point, expected: (f64, f64)) {
        assert!(
            close(actual.x, expected.0) && close(actual.y, expected.1),
            "期望 {expected:?}，实际 ({}, {})",
            actual.x,
            actual.y
        );
    }

    fn center_of(crop: CropRect) -> Point {
        Point::new(
            f64::from(crop.x) + f64::from(crop.width) / 2.0,
            f64::from(crop.y) + f64::from(crop.height) / 2.0,
        )
    }

    #[test]
    fn quarter_turns_are_exact_integer_permutations() {
        // 顺时针：源四角落到 B 的对应角，整数进出，不插值
        let expectations: [TurnCase; 4] = [
            (
                0,
                [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)],
                Extent::new(100, 50),
            ),
            (
                1,
                [(50.0, 0.0), (50.0, 100.0), (0.0, 100.0), (0.0, 0.0)],
                Extent::new(50, 100),
            ),
            (
                2,
                [(100.0, 50.0), (0.0, 50.0), (0.0, 0.0), (100.0, 0.0)],
                Extent::new(100, 50),
            ),
            (
                3,
                [(0.0, 100.0), (0.0, 0.0), (50.0, 0.0), (50.0, 100.0)],
                Extent::new(50, 100),
            ),
        ];
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)];
        for (turns, expected, base) in expectations {
            let geometry = FrameGeometry::grid_of(SOURCE, framing(turns, 0)).unwrap();
            assert_eq!(geometry.base(), base, "{turns} 次四分之一转的 B");
            assert_eq!(geometry.grid(), base, "零细转时 G 就是 B");
            for (corner, target) in corners.iter().zip(expected) {
                assert_point(
                    geometry.source_to_base(Point::new(corner.0, corner.1)),
                    target,
                );
            }
        }
    }

    #[test]
    fn zero_fine_angle_is_an_exact_identity_on_the_base_grid() {
        let geometry = FrameGeometry::grid_of(SOURCE, framing(1, 0)).unwrap();
        assert_eq!(geometry.grid(), Extent::new(50, 100));
        assert_eq!(geometry.cos(), 1.0);
        assert_eq!(geometry.sin(), 0.0);
        assert_eq!(
            geometry.quad(),
            [
                Point::new(0.0, 0.0),
                Point::new(50.0, 0.0),
                Point::new(50.0, 100.0),
                Point::new(0.0, 100.0),
            ]
        );
        // 顺时针 90°：G 的左上像素来自 S 的左下像素
        assert_point(geometry.grid_pixel_center_to_source(0, 0), (0.5, 49.5));
        assert_point(geometry.grid_pixel_center_to_source(49, 99), (99.5, 0.5));
        assert_point(geometry.source_to_grid(Point::new(0.0, 50.0)), (0.0, 0.0));
    }

    #[test]
    fn fine_rotation_grid_is_the_ceiled_bounding_box() {
        let straight = FrameGeometry::grid_of(SOURCE, framing(0, 100)).unwrap();
        // 100·cos10° + 50·sin10° = 107.16 → 108；100·sin10° + 50·cos10° = 66.61 → 67
        assert_eq!(straight.grid(), Extent::new(108, 67));
        // 先转 90° 再细转：宽高严格互换，转框公式才能只做整数交换
        let turned = FrameGeometry::grid_of(SOURCE, framing(1, 100)).unwrap();
        assert_eq!(turned.grid(), Extent::new(67, 108));
        // 有效源四边形整个落在 G 内（允许 ceil 留下的亚像素余量）
        for corner in turned.quad() {
            assert!(corner.x >= -TOLERANCE && corner.y >= -TOLERANCE);
            assert!(corner.x <= 67.0 + TOLERANCE && corner.y <= 108.0 + TOLERANCE);
        }
        // 正向映射把 S 中心送到 G 中心
        assert_point(
            straight.source_to_grid(Point::new(50.0, 25.0)),
            (54.0, 33.5),
        );
    }

    #[test]
    fn mappings_round_trip_across_quarter_turns_and_angles() {
        let points = [
            Point::new(0.0, 0.0),
            Point::new(0.5, 0.5),
            Point::new(99.5, 49.5),
            Point::new(50.0, 25.0),
            Point::new(12.25, 7.75),
        ];
        for turns in 0..4 {
            for angle in [0, 1, -1, 173, -87, 450, -450] {
                let geometry = FrameGeometry::grid_of(SOURCE, framing(turns, angle)).unwrap();
                for point in points {
                    let in_grid = geometry.source_to_grid(point);
                    let back = geometry.grid_to_source(in_grid);
                    assert!(close(back.x, point.x) && close(back.y, point.y));
                    let in_source = geometry.grid_to_source(point);
                    let again = geometry.source_to_grid(in_source);
                    assert!(close(again.x, point.x) && close(again.y, point.y));
                }
            }
        }
        // O 是 G 的平移：裁框左上角对应 O 的 (0,0)
        let cropped = FrameGeometry::new(
            SOURCE,
            framing(0, 0),
            Some(CropRect {
                x: 10,
                y: 5,
                width: 20,
                height: 10,
            }),
        )
        .unwrap();
        assert_eq!(cropped.output(), Extent::new(20, 10));
        assert_point(cropped.output_to_grid(Point::new(0.0, 0.0)), (10.0, 5.0));
        assert_point(cropped.output_pixel_center_to_source(0, 0), (10.5, 5.5));
        assert_eq!(
            cropped.output_region_to_grid(PixelRegion {
                x: 3,
                y: 4,
                width: 5,
                height: 6,
            }),
            PixelRegion {
                x: 13,
                y: 9,
                width: 5,
                height: 6,
            }
        );
    }

    #[test]
    fn level_angle_cancels_tilt_and_ignores_direction() {
        let horizontal = (Point::new(10.0, 10.0), Point::new(110.0, 10.0));
        assert_eq!(level_angle(0, horizontal.0, horizontal.1), Some(0));
        assert_eq!(
            level_angle(0, horizontal.1, horizontal.0),
            Some(0),
            "反向画线结果相同"
        );
        // 画面里向右下倾斜 10°：正角顺时针，所以抵消后是 -10.0°
        let tilt = Point::new(110.0, 10.0 + 100.0 * 10f64.to_radians().tan());
        assert_eq!(level_angle(0, horizontal.0, tilt), Some(-100));
        assert_eq!(level_angle(0, tilt, horizontal.0), Some(-100));
        assert_eq!(level_angle(45, horizontal.0, tilt), Some(-55));
        // 向上抬 10°：抵消后是 +10.0°
        let lift = Point::new(110.0, 10.0 - 100.0 * 10f64.to_radians().tan());
        assert_eq!(level_angle(0, horizontal.0, lift), Some(100));
        // 接近竖直的线、退化线都不提交
        assert_eq!(
            level_angle(0, Point::new(0.0, 0.0), Point::new(0.0, 100.0)),
            None
        );
        assert_eq!(
            level_angle(0, Point::new(0.0, 0.0), Point::new(0.0, 0.0)),
            None
        );
        // 结果越出 ±45.0° 不提交；贴着上限仍可提交
        let steep = Point::new(110.0, 10.0 + 100.0 * 46f64.to_radians().tan());
        assert_eq!(level_angle(0, horizontal.0, steep), None);
        let nearly = Point::new(110.0, 10.0 + 100.0 * 44.9f64.to_radians().tan());
        assert_eq!(level_angle(0, horizontal.0, nearly), Some(-449));
    }

    #[test]
    fn crop_must_lie_inside_the_source_quad() {
        // 零细转：G 是矩形，整幅裁框合法
        assert!(
            FrameGeometry::new(SOURCE, framing(1, 0), Some(CropRect::full(50, 100)))
                .unwrap()
                .contains_crop(CropRect::full(50, 100))
        );
        // 细转 30°：G 的四角没有像素，整幅框必须被拒
        let turned = FrameGeometry::grid_of(SOURCE, framing(0, 300)).unwrap();
        assert_eq!(turned.grid(), Extent::new(112, 94));
        assert!(!turned.contains_crop(CropRect::full(112, 94)));
        assert!(turned.contains_crop(CropRect {
            x: 50,
            y: 40,
            width: 12,
            height: 12,
        }));
        assert!(!turned.contains_crop(CropRect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        }));
        assert_eq!(
            FrameGeometry::new(SOURCE, framing(0, 300), Some(CropRect::full(112, 94))),
            Err(DocumentError::CropOutsideSource)
        );
        // 非零细转没有裁框：没有可交付的成片范围
        assert_eq!(
            FrameGeometry::new(SOURCE, framing(0, 300), None),
            Err(DocumentError::CropRequiredForAngle)
        );
        // 源域判定与四边形判定一致
        assert!(turned.is_inside_source(turned.quad()[0]));
        assert!(!turned.is_inside_source(Point::new(0.0, 0.0)));
    }

    #[test]
    fn source_footprint_expands_one_tap_and_clips_to_the_source() {
        let identity = FrameGeometry::new(
            SOURCE,
            framing(0, 0),
            Some(CropRect {
                x: 0,
                y: 0,
                width: 100,
                height: 50,
            }),
        )
        .unwrap();
        assert_eq!(
            identity.source_footprint(PixelRegion {
                x: 10,
                y: 5,
                width: 20,
                height: 10,
            }),
            Some(PixelRegion {
                x: 9,
                y: 4,
                width: 22,
                height: 12,
            })
        );
        // 贴边：外扩一个 tap 后被源边界截住
        assert_eq!(
            identity.source_footprint(PixelRegion {
                x: 95,
                y: 45,
                width: 5,
                height: 5,
            }),
            Some(PixelRegion {
                x: 94,
                y: 44,
                width: 6,
                height: 6,
            })
        );
        // 转 90°：G 的左上角来自 S 的左下角
        let turned = FrameGeometry::grid_of(SOURCE, framing(1, 0)).unwrap();
        assert_eq!(
            turned.source_footprint(PixelRegion {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }),
            Some(PixelRegion {
                x: 0,
                y: 39,
                width: 11,
                height: 11,
            })
        );
        // 完全落在源四边形外：没有足迹
        let rotated = FrameGeometry::grid_of(SOURCE, framing(0, 300)).unwrap();
        assert_eq!(
            rotated.source_footprint(PixelRegion {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }),
            None
        );
    }

    #[test]
    fn fit_crop_shrinks_inside_the_frame_and_honours_locks() {
        let geometry = FrameGeometry::new(SOURCE, framing(0, 0), None).unwrap();
        // 只越界一部分：砍掉越界边，保住已经拖出来的部分
        assert_eq!(
            fit_crop(
                &geometry,
                CropRect {
                    x: 90,
                    y: 0,
                    width: 50,
                    height: 50,
                },
                None
            ),
            Some(CropRect {
                x: 90,
                y: 0,
                width: 10,
                height: 50,
            })
        );
        // 右下角越界：收回成贴边的小框
        assert_eq!(
            fit_crop(
                &geometry,
                CropRect {
                    x: 95,
                    y: 45,
                    width: 30,
                    height: 30,
                },
                None
            ),
            Some(CropRect {
                x: 95,
                y: 45,
                width: 5,
                height: 5,
            })
        );
        // 完全不重叠：无解
        assert_eq!(
            fit_crop(
                &geometry,
                CropRect {
                    x: 200,
                    y: 200,
                    width: 10,
                    height: 10,
                },
                None
            ),
            None
        );
        // 1:1 锁在整数框上成立
        assert_eq!(
            fit_crop(
                &geometry,
                CropRect {
                    x: 90,
                    y: 0,
                    width: 50,
                    height: 50,
                },
                Some(AspectRatio::SQUARE)
            ),
            Some(CropRect {
                x: 90,
                y: 20,
                width: 10,
                height: 10,
            })
        );
        // 16:9 锁：取最大整数倍并居中，不向外凑整
        assert_eq!(
            fit_crop(
                &geometry,
                CropRect::full(100, 50),
                Some(AspectRatio::SIXTEEN_NINE)
            ),
            Some(CropRect {
                x: 10,
                y: 2,
                width: 80,
                height: 45,
            })
        );
        assert_eq!(
            AspectRatio::new(4000, 3000).reduced(),
            AspectRatio::FOUR_THREE
        );
        assert_eq!(AspectRatio::SIXTEEN_NINE.swapped(), AspectRatio::new(9, 16));
    }

    #[test]
    fn fit_crop_respects_effective_quad_with_extras() {
        let extras = FrameExtras {
            perspective_p_milli: 150,
            zoom_milli: 700,
            ..FrameExtras::default()
        };
        let geometry = FrameGeometry::grid_of_extras(SOURCE, framing(0, 0), Some(extras)).unwrap();
        let fitted = fit_crop(
            &geometry,
            CropRect::full(geometry.grid().width, geometry.grid().height),
            None,
        )
        .unwrap();
        assert!(
            geometry.contains_crop(fitted),
            "带扩展段的拟合裁框必须完全落在有效四边形内"
        );
        assert!(fitted.width < geometry.grid().width);
        assert!(fitted.height < geometry.grid().height);
    }

    #[test]
    fn fit_crop_keeps_the_centre_when_angled() {
        let geometry = FrameGeometry::grid_of(SOURCE, framing(0, 100)).unwrap();
        let fitted = fit_crop(&geometry, CropRect::full(108, 67), None).unwrap();
        assert!(geometry.contains_crop(fitted));
        let center = center_of(fitted);
        assert!(
            (center.x - 54.0).abs() <= 1.0 && (center.y - 33.5).abs() <= 1.0,
            "绕中心缩小：{center:?}"
        );
        assert!(fitted.width < 108 && fitted.height < 67);

        // 比例锁在细转下同样落在整数框上
        let locked = fit_crop(
            &geometry,
            CropRect::full(108, 67),
            Some(AspectRatio::SIXTEEN_NINE),
        )
        .unwrap();
        assert_eq!(locked.width % 16, 0);
        assert_eq!(locked.height % 9, 0);
        assert!(geometry.contains_crop(locked));

        // 请求的中心整个在图外：移到图心，仍有解
        let moved = fit_crop(
            &geometry,
            CropRect {
                x: 200,
                y: 200,
                width: 10,
                height: 10,
            },
            None,
        )
        .unwrap();
        let center = center_of(moved);
        assert!(
            (center.x - 54.0).abs() <= 1.0 && (center.y - 33.5).abs() <= 1.0,
            "无解中心向图心移动：{center:?}"
        );
        assert!(geometry.contains_crop(moved));
    }

    #[test]
    fn reframe_from_the_uncropped_frame_survives_a_coarse_ratio() {
        // 未裁全幅做细转：起始框的宽高就是 G 的尺寸（可能是 447:365 这种粗比）。
        // 精确整数锁收缩一档就归零，必须退回"等比缩小 + 向内取整"，不能判无解。
        let source = Extent::new(400, 300);
        let from = Framing {
            quarter_turns: 0,
            angle_tenths: 100,
        };
        let to = Framing {
            quarter_turns: 0,
            angle_tenths: 50,
        };
        let crop = reframe_crop(source, from, None, to, None).expect("未裁全幅细转必须有解");
        let geometry = FrameGeometry::new(source, to, Some(crop)).unwrap();
        assert!(geometry.contains_crop(crop));
        assert!(crop.width > source.width / 2, "框不该被粗比压成一条");
        // 明确的比例锁仍然只认锁：锁不上就拒绝，不悄悄放宽
        let locked = reframe_crop(source, from, None, to, Some(AspectRatio::new(97, 61)));
        assert!(locked.is_none_or(|crop| crop.width % 97 == 0));
    }

    #[test]
    fn reframe_keeps_the_centre_and_the_existing_ratio() {
        let start = framing(0, 0);
        let next = framing(0, 100);
        let crop = reframe_crop(SOURCE, start, None, next, None).unwrap();
        let geometry = FrameGeometry::new(SOURCE, next, Some(crop)).unwrap();
        assert!(geometry.contains_crop(crop));
        // 从整幅开始：保持 2:1，中心留在图心
        assert_eq!(crop.width, crop.height * 2);
        let center = center_of(crop);
        assert!(
            (center.x - 54.0).abs() <= 1.0 && (center.y - 33.5).abs() <= 1.0,
            "中心经 S 映到新 G：{center:?}"
        );
        // 从 10° 到 30°：同一中心与比例继续成立
        let wider = framing(0, 300);
        let next_crop = reframe_crop(SOURCE, next, Some(crop), wider, None).unwrap();
        let geometry = FrameGeometry::new(SOURCE, wider, Some(next_crop)).unwrap();
        assert!(geometry.contains_crop(next_crop));
        assert_eq!(next_crop.width, next_crop.height * 2);
        // 显式 3:2 锁：跨角度仍然是精确的 3:2
        let locked = reframe_crop(SOURCE, start, None, next, Some(AspectRatio::THREE_TWO)).unwrap();
        assert_eq!(locked.width, locked.height / 2 * 3);
        assert_eq!(
            reframe_crop(SOURCE, start, Some(locked), wider, None)
                .unwrap()
                .width
                % 3,
            0
        );
        // 转 90° 后的整幅是 1:2，不按横向 2:1 硬套
        let turned = reframe_crop(SOURCE, framing(1, 0), None, framing(1, 150), None).unwrap();
        assert_eq!(turned.height, turned.width * 2);
    }

    #[test]
    fn rotating_four_times_returns_to_the_same_composition() {
        let start = framing(1, 120);
        let crop = reframe_crop(SOURCE, framing(0, 0), None, start, None).unwrap();
        let mut current = (start, Some(crop));
        let mut grid = FrameGeometry::new(SOURCE, current.0, current.1)
            .unwrap()
            .grid();
        for _ in 0..4 {
            let (next, next_crop) = rotate_composition(SOURCE, current.0, current.1, true).unwrap();
            let next_grid = FrameGeometry::new(SOURCE, next, next_crop).unwrap().grid();
            assert_eq!(
                (next_grid.width, next_grid.height),
                (grid.height, grid.width),
                "转 90° 只交换宽高"
            );
            current = (next, next_crop);
            grid = next_grid;
        }
        assert_eq!(current.0, start);
        assert_eq!(current.1, Some(crop));
        // 逆着转一次也回到同一构图
        let (back, back_crop) = rotate_composition(SOURCE, start, Some(crop), false).unwrap();
        let (again, again_crop) = rotate_composition(SOURCE, back, back_crop, true).unwrap();
        assert_eq!((again, again_crop), (start, Some(crop)));
        // 无裁框时旋转不发明裁框
        let (turned, none) = rotate_composition(SOURCE, framing(0, 0), None, true).unwrap();
        assert_eq!(turned.quarter_turns, 1);
        assert_eq!(none, None);
    }

    // ---- V3-07 构图扩展段 ----

    /// 中性扩展段与无段路径逐步等价：网格、四边形、裁框与全部映射。
    #[test]
    fn v37_neutral_extras_matches_legacy_geometry() {
        for turns in 0..4 {
            for angle in [0, 150, -300] {
                let framing = framing(turns, angle);
                let legacy = FrameGeometry::grid_of(SOURCE, framing).unwrap();
                let neutral =
                    FrameGeometry::grid_of_extras(SOURCE, framing, Some(FrameExtras::default()))
                        .unwrap();
                assert!(neutral.extras().is_none(), "中性段归一为缺段");
                assert_eq!(legacy.grid(), neutral.grid());
                assert_eq!(legacy.quad(), neutral.quad());
                assert_eq!(legacy.composition_id(), neutral.composition_id());
                for point in [
                    Point::new(0.0, 0.0),
                    Point::new(50.0, 25.0),
                    Point::new(99.5, 49.5),
                ] {
                    let a = legacy.grid_to_source(point);
                    let b = neutral.grid_to_source(point);
                    assert!((a.x - b.x).abs() < TOLERANCE && (a.y - b.y).abs() < TOLERANCE);
                }
            }
        }
    }

    /// 扩展段下 G→S→G 往返成立，且与非零细转正交。
    #[test]
    fn v37_extras_round_trip_and_composition_id_changes() {
        let framing = framing(0, 120);
        let legacy = FrameGeometry::grid_of(SOURCE, framing).unwrap();
        let extras = FrameExtras {
            flip_h: true,
            perspective_p_milli: 150,
            aspect_milli: 1200,
            zoom_milli: 1300,
            ..FrameExtras::default()
        };
        let geometry =
            FrameGeometry::grid_of_extras(SOURCE, framing, Some(extras.clone())).unwrap();
        for point in [
            Point::new(20.0, 10.0),
            Point::new(60.0, 30.0),
            Point::new(90.0, 44.0),
        ] {
            let source = geometry.grid_to_source(point);
            let back = geometry.source_to_grid(source);
            assert!(
                (back.x - point.x).abs() < 1e-6 && (back.y - point.y).abs() < 1e-6,
                "往返：{point:?} -> {source:?} -> {back:?}"
            );
        }
        assert_ne!(geometry.composition_id(), legacy.composition_id());
        assert_eq!(geometry.extras(), Some(&extras));
    }

    /// 保留空白允许裁框越出有效画面；裁切空白拒绝越界。
    #[test]
    fn v37_blank_policy_changes_crop_validation() {
        let framing = framing(0, 0);
        let extras = FrameExtras {
            zoom_milli: 700,
            blank: BlankPolicy::KeepBlank,
            ..FrameExtras::default()
        };
        let geometry = FrameGeometry::grid_of_extras(SOURCE, framing, Some(extras)).unwrap();
        // 缩小后有效四边形比 G 小，G 边缘的框落在空白里：保留空白可确认，裁切空白拒绝。
        let edge = CropRect::full(SOURCE.width, SOURCE.height);
        assert!(geometry.contains_crop(edge), "保留空白应允许边缘框");

        let crop_extras = FrameExtras {
            zoom_milli: 700,
            blank: BlankPolicy::CropBlank,
            ..FrameExtras::default()
        };
        let crop_geometry =
            FrameGeometry::grid_of_extras(SOURCE, framing, Some(crop_extras)).unwrap();
        assert!(
            !crop_geometry.contains_crop(edge),
            "裁切空白应拒绝越出有效画面的框"
        );
    }

    /// 透视时足迹先与有效四边形求交；纯空白块无足迹。
    #[test]
    fn v37_footprint_is_empty_for_blank_block_under_perspective() {
        let framing = framing(0, 0);
        let extras = FrameExtras {
            perspective_p_milli: 200,
            zoom_milli: 700,
            ..FrameExtras::default()
        };
        let geometry = FrameGeometry::grid_of_extras(SOURCE, framing, Some(extras)).unwrap();
        // 远离有效四边形的块（缩小后有效区收缩在中心），足迹为空。
        let blank = PixelRegion {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        };
        assert!(geometry.source_footprint(blank).is_none());
        // 中心块有足迹。
        let center = PixelRegion {
            x: 48,
            y: 23,
            width: 4,
            height: 4,
        };
        assert!(geometry.source_footprint(center).is_some());
    }
}
