//! C31 · 执行足迹与工作身份（D1/D2、T02–T04）。
//!
//! 这一层把 C30 的 [`StepContract`](crate::plan::StepContract) 足迹描述接到**规划的
//! 实际消费**上，只做可验证的计算，不改任何像素求值顺序：
//!
//! - [`TileGrid`]：目标网格上的固定锚点块，不随视口起点漂移；100% 用 O 格对齐，
//!   Fit 用整张 Fit 格的采样相位。
//! - [`InputFootprint`]：从目标块反查的源输入区（含逐点、逐级 halo、直角重排、
//!   细转 taps 与未知依赖的保守全域）。
//! - [`WorkKey`]：完整规范依赖判等的执行键；短摘要只作索引，不代替相等校验。
//! - [`stroke_footprint`]：按有序笔画（含擦除）与人物覆盖求真实贡献足迹。
//!
//! 全部函数只依赖配方与目标描述，不读文档、不读平台对象、不分配图像缓冲。
//! 缓冲计量与租约由服务层按设计 D3 负责，本模块不维护另一份预算。

use crate::document::{Framing, GradientEnd};
use crate::geometry::{Extent, FrameGeometry};
use crate::grid::PixelRegion;
use crate::local::BrushStroke;
use crate::plan::{FootprintKind, RenderPlan, RenderTarget, StepContract, digest};

/// 目标块默认网格：与源块同一量级，便于 halo 与 scratch 复用。
pub const DEFAULT_TILE_WIDTH: u32 = 256;
pub const DEFAULT_TILE_HEIGHT: u32 = 256;

/// 合法块尺寸的下界（D3/T09）。
///
/// 预算压力下从默认档逐级缩小，但不小于这一档：过小的块只让邻域 halo 与反投
/// taps 的足迹占比病态，并不减少必要的中间量。块尺寸变化不改变拼接像素——
/// 足迹按每块独立反查，`c31_tile_stitch` 已证明逐块拼接与整图逐位相等。
pub const MIN_TILE_WIDTH: u32 = 32;
pub const MIN_TILE_HEIGHT: u32 = 32;

/// 从大到小的合法块尺寸阶梯，供预算压力下逐级缩小（T09/C31-03 第一档）。
#[must_use]
pub const fn tile_size_ladder() -> [(u32, u32); 4] {
    [
        (DEFAULT_TILE_WIDTH, DEFAULT_TILE_HEIGHT),
        (DEFAULT_TILE_WIDTH / 2, DEFAULT_TILE_HEIGHT / 2),
        (DEFAULT_TILE_WIDTH / 4, DEFAULT_TILE_HEIGHT / 4),
        (MIN_TILE_WIDTH, MIN_TILE_HEIGHT),
    ]
}

/// 一个块的输出缓冲字节上界（`WorkingImage` 每像素 4 个 `f32`）。
///
/// 用于分配前的有界算术与合法块判定；溢出返回 `None`，由调用方转成预算诊断。
#[must_use]
pub fn tile_output_bytes(width: u32, height: u32) -> Option<u64> {
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(16))
}

/// 目标网格上的**固定锚点**块格。
///
/// 块的原点恒为目标网格原点，不随交付窗口起点移动。100% Region 按同一 O 格对齐：
/// 平移窗口只会选中不同的块，不会重算块边界；Fit 使用整张 Fit 格的相位，绝不
/// 以局部裁框重算比例（D2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileGrid {
    /// 块所属的目标网格尺寸。100% 是 O 格，Fit 是 Fit 输出格。
    pub domain: Extent,
    /// 块宽（目标像素）。
    pub tile_width: u32,
    /// 块高（目标像素）。
    pub tile_height: u32,
}

impl TileGrid {
    #[must_use]
    pub const fn new(domain: Extent, tile_width: u32, tile_height: u32) -> Option<Self> {
        if domain.width == 0 || domain.height == 0 || tile_width == 0 || tile_height == 0 {
            return None;
        }
        Some(Self {
            domain,
            tile_width,
            tile_height,
        })
    }

    /// 按默认块尺寸为一个目标网格建格。
    #[must_use]
    pub const fn for_domain(domain: Extent) -> Option<Self> {
        Self::new(domain, DEFAULT_TILE_WIDTH, DEFAULT_TILE_HEIGHT)
    }

    #[must_use]
    pub const fn columns(&self) -> u32 {
        self.domain.width.div_ceil(self.tile_width)
    }

    #[must_use]
    pub const fn rows(&self) -> u32 {
        self.domain.height.div_ceil(self.tile_height)
    }

    /// 固定锚点块核心：第 `col` 列、第 `row` 行，裁到目标网格边界。越界返回 `None`。
    #[must_use]
    pub fn tile(&self, col: u32, row: u32) -> Option<PixelRegion> {
        if col >= self.columns() || row >= self.rows() {
            return None;
        }
        let x = col.saturating_mul(self.tile_width);
        let y = row.saturating_mul(self.tile_height);
        if x >= self.domain.width || y >= self.domain.height {
            return None;
        }
        Some(PixelRegion {
            x,
            y,
            width: self.tile_width.min(self.domain.width - x),
            height: self.tile_height.min(self.domain.height - y),
        })
    }

    /// 与交付窗口相交的全部块（行优先）。窗口被裁到目标网格；只查询相交块，
    /// 不为后续复用而计算完整图（D1）。
    #[must_use]
    pub fn covering(&self, window: PixelRegion) -> Vec<PixelRegion> {
        self.covering_iter(window).collect()
    }

    /// 不分配描述表地遍历相交块；工作集规划与执行使用同一遍历。
    pub fn covering_iter(&self, window: PixelRegion) -> impl Iterator<Item = PixelRegion> + '_ {
        clipped_window(window, self.domain)
            .into_iter()
            .flat_map(move |(x0, y0, x1, y1)| {
                let columns = x0 / self.tile_width..=(x1 - 1) / self.tile_width;
                (y0 / self.tile_height..=(y1 - 1) / self.tile_height)
                    .flat_map(move |row| columns.clone().filter_map(move |col| self.tile(col, row)))
            })
    }
}

/// 半开窗口裁到目标网格，返回 `(x0, y0, x1, y1)`；空窗口返回 `None`。
fn clipped_window(window: PixelRegion, domain: Extent) -> Option<(u32, u32, u32, u32)> {
    let x0 = window.x.min(domain.width);
    let y0 = window.y.min(domain.height);
    let x1 = window.x.saturating_add(window.width).min(domain.width);
    let y1 = window.y.saturating_add(window.height).min(domain.height);
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some((x0, y0, x1, y1))
}

/// 从目标块反查得到的源输入足迹。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputFootprint {
    /// 目标块（目标网格坐标，固定锚点）。
    pub tile: PixelRegion,
    /// 实际需要读取的源 S 区（含 halo／taps，已裁到源边）。
    pub source: PixelRegion,
    /// 扩张来源；决定缓存键是否必须区分采样格。
    pub kind: FootprintKind,
    /// 是否存在无法证明局部的依赖而保守扩大到全域。
    pub conservative: bool,
}

impl InputFootprint {
    /// 未知依赖触发的保守全域足迹：不裁小，但仍逐块交付，像素与整图参考一致。
    #[must_use]
    pub fn global(tile: PixelRegion, source: Extent) -> Self {
        Self {
            tile,
            source: PixelRegion {
                x: 0,
                y: 0,
                width: source.width,
                height: source.height,
            },
            kind: FootprintKind::Global,
            conservative: true,
        }
    }
}

/// 一个目标块相对于完整目标的比例与相位描述。
///
/// 完整块只为后续复用而计算，缓存键必须带它，避免同输出尺寸但不同采样格误命中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingGrid {
    /// 目标类型标签（`full` / `region` / `fit` / `scaled`）。
    pub kind: &'static str,
    /// Fit / Scaled 的完整输出格；其余目标为 `None`。
    pub fit_extent: Option<Extent>,
}

impl SamplingGrid {
    #[must_use]
    pub const fn of(target: &RenderTarget, fit_extent: Extent) -> Self {
        match target {
            RenderTarget::Full => Self {
                kind: "full",
                fit_extent: None,
            },
            RenderTarget::Region(_) => Self {
                kind: "region",
                fit_extent: None,
            },
            RenderTarget::Scaled { .. } | RenderTarget::Fit { .. } => Self {
                kind: if matches!(target, RenderTarget::Scaled { .. }) {
                    "scaled"
                } else {
                    "fit"
                },
                fit_extent: Some(fit_extent),
            },
        }
    }

    /// 稳定、可核对的规范串：供完整依赖工作键使用。
    #[must_use]
    pub fn canonical(&self) -> String {
        match self.fit_extent {
            // V3-03/2.1：Scaled 与 Fit 输出尺寸可能相同但取样区域不同，缓存键必须区分。
            Some(e) if self.kind == "scaled" => format!("scaled:{}x{}", e.width, e.height),
            Some(e) => format!("fit:{}x{}", e.width, e.height),
            None => self.kind.to_string(),
        }
    }
}

/// 从计划与源尺寸派生目标网格。
///
/// - `Full` / `Region`：域是成片 O 格（构图换宽高时随之变化）。
/// - `Fit`：域是**整张** Fit 输出格，不是交付裁框。
///
/// # Errors
///
/// 构图几何非法（裁框越界、细转参数越界）。
pub fn tile_grid_for(
    plan: &RenderPlan,
    source: Extent,
    tile_width: u32,
    tile_height: u32,
) -> Result<TileGrid, crate::DocumentError> {
    let domain = match plan.target {
        RenderTarget::Full | RenderTarget::Region(_) => plan.output_extent(source)?,
        RenderTarget::Scaled { width, height, .. } | RenderTarget::Fit { width, height } => {
            Extent::new(width, height)
        }
    };
    TileGrid::new(domain, tile_width, tile_height).ok_or(crate::DocumentError::LocalGeometry)
}

/// 从目标块反查源输入足迹（D2）。
///
/// - 直角构图：O 块 → G → S 用整数重排，足迹即源像素盒。
/// - 细转：用 [`FrameGeometry::source_footprint`] 覆盖双线性所有 taps，块切口不做源边。
/// - 有限邻域：按活跃半径之和逐级外扩（这里取上界，逐级语义由执行侧保留）。
/// - `conservative=true`（如修补供体或其他无法证明局部的依赖）：扩大到全域。
///
/// # Errors
///
/// 算术溢出，或几何非法。
pub fn input_footprint_for(
    plan: &RenderPlan,
    source: Extent,
    tile: PixelRegion,
    conservative: bool,
) -> Result<InputFootprint, crate::DocumentError> {
    if conservative
        || (plan.recipe().has_effective_warp()
            && (!plan.repair_spots().is_empty()
                || plan
                    .recipe()
                    .skin()
                    .is_some_and(|skin| skin.spots().iter().any(|spot| spot.donor.is_some()))))
    {
        return Ok(InputFootprint::global(tile, source));
    }
    let geometry = plan.geometry(source)?;
    // C15：柔肤在 S 域按 SKIN_HALO 读前序块；它不属于 C08 的逐级邻域半径，
    // 但执行侧（`process_core`）会实际读这个环带。足迹必须报告真实读集上界，
    // 否则块键会漏掉落在环带内的局部笔画、并在同一区域读到过期缓存。
    let halo = plan
        .neighborhood_radii()
        .iter()
        .copied()
        .sum::<u32>()
        .saturating_add(if plan.recipe().skin().is_some() {
            crate::SKIN_HALO
        } else {
            0
        });
    let in_grid = tile_in_grid(plan, source, &geometry, tile)?;
    let w = reprojection_window(&geometry, in_grid).unwrap_or_else(|| whole(source));
    let footprint = crate::DeformField::new(plan.recipe().warp(), plan.recipe().refine())
        .map_or_else(|_| whole(source), |field| field.source_region(w, source));
    // 带前序块时核心先按固定 S 块栅格对齐，再为其读取 halo。
    let aligned = if plan.recipe().has_effective_warp()
        && (plan.neighborhood_ops().is_some() || plan.recipe().skin().is_some())
    {
        let (bw, bh) = (
            crate::neighborhood::BLOCK_WIDTH,
            crate::neighborhood::BLOCK_HEIGHT,
        );
        let x = footprint.x / bw * bw;
        let y = footprint.y / bh * bh;
        let x1 = (footprint.x + footprint.width)
            .div_ceil(bw)
            .saturating_mul(bw)
            .min(source.width);
        let y1 = (footprint.y + footprint.height)
            .div_ceil(bh)
            .saturating_mul(bh)
            .min(source.height);
        PixelRegion {
            x,
            y,
            width: x1 - x,
            height: y1 - y,
        }
    } else {
        footprint
    };
    let padded = pad(aligned, halo, source);
    let kind = if halo > 0 || footprint != w {
        FootprintKind::FiniteNeighborhood
    } else if !geometry.framing().is_neutral() || geometry.extras().is_some() {
        // V3-07：构图扩展段（翻转/透视/缩放/位移）同样需要反投足迹，
        // 不能按逐像素 1:1 分类，否则块缓存会漏掉变换后的源读取范围。
        FootprintKind::Reprojection
    } else {
        FootprintKind::PerPixel
    };
    Ok(InputFootprint {
        tile,
        source: padded,
        kind,
        conservative: false,
    })
}

fn tile_in_grid(
    plan: &RenderPlan,
    source: Extent,
    geometry: &FrameGeometry,
    tile: PixelRegion,
) -> Result<PixelRegion, crate::DocumentError> {
    let output = match plan.target {
        RenderTarget::Region(_) | RenderTarget::Full => tile,
        // Scaled 与 Fit 同为缩放取样：块映射同走 fit_region_to_output（实际块缓存
        // 在服务侧对 Scaled 关闭，此臂仅为穷尽匹配保持一致语义）。
        RenderTarget::Scaled { .. } | RenderTarget::Fit { .. } => {
            fit_region_to_output(tile, plan.output_extent(source)?, geometry.output())
        }
    };
    Ok(geometry.output_region_to_grid(output))
}

/// G 到离散 W taps：直角保持整像素，细转留出双线性足迹。
pub(crate) fn reprojection_window(
    geometry: &FrameGeometry,
    in_grid: PixelRegion,
) -> Option<PixelRegion> {
    if geometry.framing().angle_tenths == 0 {
        exact_source_footprint(geometry, in_grid)
    } else {
        geometry.source_footprint(in_grid)
    }
}

/// Fit 格上的块映回 O 格：用块边界像素中心在**完整 Fit 格**上的比例反查，
/// 取整向外扩张以覆盖 taps；裁到 O 边界。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Fit 反查坐标先夹到 [0, out_n] 再取整，恒落在 u32 范围"
)]
fn fit_region_to_output(region: PixelRegion, fit: Extent, output: Extent) -> PixelRegion {
    if fit.width == 0 || fit.height == 0 {
        return PixelRegion {
            x: 0,
            y: 0,
            width: output.width,
            height: output.height,
        };
    }
    let map = |p: u32, fit_n: u32, out_n: u32| -> u32 {
        let v = (f64::from(p) * f64::from(out_n) / f64::from(fit_n)).floor();
        v.max(0.0) as u32
    };
    let map_hi = |p: u32, fit_n: u32, out_n: u32| -> u32 {
        let v = (f64::from(p) * f64::from(out_n) / f64::from(fit_n)).ceil();
        (v as u32).min(out_n)
    };
    let x0 = map(region.x, fit.width, output.width).min(output.width);
    let y0 = map(region.y, fit.height, output.height).min(output.height);
    let x1 = map_hi(
        region.x.saturating_add(region.width),
        fit.width,
        output.width,
    )
    .max(x0);
    let y1 = map_hi(
        region.y.saturating_add(region.height),
        fit.height,
        output.height,
    )
    .max(y0);
    PixelRegion {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// 直角构图的精确源足迹：G 上的整数区域四角反查到 S，向外取整到像素边界。
///
/// 与 [`FrameGeometry::source_footprint`] 不同，这里**不加 ±1 余量**——直角纯整数
/// 重排不需要双线性 taps；多余的一像素会让 100% 块足迹越界，破坏"不求值块外源像素"
/// 的可证伪判据（D2、C31-R12）。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "直角反查四角先夹到源边界再取整，恒落在 u32 范围"
)]
fn exact_source_footprint(geometry: &FrameGeometry, region: PixelRegion) -> Option<PixelRegion> {
    if region.width == 0 || region.height == 0 {
        return None;
    }
    let corners = [
        (f64::from(region.x), f64::from(region.y)),
        (f64::from(region.x + region.width), f64::from(region.y)),
        (
            f64::from(region.x + region.width),
            f64::from(region.y + region.height),
        ),
        (f64::from(region.x), f64::from(region.y + region.height)),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        let source = geometry.grid_to_source(crate::geometry::Point::new(x, y));
        min_x = min_x.min(source.x);
        min_y = min_y.min(source.y);
        max_x = max_x.max(source.x);
        max_y = max_y.max(source.y);
    }
    let src = geometry.source();
    let left = min_x.floor().max(0.0);
    let top = min_y.floor().max(0.0);
    let right = max_x.ceil().min(f64::from(src.width));
    let bottom = max_y.ceil().min(f64::from(src.height));
    if right <= left || bottom <= top {
        return None;
    }
    Some(PixelRegion {
        x: left as u32,
        y: top as u32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

const fn whole(source: Extent) -> PixelRegion {
    PixelRegion {
        x: 0,
        y: 0,
        width: source.width,
        height: source.height,
    }
}

/// 把源区向外扩 `halo` 并裁到源边界。与 neighborhood 的 `padded_region` 同口径，
/// 但独立成私有函数，避免本模块依赖执行侧常量。
fn pad(region: PixelRegion, halo: u32, source: Extent) -> PixelRegion {
    let x0 = region.x.saturating_sub(halo);
    let y0 = region.y.saturating_sub(halo);
    let x1 = region
        .x
        .saturating_add(region.width)
        .saturating_add(halo)
        .min(source.width);
    let y1 = region
        .y
        .saturating_add(region.height)
        .saturating_add(halo)
        .min(source.height);
    PixelRegion {
        x: x0,
        y: y0,
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    }
}

/// 完整规范依赖判等的执行键。
///
/// 摘要 `index` 只作哈希索引，**判等与哈希都不包含它**：命中必须比较完整依赖，
/// 不让单个 FNV 短键、块 ID 或修订号代替等价校验（D1、C31-R06）。
#[derive(Debug, Clone)]
pub struct WorkKey {
    /// 复用点标签：`develop` / `prefix` / `target`。
    pub kind: &'static str,
    /// 完整规范依赖，按上游到下游顺序；判等逐项比较。
    pub dependencies: Vec<String>,
    /// 短摘要，仅用于分桶索引。
    index: String,
}

impl WorkKey {
    #[must_use]
    pub fn new(kind: &'static str, dependencies: Vec<String>) -> Self {
        let index = digest(&dependencies);
        Self {
            kind,
            dependencies,
            index,
        }
    }

    #[must_use]
    pub fn index(&self) -> &str {
        &self.index
    }

    /// 参与判等的完整依赖（不含摘要）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = Vec::with_capacity(self.dependencies.len() + 1);
        parts.push(self.kind.to_string());
        parts.extend(self.dependencies.iter().cloned());
        parts
    }
}

impl PartialEq for WorkKey {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.dependencies == other.dependencies
    }
}

impl Eq for WorkKey {}

impl std::hash::Hash for WorkKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.dependencies.hash(state);
    }
}

/// 由生效步骤前缀派生 LUT 前块的工作键依赖。
///
/// 只包含 `LocalLut` **之前**的有序生效步骤（含显影完整规范依赖），因此在同前缀内
/// 改 LUT 强度、后续混色或局部笔画都不改变它；改显影或前缀内任一算子则改变。
#[must_use]
pub fn prefix_dependencies(
    develop_canonical: &[String],
    contracts: &[StepContract],
) -> Vec<String> {
    let mut deps = develop_canonical.to_vec();
    for contract in contracts {
        if contract.stage == "working.geometric_warp" {
            continue;
        }
        if contract.stage == "working.local_lut" || contract.stage == "compose.framing" {
            break;
        }
        deps.push(contract.canonical());
    }
    deps
}

/// 由上游块身份、下游有效依赖、局部贡献与采样格派生准确目标块的工作键依赖。
#[must_use]
pub fn target_dependencies(
    plan: &RenderPlan,
    source: Extent,
    grid: &SamplingGrid,
    tile: PixelRegion,
    upstream: &WorkKey,
    tile_signature: &str,
    local_signature: &str,
) -> Vec<String> {
    // 全局部分用"不含局部笔画"的配方规范身份，而不是整个 plan_id：
    // plan_id 含全部选区，改一笔会让所有块失效，违反 C31-01"只失效受影响块"。
    let mut deps = plan.recipe().canonical_no_local().to_vec();
    deps.push(grid.canonical());
    // 构图相位与块边界独立进键：不同采样格即便输出尺寸相同也不误命中（D1）。
    deps.push(format!("geom:{tile_signature}"));
    deps.push(format!(
        "tile:{}:{}:{}:{}",
        tile.x, tile.y, tile.width, tile.height
    ));
    // C33 T08（D1）：散景执行策略进执行缓存键，不进配方/imaging_id。CPU 输出不得冒充
    // Metal 命中（反之亦然）；仅当本 plan 有生效散景时追加，避免无关块键变化。
    if plan.has_lens() {
        let backend = crate::lens_kernel_identity().unwrap_or_else(|| "cpu".to_string());
        deps.push(format!("lens-exec:{backend}"));
    }
    // 上游用完整规范依赖，不用短摘要代替等价校验（D1、C31-R06）。
    deps.extend(upstream.dependencies.iter().cloned());
    // 与该块相交的局部笔画（含擦除、人物绑定）独立进键：修边增删／撤销只失效相交块。
    deps.push(format!("local:{local_signature}"));
    let read = input_footprint_for(plan, source, tile, false)
        .map_or_else(|_| whole(source), |footprint| footprint.source);
    let auto = auto_region_signature(plan, read, source);
    if !auto.is_empty() {
        deps.push(format!("auto:{auto}"));
    }
    if let Some(binding) = plan.recipe().makeup() {
        // 美妆键按本块真实 S 读集追加，不进全局 canonical_no_local：只失效读到
        // 生效覆盖的块，强度归零或覆盖移除后旧贡献也从键中消失。
        if let Ok(footprint) = input_footprint_for(plan, source, tile, false) {
            binding.extend_key_for_region(&mut deps, footprint.source);
        } else {
            binding.extend_key_for_region(&mut deps, whole(source));
        }
    }
    if let Some(binding) = plan.recipe().warp() {
        if let Ok(geometry) = plan.geometry(source)
            && let Ok(in_grid) = tile_in_grid(plan, source, &geometry, tile)
            && let Some(w) = reprojection_window(&geometry, in_grid)
        {
            crate::warp::WarpRead::new(binding.object(), w).extend_key(&mut deps);
        } else {
            // 无法证明局部才用整绑定；接纳和执行仍分别复核真实几何。
            crate::warp::extend_warp_canonical(&mut deps, binding);
        }
    }
    deps
}

/// 有序笔画（含擦除）在源区的真实贡献足迹签名。
///
/// 按笔画顺序保留有效笔画；增删、缩短、移动或撤销都改变签名，不能只标新增笔迹。
/// 提示：这里生成的是**保守 S 区足迹**，不是精确蒙版；不能证明不相交的笔画都保留。
#[must_use]
pub fn stroke_footprint(strokes: &[BrushStroke], source: Extent, person_active: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (index, stroke) in strokes.iter().enumerate() {
        if !stroke_effective(stroke, source) {
            continue;
        }
        let boxed = stroke_bbox(stroke, source);
        parts.push(format!(
            "{}:{}:{}:{}:{}:{}",
            index,
            if stroke.erase { "e" } else { "a" },
            boxed.x,
            boxed.y,
            boxed.width,
            boxed.height
        ));
    }
    if person_active {
        // 人物覆盖按已核验结果与映射绑定；足迹本身按全域处理，映射变更由上层键区分。
        parts.push("person:full".to_string());
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("|")
    }
}

/// 从计划的全部局部选区派生笔画足迹签名。
///
/// 按选区顺序、再按笔画顺序拼接；Brush 与 Person 的确认蒙版手修笔画都参与，
/// 增删／擦除／撤销／换对象绑定都改变签名，不留旧边（D1、T04）。
#[must_use]
pub fn plan_stroke_signature(plan: &RenderPlan, source: Extent) -> String {
    use crate::local::RegionGeometry;
    let mut parts: Vec<String> = Vec::new();
    let mut person_active = false;
    for region in plan.local_regions() {
        match &region.geometry {
            RegionGeometry::Brush { strokes } => {
                parts.push(stroke_footprint(strokes, source, false));
            }
            RegionGeometry::Person { object_id, strokes } => {
                person_active = true;
                parts.push(format!(
                    "person:{object_id}:{}",
                    stroke_footprint(strokes, source, false)
                ));
            }
            RegionGeometry::Auto {
                auto_kind,
                object_id,
                inverted,
                strokes,
            } => {
                let signature = strokes
                    .iter()
                    .map(|entry| {
                        format!(
                            "s{}:{}",
                            u8::from(entry.inverted),
                            stroke_footprint(std::slice::from_ref(&entry.stroke), source, false)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                parts.push(format!(
                    "auto:{}:{object_id}:inv={}:{signature}",
                    auto_kind.as_str(),
                    u8::from(*inverted)
                ));
            }
            RegionGeometry::Linear { .. } | RegionGeometry::Radial { .. } => {
                // 渐变几何按选区身份参与；其参数变化由配方身份在上游键区分。
                parts.push(format!("gradient:{}", region.id));
            }
        }
    }
    if person_active {
        parts.push("person:binding".to_string());
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("|")
    }
}

/// 只保留与给定源足迹相交的局部贡献签名（C31-01：只失效受影响块）。
///
/// 笔画按 bbox 与足迹是否相交筛选；人物覆盖与渐变选区按各自源区判断。
/// 不相交的笔画不进该块键，因此改一笔不会击穿无关块。
#[must_use]
pub fn region_local_signature(
    plan: &RenderPlan,
    tile_source: PixelRegion,
    source: Extent,
) -> String {
    use crate::local::RegionGeometry;
    let mut parts: Vec<String> = Vec::new();
    for region in plan.local_regions() {
        if !region.enabled || !region.is_effective() {
            continue;
        }
        match &region.geometry {
            RegionGeometry::Brush { strokes } => {
                let intersecting: Vec<BrushStroke> = strokes
                    .iter()
                    .filter(|s| {
                        stroke_effective(s, source)
                            && intersects(stroke_bbox(s, source), tile_source)
                    })
                    .cloned()
                    .collect();
                if !intersecting.is_empty() {
                    parts.push(stroke_footprint(&intersecting, source, false));
                }
            }
            RegionGeometry::Person { object_id, strokes } => {
                // 人物覆盖足迹按全域处理，视为与任意块相交；手修笔画按相交筛选。
                let intersecting: Vec<BrushStroke> = strokes
                    .iter()
                    .filter(|s| {
                        stroke_effective(s, source)
                            && intersects(stroke_bbox(s, source), tile_source)
                    })
                    .cloned()
                    .collect();
                parts.push(format!(
                    "person:{object_id}:{}",
                    stroke_footprint(&intersecting, source, false)
                ));
            }
            // 自动区的类型化贡献由 auto_region_signature 按真实读集统一追加。
            RegionGeometry::Auto { .. } => {}
            RegionGeometry::Linear { start, end } => {
                let boxed = line_bbox(*start, *end, source);
                if intersects(boxed, tile_source) {
                    parts.push(format!("gradient:{}:{}", region.id, region_params(region)));
                }
            }
            RegionGeometry::Radial {
                center,
                radius_x,
                radius_y,
                ..
            } => {
                let boxed = radial_bbox(*center, *radius_x, *radius_y, source);
                if intersects(boxed, tile_source) {
                    parts.push(format!("radial:{}:{}", region.id, region_params(region)));
                }
            }
        }
    }
    let auto = auto_region_signature(plan, tile_source, source);
    if !auto.is_empty() {
        parts.push(auto);
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join("|")
    }
}

/// C18：按本块真实 S 读集派生主体／天空贡献签名。
///
/// 反选的补集覆盖整个有效 S，因此必须整区参与；未反选时只用覆盖矩形与
/// 相交笔迹。形变间接回读由 `input_footprint_for` 先闭合到离散 W taps。
#[must_use]
pub fn auto_region_signature(
    plan: &RenderPlan,
    tile_source: PixelRegion,
    source: Extent,
) -> String {
    use crate::local::RegionGeometry;
    let read = tile_source;
    let mut parts = Vec::new();
    for region in plan.local_regions() {
        if !region.enabled || !region.is_effective() {
            continue;
        }
        let RegionGeometry::Auto {
            auto_kind,
            object_id,
            inverted,
            strokes,
        } = &region.geometry
        else {
            continue;
        };
        let binding = plan
            .recipe()
            .auto_masks()
            .iter()
            .find(|binding| binding.kind() == *auto_kind && binding.object_id() == *object_id);
        let Some(binding) = binding else { continue };
        let coverage_hit = binding.coverage().rect().x0 < read.x.saturating_add(read.width)
            && read.x < binding.coverage().rect().x1
            && binding.coverage().rect().y0 < read.y.saturating_add(read.height)
            && read.y < binding.coverage().rect().y1;
        let contributing: Vec<&crate::local::AutoStroke> = strokes
            .iter()
            .filter(|entry| {
                stroke_effective(&entry.stroke, source)
                    && intersects(stroke_bbox(&entry.stroke, source), read)
            })
            .collect();
        if !*inverted && !coverage_hit && contributing.is_empty() {
            continue;
        }
        let mut body = vec![
            auto_kind.as_str().to_string(),
            object_id.clone(),
            format!("inv={}", u8::from(*inverted)),
            format!("params={}", region_params(region)),
        ];
        if *inverted || coverage_hit {
            body.push(format!("content={}", binding.reference().content_id));
            body.push(format!("provider={}", binding.reference().provider_version));
        }
        for stroke in contributing {
            body.push(format!(
                "s{}:{}:{}:{}:{}={}",
                u8::from(stroke.inverted),
                u8::from(stroke.stroke.erase),
                stroke_bbox(&stroke.stroke, source).x,
                stroke_bbox(&stroke.stroke, source).y,
                stroke_bbox(&stroke.stroke, source).width,
                stroke_bbox(&stroke.stroke, source).height,
            ));
        }
        parts.push(format!("auto:{}", body.join("|")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        parts.join("||")
    }
}

fn region_params(region: &crate::local::LocalRegion) -> String {
    crate::local::LOCAL_ADJUSTMENT_KEYS
        .iter()
        .map(|key| format!("{}={}", key, region.param(key)))
        .collect::<Vec<_>>()
        .join(",")
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "包围盒先夹到源边界再取整"
)]
fn intersects(a: PixelRegion, b: PixelRegion) -> bool {
    a.x < b.x.saturating_add(b.width)
        && b.x < a.x.saturating_add(a.width)
        && a.y < b.y.saturating_add(b.height)
        && b.y < a.y.saturating_add(a.height)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "包围盒先夹到源边界再取整；源尺寸远小于 2^24，u32→f32 精确"
)]
#[allow(clippy::cast_precision_loss)]
fn line_bbox(a: GradientEnd, b: GradientEnd, source: Extent) -> PixelRegion {
    let x0 = a.x.min(b.x).max(0.0);
    let y0 = a.y.min(b.y).max(0.0);
    let x1 = a.x.max(b.x).min(source.width as f32);
    let y1 = a.y.max(b.y).min(source.height as f32);
    if x1 <= x0 || y1 <= y0 {
        return PixelRegion {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    PixelRegion {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "包围盒先夹到源边界再取整"
)]
fn radial_bbox(center: GradientEnd, rx: f32, ry: f32, source: Extent) -> PixelRegion {
    let x0 = (f64::from(center.x) - f64::from(rx)).max(0.0);
    let y0 = (f64::from(center.y) - f64::from(ry)).max(0.0);
    let x1 = (f64::from(center.x) + f64::from(rx)).min(f64::from(source.width));
    let y1 = (f64::from(center.y) + f64::from(ry)).min(f64::from(source.height));
    if x1 <= x0 || y1 <= y0 {
        return PixelRegion {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    PixelRegion {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

fn stroke_effective(stroke: &BrushStroke, source: Extent) -> bool {
    if stroke.radius <= 0.0 || !stroke.radius.is_finite() || stroke.paths.is_empty() {
        return false;
    }
    stroke_bbox(stroke, source).width > 0 && stroke_bbox(stroke, source).height > 0
}

/// 笔画的源区包围盒：所有子路径点按半径向外扩，裁到源边界。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "笔画包围盒先夹到源边界再取整，恒落在 u32 范围"
)]
fn stroke_bbox(stroke: &BrushStroke, source: Extent) -> PixelRegion {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut push = |p: &GradientEnd| {
        let x = f64::from(p.x);
        let y = f64::from(p.y);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for path in &stroke.paths {
        for point in path {
            push(point);
        }
    }
    if !min_x.is_finite() {
        return PixelRegion {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let radius = f64::from(stroke.radius);
    let x0 = (min_x - radius).max(0.0);
    let y0 = (min_y - radius).max(0.0);
    let x1 = (max_x + radius).min(f64::from(source.width));
    let y1 = (max_y + radius).min(f64::from(source.height));
    if x1 <= x0 || y1 <= y0 {
        return PixelRegion {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    PixelRegion {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

/// 目标块的规范签名：尺寸、块边界与构图相位一并进键，
/// 确保不同采样格即便输出尺寸相同也不误命中（D1）。
#[must_use]
pub fn tile_signature(grid: &SamplingGrid, tile: PixelRegion, framing: Framing) -> String {
    format!(
        "{}|q{}|a{}|{}:{}:{}:{}",
        grid.canonical(),
        framing.quarter_turns,
        framing.angle_tenths,
        tile.x,
        tile.y,
        tile.width,
        tile.height
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]

    use super::*;

    #[test]
    fn tile_grid_uses_fixed_anchor_not_window_origin() {
        let grid = TileGrid::new(Extent::new(10, 10), 4, 4).unwrap();
        // 平移窗口只改变选中哪些块，块边界恒定。
        let left = grid.covering(PixelRegion {
            x: 0,
            y: 0,
            width: 3,
            height: 3,
        });
        let right = grid.covering(PixelRegion {
            x: 4,
            y: 0,
            width: 3,
            height: 3,
        });
        assert_eq!(left.len(), 1);
        assert_eq!(right.len(), 1);
        assert_eq!(left[0].x, 0);
        assert_eq!(right[0].x, 4);
        assert_eq!(left[0].width, 4);
        // 跨块边界窗口取两列，仍是同一组固定锚点块。
        let spanning = grid.covering(PixelRegion {
            x: 2,
            y: 0,
            width: 4,
            height: 2,
        });
        assert_eq!(spanning.len(), 2);
        assert_eq!(spanning[0].x, 0);
        assert_eq!(spanning[1].x, 4);
    }

    #[test]
    fn clipped_window_is_half_open_and_empty_safe() {
        let domain = Extent::new(8, 8);
        assert!(
            clipped_window(
                PixelRegion {
                    x: 6,
                    y: 6,
                    width: 9,
                    height: 9
                },
                domain
            )
            .is_some()
        );
        assert!(
            clipped_window(
                PixelRegion {
                    x: 8,
                    y: 0,
                    width: 4,
                    height: 4
                },
                domain
            )
            .is_none()
        );
    }

    #[test]
    fn work_key_equality_uses_full_dependencies_not_digest() {
        let a = WorkKey::new("target", vec!["d1".into(), "d2".into()]);
        let b = WorkKey::new("target", vec!["d1".into(), "d2".into()]);
        let c = WorkKey::new("target", vec!["d1".into(), "d3".into()]);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.index(), b.index());
        // 摘要相同不是相等的理由；判等只看完整依赖。
        let mut set = std::collections::HashSet::new();
        set.insert(a);
        assert!(set.contains(&b));
        assert!(!set.contains(&c));
    }

    #[test]
    fn prefix_dependencies_stop_at_lut_so_strength_does_not_bite_upstream() {
        let contracts = vec![
            StepContract {
                stage: "working.contrast",
                version: 1,
                domain: "d",
                source_branch: "both",
                dependency: "none",
                footprint: FootprintKind::PerPixel,
                uses_temp: false,
                cancel_boundary: "block",
            },
            StepContract {
                stage: "working.local_lut",
                version: 1,
                domain: "d",
                source_branch: "both",
                dependency: "local_lut.cube",
                footprint: FootprintKind::PerPixel,
                uses_temp: false,
                cancel_boundary: "block",
            },
            StepContract {
                stage: "working.color_mix",
                version: 1,
                domain: "d",
                source_branch: "both",
                dependency: "none",
                footprint: FootprintKind::PerPixel,
                uses_temp: false,
                cancel_boundary: "block",
            },
        ];
        let deps = prefix_dependencies(&["develop:wb=1".into()], &contracts);
        assert_eq!(deps.len(), 2);
        assert_eq!(deps[0], "develop:wb=1");
        assert!(deps[1].contains("working.contrast"));
        assert!(!deps.iter().any(|d| d.contains("local_lut")));
        assert!(!deps.iter().any(|d| d.contains("color_mix")));
    }

    #[test]
    fn stroke_footprint_changes_on_edit_erase_and_removal() {
        let source = Extent::new(100, 100);
        let stroke = BrushStroke {
            erase: false,
            radius: 4.0,
            feather: 0.5,
            paths: vec![vec![GradientEnd { x: 50.0, y: 50.0 }]],
        };
        let base = stroke_footprint(std::slice::from_ref(&stroke), source, false);
        // 移动改变签名。
        let mut moved = stroke.clone();
        moved.paths[0][0].x = 60.0;
        assert_ne!(base, stroke_footprint(&[moved.clone()], source, false));
        // 半径缩短改变签名。
        let mut shorter = stroke.clone();
        shorter.radius = 2.0;
        assert_ne!(base, stroke_footprint(&[shorter], source, false));
        // 擦除属性改变签名。
        let mut erased = stroke.clone();
        erased.erase = true;
        assert_ne!(base, stroke_footprint(&[erased], source, false));
        // 移除后为空。
        assert_eq!(stroke_footprint(&[], source, false), "none");
        // 人物覆盖叠加改变签名。
        assert_ne!(base, stroke_footprint(&[moved], source, true));
    }

    #[test]
    fn stroke_footprint_keeps_order_and_ignores_offscreen() {
        let source = Extent::new(100, 100);
        let offscreen = BrushStroke {
            erase: false,
            radius: 1.0,
            feather: 0.0,
            paths: vec![vec![GradientEnd { x: 500.0, y: 500.0 }]],
        };
        assert_eq!(stroke_footprint(&[offscreen], source, false), "none");
        let a = BrushStroke {
            erase: false,
            radius: 3.0,
            feather: 0.0,
            paths: vec![vec![GradientEnd { x: 20.0, y: 20.0 }]],
        };
        let b = BrushStroke {
            erase: true,
            radius: 3.0,
            feather: 0.0,
            paths: vec![vec![GradientEnd { x: 40.0, y: 40.0 }]],
        };
        let ab = stroke_footprint(&[a.clone(), b.clone()], source, false);
        let ba = stroke_footprint(&[b, a], source, false);
        // 作用顺序是成像语义：重排不能悄悄等同。
        assert_ne!(ab, ba);
    }

    #[test]
    fn global_footprint_is_whole_source_and_conservative() {
        let tile = PixelRegion {
            x: 2,
            y: 2,
            width: 4,
            height: 4,
        };
        let fp = InputFootprint::global(tile, Extent::new(20, 10));
        assert_eq!(fp.source.width, 20);
        assert_eq!(fp.source.height, 10);
        assert!(fp.conservative);
        assert_eq!(fp.kind, FootprintKind::Global);
    }

    #[test]
    fn sampling_grid_distinguishes_fit_extent() {
        let full = SamplingGrid::of(&RenderTarget::Full, Extent::new(8, 8));
        let fit8 = SamplingGrid::of(
            &RenderTarget::Fit {
                width: 8,
                height: 8,
            },
            Extent::new(8, 8),
        );
        let fit4 = SamplingGrid::of(
            &RenderTarget::Fit {
                width: 4,
                height: 4,
            },
            Extent::new(4, 4),
        );
        assert_ne!(full.canonical(), fit8.canonical());
        assert_ne!(fit8.canonical(), fit4.canonical());
    }
}

// ---- C31-01 局部失效粒度测试 ----

#[cfg(test)]
mod region_invalidation_tests {
    #![allow(
        clippy::unwrap_used,
        clippy::cast_precision_loss,
        clippy::default_trait_access
    )]

    use super::*;
    use crate::local::{BrushStroke, LocalRegion};

    fn brush_region(id: u32, x: f32, y: f32) -> LocalRegion {
        LocalRegion {
            id,
            enabled: true,
            geometry: crate::local::RegionGeometry::Brush {
                strokes: vec![BrushStroke {
                    erase: false,
                    radius: 4.0,
                    feather: 0.0,
                    paths: vec![vec![GradientEnd { x, y }]],
                }],
            },
            params: {
                let mut p = crate::param::ParamSet::new();
                p.insert(
                    &crate::param::ParamKey::new(crate::param::Domain::Tone, "highlights"),
                    crate::param::ParamValue::F32(0.3),
                    crate::param::SourceKind::Ordinary,
                )
                .unwrap();
                p
            },
        }
    }

    #[test]
    fn only_intersecting_block_signature_changes_on_brush_edit() {
        use crate::param::SourceKind;
        use crate::plan::{
            ImageRecipe, ImageVersions, ImagingSnapshot, RenderPlan, RenderTarget, SourceIdentity,
        };
        let source = Extent::new(64, 64);
        let mut snap = ImagingSnapshot {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            source: SourceIdentity::new("c".repeat(64)),
            source_kind: SourceKind::Ordinary,
            params: Default::default(),
            crop: None,
            local_regions: vec![brush_region(1, 10.0, 10.0)],
            repair_spots: Vec::new(),
            framing: Framing::NEUTRAL,
            curves: Default::default(),
            color_mix: Default::default(),
            external_refs: Vec::new(),
            local_lut: None,
            lut_stack: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: ImageVersions {
                engine: crate::ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
            #[cfg(test)]
            synthetic_probe: None,
        };
        let a = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
        // 只把笔画从 (10,10) 移到 (50,50)。
        snap.local_regions = vec![brush_region(1, 50.0, 50.0)];
        let b = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();

        let near_a = PixelRegion {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
        }; // 含 (10,10)
        let far = PixelRegion {
            x: 48,
            y: 48,
            width: 16,
            height: 16,
        }; // 含 (50,50)

        // 改笔后，近块与远块的签名都各自变化（因为笔画从近移到远）。
        assert_ne!(
            region_local_signature(&a, near_a, source),
            region_local_signature(&b, near_a, source),
            "笔画移出近块应令近块签名变化"
        );
        assert_ne!(
            region_local_signature(&b, far, source),
            region_local_signature(&a, far, source),
            "笔画移入远块应令远块签名变化"
        );
        // 第三块（与两者都不相交）签名恒为 none，不受影响。
        let other = PixelRegion {
            x: 24,
            y: 24,
            width: 8,
            height: 8,
        };
        assert_eq!(region_local_signature(&a, other, source), "none");
        assert_eq!(region_local_signature(&b, other, source), "none");

        // 关键：全局身份（不含局部）在两案之间相同——只有相交块的键变化。
        assert_eq!(
            a.recipe().canonical_no_local(),
            b.recipe().canonical_no_local(),
            "不含局部的配方身份必须不随笔画变化"
        );
        let _ = ImageRecipe::compile(&snap, &[]);
    }
}

#[cfg(test)]
mod binding_in_key_tests {
    #![allow(clippy::unwrap_used, clippy::default_trait_access)]

    use super::*;
    use crate::{LOCAL_LUT_INTERPRETATION, LocalLutRef, RenderPlan, VerifiedLut};
    use std::sync::Arc;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn cube() -> Arc<crate::LutCube> {
        let mut samples = Vec::new();
        for _ in 0..8 {
            samples.extend_from_slice(&[0.1, 0.2, 0.3]);
        }
        Arc::new(crate::LutCube::new(2, samples.into()).unwrap())
    }

    fn snap() -> crate::ImagingSnapshot {
        crate::ImagingSnapshot {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            source: crate::SourceIdentity::new("c".repeat(64)),
            source_kind: crate::param::SourceKind::Ordinary,
            params: Default::default(),
            crop: None,
            local_regions: Vec::new(),
            repair_spots: Vec::new(),
            framing: Framing::NEUTRAL,
            curves: Default::default(),
            color_mix: Default::default(),
            external_refs: Vec::new(),
            local_lut: None,
            lut_stack: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: crate::ImageVersions {
                engine: crate::ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
            #[cfg(test)]
            synthetic_probe: None,
        }
    }

    #[test]
    fn lut_strength_changes_block_key_global_part() {
        let lut = VerifiedLut::new(cube(), DIGEST, LOCAL_LUT_INTERPRETATION, None).unwrap();
        let mut snap_a = snap();
        let mut snap_b = snap();
        snap_a.local_lut = Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 40).unwrap());
        snap_b.local_lut = Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 80).unwrap());
        let plan_a = RenderPlan::compile_with_local_lut(
            &snap_a,
            RenderTarget::Full,
            &[],
            Some(std::slice::from_ref(&lut)),
        )
        .unwrap();
        let plan_b = RenderPlan::compile_with_local_lut(
            &snap_b,
            RenderTarget::Full,
            &[],
            Some(std::slice::from_ref(&lut)),
        )
        .unwrap();
        assert_ne!(
            plan_a.recipe().canonical_no_local(),
            plan_b.recipe().canonical_no_local(),
            "拖 LUT 强度必须改变块键全局部分，不能用旧块"
        );
        // 同一强度、同一表则身份相同。
        let plan_a2 = RenderPlan::compile_with_local_lut(
            &snap_a,
            RenderTarget::Full,
            &[],
            Some(std::slice::from_ref(&lut)),
        )
        .unwrap();
        assert_eq!(
            plan_a.recipe().canonical_no_local(),
            plan_a2.recipe().canonical_no_local()
        );
    }

    /// C31-R11：同源同显影下换绑两个都有效、但作用像素可辨的确认分析结果，
    /// 块键的全局部分必须改变——暖块不得回送旧蒙版像素。这里在块键契约层
    /// 钉住消费端失效条件（内容与 `consumer_ev` 都进键）。
    #[test]
    fn analysis_rebind_changes_block_key_global_part() {
        use crate::analysis::{AnalysisBinding, AnalysisRequestKey, COVERAGE_RESULT_TYPE};
        use crate::{CoverageMap, CoverageRect, RenderTarget};

        let base = snap();
        let key = AnalysisRequestKey {
            source_hex: base.source.as_hex().to_string(),
            develop_key: base.develop_key(),
            source_size: (70, 54),
            result_type: COVERAGE_RESULT_TYPE.to_string(),
            provider_version: "synthetic-1".to_string(),
            spec_version: 1,
        };
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 70,
            y1: 54,
        };
        // 两块内容明显不同（左半全权重 vs 右半全权重），都是合法 [0,1] 样本。
        let samples_a: Arc<[f32]> = (0..70 * 54)
            .map(|i| if i % 70 < 35 { 0.9 } else { 0.1 })
            .collect();
        let samples_b: Arc<[f32]> = (0..70 * 54)
            .map(|i| if i % 70 < 35 { 0.1 } else { 0.9 })
            .collect();
        let cov_a = CoverageMap::new(key.clone(), 70, 54, rect, samples_a).unwrap();
        let cov_b = CoverageMap::new(key.clone(), 70, 54, rect, samples_b).unwrap();
        assert_ne!(
            cov_a.content_id(),
            cov_b.content_id(),
            "两份结果内容必须可辨"
        );
        let bind_a = AnalysisBinding {
            coverage: cov_a,
            consumer_ev: 1.0,
        };
        let bind_b = AnalysisBinding {
            coverage: cov_b,
            consumer_ev: 1.0,
        };

        let plan_a =
            RenderPlan::compile_with_analysis(&base, RenderTarget::Full, &[], &key, &bind_a)
                .unwrap();
        let plan_b =
            RenderPlan::compile_with_analysis(&base, RenderTarget::Full, &[], &key, &bind_b)
                .unwrap();
        assert_ne!(
            plan_a.recipe().canonical_no_local(),
            plan_b.recipe().canonical_no_local(),
            "换分析绑定必须改变块键全局部分，暖块不得回送旧蒙版像素"
        );
        // 同一绑定重编译身份不变。
        let plan_a2 =
            RenderPlan::compile_with_analysis(&base, RenderTarget::Full, &[], &key, &bind_a)
                .unwrap();
        assert_eq!(
            plan_a.recipe().canonical_no_local(),
            plan_a2.recipe().canonical_no_local()
        );
        // 显影键不受分析绑定影响：重算应是块级，不是重新显影。
        assert_eq!(plan_a.develop_key(), plan_b.develop_key());
    }
}
