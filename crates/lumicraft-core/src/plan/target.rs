//! 目标执行计划的编译与解析；配方只解释一次。
use super::{
    AnalysisBinding, AnalysisRequestKey, Arc, BoundInput, CompositeBinding, ContrastAdjustment,
    CropRect, DevelopInputs, Extent, FrameGeometry, Framing, ImageRecipe, ImagingSnapshot,
    LightAdjustments, LocalRegion, PersonMaskBinding, PlanError, PlanStep, RenderPlan,
    RenderTarget, ResolveError, SampleTable, SaturationAdjustment, StepContract, TargetDescription,
    VerifiedLut, VibranceAdjustment, canonical_target, digest,
};

/// GPU 颜色链支持的有序 LUT 条数上限；超出时回退完整 CPU 渲染。
const GPU_LUT_MAX: usize = 4;

impl RenderPlan {
    /// 编译计划：先编目标无关配方，再由同一配方编出这张目标的执行计划。
    ///
    /// 走一遍 [`crate::ExposurePlan`]：曝光该落在哪一层由 3.5 那**唯一**的分流点决定，
    /// 本模块不再自己判源类型，免得出现两套规则。
    ///
    /// # Errors
    ///
    /// 目标几何不合法，或参数与源类型不匹配。
    pub fn compile(snapshot: &ImagingSnapshot, target: RenderTarget) -> Result<Self, PlanError> {
        Self::compile_with_inputs(snapshot, target, &[])
    }

    /// 带已核对绑定的编译入口。带引用而没绑定、或绑定与引用不一致时明确失败。
    ///
    /// # Errors
    ///
    /// 目标几何、参数或外部引用不合法。
    pub fn compile_with_inputs(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile(snapshot, inputs)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带已核验单 LUT 附件的计划编译：正式预览、比较与出片共用这一条入口。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_local_lut`] 与目标几何错误。
    pub fn compile_with_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_local_lut(snapshot, inputs, lut)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C14 正式目标计划入口：从同一份带人物与 LUT 的配方编出本目标的执行计划。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_person_and_local_lut`] 与目标几何错误。
    pub fn compile_with_person_and_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_person_and_local_lut(snapshot, inputs, person, lut)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C15 正式目标计划入口：确认皮肤精修与人物、LUT 共用同一配方和目标几何。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_skin`] 与目标几何错误。
    pub fn compile_with_skin(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_skin(snapshot, inputs, person, lut, skin)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C16 正式目标计划入口：确认形变与人物、LUT、皮肤共用同一配方和目标几何。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_warp`] 与目标几何错误。
    pub fn compile_with_warp(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_warp(snapshot, inputs, person, lut, skin, warp)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C17 正式目标计划入口：把已核对美妆与其余绑定编入同一目标配方。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_makeup`] 与目标几何错误。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_makeup(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_makeup(
            snapshot,
            inputs,
            person,
            lut,
            skin,
            warp,
            makeup,
            &[],
        )?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C18 正式目标计划入口：主体／天空覆盖与人物、LUT、皮肤、形变、美妆共用同一配方。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_makeup`]，外加自动区缺附件或类型／源／显影不符。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_auto_masks(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        autos: &[crate::AutoMaskBinding],
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_makeup(
            snapshot, inputs, person, lut, skin, warp, makeup, autos,
        )?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// C19 正式目标计划入口：在 C18 全套绑定之上装配已核对的合成栈与素材。
    ///
    /// 未启用合成（绑定为 `None`）时与 [`Self::compile_with_auto_masks`] 完全等价。
    ///
    /// # Errors
    /// 同 [`Self::compile_with_auto_masks`]，外加 [`PlanError::Composition`]。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_composition(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        autos: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
    ) -> Result<Self, PlanError> {
        ImageRecipe::compile_with_composition(
            snapshot,
            target,
            inputs,
            person,
            lut,
            skin,
            warp,
            makeup,
            autos,
            composition,
        )
    }

    /// C21 窄目标计划入口：装配已核对的镜头虚化深度算子；无绑定时等价 `compile_with_composition`。
    ///
    /// # Errors
    /// 同 [`Self::compile_with_composition`]。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_lens_blur(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        autos: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
    ) -> Result<Self, PlanError> {
        ImageRecipe::compile_with_lens_blur(
            snapshot,
            target,
            inputs,
            person,
            lut,
            skin,
            warp,
            makeup,
            autos,
            composition,
            lens,
        )
    }

    /// V3-11 正式目标计划入口：固定范围对象与人物／LUT／皮肤／形变／美妆／合成／深度
    /// 共用同一配方；缺对象在 `ImageRecipe::compile_with_ranges` 明确失败。
    ///
    /// # Errors
    /// 同 [`Self::compile_with_lens_blur`]，外加缺范围对象。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_ranges(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        autos: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
        ranges: &[crate::manual_mask::RangeBinding],
    ) -> Result<Self, PlanError> {
        ImageRecipe::compile_with_ranges(
            snapshot,
            target,
            inputs,
            person,
            lut,
            skin,
            warp,
            makeup,
            autos,
            composition,
            lens,
            ranges,
        )
    }

    /// V3-15：带已核对逐人精修绑定的最宽编译入口。
    ///
    /// # Errors
    /// 同 [`Self::compile_with_ranges`]，外加逐人绑定不合法。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_portrait(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        portrait: Option<&crate::PortraitBinding>,
        autos: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
        ranges: &[crate::manual_mask::RangeBinding],
    ) -> Result<Self, PlanError> {
        ImageRecipe::compile_with_portrait(
            snapshot,
            target,
            inputs,
            person,
            lut,
            skin,
            warp,
            makeup,
            portrait,
            autos,
            composition,
            lens,
            ranges,
        )
    }

    /// 带已核对分析结果的窄编译入口。core 只认规范蒙版，不认识供应者、服务代次或
    /// 激活号；期望键由调用方按实际消费快照导出，交来的结果必须与它逐字段相等。
    ///
    /// 内容与映射同时进入 `imaging_id` 与 `plan_id`，显影键不变；无绑定的正式入口
    /// 沿用旧身份。
    ///
    /// # Errors
    /// 目标几何、参数、外部绑定或分析结果与期望键不符。
    pub fn compile_with_analysis(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_analysis(snapshot, inputs, expected, binding)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带复合绑定与单 LUT 的计划编译：复合见证的正式入口。
    ///
    /// # Errors
    ///
    /// 同 [`RenderPlan::compile_with_composite`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_composite_and_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_composite_and_local_lut(
            snapshot, inputs, binding, expected, lut,
        )?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 同时带分析与单 LUT 的计划编译：正式消费的统一入口之一。
    ///
    /// # Errors
    ///
    /// 同 [`RenderPlan::compile_with_analysis`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_analysis_and_local_lut(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_analysis_and_local_lut(
            snapshot, inputs, expected, binding, lut,
        )?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 带显式复合绑定的计划编译：正式入口先编配方再编目标。
    ///
    /// # Errors
    ///
    /// 同 [`ImageRecipe::compile_with_composite`] 与目标几何错误。
    pub fn compile_with_composite(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
    ) -> Result<Self, PlanError> {
        let recipe = ImageRecipe::compile_with_composite(snapshot, inputs, binding, expected)?;
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 由一份已编好的配方编译某个目标的执行计划。
    ///
    /// 这是两层之间的唯一桥：配方只解释一次，各目标从同一份配方派生，`imaging_id`
    /// 不变，只有 `plan_id` 随原始目标标签／参数变化。名义身份在接纳时冻结，源尺寸
    /// 在解码后由 `resolve` 核对落实，不在这里按最终尺寸合并。
    ///
    /// # Errors
    ///
    /// 目标几何不合法，或参数与源不自洽。
    fn from_recipe(
        recipe: ImageRecipe,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
    ) -> Result<Self, PlanError> {
        target.validate().map_err(PlanError::Target)?;
        // 与 3.5 共用规则：非零 EV 必须恰好有一个步骤负责它
        let ev = snapshot.param_ev();
        if ev != 0.0 && !recipe.steps.iter().any(|s| s.touches_exposure()) {
            return Err(PlanError::ParameterNotApplicable("exposure.ev".to_string()));
        }
        let mut parts = recipe.canonical.clone();
        parts.push("target".to_string());
        parts.push(canonical_target(&target));
        let plan_id = digest(&parts);
        Ok(Self {
            imaging_id: recipe.imaging_id().to_string(),
            steps: recipe.steps().to_vec(),
            snapshot: snapshot.clone(),
            recipe,
            target,
            plan_id,
            photo_blur_work_box: None,
        })
    }

    /// 从一份配方直接编目标计划：正式入口先编一次配方、再对多个目标调用它。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_inputs`]。
    pub fn for_target(
        recipe: ImageRecipe,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
    ) -> Result<Self, PlanError> {
        Self::from_recipe(recipe, snapshot, target)
    }

    /// 本计划的成像配方；执行侧的资源、依赖与带值配置只从这里读取。
    #[must_use]
    pub const fn recipe(&self) -> &ImageRecipe {
        &self.recipe
    }

    /// 用冻结的目标描述核对解码后的实际工作图尺寸，并落实执行几何。
    ///
    /// 接纳时冻结核验源尺寸与原始目标；这里核对计划目标与描述目标一致、实际工作图
    /// 尺寸与冻结值一致，尺寸不符明确拒绝，绝不给旧票重绑到另一张网格上。落实后的
    /// 成片尺寸仍来自同一份配方与目标。
    ///
    /// # Errors
    ///
    /// 计划目标与描述目标不一致，或工作图尺寸与冻结的核验源尺寸不一致。
    pub fn resolve(
        &self,
        description: &TargetDescription,
        actual: Extent,
    ) -> Result<Extent, ResolveError> {
        if self.target != description.target {
            return Err(ResolveError::TargetMismatch);
        }
        if actual != description.verified_source {
            return Err(ResolveError::SourceExtentMismatch {
                expected: description.verified_source,
                actual,
            });
        }
        // 落实成片网格尺寸（构图换宽高时随之变化）；几何错误由调用方按文档错误上报。
        Ok(self.output_extent(actual).unwrap_or(actual))
    }

    /// 目标无关的编译配置；执行侧只允许从这里取值。
    #[must_use]
    pub(crate) const fn config(&self) -> &ImageRecipe {
        &self.recipe
    }

    /// 全局逐像素链的线性表示；仅当计划的所有生效步骤都在同一组逐像素算子内、
    /// 且配方不含曲线／混色／局部／邻域／构图等额外算子时返回 `Some`。
    ///
    /// 供交互预览的 GPU 执行后端按与 CPU `SampleStage` 完全相同的顺序求值；
    /// 无法由这条链完整表达时返回 `None`，调用方回退 CPU 执行。
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "逐项核对配方里的非逐像素算子与绑定，集中在一处避免漏判"
    )]
    pub fn pointwise_chain(&self) -> Option<super::PointwiseChain> {
        let supported_steps = self.steps.iter().all(|step| {
            matches!(
                step,
                PlanStep::NormalizeInput
                    | PlanStep::DevelopRaw { .. }
                    | PlanStep::WorkingLinearGain { .. }
                    | PlanStep::OrdinaryWhiteBalance { .. }
                    | PlanStep::LightAdjustments(_)
                    | PlanStep::ContrastAdjustment(_)
                    | PlanStep::VibranceAdjustment(_)
                    | PlanStep::SaturationAdjustment(_)
            )
        });
        if !supported_steps {
            return None;
        }
        let recipe = &self.recipe;
        let has_extra = recipe.hdr_highlight.is_some()
            || recipe.neighborhood.is_some()
            || recipe.curves.is_some()
            || recipe.mix.is_some()
            || recipe.manual_masks.is_some()
            || recipe.luma_curve.is_some()
            || recipe.split.is_some()
            || recipe.grading.is_some()
            || recipe.mono.is_some()
            || !recipe.external.is_empty()
            || !recipe.framing.is_neutral()
            || recipe.crop.is_some()
            || recipe.frame_extras.is_some()
            || !recipe.local_regions.is_empty()
            || !recipe.repair_spots.is_empty()
            || recipe.sampled_repairs.is_some()
            || recipe.analysis.is_some()
            || recipe.person.is_some()
            || recipe.composite.is_some()
            || recipe.local_lut.is_some()
            || recipe.skin.is_some()
            || recipe.warp.is_some()
            || recipe.makeup.is_some()
            || recipe.portrait.is_some()
            || recipe.features.is_some()
            || recipe.refine.is_some()
            || !recipe.auto_masks.is_empty()
            || !recipe.range_bindings.is_empty()
            || recipe.skin_protection.is_some()
            || recipe.composition.is_some()
            || recipe.layer_tree.is_some()
            || recipe.generative.is_some()
            || recipe.film.is_some()
            || recipe.color_ops.is_some()
            || recipe.effect_ops.is_some()
            || recipe.lens.is_some()
            || recipe.photo_blur.is_some()
            || recipe.photo_blur_depth.is_some();
        if has_extra {
            return None;
        }
        let exposure_gain = match self.snapshot.source_kind {
            crate::SourceKind::Ordinary => {
                crate::exposure::gain_for(self.develop_inputs().exposure_ev)
            }
            crate::SourceKind::Raw => 1.0,
        };
        Some(super::PointwiseChain {
            exposure_gain,
            white_balance: recipe.white_balance,
            light: recipe.light,
            contrast: recipe.contrast,
            vibrance: recipe.vibrance,
            saturation: recipe.saturation,
        })
    }

    /// GPU 颜色链的完整表示；仅当计划的所有生效步骤都属于基础光色（含 HDR 高光）、曲线、
    /// 创意调色、混色、分色／分级／黑白、线性／径向局部调整、邻域、整图 LUT 与胶片/构图后
    /// 点光效时返回 `Some`。修复、蒙版、人像、形变、构图、合成、图层、镜头/景深等步骤仍返回
    /// `None`，由调用方回退 CPU 执行。
    ///
    /// 与 [`Self::pointwise_chain`] 一样按同一份配方解释结果取值，不重读快照；运算顺序与
    /// CPU `SampleStage::apply_color`（明度曲线 → RGB 曲线 → 单 LUT → 创意调色 → 混色 →
    /// 分色 → 分级 → 黑白）及随后按源坐标的局部增益、O 格胶片与光效保持一致。
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "逐项核对配方里的非颜色链算子与绑定，集中在一处避免漏判"
    )]
    pub fn color_chain(&self) -> Option<super::ColorChain> {
        let supported_steps = self.steps.iter().all(|step| {
            matches!(
                step,
                PlanStep::NormalizeInput
                    | PlanStep::DevelopRaw { .. }
                    | PlanStep::WorkingLinearGain { .. }
                    | PlanStep::OrdinaryWhiteBalance { .. }
                    | PlanStep::HdrHighlight { .. }
                    | PlanStep::LightAdjustments(_)
                    | PlanStep::ContrastAdjustment(_)
                    | PlanStep::VibranceAdjustment(_)
                    | PlanStep::SaturationAdjustment(_)
                    | PlanStep::Denoise { .. }
                    | PlanStep::Dehaze { .. }
                    | PlanStep::Clarity { .. }
                    | PlanStep::Texture { .. }
                    | PlanStep::Sharpen { .. }
                    | PlanStep::LumaCurve
                    | PlanStep::Curves
                    | PlanStep::LocalLut
                    | PlanStep::CreativeColor
                    | PlanStep::ColorMix
                    | PlanStep::Split
                    | PlanStep::Grading
                    | PlanStep::Monochrome
                    | PlanStep::LocalAdjustments
                    | PlanStep::FilmTexture
                    | PlanStep::FilmGlow
                    | PlanStep::FilmGrain
                    | PlanStep::CreativeEffects
            )
        });
        if !supported_steps {
            return None;
        }
        let recipe = &self.recipe;
        let has_extra = recipe.manual_masks.is_some()
            || !recipe.external.is_empty()
            || !recipe.framing.is_neutral()
            || recipe.crop.is_some()
            || recipe.frame_extras.is_some()
            || !recipe.repair_spots.is_empty()
            || recipe.sampled_repairs.is_some()
            || recipe.analysis.is_some()
            || recipe.person.is_some()
            || recipe.composite.is_some()
            || recipe.skin.is_some()
            || recipe.warp.is_some()
            || recipe.makeup.is_some()
            || recipe.portrait.is_some()
            || recipe.features.is_some()
            || recipe.refine.is_some()
            || !recipe.auto_masks.is_empty()
            || !recipe.range_bindings.is_empty()
            || recipe.skin_protection.is_some()
            || recipe.composition.is_some()
            || recipe.layer_tree.is_some()
            || recipe.generative.is_some()
            || recipe.lens.is_some()
            || recipe.photo_blur.is_some()
            || recipe.photo_blur_depth.is_some();
        if has_extra {
            return None;
        }
        let local_luts = match recipe.local_lut.as_ref() {
            None => Vec::new(),
            Some(group) => {
                // V4-13：GPU 颜色链支持整图 1–4 条按确认顺序施加且锚点在创意调色之前；
                // 锚点后移、蒙版作用域或超过 4 条时走完整 CPU 通用渲染（等义）。
                if !group.is_full_scope()
                    || group.color_anchor() != 0
                    || group.steps().len() > GPU_LUT_MAX
                {
                    return None;
                }
                group
                    .steps()
                    .iter()
                    .map(|step| {
                        let binding = &step.binding;
                        let lut = binding.lut();
                        let cube = lut.cube();
                        let interpretation = match lut.interpretation() {
                            crate::lut::LUT_INTERPRETATION_SRGB_LINEAR => 1,
                            crate::lut::LUT_INTERPRETATION_P3_SRGB => 2,
                            _ => 0,
                        };
                        super::ColorChainLut {
                            size: cube.size,
                            samples: cube.samples.to_vec(),
                            interpretation,
                            strength_percent: binding.strength_percent(),
                        }
                    })
                    .collect()
            }
        };
        let mut locals = Vec::new();
        for region in &recipe.local_regions {
            if !region.is_effective() {
                continue;
            }
            let shape = match &region.geometry {
                crate::local::RegionGeometry::Linear { start, end } => {
                    super::ColorChainLocalShape::Linear {
                        start_x: start.x,
                        start_y: start.y,
                        end_x: end.x,
                        end_y: end.y,
                    }
                }
                crate::local::RegionGeometry::Radial {
                    center,
                    radius_x,
                    radius_y,
                    feather,
                } => super::ColorChainLocalShape::Radial {
                    center_x: center.x,
                    center_y: center.y,
                    radius_x: *radius_x,
                    radius_y: *radius_y,
                    feather: *feather,
                },
                _ => return None,
            };
            locals.push(super::ColorChainLocal {
                shape,
                ev: region.param("exposure.ev"),
                highlights: region.param("tone.highlights"),
                shadows: region.param("tone.shadows"),
            });
        }
        let mut curves: [Option<Vec<f32>>; 4] = [None, None, None, None];
        if let Some(ops) = recipe.curves.as_ref() {
            let [rgb, red, green, blue] = ops.luts();
            curves = [
                rgb.map(|lut| lut.values().to_vec()),
                red.map(|lut| lut.values().to_vec()),
                green.map(|lut| lut.values().to_vec()),
                blue.map(|lut| lut.values().to_vec()),
            ];
        }
        let mix = recipe.mix.as_ref().map(|ops| {
            let mut bands = [[0.0f32; 3]; 8];
            for (slot, band) in bands.iter_mut().zip(ops.bands().iter()) {
                *slot = [
                    f32::from(band.hue_shift),
                    f32::from(band.saturation),
                    f32::from(band.lightness),
                ];
            }
            bands
        });
        let split = recipe.split.as_ref().map(|ops| {
            let (center, width, softness, hue_shift, saturation, lightness) = ops.params();
            [center, width, softness, hue_shift, saturation, lightness]
        });
        let grading = recipe.grading.as_ref().map(crate::GradingOps::params);
        let mono = recipe.mono.as_ref().map(crate::MonoOps::weights);
        let luma_curve = recipe
            .luma_curve
            .as_ref()
            .map(|ops| ops.lut().values().to_vec());
        let exposure_gain = match self.snapshot.source_kind {
            crate::SourceKind::Ordinary => {
                crate::exposure::gain_for(self.develop_inputs().exposure_ev)
            }
            crate::SourceKind::Raw => 1.0,
        };
        let color_ops = recipe
            .color_ops
            .as_ref()
            .map(crate::creative_style::ColorOps::chain_ops)
            .unwrap_or_default();
        let film = recipe.film.as_ref();
        let effects = recipe.effect_ops.as_ref();
        // V4-14：柔焦与扩展辉光属有限邻域，颜色链没有等义邻域内核；
        // 回退完整同义求值，避免交互预览静默漏掉这两项。
        if effects.is_some_and(crate::EffectOps::has_neighborhood) {
            return None;
        }
        let mut finish = super::ColorChainFinish {
            film_texture: film.and_then(|ops| ops.texture),
            film_glow: film.and_then(|ops| ops.glow),
            film_grain: film.and_then(|ops| ops.grain),
            fade: None,
            vignette: None,
            spot: None,
            leak: None,
            local_light: None,
            grain: None,
        };
        if let Some(effects) = effects {
            finish.fade = effects.chain_fade();
            finish.vignette = effects.chain_vignette();
            finish.spot = effects.chain_spot();
            finish.leak = effects.chain_leak();
            finish.local_light = effects.chain_local_light();
            finish.grain = effects.chain_grain();
        }
        let finish = (!finish.is_empty()).then_some(finish);
        Some(super::ColorChain {
            exposure_gain,
            white_balance: recipe.white_balance,
            hdr_highlight_ev: recipe
                .hdr_highlight
                .map(crate::HdrHighlightOps::ev_for_plan),
            light: recipe.light,
            contrast: recipe.contrast,
            vibrance: recipe.vibrance,
            saturation: recipe.saturation,
            luma_curve,
            curves,
            mix,
            split,
            grading,
            mono,
            locals,
            neighborhood: recipe.neighborhood,
            local_luts,
            color_ops,
            finish,
        })
    }

    /// GPU 源阶段前缀计划（供 CPU 尾段混合执行）：当完整 GPU 链因局部蒙版、蒙版作用域 LUT、
    /// 构图/形变、镜头/景深、合成/图层或生成式等尾段效果而不可用时，返回可在源网格 S 上
    /// 执行的 `ColorChain` 前缀及对应 [`super::SourcePrefix`]。
    ///
    /// 只覆盖源网格前置阶段（基础光色/邻域/颜色/线性径向局部）；修复、肤质/美妆/人像/五官、
    /// 复合与外部样点表仍返回 `None`（整条回退 CPU）。胶片与构图后点光效始终留给尾段，
    /// 保证它们在几何/镜头/合成之后按原顺序施加。
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "逐项核对可前缀的源阶段与留给尾段的绑定，集中一处避免漏判"
    )]
    pub fn source_prefix_plan(&self) -> Option<(super::ColorChain, super::SourcePrefix)> {
        use crate::local::RegionGeometry;
        let allowed = self.steps.iter().all(|step| {
            matches!(
                step,
                PlanStep::NormalizeInput
                    | PlanStep::DevelopRaw { .. }
                    | PlanStep::WorkingLinearGain { .. }
                    | PlanStep::OrdinaryWhiteBalance { .. }
                    | PlanStep::HdrHighlight { .. }
                    | PlanStep::LightAdjustments(_)
                    | PlanStep::ContrastAdjustment(_)
                    | PlanStep::VibranceAdjustment(_)
                    | PlanStep::SaturationAdjustment(_)
                    | PlanStep::Denoise { .. }
                    | PlanStep::Dehaze { .. }
                    | PlanStep::Clarity { .. }
                    | PlanStep::Texture { .. }
                    | PlanStep::Sharpen { .. }
                    | PlanStep::RepairSpots
                    | PlanStep::SampledRepairs
                    | PlanStep::SkinRefinement
                    | PlanStep::Makeup
                    | PlanStep::PortraitRefinement
                    | PlanStep::FeatureRefinement
                    | PlanStep::LumaCurve
                    | PlanStep::Curves
                    | PlanStep::Composite
                    | PlanStep::LocalLut
                    | PlanStep::CreativeColor
                    | PlanStep::ColorMix
                    | PlanStep::Split
                    | PlanStep::Grading
                    | PlanStep::Monochrome
                    | PlanStep::LocalAdjustments
                    | PlanStep::ExternalSample { .. }
                    | PlanStep::Framing
                    | PlanStep::Crop
                    | PlanStep::GeometricWarp
                    | PlanStep::LensBlur
                    | PlanStep::DepthOfField
                    | PlanStep::MotionBlur
                    | PlanStep::CompositionLayers
                    | PlanStep::FilmTexture
                    | PlanStep::FilmGlow
                    | PlanStep::FilmGrain
                    | PlanStep::CreativeEffects
            )
        });
        if !allowed {
            return None;
        }
        let recipe = &self.recipe;
        let skin_protection_active = recipe.skin_protection.is_some();
        let needs_base_only = skin_protection_active
            || !recipe.repair_spots.is_empty()
            || recipe.sampled_repairs.is_some()
            || recipe.skin.is_some()
            || recipe.makeup.is_some()
            || recipe.portrait.is_some()
            || recipe.features.is_some()
            || recipe.composite.is_some()
            || !recipe.external.is_empty();
        let exposure_gain = match self.snapshot.source_kind {
            crate::SourceKind::Ordinary => {
                crate::exposure::gain_for(self.develop_inputs().exposure_ev)
            }
            crate::SourceKind::Raw => 1.0,
        };
        if needs_base_only {
            return Some((
                super::ColorChain {
                    exposure_gain,
                    white_balance: recipe.white_balance,
                    hdr_highlight_ev: recipe
                        .hdr_highlight
                        .map(crate::HdrHighlightOps::ev_for_plan),
                    light: recipe.light,
                    contrast: recipe.contrast,
                    // 肤色保护作用于浓淡联合输出：浓淡留给尾段按保护权重一起求值。
                    vibrance: if skin_protection_active {
                        None
                    } else {
                        recipe.vibrance
                    },
                    saturation: if skin_protection_active {
                        None
                    } else {
                        recipe.saturation
                    },
                    luma_curve: None,
                    curves: [None, None, None, None],
                    mix: None,
                    split: None,
                    grading: None,
                    mono: None,
                    locals: Vec::new(),
                    neighborhood: None,
                    local_luts: Vec::new(),
                    color_ops: Vec::new(),
                    finish: None,
                },
                super::SourcePrefix::BaseOnly,
            ));
        }
        let local_lut_scoped = recipe
            .local_lut
            .as_ref()
            .is_some_and(|group| !group.is_full_scope());
        if let Some(group) = recipe.local_lut.as_ref()
            && group.is_full_scope()
            && (group.steps().len() > GPU_LUT_MAX || group.color_anchor() != 0)
        {
            return None;
        }
        let masks_or_analysis = recipe.manual_masks.is_some()
            || recipe.person.is_some()
            || !recipe.auto_masks.is_empty()
            || !recipe.range_bindings.is_empty()
            || recipe.analysis.is_some();
        let legacy_nonlinear = recipe.local_regions.iter().any(|region| {
            region.is_effective()
                && !matches!(
                    region.geometry,
                    RegionGeometry::Linear { .. } | RegionGeometry::Radial { .. }
                )
        });
        let prefix = if local_lut_scoped {
            super::SourcePrefix::ColorBeforeLocalLut
        } else if masks_or_analysis || legacy_nonlinear {
            super::SourcePrefix::ColorThroughMono
        } else {
            super::SourcePrefix::ColorThroughLocals
        };
        let mut curves: [Option<Vec<f32>>; 4] = [None, None, None, None];
        if let Some(ops) = recipe.curves.as_ref() {
            let [rgb, red, green, blue] = ops.luts();
            curves = [
                rgb.map(|lut| lut.values().to_vec()),
                red.map(|lut| lut.values().to_vec()),
                green.map(|lut| lut.values().to_vec()),
                blue.map(|lut| lut.values().to_vec()),
            ];
        }
        let luma_curve = recipe
            .luma_curve
            .as_ref()
            .map(|ops| ops.lut().values().to_vec());
        let mut chain = super::ColorChain {
            exposure_gain,
            white_balance: recipe.white_balance,
            hdr_highlight_ev: recipe
                .hdr_highlight
                .map(crate::HdrHighlightOps::ev_for_plan),
            light: recipe.light,
            contrast: recipe.contrast,
            vibrance: recipe.vibrance,
            saturation: recipe.saturation,
            luma_curve,
            curves,
            mix: None,
            split: None,
            grading: None,
            mono: None,
            locals: Vec::new(),
            neighborhood: recipe.neighborhood,
            local_luts: Vec::new(),
            color_ops: Vec::new(),
            finish: None,
        };
        if prefix == super::SourcePrefix::ColorBeforeLocalLut {
            return Some((chain, prefix));
        }
        if let Some(group) = recipe.local_lut.as_ref() {
            for step in group.steps() {
                let binding = &step.binding;
                let lut = binding.lut();
                let cube = lut.cube();
                let interpretation = match lut.interpretation() {
                    crate::lut::LUT_INTERPRETATION_SRGB_LINEAR => 1,
                    crate::lut::LUT_INTERPRETATION_P3_SRGB => 2,
                    _ => 0,
                };
                chain.local_luts.push(super::ColorChainLut {
                    size: cube.size,
                    samples: cube.samples.to_vec(),
                    interpretation,
                    strength_percent: binding.strength_percent(),
                });
            }
        }
        chain.color_ops = recipe
            .color_ops
            .as_ref()
            .map(crate::creative_style::ColorOps::chain_ops)
            .unwrap_or_default();
        chain.mix = recipe.mix.as_ref().map(|ops| {
            let mut bands = [[0.0f32; 3]; 8];
            for (slot, band) in bands.iter_mut().zip(ops.bands().iter()) {
                *slot = [
                    f32::from(band.hue_shift),
                    f32::from(band.saturation),
                    f32::from(band.lightness),
                ];
            }
            bands
        });
        chain.split = recipe.split.as_ref().map(|ops| {
            let (center, width, softness, hue_shift, saturation, lightness) = ops.params();
            [center, width, softness, hue_shift, saturation, lightness]
        });
        chain.grading = recipe.grading.as_ref().map(crate::GradingOps::params);
        if prefix == super::SourcePrefix::ColorThroughMono {
            // 黑白留给尾段，保证手动蒙版仍能看到全局黑白标志。
            return Some((chain, prefix));
        }
        chain.mono = recipe.mono.as_ref().map(crate::MonoOps::weights);
        let mut locals = Vec::new();
        for region in &recipe.local_regions {
            if !region.is_effective() {
                continue;
            }
            let shape = match &region.geometry {
                RegionGeometry::Linear { start, end } => super::ColorChainLocalShape::Linear {
                    start_x: start.x,
                    start_y: start.y,
                    end_x: end.x,
                    end_y: end.y,
                },
                RegionGeometry::Radial {
                    center,
                    radius_x,
                    radius_y,
                    feather,
                } => super::ColorChainLocalShape::Radial {
                    center_x: center.x,
                    center_y: center.y,
                    radius_x: *radius_x,
                    radius_y: *radius_y,
                    feather: *feather,
                },
                _ => return None,
            };
            locals.push(super::ColorChainLocal {
                shape,
                ev: region.param("exposure.ev"),
                highlights: region.param("tone.highlights"),
                shadows: region.param("tone.shadows"),
            });
        }
        chain.locals = locals;
        Some((chain, prefix))
    }

    /// 生成 CPU 尾段计划：清除 `prefix` 已在 GPU 源阶段完成的内容，保留未应用的颜色后缀、
    /// 局部/蒙版、形变/构图、镜头/景深/动态模糊、合成/图层、生成式、胶片/光效及目标取样。
    pub(crate) fn tail_plan(&self, prefix: super::SourcePrefix) -> Self {
        let mut recipe = self.recipe.clone();
        recipe.white_balance = None;
        recipe.hdr_highlight = None;
        recipe.light = None;
        recipe.contrast = None;
        if prefix == super::SourcePrefix::BaseOnly {
            if self.recipe.skin_protection.is_none() {
                recipe.vibrance = None;
                recipe.saturation = None;
                recipe.skin_protection = None;
            }
            // 其余源阶段（修补/邻域/肤质/美妆/人像/五官/复合/外部/颜色/局部与尾段）全部留给 CPU。
            let mut plan = self.clone();
            plan.recipe = recipe;
            return plan;
        }
        recipe.vibrance = None;
        recipe.saturation = None;
        recipe.skin_protection = None;
        recipe.neighborhood = None;
        recipe.repair_spots.clear();
        recipe.sampled_repairs = None;
        recipe.skin = None;
        recipe.makeup = None;
        recipe.portrait = None;
        recipe.features = None;
        recipe.composite = None;
        recipe.external.clear();
        match prefix {
            super::SourcePrefix::BaseOnly => {}
            super::SourcePrefix::ColorBeforeLocalLut => {
                recipe.luma_curve = None;
                recipe.curves = None;
            }
            super::SourcePrefix::ColorThroughMono => {
                recipe.luma_curve = None;
                recipe.curves = None;
                recipe.local_lut = None;
                recipe.color_ops = None;
                recipe.mix = None;
                recipe.split = None;
                recipe.grading = None;
            }
            super::SourcePrefix::ColorThroughLocals => {
                recipe.luma_curve = None;
                recipe.curves = None;
                recipe.local_lut = None;
                recipe.color_ops = None;
                recipe.mix = None;
                recipe.split = None;
                recipe.grading = None;
                recipe.mono = None;
                recipe.local_regions.clear();
                recipe.manual_masks = None;
                recipe.analysis = None;
                recipe.person = None;
                recipe.auto_masks.clear();
            }
        }
        let mut plan = self.clone();
        plan.recipe = recipe;
        plan
    }

    /// 仅测试：经正常编译入口注入合成色彩步骤，验证扩展接缝。
    #[cfg(test)]
    pub(crate) fn compile_with_probe(
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        gain: f32,
    ) -> Result<Self, PlanError> {
        let mut snapshot = snapshot.clone();
        snapshot.synthetic_probe = Some(gain);
        Self::compile(&snapshot, target)
    }

    /// 计划携带的曲线算子。全中性时为 `None`，执行侧走旁路。
    #[must_use]
    pub const fn curves_ops(&self) -> Option<&crate::CurveOps> {
        self.recipe.curves.as_ref()
    }

    /// 计划携带的颜色混合算子。全中性时为 `None`。
    #[must_use]
    pub const fn mix_ops(&self) -> Option<&crate::ColorMixOps> {
        self.recipe.mix.as_ref()
    }

    /// C20：是否有生效胶片段。正式分派据此先于形变 Fit／整图块分派。
    #[must_use]
    pub const fn has_film(&self) -> bool {
        self.recipe.film.is_some()
    }

    /// C20：计划携带的胶片算子，供预算／缓存／分派按同一足迹取键。
    #[must_use]
    pub const fn film_ops(&self) -> Option<&crate::FilmOps> {
        self.recipe.film.as_ref()
    }

    /// V3-04/3.2：缩放显影快路径能否表达完整计划。
    ///
    /// `CIRAWFilter` 按尺度出图只在显影阶段生效，之后的所有成像步骤都作用在**成片网格**上，
    /// 无法用一张缩小显影图代替。因此仅当计划恰好只有 `DevelopRaw`（曝光与白平衡已由显影
    /// 按尺度表达一次）时才可走快路径；曲线、锐化、降噪、裁剪、局部、胶片、合成等任一步骤
    /// 出现都必须退避到完整计划，否则适窗会静默漏掉这些效果、与成片不一致。
    #[must_use]
    pub fn can_raw_fit_fast(&self) -> bool {
        !self.has_effective_layer_tree()
            && self.steps.len() == 1
            && matches!(self.steps.first(), Some(PlanStep::DevelopRaw { .. }))
    }

    /// FIX10：计划是否带有生效图层树。图层树在完整 O 格上合成，任何跳过完整合成
    /// 的快路（缩放显影、适窗曝光缓存）都必须先核对它。
    #[must_use]
    pub fn has_effective_layer_tree(&self) -> bool {
        self.recipe
            .layer_tree
            .as_ref()
            .is_some_and(crate::LayerTreeBinding::is_effective)
    }

    /// C33：是否有生效镜头虚化。正式分派据此在形变 Fit／块快路之前走统一散景生产者。
    #[must_use]
    pub fn has_lens(&self) -> bool {
        self.recipe
            .lens
            .as_ref()
            .is_some_and(crate::LensOps::is_effective)
    }

    /// V3-21：是否有生效景深或动态模糊。与 `has_lens` 一样要求完整格共享帧生产者，
    /// 导出分带据此在形变 Fit／块快路之前先生成一张完整 O 格帧再逐带取片。
    #[must_use]
    pub fn has_photo_blur(&self) -> bool {
        self.recipe.photo_blur.is_some()
    }

    /// V4-15：景深/动态模糊段是否为修正解释（段版本 2）。
    #[must_use]
    pub fn photo_blur_corrected(&self) -> bool {
        self.recipe
            .photo_blur
            .as_ref()
            .is_some_and(|ops| ops.corrected)
    }

    /// V3-21：把自动景深的确认深度栅格装配进执行配方。
    ///
    /// 深度对象的内容身份已在段 `depth_ref.content_hex` 里进入 [`Self::plan_id`]，
    /// 这里只补执行所需的栅格场，不改身份、不改步骤、不改目标。
    /// 手工景深与仅动态模糊无需深度，传 `None` 时不改变计划。
    #[must_use]
    pub fn with_photo_blur_depth(mut self, depth: Option<crate::LensOps>) -> Self {
        if depth.is_some() {
            self.recipe.photo_blur_depth = depth;
        }
        self
    }

    /// V4-15/13：设置景深/拖影交互预览的等比工作格上限框（宽,高）。
    ///
    /// 只改变目标执行计划（在模糊算子前按此框缩小完整照片格），不改成像身份、
    /// 步骤或目标；`None` 或实际工作格等于完整成片网格时按完整网格求值。
    #[must_use]
    pub const fn with_photo_blur_work_box(mut self, work: Option<(u32, u32)>) -> Self {
        self.photo_blur_work_box = work;
        self
    }

    /// V4-15/13：当前计划的景深/拖影交互工作格上限框。
    #[must_use]
    pub const fn photo_blur_work_box(&self) -> Option<(u32, u32)> {
        self.photo_blur_work_box
    }

    /// V4-15/13：生效的景深/拖影启用项（景深, 动态模糊），用于按项预租工作缓冲。
    #[must_use]
    pub fn photo_blur_items(&self) -> (bool, bool) {
        self.recipe
            .photo_blur
            .as_ref()
            .map_or((false, false), |ops| {
                (ops.dof.is_some(), ops.motion.is_some())
            })
    }

    /// V3-22：把图层树的逐像素求值场（素材/覆盖/供体色）装配进执行配方。
    ///
    /// 树本体与节点内容身份已在快照派生时进入 [`Self::plan_id`]；这里只补执行所需的
    /// 场数据，不改身份、不改步骤、不改目标。无树绑定时传 `None` 不改变计划。
    #[must_use]
    pub fn with_layer_tree(mut self, binding: Option<crate::LayerTreeBinding>) -> Self {
        if let (Some(existing), Some(binding)) = (self.recipe.layer_tree.as_mut(), binding) {
            // 服务装配的树须与快照派生的树一致，只补场数据，不接受替换树本体。
            debug_assert_eq!(existing.tree, binding.tree);
            existing.inputs = binding.inputs;
        }
        self
    }

    /// V3-25：把生成补片的逐像素数据装配进执行配方。
    ///
    /// 段本体与对象内容身份已在快照派生时进入 [`Self::plan_id`]；这里只补执行所需的
    /// 已核对像素数据，不改身份、不改步骤、不改目标。段本体不一致或缺失时保持 fail closed。
    #[must_use]
    pub fn with_generative(mut self, binding: Option<crate::GenerativeBinding>) -> Self {
        if let (Some(existing), Some(binding)) = (self.recipe.generative.as_mut(), binding) {
            debug_assert_eq!(existing.segment, binding.segment);
            existing.patches = binding.patches;
            existing.expansion = binding.expansion;
            existing.placement_valid = binding.placement_valid;
            existing.expansion_placement_valid = binding.expansion_placement_valid;
        }
        self
    }

    /// Non-neutral visible photo-layer placement consumes an immutable O
    /// region. It cannot use a block computed for the unplaced photo.
    #[must_use]
    pub fn placed_photo(&self) -> bool {
        self.recipe
            .composition()
            .and_then(crate::composition::photo_placement)
            .is_some()
    }

    /// O input rows for an original-size output band (after any film halo).
    #[must_use]
    pub fn placed_photo_rows(
        &self,
        full: crate::Extent,
        y: u32,
        rows: u32,
    ) -> Option<std::ops::Range<u32>> {
        self.recipe
            .composition()
            .and_then(crate::composition::photo_placement)
            .and_then(|t| {
                crate::composition::photo_source_rows(full.width, full.height, y, rows, t)
            })
    }

    /// 按源尺寸派生构图几何（预览、导出、PNG 颜色类型判断都走这一份）。
    ///
    /// # Errors
    ///
    /// 构图角越界，或裁框越出 G／有效源四边形。
    pub fn geometry(&self, source: Extent) -> Result<FrameGeometry, crate::DocumentError> {
        if self.recipe.crop.is_some() {
            FrameGeometry::new_extras(
                source,
                self.recipe.framing,
                self.recipe.crop,
                self.recipe.frame_extras().cloned(),
            )
        } else {
            FrameGeometry::grid_of_extras(
                source,
                self.recipe.framing,
                self.recipe.frame_extras().cloned(),
            )
        }
    }

    /// 成片网格 O 的尺寸；生效画幅扩展在 O 四周加上新增像素。构图角换宽高时，
    /// 这个值同样与源尺寸不同。
    ///
    /// # Errors
    ///
    /// 同 [`Self::geometry`]；扩图放置依据的 O 尺寸不符或尺寸溢出也拒绝。
    pub fn output_extent(&self, source: Extent) -> Result<Extent, crate::DocumentError> {
        let base = self.geometry(source)?.output();
        let Some(binding) = self.recipe.generative() else {
            return Ok(base);
        };
        let Some(expansion) = binding
            .segment
            .expansion
            .as_ref()
            .filter(|expansion| expansion.enabled && binding.expansion_placed())
        else {
            return Ok(base);
        };
        let (width, height) = expansion
            .output_extent((base.width, base.height))
            .map_err(crate::DocumentError::Generative)?;
        Ok(Extent::new(width, height))
    }

    /// V3-25：是否有实际生效的生成项（生效补片或扩图，且空间关系仍有效）。
    #[must_use]
    pub fn has_generative(&self) -> bool {
        self.recipe
            .generative
            .as_ref()
            .is_some_and(crate::GenerativeBinding::is_effective)
    }

    /// 阶段名序列，供诊断与"只调一次"审计使用；直接取注册契约的阶段名。
    #[must_use]
    pub fn stages(&self) -> Vec<&'static str> {
        self.steps.iter().map(|s| s.contract().stage).collect()
    }

    /// 本计划实际采用的算子契约序列；编译与执行共用同一份声明。
    #[must_use]
    pub fn contracts(&self) -> Vec<StepContract> {
        self.steps.iter().map(|s| s.contract()).collect()
    }

    /// 本计划是否声明了需要源块临时量的算子。
    #[must_use]
    pub fn declares_temp(&self) -> bool {
        self.steps.iter().any(|s| s.contract().uses_temp)
    }

    /// 显影阶段的上游带值输入：缓存、I/O 与步骤都从这里取值。
    #[must_use]
    pub const fn develop_inputs(&self) -> DevelopInputs {
        self.recipe.develop
    }

    /// 与 [`Self::develop_inputs`] 同源的显影缓存键。
    #[must_use]
    pub fn develop_key(&self) -> String {
        self.recipe.develop_key.clone()
    }

    /// 计划里的五光调；全零时为 `None`。
    #[must_use]
    pub const fn light_adjustments(&self) -> Option<LightAdjustments> {
        self.recipe.light
    }

    /// 计划里的中灰反差；零时为 `None`。
    #[must_use]
    pub const fn contrast_adjustment(&self) -> Option<ContrastAdjustment> {
        self.recipe.contrast
    }

    /// 计划里的自然饱和度；零时为 `None`。
    #[must_use]
    pub const fn vibrance_adjustment(&self) -> Option<VibranceAdjustment> {
        self.recipe.vibrance
    }

    /// 计划里的统一饱和度；零时为 `None`。
    #[must_use]
    pub const fn saturation_adjustment(&self) -> Option<SaturationAdjustment> {
        self.recipe.saturation
    }

    /// 编译后的构图角、裁框、局部选区和修补点；执行侧只认这一份。
    #[must_use]
    pub const fn framing(&self) -> Framing {
        self.recipe.framing
    }

    #[must_use]
    pub const fn crop(&self) -> Option<CropRect> {
        self.recipe.crop
    }

    #[must_use]
    pub fn local_regions(&self) -> &[LocalRegion] {
        &self.recipe.local_regions
    }

    #[must_use]
    pub fn repair_spots(&self) -> &[crate::repair::RepairSpot] {
        &self.recipe.repair_spots
    }

    /// 活跃邻域阶段的半径表（去雾 → 清晰度 → 纹理）；全默认时为空，不建邻域 scratch。
    #[must_use]
    pub fn neighborhood_radii(&self) -> Vec<u32> {
        self.neighborhood_ops()
            .map_or_else(Vec::new, crate::neighborhood::NeighborhoodOps::radii)
    }

    /// 三项质感的带值配置；全默认时为 `None`。
    #[must_use]
    pub const fn neighborhood_ops(&self) -> Option<crate::neighborhood::NeighborhoodOps> {
        self.recipe.neighborhood
    }

    /// 是否有活跃的 C08 算子：修补点、降噪或锐化。
    ///
    /// 为假时源阶段走原有路径，不额外预留执行缓冲；为真时调用方要在分配前申请
    /// `Work` 租约（设计 D3）。
    #[must_use]
    pub fn c08_active(&self) -> bool {
        if !self.recipe.repair_spots.is_empty() {
            return true;
        }
        self.recipe
            .neighborhood
            .is_some_and(|ops| ops.denoise != 0.0 || ops.sharpen != 0.0)
    }

    /// 本计划消费的已绑定样点表及解释版本；无外部步骤时为 `None`。
    #[must_use]
    pub fn external_sample(&self) -> Option<(&SampleTable, u32)> {
        self.recipe
            .external()
            .first()
            .map(|(_, table, interpretation)| (table.as_ref(), *interpretation))
    }

    /// 计划里的普通图白平衡增益；RAW 或零偏移时为 `None`。
    #[must_use]
    pub const fn ordinary_white_balance_gains(&self) -> Option<[f32; 3]> {
        self.recipe.white_balance
    }
}
