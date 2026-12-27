//! C33 T08 · 执行策略进缓存键、不进配方身份（D1）。
//!
//! 同一散景 plan 在 CPU 参照与 Metal 后端下，准确目标块键必须不同（CPU 输出不得
//! 冒充 Metal 命中）；无散景 plan 的块键不受后端变化影响；配方/imaging 身份恒定。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "票据夹具用显式索引与固定小尺寸"
)]

use std::sync::Arc;

use lumicraft_core::tiles::{
    SamplingGrid, WorkKey, prefix_dependencies, target_dependencies, tile_signature,
};
use lumicraft_core::*;

const W: u32 = 64;
const H: u32 = 48;

fn snapshot(lens: bool) -> ImagingSnapshot {
    ImagingSnapshot {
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
        source: SourceIdentity::new("c33-ticket"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: if lens {
            Some(LensBlurSlot {
                object_id: "obj".into(),
                interpretation: LENS_OPERATOR_VERSION,
                focus_x: 0.5,
                focus_y: 0.5,
                focus_depth: 0.7,
                enabled: true,
                strength_percent: 50,
                ..LensBlurSlot::initial()
            })
        } else {
            None
        },
        raw_develop: None,
        versions: ImageVersions {
            engine: ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

fn lens_ops() -> LensOps {
    let pixels = (W * H) as usize;
    let mut raster = vec![0u8; pixels * 3];
    for i in 0..pixels {
        raster[i * 3..i * 3 + 2].copy_from_slice(&encode_depth(0.7).to_le_bytes());
        raster[i * 3 + 2] = 128;
    }
    LensOps {
        raster: Arc::from(raster),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: W,
            y1: H,
        },
        source_width: W,
        source_height: H,
        focus_x: 0.5,
        focus_y: 0.5,
        focus_depth: 0.7,
        strength_percent: 50,
        interpretation: LENS_OPERATOR_VERSION,
        content_identity: "c33-ticket".into(),
    }
}

fn plan(lens: bool) -> RenderPlan {
    if lens {
        let lens = lens_ops();
        RenderPlan::compile_with_lens_blur(
            &snapshot(true),
            RenderTarget::Full,
            &[],
            None,
            None,
            None,
            None,
            None,
            &[],
            None,
            Some(&lens),
        )
        .unwrap()
    } else {
        RenderPlan::compile(&snapshot(false), RenderTarget::Full).unwrap()
    }
}

fn block_key(plan: &RenderPlan) -> Vec<String> {
    let source = Extent::new(W, H);
    let grid = SamplingGrid::of(&plan.target, plan.output_extent(source).unwrap());
    let tile = PixelRegion {
        x: 0,
        y: 0,
        width: W,
        height: H / 2,
    };
    let upstream = WorkKey::new(
        "develop",
        prefix_dependencies(&plan.snapshot.canonical_develop(), &plan.contracts()),
    );
    let tile_key = tile_signature(&grid, tile, plan.framing());
    target_dependencies(plan, source, &grid, tile, &upstream, &tile_key, "fixture")
}

#[derive(Debug)]
struct NamedBackend(&'static str);
impl LensBlurKernel for NamedBackend {
    fn identity(&self) -> &str {
        self.0
    }
    fn apply(
        &self,
        _src: &mut [f32],
        _depth: &[f32],
        _guide: &[f32],
        _w: u32,
        _h: u32,
        _f: f32,
        _s: u8,
    ) -> Result<(), LensExecError> {
        Ok(())
    }
}

#[test]
fn lens_plan_block_key_binds_backend_but_not_recipe_identity() {
    let lp = plan(true);
    let np = plan(false);

    // 无后端（CPU 参照）时的键与配方身份。
    uninstall_lens_kernel();
    let lens_cpu = block_key(&lp);
    let no_lens_cpu = block_key(&np);
    let lens_recipe = lp.recipe().canonical_no_local().to_vec();
    assert!(lens_cpu.iter().any(|k| k.starts_with("lens-exec:cpu")));
    assert!(!no_lens_cpu.iter().any(|k| k.starts_with("lens-exec:")));

    // 安装 Metal 身份后端：散景块键变化，无散景块键不变，配方身份恒定。
    install_lens_kernel(Arc::new(NamedBackend(
        "lens-kernel:metal:test:src1:Apple M5 Pro",
    )));
    let lens_metal = block_key(&lp);
    let no_lens_metal = block_key(&np);
    uninstall_lens_kernel();

    assert_ne!(lens_cpu, lens_metal, "CPU/Metal 输出不得互串缓存");
    assert!(lens_metal.iter().any(|k| k.contains("metal")));
    assert_eq!(no_lens_cpu, no_lens_metal, "无散景 plan 键不受后端影响");
    assert_eq!(
        lens_recipe,
        lp.recipe().canonical_no_local().to_vec(),
        "配方身份不随执行策略变化"
    );
}

#[test]
fn backend_identity_is_exposed_for_receipt() {
    install_lens_kernel(Arc::new(NamedBackend(
        "lens-kernel:metal:test:src1:Apple M5 Pro",
    )));
    let id = lens_kernel_identity().expect("已安装后端应有身份");
    assert!(id.contains("lens-kernel:metal:"), "执行身份可进回执");
    uninstall_lens_kernel();
    assert_eq!(lens_kernel_identity(), None);
}
