//! 目标无关配方的编译实现；身份与私有状态仍在 plan 所有者一侧。
use super::{
    AnalysisBinding, AnalysisError, AnalysisRequestKey, Arc, BoundInput, CompositeBinding,
    ContrastAdjustment, CropRect, ExternalError, Framing, ImageRecipe, ImagingSnapshot, InputSlot,
    LightAdjustments, LocalLutBinding, LocalLutGroupBinding, LocalLutRef, LocalLutStackStep,
    LocalRegion, LutError, PersonMaskBinding, PlanError, PlanStep, RenderTarget,
    SUPPORTED_INTERPRETATIONS, SampleTable, SaturationAdjustment, VerifiedLut, VibranceAdjustment,
    digest, extend_canonical, extend_composite_canonical, extend_makeup_canonical,
    extend_person_canonical, extend_portrait_canonical, extend_skin_canonical,
    extend_warp_canonical, ordinary_white_balance_gains,
};
use crate::auto_mask::extend_auto_canonical;

impl ImageRecipe {
    /// 一次解释快照：既有 getter 的口径逐项收拢到这里，数值核不变。
    ///
    /// # Errors
    ///
    /// 有引用却无绑定、引用与绑定不一致、槽位重复或解释不受支持。
    #[allow(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "一次按既有顺序逐项解释并校验全部绑定，拆开反而会丢掉错误优先级与配对"
    )]
    /// 既有 12 参入口：不装配固定范围对象，转发到 [`Self::of_with_ranges`] 的空表。
    #[allow(
        clippy::too_many_arguments,
        reason = "既有编译入口签名不变，仅转发空范围表"
    )]
    fn of(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        analysis: Option<&AnalysisBinding>,
        person: Option<&PersonMaskBinding>,
        composite: Option<(&CompositeBinding, &AnalysisRequestKey)>,
        local_luts: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        auto_masks: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
    ) -> Result<Self, PlanError> {
        Self::of_with_ranges(
            snapshot,
            inputs,
            analysis,
            person,
            composite,
            local_luts,
            skin,
            warp,
            makeup,
            None,
            auto_masks,
            &[],
            composition,
            lens,
        )
    }

    /// 装配固定范围对象的新入口；实际消费的对象由窄编译入口核对后传入。
    #[allow(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "一次按既有顺序逐项解释并校验全部绑定，拆开反而会丢掉错误优先级与配对"
    )]
    fn of_with_ranges(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        analysis: Option<&AnalysisBinding>,
        person: Option<&PersonMaskBinding>,
        composite: Option<(&CompositeBinding, &AnalysisRequestKey)>,
        local_luts: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        portrait: Option<&crate::PortraitBinding>,
        auto_masks: &[crate::AutoMaskBinding],
        ranges: &[crate::manual_mask::RangeBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
    ) -> Result<Self, PlanError> {
        let references = &snapshot.external_refs;
        if references.len() > 1 {
            return Err(PlanError::External(ExternalError::SlotLimit));
        }
        if inputs.len() != references.len() {
            return Err(PlanError::External(ExternalError::MissingBinding));
        }
        let mut external = Vec::with_capacity(references.len());
        for reference in references {
            if !SUPPORTED_INTERPRETATIONS.contains(&reference.interpretation) {
                return Err(PlanError::External(
                    ExternalError::UnsupportedInterpretation,
                ));
            }
            let bound = inputs
                .iter()
                .find(|input| input.reference.slot == reference.slot)
                .ok_or(PlanError::External(ExternalError::MissingBinding))?;
            if &bound.reference != reference {
                return Err(PlanError::External(ExternalError::ReferenceMismatch));
            }
            if bound.content_id != reference.content_id
                || bound.table.content_id() != reference.content_id
            {
                return Err(PlanError::External(ExternalError::ContentMismatch));
            }
            external.push((
                reference.slot,
                Arc::clone(&bound.table),
                reference.interpretation,
            ));
        }
        // C14：方案里有启用的人物区时必须有按确切前缀解析出的附件；附件不能自证。
        let person_binding = match person {
            Some(binding) => {
                if binding.reference().source_hex != snapshot.source.as_hex()
                    || binding.reference().develop_key != snapshot.develop_key()
                {
                    return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
                }
                Some(binding.clone())
            }
            None => None,
        };
        // C14 几何即使局部效果参数全零也仍可被 C15 消费；只按启用与几何有效性判定。
        let person_regions = snapshot
            .local_regions
            .iter()
            .filter(|region| region.enabled && region.geometry.is_effective())
            .filter_map(|region| match &region.geometry {
                crate::local::RegionGeometry::Person { object_id, .. } => Some(object_id.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if person_regions.is_empty() && person_binding.is_some() {
            return Err(PlanError::Analysis(AnalysisError::PersonMaskMismatch));
        }
        for object_id in &person_regions {
            let matches = person_binding
                .as_ref()
                .is_some_and(|binding| binding.reference().object_id == *object_id);
            if !matches {
                return Err(PlanError::Analysis(AnalysisError::MissingPersonObject));
            }
        }
        // C18：启用且非中性的主体／天空区必须各自解析到同类型的确认附件；
        // 停用或三项中性的区不查对象，也不追加成像身份。
        let mut auto_bindings: Vec<crate::AutoMaskBinding> = Vec::new();
        for region in snapshot.local_regions.iter().filter(|r| r.is_effective()) {
            if let crate::local::RegionGeometry::Auto {
                auto_kind,
                object_id,
                ..
            } = &region.geometry
            {
                let binding = auto_masks
                    .iter()
                    .find(|binding| {
                        binding.kind() == *auto_kind && binding.object_id() == *object_id
                    })
                    .ok_or(PlanError::Analysis(AnalysisError::MissingAutoObject))?;
                let reference = binding.reference();
                if reference.source_hex != snapshot.source.as_hex()
                    || reference.develop_key != snapshot.develop_key()
                {
                    return Err(PlanError::Analysis(AnalysisError::AutoMaskMismatch));
                }
                if !auto_bindings.iter().any(|used| {
                    used.kind() == binding.kind() && used.object_id() == binding.object_id()
                }) {
                    auto_bindings.push(binding.clone());
                }
            }
        }
        // V3-11：手动蒙版引用的固定范围对象必须各自解析到同 ID 的已核对绑定。
        // 范围对象按源身份/尺寸/几何/版本/内容校验（审阅 R2），不含显影键；
        // 调用方（窄编译入口）已做这些校验，这里只核对 ID 覆盖完整与去重。
        let mut range_bindings: Vec<crate::manual_mask::RangeBinding> = Vec::new();
        // FIX09 T06：无绑定编译入口（`of` 转发空表）用于显影/识别/准备解码，本就不解析
        // 范围对象；此时不强制 wanted 的绑定，否则含自动蒙版的快照在这类入口上会误报
        // MissingRangeObject。正式入口由 service 的 resolve_range_attachments 保证
        // 「有引用但缺对象」先报错，不会以空表进入，fail-closed 不受影响。
        if !ranges.is_empty() {
            for object_id in snapshot.range_object_ids() {
                let binding = ranges
                    .iter()
                    .find(|range| range.object_id == object_id)
                    .ok_or(AnalysisError::MissingRangeObject)
                    .map_err(PlanError::Analysis)?;
                range_bindings.push(binding.clone());
            }
        }
        // V3-15：肤色保护覆盖从已解析的 range_bindings 按光色段引用取；缺对象为 None
        // （待设置/停用不阻碍调色；生效依赖失联由服务在接纳端 fail closed）。
        let skin_protection = snapshot
            .light_color
            .as_ref()
            .and_then(|segment| segment.skin_protection.as_ref())
            .filter(|protection| protection.enabled)
            .and_then(|protection| {
                range_bindings
                    .iter()
                    .find(|binding| binding.object_id == protection.range_object_id)
                    .map(|binding| binding.coverage.clone())
            });
        // C15：槽中期望的人物对象必须与方案一致；皮肤附件不能自证绑定。
        // 总关或全中性且无点时，不查皮肤对象、不追加身份。
        let skin_binding = skin
            .filter(|binding| !binding.params().is_neutral() || !binding.spots().is_empty())
            .map(|binding| {
                let reference = binding.mask().reference();
                if reference.source_hex != snapshot.source.as_hex()
                    || reference.develop_key != snapshot.develop_key()
                    || !person_regions.contains(&reference.person_object_id.as_str())
                {
                    return Err(PlanError::Analysis(AnalysisError::SkinMaskMismatch));
                }
                Ok(binding.clone())
            })
            .transpose()?;
        // C16：形变槽存在时必须交来已核对对象，且绑定源、显影与上游人物对象一致。
        // 对象本体再编译一次确认一一对应；全中性对象不装配、不追加身份。
        let warp_binding = warp
            .filter(|binding| binding.object().is_effective())
            .map(|binding| {
                let develop_key = snapshot.develop_key();
                binding
                    .validate(snapshot.source.as_hex(), &develop_key, &person_regions)
                    .map_err(PlanError::Warp)?;
                binding.object().compile().map_err(PlanError::Warp)?;
                Ok(binding.clone())
            })
            .transpose()?;
        // V3-17：形变段自包含（范围对象由服务按引用绑定），这里只确认位移场可逆；
        // 生效段才装配，停用或中性段不追加身份、不插入步骤。
        let refine_binding = snapshot
            .refine
            .as_ref()
            .filter(|seg| seg.is_effective())
            .map(|seg| {
                seg.compile()
                    .map_err(|_| PlanError::Warp(crate::WarpError::NotInvertible))?;
                Ok::<_, PlanError>(seg.clone())
            })
            .transpose()?;
        // C18 自动区身份按稳定区顺序追加；不进 canonical_no_local，块键另按读集取键。
        // C17：全中性槽不查覆盖对象、不追加身份；活跃槽必须与确切人物范围和显影
        // 前缀吻合，解释版本也必须与槽一致。覆盖内容自洽由 MakeupMask::new 完成。
        let makeup_binding = makeup
            .filter(|binding| !binding.params().is_neutral())
            .map(|binding| {
                binding
                    .params()
                    .validate()
                    .map_err(|_| PlanError::Analysis(AnalysisError::WeightOutOfRange))?;
                let reference = binding.mask().reference();
                if reference.source_hex != snapshot.source.as_hex()
                    || reference.develop_key != snapshot.develop_key()
                    || !person_regions.contains(&reference.person_object_id.as_str())
                {
                    return Err(PlanError::Analysis(AnalysisError::MakeupMaskMismatch));
                }
                if reference.person_range_id.is_empty() || reference.interpretation == 0 {
                    return Err(PlanError::Analysis(AnalysisError::MakeupMaskMismatch));
                }
                Ok(binding.clone())
            })
            .transpose()?;
        // V3-15：逐人精修绑定自洽；无生效条目时不装配、不追加身份。
        // 条目的范围对象由服务按引用解析并核对源/显影，这里只收已核对的绑定。
        let portrait_binding = portrait
            .filter(|binding| binding.entries().iter().any(|b| b.entry().is_effective()))
            .cloned();
        // V3-16：从快照按人段各条目的 features 与已核对范围自派生五官/头发/妆容绑定。
        // 生效项缺对象即 fail closed；无 features 段时返回 None，既有路径零影响。
        let features_binding =
            crate::binding_from_portrait_features(snapshot.portrait.as_ref(), &range_bindings)
                .map_err(PlanError::Analysis)?;
        // 复合绑定在曲线后、混色前插入唯一一个类型化步骤；校验请求键与内容自洽。
        let composite_binding = match composite {
            Some((binding, expected)) => {
                let develop_key = snapshot.develop_key();
                binding
                    .validate(expected, snapshot.source.as_hex(), &develop_key)
                    .map_err(PlanError::Composite)?;
                Some(binding.clone())
            }
            None => None,
        };
        // C19：合成绑定自洽，且栈中的合成段必须与快照一致；未启用时不装配。
        let composition_binding = match composition {
            Some(binding) => {
                binding
                    .validate()
                    .map_err(|_| PlanError::Composition(crate::CompositionError::InvalidAsset))?;
                if binding.stack.canonical().is_empty()
                    || binding.stack != snapshot.composition.clone().unwrap_or_default()
                {
                    return Err(PlanError::Composition(
                        crate::CompositionError::InvalidAsset,
                    ));
                }
                Some(binding.clone())
            }
            None => None,
        };
        let mut steps = snapshot.steps();
        if skin_binding.is_some() {
            // 即使曲线中性也要有确定的锚点：C08 源阶段之后、曲线／LUT 之前。
            let at = steps
                .iter()
                .rposition(|step| {
                    matches!(
                        step,
                        PlanStep::RepairSpots
                            | PlanStep::Denoise { .. }
                            | PlanStep::Dehaze { .. }
                            | PlanStep::Clarity { .. }
                            | PlanStep::Texture { .. }
                            | PlanStep::Sharpen { .. }
                    )
                })
                .map_or(0, |index| index + 1);
            steps.insert(at, PlanStep::SkinRefinement);
        }
        if makeup_binding.is_some() {
            // 与皮肤相同锚点：C08 源阶段之后、曲线／LUT 之前；唇色→腮红在算子内部定序。
            let at = steps
                .iter()
                .rposition(|step| {
                    matches!(
                        step,
                        PlanStep::RepairSpots
                            | PlanStep::Denoise { .. }
                            | PlanStep::Dehaze { .. }
                            | PlanStep::Clarity { .. }
                            | PlanStep::Texture { .. }
                            | PlanStep::Sharpen { .. }
                            | PlanStep::SkinRefinement
                    )
                })
                .map_or(0, |index| index + 1);
            steps.insert(at, PlanStep::Makeup);
        }
        if portrait_binding.is_some() {
            // V3-15：与皮肤/美妆同锚点，在美妆之后、曲线／LUT 之前。
            let at = steps
                .iter()
                .rposition(|step| {
                    matches!(
                        step,
                        PlanStep::RepairSpots
                            | PlanStep::Denoise { .. }
                            | PlanStep::Dehaze { .. }
                            | PlanStep::Clarity { .. }
                            | PlanStep::Texture { .. }
                            | PlanStep::Sharpen { .. }
                            | PlanStep::SkinRefinement
                            | PlanStep::Makeup
                    )
                })
                .map_or(0, |index| index + 1);
            steps.insert(at, PlanStep::PortraitRefinement);
        }
        if features_binding.is_some() {
            // V3-16：紧随 V3-15 精修之后、曲线／LUT 之前；与源阶段同一锚点。
            let at = steps
                .iter()
                .rposition(|step| {
                    matches!(
                        step,
                        PlanStep::SkinRefinement
                            | PlanStep::Makeup
                            | PlanStep::PortraitRefinement
                            | PlanStep::RepairSpots
                            | PlanStep::Denoise { .. }
                            | PlanStep::Dehaze { .. }
                            | PlanStep::Clarity { .. }
                            | PlanStep::Texture { .. }
                            | PlanStep::Sharpen { .. }
                    )
                })
                .map_or(0, |index| index + 1);
            steps.insert(at, PlanStep::FeatureRefinement);
        }
        if composite_binding.is_some() {
            Self::insert_composite_step(&mut steps);
        }
        // C21：镜头虚化在完整照片格 P 上执行，位于形变/构图之后、C19 放置与合成之前。
        if lens.is_some_and(crate::LensOps::is_effective) {
            steps.push(PlanStep::LensBlur);
        }
        // V3-21：景深 → 动态模糊，紧随旧镜头虚化（新旧景深由文档校验互斥）之后、
        // C19 照片层放置与合成之前。两项都开时按此固定顺序，动态模糊的全保护处
        // 保留进入该步的景深结果。各自只按生效子项装配。
        if let Some(segment) = snapshot.photo_blur.as_ref() {
            if segment
                .depth
                .as_ref()
                .is_some_and(crate::DepthOfFieldItem::is_effective)
            {
                steps.push(PlanStep::DepthOfField);
            }
            if segment
                .motion
                .as_ref()
                .is_some_and(crate::MotionBlurItem::is_effective)
            {
                steps.push(PlanStep::MotionBlur);
            }
        }
        if composition_binding.is_some() {
            // O 网格合成：构图／裁剪之后，取样／输出之前。
            steps.push(PlanStep::CompositionLayers);
        }
        // C20：胶片效果在完整 O 格上按 质感 → 辉光 → 颗粒 固定次序追加。
        // 只有有效分量才装配；无有效分量时旧路径完全不变。
        let film_ops = snapshot.film_style.as_ref().and_then(|style| {
            style.has_effective().then(|| {
                crate::FilmOps::from_style(style, crate::grain_seed(snapshot.source.as_hex()))
            })
        });
        if let Some(film) = film_ops.as_ref() {
            if film.texture.is_some() {
                steps.push(PlanStep::FilmTexture);
            }
            if film.glow.is_some() {
                steps.push(PlanStep::FilmGlow);
            }
            if film.grain.is_some() {
                steps.push(PlanStep::FilmGrain);
            }
        }
        // V3-20：构图后光效在 C20 胶片之后追加；柔焦/辉光为有限邻域。
        // 指定皮肤覆盖是逐像素权重，由执行侧随像素传入；这里先装配无覆盖的算子。
        let (color_ops, lut_color_anchor) =
            snapshot.creative_style.as_ref().map_or((None, 0), |seg| {
                crate::ColorOps::from_segment_with_anchor(seg, 0.0)
            });
        let v2 = snapshot
            .creative_style
            .as_ref()
            .is_some_and(|seg| seg.version >= crate::CREATIVE_STYLE_V2_SEGMENT_VERSION);
        let creative_effects = snapshot
            .creative_style
            .as_ref()
            .and_then(|seg| seg.effects.as_ref());
        let mut film_ops = film_ops;
        // V4-14/7：v2 扩展启用且非零时接管同类效果，基础档位只求值一次；停用/归零恢复基础。
        if v2 && let Some(film) = film_ops.as_mut() {
            if creative_effects
                .and_then(|e| e.glow_ext.as_ref())
                .is_some_and(|s| s.component.is_effective())
            {
                film.glow = None;
            }
            if creative_effects
                .and_then(|e| e.grain_size.as_ref())
                .is_some_and(|s| s.component.is_effective())
            {
                film.grain = None;
            }
        }
        let effect_ops = crate::EffectOps::from_stack(
            creative_effects,
            film_ops.as_ref().and_then(|film| film.glow),
            film_ops
                .as_ref()
                .and_then(|film| film.grain.map(|(u, _)| u)),
            crate::grain_seed(snapshot.source.as_hex()),
            v2,
        );
        if color_ops.is_some() {
            steps.push(PlanStep::CreativeColor);
        }
        if effect_ops.is_some() {
            steps.push(PlanStep::CreativeEffects);
        }
        // 单 LUT 与复合同位：都落在曲线后、混色前；两者并存时复合在前。
        // FIX09 T02：LUT scope 按蒙版权重混合，自动/固定范围蒙版必须用同一份已核对
        // 绑定编译，不能用空表把范围组件判 broken（否则 scoped LUT 全旁路）。
        let local_lut_binding = Self::local_lut_step(
            snapshot,
            local_luts,
            &range_bindings,
            &mut steps,
            lut_color_anchor,
        )?;
        // C16：形变在源网格算子（含局部增益）之后、构图取样之前。它在 W 像素中心
        // 反查 q=A(M(w)) 一次取源值，所以必须排在所有 S 域逐像素算子之后。
        if warp_binding.is_some() || refine_binding.is_some() {
            let at = steps
                .iter()
                .position(|step| matches!(step, PlanStep::Framing))
                .unwrap_or(steps.len());
            steps.insert(at, PlanStep::GeometricWarp);
        }
        // 白平衡增益与步骤里的带值偏移同源：从编译出的步骤取，不再执行期回读快照。
        let white_balance = steps.iter().find_map(|step| match step {
            PlanStep::OrdinaryWhiteBalance {
                temperature_offset,
                tint_offset,
            } => Some(ordinary_white_balance_gains(
                *temperature_offset,
                *tint_offset,
            )),
            _ => None,
        });
        // 成像身份的规范输入在这里一次性固定；分析与复合绑定同时纳入内容与映射。
        let mut canonical = snapshot.canonical();
        if let Some(binding) = analysis {
            extend_canonical(&mut canonical, binding);
        }
        if let Some(binding) = person_binding.as_ref() {
            extend_person_canonical(&mut canonical, binding);
        }
        if let Some(binding) = skin_binding.as_ref() {
            extend_skin_canonical(&mut canonical, binding);
        }
        if let Some(binding) = makeup_binding.as_ref() {
            extend_makeup_canonical(&mut canonical, binding);
        }
        if let Some(binding) = portrait_binding.as_ref() {
            extend_portrait_canonical(&mut canonical, binding);
        }
        if let Some(binding) = features_binding.as_ref() {
            crate::extend_features_canonical(&mut canonical, binding);
        }
        if let Some(binding) = warp_binding.as_ref() {
            extend_warp_canonical(&mut canonical, binding);
        }
        for binding in &auto_bindings {
            extend_auto_canonical(&mut canonical, binding);
        }
        // V3-11/R3：实际消费的固定范围对象内容进成像身份；LUT 前底图仍可复用。
        for binding in &range_bindings {
            canonical.extend(crate::manual_mask_range::range_canonical(binding));
        }
        if let Some(binding) = composite_binding.as_ref() {
            extend_composite_canonical(&mut canonical, binding);
        }
        if let Some(binding) = local_lut_binding.as_ref() {
            canonical.extend(binding.canonical());
        }
        if let Some(binding) = composition_binding.as_ref() {
            canonical.extend(binding.canonical());
        }
        if let Some(ops) = lens
            && ops.is_effective()
        {
            canonical.extend(ops.imaging_canonical());
        }
        // 块键全局部分：同一批绑定，但基础规范串去掉局部笔画区。
        let mut canonical_no_local = snapshot.canonical_without_local();
        if let Some(binding) = analysis {
            extend_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = person_binding.as_ref() {
            extend_person_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = skin_binding.as_ref() {
            extend_skin_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = portrait_binding.as_ref() {
            extend_portrait_canonical(&mut canonical_no_local, binding);
        }
        // V3-11/R3：范围对象内容进块键全局部分（它是基础形状，非局部笔画）。
        for binding in &range_bindings {
            canonical_no_local.extend(crate::manual_mask_range::range_canonical(binding));
        }
        // 形变全量值留在成像/票身份；准确块键由 W→M(W)→S 的局部有序贡献构成。
        if let Some(binding) = composite_binding.as_ref() {
            extend_composite_canonical(&mut canonical_no_local, binding);
        }
        if let Some(binding) = local_lut_binding.as_ref() {
            canonical_no_local.extend(binding.canonical());
        }
        // C21：虚化后缀依赖焦点/强度/深度内容，进块键的全局部分。
        if let Some(ops) = lens
            && ops.is_effective()
        {
            canonical_no_local.extend(ops.imaging_canonical());
        }
        let imaging_id = digest(&canonical);
        Ok(Self {
            steps,
            develop: snapshot.develop_inputs(),
            develop_key: snapshot.develop_key(),
            canonical,
            canonical_no_local,
            imaging_id,
            white_balance,
            hdr_highlight: snapshot
                .hdr
                .as_ref()
                .and_then(|seg| crate::HdrHighlightOps::from_ev(seg.effective_highlight_ev())),
            light: snapshot.light_adjustments(),
            contrast: snapshot.contrast_adjustment(),
            vibrance: snapshot.vibrance_adjustment(),
            saturation: snapshot.saturation_adjustment(),
            neighborhood: snapshot.neighborhood_ops(),
            curves: {
                let curves_off = snapshot
                    .light_color
                    .as_ref()
                    .is_some_and(|seg| !seg.groups.curves);
                if curves_off {
                    None
                } else {
                    crate::CurveOps::from_curves(&snapshot.curves)
                }
            },
            mix: {
                let split_off = snapshot
                    .light_color
                    .as_ref()
                    .is_some_and(|seg| !seg.groups.split);
                if split_off {
                    None
                } else {
                    crate::ColorMixOps::from_mix(&snapshot.color_mix)
                }
            },
            luma_curve: snapshot.light_color.as_ref().and_then(|seg| {
                if seg.groups.curves {
                    crate::LumaCurveOps::from_curve(seg.luma_curve.as_ref())
                } else {
                    None
                }
            }),
            split: snapshot.light_color.as_ref().and_then(|seg| {
                if seg.groups.split {
                    crate::SplitOps::from_split(seg.split.as_ref())
                } else {
                    None
                }
            }),
            grading: snapshot.light_color.as_ref().and_then(|seg| {
                let mono_on = seg.monochrome.as_ref().is_some_and(|m| m.enabled);
                if seg.groups.grading && !mono_on {
                    crate::GradingOps::from_grading(seg.grading.as_ref())
                } else {
                    None
                }
            }),
            mono: snapshot
                .light_color
                .as_ref()
                .and_then(|seg| crate::MonoOps::from_mono(seg.monochrome.as_ref())),
            external,
            framing: snapshot.framing,
            crop: snapshot.crop,
            frame_extras: snapshot.frame_extras.clone(),
            manual_masks: snapshot.manual_masks.clone(),
            local_regions: snapshot.local_regions.clone(),
            repair_spots: snapshot.repair_spots.clone(),
            sampled_repairs: snapshot.sampled_repairs.clone(),
            analysis: analysis.cloned(),
            person: person_binding,
            composite: composite_binding,
            local_lut: local_lut_binding,
            skin: skin_binding,
            warp: warp_binding,
            makeup: makeup_binding,
            portrait: portrait_binding,
            features: features_binding,
            refine: refine_binding,
            auto_masks: auto_bindings,
            range_bindings,
            skin_protection,
            composition: composition_binding,
            // V3-22：树本体从快照派生进配方与身份；逐像素场由服务在窄入口注入。
            layer_tree: snapshot
                .layer_composition
                .clone()
                .map(|tree| crate::LayerTreeBinding {
                    tree,
                    inputs: crate::TreeInputs::default(),
                }),
            // V3-25：生成段本体从快照进配方与身份；补片像素数据由服务在窄入口注入。
            generative: snapshot
                .generative
                .clone()
                .map(|segment| crate::GenerativeBinding {
                    patches: vec![None; segment.patches.len()],
                    placement_valid: vec![true; segment.patches.len()],
                    expansion_placement_valid: true,
                    segment,
                    expansion: None,
                }),
            film: film_ops,
            color_ops,
            effect_ops,
            lens: lens.cloned(),
            // V3-21：从确认段派生算子参数；不引入新绑定，覆盖对象由服务按引用求值。
            photo_blur: snapshot
                .photo_blur
                .as_ref()
                .and_then(crate::PhotoBlurOps::from_segment),
            // 自动景深的深度栅格绑定在窄编译入口装配；此处默认无（手工/动态不构造假深度）。
            photo_blur_depth: None,
            #[cfg(test)]
            probe: snapshot.synthetic_probe,
        })
    }

    /// 在曲线之后、颜色混合之前插入复合步骤；曲线中性时仍要有确定位置。
    fn insert_composite_step(steps: &mut Vec<PlanStep>) {
        let at = match steps.iter().position(|s| matches!(s, PlanStep::Curves)) {
            Some(curves_at) => curves_at + 1,
            None => steps
                .iter()
                .position(|s| matches!(s, PlanStep::ColorMix))
                .unwrap_or(steps.len()),
        };
        steps.insert(at, PlanStep::Composite);
    }

    /// 核对文档单槽或有序栈与附件，并在曲线（与复合）之后、颜色混合之前插入 LUT 组步骤。
    ///
    /// 旧单槽固定锚点为创意调色之前；新栈以 `color_order` 中 LUT 键的位置经
    /// `stack_anchor` 传入，组内条目连续执行。停用、零强度与失效范围蒙版条目不编步骤。
    fn mask_scope_active(
        snapshot: &ImagingSnapshot,
        mask_id: Option<crate::manual_mask::MaskId>,
    ) -> bool {
        match mask_id {
            None => true,
            Some(id) => snapshot.manual_masks.as_ref().is_some_and(|segment| {
                segment
                    .masks
                    .iter()
                    .any(|mask| mask.id == id && mask.enabled && mask.has_source())
            }),
        }
    }

    fn local_lut_step(
        snapshot: &ImagingSnapshot,
        luts: Option<&[VerifiedLut]>,
        ranges: &[crate::manual_mask::RangeBinding],
        steps: &mut Vec<PlanStep>,
        stack_anchor: usize,
    ) -> Result<Option<LocalLutGroupBinding>, PlanError> {
        let attachments = luts.unwrap_or(&[]);
        let mut compiled: Vec<LocalLutStackStep> = Vec::new();
        let mut color_anchor = 0usize;
        if let Some(stack) = snapshot.lut_stack.as_ref() {
            color_anchor = stack_anchor;
            for entry in &stack.entries {
                if !entry.is_effective() {
                    continue;
                }
                let reference = entry.reference();
                if !Self::mask_scope_active(snapshot, reference.mask_id) {
                    continue;
                }
                let lut = attachments
                    .iter()
                    .find(|lut| {
                        lut.content_sha256() == reference.content_sha256
                            && lut.interpretation() == reference.interpretation
                    })
                    .ok_or(if attachments.is_empty() {
                        PlanError::Lut(LutError::MissingBinding)
                    } else {
                        PlanError::Lut(LutError::ReferenceMismatch)
                    })?;
                lut.matches(&reference).map_err(PlanError::Lut)?;
                let Some(binding) = Self::scoped_lut_step(snapshot, lut, &reference, ranges) else {
                    continue;
                };
                compiled.push(LocalLutStackStep {
                    entry_id: entry.id,
                    binding,
                });
            }
        } else {
            let Some(reference) = snapshot.local_lut.as_ref().filter(|r| r.is_effective()) else {
                return Ok(None);
            };
            if !Self::mask_scope_active(snapshot, reference.mask_id) {
                return Ok(None);
            }
            let Some(first) = attachments.first() else {
                return Err(PlanError::Lut(LutError::MissingBinding));
            };
            first.matches(reference).map_err(PlanError::Lut)?;
            if let Some(binding) = Self::scoped_lut_step(snapshot, first, reference, ranges) {
                compiled.push(LocalLutStackStep {
                    entry_id: 0,
                    binding,
                });
            }
        }
        if compiled.is_empty() {
            return Ok(None);
        }
        let group = LocalLutGroupBinding::new(compiled, color_anchor).map_err(PlanError::Lut)?;
        let after = steps.iter().rposition(|step| {
            matches!(step, PlanStep::Curves | PlanStep::Composite) || {
                #[cfg(test)]
                {
                    matches!(step, PlanStep::SyntheticProbe { .. })
                }
                #[cfg(not(test))]
                {
                    false
                }
            }
        });
        let at = match after {
            Some(index) => index + 1,
            None => steps
                .iter()
                .position(|step| {
                    matches!(
                        step,
                        PlanStep::ExternalSample { .. }
                            | PlanStep::ColorMix
                            | PlanStep::LocalAdjustments
                            | PlanStep::Framing
                            | PlanStep::Crop
                    )
                })
                .unwrap_or(steps.len()),
        };
        steps.insert(at, PlanStep::LocalLut);
        Ok(Some(group))
    }

    /// 构造单条生效 LUT 步骤并解析其蒙版范围；范围缺失、停用或无来源时旁路（fail closed）。
    fn scoped_lut_step(
        snapshot: &ImagingSnapshot,
        lut: &VerifiedLut,
        reference: &LocalLutRef,
        ranges: &[crate::manual_mask::RangeBinding],
    ) -> Option<LocalLutBinding> {
        let binding = LocalLutBinding::new(lut.clone(), reference.strength_percent).ok()?;
        let Some(mask_id) = reference.mask_id else {
            return Some(binding);
        };
        let segment = snapshot.manual_masks.as_ref()?;
        let mask_index = segment.masks.iter().position(|mask| mask.id == mask_id)?;
        if !segment.masks[mask_index].enabled || !segment.masks[mask_index].has_source() {
            return None;
        }
        let masks = crate::CompiledMasks::compile(Some(segment), ranges);
        Some(binding.with_scope(crate::lut::LutScope {
            masks,
            mask_index,
            mask_id,
        }))
    }

    pub(crate) const fn white_balance(&self) -> Option<[f32; 3]> {
        self.white_balance
    }
    /// V3-19：从 HDR 段派生的高光算子；无段／关闭／零 EV 时为 `None`。
    pub(crate) const fn hdr_highlight(&self) -> Option<crate::HdrHighlightOps> {
        self.hdr_highlight
    }
    pub(crate) const fn light(&self) -> Option<LightAdjustments> {
        self.light
    }

    pub(crate) const fn contrast(&self) -> Option<ContrastAdjustment> {
        self.contrast
    }

    pub(crate) const fn vibrance(&self) -> Option<VibranceAdjustment> {
        self.vibrance
    }

    pub(crate) const fn saturation(&self) -> Option<SaturationAdjustment> {
        self.saturation
    }

    pub(crate) const fn neighborhood(&self) -> Option<crate::neighborhood::NeighborhoodOps> {
        self.neighborhood
    }

    pub(crate) const fn framing(&self) -> Framing {
        self.framing
    }

    pub(crate) const fn crop(&self) -> Option<CropRect> {
        self.crop
    }

    pub(crate) const fn frame_extras(&self) -> Option<&crate::frame_extras::FrameExtras> {
        self.frame_extras.as_ref()
    }

    pub(crate) fn local_regions(&self) -> &[LocalRegion] {
        &self.local_regions
    }

    pub(crate) fn manual_masks(&self) -> Option<&crate::manual_mask::ManualMaskSegment> {
        self.manual_masks.as_ref()
    }

    pub(crate) fn repair_spots(&self) -> &[crate::repair::RepairSpot] {
        &self.repair_spots
    }

    pub(crate) fn sampled_repairs(&self) -> Option<&crate::sampled_repair::SampledRepairSegment> {
        self.sampled_repairs.as_ref()
    }

    pub(crate) const fn curves_ref(&self) -> Option<&crate::CurveOps> {
        self.curves.as_ref()
    }

    pub(crate) const fn mix_ref(&self) -> Option<&crate::ColorMixOps> {
        self.mix.as_ref()
    }

    pub(crate) const fn luma_curve_ref(&self) -> Option<&crate::LumaCurveOps> {
        self.luma_curve.as_ref()
    }

    pub(crate) const fn split_ref(&self) -> Option<&crate::SplitOps> {
        self.split.as_ref()
    }

    pub(crate) const fn grading_ref(&self) -> Option<&crate::GradingOps> {
        self.grading.as_ref()
    }

    pub(crate) const fn mono_ref(&self) -> Option<&crate::MonoOps> {
        self.mono.as_ref()
    }

    pub(crate) fn external(&self) -> &[(InputSlot, Arc<SampleTable>, u32)] {
        &self.external
    }

    /// BR03 测试消费者：正式入口未装配时恒为 `None`。
    pub(crate) const fn analysis(&self) -> Option<&AnalysisBinding> {
        self.analysis.as_ref()
    }

    /// C14：已解析的确认人物覆盖；正式入口按方案附件装配。
    pub(crate) const fn person(&self) -> Option<&PersonMaskBinding> {
        self.person.as_ref()
    }

    /// C30：显式复合绑定；无绑定时恒为 `None`。
    pub(crate) const fn composite(&self) -> Option<&CompositeBinding> {
        self.composite.as_ref()
    }

    /// C13：已核验的单 LUT 步骤；零强度与无槽时恒为 `None`。
    pub(crate) const fn local_lut(&self) -> Option<&LocalLutGroupBinding> {
        self.local_lut.as_ref()
    }

    /// C15：已核对的确认皮肤输入；未启用或全中性时恒为 `None`。
    pub(crate) const fn skin(&self) -> Option<&crate::SkinBinding> {
        self.skin.as_ref()
    }

    /// C16：已核对的形变对象；未启用或全中性时恒为 `None`。
    pub(crate) const fn warp(&self) -> Option<&crate::WarpBinding> {
        self.warp.as_ref()
    }

    /// C17：已核对的美妆输入；全中性时恒为 `None`。
    pub(crate) const fn makeup(&self) -> Option<&crate::MakeupBinding> {
        self.makeup.as_ref()
    }

    /// V3-15：已核对的逐人精修输入；无生效条目时恒为 `None`。
    pub(crate) const fn portrait(&self) -> Option<&crate::PortraitBinding> {
        self.portrait.as_ref()
    }

    /// V3-16：已派生的五官/头发/妆容输入；无生效部位时恒为 `None`。
    pub(crate) const fn features(&self) -> Option<&crate::FeatureBinding> {
        self.features.as_ref()
    }

    /// V3-17：已派生的形变段；无生效组时恒为 `None`。
    #[must_use]
    pub const fn refine(&self) -> Option<&crate::RefineSegment> {
        self.refine.as_ref()
    }

    /// 生效形变段会使输出 taps 不再由原裁框透明度决定。
    #[must_use]
    pub const fn has_effective_refine(&self) -> bool {
        self.refine.is_some()
    }

    /// 准确绑定的生效形变会使输出 taps 不再由原裁框的透明度决定。
    #[must_use]
    pub const fn has_effective_warp(&self) -> bool {
        self.warp.is_some() || self.refine.is_some()
    }

    /// C18：随确切方案装配的主体／天空覆盖；未生效的区不在其中。
    #[must_use]
    pub fn auto_masks(&self) -> &[crate::AutoMaskBinding] {
        &self.auto_masks
    }

    /// V3-11：随确切方案装配的固定范围对象绑定；供执行侧注入蒙版求值器。
    #[must_use]
    pub fn range_bindings(&self) -> &[crate::manual_mask::RangeBinding] {
        &self.range_bindings
    }

    /// V3-15：已核对的肤色保护覆盖；缺对象时为 `None`（待设置/停用不阻碍调色）。
    pub(crate) const fn skin_protection(&self) -> Option<&crate::CoverageMap> {
        self.skin_protection.as_ref()
    }

    /// C19：随确切方案装配的已核对合成绑定；未启用或空栈时为 `None`。
    #[must_use]
    pub fn composition(&self) -> Option<&crate::CompositionBinding> {
        self.composition.as_ref()
    }

    /// V3-22：随确切方案派生的图层树绑定；树本体进身份，场由服务注入后可读。
    #[must_use]
    pub fn layer_tree(&self) -> Option<&crate::LayerTreeBinding> {
        self.layer_tree.as_ref()
    }

    /// V3-25：随确切方案派生的生成段绑定；段本体进身份，补片像素由服务注入后可读。
    #[must_use]
    pub fn generative(&self) -> Option<&crate::GenerativeBinding> {
        self.generative.as_ref()
    }

    /// C20：从胶片段派生的可执行算子；无有效分量时为 `None`。
    #[must_use]
    pub const fn film(&self) -> Option<&crate::FilmOps> {
        self.film.as_ref()
    }

    /// V3-20：源图调色算子；无有效分项时为 `None`。
    #[must_use]
    pub const fn color_ops(&self) -> Option<&crate::ColorOps> {
        self.color_ops.as_ref()
    }

    /// V3-20：构图后光效算子；全关时为 `None`。
    #[must_use]
    pub const fn effect_ops(&self) -> Option<&crate::EffectOps> {
        self.effect_ops.as_ref()
    }

    /// C21：随确切方案装配的镜头虚化算子；未生效时为 `None`。
    #[must_use]
    pub const fn lens(&self) -> Option<&crate::LensOps> {
        self.lens.as_ref()
    }

    /// V3-21：从确认段派生的景深与动态模糊算子；无生效子项时为 `None`。
    #[must_use]
    pub const fn photo_blur(&self) -> Option<&crate::PhotoBlurOps> {
        self.photo_blur.as_ref()
    }

    /// V3-21：自动景深的确认深度栅格；手工/仅动态时为 `None`。
    #[must_use]
    pub const fn photo_blur_depth(&self) -> Option<&crate::LensOps> {
        self.photo_blur_depth.as_ref()
    }

    #[cfg(test)]
    pub(crate) const fn probe(&self) -> Option<f32> {
        self.probe
    }

    /// 成像身份：跨目标恒定，等于编译它的快照（含已绑定依赖）的身份。
    #[must_use]
    pub fn imaging_id(&self) -> &str {
        &self.imaging_id
    }

    /// 块键用的全局规范身份：含全部绑定但不含局部笔画区（C31）。
    #[must_use]
    pub fn canonical_no_local(&self) -> &[String] {
        &self.canonical_no_local
    }

    /// 有序的带值步骤表，目标无关。
    #[must_use]
    pub fn steps(&self) -> &[PlanStep] {
        &self.steps
    }

    /// 显式编译一份目标无关配方：校验快照参数与外部／分析绑定。
    ///
    /// 正式入口先编配方，再用同一配方编各目标的执行计划；不再由各入口重复解释快照。
    ///
    /// # Errors
    ///
    /// 参数与源不自洽、外部引用缺绑定／不一致，或分析结果与期望键不符。
    pub fn compile(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// 带已核验单 LUT 附件的配方编译：文档引用与附件的规范内容、解释必须吻合。
    ///
    /// 零强度与无槽都不需要附件，也不会编出步骤；引用非零强度却没有附件时明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            None,
            None,
            lut,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// 带已确认分析绑定的配方编译。期望键由服务侧从确切修订独立推导，附件不能自证。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile`]，外加分析请求键或内容不匹配。
    pub fn compile_with_analysis(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        if expected.source_hex != snapshot.source.as_hex()
            || expected.develop_key != snapshot.develop_key()
            || binding.coverage.request() != expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        Self::of(
            snapshot,
            inputs,
            Some(binding),
            None,
            None,
            None,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// 带显式复合绑定的配方编译：覆盖度请求键由服务侧独立推导，附件不能自证。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile`]，外加复合资源／分析绑定的形状、内容与请求键不符。
    pub fn compile_with_composite(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            None,
            Some((binding, expected)),
            None,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// 带复合绑定与单 LUT 附件的窄编译入口：两者都在曲线后共享配方接缝。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_composite`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_composite_and_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        binding: &CompositeBinding,
        expected: &AnalysisRequestKey,
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            None,
            Some((binding, expected)),
            lut,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// 同时带分析绑定与单 LUT 附件的窄编译入口。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_analysis`]，外加 [`PlanError::Lut`]。
    pub fn compile_with_analysis_and_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        if expected.source_hex != snapshot.source.as_hex()
            || expected.develop_key != snapshot.develop_key()
            || binding.coverage.request() != expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        Self::of(
            snapshot,
            inputs,
            Some(binding),
            None,
            None,
            lut,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// 同时带分析与复合绑定的窄编译入口（复合夹具可叠加确认蒙版）。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_analysis`]，外加复合绑定校验。
    pub fn compile_with_analysis_and_composite(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        analysis_expected: &AnalysisRequestKey,
        binding: &AnalysisBinding,
        composite: &CompositeBinding,
        composite_expected: &AnalysisRequestKey,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        if analysis_expected.source_hex != snapshot.source.as_hex()
            || analysis_expected.develop_key != snapshot.develop_key()
            || binding.coverage.request() != analysis_expected
        {
            return Err(PlanError::Analysis(AnalysisError::KeyMismatch));
        }
        Self::of(
            snapshot,
            inputs,
            Some(binding),
            None,
            Some((composite, composite_expected)),
            None,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// C14 正式配方入口：按确切方案解析的人物覆盖与单 LUT 一起进入同一配方。
    /// 人物附件绑定实际显影前缀；LUT 仍在曲线后、混色前的既有顺序。
    ///
    /// # Errors
    ///
    /// 有启用人物区却没有附件、附件与实际源／显影不符，或 LUT 引用无附件。
    pub fn compile_with_person_and_local_lut(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            person,
            None,
            lut,
            None,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// C15 正式配方入口：人物覆盖、单 LUT 与确认皮肤精修共用一份目标无关配方。
    /// 皮肤对象缺失、人物依赖不符或点与方案不一致都在此明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_person_and_local_lut`]，外加皮肤引用或参数不合法。
    pub fn compile_with_skin(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot,
            inputs,
            None,
            person,
            None,
            lut,
            skin,
            None,
            None,
            &[],
            None,
            None,
        )
    }

    /// C16 正式配方入口：人物覆盖、LUT、皮肤与形变共用一份目标无关配方。
    /// 形变对象缺失、不可逆或与源／显影／上游人物对象不符都在此明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_skin`]，外加形变引用或对象不合法。
    pub fn compile_with_warp(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
    ) -> Result<Self, PlanError> {
        Self::compile_with_makeup(snapshot, inputs, person, lut, skin, warp, None, &[])
    }

    /// C17 正式配方入口：人物、LUT、皮肤、形变与美妆共用一份目标无关配方。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_warp`]，外加美妆引用、解释或参数不合法。
    #[allow(
        clippy::too_many_arguments,
        reason = "正式编译入口必须一次冻结全部绑定"
    )]
    pub fn compile_with_makeup(
        snapshot: &ImagingSnapshot,
        inputs: &[Arc<BoundInput>],
        person: Option<&PersonMaskBinding>,
        lut: Option<&[VerifiedLut]>,
        skin: Option<&crate::SkinBinding>,
        warp: Option<&crate::WarpBinding>,
        makeup: Option<&crate::MakeupBinding>,
        auto_masks: &[crate::AutoMaskBinding],
    ) -> Result<Self, PlanError> {
        snapshot.validate_params()?;
        Self::of(
            snapshot, inputs, None, person, None, lut, skin, warp, makeup, auto_masks, None, None,
        )
    }

    /// C19 正式配方入口：在 C18 全套绑定之上装配已核对的合成栈与素材。
    ///
    /// 合成段停用／空栈时传 `None`，配方与旧链完全等价；启用时主体裁切消费者、
    /// 逐层素材与源／显影键都由服务侧独立核对，缺任一必需依赖在此明确失败。
    ///
    /// # Errors
    ///
    /// 同 [`Self::compile_with_makeup`]，外加 [`PlanError::Composition`]。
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
        auto_masks: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
    ) -> Result<super::RenderPlan, PlanError> {
        let recipe = Self::of(
            snapshot,
            inputs,
            None,
            person,
            None,
            lut,
            skin,
            warp,
            makeup,
            auto_masks,
            composition,
            None,
        )?;
        super::RenderPlan::for_target(recipe, snapshot, target)
    }

    /// C21 窄编译入口：在 C19 全套绑定之上装配已核对的镜头虚化深度算子。
    /// 深度栅格、焦点与强度都必须由服务从确认方案与档库对象核对后传入，core 不自行解析。
    ///
    /// # Errors
    /// 同 [`Self::compile_with_composition`]；深度绑定非法不在此另造旁路。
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
        auto_masks: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
    ) -> Result<super::RenderPlan, PlanError> {
        let recipe = Self::of(
            snapshot,
            inputs,
            None,
            person,
            None,
            lut,
            skin,
            warp,
            makeup,
            auto_masks,
            composition,
            lens,
        )?;
        super::RenderPlan::for_target(recipe, snapshot, target)
    }

    /// V3-11 窄编译入口：在 C21 全套绑定之上装配已核对的固定范围对象。
    /// 服务对象已按源身份／尺寸／几何解释／版本／内容校验；缺对象时 `of_with_ranges`
    /// 明确失败，不把范围静默当空（审阅 R2／R3）。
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
        auto_masks: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
        ranges: &[crate::manual_mask::RangeBinding],
    ) -> Result<super::RenderPlan, PlanError> {
        let recipe = Self::of_with_ranges(
            snapshot,
            inputs,
            None,
            person,
            None,
            lut,
            skin,
            warp,
            makeup,
            None,
            auto_masks,
            ranges,
            composition,
            lens,
        )?;
        super::RenderPlan::for_target(recipe, snapshot, target)
    }

    /// V3-15 窄编译入口：在 C21 全套绑定之上装配已核对的逐人精修绑定。
    /// 服务对象已按源身份／显影／人物与范围对象校验；缺席或损坏都 fail closed。
    ///
    /// # Errors
    /// 同 [`Self::compile_with_lens_blur`]，外加逐人绑定不合法。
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
        auto_masks: &[crate::AutoMaskBinding],
        composition: Option<&crate::CompositionBinding>,
        lens: Option<&crate::LensOps>,
        ranges: &[crate::manual_mask::RangeBinding],
    ) -> Result<super::RenderPlan, PlanError> {
        let recipe = Self::of_with_ranges(
            snapshot,
            inputs,
            None,
            person,
            None,
            lut,
            skin,
            warp,
            makeup,
            portrait,
            auto_masks,
            ranges,
            composition,
            lens,
        )?;
        super::RenderPlan::for_target(recipe, snapshot, target)
    }
}
