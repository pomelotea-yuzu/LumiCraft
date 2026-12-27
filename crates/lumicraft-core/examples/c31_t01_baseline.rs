//! C31/T01 · 大图细转目标的中间足迹基准探针（2026-12-09）。
//!
//! 目的：为 C31-03「改后实际写入的可避免中间字节和同时持有峰值低于旧路径」锁定
//! 一个可复核的对照数字。只做**分配点几何计算**，不读任何私有样片、不写像素：
//! 两条路径物化的 `processed` 缓冲尺寸都直接取自正式执行实际调用的两个足迹函数——
//! 旧整图带路径用 `FrameGeometry::source_footprint`（见 `exec::sample_rotated`），
//! 分块路径用 `tiles::input_footprint_for`（见 `EditorService::render_tiled`）。
//! 每像素 4 个 f32 = 16 B，与 `WorkingImage` 一致。
//!
//! 运行：
//!   cargo run -p lumicraft-core --release --example c31_t01_baseline -- <w> <h> <angle_tenths>
//! 默认 5600×3728、12.0°（非 90° 倍数，细转）。输出一行 `JSON` 到 stdout，
//! 证据落 `artifacts/c31-verification/t01/baseline.json`（命令与构建身份记在
//! `implementation/17`）。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::default_constructed_unit_structs,
    clippy::default_trait_access,
    clippy::doc_markdown
)]

use lumicraft_core::{
    CropRect, Extent, Framing, ImageVersions, ImagingSnapshot, RenderPlan, RenderTarget,
    SourceIdentity, SourceKind, fit_crop, input_footprint_for, tile_grid_for,
};

const SAMPLES_BYTES: u64 = 16; // RGBAf32
const FIT_BAND_BUDGET_BYTES: u64 = 4 * 1024 * 1024;

fn snapshot(framing: Framing, crop: Option<CropRect>) -> ImagingSnapshot {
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
        source: SourceIdentity::new("c".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params: Default::default(),
        crop,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing,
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
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

/// 复刻 `exec::rotated_band_rows`：每带成片样本不超过 4 MiB。
fn rotated_band_rows(width: u32) -> u32 {
    let row_bytes = u64::from(width).saturating_mul(SAMPLES_BYTES).max(1);
    let rows = FIT_BAND_BUDGET_BYTES / row_bytes;
    u32::try_from(rows.clamp(1, 1024)).unwrap_or(1)
}

fn region_bytes(region: &lumicraft_core::PixelRegion) -> u64 {
    u64::from(region.width)
        .saturating_mul(u64::from(region.height))
        .saturating_mul(SAMPLES_BYTES)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let width: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5600);
    let height: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3728);
    let angle: i16 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(120);
    assert!(width > 0 && height > 0, "尺寸须为正");
    assert!(angle != 0 && angle % 900 != 0, "须为非直角细转");

    let framing = Framing {
        quarter_turns: 0,
        angle_tenths: angle,
    };
    let source = Extent::new(width, height);
    let viewer = lumicraft_core::FrameGeometry::grid_of(source, framing).expect("几何合法");
    let grid = viewer.grid();
    let crop = fit_crop(&viewer, CropRect::full(grid.width, grid.height), None).expect("裁框");
    let plan =
        RenderPlan::compile(&snapshot(framing, Some(crop)), RenderTarget::Full).expect("计划编译");
    let output = viewer.output();

    // ---- 旧路径：整图按 O 带，每带物化 source_footprint 的 processed ----
    let band = rotated_band_rows(output.width);
    let mut whole_write = 0u64;
    let mut whole_peak = 0u64;
    let mut bands = 0u64;
    let mut y = 0u32;
    while y < output.height {
        let rows = band.min(output.height - y);
        let region = lumicraft_core::PixelRegion {
            x: 0,
            y,
            width: output.width,
            height: rows,
        };
        let grid_region = viewer.output_region_to_grid(region);
        if let Some(footprint) = viewer.source_footprint(grid_region) {
            let bytes = region_bytes(&footprint);
            whole_write = whole_write.saturating_add(bytes);
            whole_peak = whole_peak.max(bytes);
            bands += 1;
        }
        y += rows;
    }

    // ---- 分块路径：固定锚点块，每块物化 input_footprint 的 processed ----
    let tiles_grid = tile_grid_for(&plan, source, 256, 256).expect("块网格");
    let mut tiled_write = 0u64;
    let mut tiled_peak = 0u64;
    let mut tiles = 0u64;
    for row in 0..tiles_grid.rows() {
        for col in 0..tiles_grid.columns() {
            let tile = tiles_grid.tile(col, row).expect("块在界内");
            let footprint = input_footprint_for(&plan, source, tile, false).expect("足迹");
            let bytes = region_bytes(&footprint.source);
            tiled_write = tiled_write.saturating_add(bytes);
            tiled_peak = tiled_peak.max(bytes);
            tiles += 1;
        }
    }

    let write_saved = whole_write.saturating_sub(tiled_write);
    let peak_saved = whole_peak.saturating_sub(tiled_peak);
    println!(
        "{{\"source\":\"{}x{}\",\"angle_tenths\":{},\"output\":\"{}x{}\",\"old_bands\":{},\"new_tiles\":{},\"old_processed_write_bytes\":{},\"new_processed_write_bytes\":{},\"old_single_band_peak_bytes\":{},\"new_single_tile_peak_bytes\":{},\"write_saved_bytes\":{},\"peak_saved_bytes\":{},\"write_reduction_pct\":{:.2},\"peak_reduction_pct\":{:.2},\"block_pixels\":{}}}",
        width,
        height,
        angle,
        output.width,
        output.height,
        bands,
        tiles,
        whole_write,
        tiled_write,
        whole_peak,
        tiled_peak,
        write_saved,
        peak_saved,
        if whole_write == 0 {
            0.0
        } else {
            write_saved as f64 * 100.0 / whole_write as f64
        },
        if whole_peak == 0 {
            0.0
        } else {
            peak_saved as f64 * 100.0 / whole_peak as f64
        },
        width as u64 * height as u64,
    );

    assert!(
        whole_write > 0 && tiled_write > 0,
        "两条路径都应物化中间缓冲"
    );
    assert!(
        tiled_write < whole_write,
        "分块路径的可避免中间写入必须低于旧整带路径"
    );
    assert!(
        tiled_peak < whole_peak,
        "分块路径的单次持有峰值必须低于旧整带路径"
    );
}
