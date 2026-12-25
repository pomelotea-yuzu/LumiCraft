//! V4-12/13 · 单张 HDR 版本实际导出 10 位 BT.2020 PQ HEIC 与 SDR，回读位深/色域/传递函数，
//! 按同一位置核对 PQ 目标读数、亮部层次及 SDR 模拟/屏幕量化差异。
//!
//! `LUMICRAFT_V412_HDR_OUTPUT_DIR=artifacts/v4-12-verification/task13 \
//!  cargo test -p lumicraft-service --test v412_hdr_readback -- --ignored --nocapture`
//! 由 `fixtures/tools/verify_v412_hdr.py <目录>` 以系统 ImageIO/sips 独立核验。

#![cfg(target_os = "macos")]
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::cast_sign_loss,
    clippy::format_collect,
    clippy::too_many_arguments,
    reason = "真实 HDR 样片经正式导出回读：固定样片坐标、PQ 码值与外部核验字段是判据"
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use lumicraft_core::HdrPatchParts;
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_preflight::{ExportPreview, PreviewView};
use lumicraft_service::{EditPatch, EditorService, OutputFormat};
use serde_json::json;

const STAIRCASE: &str = "fixtures/v3-19/iso-staircase.heic";
const IMG_HDR: &str = "datasets/heic-samples/IMG_1054.HEIC";
const LEVELS: [(u32, f32); 4] = [(15, 0.25), (45, 1.15), (75, 2.0), (105, 3.5)];
const LEVEL_Y: u32 = 33;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn output_dir() -> PathBuf {
    std::env::var_os("LUMICRAFT_V412_HDR_OUTPUT_DIR").map_or_else(
        || {
            std::env::temp_dir().join(format!(
                "lumicraft-v412-hdr-readback-{}",
                std::process::id()
            ))
        },
        PathBuf::from,
    )
}

fn hdr_options() -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Heif10,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::LinearWhite,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn sdr_options() -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::LinearWhite,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn export_single(
    service: &EditorService,
    out_dir: &Path,
    file_name: &str,
    format: OutputFormat,
    size: OutputSize,
    options: &OutputOptions,
) -> PathBuf {
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.clone().unwrap();
    let variant = service.variant_info();
    let target = out_dir.join(file_name);
    if target.exists() {
        std::fs::remove_file(&target).unwrap();
    }
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: photo,
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format,
        size,
        target_dir: out_dir.to_path_buf(),
        target_file: Some(target.clone()),
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let review = service.prepare_output_review(&req, options, None).unwrap();
    let review_json = serde_json::to_value(&review).unwrap();
    let row = &review_json["rows"][0];
    assert!(row["reason"].is_null(), "{file_name}: {review_json}");
    let review_id = review_json["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&req, review_id).unwrap() else {
        panic!("{file_name}: 预检后应被接纳");
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{file_name}: {:?}",
        done.items[0].state
    );
    assert!(target.is_file(), "{file_name} 应实际写出");
    target
}

fn preview_region(
    service: &EditorService,
    photo: &str,
    revision: u64,
    size: OutputSize,
    options: &OutputOptions,
    region: [u32; 4],
    sample: [u32; 2],
    edr_headroom: Option<f32>,
) -> ExportPreview {
    service
        .preview_output_row(
            None,
            photo,
            revision,
            size,
            options,
            PreviewView {
                region: Some(region),
                sample: Some(sample),
                edr_headroom,
                ..PreviewView::default()
            },
            None,
        )
        .unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
#[ignore = "需要 macOS HEIF10 编码器与本机 HDR 样片"]
fn hdr_pq_heic_and_sdr_export_readback_against_target_readout() {
    assert!(
        lumicraft_io::can_encode_heif10(),
        "本机应支持 10 位 BT.2020 PQ HEIC"
    );
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();
    let archive = out_dir.join("archive");
    let _ = std::fs::remove_dir_all(&archive);
    let source = repo_root().join(STAIRCASE);
    let service = EditorService::new();
    service.attach_archive(&archive).unwrap();
    let info = service.open(&source).unwrap();
    let photo = service.workspace_snapshot().unwrap().current.unwrap();
    let revision = service.revision().unwrap();
    let region = [0, 0, info.effective_size.0, info.effective_size.1];

    let sdr_path = export_single(
        &service,
        &out_dir,
        "staircase-sdr.png",
        OutputFormat::Png,
        OutputSize::Original,
        &sdr_options(),
    );
    let pq_path = export_single(
        &service,
        &out_dir,
        "staircase-pq.heic",
        OutputFormat::Heif10,
        OutputSize::Original,
        &hdr_options(),
    );
    let sdr_bytes = std::fs::read(&sdr_path).unwrap();
    let pq_bytes = std::fs::read(&pq_path).unwrap();
    let sdr_img = image::open(&sdr_path).unwrap().to_rgba8();
    let limits = lumicraft_io::Limits::default();
    let probe = lumicraft_io::AppleHeicReader
        .probe(&pq_bytes, &limits)
        .unwrap();
    assert_eq!(probe.native_size, region_size(region));
    assert_eq!(probe.depth, Some(10), "HEIF10 回读位深应为 10");
    assert!(
        probe
            .color_space_name
            .as_deref()
            .is_some_and(|name| name.contains("2100") && name.contains("PQ")),
        "HEIF10 色彩声明应为 BT.2020 PQ: {:?}",
        probe.color_space_name
    );
    let decoded = lumicraft_io::AppleHeicReader
        .decode(&pq_bytes, &limits)
        .unwrap();
    assert_eq!((decoded.width, decoded.height), region_size(region));

    let mut levels = Vec::new();
    for (x, expected_linear) in LEVELS {
        let sample = [x, LEVEL_Y];
        let pq_preview = preview_region(
            &service,
            &photo,
            revision,
            OutputSize::Original,
            &hdr_options(),
            region,
            sample,
            None,
        );
        let pq_native = preview_region(
            &service,
            &photo,
            revision,
            OutputSize::Original,
            &hdr_options(),
            region,
            sample,
            Some(1.4),
        );
        assert_eq!(
            pq_preview.target_stats, pq_native.target_stats,
            "PQ 目标统计在原生 EDR 与模拟间一致"
        );
        assert_eq!(
            pq_preview.sample, pq_native.sample,
            "PQ 目标取样在原生 EDR 与模拟间一致"
        );
        assert!(pq_native.edr_pixels.is_some(), "原生分支应产生 EDR 像素");
        let target = pq_preview.sample.as_ref().unwrap();
        let offset = ((LEVEL_Y * region[2] + x) * 4) as usize;
        let sdr_preview_pixel = [
            pq_preview.pixels.rgba[offset],
            pq_preview.pixels.rgba[offset + 1],
            pq_preview.pixels.rgba[offset + 2],
            pq_preview.pixels.rgba[offset + 3],
        ];
        let sdr_file_pixel = [
            sdr_img.get_pixel(x, LEVEL_Y)[0],
            sdr_img.get_pixel(x, LEVEL_Y)[1],
            sdr_img.get_pixel(x, LEVEL_Y)[2],
            sdr_img.get_pixel(x, LEVEL_Y)[3],
        ];
        let decoded_offset = ((LEVEL_Y * decoded.width + x) * 4) as usize;
        let readback = decoded.samples[decoded_offset];
        let readback_linear_code = f32::from(readback) / 65535.0;
        levels.push(json!({
            "x": x,
            "y": LEVEL_Y,
            "expectedWorkLinear": expected_linear,
            "pqTargetSample": target,
            "pqTargetStats": pq_preview.target_stats,
            "nativeEdrPixelsPresent": pq_native.edr_pixels.is_some(),
            "sdrSimulatedPreviewPixel": sdr_preview_pixel,
            "sdrFilePixel": sdr_file_pixel,
            "pqFileReadbackRaw16": readback,
            "pqFileReadbackCode": readback_linear_code,
        }));
    }

    let sdr_preview = preview_region(
        &service,
        &photo,
        revision,
        OutputSize::Original,
        &sdr_options(),
        region,
        [LEVELS[1].0, LEVEL_Y],
        None,
    );
    let sdr_target = sdr_preview.sample.as_ref().unwrap();
    let sdr_file = [
        sdr_img.get_pixel(LEVELS[1].0, LEVEL_Y)[0],
        sdr_img.get_pixel(LEVELS[1].0, LEVEL_Y)[1],
        sdr_img.get_pixel(LEVELS[1].0, LEVEL_Y)[2],
    ];

    let manifest = json!({
        "sample": STAIRCASE,
        "sourceDimensions": info.effective_size,
        "pqFile": "staircase-pq.heic",
        "pqSha256": sha256(&pq_bytes),
        "pqProbe": {
            "depth": probe.depth,
            "nativeSize": probe.native_size,
            "colorSpaceName": probe.color_space_name,
            "iccBytes": probe.icc.as_ref().map_or(0, Vec::len),
        },
        "sdrFile": "staircase-sdr.png",
        "sdrSha256": sha256(&sdr_bytes),
        "levels": levels,
        "sdrReadback": {
            "sample": [LEVELS[1].0, LEVEL_Y],
            "targetSample": sdr_target,
            "previewPixel": [
                sdr_preview.pixels.rgba[(((LEVEL_Y * region[2]) + LEVELS[1].0) * 4) as usize],
                sdr_preview.pixels.rgba[(((LEVEL_Y * region[2]) + LEVELS[1].0) * 4) as usize + 1],
                sdr_preview.pixels.rgba[(((LEVEL_Y * region[2]) + LEVELS[1].0) * 4) as usize + 2],
            ],
            "filePixel": sdr_file,
        },
    });
    let manifest_path = out_dir.join("v412-hdr-readback.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    println!("V412_HDR_MANIFEST={}", manifest_path.display());

    // 另取本机真实 HDR 原片（Apple 增益图）走同一正式导出与回读路径；不动其原片。
    let real = repo_root().join(IMG_HDR);
    if real.is_file() {
        let real_out = out_dir.join("real");
        std::fs::create_dir_all(&real_out).unwrap();
        let real_archive = out_dir.join("archive-real");
        let _ = std::fs::remove_dir_all(&real_archive);
        let editor = EditorService::new();
        editor.attach_archive(&real_archive).unwrap();
        let real_info = editor.open(&real).unwrap();
        let token = editor.begin_gesture().unwrap();
        editor
            .draft_apply(
                token,
                &[EditPatch::Hdr(HdrPatchParts {
                    highlight_ev: Some(50),
                    enabled: None,
                })],
            )
            .unwrap();
        editor.draft_commit(token).unwrap();
        let _ = editor.flush_saves(Duration::from_secs(4));
        let real_photo = editor.workspace_snapshot().unwrap().current.unwrap();
        let real_revision = editor.revision().unwrap_or(0);
        let pq = export_single(
            &editor,
            &real_out,
            "img1054-pq.heic",
            OutputFormat::Heif10,
            OutputSize::MaxLongEdge(2048),
            &hdr_options(),
        );
        let sdr = export_single(
            &editor,
            &real_out,
            "img1054-sdr.png",
            OutputFormat::Png,
            OutputSize::MaxLongEdge(2048),
            &sdr_options(),
        );
        let pq_bytes = std::fs::read(&pq).unwrap();
        let sdr_bytes = std::fs::read(&sdr).unwrap();
        let probe = lumicraft_io::AppleHeicReader
            .probe(&pq_bytes, &limits)
            .unwrap();
        assert_eq!(probe.depth, Some(10));
        assert!(
            probe
                .color_space_name
                .as_deref()
                .is_some_and(|name| name.contains("2100") && name.contains("PQ"))
        );
        let sdr_dims = image::open(&sdr).unwrap();
        assert_eq!((sdr_dims.width(), sdr_dims.height()), probe.native_size);
        let real_region = [300, 1180, 200, 160];
        let real_rel_sample = [100, 80];
        let real_abs = [400, 1260];
        let real_pq_preview = preview_region(
            &editor,
            &real_photo,
            real_revision,
            OutputSize::MaxLongEdge(2048),
            &hdr_options(),
            real_region,
            real_rel_sample,
            None,
        );
        let real_sdr_preview = preview_region(
            &editor,
            &real_photo,
            real_revision,
            OutputSize::MaxLongEdge(2048),
            &sdr_options(),
            real_region,
            real_rel_sample,
            None,
        );
        let real_decoded = lumicraft_io::AppleHeicReader
            .decode(&pq_bytes, &limits)
            .unwrap();
        let real_offset = ((real_abs[1] * real_decoded.width + real_abs[0]) * 4) as usize;
        let real_raw16 = real_decoded.samples[real_offset];
        let real_sdr_img = image::open(&sdr).unwrap().to_rgba8();
        let real_sdr_file = [
            real_sdr_img.get_pixel(real_abs[0], real_abs[1])[0],
            real_sdr_img.get_pixel(real_abs[0], real_abs[1])[1],
            real_sdr_img.get_pixel(real_abs[0], real_abs[1])[2],
        ];
        let real_sdr_offset =
            ((real_rel_sample[1] * real_region[2] + real_rel_sample[0]) * 4) as usize;
        let real_sdr_preview_pixel = [
            real_sdr_preview.pixels.rgba[real_sdr_offset],
            real_sdr_preview.pixels.rgba[real_sdr_offset + 1],
            real_sdr_preview.pixels.rgba[real_sdr_offset + 2],
        ];
        let real_target = real_pq_preview.sample.as_ref().unwrap();
        let real_readback_code = f32::from(real_raw16) / 65535.0;
        let code_delta_bits = (real_readback_code - real_target.code[0]).abs() * 1023.0;
        assert!(
            code_delta_bits <= 1.5,
            "真实 HDR 同位置 PQ 码值应落在 10 位量化一步内：{real_readback_code} vs {}",
            real_target.code[0]
        );
        let real_manifest = json!({
            "sample": IMG_HDR,
            "sourceDimensions": real_info.effective_size,
            "requestedMaxEdge": 2048,
            "pqFile": "real/img1054-pq.heic",
            "pqSha256": sha256(&pq_bytes),
            "pqProbe": {
                "depth": probe.depth,
                "nativeSize": probe.native_size,
                "colorSpaceName": probe.color_space_name,
                "iccBytes": probe.icc.as_ref().map_or(0, Vec::len),
            },
            "sdrFile": "real/img1054-sdr.png",
            "sdrSha256": sha256(&sdr_bytes),
            "sdrDimensions": [sdr_dims.width(), sdr_dims.height()],
            "highlightPatchEv": 0.5,
            "targetReadback": {
                "region": real_region,
                "sampleRelative": real_rel_sample,
                "sampleAbsolute": real_abs,
                "pqTargetSample": real_target,
                "pqTargetStats": real_pq_preview.target_stats,
                "pqFileReadbackRaw16": real_raw16,
                "pqFileReadbackCode": real_readback_code,
                "pqDeltaBits10": code_delta_bits,
                "sdrSimulatedPreviewPixel": real_sdr_preview_pixel,
                "sdrFilePixel": real_sdr_file,
            },
        });
        std::fs::write(
            out_dir.join("v412-hdr-real.json"),
            serde_json::to_string_pretty(&real_manifest).unwrap(),
        )
        .unwrap();
        let _ = editor.flush_saves(Duration::from_secs(4));
        editor.close_archive().unwrap();
        let _ = std::fs::remove_dir_all(&real_archive);
    }

    let _ = service.flush_saves(Duration::from_secs(2));
    service.close_archive().unwrap();
    let _ = std::fs::remove_dir_all(&archive);
}

fn region_size(region: [u32; 4]) -> (u32, u32) {
    (region[2], region[3])
}
