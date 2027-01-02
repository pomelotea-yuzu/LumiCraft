//! `LumiCraft` 引擎核心。
//!
//! 设计不变量：
//! 1. 参数只存归一化值，滑杆值域与内部单位分离；
//! 2. op 列表是唯一事实来源，预览与导出跑同一份 op；
//! 3. mask 与像素处理解耦；
//! 4. 后端可替换，CPU 是基准与降级路径。

pub mod analysis;
pub mod auto_mask;
pub mod auto_select;
pub mod backend;
pub mod blemish;
pub mod color;
pub mod color_match;
pub mod composite;
pub mod composition;
pub mod creative_style;
pub mod curve;
pub mod document;
pub mod exec;
pub mod exposure;
pub mod external;
pub mod film;
pub mod frame_extras;
pub mod generative;
pub mod geometry;
pub mod grid;
pub mod hdr;
pub mod histogram;
pub mod layer_composition;
pub mod layer_composition_eval;
pub mod layer_composition_ops;
pub mod layer_composition_work;
pub use layer_composition::{
    AdjustmentParams, LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION, LAYER_COMPOSITION_ENGINE_VERSION,
    LAYER_COMPOSITION_OPERATOR_VERSION, LAYER_COMPOSITION_SEGMENT_VERSION,
    LAYER_COMPOSITION_TREE_VERSION, LayerBlendMode, LayerComposition, LayerCompositionError,
    LayerKind, LayerMaskRef, LayerNode, MAX_LAYER_NODES, NodeTransform, PhotoSource, ROOT_NODE_ID,
    RepairRef, ShadowParams, SnapshotRef, SolidColor, StrokeParams, VersionSnapshotSource,
};
pub use layer_composition_eval::{
    LayerTreeBinding, NodeAsset, NodeField, NodeMask, TreeInputs, compose_tree_on_o_grid,
};
pub use layer_composition_ops::{
    blend_channel, clip_writeback, defringe_rgba, effect_writeback, repair_accumulate,
    repair_processed_color, shadow_layer, soften_rgba, source_over_rgba,
};
pub use layer_composition_work::{LayerTreeWorkEstimate, layer_tree_work_estimate};
pub mod layout_batch;
pub mod layout_eval;
pub mod layout_grid;
pub mod layout_ops;
pub mod layout_slice;
pub mod layout_template;
pub mod lens_blur;
pub mod lens_exec;
pub mod lens_metrics;
pub mod light_color;
pub mod light_color_patch;
pub mod local;
pub mod lut;
pub mod makeup;
pub mod manual_mask;
pub mod manual_mask_range;
pub mod mix;
pub mod neighborhood;
pub mod op;
pub mod param;
pub mod photo_blur;
pub mod photo_blur_ops;
pub mod photo_layout;
pub mod pipeline;
pub mod plan;
pub mod portrait;
pub mod portrait_features;
pub mod raw_develop;
pub mod refine;
pub mod refine_field;
pub mod repair;
pub mod sampled_repair;
pub mod skin;
pub mod sync_masks;
pub mod tiles;
pub mod tone_ops;
pub mod vignette_defringe;
pub mod warp;
pub mod warp_metrics;
pub mod work;

pub use layout_batch::{
    LayoutBatchCreation, LayoutBatchCreationRow, LayoutBatchDraft, LayoutBatchRow,
    fillable_frame_count,
};
pub use layout_eval::{
    LayoutInputs, LayoutMaskField, LayoutNodeAsset, compose_layout, layout_mask_key,
    map_source_coverage_to_output, sample_cover_scalar, shape_key, text_glyph_key,
};
pub use layout_grid::{
    GridBuildReport, GridSpec, build_grid, rearrange_frames, restore_empty_frame,
};
pub use layout_ops::{
    BadgeEdit, CaptionEdit, ForegroundEdit, FrameBorderEdit, FrameEdit, FrameFramingEdit,
    FrameTransformEdit, PlaceAutoReport, ShapeEdit, TextEdit, add_badge, add_caption, add_shape,
    adopt_foreground, edit_badge_node, edit_caption_node, edit_foreground_node,
    edit_foreground_transform, edit_frame, edit_shape_node, edit_text_node, place_pending,
    place_pending_auto, replace_frame_binding, replace_frame_from_pending,
};
pub use layout_slice::{
    SliceConflict, SliceRect, order_slice_rects, resolve_slice_rects, resolve_target_size,
};
pub use layout_template::{
    TemplateDerivation, TemplateSaveOptions, apply_template_slot, cleanup_template_options,
    derive_template, template_has_photo_refs,
};
pub use photo_layout::{
    BadgeContent, CanvasBackground, Caption, CaptionField, CaptionFieldValue, CaptionMissingPolicy,
    CaptionStyle, ExifFieldKind, ForegroundContent, FrameBorder, FrameFit, FrameFraming,
    FrameTransform, LAYOUT_DOCUMENT_SCHEMA_V1, LAYOUT_DOCUMENT_SCHEMA_VERSION, LAYOUT_ENGINE_V1,
    LAYOUT_ENGINE_VERSION, LAYOUT_OPERATOR_VERSION, LAYOUT_TREE_VERSION, LayoutDocument,
    LayoutDocumentError, LayoutMaskRef, LayoutNode, LayoutNodeKind, LayoutShadow, LinearRgb,
    MAX_LAYOUT_NODES, MAX_SLICE_AXIS, MAX_SLICE_CELLS, PendingPhoto, PhotoBinding, ShapeContent,
    ShapeKind, SliceCrop, SliceSettings, TextAlign, TextContent, brush_mask_identity,
};

pub use analysis::{
    ANALYSIS_SPEC_VERSION, AnalysisBinding, AnalysisError, AnalysisRequestKey,
    COVERAGE_RESULT_TYPE, COVERAGE_RESULT_VERSION, CoverageMap, CoverageRect,
    PERSON_COVERAGE_RESULT_TYPE, PERSON_MAPPING_VERSION, PERSON_MASK_SCHEMA_VERSION,
    PersonMaskBinding, PersonMaskRef, extend_canonical, extend_person_canonical,
};
pub use auto_mask::{
    AUTO_MAPPING_VERSION, AUTO_MASK_SCHEMA_VERSION, AUTO_RESULT_VERSION, AutoMaskBinding,
    AutoMaskRef, AutoRegionKind, SKY_COVERAGE_RESULT_TYPE, SUBJECT_COVERAGE_RESULT_TYPE,
    build_coverage, extend_auto_canonical,
};
pub use auto_select::{
    DEPTH_BAND_RULE_VERSION, DEPTH_MIN_SPREAD, DepthBandRule, FaceAttribution, FaceBox,
    attribute_face_to_person, background_weight, depth_is_distinguishable, face_oval_samples,
    hit_test_object, sky_soft_transition,
};
pub use backend::{Backend, EngineError, Frame};
pub use blemish::{BlemishCandidate, BlemishDetectParams, detect_blemishes};
pub use color::{srgb_decode, srgb_encode};
pub use color_match::{
    CHANNEL_GAIN_LIMIT, EV_LIMIT, MatchSamples, MatchSuggestion, apply_strength, estimate_match,
};
pub use composite::{
    AuxImage, COMPOSITE_COVERAGE_RESULT_TYPE, COMPOSITE_MAX_BYTES, CompositeBinding,
    CompositeError, LUT_MAX_SIZE, LUT_MIN_SIZE, LutCube, extend_composite_canonical,
};
pub use composition::{
    BUILTIN_BADGE_ID, CENTER_DEFAULT, CENTER_MAX_PER_MILLE, CENTER_MIN_PER_MILLE,
    COMPOSITION_DOCUMENT_SCHEMA_VERSION, COMPOSITION_ENGINE_VERSION,
    COMPOSITION_INPUT_INTERPRETATION, COMPOSITION_OPERATOR_VERSION, COMPOSITION_STACK_VERSION,
    CompositionAsset, CompositionAssetRef, CompositionBinding, CompositionError, CompositionLayer,
    CompositionStack, LayerContent, LayerTransform, MAX_COMPOSITION_LAYERS, SCALE_DEFAULT_PERCENT,
    SCALE_MAX_PERCENT, SCALE_MIN_PERCENT, TEMPLATE_PHOTO_CARD, apply_subject_cutout_to_working,
    builtin_badge_content_id, builtin_badge_rgba, compose_stack_on_o_band, compose_stack_on_o_grid,
    expand_template, sample_layer_bilinear_premul, source_over, subject_cutout_alpha,
};
pub use creative_style::{
    COLOR_DUOTONE_KEY, COLOR_FILM_TONE_KEY, COLOR_GRADIENT_KEY, COLOR_LUT_KEY, COLOR_MATCH_KEY,
    COLOR_SELECTIVE_KEY, COLOR_SPLIT_TONE_KEY, CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION,
    CREATIVE_STYLE_ENGINE_VERSION, CREATIVE_STYLE_OPERATOR_VERSION, CREATIVE_STYLE_SEGMENT_VERSION,
    CREATIVE_STYLE_SELECT_KEYS, CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION,
    CREATIVE_STYLE_V2_ENGINE_VERSION, CREATIVE_STYLE_V2_OPERATOR_VERSION,
    CREATIVE_STYLE_V2_SEGMENT_VERSION, ColorEffect, ColorGrade, ColorOps, ColorSample,
    CreativeStyleError, CreativeStylePatch, CreativeStyleSegment, DEFAULT_COLOR_ORDER, Duotone,
    EffectOps, EffectStack, FadeEffect, GlowExtension, GradientMap, GrainSize, HueMap, HueRegion,
    LightLeak, LightShape, LightSpot, LocalLight, LuminanceMap, LuminancePair, MatchAnalysis,
    MatchComponentSpec, ReferenceMatch, STYLE_STRENGTH_MAX, STYLE_TICKS, SelectiveColor, SoftFocus,
    SplitTone, StyleComponent, StyleRange, StyleStop, SuggestionAvailability, VignetteEffect,
    analyze_reference_match, sample_color, working_luma_weight,
};
pub use curve::{CurveLut, CurveOps};
pub use document::{
    AUTO_MASK_DOCUMENT_SCHEMA_VERSION, BandAdjust, C06_DOCUMENT_SCHEMA_VERSION, C06Document,
    CURVE_TICKS, ColorMix, CropRect, CurveChannel, CurveInterpolation, CurvePoint, Curves,
    DOCUMENT_SCHEMA_VERSION, DocumentError, EditDocument, FINE_ANGLE_LIMIT_TENTHS, Framing,
    GLOBAL_PARAM_KEYS, GradientEnd, HUE_SHIFT_LIMIT, HueBand, InputProfile,
    LEGACY_DOCUMENT_SCHEMA_VERSION, LOCAL_PARAM_KEYS, LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION,
    LOCAL_REPAIR_ENGINE_VERSION, LUT_DOCUMENT_SCHEMA_VERSION, LUT_STACK_DOCUMENT_SCHEMA_VERSION,
    LUT_STACK_ENGINE_VERSION, LegacyDocument, LinearGradient, MAKEUP_DOCUMENT_SCHEMA_VERSION,
    MAX_QUARTER_TURNS, PERSON_DOCUMENT_SCHEMA_VERSION, PREVIOUS_DOCUMENT_SCHEMA_VERSION,
    ParamScope, PreviousDocument, SKIN_DOCUMENT_SCHEMA_VERSION,
    SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION, SMOOTH_CURVE_ENGINE_VERSION, ToneCurve,
    WARP_DOCUMENT_SCHEMA_VERSION, local_exposure_spec, migrate_gradient,
};
pub use exec::{
    Composition, ExecError, LensSharedFrame, band_from_lens_frame, execute, execute_composed,
    execute_full_band, execute_full_band_with_stages, execute_plan, execute_plan_with_cancel,
    execute_plan_with_stages, execute_tail_from_source, execute_warp_fit, fit_extent,
    photo_blur_preview_work_box, photo_blur_work_bytes, produce_lens_shared_frame,
    produce_photo_blur_shared_frame, target_extent, target_temp_bytes, warp_fit_work,
    warp_source_stage_bytes, warp_source_window,
};
pub use exposure::{DoubleExposure, ExposureAudit, ExposurePlan, ExposureStep};
pub use external::{
    AxisOrder, BoundInput, ByteOrder, ExternalError, ExternalRef, InputLease, InputSlot,
    SUPPORTED_INTERPRETATIONS, SampleTable, StorageLayout, TABLE_KIND, TABLE_LAYOUT_VERSION,
    digest_bytes,
};
pub use film::{
    DEFAULT_GLOW_PERCENT, DEFAULT_GRAIN_PERCENT, DEFAULT_TEXTURE_PERCENT,
    FILM_DOCUMENT_SCHEMA_VERSION, FILM_ENGINE_VERSION, FILM_GLOW_KEY, FILM_GRAIN_KEY,
    FILM_OPERATOR_VERSION, FILM_SEGMENT_VERSION, FILM_SELECT_KEYS, FILM_STRENGTH_MAX,
    FILM_TEXTURE_KEY, FilmBinding, FilmComponent, FilmError, FilmOps, FilmPatchParts, FilmStyle,
    apply_film, apply_film_at, film_scratch_bytes, glow_radius, glow_sigma, grain_seed, grain_step,
    splitmix64,
};
pub use frame_extras::{
    ASPECT_MAX_MILLI, ASPECT_MIN_MILLI, BlankPolicy, FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION,
    FRAME_EXTRAS_ENGINE_VERSION, FRAME_EXTRAS_SEGMENT_VERSION, FrameExtras, FrameExtrasError,
    OFFSET_LIMIT_MILLI, PERSPECTIVE_LIMIT_MILLI, PERSPECTIVE_SUM_LIMIT_MILLI, ZOOM_MAX_MILLI,
    ZOOM_MIN_MILLI,
};
pub use generative::{
    GENERATIVE_BACKGROUND_OBJECT_KIND, GENERATIVE_DOCUMENT_SCHEMA_VERSION,
    GENERATIVE_ENGINE_VERSION, GENERATIVE_EXPANSION_OBJECT_KIND, GENERATIVE_LAYER_ASSET_BUILTIN,
    GENERATIVE_OBJECT_INTERPRETATION, GENERATIVE_OPERATOR_VERSION, GENERATIVE_SEGMENT_VERSION,
    GenerativeBinding, GenerativeError, GenerativeExpansion, GenerativeOrigin, GenerativePatch,
    GenerativePatchData, GenerativePatchKind, GenerativeRect, GenerativeSegment,
    MAX_GENERATIVE_BLEND, MAX_GENERATIVE_EXTEND, MAX_GENERATIVE_FEATHER, MAX_GENERATIVE_ID_CHARS,
    MAX_GENERATIVE_INNER_SEAM, MAX_GENERATIVE_LABEL_CHARS, MAX_GENERATIVE_OBJECT_PIXELS,
    MAX_GENERATIVE_PATCHES, PlacementBasis, apply_expansion, apply_patches, patch_content_id,
    placement_layer_key, placement_mapping_key, segment_with_patch,
};
pub use geometry::{
    AspectRatio, Extent, FrameGeometry, Point, fit_crop, level_angle, reframe_crop,
    rotate_composition, rotate_crop_clockwise, rotate_crop_counterclockwise,
};
pub use grid::{Orientation, OrientationError, PixelRegion, RegionError};
pub use hdr::{
    EDR_SHOULDER_FRACTION, HDR_DOCUMENT_SCHEMA_VERSION, HDR_ENGINE_VERSION, HDR_HIGHLIGHT_EV_MAX,
    HDR_HIGHLIGHT_EV_MIN, HDR_OPERATOR_VERSION, HDR_SEGMENT_VERSION, HdrBlocked, HdrBranch,
    HdrError, HdrHighlightOps, HdrInput, HdrPatchParts, HdrSegment, SdrBase, edr_params,
    edr_shoulder, gamut_map, gamut_map_at_luma, highlight_luma, luma as hdr_luma, pq_params,
    pq_shoulder, sdr_shoulder, shoulder,
};
pub use histogram::{
    BINS as HISTOGRAM_BINS, ChannelStats, HistogramStats, accumulate as accumulate_histogram,
    accumulate_compacted as accumulate_histogram_compacted,
    accumulate_with_limit as accumulate_histogram_with_limit,
};
pub use lens_blur::{
    DEFAULT_LENS_STRENGTH, DEPTH_MAX_SIDE, DEPTH_OBJECT_VERSION, DepthObjectRef,
    LENS_DOCUMENT_SCHEMA_VERSION, LENS_ENGINE_VERSION, LENS_LUMA_SCALE, LENS_OPERATOR_VERSION,
    LENS_SEGMENT_VERSION, LENS_STRENGTH_MAX, LensBlurRef, LensBlurSlot, LensError, LensOps,
    apply_lens_blur, blur_radius, decode_depth, encode_depth, max_blur_radius, sample_depth_grid,
    smoothstep,
};
pub use lens_exec::{
    CpuLensKernel, LensBlurKernel, LensExecError, apply as apply_lens_blur_dispatched,
    current_identity as current_lens_kernel_identity, install as install_lens_kernel,
    installed_identity as lens_kernel_identity, is_backend_required as is_lens_backend_required,
    require_backend as require_lens_backend, uninstall as uninstall_lens_kernel,
    with_kernel as with_lens_kernel,
};
pub use lens_metrics::{
    LensMetrics, add_uploaded_bytes as lens_metrics_add_uploaded,
    band_from_frame as lens_metrics_band, core_evaluations as lens_metrics_core,
    disable as lens_metrics_disable, enable as lens_metrics_enable,
    full_recompute as lens_metrics_recompute, prefix_builds as lens_metrics_prefix,
    produce_calls as lens_metrics_produce, reset as lens_metrics_reset,
    snapshot as lens_metrics_snapshot, tree_band_from_frame as lens_metrics_tree_band,
    tree_compose as lens_metrics_tree_compose, tree_full_recompute as lens_metrics_tree_recompute,
};
pub use light_color::{
    BALANCE_LIMIT_MILLI, CENTER_HUE_MAX_DEG, COLOR_AXIS_LIMIT, ColorGrading, CustomSplit,
    GradeBand, HUE_SHIFT_MAX_DEG, LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION, LIGHT_COLOR_ENGINE_VERSION,
    LIGHT_COLOR_OPERATOR_VERSION, LIGHT_COLOR_SEGMENT_VERSION, LightColorError,
    LightColorGroupKind, LightColorGroups, LightColorSegment, MIX_DEFAULT_MILLI, MIX_MAX_MILLI,
    MIX_MIN_MILLI, MonochromeMix, SPLIT_SOFTNESS_MAX_DEG, SPLIT_WIDTH_MAX_DEG, SkinProtection,
};
pub use light_color_patch::{LightColorPatchParts, keys as light_color_keys};
pub use local::{
    AutoStroke, BrushStroke, LOCAL_ADJUSTMENT_KEYS, LocalOps, LocalRegion, MAX_BRUSH_RADIUS,
    MAX_LOCAL_POINTS, MAX_LOCAL_REGIONS, MAX_LOCAL_STROKES, MAX_STROKE_POINTS, MIN_BRUSH_RADIUS,
    RegionGeometry, RegionId, SubjectCutout, canonical_brush_strokes, compose_strokes,
    compose_strokes_from, linear_weight, radial_weight, validate_regions,
};
pub use lut::{
    LOCAL_LUT_CANONICAL_TAG, LOCAL_LUT_CANONICAL_VERSION, LOCAL_LUT_INTERPRETATION,
    LOCAL_LUT_MAX_STRENGTH, LOCAL_LUT_OPERATOR_VERSION, LOCAL_LUT_SHA256_LEN,
    LUT_INTERPRETATION_P3_SRGB, LUT_INTERPRETATION_SRGB_LINEAR, LUT_INTERPRETATIONS,
    LUT_STACK_MAX_ENTRIES, LUT_STACK_OPERATOR_VERSION, LUT_STACK_SEGMENT_VERSION, LocalLutBinding,
    LocalLutGroupBinding, LocalLutRef, LocalLutStackStep, LutError, LutStackEntry, LutStackSegment,
    VerifiedLut, interpretation_label, is_supported_interpretation,
};
pub use makeup::{
    MAKEUP_COVERAGE_RESULT_TYPE, MAKEUP_MAPPING_VERSION, MAKEUP_MASK_SCHEMA_VERSION,
    MAKEUP_MAX_STRENGTH, MAKEUP_OPERATOR_VERSION, MAKEUP_RESULT_VERSION, MakeupBinding, MakeupMask,
    MakeupMaskRef, MakeupParams, MakeupPart, MakeupSlot, extend_makeup_canonical,
    mix_pixel as makeup_mix_pixel, weight_at_pixel as makeup_weight_at_pixel, working_luma,
};
pub use manual_mask::{
    AUTO_SELECT_DOCUMENT_SCHEMA_VERSION, AUTO_SELECT_ENGINE_VERSION, AutoCoverRef, BlendOp,
    CompiledMask, CompiledMasks, ComponentGeometry, ComponentId, EdgeAdjust,
    MANUAL_MASK_DOCUMENT_SCHEMA_VERSION, MANUAL_MASK_ENGINE_VERSION, MANUAL_MASK_OPERATOR_VERSION,
    MANUAL_MASK_PARAM_KEYS, MANUAL_MASK_SEGMENT_VERSION, MAX_MANUAL_MASKS, MAX_MASK_COMPONENTS,
    MAX_MASK_NAME_LEN, ManualMask, ManualMaskError, ManualMaskSegment, MaskComponent, MaskId,
    RangeBinding,
};
pub use manual_mask_range::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, COLOR_RANGE_RULE_VERSION, ColorRangeRule,
    LUMINANCE_RANGE_RULE_VERSION, LuminanceRangeRule, RANGE_GEOMETRY_VERSION, RANGE_MAX_SAMPLES,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectBinding, RangeObjectRef, RangeRecipe,
    build_range_coverage, color_coverage, luminance_coverage, range_binding,
};
pub use mix::ColorMixOps;
pub use neighborhood::{NeighborhoodOps, SourceStages, source_stage_scratch_bytes};
pub use op::{BlendMode, EdgeMode, HslRange, Op};
pub use param::{
    Applicability, C03_KEYS, C05_KEYS, DETAIL_KEYS, Domain, ParamError, ParamKey, ParamSet,
    ParamSpec, ParamType, ParamUnit, ParamValue, SourceKind, c03_specs, detail_specs, spec_for,
    spec_for_str, specs,
};
pub use photo_blur::{
    BLUR_STRENGTH_MAX, BLUR_TICKS, BlurCoverage, BokehShape, CorrectionKind, CoverageMode,
    DEFAULT_BLUR_STRENGTH, DEPTH_INTERPRETATION_V2, DEPTH_OBJECT_VERSION_V2, DepthObjectRefV2,
    DepthOfFieldItem, DepthSource, DofCorrection, MAX_DOF_CORRECTIONS, MotionBlurItem, MotionMode,
    PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION, PHOTO_BLUR_ENGINE_VERSION, PHOTO_BLUR_OPERATOR_VERSION,
    PHOTO_BLUR_SEGMENT_VERSION, PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION,
    PHOTO_BLUR_V2_ENGINE_VERSION, PHOTO_BLUR_V2_OPERATOR_VERSION, PHOTO_BLUR_V2_SEGMENT_VERSION,
    PhotoBlurError, PhotoBlurSegment, decode_depth_v2, encode_depth_v2, in_unit,
};
pub use photo_blur_ops::{
    BlurFieldSource, DofFields, DofParams, MotionFields, MotionParams, PhotoBlurOps,
    apply_depth_of_field, apply_depth_of_field_with_cancel, apply_motion_blur,
    apply_motion_blur_with_cancel, coverage_weight_at, protection_weight_at,
};
pub use pipeline::{Effect, Pipeline, RenderCtx};
pub use plan::{
    ColorChain, ColorChainColorOp, ColorChainFinish, ColorChainLocal, ColorChainLocalShape,
    ColorChainLut, DevelopInputs, ExecutionStrategy, FootprintKind, ImageRecipe, ImageVersions,
    ImagingSnapshot, OP_CONTRACT_VERSION, PlanError, PlanStep, PointwiseChain, RenderPlan,
    RenderTarget, ResolveError, SourceIdentity, SourcePrefix, StepContract, TargetDescription,
    TargetError, digest, ordinary_white_balance_gains,
};
pub use portrait::{
    BoundPortraitEntry, EffectGroup, LightParams, MAX_PORTRAIT_ENTRIES,
    PORTRAIT_DOCUMENT_SCHEMA_VERSION, PORTRAIT_ENGINE_VERSION, PORTRAIT_OPERATOR_VERSION,
    PORTRAIT_SEGMENT_VERSION, PortraitBinding, PortraitEntry, PortraitPatch, PortraitSegment,
    TextureParams, ToneParams, binding_from_document_ranges, binding_from_segment_ranges,
    extend_portrait_canonical, mix_pixel as portrait_mix_pixel,
    working_luma as portrait_working_luma,
};
pub use portrait_features::{
    BoundFeature, BoundItem, CanonicalParams, CosmeticFeatures, CosmeticParams, CosmeticPart,
    EyeParams, EyeSide, FEATURES_DOCUMENT_SCHEMA_VERSION, FEATURES_ENGINE_VERSION,
    FEATURES_OPERATOR_VERSION, FEATURES_SEGMENT_VERSION, FacialFeatures, FeatureBinding,
    FeatureItem, FeatureValues, HairFeatures, HairParams, LipParams, PortraitFeatures, RangeRefs,
    TeethParams, binding_from_features_ranges, binding_from_portrait_features,
    extend_features_canonical, mix_pixel as features_mix_pixel,
};
pub use raw_develop::{
    LensCorrectionState, LensManuals, RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION,
    RAW_DEVELOP_ENGINE_VERSION, RAW_DEVELOP_MAPPING_VERSION, RAW_DEVELOP_SEGMENT_VERSION,
    RAW_STRENGTH_MAX, RawBaseline, RawDevelopError, RawDevelopSegment, RawEffective, RawOverrides,
    WhiteBalanceBasis,
};
pub use refine::{
    BodyPart, BodyPartKind, BodySide, BrushFootprint, FreezeStroke, LiquifyGroup, LiquifyKind,
    LiquifyRestore, LiquifyStroke as RefineStroke, PREVIOUS_REFINE_ENGINE_VERSION, PartGeometry,
    PartParams, REFINE_DOCUMENT_SCHEMA_VERSION, REFINE_ENGINE_VERSION, REFINE_ITERATION_EPSILON,
    REFINE_LIPSCHITZ_LIMIT, REFINE_MAX_ENTRIES, REFINE_MAX_FREEZE_STROKES, REFINE_MAX_ITERATIONS,
    REFINE_MAX_LIQUIFY_STROKES, REFINE_MAX_PARTS, REFINE_MAX_RESTORE_STROKES,
    REFINE_MAX_STROKE_SEGMENTS, REFINE_OPERATOR_VERSION, REFINE_SEGMENT_VERSION, RefineProvenance,
    RefineSegment, ShapingEntry, ShapingGroup,
};
pub use refine_field::{
    DeformField, RefineField, RefineFieldError, RefineGroups, composed_forward, composed_inverse,
    part_geometry_weight,
};
pub use repair::{
    DEFAULT_REPAIR_RADIUS, MAX_REPAIR_RADIUS, MAX_REPAIR_SPOTS, MIN_REPAIR_RADIUS, RepairSpot,
    RepairSpotId, canonical_spots, validate_spots,
};
pub use sampled_repair::{
    CoverageRefine, Protection, RepairEntry, RepairKind, RepairShape,
    SAMPLED_REPAIR_DOCUMENT_SCHEMA_VERSION, SAMPLED_REPAIR_ENGINE_VERSION,
    SAMPLED_REPAIR_OPERATOR_V1, SAMPLED_REPAIR_OPERATOR_VERSION, SAMPLED_REPAIR_SEGMENT_VERSION,
    SampledRepair, SampledRepairId, SampledRepairResolver, SampledRepairSegment, SourceMode,
    SourceSuggestion, repair_protection_weight, repair_shape_weight, search_sampled_source,
};
pub use skin::{
    SKIN_COVERAGE_RESULT_TYPE, SKIN_HALO, SKIN_MAPPING_VERSION, SKIN_MASK_SCHEMA_VERSION,
    SKIN_MAX_RADIUS, SKIN_MAX_SPOTS, SKIN_MIN_RADIUS, SKIN_OPERATOR_VERSION, SKIN_RESULT_VERSION,
    SKIN_SMOOTH_RADIUS, SkinBinding, SkinMask, SkinMaskRef, SkinParams, SkinSlot, SkinSpot,
    SkinStroke, bake_strokes, extend_skin_canonical, weight_at_pixel as skin_weight_at_pixel,
};
pub use tiles::{
    DEFAULT_TILE_HEIGHT, DEFAULT_TILE_WIDTH, InputFootprint, SamplingGrid, TileGrid, WorkKey,
    input_footprint_for, plan_stroke_signature, prefix_dependencies, region_local_signature,
    stroke_footprint, target_dependencies, tile_grid_for, tile_signature,
};
pub use tone_ops::{GradingOps, LumaCurveOps, MonoOps, SplitOps};
pub use vignette_defringe::{apply_defringe, apply_vignette, defringe_pixel, vignette_gain};
pub use warp::{
    LiquifyStroke, WARP_FEATURE_COUNT, WARP_ITERATION_EPSILON, WARP_LIPSCHITZ_LIMIT,
    WARP_MAX_ANCHORS, WARP_MAX_ITERATIONS, WARP_MAX_STROKE_POINTS, WARP_MAX_STROKES,
    WARP_MAX_TOTAL_POINTS, WARP_OPERATOR_VERSION, WarpAnchor, WarpBinding, WarpError, WarpFeature,
    WarpField, WarpObject, WarpRef, WarpSlot, displacement_pad, extend_warp_canonical,
    resample_path,
};
pub use warp_metrics::{
    WarpMetrics, disable as warp_metrics_disable, enable as warp_metrics_enable,
    reset as warp_metrics_reset, snapshot as warp_metrics_snapshot,
};
pub use work::{WorkError, WorkingColorSpace, WorkingImage, estimate_bytes};

/// 引擎语义版本：参数迁移与工程兼容都以它为准。独立于包版本（设计 §1）。
///
/// C08 起为 0.5.0：文档 schema 4、修补点与两条全图画质轴。
pub const ENGINE_VERSION: &str = "0.5.0";

/// C13 写出的存档引擎版本（文档 schema 5，带本地 LUT 槽）。
///
/// 只作**存档标签**：成像与显影身份仍按 [`ENGINE_VERSION`] 的基础语义计算，
/// LUT 步骤另行追加自己的算子版本、解释、规范内容与强度。
pub const LUT_ENGINE_VERSION: &str = "0.6.0";

/// C14 的存档标签：只标记文档含人物区。成像与显影身份仍按基础语义计算，
/// 确认覆盖的内容与映射由配方另追加身份。
pub const PERSON_ENGINE_VERSION: &str = "0.7.0";

/// C15 的存档标签：只标记文档含人像精修槽，显影前缀仍按基础语义计算。
pub const SKIN_ENGINE_VERSION: &str = "0.8.0";

/// C16 的存档标签：只标记文档含形变槽，显影前缀仍按基础语义计算。
pub const WARP_ENGINE_VERSION: &str = "0.9.0";

/// C17 的存档标签：只标记文档含美妆槽，显影前缀仍按基础语义计算。
pub const MAKEUP_ENGINE_VERSION: &str = "0.10.0";

/// C18 的存档标签：只标记文档含主体或天空自动区，显影前缀仍按基础语义计算。
pub const AUTO_MASK_ENGINE_VERSION: &str = "0.11.0";

/// C07 写出的引擎版本（文档 schema 3，多选区局部调整）。
pub const PREVIOUS_ENGINE_VERSION: &str = "0.4.0";

/// C06 写出的引擎版本（文档 schema 2，曲线、颜色混合与构图取样）。
pub const C06_ENGINE_VERSION: &str = "0.3.0";

/// C05 写出的引擎版本（文档 schema 1，十四项基础调整）。
pub const C05_ENGINE_VERSION: &str = "0.2.0";

/// C04 写出的旧引擎版本（文档 schema 1，三个 key）：只允许三个旧 key，读档时按旧规则校验。
pub const LEGACY_ENGINE_VERSION: &str = "0.1.0";
