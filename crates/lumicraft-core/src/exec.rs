//! CPU 参考执行：把已编译的目标作用到工作图上（任务 4.2）。
//!
//! 三个目标各有明确语义，且**只缩不放**是硬规则：
//! - [`RenderTarget::Full`]：原样交付，不缩放也不裁切；
//! - [`RenderTarget::Region`]：100% 物理像素 **1:1 取片**，半开区间 `[x, x+w)`，一次重采样都不做；
//! - [`RenderTarget::Fit`]：等比缩进目标框。源图本来就装得下时**返回整图**，
//!   绝不把小图放大交付（V12）。
//!
//! 缩放是工作空间里的盒式面积平均，且对**预乘样本**求值后再还原（选型 §1）——
//! 直接平均非预乘 RGB 会让透明像素把颜色"白送"进边缘。

use crate::analysis::{AnalysisBinding, AnalysisError, CoverageMap, PersonMaskBinding};
use crate::composite::CompositeBinding;
use crate::curve::CurveOps;
use crate::document::{CropRect, Framing};
use crate::external::SampleTable;
use crate::geometry::{Extent, FrameGeometry, Point};
use crate::grid::PixelRegion;
use crate::local::{LocalOps, LocalRegion};
use crate::lut::{LocalLutGroupBinding, LutError};
use crate::mix::ColorMixOps;
use crate::neighborhood::{self, SourceStages};
use crate::plan::ImagingConfig;
use crate::plan::LightAdjustments;
use crate::plan::{ContrastAdjustment, PlanStep, RenderPlan, RenderTarget};
use crate::plan::{SaturationAdjustment, VibranceAdjustment};
use crate::repair::RepairSpot;
use crate::work::{SAMPLES_PER_PIXEL, WorkingImage};

/// 逐源像素的全局点算子：白平衡 → 五光调 → 中灰反差 → 浓淡。
#[derive(Debug, Clone, Copy, Default)]
struct PointOps {
    white_balance: Option<[f32; 3]>,
    /// V3-19：HDR 高光，白平衡之后、基础光色之前施加。
    hdr_highlight: Option<crate::HdrHighlightOps>,
    light: Option<LightAdjustments>,
    contrast: Option<ContrastAdjustment>,
    vibrance: Option<VibranceAdjustment>,
    saturation: Option<SaturationAdjustment>,
}

impl PointOps {
    fn of(config: &ImagingConfig) -> Option<Self> {
        let white_balance = config.white_balance();
        let hdr_highlight = config.hdr_highlight();
        let light = config.light();
        let contrast = config.contrast();
        let vibrance = config.vibrance();
        let saturation = config.saturation();
        (white_balance.is_some()
            || hdr_highlight.is_some()
            || light.is_some()
            || contrast.is_some()
            || vibrance.is_some()
            || saturation.is_some())
        .then_some(Self {
            white_balance,
            hdr_highlight,
            light,
            contrast,
            vibrance,
            saturation,
        })
    }

    /// V3-15：点算子。`protection` 为肤色保护权重 0…1。
    ///
    /// 白平衡/光调/反差照常施加；自然饱和度与饱和度按现有顺序求完**联合输出**后，
    /// 再一次性按权重混回这两步之前的值：全保护保留浓淡前，零保护保留联合输出，
    /// 软边在两者之间过渡。混合只碰浓淡，不跳过其他步骤（审阅 R4）。
    fn apply_with_protection(&self, rgb: &mut [f32; 3], protection: f32) {
        if let Some(wb) = self.white_balance {
            rgb[0] *= wb[0];
            rgb[1] *= wb[1];
            rgb[2] *= wb[2];
        }
        // V3-19：HDR 高光在白平衡之后、基础光色之前；只动工作白以上的亮度。
        if let Some(hdr) = self.hdr_highlight {
            hdr.apply(rgb);
        }
        if let Some(light) = self.light {
            let gain = 2.0f32.powf(light.exponent_at(luma(rgb)));
            rgb[0] *= gain;
            rgb[1] *= gain;
            rgb[2] *= gain;
        }
        if let Some(contrast) = self.contrast {
            let gain = 2.0f32.powf(contrast.exponent_at(luma(rgb)));
            rgb[0] *= gain;
            rgb[1] *= gain;
            rgb[2] *= gain;
        }
        if self.vibrance.is_none() && self.saturation.is_none() {
            return;
        }
        let before = if protection > 0.0 { Some(*rgb) } else { None };
        if let Some(vibrance) = self.vibrance {
            scale_around(luma(rgb), rgb, vibrance.gain_at(*rgb));
        }
        if let Some(saturation) = self.saturation {
            scale_around(luma(rgb), rgb, saturation.gain());
        }
        if let Some(before) = before {
            let w = protection.clamp(0.0, 1.0);
            for channel in 0..3 {
                rgb[channel] = before[channel] * w + rgb[channel] * (1.0 - w);
            }
        }
    }
}

/// 取样阶段要施加的逐像素算子。
///
/// 顺序由设计 §D2 定死：C05 点算子 → 质感 → **曲线 → 颜色混合** → 局部增益。点算子跟着源块
/// 进 `process_core`（在质感之前），曲线与颜色混合不进——它们必须在质感之后，否则质感算的是
/// 另一组值。
#[derive(Clone, Copy)]
struct SampleStage<'a> {
    point: Option<PointOps>,
    luma_curve: Option<&'a crate::LumaCurveOps>,
    curves: Option<&'a CurveOps>,
    mix: Option<&'a ColorMixOps>,
    split: Option<&'a crate::SplitOps>,
    grading: Option<&'a crate::GradingOps>,
    mono: Option<&'a crate::MonoOps>,
    /// 已绑定的规范样点表与解释版本；没有外部步骤时为 `None`。
    external: Option<(&'a SampleTable, u32)>,
    /// C30：显式复合绑定；无绑定时旧路径不变。
    composite: Option<&'a CompositeBinding>,
    /// C13：已核验的单 LUT 步骤；零强度与无槽时为 `None`。
    local_lut: Option<&'a LocalLutGroupBinding>,
    /// V3-20：源图调色算子；无有效分项时为 `None`。
    color_ops: Option<&'a crate::ColorOps>,
    /// C16：已核对的形变对象；未启用或全中性时为 `None`。
    warp: Option<&'a crate::WarpBinding>,
    /// V3-17：已核对的形变段；无生效组时为 `None`。
    refine: Option<&'a crate::RefineSegment>,
    refine_ranges: &'a [crate::RangeBinding],
    /// V3-15：肤色保护覆盖（已核对）；只减弱自然饱和度与饱和度的联合输出。
    skin_protection: Option<&'a CoverageMap>,
    #[cfg(test)]
    probe: Option<f32>,
}

impl<'a> SampleStage<'a> {
    const NONE: Self = Self {
        point: None,
        luma_curve: None,
        curves: None,
        mix: None,
        split: None,
        grading: None,
        mono: None,
        external: None,
        composite: None,
        local_lut: None,
        color_ops: None,
        warp: None,
        refine: None,
        refine_ranges: &[],
        skin_protection: None,
        #[cfg(test)]
        probe: None,
    };

    fn of(config: &'a ImagingConfig) -> Self {
        Self {
            point: PointOps::of(config),
            luma_curve: config.luma_curve_ref(),
            curves: config.curves_ref(),
            mix: config.mix_ref(),
            split: config.split_ref(),
            grading: config.grading_ref(),
            mono: config.mono_ref(),
            external: config
                .external()
                .first()
                .map(|(_, table, interpretation)| (table.as_ref(), *interpretation)),
            composite: config.composite(),
            local_lut: config.local_lut(),
            color_ops: config.color_ops(),
            warp: config.warp(),
            refine: config.refine(),
            refine_ranges: config.range_bindings(),
            skin_protection: config.skin_protection(),
            #[cfg(test)]
            probe: config.probe(),
        }
    }

    fn is_empty(&self) -> bool {
        self.point.is_none()
            && self.luma_curve.is_none()
            && self.curves.is_none()
            && self.mix.is_none()
            && self.split.is_none()
            && self.grading.is_none()
            && self.mono.is_none()
            && self.external.is_none()
            && self.composite.is_none()
            && self.local_lut.is_none()
            && self.color_ops.is_none()
            && self.warp.is_none()
            && self.refine.is_none()
            && self.skin_protection.is_none()
            && {
                #[cfg(test)]
                {
                    self.probe.is_none()
                }
                #[cfg(not(test))]
                {
                    true
                }
            }
    }

    /// 主图像素：带肤色保护的完整点算子。按源像素中心取保护权重。
    fn apply_point_protected(&self, rgb: &mut [f32; 3], sx: u32, sy: u32) {
        let Some(point) = self.point else { return };
        let weight = self
            .skin_protection
            .map_or(0.0, |coverage| coverage.weight_at_pixel(sx, sy));
        point.apply_with_protection(rgb, weight);
    }

    /// 质感之后、局部增益之前：曲线 → 复合 → 单 LUT → 测试专用色彩步骤 → 外部表 → 颜色混合。
    ///
    /// `sx/sy` 是该像素在源工作网格 S 上的坐标；复合的辅助图与覆盖度都按 S 像素中心取样。
    /// 数值失败（单 LUT 的非有限输入／溢出）经共享分派向上返回，不产出"看起来正常"的帧。
    fn apply_color(&self, rgb: &mut [f32; 3], sx: u32, sy: u32) -> Result<(), ExecError> {
        // V3-08：明度曲线在 RGB 曲线之前。
        if let Some(luma) = self.luma_curve {
            luma.apply(rgb);
        }
        if let Some(curves) = self.curves {
            curves.apply(rgb);
        }
        if let Some(binding) = self.composite {
            // 复合保持主图 alpha；这里只处理 RGB，把 alpha 视为 1 传入。
            let mut rgba = [rgb[0], rgb[1], rgb[2], 1.0];
            binding.apply(&mut rgba, sx, sy);
            rgb[0] = rgba[0];
            rgb[1] = rgba[1];
            rgb[2] = rgba[2];
        }
        // V4-13：有序 LUT 组按锚点插在创意调色项之间；旧单槽锚点为 0（创意调色之前）。
        let color_len = self.color_ops.map_or(0, crate::ColorOps::len);
        let anchor = self
            .local_lut
            .map_or(0, LocalLutGroupBinding::color_anchor)
            .min(color_len);
        if let Some(ops) = self.color_ops {
            ops.apply_range(rgb, 0, anchor);
        }
        if let Some(group) = self.local_lut {
            // V3-11：按源像素中心取蒙版权重，整图 LUT 的 apply_at 等价于 apply。
            group.apply_at(rgb, sx, sy).map_err(ExecError::Lut)?;
        }
        if let Some(ops) = self.color_ops {
            ops.apply_range(rgb, anchor, color_len);
        }
        #[cfg(test)]
        if let Some(gain) = self.probe {
            // 非中性且与曲线／混合不可交换：只碰 R/B，alpha 不动。
            rgb[0] *= 1.0 + gain;
            rgb[2] *= 1.0 - 0.5 * gain;
        }
        if let Some((table, interpretation)) = self.external {
            // 解释版本决定读哪一行；同一张表换解释必须改观感与成像身份。
            let row = interpretation.saturating_sub(1).min(table.height - 1);
            let column = table.column_for_luma(luma(rgb));
            rgb[0] *= 1.0 + table.sample(column, row, 0);
            rgb[2] *= 1.0 + table.sample(column, row, 1);
        }
        if let Some(mix) = self.mix {
            mix.apply(rgb);
        }
        // V3-08：自定义分色 → 分级 → 黑白（黑白开启时分级算子不装配）。
        if let Some(split) = self.split {
            split.apply(rgb);
        }
        if let Some(grading) = self.grading {
            grading.apply(rgb);
        }
        if let Some(mono) = self.mono {
            mono.apply(rgb);
        }
        Ok(())
    }

    /// 同一件事的 RGBA 版本：alpha 原样带回，色彩算子都只碰前三个分量。
    fn apply_color_rgba(
        &self,
        px: &mut [f32; SAMPLES_PER_PIXEL],
        sx: u32,
        sy: u32,
    ) -> Result<(), ExecError> {
        if self.luma_curve.is_none()
            && self.curves.is_none()
            && self.mix.is_none()
            && self.split.is_none()
            && self.grading.is_none()
            && self.mono.is_none()
            && self.external.is_none()
            && self.composite.is_none()
            && self.local_lut.is_none()
            && self.color_ops.is_none()
        {
            #[cfg(test)]
            if self.probe.is_none() {
                return Ok(());
            }
            #[cfg(not(test))]
            return Ok(());
        }
        let mut rgb = [px[0], px[1], px[2]];
        self.apply_color(&mut rgb, sx, sy)?;
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
        Ok(())
    }
}

/// 形变 O 子块真正物化的前序 S 窗口；供服务分配前记账。源块、halo 和供体的
/// 暂存另计，不把在册显影当作本窗口的分配。
///
/// # Errors
/// 构图非法。
pub fn warp_source_window(
    plan: &RenderPlan,
    source: Extent,
    output_region: PixelRegion,
) -> Result<Option<PixelRegion>, crate::DocumentError> {
    let field = crate::DeformField::new(plan.recipe().warp(), plan.recipe().refine())
        .map_err(|_| crate::DocumentError::Warp(crate::WarpError::NotInvertible))?;
    if !field.is_effective() {
        return Ok(None);
    }
    let geometry = plan.geometry(source)?;
    Ok(
        crate::tiles::reprojection_window(&geometry, geometry.output_region_to_grid(output_region))
            .map(|w| field.source_region(w, source)),
    )
}

/// 有效形变的前序核峰值，包含邻域块、修补决策以及可叠加的皮肤积分/供体暂存。
///
/// # Errors
/// 额度换算溢出。
pub fn warp_source_stage_bytes(plan: &RenderPlan) -> Result<u64, ExecError> {
    let ops = plan.neighborhood_ops().unwrap_or_default();
    // V3-12：新修复段与旧修补点共用源阶段决策表额度，按两者的生效项合计。
    let sampled_count = plan
        .recipe()
        .sampled_repairs()
        .map_or(0, |seg| seg.items.len());
    let base = neighborhood::source_stage_scratch_bytes(
        ops,
        plan.repair_spots().len() + sampled_count,
        0,
    )?;
    if plan.recipe().skin().is_none() {
        return Ok(base);
    }
    // 柔肤有两张 f64 积分表，含边界元素；点祛瑕供体嵌套时仍持有原块缓冲。
    let halo = u64::from(ops.total_halo()) + u64::from(crate::SKIN_HALO);
    let width = u64::from(neighborhood::BLOCK_WIDTH) + 2 * halo + 1;
    let height = u64::from(neighborhood::BLOCK_HEIGHT) + 2 * halo + 1;
    base.checked_add(width * height * 96)
        .ok_or(ExecError::Overflow)
}

/// 同一 W 读盒供执行、块键和额度路径使用；无形变时保持旧构图行为。
fn reprojection_source(
    geometry: &FrameGeometry,
    grid: PixelRegion,
    warp: Option<&crate::DeformField<'_>>,
) -> Option<PixelRegion> {
    match warp {
        Some(field) => crate::tiles::reprojection_window(geometry, grid)
            .map(|w| field.source_region(w, geometry.source())),
        None => geometry.source_footprint(grid),
    }
}

/// 构图配方：裁剪成片网格 + 显影后的局部选区。
///
/// 单独成类型是为了让"执行"只认这一份描述：预览与导出拿同一个 `RenderPlan` 派生出的
/// 配方，不可能一条路应用裁剪、另一条路忘了应用。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composition {
    /// 构图角：四分之一转与细转（C06）。中性时与 C05 的执行完全一致。
    pub framing: Framing,
    /// 成片裁框：**构图网格 G** 上的整数半开区间。
    pub crop: Option<CropRect>,
    /// V3-07：构图扩展段；中性时为 `None`，执行与旧构图逐字节等价。
    pub frame_extras: Option<crate::frame_extras::FrameExtras>,
    /// 局部选区；空表示无局部调整。
    pub local_regions: Vec<LocalRegion>,
    /// V3-11：命名蒙版段；执行侧据此编译 CompiledMasks，缺段时旧链不变。
    pub manual_masks: Option<crate::manual_mask::ManualMaskSegment>,
    /// V3-11：随确切方案装配的固定范围对象；缺对象时对应范围组件按 broken 旁路。
    pub range_bindings: Vec<crate::manual_mask::RangeBinding>,
    /// V3-11：全局黑白开关；开启时旁路局部色温/色调/饱和度（保留值），明暗仍生效。
    pub monochrome: bool,
    /// 修补点（C08）；空表示无修补。
    pub repair_spots: Vec<RepairSpot>,
    /// V3-12：取样修复段；空段表示无新修复。
    pub sampled_repairs: Option<crate::sampled_repair::SampledRepairSegment>,
    /// BR03：显式带分析绑定编译时才有值；正式入口恒为 `None`。
    pub analysis: Option<AnalysisBinding>,
    /// C14：随确切方案解析的确认人物覆盖；无人物区时为 `None`。
    pub person: Option<PersonMaskBinding>,
    /// C18：随确切方案解析的主体／天空覆盖；停用或中性区不在其中。
    pub auto_masks: Vec<crate::AutoMaskBinding>,
    /// C19：随确切方案解析的合成绑定；未启用时 `None`，旧链完全不变。
    /// 持有克隆（素材样点走 `Arc`），使执行结构保持无生命周期参数。
    pub composition: Option<crate::CompositionBinding>,
    /// V3-22：随确切方案派生的图层树执行绑定；树本体进身份，场由服务注入。
    pub layer_tree: Option<crate::LayerTreeBinding>,
    /// V3-25：随确切方案派生的生成段绑定；段本体进身份，补片像素由服务注入。
    pub generative: Option<crate::GenerativeBinding>,
    /// C20：从胶片段派生的可执行算子；无有效分量时 `None`。
    pub film: Option<crate::FilmOps>,
    /// V3-20：构图后光效算子（点效果 + 有限邻域）；全关时 `None`。
    pub effect_ops: Option<crate::EffectOps>,
    /// C21：随确切方案装配的镜头虚化算子；未生效时 `None`。
    pub lens: Option<crate::LensOps>,
    /// V3-21：随确切方案派生的景深与动态模糊算子参数；无生效子项时 `None`。
    /// 作用范围/保护覆盖对象由服务按引用求值成逐像素场，执行时一并传入。
    pub photo_blur: Option<crate::PhotoBlurOps>,
    /// V3-21：自动景深确认深度对象的栅格场（复用 `LensOps` 作为通用深度载体）。
    /// 手工景深与仅动态模糊时为 `None`，不构造假深度。
    pub photo_blur_depth: Option<crate::LensOps>,
}

impl Composition {
    /// 无构图角、无裁剪、无局部调整——C03 的既有语义。
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// 从已编译配置取配方（身份的同一份来源）。
    #[must_use]
    pub fn of(plan: &RenderPlan) -> Self {
        Self::of_config(plan.config())
    }

    pub(crate) fn of_config(config: &ImagingConfig) -> Self {
        Self {
            framing: config.framing(),
            crop: config.crop(),
            frame_extras: config.frame_extras().cloned(),
            local_regions: config.local_regions().to_vec(),
            manual_masks: config.manual_masks().cloned(),
            range_bindings: config.range_bindings().to_vec(),
            monochrome: config.mono_ref().is_some(),
            repair_spots: config.repair_spots().to_vec(),
            sampled_repairs: config.sampled_repairs().cloned(),
            analysis: config.analysis().cloned(),
            person: config.person().cloned(),
            auto_masks: config.auto_masks().to_vec(),
            composition: config.composition().cloned(),
            layer_tree: config.layer_tree().cloned(),
            generative: config.generative().cloned(),
            film: config.film().copied(),
            effect_ops: config.effect_ops().cloned(),
            lens: config.lens().cloned(),
            photo_blur: config.photo_blur().cloned(),
            photo_blur_depth: config.photo_blur_depth().cloned(),
        }
    }

    /// V3-25：生成段是否有生效补片或扩图（需走完整 O 帧生产者）。
    #[must_use]
    pub fn generative_active(&self) -> bool {
        self.generative
            .as_ref()
            .is_some_and(crate::GenerativeBinding::is_effective)
    }

    /// 没有构图角、没有裁剪也没有**生效**的局部调整时不需要重新读像素。
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.framing.is_neutral()
            && self.crop.is_none()
            && self.frame_extras.is_none()
            && self.analysis.is_none()
            && self.person.is_none()
            && self.auto_masks.is_empty()
            && !self.local_regions.iter().any(LocalRegion::is_effective)
            && self
                .manual_masks
                .as_ref()
                .is_none_or(crate::manual_mask::ManualMaskSegment::is_empty)
    }

    /// 主体裁切：旧平铺栈的 C18 主体覆盖在 S 样点先乘照片 alpha。
    /// V3-22 图层树的主体来自注入的蒙版场，不走这里；无旧绑定时原样返回输入。
    fn subject_cut_input<'a>(
        &self,
        input: &'a WorkingImage,
    ) -> Result<std::borrow::Cow<'a, WorkingImage>, ExecError> {
        let Some(subject) = self
            .composition
            .as_ref()
            .and_then(|binding| binding.subject.as_ref())
        else {
            return Ok(std::borrow::Cow::Borrowed(input));
        };
        let mut copy = input.try_clone().map_err(|_| ExecError::Overflow)?;
        let pixels = input.width() as usize * input.height() as usize;
        let samples = copy.as_slice_mut();
        let width = input.width();
        for index in 0..pixels {
            let x = u32::try_from(index).unwrap_or(u32::MAX) % width;
            let y = u32::try_from(index).unwrap_or(u32::MAX) / width;
            samples[index * 4 + 3] = subject_cutout_mul(samples[index * 4 + 3], subject, x, y);
        }
        Ok(std::borrow::Cow::Owned(copy))
    }

    /// 在 O 网格上合成：有生效图层树时走树求值（V3-22），否则沿用旧平铺栈。
    /// 两条路径共享同一 O 网格与目标取样，预览与导出同源。
    fn compose_on_o_grid(&self, frame: &mut [f32], ow: u32, oh: u32) -> Result<(), ExecError> {
        if let Some(binding) = self.layer_tree.as_ref()
            && binding.is_effective()
        {
            return crate::layer_composition_eval::compose_tree_on_o_grid(
                frame,
                ow,
                oh,
                &binding.tree,
                &binding.inputs,
            )
            .map_err(ExecError::Composition);
        }
        if let Some(binding) = self.composition.as_ref() {
            return crate::composition::compose_stack_on_o_grid(frame, ow, oh, binding)
                .map_err(ExecError::Composition);
        }
        Ok(())
    }

    /// 按源尺寸派生构图几何；缺裁框时按"看完整 G"处理（构图工具视图）。
    fn geometry(&self, bounds: (u32, u32)) -> Result<FrameGeometry, ExecError> {
        let source = Extent::new(bounds.0, bounds.1);
        let geometry = if self.crop.is_some() {
            FrameGeometry::new_extras(source, self.framing, self.crop, self.frame_extras.clone())
        } else {
            FrameGeometry::grid_of_extras(source, self.framing, self.frame_extras.clone())
        };
        geometry.map_err(|_| ExecError::Geometry)
    }
}

/// 执行失败。对外分类由 `lumicraft-io` 映射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecError {
    /// 区域越出图像边界（按半开区间判）。
    RegionOutside {
        region: PixelRegion,
        bounds: (u32, u32),
    },
    /// 目标尺寸或像素数换算溢出。
    Overflow,
    /// 执行被要求中止（源块之间或修补候选之间）。
    Cancelled,
    /// 快照里的构图角／裁框不能组成合法几何（执行期才发现的那一类）。
    Geometry,
    /// 超出调用方给的像素预算。
    OverBudget { needed_pixels: u64, limit: u64 },
    /// BR03：分析绑定与实际工作图的尺寸／内容不一致。
    Analysis(AnalysisError),
    /// C13：单 LUT 步骤的数值失败（非有限输入或溢出）。
    Lut(LutError),
    /// C16：形变对象在编译后仍不可查询。
    Warp(crate::WarpError),
    /// C19：合成绑定的形状／依赖在执行期不成立（稳定错误码）。
    Composition(&'static str),
    /// C20：胶片算子的非有限中间结果或形状错误。
    Film,
    /// V3-25：生成段补片数据缺失、形状不符或几何越界。
    Generative(crate::GenerativeError),
}

impl core::fmt::Display for ExecError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::RegionOutside { region, bounds } => write!(
                f,
                "geometry.invalid_region (区域 [{},{}) × [{},{}) 越出 {bounds:?})",
                region.x,
                region.x + region.width,
                region.y,
                region.y + region.height
            ),
            Self::Overflow => write!(f, "geometry.dimension_overflow"),
            Self::Cancelled => write!(f, "exec.cancelled"),
            Self::Geometry => write!(f, "geometry.invalid_composition"),
            Self::OverBudget {
                needed_pixels,
                limit,
            } => write!(
                f,
                "budget.memory_budget (需要 {needed_pixels} 像素，上限 {limit})"
            ),
            Self::Analysis(error) => write!(f, "analysis.{error}"),
            Self::Lut(error) => write!(f, "{error}"),
            Self::Warp(error) => write!(f, "warp.{error}"),
            Self::Composition(code) => write!(f, "composition.{code}"),
            Self::Film => f.write_str("film.invalid_frame"),
            Self::Generative(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ExecError {}

/// 该目标实际会产出的像素尺寸。`Fit` 在这里就执行"只缩不放"。
#[must_use]
pub fn target_extent(source: (u32, u32), target: &RenderTarget) -> (u32, u32) {
    match target {
        RenderTarget::Full => source,
        RenderTarget::Region(r) => (r.width, r.height),
        RenderTarget::Scaled { width, height, .. } => (*width, *height),
        RenderTarget::Fit { width, height } => fit_extent(
            source,
            (*width).min(source.0.max(1)),
            (*height).min(source.1.max(1)),
        ),
    }
}

/// 等比缩进框内；框已经装得下就保持原尺寸。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "两个结果都先 clamp 进 u32 可表达范围，再做转换"
)]
#[must_use]
pub fn fit_extent(source: (u32, u32), max_w: u32, max_h: u32) -> (u32, u32) {
    let (iw, ih) = source;
    if iw <= max_w && ih <= max_h {
        return (iw, ih);
    }
    let scale = (f64::from(max_w) / f64::from(iw)).min(f64::from(max_h) / f64::from(ih));
    let w = ((f64::from(iw) * scale).round() as u64).clamp(1, u64::from(max_w));
    let h = ((f64::from(ih) * scale).round() as u64).clamp(1, u64::from(max_h));
    (w as u32, h as u32)
}

/// V4-15/13：按视口需求选景深/拖影交互工作格的等比上限框（宽,高）。
///
/// 仅当预览目标需要低于完整成片的像素密度时才返回 `Some`：适窗按视口适窗尺寸，
/// 自定倍率按输出/区域比例缩放完整照片，100% 区域保留原密度（返回 `None`）。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "完整成片与视口尺寸受有界像素约束，缩放后夹在完整成片内"
)]
#[must_use]
pub fn photo_blur_preview_work_box(full: (u32, u32), target: &RenderTarget) -> Option<(u32, u32)> {
    let (full_w, full_h) = full;
    if full_w == 0 || full_h == 0 {
        return None;
    }
    let work = match *target {
        RenderTarget::Full | RenderTarget::Region(_) => return None,
        RenderTarget::Fit { width, height } => fit_extent(full, width, height),
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => {
            if region.width == 0 || region.height == 0 || width == 0 || height == 0 {
                return None;
            }
            let scale = (f64::from(width) / f64::from(region.width))
                .min(f64::from(height) / f64::from(region.height))
                .min(1.0);
            if scale >= 1.0 {
                return None;
            }
            let w = (f64::from(full_w) * scale)
                .round()
                .clamp(1.0, f64::from(full_w)) as u32;
            let h = (f64::from(full_h) * scale)
                .round()
                .clamp(1.0, f64::from(full_h)) as u32;
            (w, h)
        }
    };
    if work.0 == 0 || work.1 == 0 || (work.0 >= full_w && work.1 >= full_h) {
        return None;
    }
    Some(work)
}

/// V4-15/13：景深/拖影工作格路径的缓冲上界（按启用项计账）。
///
/// 覆盖：工作格照片帧、渲染/尾部重采样临时量、算子原图副本；启用景深时加
/// 四分量权重 + 深度/范围/保护场（含深度采样），启用拖影时加范围/保护场。
#[must_use]
pub fn photo_blur_work_bytes(
    width: u32,
    height: u32,
    has_dof: bool,
    has_motion: bool,
) -> Option<u64> {
    let pixels = u64::from(width).checked_mul(u64::from(height))?;
    if pixels == 0 {
        return Some(0);
    }
    // 帧 16 + 渲染/重采样 16 + 算子原图副本 16 = 48；景深场 28 + 深度采样 4；
    // 拖影范围/保护场 8。
    let mut per_pixel: u64 = 48;
    if has_dof {
        per_pixel += 32;
    }
    if has_motion {
        per_pixel += 8;
    }
    pixels.checked_mul(per_pixel)
}

/// 按目标取片／缩放。
///
/// # Errors
///
/// 区域越界、换算溢出或超出 `max_pixels` 预算。预算检查发生在分配之前。
pub fn execute(
    input: &WorkingImage,
    target: &RenderTarget,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    execute_composed(input, &Composition::none(), target, max_pixels)
}

/// 一次目标执行的临时量上界（字节）：输出图 ＋ 适窗累加面。
///
/// `Full` 用成片网格大小；`Region` 用区域大小；`Fit` 用目标框（实际输出不超过它）
/// 并另计一条 ≤4 MiB 的行带累加面。导出按单带形状另算，不走这里。
///
/// # Errors
///
/// 字节数换算溢出。
pub fn target_temp_bytes(target: &RenderTarget, full_extent: (u32, u32)) -> Result<u64, ExecError> {
    let (out_w, out_h) = match target {
        RenderTarget::Full => full_extent,
        RenderTarget::Region(region) => (region.width, region.height),
        RenderTarget::Scaled { width, height, .. } | RenderTarget::Fit { width, height } => {
            (*width, *height)
        }
    };
    let pixels = u64::from(out_w)
        .checked_mul(u64::from(out_h))
        .ok_or(ExecError::Overflow)?;
    let mut total = pixels.checked_mul(16).ok_or(ExecError::Overflow)?;
    if matches!(
        target,
        RenderTarget::Fit { .. } | RenderTarget::Scaled { .. }
    ) {
        total = total
            .checked_add(fit_band_peak_bytes(out_w, out_h)?)
            .ok_or(ExecError::Overflow)?;
    }
    Ok(total)
}

/// 按计划执行：成片网格 = 裁剪后的网格，`Region` 的坐标是**裁后坐标**，
/// 在这里一次性映射回源网格（设计 §3：不让同一个公共区域参数在两种网格间混用）。
///
/// # Errors
///
/// 见 [`execute`]；裁剪越出工作图边界同样报 `geometry.invalid_region`。
pub fn execute_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    let stages = SourceStages::of(plan, input);
    execute_plan_with_stages(plan, input, max_pixels, stages.as_ref())
}

/// 按计划执行，但**共用调用方给的一份源阶段配置**。
///
/// 预览用它接上中止检查（被更新的请求取代时停手），导出用它保证"一次导出只有
/// 一份点决策表"。
///
/// # Errors
///
/// 见 [`execute_plan`]。
pub fn execute_plan_with_stages(
    plan: &RenderPlan,
    input: &WorkingImage,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    execute_plan_with_cancel(
        plan,
        input,
        max_pixels,
        stages,
        stages.and_then(|s| s.cancel),
    )
}

/// 从已由 GPU 完成的源网格图像继续执行计划的剩余阶段与目标取样。
///
/// `prefix` 对应的源阶段不再重做；其余局部/蒙版、形变/构图、镜头/景深/动态模糊、合成/图层、
/// 生成式、胶片/光效及目标取样由 CPU 尾段按同一配方与顺序执行。
///
/// # Errors
///
/// 同 [`execute_plan_with_cancel`]。
pub fn execute_tail_from_source(
    plan: &RenderPlan,
    input: &WorkingImage,
    prefix: crate::SourcePrefix,
    max_pixels: u64,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<WorkingImage, ExecError> {
    let tail = plan.tail_plan(prefix);
    if prefix == crate::SourcePrefix::BaseOnly {
        let stages = SourceStages::of(&tail, input);
        return execute_plan_with_cancel(&tail, input, max_pixels, stages.as_ref(), cancel);
    }
    execute_plan_with_cancel(&tail, input, max_pixels, None, cancel)
}

/// Pass a cancellation predicate even when there is no neighbourhood stage.
///
/// # Errors
/// The same errors as [`execute_plan_with_stages`], including cancellation.
pub fn execute_plan_with_cancel(
    plan: &RenderPlan,
    input: &WorkingImage,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<WorkingImage, ExecError> {
    let composition = Composition::of(plan);
    if composition.generative_active() {
        return execute_generative_plan(plan, input, &composition, max_pixels, stages, cancel);
    }
    execute_plan_core(plan, input, &composition, max_pixels, stages, cancel)
}

/// V3-25：生成段生效时先用既有流水线得到完整 O 帧（含合成、胶片与光效），
/// 再按采用顺序融合补片，最后由目标取样交付；预览、导出与分带都走这一份语义。
fn execute_generative_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<WorkingImage, ExecError> {
    let mut full_plan = plan.clone();
    full_plan.target = RenderTarget::Full;
    let mut o_frame =
        execute_plan_core(&full_plan, input, composition, max_pixels, stages, cancel)?;
    let (ow, oh) = (o_frame.width(), o_frame.height());
    let binding = composition
        .generative
        .as_ref()
        .ok_or(ExecError::Generative(
            crate::GenerativeError::MissingBinding,
        ))?;
    crate::generative::apply_patches(o_frame.as_slice_mut(), ow, oh, binding)
        .map_err(ExecError::Generative)?;
    // V3-25：扩图在补片之后执行，原画幅以整数偏移放入新画布。
    if binding.has_expansion() {
        if let Some(expansion) = binding.segment.expansion.as_ref()
            && let Some((final_w, final_h)) = expansion.final_size()
        {
            let needed = u64::from(final_w).saturating_mul(u64::from(final_h));
            if needed > max_pixels {
                return Err(ExecError::OverBudget {
                    needed_pixels: needed,
                    limit: max_pixels,
                });
            }
        }
        if let Some((final_w, final_h, expanded)) =
            crate::generative::apply_expansion(o_frame.as_slice(), ow, oh, binding)
                .map_err(ExecError::Generative)?
        {
            let stride = final_w as usize * 4;
            o_frame = WorkingImage::from_samples(final_w, final_h, stride, expanded)
                .map_err(|_| ExecError::Overflow)?;
        }
    }
    sample_o_to_target(o_frame, &plan.target, None, None)
}

/// 既有完整执行分派（不含生成段后处理），由 [`execute_plan_with_cancel`] 与生成段生产者共用。
fn execute_plan_core(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<WorkingImage, ExecError> {
    let has_composition = composition.composition.as_ref().is_some_and(|binding| {
        !binding.is_empty()
            && binding.stack.enabled
            && plan.recipe().steps().contains(&PlanStep::CompositionLayers)
    }) || composition
        .layer_tree
        .as_ref()
        .is_some_and(crate::LayerTreeBinding::is_effective);
    let has_film = composition.film.is_some_and(|film| !film.is_empty());
    // V3-20：构图后光效（即使无胶片）也走完整 O 格生产者，保证点效果与邻域在成片空间施加。
    let has_effects = composition
        .effect_ops
        .as_ref()
        .is_some_and(|ops| !ops.is_empty());
    let has_lens = composition
        .lens
        .as_ref()
        .is_some_and(crate::LensOps::is_effective);
    // V4-15/11：修正解释（段版本 2）下旧镜头虚化与景深/拖影共用一条成像顺序：
    // 旧散景先于拖影，未采用的新景深保持待采用；历史段（v1）仍由旧虚化优先。
    let corrected = composition
        .photo_blur
        .as_ref()
        .is_some_and(|ops| ops.corrected);
    // C21（D3）：有生效镜头虚化时统一走完整 O 格生产者（任意目标共用同一语义），
    // 虚化在合成/胶片之前。分带级复用由 T06 的矩形生产者承担。
    if has_lens && !(corrected && composition.photo_blur.is_some()) {
        return execute_lens_plan(
            plan,
            input,
            composition,
            max_pixels,
            stages,
            has_composition,
            cancel,
        );
    }
    // V3-21：有生效景深或动态模糊时统一走完整 O 格生产者，两项在合成/胶片之前
    // 顺序求值。修正解释下由该生产者先施加旧散景再施加拖影（见 execute_photo_blur_plan）。
    if composition.photo_blur.is_some() {
        return execute_photo_blur_plan(
            plan,
            input,
            composition,
            max_pixels,
            stages,
            has_composition,
            cancel,
        );
    }
    if has_lens {
        return execute_lens_plan(
            plan,
            input,
            composition,
            max_pixels,
            stages,
            has_composition,
            cancel,
        );
    }
    // C20（D3）/V3-20：有生效胶片或构图后光效时先于形变 Fit／合成整图分派，统一走完整 O 格生产者。
    if has_film || has_effects {
        return execute_film_plan(
            plan,
            input,
            composition,
            max_pixels,
            stages,
            has_composition,
        );
    }
    if has_composition {
        return execute_composed_plan(plan, input, composition, max_pixels, stages);
    }
    execute_with(
        input,
        composition,
        &plan.target,
        max_pixels,
        SampleStage::of(plan.config()),
        stages,
    )
}

/// O 格像素中心 → 深度栅格带内坐标（rect 内的格坐标）。
#[allow(
    clippy::cast_precision_loss,
    reason = "O 格与深度带都有界（≤16384），f32 可精确表示其整数中心"
)]
fn lens_grid_coord(
    lens: &crate::lens_blur::LensOps,
    x: usize,
    y: usize,
    ow: u32,
    oh: u32,
) -> (f32, f32) {
    let rect = lens.rect;
    let band_w = f32::from(u16::try_from(rect.width()).unwrap_or(u16::MAX));
    let band_h = f32::from(u16::try_from(rect.height()).unwrap_or(u16::MAX));
    (
        rect.x0 as f32 + (x as f32 + 0.5) / ow as f32 * band_w,
        rect.y0 as f32 + (y as f32 + 0.5) / oh as f32 * band_h,
    )
}

/// C21/V4-15：在已产出的完整 O 格帧上施加旧镜头虚化（深度场采样 + 平台无关核）。
///
/// 旧镜头虚化单走与修正解释下「旧散景 → 拖影」共用本函数，保证同一求值语义。
#[allow(
    clippy::cast_precision_loss,
    clippy::too_many_arguments,
    reason = "与旧镜头虚化生产者共用同源参数；O→深度格换算受有界尺寸钳制"
)]
fn apply_lens_core(
    frame: &mut [f32],
    ow: u32,
    oh: u32,
    lens: &crate::lens_blur::LensOps,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<(), ExecError> {
    let stopped = || cancel.is_some_and(|f| f());
    let pixels = ow as usize * oh as usize;
    let mut depth_field = crate::work::storage::FloatSamples::filled(pixels, -1.0)
        .map_err(|_| ExecError::Composition("lens_work_allocation"))?;
    let guide_field = crate::work::storage::FloatSamples::filled(pixels, 0.5)
        .map_err(|_| ExecError::Composition("lens_work_allocation"))?;
    for y in 0..oh as usize {
        if y.is_multiple_of(64) && stopped() {
            return Err(ExecError::Cancelled);
        }
        for x in 0..ow as usize {
            // 深度只在 rect 有效带内（等比缩放 + 铺边）：O 格比例先换到带内格坐标，
            // 直接乘整格宽高会把竖图两侧对到铺边、整图按整格错位。
            let (gx, gy) = lens_grid_coord(lens, x, y, ow, oh);
            if let Some(d) = crate::sample_depth_grid(
                &lens.raster,
                lens.rect,
                gx,
                gy,
                0.5, // 引导亮度门控在 P=O 首发版本用中性 Y_s，见版本 r1
            ) {
                depth_field[y * ow as usize + x] = d;
            }
        }
    }
    // 深度虚化（颜色线性域；合成前）。焦点是深度栅格归一化坐标，直接用于 O 格比例。
    // C33：经平台无关窄接口执行；未安装后端时逐位等同叶算子 CPU 参照，安装后失败不静默回退。
    crate::lens_metrics::core_evaluations();
    crate::lens_metrics::add_uploaded_bytes((pixels as u64) * 4 * 4 + (pixels as u64) * 4 * 2);
    crate::lens_exec::apply_with_cancel(
        frame,
        &depth_field,
        &guide_field,
        ow,
        oh,
        lens.focus_depth,
        lens.strength_percent,
        cancel,
    )
    .map_err(|error| match error {
        // 暂态：命令/读回失败与预算争用可按原票重试；硬超限/设备不可用/形状不可重试。
        crate::LensExecError::Cancelled => ExecError::Cancelled,
        crate::LensExecError::Backend => ExecError::Composition("lens_backend_retryable"),
        crate::LensExecError::Contended => ExecError::Composition("lens_contended"),
        crate::LensExecError::OverLimit => ExecError::Composition("lens_over_limit"),
        crate::LensExecError::Unavailable => ExecError::Composition("lens_unavailable"),
        crate::LensExecError::Shape => ExecError::Composition("lens_shape"),
    })?;
    if stopped() {
        return Err(ExecError::Cancelled);
    }
    Ok(())
}

/// C21 · 带镜头虚化的完整 O 格生产者：照片帧 → 深度虚化（P=O 语义）→ 合成 → 胶片 → 取样。
///
/// 深度栅格是规范 518×392 相对逆深度；按 O 格坐标等比映射到深度格采样（首发 P=O，
/// 照片层放置缩放的散景比例跟随 O 格，与 D3 一致）。无有效深度的接收点旁路该点。
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    reason = "与既有完整 O 格生产者共用同源参数；O→深度格的坐标换算受有界尺寸钳制"
)]
pub(crate) fn execute_lens_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    has_composition: bool,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<WorkingImage, ExecError> {
    let stopped = || cancel.is_some_and(|f| f());
    if stopped() {
        return Err(ExecError::Cancelled);
    }
    let lens = composition
        .lens
        .as_ref()
        .ok_or(ExecError::Composition("lens_object"))?;
    // 1) 完整 O 格照片帧（与胶片路径同源；主体裁切在 S 阶段先乘 alpha）。
    let mut o_frame = {
        let cut_input = composition.subject_cut_input(input)?;
        let input = cut_input.as_ref();
        execute_with(
            input,
            composition,
            &RenderTarget::Full,
            max_pixels,
            SampleStage::of(plan.config()),
            stages,
        )?
    };
    crate::lens_metrics::prefix_builds();
    // 2-3) 深度场 + 深度虚化（颜色线性域；合成前）。
    let (ow, oh) = (o_frame.width(), o_frame.height());
    if ow == 0 || oh == 0 {
        return Err(ExecError::Composition("lens_frame"));
    }
    apply_lens_core(o_frame.as_slice_mut(), ow, oh, lens, cancel)?;
    if stopped() {
        return Err(ExecError::Cancelled);
    }
    // 4) O 格合成（可选）。
    if has_composition {
        composition.compose_on_o_grid(o_frame.as_slice_mut(), ow, oh)?;
    }
    // 5) 胶片 + 目标取样（统一尾部）。
    sample_o_to_target(
        o_frame,
        &plan.target,
        composition.film.as_ref(),
        composition.effect_ops.as_ref(),
    )
}

/// V3-21 · 完整 O 格生产者：景深 → 动态模糊 → 合成 → 胶片 → 目标取样。
///
/// 两份模糊都在照片层放置之前、完整照片格上顺序求值；手工景深与仅动态模糊不构造
/// 假深度。自动景深用随方案绑定的深度栅格（复用 `photo_blur_depth`）。预览与导出
/// 都消费这一个生产者，保证两项次序、尺度与透明语义只有一处。
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "与既有分派共用同源参数；两步求值+合成+尾部共用一个生产者，拆开反而破坏同源；坐标换算受有界尺寸钳制"
)]
fn execute_photo_blur_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    has_composition: bool,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<WorkingImage, ExecError> {
    let stopped = || cancel.is_some_and(|f| f());
    if stopped() {
        return Err(ExecError::Cancelled);
    }
    let ops = composition
        .photo_blur
        .as_ref()
        .ok_or(ExecError::Composition("photo_blur.ops"))?;
    // V4-15/8：完整照片格 P(=O) 到源图 S 的同一映射（构图/翻转/透视/裁剪 + 形变反查）。
    let bounds = (input.width(), input.height());
    let geometry = composition.geometry(bounds)?;
    let full = (geometry.output().width, geometry.output().height);
    if full.0 == 0 || full.1 == 0 {
        return Err(ExecError::Composition("photo_blur.frame"));
    }
    let stage = SampleStage::of(plan.config());
    let deform = crate::DeformField::with_ranges(stage.warp, stage.refine, stage.refine_ranges)
        .map_err(|_| ExecError::Warp(crate::WarpError::NotInvertible))?;
    let warp = if deform.is_effective() {
        Some(&deform)
    } else {
        None
    };
    // V4-15/13：交互预览在进入模糊算子前按预算工作格缩小完整照片格，保持完整邻域；
    // 深度、模糊半径、范围与覆盖按同一源图映射重投影。未设置时仍走完整成片网格。
    let work_box = if matches!(plan.target, RenderTarget::Full) {
        None
    } else {
        plan.photo_blur_work_box().filter(|&(w, h)| w > 0 && h > 0)
    };
    let frame_target = work_box.map_or(RenderTarget::Full, |(w, h)| RenderTarget::Fit {
        width: w,
        height: h,
    });
    // 1) 完整 O 格照片帧（或工作格帧；与胶片/lens 路径同源，含主体裁切）。
    let mut o_frame = {
        let cut_input = composition.subject_cut_input(input)?;
        let input = cut_input.as_ref();
        execute_with(
            input,
            composition,
            &frame_target,
            max_pixels,
            SampleStage::of(plan.config()),
            stages,
        )?
    };
    let (ow, oh) = (o_frame.width(), o_frame.height());
    if ow == 0 || oh == 0 {
        return Err(ExecError::Composition("photo_blur.frame"));
    }
    // V4-15/11：修正解释下旧镜头虚化先于拖影；未采用的手工景深保持待采用（不参与）。
    let lead_lens = ops.corrected
        && composition
            .lens
            .as_ref()
            .is_some_and(crate::LensOps::is_effective);
    if lead_lens {
        let lens = composition
            .lens
            .as_ref()
            .ok_or(ExecError::Composition("lens_object"))?;
        crate::lens_metrics::prefix_builds();
        apply_lens_core(o_frame.as_slice_mut(), ow, oh, lens, cancel)?;
        if stopped() {
            return Err(ExecError::Cancelled);
        }
    }
    let pixels = ow as usize * oh as usize;
    let ratio_x = f64::from(full.0) / f64::from(ow);
    let ratio_y = f64::from(full.1) / f64::from(oh);
    let source_at = |x: usize, y: usize| -> (f32, f32) {
        // 工作格像素中心对应完整成片格的连续坐标，再按同一几何与形变反查源图。
        let w = geometry.output_point_to_source(Point::new(
            (x as f64 + 0.5) * ratio_x,
            (y as f64 + 0.5) * ratio_y,
        ));
        let s = warp.map_or(w, |field| field.try_inverse(w).unwrap_or(w));
        (s.x as f32, s.y as f32)
    };
    let field_source = crate::BlurFieldSource {
        source_at: &source_at,
        range_bindings: &composition.range_bindings,
    };

    // 2) 景深：自动来源时按源图映射采样深度栅格；手工来源用全 -1（保持清楚）。
    //    修正解释且旧镜头虚化生效时，景深子项保持待采用、不参与本帧。
    if let Some(params) = ops.dof
        && !lead_lens
    {
        let mut depth = vec![-1.0f32; pixels];
        if ops.needs_depth() {
            let lens = composition
                .photo_blur_depth
                .as_ref()
                .ok_or(ExecError::Composition("photo_blur.depth_missing"))?;
            if !lens.is_effective() {
                return Err(ExecError::Composition("photo_blur.depth_missing"));
            }
            let rect_w = f32::from(u16::try_from(lens.rect.width()).unwrap_or(u16::MAX));
            let rect_h = f32::from(u16::try_from(lens.rect.height()).unwrap_or(u16::MAX));
            let src_w = f32::from(u16::try_from(bounds.0).unwrap_or(u16::MAX));
            let src_h = f32::from(u16::try_from(bounds.1).unwrap_or(u16::MAX));
            for y in 0..oh as usize {
                if y.is_multiple_of(64) && stopped() {
                    return Err(ExecError::Cancelled);
                }
                for x in 0..ow as usize {
                    let (sx, sy) = source_at(x, y);
                    let nx = if src_w > 0.0 {
                        (sx / src_w).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let ny = if src_h > 0.0 {
                        (sy / src_h).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let gx = lens.rect.x0 as f32 + nx * rect_w;
                    let gy = lens.rect.y0 as f32 + ny * rect_h;
                    if let Some(d) = crate::sample_depth_grid(&lens.raster, lens.rect, gx, gy, 0.5)
                    {
                        depth[y * ow as usize + x] = d;
                    }
                }
            }
        }
        let (weights, depth, range, protection) =
            ops.build_dof_fields(ow, oh, &depth, &field_source);
        let fields = crate::DofFields {
            weights: &weights,
            depth: &depth,
            range: &range,
            protection: &protection,
        };
        crate::apply_depth_of_field_with_cancel(
            o_frame.as_slice_mut(),
            ow,
            oh,
            &fields,
            &params,
            cancel,
        )
        .map_err(|error| match error {
            crate::PhotoBlurError::Cancelled => ExecError::Cancelled,
            _ => ExecError::Composition("photo_blur.dof"),
        })?;
    }
    if stopped() {
        return Err(ExecError::Cancelled);
    }

    // 3) 动态模糊：范围/保护场按源图映射求值，作用在全图或局部画入处。
    if let Some(params) = ops.motion {
        let (range, protection) = ops.build_motion_fields(ow, oh, &field_source);
        let fields = crate::MotionFields {
            range: &range,
            protection: &protection,
        };
        crate::apply_motion_blur_with_cancel(
            o_frame.as_slice_mut(),
            ow,
            oh,
            &fields,
            &params,
            cancel,
        )
        .map_err(|error| match error {
            crate::PhotoBlurError::Cancelled => ExecError::Cancelled,
            _ => ExecError::Composition("photo_blur.motion"),
        })?;
    }
    if stopped() {
        return Err(ExecError::Cancelled);
    }

    // 4) O 格合成（可选）。
    if has_composition {
        composition.compose_on_o_grid(o_frame.as_slice_mut(), ow, oh)?;
    }
    // 5) 胶片 + 目标取样（统一尾部，与 lens/film 路径同源）。
    // V4-15/13：工作格上裁后光效的象素半径/颗粒块径按同一比例缩格，避免预览与成片幅宽不一致。
    if work_box.is_some() && !matches!(plan.target, RenderTarget::Full) {
        let scale =
            (f64::from(ow) / f64::from(full.0)).min(f64::from(oh) / f64::from(full.1)) as f32;
        let scaled_effects = composition
            .effect_ops
            .as_ref()
            .map(|effects| effects.scaled_to_grid(scale));
        sample_scaled_o_to_target(
            o_frame,
            full,
            &plan.target,
            composition.film.as_ref(),
            scaled_effects.as_ref().or(composition.effect_ops.as_ref()),
        )
    } else {
        sample_o_to_target(
            o_frame,
            &plan.target,
            composition.film.as_ref(),
            composition.effect_ops.as_ref(),
        )
    }
}

/// C20 · 完整 O 格生产者：在成片网格上得到照片帧（可选合成），施加胶片效果后取样。
///
/// 准确 Fit、100% 区域、比较与 Full 都消费这一个生产者，保证效果次序／尺度／透明语义
/// 只有一处。形变走 `execute_with` 的反投取样，因此这里天然兼容非零构图角。
#[allow(clippy::too_many_arguments, reason = "与既有分派共用同源参数")]
fn execute_film_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    has_composition: bool,
) -> Result<WorkingImage, ExecError> {
    // V4-14/6：ROI（100%/自定倍率）与分带共用同一份带 halo 的扩张求值，
    // 再裁回实际请求区域，不再为单个预览区域物化整幅 O 格邻域临时量。
    let frame = composition
        .geometry((input.width(), input.height()))?
        .output();
    match plan.target {
        RenderTarget::Region(region) => {
            validate_region(region, (frame.width, frame.height))?;
            let band = execute_film_band(
                composition,
                input,
                region.y,
                region.height,
                SampleStage::of(plan.config()),
                stages,
            )?;
            return crop_band_x(&band, region.x, region.width);
        }
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => {
            validate_region(region, (frame.width, frame.height))?;
            if width == 0 || height == 0 {
                return Err(ExecError::RegionOutside {
                    region,
                    bounds: (frame.width, frame.height),
                });
            }
            let band = execute_film_band(
                composition,
                input,
                region.y,
                region.height,
                SampleStage::of(plan.config()),
                stages,
            )?;
            let cropped = crop_band_x(&band, region.x, region.width)?;
            let base = (cropped.width(), cropped.height());
            let local = LocalOps::compile_with_all(&[], base, &[], &[], None)
                .map_err(ExecError::Analysis)?;
            let window = PixelRegion {
                x: 0,
                y: 0,
                width: region.width,
                height: region.height,
            };
            return scale_window(&cropped, window, (width, height), &local, SampleStage::NONE);
        }
        RenderTarget::Full | RenderTarget::Fit { .. } => {}
    }
    // 1) 完整 O 格照片帧（Full 目标、无目标缩放）。主体裁切仍在 S 阶段先乘 alpha。
    let cut_input = composition.subject_cut_input(input)?;
    let input = cut_input.as_ref();
    let mut o_frame = execute_with(
        input,
        composition,
        &RenderTarget::Full,
        max_pixels,
        SampleStage::of(plan.config()),
        stages,
    )?;
    // 2) O 格合成（可选）。
    if has_composition {
        let (ow, oh) = (o_frame.width(), o_frame.height());
        composition.compose_on_o_grid(o_frame.as_slice_mut(), ow, oh)?;
    }
    // 3) 胶片 + 目标取样（复用 C19 的统一尾部）。
    sample_o_to_target(
        o_frame,
        &plan.target,
        composition.film.as_ref(),
        composition.effect_ops.as_ref(),
    )
}

/// 从整宽 O 带裁出 `[x, x + width)` 的紧凑浮点区域。
fn crop_band_x(band: &WorkingImage, x: u32, width: u32) -> Result<WorkingImage, ExecError> {
    let height = band.height();
    let row = width as usize * 4;
    let stride = band.stride();
    let src = band.as_slice();
    let start_col = x as usize * 4;
    let mut out = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        let base = y * stride + start_col;
        out.extend_from_slice(&src[base..base + row]);
    }
    WorkingImage::from_samples(width, height, row, out).map_err(|_| ExecError::Overflow)
}

/// C20 · 原尺寸分带施加胶片：按辉光半径向上下扩张读行，跨带 halo 补齐后再裁回目标带。
///
/// 颗粒相位与辉光取样都按全局 O 坐标求值，块边不当图边；不物化整幅效果临时量。
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "与既有分带执行共用同源参数；halo 扩张、点效果与共享邻域按同一顺序内联"
)]
fn execute_film_band(
    composition: &Composition,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    let bounds = (input.width(), input.height());
    let frame = composition.geometry(bounds)?.output();
    let outside = rows == 0
        || first_row >= frame.height
        || first_row
            .checked_add(rows)
            .is_none_or(|end| end > frame.height);
    if outside {
        return Err(ExecError::RegionOutside {
            region: PixelRegion {
                x: 0,
                y: first_row,
                width: frame.width,
                height: rows,
            },
            bounds: (frame.width, frame.height),
        });
    }
    // V3-20：无胶片但有构图后光效时也可走本带路径；film 为可选。
    let empty_film = crate::FilmOps {
        texture: None,
        glow: None,
        grain: None,
    };
    let film_ops = composition.film.as_ref().unwrap_or(&empty_film);
    // 辉光与共享邻域（柔焦+扩展辉光）按累积半径扩张读行，质感与颗粒不扩。
    let film_halo = if film_ops.glow.is_some() {
        crate::glow_radius(frame.width, frame.height)
    } else {
        0
    };
    let halo = film_halo.max(
        composition
            .effect_ops
            .as_ref()
            .map_or(0, crate::EffectOps::neighborhood_halo),
    );
    let read_y0 = first_row.saturating_sub(halo);
    let read_y1 = first_row
        .checked_add(rows)
        .and_then(|end| end.checked_add(halo))
        .unwrap_or(frame.height)
        .min(frame.height);
    let read_rows = read_y1 - read_y0;
    // 主体裁切在 S 阶段乘 alpha（克隆，不污染缓存）。
    let cut_input;
    let input = if let Some(binding) = composition.composition.as_ref()
        && !binding.is_empty()
        && binding.stack.enabled
        && let Some(subject) = binding.subject.as_ref()
    {
        cut_input = {
            let mut copy = input.try_clone().map_err(|_| ExecError::Overflow)?;
            let pixels = input.width() as usize * input.height() as usize;
            let samples = copy.as_slice_mut();
            let width = input.width();
            for index in 0..pixels {
                let x = u32::try_from(index).unwrap_or(u32::MAX) % width;
                let y = u32::try_from(index).unwrap_or(u32::MAX) / width;
                samples[index * 4 + 3] = subject_cutout_mul(samples[index * 4 + 3], subject, x, y);
            }
            copy
        };
        &cut_input
    } else {
        input
    };
    let mut band =
        execute_placed_o_rows(input, composition, frame, read_y0, read_rows, stage, stages)?;
    // 胶片按全局 O 原点施加；halo 行只用于邻域卷积，不进入结果。
    crate::apply_film_at(
        band.as_slice_mut(),
        frame.width,
        read_rows,
        frame.width,
        frame.height,
        film_ops,
        0,
        read_y0,
    )
    .map_err(|_| ExecError::Film)?;
    // V4-14/6：在带 halo 的扩张带上按全局 O 坐标施加点效果与共享邻域，
    // 再裁回目标带；与整幅路径逐像素同源，带边不当图边。
    if let Some(effects) = composition.effect_ops.as_ref() {
        apply_effect_points(
            band.as_slice_mut(),
            frame.width,
            read_rows,
            effects,
            0,
            read_y0,
            frame.width,
            frame.height,
        );
        if effects.has_neighborhood() {
            crate::creative_style::apply_creative_neighborhood(
                band.as_slice_mut(),
                frame.width,
                read_rows,
                read_y0,
                frame.height,
                effects,
            );
        }
    }
    // 裁回目标带：丢弃上方 halo 之前与之后的额外行。按源 stride 逐行拷贝，
    // 使结果成为紧凑连续缓冲，与下游编码约定一致。
    let top = (first_row - read_y0) as usize;
    let stride = band.stride();
    let row_len = frame.width as usize * 4;
    let mut packed = Vec::with_capacity(row_len * rows as usize);
    let source = band.as_slice();
    for row in 0..rows as usize {
        let start = (top + row) * stride;
        packed.extend_from_slice(&source[start..start + row_len]);
    }
    let mut result = WorkingImage::from_samples(frame.width, rows, row_len, packed)
        .map_err(|_| ExecError::Film)?;
    // 颗粒最后按全局 O 坐标施加，分带/缩放不改变颗粒位置。
    if let Some(effects) = composition.effect_ops.as_ref() {
        apply_effect_grain(
            result.as_slice_mut(),
            frame.width,
            rows,
            effects,
            0,
            first_row,
        );
    }
    Ok(result)
}

/// C19 · 带合成栈的执行：主体裁切在 S 阶段作用于照片 alpha，O 网格上按有序层
/// source-over，再按目标取样。为保证 Fit 与限长目标在**合成后**的预乘样点上累积，
/// 先在 O 网格得到照片帧，合成后再套目标；分带／块路径由服务侧按同一配方派生。
#[allow(
    clippy::too_many_arguments,
    reason = "与既有 execute_with 共用同源参数"
)]
fn execute_composed_plan(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    // 主体裁切（仅旧平铺栈）：在 S 样点把已确认覆盖乘到照片 alpha，
    // 颜色算子不改 alpha，故与"颜色计算后乘"逐像素等价。图层树的主体由注入场处理。
    let cut_input = composition.subject_cut_input(input)?;
    let input = cut_input.as_ref();
    // 1) 先在 O 网格得到照片帧（Full 目标 = 构图裁后的整幅，不做目标缩放）。
    let mut o_frame = execute_with(
        input,
        composition,
        &RenderTarget::Full,
        max_pixels,
        SampleStage::of(plan.config()),
        stages,
    )?;
    // 2) O 网格上合成：有生效图层树时走树求值，否则旧栈；两者同源。
    let (ow, oh) = (o_frame.width(), o_frame.height());
    composition.compose_on_o_grid(o_frame.as_slice_mut(), ow, oh)?;
    // 3) C20：若有生效胶片段，在合成后的完整 O 格上按 质感→辉光→颗粒 施加。
    sample_o_to_target(
        o_frame,
        &plan.target,
        composition.film.as_ref(),
        composition.effect_ops.as_ref(),
    )
}

/// C20 · 把完整 O 格（已含合成）按 胶片效果 → 目标取样 交付。
///
/// 胶片在最终画幅格上执行，之后才取样；无生效分量时保持纯取样，与 C19 原路一致。
/// 在完整 O 格上施加构图后点效果。逐像素调用 [`EffectOps::apply_pixel`]，
/// 坐标用全局 O 原点，保证平移/分带/缩放不改变图样。
#[allow(
    clippy::too_many_arguments,
    reason = "带全局原点的逐像素效果施加，参数各司其职"
)]
fn apply_effect_points(
    frame: &mut [f32],
    width: u32,
    height: u32,
    effects: &crate::EffectOps,
    origin_x: u32,
    origin_y: u32,
    full_w: u32,
    full_h: u32,
) {
    let w = width as usize;
    for y in 0..height as usize {
        for x in 0..w {
            let base = (y * w + x) * 4;
            let mut px = [
                frame[base],
                frame[base + 1],
                frame[base + 2],
                frame[base + 3],
            ];
            effects.apply_point_only(
                &mut px,
                origin_x + u32::try_from(x).unwrap_or(u32::MAX),
                origin_y + u32::try_from(y).unwrap_or(u32::MAX),
                full_w,
                full_h,
            );
            frame[base] = px[0];
            frame[base + 1] = px[1];
            frame[base + 2] = px[2];
        }
    }
}

fn apply_effect_grain(
    frame: &mut [f32],
    width: u32,
    height: u32,
    effects: &crate::EffectOps,
    origin_x: u32,
    origin_y: u32,
) {
    let w = width as usize;
    for y in 0..height as usize {
        for x in 0..w {
            let base = (y * w + x) * 4;
            let mut px = [
                frame[base],
                frame[base + 1],
                frame[base + 2],
                frame[base + 3],
            ];
            effects.apply_grain(
                &mut px,
                origin_x + u32::try_from(x).unwrap_or(u32::MAX),
                origin_y + u32::try_from(y).unwrap_or(u32::MAX),
            );
            frame[base..base + 3].copy_from_slice(&px[..3]);
        }
    }
}

/// V4-15/13：在成片网格上施加胶片 → 点效果 → 共享邻域 → 颗粒（整幅与缩尺工作格共用）。
fn apply_o_tail(
    frame: &mut [f32],
    ow: u32,
    oh: u32,
    film: Option<&crate::FilmOps>,
    effect_ops: Option<&crate::EffectOps>,
) -> Result<(), ExecError> {
    if let Some(film) = film
        && !film.is_empty()
    {
        crate::apply_film(frame, ow, oh, film).map_err(|_| ExecError::Film)?;
    }
    // V4-14/6：胶片 → 点效果 → 共享邻域（柔焦 → 扩展辉光）→ 颗粒，整幅与分带同源。
    if let Some(effects) = effect_ops {
        apply_effect_points(frame, ow, oh, effects, 0, 0, ow, oh);
        if effects.has_neighborhood() {
            crate::creative_style::apply_creative_neighborhood(frame, ow, oh, 0, oh, effects);
        }
        apply_effect_grain(frame, ow, oh, effects, 0, 0);
    }
    Ok(())
}

fn sample_o_to_target(
    mut o_frame: WorkingImage,
    target: &RenderTarget,
    film: Option<&crate::FilmOps>,
    effect_ops: Option<&crate::EffectOps>,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = (o_frame.width(), o_frame.height());
    apply_o_tail(o_frame.as_slice_mut(), ow, oh, film, effect_ops)?;
    match *target {
        RenderTarget::Full => Ok(o_frame),
        RenderTarget::Region(region) => {
            let local = LocalOps::compile_with_all(
                &[],
                (o_frame.width(), o_frame.height()),
                &[],
                &[],
                None,
            )
            .map_err(ExecError::Analysis)?;
            take_window(&o_frame, region, &local, SampleStage::NONE)
        }
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => {
            // V3-03/2.1：从成片 O 网格取 region，缩放到物理像素 (width,height)。
            // 复用 Fit 的 area-sampling 算子；local/stage 为空（film 已在上面施加）。
            let base = (o_frame.width(), o_frame.height());
            let local = LocalOps::compile_with_all(&[], base, &[], &[], None)
                .map_err(ExecError::Analysis)?;
            scale_window(&o_frame, region, (width, height), &local, SampleStage::NONE)
        }
        RenderTarget::Fit { width, height } => {
            let base = (o_frame.width(), o_frame.height());
            let out = fit_extent(base, width, height);
            if out == base {
                return Ok(o_frame);
            }
            let local = LocalOps::compile_with_all(&[], base, &[], &[], None)
                .map_err(ExecError::Analysis)?;
            scale_window(
                &o_frame,
                PixelRegion {
                    x: 0,
                    y: 0,
                    width: base.0,
                    height: base.1,
                },
                out,
                &local,
                SampleStage::NONE,
            )
        }
    }
}

/// 把完整成片网格上的区域落到等比工作格：按椭圆比例取最近边界并保证至少一像素。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "区域与工作格受有界尺寸钳制，映射后落在工作格内"
)]
fn map_region_to_work(region: PixelRegion, full: (u32, u32), work: (u32, u32)) -> PixelRegion {
    let edge = |v: u32, from: u32, to: u32| -> u32 {
        let scaled = (f64::from(v) * f64::from(to) / f64::from(from.max(1))).round();
        scaled.clamp(0.0, f64::from(to)) as u32
    };
    let clamp_span = |start: u32, end: u32, limit: u32| -> (u32, u32, u32) {
        if limit == 0 {
            return (0, 0, 0);
        }
        let mut s = start.min(limit - 1);
        let mut e = end.clamp(s + 1, limit);
        if e <= s {
            s = e.saturating_sub(1).min(limit - 1);
            e = (s + 1).min(limit);
        }
        (s, e, e - s)
    };
    let (x, _, width) = clamp_span(
        edge(region.x, full.0, work.0),
        edge(region.x.saturating_add(region.width), full.0, work.0),
        work.0,
    );
    let (y, _, height) = clamp_span(
        edge(region.y, full.1, work.1),
        edge(region.y.saturating_add(region.height), full.1, work.1),
        work.1,
    );
    PixelRegion {
        x,
        y,
        width,
        height,
    }
}

/// V4-15/13：工作格成片帧 → 原目标（适窗/区域/自定倍率），胶片与效果已在工作格施加。
fn sample_scaled_o_to_target(
    mut o_frame: WorkingImage,
    full: (u32, u32),
    target: &RenderTarget,
    film: Option<&crate::FilmOps>,
    effect_ops: Option<&crate::EffectOps>,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = (o_frame.width(), o_frame.height());
    apply_o_tail(o_frame.as_slice_mut(), ow, oh, film, effect_ops)?;
    match *target {
        RenderTarget::Full => Err(ExecError::Composition("photo_blur.work_target")),
        RenderTarget::Fit { width, height } => {
            let out = fit_extent(full, width, height);
            if out == (ow, oh) {
                return Ok(o_frame);
            }
            let local = LocalOps::compile_with_all(&[], (ow, oh), &[], &[], None)
                .map_err(ExecError::Analysis)?;
            scale_window(
                &o_frame,
                PixelRegion {
                    x: 0,
                    y: 0,
                    width: ow,
                    height: oh,
                },
                out,
                &local,
                SampleStage::NONE,
            )
        }
        RenderTarget::Region(region) => {
            validate_region(region, full)?;
            let local = LocalOps::compile_with_all(&[], (ow, oh), &[], &[], None)
                .map_err(ExecError::Analysis)?;
            if (ow, oh) == full {
                return take_window(&o_frame, region, &local, SampleStage::NONE);
            }
            let mapped = map_region_to_work(region, full, (ow, oh));
            scale_window(
                &o_frame,
                mapped,
                (region.width, region.height),
                &local,
                SampleStage::NONE,
            )
        }
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => {
            validate_region(region, full)?;
            let local = LocalOps::compile_with_all(&[], (ow, oh), &[], &[], None)
                .map_err(ExecError::Analysis)?;
            let mapped = map_region_to_work(region, full, (ow, oh));
            scale_window(&o_frame, mapped, (width, height), &local, SampleStage::NONE)
        }
    }
}

/// 分带交付 Full：返回裁后网格中从 `first_row` 起的 `rows` 行（含点算子与质感）。
///
/// 导出用它逐带取片：不物化全幅浮点输出副本，每带只是源块处理后的行，
/// 局部渐变仍按源坐标计算。
///
/// # Errors
///
/// 行范围越出成片网格或执行失败。
pub fn execute_full_band(
    plan: &RenderPlan,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
) -> Result<WorkingImage, ExecError> {
    let stages = SourceStages::of(plan, input);
    execute_full_band_with_stages(plan, input, first_row, rows, stages.as_ref())
}

/// C33 T06 · 每次导出尝试共享的完整散景帧：生产一次，各带只裁行。
#[derive(Debug, Clone)]
pub struct LensSharedFrame {
    pub(crate) image: WorkingImage,
}

impl LensSharedFrame {
    #[must_use]
    pub fn width(&self) -> u32 {
        self.image.width()
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.image.height()
    }

    /// 完整帧的线性 RGBA 样本（只读），供拼接/对照见证。
    #[must_use]
    pub fn as_slice(&self) -> &[f32] {
        self.image.as_slice()
    }
}

/// C33 T06 · 为一个生效散景方案生产一次完整 O 格成片帧（P=O、含合成/胶片/取样）。
///
/// 这是"每项每尝试一个生产者"的唯一生产点：出片循环先调它一次，再对返回的共享帧
/// 逐带调 [`band_from_lens_frame`]；不得再逐带重新走 [`execute_full_band_with_stages`]
/// 的散景回退。调用方须在 plan 里确认散景生效且目标为 Full。
///
/// # Errors
///
/// 无生效散景、尺寸非法、预算不足或后端执行失败。
pub fn produce_lens_shared_frame(
    plan: &RenderPlan,
    input: &WorkingImage,
    stages: Option<&SourceStages<'_>>,
) -> Result<LensSharedFrame, ExecError> {
    produce_lens_shared_frame_with_cancel(plan, input, stages, stages.and_then(|s| s.cancel))
}

/// Full lens production with a request stop flag independent of source stages.
///
/// # Errors
/// The same errors as [`produce_lens_shared_frame`], including cancellation.
pub fn produce_lens_shared_frame_with_cancel(
    plan: &RenderPlan,
    input: &WorkingImage,
    stages: Option<&SourceStages<'_>>,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<LensSharedFrame, ExecError> {
    let composition = Composition::of(plan);
    if !composition
        .lens
        .as_ref()
        .is_some_and(crate::LensOps::is_effective)
    {
        return Err(ExecError::Composition("lens_not_effective"));
    }
    let has_comp = composition
        .composition
        .as_ref()
        .is_some_and(|b| !b.is_empty() && b.stack.enabled);
    crate::lens_metrics::produce_calls();
    let image = execute_lens_plan(
        plan,
        input,
        &composition,
        u64::MAX,
        stages,
        has_comp,
        cancel,
    )?;
    Ok(LensSharedFrame { image })
}

/// V3-21 · 为一个生效景深/动态模糊方案生产一次完整 O 格成片帧。
///
/// 复用 [`LensSharedFrame`] 作为完整帧载体（与 lens 无关，只是"一次生产、逐带裁行"）。
/// 导出循环先调它一次，再对返回帧逐带调 [`band_from_lens_frame`]，保证预览与出片
/// 消费同一配方。
///
/// # Errors
///
/// 无生效模糊、尺寸非法、预算不足或后端执行失败。
pub fn produce_photo_blur_shared_frame(
    plan: &RenderPlan,
    input: &WorkingImage,
    stages: Option<&SourceStages<'_>>,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<LensSharedFrame, ExecError> {
    let composition = Composition::of(plan);
    if composition.photo_blur.is_none() {
        return Err(ExecError::Composition("photo_blur_not_effective"));
    }
    let has_comp = composition
        .composition
        .as_ref()
        .is_some_and(|b| !b.is_empty() && b.stack.enabled);
    let image = execute_photo_blur_plan(
        plan,
        input,
        &composition,
        u64::MAX,
        stages,
        has_comp,
        cancel,
    )?;
    Ok(LensSharedFrame { image })
}

/// C33 T06 · 从共享散景帧裁出一段全局行带；编码器只消费这里的行，不再重算核心。
///
/// # Errors
///
/// 行范围越出帧边界。
pub fn band_from_lens_frame(
    frame: &LensSharedFrame,
    first_row: u32,
    rows: u32,
) -> Result<WorkingImage, ExecError> {
    let (fw, fh) = (frame.image.width(), frame.image.height());
    if first_row >= fh || first_row.checked_add(rows).is_none_or(|end| end > fh) {
        return Err(ExecError::RegionOutside {
            region: PixelRegion {
                x: 0,
                y: first_row,
                width: fw,
                height: rows,
            },
            bounds: (fw, fh),
        });
    }
    let stride = fw as usize * 4;
    let start = first_row as usize * stride;
    let len = rows as usize * stride;
    let band = frame.image.as_slice()[start..start + len].to_vec();
    crate::lens_metrics::band_from_frame();
    WorkingImage::from_samples(fw, rows, stride, band).map_err(|_| ExecError::Overflow)
}

/// 分带交付 Full，但**共用调用方给的一份源阶段配置**。
///
/// PNG 逐带导出用它保证"一次导出只有一份点决策表"：各带的供体与评分结果相同，
/// 不会因为分带边界而让同一点找到不同的供体。
///
/// # Errors
///
/// 行范围越出成片网格或执行失败。
pub fn execute_full_band_with_stages(
    plan: &RenderPlan,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    execute_full_band_with(
        plan,
        SampleStage::of(plan.config()),
        input,
        first_row,
        rows,
        stages,
    )
}

/// V3-22 · 图层树分带回退：旋转边缘/远端取样/柔化/投影跨带无法可靠逐带界定读区，
/// 按设计 §5 复用完整 O 格阶段求值，再按全局坐标裁出本带，保证与整幅同源、无拼缝。
fn execute_tree_band(
    plan: &RenderPlan,
    input: &WorkingImage,
    composition: &Composition,
    first_row: u32,
    rows: u32,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    // 分带始终交付整幅成片行；即使调用方携带区域目标，也先按 Full 求值再按全局坐标裁带。
    crate::lens_metrics::tree_full_recompute();
    let mut full_plan = plan.clone();
    full_plan.target = RenderTarget::Full;
    let full = execute_composed_plan(&full_plan, input, composition, u64::MAX, stages)?;
    let (fw, fh) = (full.width(), full.height());
    if first_row >= fh || first_row.checked_add(rows).is_none_or(|end| end > fh) {
        return Err(ExecError::RegionOutside {
            region: PixelRegion {
                x: 0,
                y: first_row,
                width: fw,
                height: rows,
            },
            bounds: (fw, fh),
        });
    }
    let stride = fw as usize * 4;
    let start = first_row as usize * stride;
    let band = full.as_slice()[start..start + rows as usize * stride].to_vec();
    WorkingImage::from_samples(fw, rows, stride, band).map_err(|_| ExecError::Overflow)
}

#[allow(clippy::too_many_lines, reason = "分带分派集中列出各整图生产者回退")]
fn execute_full_band_with(
    plan: &RenderPlan,
    stage: SampleStage<'_>,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    // C20：生效胶片段先于 C19 合成整图分派；分带消费同一 O 生产者。
    let composition = Composition::of(plan);
    // V3-25：生成段跨带按完整 O 帧求值后按全局坐标裁带，保证与整幅同源无拼缝。
    if composition.generative_active() {
        let mut full_plan = plan.clone();
        full_plan.target = RenderTarget::Full;
        let full = execute_generative_plan(
            &full_plan,
            input,
            &composition,
            u64::MAX,
            stages,
            stages.and_then(|s| s.cancel),
        )?;
        let (fw, fh) = (full.width(), full.height());
        if first_row >= fh || first_row.checked_add(rows).is_none_or(|end| end > fh) {
            return Err(ExecError::RegionOutside {
                region: PixelRegion {
                    x: 0,
                    y: first_row,
                    width: fw,
                    height: rows,
                },
                bounds: (fw, fh),
            });
        }
        let stride = fw as usize * 4;
        let start = first_row as usize * stride;
        let band = full.as_slice()[start..start + rows as usize * stride].to_vec();
        return WorkingImage::from_samples(fw, rows, stride, band).map_err(|_| ExecError::Overflow);
    }
    // V3-22：图层树跨带需完整阶段，走整图求值再裁带（下方 helper）。
    if composition
        .layer_tree
        .as_ref()
        .is_some_and(crate::LayerTreeBinding::is_effective)
    {
        return execute_tree_band(plan, input, &composition, first_row, rows, stages);
    }
    // C21：生效镜头虚化先在完整 O 格上执行（P=O 语义），再按全局坐标裁本带。
    // 这是分带对虚化的语义正确回退（不物化跨带 halo 复用）；域内性能由 C21 域证据管。
    if composition
        .lens
        .as_ref()
        .is_some_and(crate::LensOps::is_effective)
    {
        // 旧回退：每带重做完整散景。新出片生产者（produce_lens_shared_frame +
        // band_from_lens_frame）不应走这里；见证计数用于证明该回退在共用生产者下为 0。
        crate::lens_metrics::full_recompute();
        let _ = stage;
        let has_comp = composition
            .composition
            .as_ref()
            .is_some_and(|b| !b.is_empty() && b.stack.enabled);
        let full = execute_lens_plan(
            plan,
            input,
            &composition,
            u64::MAX,
            stages,
            has_comp,
            stages.and_then(|s| s.cancel),
        )?;
        let (fw, fh) = (full.width(), full.height());
        if first_row >= fh || first_row.checked_add(rows).is_none_or(|end| end > fh) {
            return Err(ExecError::RegionOutside {
                region: PixelRegion {
                    x: 0,
                    y: first_row,
                    width: fw,
                    height: rows,
                },
                bounds: (fw, fh),
            });
        }
        let stride = fw as usize * 4;
        let start = first_row as usize * stride;
        let len = rows as usize * stride;
        let band = full.as_slice()[start..start + len].to_vec();
        return WorkingImage::from_samples(fw, rows, stride, band).map_err(|_| ExecError::Overflow);
    }
    let has_film = composition.film.is_some_and(|film| !film.is_empty());
    let has_effects = composition
        .effect_ops
        .as_ref()
        .is_some_and(|ops| !ops.is_empty());
    if has_film || has_effects {
        return execute_film_band(&composition, input, first_row, rows, stage, stages);
    }
    // C19：合成启用时走分带合成路径：主体裁切在 S 样点乘到照片 alpha，再对本带做
    // 有序层 source-over；层变换按全局 O 坐标求值，块边不当图边，不物化整图。
    if let Some(binding) = composition.composition.as_ref()
        && !binding.is_empty()
        && binding.stack.enabled
        && plan.recipe().steps().contains(&PlanStep::CompositionLayers)
    {
        return execute_composed_band(plan, &composition, input, first_row, rows, stage, stages);
    }
    let bounds = (input.width(), input.height());
    // 成片网格随构图角变化：转 90° 后宽高互换，细转后按 G 的尺寸
    let frame = Composition::of(plan).geometry(bounds)?.output();
    let outside = rows == 0
        || first_row >= frame.height
        || first_row
            .checked_add(rows)
            .is_none_or(|end| end > frame.height);
    if outside {
        return Err(ExecError::RegionOutside {
            region: PixelRegion {
                x: 0,
                y: first_row,
                width: frame.width,
                height: rows,
            },
            bounds: (frame.width, frame.height),
        });
    }
    execute_with(
        input,
        &Composition::of(plan),
        &RenderTarget::Region(PixelRegion {
            x: 0,
            y: first_row,
            width: frame.width,
            height: rows,
        }),
        u64::MAX,
        stage,
        stages,
    )
}

/// C19 · 原尺寸分带的合成执行：裁切覆盖乘到照片 alpha（克隆工作图，不污染缓存），
/// 取本带后按全局 O 坐标做有序层合成。分带之间不物化整张合成图。
#[allow(clippy::too_many_arguments, reason = "与既有分带执行共用同源参数")]
fn execute_composed_band(
    plan: &RenderPlan,
    composition: &Composition,
    input: &WorkingImage,
    first_row: u32,
    rows: u32,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    let binding = composition
        .composition
        .as_ref()
        .ok_or(ExecError::Composition("composition.missing_binding"))?;
    let cut_input;
    let input = if let Some(subject) = binding.subject.as_ref() {
        cut_input = {
            let mut copy = input.try_clone().map_err(|_| ExecError::Overflow)?;
            let width = input.width();
            let pixels = width as usize * input.height() as usize;
            let samples = copy.as_slice_mut();
            for index in 0..pixels {
                let x = u32::try_from(index).unwrap_or(u32::MAX) % width;
                let y = u32::try_from(index).unwrap_or(u32::MAX) / width;
                samples[index * 4 + 3] = subject_cutout_mul(samples[index * 4 + 3], subject, x, y);
            }
            copy
        };
        &cut_input
    } else {
        input
    };
    let bounds = (input.width(), input.height());
    let frame = composition.geometry(bounds)?.output();
    let outside = rows == 0
        || first_row >= frame.height
        || first_row
            .checked_add(rows)
            .is_none_or(|end| end > frame.height);
    if outside {
        return Err(ExecError::RegionOutside {
            region: PixelRegion {
                x: 0,
                y: first_row,
                width: frame.width,
                height: rows,
            },
            bounds: (frame.width, frame.height),
        });
    }
    let _ = plan;
    execute_placed_o_rows(input, composition, frame, first_row, rows, stage, stages)
}

/// Fetch the phase-correct photo samples required by this destination strip.
/// The renderer already reads its own source-stage/warp footprint for the
/// selected O region. Placement adds only its inverse-mapped O rows, not the
/// whole image or a second lens render. Film callers pass their expanded halo.
fn execute_placed_o_rows(
    input: &WorkingImage,
    composition: &Composition,
    frame: Extent,
    first_row: u32,
    rows: u32,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    let render = |y, h| {
        execute_with(
            input,
            composition,
            &RenderTarget::Region(PixelRegion {
                x: 0,
                y,
                width: frame.width,
                height: h,
            }),
            u64::MAX,
            stage,
            stages,
        )
    };
    let Some(binding) = composition
        .composition
        .as_ref()
        .filter(|b| b.stack.enabled && !b.is_empty())
    else {
        return render(first_row, rows);
    };
    if let Some(placement) = crate::composition::photo_placement(binding) {
        let read = crate::composition::photo_source_rows(
            frame.width,
            frame.height,
            first_row,
            rows,
            placement,
        );
        let photo = read
            .map(|r| render(r.start, r.end - r.start).map(|p| (p, r.start)))
            .transpose()?;
        let len =
            crate::work::estimate_bytes(frame.width, rows).map_err(|_| ExecError::Overflow)? / 4;
        let stride = frame.width as usize * 4;
        let mut band = WorkingImage::from_samples(frame.width, rows, stride, vec![0.0; len])
            .map_err(|_| ExecError::Overflow)?;
        crate::composition::compose_with_photo_rows(
            band.as_slice_mut(),
            frame.width,
            frame.height,
            first_row,
            binding,
            photo.as_ref().map(|(p, y)| (p.as_slice(), *y)),
        )
        .map_err(ExecError::Composition)?;
        return Ok(band);
    }
    let mut band = render(first_row, rows)?;
    crate::composition::compose_stack_on_o_band(
        band.as_slice_mut(),
        frame.width,
        frame.height,
        first_row,
        binding,
    )
    .map_err(ExecError::Composition)?;
    Ok(band)
}

#[inline]
fn subject_cutout_mul(alpha: f32, subject: &crate::SubjectCutout, x: u32, y: u32) -> f32 {
    (alpha * subject.weight_at_pixel(x, y)).clamp(0.0, 1.0)
}

/// 带构图配方的执行。
///
/// # Errors
///
/// 见 [`execute`]。
pub fn execute_composed(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
) -> Result<WorkingImage, ExecError> {
    execute_composed_with_gain(input, composition, target, max_pixels, None)
}

/// 带白平衡增益的执行：普通图的校色发生在取样之前、局部渐变之前。
fn execute_composed_with_gain(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
    point: Option<PointOps>,
) -> Result<WorkingImage, ExecError> {
    execute_with(
        input,
        composition,
        target,
        max_pixels,
        SampleStage {
            point,
            luma_curve: None,
            curves: None,
            mix: None,
            split: None,
            grading: None,
            mono: None,
            external: None,
            composite: None,
            local_lut: None,
            color_ops: None,
            warp: None,
            refine: None,
            refine_ranges: &[],
            skin_protection: None,
            #[cfg(test)]
            probe: None,
        },
        None,
    )
}

/// 带点算子与源阶段的执行；源阶段不为空时走源块路径，上下游都只认这份计划。
fn execute_with(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    execute_with_units(input, composition, target, max_pixels, stage, stages, None)
}

#[allow(
    clippy::too_many_arguments,
    reason = "执行目标与额度档和既有算子阶段独立"
)]
#[allow(
    clippy::manual_option_as_slice,
    reason = "Option<&Binding> 需转成 &[&Binding] 或空切片，现有写法跨编译器稳定"
)]
#[allow(
    clippy::too_many_lines,
    reason = "V3-03/2.1：新增 Scaled 目标的两个取样分支后超过 100 行，四目标共用同一份执行入口"
)]
fn execute_with_units(
    input: &WorkingImage,
    composition: &Composition,
    target: &RenderTarget,
    max_pixels: u64,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
    units: Option<Extent>,
) -> Result<WorkingImage, ExecError> {
    let bounds = (input.width(), input.height());
    // 局部算子编译一次：索引按源足迹建，预览与导出、各目标共用同一份权重。
    // 带分析绑定时先核对实际工作图尺寸，不符就拒绝，不把结果改挂到新键上。
    let manual = crate::manual_mask::CompiledMasks::compile(
        composition.manual_masks.as_ref(),
        &composition.range_bindings,
    );
    let local = if composition.person.is_some() || !composition.auto_masks.is_empty() {
        LocalOps::compile_with_all(
            &composition.local_regions,
            bounds,
            composition
                .person
                .as_ref()
                .map_or(&[][..], std::slice::from_ref),
            &composition.auto_masks,
            composition.analysis.as_ref(),
        )
        .map_err(ExecError::Analysis)?
    } else {
        LocalOps::compile_with_analysis(
            &composition.local_regions,
            bounds,
            composition.analysis.as_ref(),
        )
        .map_err(ExecError::Analysis)?
    }
    .with_masks(manual, composition.monochrome);
    // C16/V3-17：形变对象与形变段在 plan 编译入口已校验，这里重编译只为拿到查询场；
    // 失败只可能是内部不一致，明确报错而不是静默丢掉形变。旧槽与新段合成一个反查场。
    let deform = crate::DeformField::with_ranges(stage.warp, stage.refine, stage.refine_ranges)
        .map_err(|_| ExecError::Warp(crate::WarpError::NotInvertible))?;
    let warp = if deform.is_effective() {
        Some(&deform)
    } else {
        None
    };
    // 有构图角、构图扩展段或形变时走反投取样路径：S 上的算子先做完，再按 O/W 像素中心反查源点。
    // V3-07：非中性 frame_extras（翻转/透视/缩放/位移）必须走这条路径，不能落进 1:1 快路，
    // 否则变换被丢弃、空白区被当成原图内容。
    // 形变必须走双线性重采样，不能复用 1:1 零拷贝快路。
    if !composition.framing.is_neutral() || composition.frame_extras.is_some() || warp.is_some() {
        return execute_rotated(
            input,
            composition,
            &local,
            target,
            max_pixels,
            stage,
            stages,
            warp,
            units,
        );
    }
    // 1) 裁剪：定义成片网格。无裁剪时成片就是整张源。
    let frame = composed_frame(composition.crop, bounds)?;
    // 无裁剪、无渐变、无校色且无质感时保持 C03 的零拷贝快路（V11/V12 的既有断言不受影响）
    if composition.is_identity() && local.is_empty() && stage.is_empty() && stages.is_none() {
        match target {
            RenderTarget::Full => {
                require_budget(bounds, max_pixels)?;
                return input.try_clone().map_err(|_| ExecError::Overflow);
            }
            RenderTarget::Region(region) => {
                validate_region(*region, bounds)?;
                require_budget((region.width, region.height), max_pixels)?;
                return take_window(input, *region, &local, SampleStage::NONE);
            }
            RenderTarget::Scaled {
                region,
                width,
                height,
            } => {
                validate_region(*region, bounds)?;
                require_budget((*width, *height), max_pixels)?;
                return scale_window(input, *region, (*width, *height), &local, SampleStage::NONE);
            }
            RenderTarget::Fit { width, height } => {
                let out = fit_extent(bounds, *width, *height);
                if out == bounds {
                    require_budget(bounds, max_pixels)?;
                    return input.try_clone().map_err(|_| ExecError::Overflow);
                }
                require_budget(out, max_pixels)?;
                return scale_window(input, frame, out, &local, SampleStage::NONE);
            }
        }
    }
    match target {
        RenderTarget::Full => {
            require_budget((frame.width, frame.height), max_pixels)?;
            match stages {
                Some(stages) => take_window_detail(input, frame, &local, stage, stages),
                None => take_window(input, frame, &local, stage),
            }
        }
        RenderTarget::Region(region) => {
            // 区域按**裁后**网格校验，再平移回源网格
            validate_region(*region, (frame.width, frame.height))?;
            let in_source = PixelRegion {
                x: frame.x + region.x,
                y: frame.y + region.y,
                width: region.width,
                height: region.height,
            };
            require_budget((region.width, region.height), max_pixels)?;
            match stages {
                Some(stages) => take_window_detail(input, in_source, &local, stage, stages),
                None => take_window(input, in_source, &local, stage),
            }
        }
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => {
            // O 网格区域先校验再平移回源网格，与 Region 同口径；再按目标尺寸缩放。
            validate_region(*region, (frame.width, frame.height))?;
            let in_source = PixelRegion {
                x: frame.x + region.x,
                y: frame.y + region.y,
                width: region.width,
                height: region.height,
            };
            require_budget((*width, *height), max_pixels)?;
            match stages {
                Some(stages) => {
                    scale_window_detail(input, in_source, (*width, *height), &local, stage, stages)
                }
                None => scale_window(input, in_source, (*width, *height), &local, stage),
            }
        }
        RenderTarget::Fit { width, height } => {
            let base = (frame.width, frame.height);
            let out = fit_extent(base, *width, *height);
            if out == base {
                require_budget(base, max_pixels)?;
                return match stages {
                    Some(stages) => take_window_detail(input, frame, &local, stage, stages),
                    None => take_window(input, frame, &local, stage),
                };
            }
            require_budget(out, max_pixels)?;
            match stages {
                Some(stages) => scale_window_detail(input, frame, out, &local, stage, stages),
                None => scale_window(input, frame, out, &local, stage),
            }
        }
    }
}

/// 裁剪后的成片网格（源坐标）。
fn composed_frame(crop: Option<CropRect>, bounds: (u32, u32)) -> Result<PixelRegion, ExecError> {
    let Some(crop) = crop else {
        return Ok(PixelRegion {
            x: 0,
            y: 0,
            width: bounds.0,
            height: bounds.1,
        });
    };
    let region = PixelRegion {
        x: crop.x,
        y: crop.y,
        width: crop.width,
        height: crop.height,
    };
    validate_region(region, bounds)?;
    Ok(region)
}

/// 半开区间校验：右／下边界必须严格落在图内。
fn validate_region(region: PixelRegion, bounds: (u32, u32)) -> Result<(), ExecError> {
    let outside = region.width == 0
        || region.height == 0
        || region
            .x
            .checked_add(region.width)
            .is_none_or(|r| r > bounds.0)
        || region
            .y
            .checked_add(region.height)
            .is_none_or(|b| b > bounds.1)
        || region.x >= bounds.0
        || region.y >= bounds.1;
    if outside {
        return Err(ExecError::RegionOutside { region, bounds });
    }
    Ok(())
}

fn require_budget(size: (u32, u32), max_pixels: u64) -> Result<(), ExecError> {
    let pixels = u64::from(size.0)
        .checked_mul(u64::from(size.1))
        .ok_or(ExecError::Overflow)?;
    if pixels > max_pixels {
        return Err(ExecError::OverBudget {
            needed_pixels: pixels,
            limit: max_pixels,
        });
    }
    Ok(())
}

/// 1:1 取片：逐样本照搬（可选点算子、曲线、颜色混合与按源坐标的局部增益），行跨距尾部的填充不参与。
#[allow(
    clippy::too_many_lines,
    reason = "行带并行与串行逐像素共用同一份前置校验与输出布局"
)]
fn take_window(
    input: &WorkingImage,
    region: PixelRegion,
    local: &LocalOps,
    stage: SampleStage<'_>,
) -> Result<WorkingImage, ExecError> {
    let mut output =
        WorkingImage::zeros(region.width, region.height).map_err(|_| ExecError::Overflow)?;
    let stride = output.stride();
    let out = output.as_slice_mut();
    let parallel_eligible = local.is_empty()
        && !local.has_manual_masks()
        && stage.skin_protection.is_none()
        && !stage.is_empty()
        && u64::from(region.width) * u64::from(region.height) >= 150_000;
    if parallel_eligible {
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let rows_total = region.height as usize;
        if threads > 1 && rows_total > 1 {
            let rows_per = rows_total.div_ceil(threads).max(1);
            let src_slice = input.as_slice();
            let input_stride = input.stride();
            let bounds = (input.width(), input.height());
            let rx = region.x as usize;
            let ry = region.y as usize;
            let parallel = std::thread::scope(|scope| {
                let mut handles = Vec::new();
                let mut rest = out;
                let mut row_start = 0usize;
                while row_start < rows_total {
                    let batch_rows = rows_per.min(rows_total - row_start);
                    let (seg, tail) = rest.split_at_mut(batch_rows * stride);
                    rest = tail;
                    handles.push(scope.spawn(move || -> Result<(), ExecError> {
                        for (local_row, dst_row) in seg.chunks_exact_mut(stride).enumerate() {
                            let row = row_start + local_row;
                            let sy = ry + row;
                            let src_start = input_stride * sy + rx * SAMPLES_PER_PIXEL;
                            let src_end = src_start + stride;
                            if src_end > src_slice.len() {
                                return Err(ExecError::RegionOutside { region, bounds });
                            }
                            let src = &src_slice[src_start..src_end];
                            for (col, dst) in dst_row
                                .as_chunks_mut::<SAMPLES_PER_PIXEL>()
                                .0
                                .iter_mut()
                                .enumerate()
                            {
                                let sx = rx + col;
                                let s = &src[col * SAMPLES_PER_PIXEL
                                    ..col * SAMPLES_PER_PIXEL + SAMPLES_PER_PIXEL];
                                let mut rgb = [s[0], s[1], s[2]];
                                let (coord_x, coord_y) = (
                                    u32::try_from(sx).unwrap_or(u32::MAX),
                                    u32::try_from(sy).unwrap_or(u32::MAX),
                                );
                                stage.apply_point_protected(&mut rgb, coord_x, coord_y);
                                stage.apply_color(&mut rgb, coord_x, coord_y)?;
                                dst[0] = rgb[0];
                                dst[1] = rgb[1];
                                dst[2] = rgb[2];
                                dst[3] = s[3];
                            }
                        }
                        Ok(())
                    }));
                    row_start += batch_rows;
                }
                let mut first_error = None;
                for handle in handles {
                    match handle.join() {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            if first_error.is_none() {
                                first_error = Some(error);
                            }
                        }
                        Err(_) => {
                            if first_error.is_none() {
                                first_error = Some(ExecError::Overflow);
                            }
                        }
                    }
                }
                first_error.map_or(Ok(()), Err)
            });
            parallel?;
            return Ok(output);
        }
    }
    for row in 0..region.height as usize {
        // 行号要从区域的 y 起点算起，否则会取到从第 0 行开始的错位切片
        let src_start =
            input.stride() * (region.y as usize + row) + region.x as usize * SAMPLES_PER_PIXEL;
        let src_end = src_start + stride;
        if src_end > input.as_slice().len() {
            return Err(ExecError::RegionOutside {
                region,
                bounds: (input.width(), input.height()),
            });
        }
        let dst_from = row * stride;
        let src = &input.as_slice()[src_start..src_end];
        // FIX09 T01：手动蒙版即使没有旧区/分析消费者也在 `local.masks` 里，
        // `is_empty()` 只看 regions/analysis，不能据此走零拷贝快路，否则
        // Full/Region 与单张导出会丢掉局部曝光（适窗走 scale_window 不受影响）。
        if local.is_empty() && !local.has_manual_masks() && stage.is_empty() {
            out[dst_from..dst_from + stride].copy_from_slice(src);
            continue;
        }
        // 局部增益按**源像素中心**计算：裁剪只是换起点，不得移动权重场
        let sy = region.y as usize + row;
        for (col, dst) in out[dst_from..dst_from + stride]
            .chunks_mut(SAMPLES_PER_PIXEL)
            .enumerate()
        {
            let sx = region.x as usize + col;
            let s = &src[col * SAMPLES_PER_PIXEL..col * SAMPLES_PER_PIXEL + SAMPLES_PER_PIXEL];
            let mut rgb = [s[0], s[1], s[2]];
            stage.apply_point_protected(
                &mut rgb,
                u32::try_from(sx).unwrap_or(u32::MAX),
                u32::try_from(sy).unwrap_or(u32::MAX),
            );
            stage.apply_color(
                &mut rgb,
                u32::try_from(sx).unwrap_or(u32::MAX),
                u32::try_from(sy).unwrap_or(u32::MAX),
            )?;
            // 局部指数取**本步骤入口** RGB 的亮度；权重按源像素中心，裁剪不移动权重场。
            let gain = if local.is_empty() {
                1.0
            } else {
                local.gain_at_pixel(
                    u32::try_from(sx).unwrap_or(u32::MAX),
                    u32::try_from(sy).unwrap_or(u32::MAX),
                    rgb,
                )
            };
            dst[0] = rgb[0] * gain;
            dst[1] = rgb[1] * gain;
            dst[2] = rgb[2] * gain;
            // V3-11：手动蒙版增量叠加（旧区路径逐位不变）。
            if local.has_manual_masks() {
                let mut final_rgb = [dst[0], dst[1], dst[2]];
                local.apply_manual_masks(
                    u32::try_from(sx).unwrap_or(u32::MAX),
                    u32::try_from(sy).unwrap_or(u32::MAX),
                    &mut final_rgb,
                );
                dst[0] = final_rgb[0];
                dst[1] = final_rgb[1];
                dst[2] = final_rgb[2];
            }
            dst[3] = s[3];
        }
    }
    Ok(output)
}

/// 有构图角时的执行（设计 §D4）。
///
/// 三种目标走同一条反投取样器：先把 S 上的算子（点算子、质感、曲线、颜色混合、局部增益）
/// 在一份**源足迹**上做完，再按 O 像素中心反查到 S 取样。
/// - `Full`：内部按 4 MiB 行带切段，逐带取样后拼进成片缓冲，不物化整张旋转中间图；
/// - `Region`：一片；
/// - `Fit`：在 O 上做面积平均，每个 G 像素中心反投一次（先取样、后缩放）。
#[allow(
    clippy::too_many_arguments,
    reason = "三条取样路径共用同一组阶段与形变场参数，拆成结构体会掩盖同源关系"
)]
fn execute_rotated(
    input: &WorkingImage,
    composition: &Composition,
    local: &LocalOps,
    target: &RenderTarget,
    max_pixels: u64,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
    warp: Option<&crate::DeformField<'_>>,
    units: Option<Extent>,
) -> Result<WorkingImage, ExecError> {
    let geometry = composition.geometry((input.width(), input.height()))?;
    let output = geometry.output();
    match target {
        RenderTarget::Full => {
            require_budget((output.width, output.height), max_pixels)?;
            let stride = usize::try_from(u64::from(output.width) * SAMPLES_PER_PIXEL as u64)
                .map_err(|_| ExecError::Overflow)?;
            let mut data = vec![
                0f32;
                stride
                    .checked_mul(usize::try_from(output.height).map_err(|_| ExecError::Overflow)?)
                    .ok_or(ExecError::Overflow)?
            ];
            let band = rotated_band_rows(output.width);
            let mut y = 0u32;
            while y < output.height {
                let rows = band.min(output.height - y);
                let region = PixelRegion {
                    x: 0,
                    y,
                    width: output.width,
                    height: rows,
                };
                let banded = sample_rotated(
                    input, &geometry, region, local, stage, stages, max_pixels, warp,
                )?;
                for row in 0..rows as usize {
                    let from = row * banded.stride();
                    let to = (y as usize + row) * stride;
                    data[to..to + stride].copy_from_slice(&banded.as_slice()[from..from + stride]);
                }
                y += rows;
            }
            WorkingImage::from_samples(output.width, output.height, stride, data)
                .map_err(|_| ExecError::Overflow)
        }
        RenderTarget::Region(region) => {
            validate_region(*region, (output.width, output.height))?;
            require_budget((region.width, region.height), max_pixels)?;
            sample_rotated(
                input, &geometry, *region, local, stage, stages, max_pixels, warp,
            )
        }
        RenderTarget::Scaled {
            region,
            width,
            height,
        } => {
            // V3-03/2.1 旋转构图中间倍率：先在 O 网格按 region 取 1:1（保留所有阶段与形变），
            // 再把结果缩放到目标物理像素。与目标无旋转路径语义一致（先阶段后重采样）。
            validate_region(*region, (output.width, output.height))?;
            require_budget((*width, *height), max_pixels)?;
            let sampled = sample_rotated(
                input, &geometry, *region, local, stage, stages, max_pixels, warp,
            )?;
            let base = (sampled.width(), sampled.height());
            let empty = LocalOps::compile_with_all(&[], base, &[], &[], None)
                .map_err(ExecError::Analysis)?;
            scale_window(
                &sampled,
                PixelRegion {
                    x: 0,
                    y: 0,
                    width: base.0,
                    height: base.1,
                },
                (*width, *height),
                &empty,
                SampleStage::NONE,
            )
        }
        RenderTarget::Fit { width, height } => {
            let out = fit_extent((output.width, output.height), *width, *height);
            require_budget(out, max_pixels)?;
            if out == (output.width, output.height) && warp.is_none() {
                return sample_rotated(
                    input,
                    &geometry,
                    PixelRegion {
                        x: 0,
                        y: 0,
                        width: output.width,
                        height: output.height,
                    },
                    local,
                    stage,
                    stages,
                    max_pixels,
                    warp,
                );
            }
            let units = warp.map(|_| units.unwrap_or_else(|| Extent::new(256, 128)));
            fit_rotated(
                input, &geometry, out, local, stage, stages, max_pixels, warp, units,
            )
        }
    }
}

/// 旋转路径的行带高度：每带成片样本不超过 4 MiB。
fn rotated_band_rows(width: u32) -> u32 {
    let row_bytes = u64::from(width)
        .saturating_mul(SAMPLES_PER_PIXEL as u64 * 4)
        .max(1);
    let rows = (FIT_BAND_BUDGET_BYTES / row_bytes).clamp(1, 1024);
    u32::try_from(rows).unwrap_or(1)
}

/// 把 S 上的一块区域跑完整条逐像素链，得到一块与 `region` 同尺寸的工作值。
///
/// 曲线与颜色混合由调用方放进 [`SampleStage`]；质感走源块路径（内部带 halo），
/// 没有质感时走逐行路径——两条路都只处理这一块，不会波及足迹之外。
fn processed_region(
    input: &WorkingImage,
    region: PixelRegion,
    local: &LocalOps,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
) -> Result<WorkingImage, ExecError> {
    match stages {
        Some(stages) => take_window_detail(input, region, local, stage, stages),
        None => take_window(input, region, local, stage),
    }
}

/// 反投取样的主函数：`region` 在 O 上，取样点落在 S 的源足迹里。
#[allow(
    clippy::too_many_arguments,
    reason = "三条取样路径共用同一组阶段与形变场参数，拆成结构体会掩盖同源关系"
)]
fn sample_rotated(
    input: &WorkingImage,
    geometry: &FrameGeometry,
    region: PixelRegion,
    local: &LocalOps,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
    max_pixels: u64,
    warp: Option<&crate::DeformField<'_>>,
) -> Result<WorkingImage, ExecError> {
    let stride = usize::try_from(u64::from(region.width) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let len = stride
        .checked_mul(usize::try_from(region.height).map_err(|_| ExecError::Overflow)?)
        .ok_or(ExecError::Overflow)?;
    let grid_region = geometry.output_region_to_grid(region);
    let source = (input.width(), input.height());
    let footprint = reprojection_source(geometry, grid_region, warp);
    if let Some(read) = footprint {
        require_budget((read.width, read.height), max_pixels)?;
    }
    let mut out = vec![0f32; len];
    if let Some(footprint) = footprint {
        let processed = processed_region(input, footprint, local, stage, stages)?;
        // 纯 90° 转用整数重排：仅在无形变时一次 tap；形变要求双线性插值。
        let quarter_only = geometry.quarter_only();
        for row in 0..region.height as usize {
            for col in 0..region.width as usize {
                let oy = region.y + u32::try_from(row).map_err(|_| ExecError::Overflow)?;
                let ox = region.x + u32::try_from(col).map_err(|_| ExecError::Overflow)?;
                let w = geometry.output_pixel_center_to_source(ox, oy);
                let px = reproject_pixel(&processed, footprint, source, w, quarter_only, warp)?;
                let dst = row * stride + col * SAMPLES_PER_PIXEL;
                out[dst..dst + SAMPLES_PER_PIXEL].copy_from_slice(&px);
            }
        }
    }
    WorkingImage::from_samples(region.width, region.height, stride, out)
        .map_err(|_| ExecError::Overflow)
}

/// D2：先从离散 W 像素中心反查 M→A、只取一次 S，再由既有构图核从 W 取 taps。
/// 不物化 W；细转不能先插成连续 W 再直接查形变。
fn reproject_pixel(
    processed: &WorkingImage,
    footprint: PixelRegion,
    source: (u32, u32),
    w: Point,
    quarter_only: bool,
    warp: Option<&crate::DeformField<'_>>,
) -> Result<[f32; SAMPLES_PER_PIXEL], ExecError> {
    let Some(field) = warp else {
        return Ok(if quarter_only {
            quarter_turn_sample(processed, footprint, source, w)
        } else {
            bilinear_sample(processed, footprint, source, w)
        });
    };
    if !inside_source(w, source) {
        return Ok([0.0; SAMPLES_PER_PIXEL]);
    }
    let discrete_w = |center: Point| {
        let q = field
            .try_inverse(center)
            .map_err(|_| ExecError::Warp(crate::WarpError::NoConvergence))?;
        if q == center {
            return read_source_tap(processed, footprint, center);
        }
        if !inside_source(q, source) {
            return Ok([0.0; SAMPLES_PER_PIXEL]);
        }
        weighted_taps(q, source, true, |p| {
            read_source_tap(processed, footprint, p)
        })
    };
    if quarter_only {
        // 消掉直角构图的浮点端点误差，精确落在离散 W 中心。
        discrete_w(Point::new(w.x.floor() + 0.5, w.y.floor() + 0.5))
    } else {
        weighted_taps(w, source, false, discrete_w)
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "源 tap 来自真实域内像素中心"
)]
fn read_source_tap(
    processed: &WorkingImage,
    footprint: PixelRegion,
    p: Point,
) -> Result<[f32; SAMPLES_PER_PIXEL], ExecError> {
    crate::warp_metrics::record_source_tap();
    let x = p.x.floor() as u32;
    let y = p.y.floor() as u32;
    let sample = x
        .checked_sub(footprint.x)
        .zip(y.checked_sub(footprint.y))
        .and_then(|(x, y)| processed.pixel(x, y));
    // 内部块边不是图边：错足迹不能伪造成贴边取样。
    sample.ok_or(ExecError::Geometry)
}

#[allow(clippy::cast_possible_truncation, reason = "按工作图格式还原 f32")]
fn weighted_taps(
    point: Point,
    extent: (u32, u32),
    warp_stage: bool,
    tap: impl Fn(Point) -> Result<[f32; SAMPLES_PER_PIXEL], ExecError>,
) -> Result<[f32; SAMPLES_PER_PIXEL], ExecError> {
    let x = (point.x - 0.5).clamp(0.0, f64::from(extent.0 - 1));
    let y = (point.y - 0.5).clamp(0.0, f64::from(extent.1 - 1));
    let (left, top) = (x.floor(), y.floor());
    let (fx, fy) = (x - left, y - top);
    let mut acc = [0.0; SAMPLES_PER_PIXEL];
    for (j, wy) in [(top, 1.0 - fy), (top + 1.0, fy)] {
        for (i, wx) in [(left, 1.0 - fx), (left + 1.0, fx)] {
            let weight = wx * wy;
            if weight == 0.0 {
                continue;
            }
            let rgba = tap(Point::new(i + 0.5, j + 0.5))?;
            let alpha = f64::from(rgba[3]);
            for c in 0..3 {
                acc[c] += f64::from(rgba[c]) * alpha * weight;
            }
            // W 取样按 C16 累加 alpha；构图阶段沿用既有细转核的通道规则。
            acc[3] += if warp_stage {
                alpha * weight
            } else {
                alpha * alpha * weight
            };
        }
    }
    if acc[3] <= 0.0 {
        return Ok([0.0; SAMPLES_PER_PIXEL]);
    }
    Ok([
        (acc[0] / acc[3]) as f32,
        (acc[1] / acc[3]) as f32,
        (acc[2] / acc[3]) as f32,
        acc[3] as f32,
    ])
}

/// Fit + 构图角：在 O 上做面积平均，每个 G 像素中心反投一次源点。
///
/// 与 C05 的 `scale_window` 同一套行带与权重口径，只是取像素这一步换成了旋转取样；
/// 渐变已在源像素上生效，这里不再乘增益。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::too_many_arguments,
    reason = "像素累加用 f64 中间量；三条取样路径共用同一组阶段与形变场参数"
)]
fn fit_rotated(
    input: &WorkingImage,
    geometry: &FrameGeometry,
    out: (u32, u32),
    local: &LocalOps,
    stage: SampleStage<'_>,
    stages: Option<&SourceStages<'_>>,
    max_pixels: u64,
    warp: Option<&crate::DeformField<'_>>,
    units: Option<Extent>,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = out;
    let output = geometry.output();
    let stride = usize::try_from(u64::from(ow) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut data = vec![
        0f32;
        stride
            .checked_mul(usize::try_from(oh).map_err(|_| ExecError::Overflow)?)
            .ok_or(ExecError::Overflow)?
    ];
    let col_spans = spans(output.width, ow);
    let col_of = ScatterMap::build(&col_spans, 0);
    let origin = geometry.output_to_grid(Point::new(0.0, 0.0));
    let origin_x = origin.x as u32;
    let origin_y = origin.y as u32;
    let source = (input.width(), input.height());
    let quarter_only = geometry.quarter_only();
    let band = cap_fit_band((ow, oh), output.height, units)?;
    let mut start = 0u32;
    while start < oh {
        let end = (start + band).min(oh);
        let band_len = (end - start) as usize;
        let mut row_spans = Vec::with_capacity(band_len);
        for oy in start..end {
            row_spans.push(span_at(output.height, oh, oy));
        }
        let src_lo = row_spans.first().map_or(0, |span| span.lo);
        let src_hi = row_spans.last().map_or(0, |span| span.hi);
        let row_of = ScatterMap::build(&row_spans, src_lo);
        let mut acc = vec![[0f64; 4]; band_len * ow as usize];
        for unit in fit_source_units(output.width, src_lo as u32, src_hi as u32, units) {
            if stages.is_some_and(SourceStages::is_cancelled) {
                return Err(ExecError::Cancelled);
            }
            let grid_region = geometry.output_region_to_grid(unit);
            let footprint = reprojection_source(geometry, grid_region, warp);
            let processed = match footprint {
                Some(read) => {
                    require_budget((read.width, read.height), max_pixels)?;
                    Some(processed_region(input, read, local, stage, stages)?)
                }
                None => None,
            };
            for gx in unit.x..unit.x + unit.width {
                for gy in unit.y..unit.y + unit.height {
                    let w = geometry.grid_pixel_center_to_source(gx + origin_x, gy + origin_y);
                    let px = match (&processed, footprint) {
                        (Some(processed), Some(footprint)) => {
                            reproject_pixel(processed, footprint, source, w, quarter_only, warp)?
                        }
                        _ => [0.0; SAMPLES_PER_PIXEL],
                    };
                    let alpha = f64::from(px[3]);
                    for (band_row, wy) in row_of.targets(gy as usize - src_lo) {
                        for (ox, wx) in col_of.targets(gx as usize) {
                            let weight = wx * wy;
                            let cell = &mut acc[*band_row * ow as usize + *ox];
                            for channel in 0..3 {
                                cell[channel] += f64::from(px[channel]) * alpha * weight;
                            }
                            cell[3] += alpha * weight;
                        }
                    }
                }
            }
        }
        write_band_output(&acc, start, end, ow as usize, &mut data, stride, 0);
        start = end;
    }
    WorkingImage::from_samples(ow, oh, stride, data).map_err(|_| ExecError::Overflow)
}

fn cap_fit_band(
    out: (u32, u32),
    source_rows: u32,
    units: Option<Extent>,
) -> Result<u32, ExecError> {
    let cap = units.map_or(u32::MAX, |u| {
        // 源端留两行给非整数比例相位。通常整带装得下，不触发逐列切行。
        let n = u64::from(u.height.saturating_sub(2)) * u64::from(out.1)
            / u64::from(source_rows.max(1));
        u32::try_from(n).unwrap_or(u32::MAX).max(1)
    });
    Ok(fit_band_rows(out.0, out.1)?.min(cap))
}

/// 不重排同一像素的累加顺序。高倍缩小时，如源跨度须垂直切开，就逐列再切行，
/// 否则同一 Fit 样本的浮点加法顺序会随额度档而变。
fn fit_source_units(
    width: u32,
    top: u32,
    bottom: u32,
    units: Option<Extent>,
) -> impl Iterator<Item = PixelRegion> {
    let height = bottom - top;
    let rows = units.map_or(height, |u| u.height.max(1)).min(height).max(1);
    let cols = if rows < height {
        1
    } else {
        units.map_or(width, |u| u.width.max(1))
    };
    (0..width.div_ceil(cols)).flat_map(move |column| {
        (0..height.div_ceil(rows)).map(move |row| {
            let x = column * cols;
            let dy = row * rows;
            PixelRegion {
                x,
                y: top + dy,
                width: cols.min(width - x),
                height: rows.min(height - dy),
            }
        })
    })
}

/// Fit 的真实工作图、完整采样相位描述/反索引、累加面和峰值 S 暂存。返回
/// (总字节, 单元最大源像素数)；调用方在整个 Fit 执行前预租。
///
/// # Errors
/// 非 Fit 目标、几何非法或额度溢出。
#[allow(
    clippy::cast_possible_truncation,
    reason = "span_at 已将边界收进 u32 输入尺寸"
)]
pub fn warp_fit_work(
    plan: &RenderPlan,
    source: Extent,
    units: Extent,
) -> Result<(u64, u64), ExecError> {
    if !matches!(plan.target, RenderTarget::Fit { .. }) {
        return Err(ExecError::Geometry);
    }
    let field = crate::DeformField::new(plan.recipe().warp(), plan.recipe().refine())
        .map_err(|_| ExecError::Warp(crate::WarpError::NotInvertible))?;
    if !field.is_effective() {
        return Err(ExecError::Geometry);
    }
    let geo = plan.geometry(source).map_err(|_| ExecError::Geometry)?;
    let output = geo.output();
    let fit = plan
        .output_extent(source)
        .map_err(|_| ExecError::Geometry)?;
    let band = cap_fit_band((fit.width, fit.height), output.height, Some(units))?;
    let mut scratch = 0;
    let mut max_read_pixels = 0;
    let mut y = 0;
    while y < fit.height {
        let rows = band.min(fit.height - y);
        let top = span_at(output.height, fit.height, y).lo as u32;
        let bottom = span_at(output.height, fit.height, y + rows - 1).hi as u32;
        let scatter =
            u64::from(bottom - top) * (core::mem::size_of::<[(usize, f64); 2]>() as u64 + 1);
        let acc = u64::from(rows)
            .checked_mul(fit_row_bytes(fit.width).ok_or(ExecError::Overflow)?)
            .and_then(|n| n.checked_add(scatter))
            .ok_or(ExecError::Overflow)?;
        for unit in fit_source_units(output.width, top, bottom, Some(units)) {
            if let Some(read) =
                reprojection_source(&geo, geo.output_region_to_grid(unit), Some(&field))
            {
                let pixels = u64::from(read.width) * u64::from(read.height);
                max_read_pixels = max_read_pixels.max(pixels);
                scratch = scratch.max(
                    pixels
                        .checked_mul(16)
                        .and_then(|n| n.checked_add(acc))
                        .ok_or(ExecError::Overflow)?,
                );
            } else {
                scratch = scratch.max(acc);
            }
        }
        y += rows;
    }
    let xmap = u64::from(fit.width) * core::mem::size_of::<Span>() as u64
        + u64::from(output.width) * (core::mem::size_of::<[(usize, f64); 2]>() as u64 + 1);
    let bytes = u64::from(fit.width)
        .checked_mul(u64::from(fit.height))
        .and_then(|n| n.checked_mul(16))
        .and_then(|n| n.checked_add(xmap))
        .and_then(|n| n.checked_add(scratch))
        .and_then(|n| n.checked_add(warp_source_stage_bytes(plan).ok()?))
        .ok_or(ExecError::Overflow)?;
    Ok((bytes, max_read_pixels))
}

/// 按分配前选定的源工作档执行 Fit；与默认档共用目标相位及逐样本累加顺序。
///
/// # Errors
/// 同 [`execute_plan_with_stages`]。
pub fn execute_warp_fit(
    plan: &RenderPlan,
    input: &WorkingImage,
    max_pixels: u64,
    stages: Option<&SourceStages<'_>>,
    units: Extent,
) -> Result<WorkingImage, ExecError> {
    execute_with_units(
        input,
        &Composition::of(plan),
        &plan.target,
        max_pixels,
        SampleStage::of(plan.config()),
        stages,
        Some(units),
    )
}

/// Fit 行带预算：累加面与权重暂存合计 ≤4 MiB（设计 §4）。
const FIT_BAND_BUDGET_BYTES: u64 = 4 * 1024 * 1024;
/// 每目标像素的累加面：预乘 RGB 与 alpha 各一个 `f64`。
const ACC_BYTES_PER_PIXEL: u64 = 4 * 8;

/// 一行目标所需的暂存：累加面一行 + 一个源区间描述。
fn fit_row_bytes(width: u32) -> Option<u64> {
    u64::from(width)
        .checked_mul(ACC_BYTES_PER_PIXEL)
        .and_then(|row| row.checked_add(core::mem::size_of::<Span>() as u64))
}

/// 按 4 MiB 预算算出 Fit 的行带高度（至少 1 行）。
fn fit_band_rows(width: u32, height: u32) -> Result<u32, ExecError> {
    let col_bytes = u64::from(width)
        .checked_mul(core::mem::size_of::<Span>() as u64)
        .ok_or(ExecError::Overflow)?;
    let per_row = fit_row_bytes(width).ok_or(ExecError::Overflow)?;
    let budget = FIT_BAND_BUDGET_BYTES.saturating_sub(col_bytes);
    let rows = (budget / per_row.max(1))
        .max(1)
        .min(u64::from(height.max(1)));
    u32::try_from(rows).map_err(|_| ExecError::Overflow)
}

/// 该目标宽高下 Fit 行带的实际峰值（列描述 + 带内累加面与行描述）。
///
/// # Errors
///
/// 字节数换算溢出。
pub fn fit_band_peak_bytes(width: u32, height: u32) -> Result<u64, ExecError> {
    let rows = u64::from(fit_band_rows(width, height)?);
    let col_bytes = u64::from(width)
        .checked_mul(core::mem::size_of::<Span>() as u64)
        .ok_or(ExecError::Overflow)?;
    let per_row = fit_row_bytes(width).ok_or(ExecError::Overflow)?;
    col_bytes
        .checked_add(rows.checked_mul(per_row).ok_or(ExecError::Overflow)?)
        .ok_or(ExecError::Overflow)
}

/// 1:1 带质感：逐源块执行点算子与三质感，再按源坐标施加局部增益后写出。
fn take_window_detail(
    input: &WorkingImage,
    region: PixelRegion,
    local: &LocalOps,
    stage: SampleStage<'_>,
    stages: &SourceStages<'_>,
) -> Result<WorkingImage, ExecError> {
    let stride = usize::try_from(u64::from(region.width) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut out = vec![0f32; stride * region.height as usize];
    let bounds = (input.width(), input.height());
    let apply_point = |rgb: &mut [f32; 3], x: u32, y: u32| stage.apply_point_protected(rgb, x, y);
    for core in neighborhood::block_cores(bounds) {
        let x0 = core.x.max(region.x);
        let y0 = core.y.max(region.y);
        let x1 = (core.x + core.width).min(region.x + region.width);
        let y1 = (core.y + core.height).min(region.y + region.height);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let processed = neighborhood::process_core(input, core, stages, apply_point)?;
        for sy in y0..y1 {
            let src_base = ((sy - core.y) as usize) * (core.width as usize);
            let dst_base = ((sy - region.y) as usize) * stride;
            for sx in x0..x1 {
                let mut px = processed[src_base + (sx - core.x) as usize];
                stage.apply_color_rgba(&mut px, sx, sy)?;
                if !local.is_empty() {
                    let gain = local.gain_at_pixel(sx, sy, [px[0], px[1], px[2]]);
                    px[0] *= gain;
                    px[1] *= gain;
                    px[2] *= gain;
                }
                if local.has_manual_masks() {
                    let mut rgb = [px[0], px[1], px[2]];
                    local.apply_manual_masks(sx, sy, &mut rgb);
                    px[0] = rgb[0];
                    px[1] = rgb[1];
                    px[2] = rgb[2];
                }
                let dst = dst_base + (sx - region.x) as usize * SAMPLES_PER_PIXEL;
                out[dst..dst + SAMPLES_PER_PIXEL].copy_from_slice(&px);
            }
        }
    }
    WorkingImage::from_samples(region.width, region.height, stride, out)
        .map_err(|_| ExecError::Overflow)
}

/// 盒式面积平均，**预乘**空间求值；目标按行带累加，累加面不超过 4 MiB。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn scale_window(
    input: &WorkingImage,
    window: PixelRegion,
    out: (u32, u32),
    local: &LocalOps,
    stage: SampleStage<'_>,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = out;
    let stride = usize::try_from(u64::from(ow) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut data = vec![0f32; stride * oh as usize];
    // 每个输出像素覆盖到的源列区间先算一次：纵横独立，乘起来就是二维面积权重
    let col_spans = spans(window.width, ow);
    let band = fit_band_rows(ow, oh)?;
    // 预先切出行带边界。每条带的累加是独立的（见 accumulate_band 注释），
    // 数据段互不重叠，可并行写。带内求和顺序不变，跨带也不改变任何输出值，
    // 因此逐位结果与串行完全一致。
    let mut bands: Vec<(u32, u32)> = Vec::new();
    let mut start = 0u32;
    while start < oh {
        let end = (start + band).min(oh);
        bands.push((start, end));
        start = end;
    }
    // 带宽由 FIT_BAND_BUDGET_BYTES 限制；并行线程数不超过带数，
    // 总累加面预算与串行持平（每条带各自一份，但同时只有这些带）。
    let mut failed = false;
    std::thread::scope(|scope| {
        let mut rest = data.as_mut_slice();
        let mut handles = Vec::with_capacity(bands.len());
        for (bs, be) in &bands {
            let n = ((be - bs) as usize) * stride;
            let (seg, tail) = rest.split_at_mut(n);
            rest = tail;
            let mut sink = BandSink {
                window,
                out_height: oh,
                col_spans: &col_spans,
                data: seg,
                stride,
                row_base: *bs,
            };
            handles.push(
                scope.spawn(move || accumulate_band(input, &mut sink, *bs..*be, local, stage)),
            );
        }
        for h in handles {
            match h.join() {
                Ok(Ok(())) => {}
                _ => failed = true,
            }
        }
    });
    if failed {
        return Err(ExecError::Overflow);
    }
    WorkingImage::from_samples(ow, oh, stride, data).map_err(|_| ExecError::Overflow)
}

/// 一条行带的输出侧：窗口、列区间与预分配的输出缓冲。
struct BandSink<'a> {
    window: PixelRegion,
    out_height: u32,
    col_spans: &'a [Span],
    data: &'a mut [f32],
    stride: usize,
    /// data 若是按带切出的子切片，这里是该带首行的全局行号；整块缓冲为 0。
    row_base: u32,
}

/// 累加一条目标行带：按源行、源列顺序把预乘贡献加到 32 B／像素的 `f64` 面，
/// 再反预乘写回行带。与逐像素局部累加的顺序一致，跨带不改变任何值。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn accumulate_band(
    input: &WorkingImage,
    sink: &mut BandSink<'_>,
    rows: core::ops::Range<u32>,
    local: &LocalOps,
    stage: SampleStage<'_>,
) -> Result<(), ExecError> {
    let (band_start, band_end) = (rows.start, rows.end);
    let band_len = usize::try_from(band_end - band_start).map_err(|_| ExecError::Overflow)?;
    let mut acc = vec![[0f64; 4]; band_len * sink.col_spans.len()];
    for (band_row, oy) in (band_start..band_end).enumerate() {
        let span = span_at(sink.window.height, sink.out_height, oy);
        for (sy, ay) in weights(&span) {
            let abs_y = sink.window.y as usize + sy;
            let src_row = abs_y * input.stride();
            for (ox, col) in sink.col_spans.iter().enumerate() {
                let cell = &mut acc[band_row * sink.col_spans.len() + ox];
                for (sx, ax) in weights(col) {
                    let abs_x = sink.window.x as usize + sx;
                    let i = src_row + abs_x * SAMPLES_PER_PIXEL;
                    let s = &input.as_slice()[i..i + SAMPLES_PER_PIXEL];
                    let w = ay * ax;
                    // 非预乘 → 点算子 → 曲线 → 颜色混合 → 预乘后平均；局部增益作用在线性工作 RGB，alpha 不变
                    let mut rgb = [s[0], s[1], s[2]];
                    stage.apply_point_protected(
                        &mut rgb,
                        u32::try_from(abs_x).unwrap_or(u32::MAX),
                        u32::try_from(abs_y).unwrap_or(u32::MAX),
                    );
                    stage.apply_color(
                        &mut rgb,
                        u32::try_from(abs_x).unwrap_or(u32::MAX),
                        u32::try_from(abs_y).unwrap_or(u32::MAX),
                    )?;
                    // 增益仍按 f32 算完再转 f64，与旧适窗逐位一致。
                    let gain = if local.is_empty() {
                        1.0
                    } else {
                        f64::from(local.gain_at_pixel(abs_x as u32, abs_y as u32, rgb))
                    };
                    if local.has_manual_masks() {
                        local.apply_manual_masks(abs_x as u32, abs_y as u32, &mut rgb);
                    }
                    let alpha = f64::from(s[3]);
                    cell[0] += f64::from(rgb[0]) * gain * alpha * w;
                    cell[1] += f64::from(rgb[1]) * gain * alpha * w;
                    cell[2] += f64::from(rgb[2]) * gain * alpha * w;
                    cell[3] += alpha * w;
                }
            }
        }
    }
    write_band_output(
        &acc,
        band_start,
        band_end,
        sink.col_spans.len(),
        sink.data,
        sink.stride,
        sink.row_base,
    );
    Ok(())
}

/// Fit 带质感：逐目标行带累加**源块处理后**的预乘样本，源块按固定源顺序遍历。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "像素累加：中间量用 f64，落回 f32 时值域已由工作图约定限制"
)]
fn scale_window_detail(
    input: &WorkingImage,
    window: PixelRegion,
    out: (u32, u32),
    local: &LocalOps,
    stage: SampleStage<'_>,
    stages: &SourceStages<'_>,
) -> Result<WorkingImage, ExecError> {
    let (ow, oh) = out;
    let stride = usize::try_from(u64::from(ow) * SAMPLES_PER_PIXEL as u64)
        .map_err(|_| ExecError::Overflow)?;
    let mut data = vec![0f32; stride * oh as usize];
    let col_spans = spans(window.width, ow);
    let col_of = ScatterMap::build(&col_spans, 0);
    let bounds = (input.width(), input.height());
    let apply_point = |rgb: &mut [f32; 3], x: u32, y: u32| stage.apply_point_protected(rgb, x, y);
    let band = fit_band_rows(ow, oh)?;
    let mut start = 0u32;
    while start < oh {
        let end = (start + band).min(oh);
        let band_len = (end - start) as usize;
        let mut row_spans = Vec::with_capacity(band_len);
        for oy in start..end {
            row_spans.push(span_at(window.height, oh, oy));
        }
        let src_lo = row_spans.first().map_or(0, |span| span.lo);
        let src_hi = row_spans.last().map_or(0, |span| span.hi);
        let row_of = ScatterMap::build(&row_spans, src_lo);
        let mut acc = vec![[0f64; 4]; band_len * ow as usize];
        let first_y = window.y + u32::try_from(src_lo).unwrap_or(u32::MAX);
        let last_y = window.y + u32::try_from(src_hi).unwrap_or(u32::MAX);
        for core in neighborhood::block_cores(bounds) {
            let ix0 = core.x.max(window.x);
            let ix1 = (core.x + core.width).min(window.x + window.width);
            let iy0 = core.y.max(first_y);
            let iy1 = (core.y + core.height).min(last_y);
            if ix0 >= ix1 || iy0 >= iy1 {
                continue;
            }
            let processed = neighborhood::process_core(input, core, stages, apply_point)?;
            for y in iy0..iy1 {
                let rel_y = (y - window.y) as usize - src_lo;
                let src_base = ((y - core.y) as usize) * (core.width as usize);
                for x in ix0..ix1 {
                    let rel_x = (x - window.x) as usize;
                    let mut px = processed[src_base + (x - core.x) as usize];
                    stage.apply_color_rgba(&mut px, x, y)?;
                    let gain = if local.is_empty() {
                        1.0
                    } else {
                        f64::from(local.gain_at_pixel(x, y, [px[0], px[1], px[2]]))
                    };
                    if local.has_manual_masks() {
                        let mut rgb = [px[0], px[1], px[2]];
                        local.apply_manual_masks(x, y, &mut rgb);
                        px[0] = rgb[0];
                        px[1] = rgb[1];
                        px[2] = rgb[2];
                    }
                    let alpha = f64::from(px[3]);
                    for (band_row, wy) in row_of.targets(rel_y) {
                        for (ox, wx) in col_of.targets(rel_x) {
                            let w = wy * wx;
                            let cell = &mut acc[*band_row * ow as usize + *ox];
                            cell[0] += f64::from(px[0]) * gain * alpha * w;
                            cell[1] += f64::from(px[1]) * gain * alpha * w;
                            cell[2] += f64::from(px[2]) * gain * alpha * w;
                            cell[3] += alpha * w;
                        }
                    }
                }
            }
        }
        write_band_output(&acc, start, end, ow as usize, &mut data, stride, 0);
        start = end;
    }
    WorkingImage::from_samples(ow, oh, stride, data).map_err(|_| ExecError::Overflow)
}

/// 把一条行带的累加面反预乘写回输出；全透明像素归零。
#[allow(
    clippy::cast_possible_truncation,
    clippy::float_arithmetic,
    reason = "像素落回 f32 的值域由工作图约定限制"
)]
fn write_band_output(
    acc: &[[f64; 4]],
    band_start: u32,
    band_end: u32,
    width: usize,
    data: &mut [f32],
    stride: usize,
    row_base: u32,
) {
    for (band_row, oy) in (band_start..band_end).enumerate() {
        for (ox, cell) in acc[band_row * width..(band_row + 1) * width]
            .iter()
            .enumerate()
        {
            // row_base=0 表示 data 是整块缓冲；并行时 data 是按带切出的子切片，
            // 传 band_start 使索引起于子带第 0 行。两种情形写出的字节完全相同。
            let o = (oy - row_base) as usize * stride + ox * SAMPLES_PER_PIXEL;
            let pa = cell[3];
            if pa == 0.0 {
                // 全透明：按约定 RGBA 归零，不留"透明下藏色"
                data[o..o + SAMPLES_PER_PIXEL].copy_from_slice(&[0.0; SAMPLES_PER_PIXEL]);
            } else {
                data[o] = (cell[0] / pa) as f32;
                data[o + 1] = (cell[1] / pa) as f32;
                data[o + 2] = (cell[2] / pa) as f32;
                data[o + 3] = pa as f32;
            }
        }
    }
}

/// 一个输出像素在源坐标上覆盖的半开区间。
#[derive(Debug, Clone, Copy)]
struct Span {
    lo: usize,
    hi: usize,
    u0: f64,
    u1: f64,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "u0/u1 由 src、dst 直接算出，恒落在 [0, src] 内"
)]
fn span_at(src: u32, dst: u32, i: u32) -> Span {
    let s = f64::from(src);
    let d = f64::from(dst);
    let u0 = f64::from(i) * s / d;
    let u1 = f64::from(i + 1) * s / d;
    let lo = u0.floor() as usize;
    let hi = (u1.ceil() as usize).clamp(lo + 1, src as usize);
    Span { lo, hi, u0, u1 }
}

fn spans(src: u32, dst: u32) -> Vec<Span> {
    (0..dst).map(|i| span_at(src, dst, i)).collect()
}

/// 精确面积权重：被覆盖的每个源像素按其与该输出区间的重叠比例计权。
///
/// 每个输出像素的权重和恰为 1——均匀场缩放后仍逐点等于原值、棋盘 2 倍缩小精确落在 0.5，
/// 这两条都有测试兜着；用"覆盖到的像素数均分"则会在非整数比上整体偏色。
fn weights(span: &Span) -> impl Iterator<Item = (usize, f64)> {
    let len = span.u1 - span.u0;
    let (lo, hi) = (span.lo, span.hi);
    (lo..hi).map(move |i| {
        let edge = f64::from(u32::try_from(i).unwrap_or(u32::MAX));
        let a = span.u0.max(edge);
        let b = span.u1.min(edge + 1.0);
        (i, ((b - a) / len).max(0.0))
    })
}

/// 源像素 → **所有**覆盖它的输出单元及其精确面积权重。
///
/// 邻接的输出区间在边界共享一个源像素：非整数缩放比下，`floor(u1)` 那个像素同时
/// 属于本区间和下一个区间。逐像素只记「最后一个」区间会破坏单位分解——每个输出
/// 单元的权重和不再是 1，累加出来的预乘 alpha 于是随 `frac(u0)` 起伏，`write_band_output`
/// 又把它原样写成输出 alpha，适窗视图就出现一张规则网格（UI01 T08 实机现象）。
///
/// Fit 只缩不放（`src ≥ dst`），一个源像素至多被两个**相邻**输出区间覆盖
/// （区间 `(sx/len − 1, (sx+1)/len)` 长度 ≤ 2），所以两个槽位足够。
struct ScatterMap {
    entries: Vec<[(usize, f64); 2]>,
    counts: Vec<u8>,
}

impl ScatterMap {
    /// `spans` 的源下标从 `offset` 起算；输出单元序号就是 `spans` 里的下标。
    fn build(spans: &[Span], offset: usize) -> Self {
        let size = spans
            .last()
            .map_or(0, |span| span.hi.saturating_sub(offset));
        let mut entries = vec![[(0usize, 0.0f64); 2]; size];
        let mut counts = vec![0u8; size];
        for (dest, span) in spans.iter().enumerate() {
            for (sx, weight) in weights(span) {
                let slot = sx - offset;
                let used = usize::from(counts[slot]);
                debug_assert!(used < 2, "源像素 {sx} 被三个以上输出区间覆盖");
                if let Some(entry) = entries[slot].get_mut(used) {
                    *entry = (dest, weight);
                    counts[slot] = counts[slot].saturating_add(1);
                }
            }
        }
        Self { entries, counts }
    }

    /// 该源像素的（输出单元, 面积权重）列表，长度 1 或 2。
    fn targets(&self, sx: usize) -> &[(usize, f64)] {
        &self.entries[sx][..usize::from(self.counts[sx])]
    }
}

mod sampling;
pub(crate) use sampling::*;

#[cfg(test)]
mod protection_tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn saturation_point() -> PointOps {
        PointOps {
            saturation: Some(SaturationAdjustment { saturation: 0.5 }),
            ..PointOps::default()
        }
    }

    #[test]
    fn full_protection_keeps_pre_saturation_value() {
        let mut rgb = [0.6, 0.3, 0.2];
        let before = rgb;
        let point = saturation_point();
        point.apply_with_protection(&mut rgb, 1.0);
        assert_eq!(rgb, before, "全保护保留浓淡前的值");
    }

    #[test]
    fn zero_protection_keeps_joint_saturation_output() {
        let mut protected = [0.6, 0.3, 0.2];
        let mut plain = [0.6, 0.3, 0.2];
        let point = saturation_point();
        point.apply_with_protection(&mut protected, 0.0);
        point.apply_with_protection(&mut plain, 0.0);
        assert_eq!(protected, plain);
        assert_ne!(protected, [0.6, 0.3, 0.2], "零保护应改变色度");
    }

    #[test]
    fn soft_protection_interpolates_between_the_two() {
        let base = [0.6, 0.3, 0.2];
        let point = saturation_point();
        let mut full = base;
        point.apply_with_protection(&mut full, 1.0);
        let mut none = base;
        point.apply_with_protection(&mut none, 0.0);
        let mut half = base;
        point.apply_with_protection(&mut half, 0.5);
        for channel in 0..3 {
            let expected = full[channel].midpoint(none[channel]);
            assert!((half[channel] - expected).abs() < 1e-6, "软边应线性过渡");
        }
    }

    #[test]
    fn protection_does_not_skip_white_balance() {
        let point = PointOps {
            white_balance: Some([1.1, 1.0, 0.9]),
            saturation: Some(SaturationAdjustment { saturation: 0.5 }),
            ..PointOps::default()
        };
        let mut rgb = [0.6, 0.3, 0.2];
        point.apply_with_protection(&mut rgb, 1.0);
        assert!((rgb[0] - 0.6 * 1.1).abs() < 1e-6, "白平衡仍生效");
    }
}

#[cfg(test)]
mod tests;
