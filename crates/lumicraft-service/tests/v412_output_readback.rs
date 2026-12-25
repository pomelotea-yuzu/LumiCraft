//! V4-12/12 · 正式导出路径写出 sRGB / Display P3 的 SDR 无损与有损成片，独立回读尺寸、位深、色彩标记，
//! 并按同规格 100% 目标预览核对具名区域位置、目标读数与 8 位预览量化差异。
//!
//! 依赖本机样片（`datasets/proto-photos/_DSC6640.JPG`），标 `#[ignore]`：
//! `LUMICRAFT_V412_OUTPUT_DIR=artifacts/v4-12-verification/task12 \
//!  cargo test -p lumicraft-service --test v412_output_readback -- --ignored --nocapture`
//! 随后由 `fixtures/tools/verify_v412_output.py <目录>` 以系统/PIL 独立回读核验。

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
    clippy::needless_range_loop,
    clippy::too_many_arguments,
    reason = "真实样片经正式导出回读：固定样片坐标、逐像素量化与外部核验字段是判据"
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use image::DynamicImage;
use lumicraft_core::CropRect;
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_preflight::{ExportPreview, PreviewView};
use lumicraft_service::{EditPatch, EditorService, OutputFormat};
use serde_json::{Value, json};

const SAMPLE: &str = "datasets/proto-photos/_DSC6640.JPG";
const CROP: [u32; 4] = [1500, 1200, 2400, 1600];
/// 任务 1 具名区域在确认裁框（1500,1200 起 2400×1600）后的成片坐标。
const RED_CAR: [u32; 4] = [900, 500, 360, 220];
const GRAY_TRACK: [u32; 4] = [1600, 1100, 260, 180];
const REDUCED_EDGE: u32 = 1024;
const LOSSY_EDGE: u32 = 512;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn output_dir() -> PathBuf {
    std::env::var_os("LUMICRAFT_V412_OUTPUT_DIR").map_or_else(
        || {
            std::env::temp_dir().join(format!(
                "lumicraft-v412-output-readback-{}",
                std::process::id()
            ))
        },
        PathBuf::from,
    )
}

fn encode_options(
    format: EncodeFormat,
    depth: ColorDepth,
    color: OutputColor,
    quality: u8,
) -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format,
            depth,
            color,
            background: Background::LinearWhite,
            quality,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn preview_region(
    service: &EditorService,
    photo: &str,
    revision: u64,
    size: OutputSize,
    options: &OutputOptions,
    region: [u32; 4],
) -> ExportPreview {
    let sample = [region[2] / 2, region[3] / 2];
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
                ..PreviewView::default()
            },
            None,
        )
        .unwrap()
}

fn preview_extent(
    service: &EditorService,
    photo: &str,
    revision: u64,
    size: OutputSize,
    options: &OutputOptions,
) -> (u32, u32) {
    service
        .preview_output_row(
            None,
            photo,
            revision,
            size,
            options,
            PreviewView::default(),
            None,
        )
        .unwrap()
        .dimensions
}

fn scale_region(region: [u32; 4], source: (u32, u32), target: (u32, u32)) -> [u32; 4] {
    let sx = f64::from(target.0) / f64::from(source.0);
    let sy = f64::from(target.1) / f64::from(source.1);
    let width = (f64::from(region[2]) * sx).round().max(1.0) as u32;
    let height = (f64::from(region[3]) * sy).round().max(1.0) as u32;
    let width = width.min(target.0);
    let height = height.min(target.1);
    let x = ((f64::from(region[0]) * sx).round() as u32).min(target.0 - width);
    let y = ((f64::from(region[1]) * sy).round() as u32).min(target.1 - height);
    [x, y, width, height]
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
    assert_eq!(row["fileName"].as_str(), Some(file_name));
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
    let _ = service.flush_saves(Duration::from_secs(4));
    assert!(target.is_file(), "{file_name} 应实际写出");
    target
}

fn png_chunks(bytes: &[u8]) -> Vec<(String, usize)> {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let mut chunks = Vec::new();
    let mut offset = 8usize;
    while offset + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(&bytes[offset + 4..offset + 8]).to_string();
        chunks.push((name, len));
        offset += 12 + len;
        if offset > bytes.len() {
            break;
        }
    }
    chunks
}

fn readback_lossless(
    path: &Path,
    preview: &ExportPreview,
    region: [u32; 4],
    depth: ColorDepth,
) -> Value {
    let decoded = image::open(path).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        preview.dimensions,
        "{} 尺寸应与同规格回执一致",
        path.display()
    );
    let is_16 = matches!(
        &decoded,
        DynamicImage::ImageRgb16(_) | DynamicImage::ImageRgba16(_)
    );
    assert_eq!(
        is_16,
        depth == ColorDepth::Sixteen,
        "{} 位深",
        path.display()
    );
    let pixels16 = decoded.to_rgba16();
    let preview_rgba = &preview.pixels.rgba;
    assert_eq!(
        (preview.pixels.width, preview.pixels.height),
        (region[2], region[3]),
        "100% 预览像素应为区域尺寸"
    );
    let mut max_diff = 0u8;
    for y in 0..region[3] {
        for x in 0..region[2] {
            let file_px = pixels16.get_pixel(region[0] + x, region[1] + y);
            let offset = ((y * region[2] + x) * 4) as usize;
            for channel in 0..3 {
                let file_code = if depth == ColorDepth::Sixteen {
                    u8::try_from((u32::from(file_px[channel]) + 128) / 257).unwrap()
                } else {
                    u8::try_from(u32::from(file_px[channel]) / 257).unwrap()
                };
                max_diff = max_diff.max(file_code.abs_diff(preview_rgba[offset + channel]));
            }
        }
    }
    assert!(
        max_diff <= 1,
        "{} 8 位预览与成片区域量化差应不超过 1 级，实际 {max_diff}",
        path.display()
    );
    let sample = preview.sample.as_ref().expect("同预览目标取样");
    let abs_x = region[0] + sample.x;
    let abs_y = region[1] + sample.y;
    let file_px = pixels16.get_pixel(abs_x, abs_y);
    let mut file_codes = [0u32; 3];
    let mut file_norm = [0.0f32; 3];
    for channel in 0..3 {
        let value = u32::from(file_px[channel]);
        file_codes[channel] = if depth == ColorDepth::Sixteen {
            value
        } else {
            (value + 128) / 257
        };
        file_norm[channel] = if depth == ColorDepth::Sixteen {
            value as f32 / 65535.0
        } else {
            (value / 257) as f32 / 255.0
        };
        let target_code = sample.code[channel];
        let diff_codes = (target_code - file_norm[channel]).abs() * 255.0;
        assert!(
            diff_codes <= 1.5,
            "{} 目标读数 {} 与文件码值 {} 偏差 {diff_codes}",
            path.display(),
            target_code,
            file_norm[channel]
        );
    }
    let offset = (((sample.y * region[2]) + sample.x) * 4) as usize;
    let preview_pixel = [
        preview_rgba[offset],
        preview_rgba[offset + 1],
        preview_rgba[offset + 2],
        preview_rgba[offset + 3],
    ];
    json!({
        "region": region,
        "sampleRelative": [sample.x, sample.y],
        "sampleAbsolute": [abs_x, abs_y],
        "targetSample": sample,
        "targetStats": preview.target_stats.as_ref().expect("同预览目标统计"),
        "previewPixel": preview_pixel,
        "fileSampleCodes": file_codes,
        "maxPreviewDiff": max_diff,
    })
}

fn lossless_case(
    service: &EditorService,
    out_dir: &Path,
    photo: &str,
    revision: u64,
    name: &str,
    file_name: &str,
    format: OutputFormat,
    encode_format: EncodeFormat,
    depth: ColorDepth,
    color: OutputColor,
    size: OutputSize,
    regions: &[([u32; 4], &str)],
) -> Value {
    let options = encode_options(encode_format, depth, color, 92);
    let path = export_single(service, out_dir, file_name, format, size, &options);
    let bytes = std::fs::read(&path).unwrap();
    let mut notes = Vec::new();
    let mut checks = Vec::new();
    for (region, label) in regions {
        let preview = preview_region(service, photo, revision, size, &options, *region);
        let check = readback_lossless(&path, &preview, *region, depth);
        checks.push(json!({ "label": label, "check": check }));
    }
    match encode_format {
        EncodeFormat::Png => {
            let chunks = png_chunks(&bytes);
            let names: Vec<&str> = chunks.iter().map(|(n, _)| n.as_str()).collect();
            assert_eq!(bytes[24], 8, "PNG IHDR 位深应为 8");
            if color == OutputColor::Srgb {
                assert!(names.contains(&"sRGB"), "sRGB PNG 应写 sRGB 块");
                assert!(!names.contains(&"iCCP"), "sRGB PNG 不应写 iCCP");
                notes.push("PNG sRGB 块 + gAMA/cHRM".to_string());
            } else {
                assert!(names.contains(&"iCCP"), "P3 PNG 应写 iCCP");
                assert!(!names.contains(&"sRGB"), "P3 PNG 不应写 sRGB 块");
                notes.push("PNG iCCP Display P3".to_string());
            }
            notes.push(format!("chunks={}", names.join(",")));
        }
        EncodeFormat::Tiff => {
            assert!(
                (&bytes[0..2] == b"II" || &bytes[0..2] == b"MM"),
                "TIFF 容器签名"
            );
            assert!(
                bytes.windows(4).any(|w| w == b"acsp"),
                "TIFF 应嵌入完整 ICC profile"
            );
            let srgb_desc: Vec<u8> = "sRGB IEC61966-2.1"
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect();
            if color == OutputColor::Srgb {
                assert!(
                    bytes
                        .windows(srgb_desc.len())
                        .any(|w| w == srgb_desc.as_slice()),
                    "TIFF sRGB ICC 描述"
                );
            } else {
                assert!(
                    !bytes
                        .windows(srgb_desc.len())
                        .any(|w| w == srgb_desc.as_slice()),
                    "TIFF P3 不应是 sRGB profile"
                );
                let p3_desc: Vec<u8> = "Display P3 (LumiCraft)"
                    .encode_utf16()
                    .flat_map(u16::to_be_bytes)
                    .collect();
                assert!(
                    bytes
                        .windows(p3_desc.len())
                        .any(|w| w == p3_desc.as_slice()),
                    "TIFF P3 ICC 描述"
                );
            }
            notes.push("TIFF ICC acsp".to_string());
        }
        _ => panic!("无损用例只期望 PNG/TIFF"),
    }
    json!({
        "kind": "lossless",
        "name": name,
        "file": file_name,
        "format": encode_format.as_str(),
        "color": color.as_str(),
        "depth": depth.bits(),
        "size": match size { OutputSize::Original => "original".to_string(), OutputSize::MaxLongEdge(e) => format!("maxLongEdge:{e}"), _ => "other".to_string() },
        "dimensions": preview_extent(service, photo, revision, size, &options),
        "sha256": lumicraft_sha256(&bytes),
        "checks": checks,
        "notes": notes,
    })
}

fn lumicraft_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn lossy_case(
    service: &EditorService,
    out_dir: &Path,
    photo: &str,
    revision: u64,
    source_size: (u32, u32),
    name: &str,
    file_name: &str,
    format: OutputFormat,
    encode_format: EncodeFormat,
    color: OutputColor,
    quality: u8,
) -> Option<Value> {
    if !lumicraft_io::output_spec::encoder_available(encode_format) {
        return None;
    }
    let size = OutputSize::MaxLongEdge(LOSSY_EDGE);
    let options = encode_options(encode_format, ColorDepth::Eight, color, quality);
    let extent = preview_extent(service, photo, revision, size, &options);
    let path = export_single(service, out_dir, file_name, format, size, &options);
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() > 32, "{file_name} 成片不应为空");
    match encode_format {
        EncodeFormat::Jpeg => assert_eq!(&bytes[..2], &[0xFF, 0xD8]),
        EncodeFormat::Webp => assert_eq!(&bytes[..4], b"RIFF"),
        EncodeFormat::Heic | EncodeFormat::Avif => assert_eq!(&bytes[4..8], b"ftyp"),
        _ => panic!("有损用例只期望 JPEG/WebP/HEIC/AVIF"),
    }
    if matches!(encode_format, EncodeFormat::Jpeg) {
        let decoded = image::open(&path).unwrap();
        assert_eq!((decoded.width(), decoded.height()), extent, "JPEG 回读尺寸");
    }
    let region = scale_region(RED_CAR, source_size, extent);
    let preview = preview_region(service, photo, revision, size, &options, region);
    let sample = preview.sample.as_ref().unwrap();
    let case = json!({
        "kind": "lossy",
        "name": name,
        "file": file_name,
        "format": encode_format.as_str(),
        "color": color.as_str(),
        "depth": 8,
        "size": format!("maxLongEdge:{LOSSY_EDGE}"),
        "dimensions": extent,
        "sha256": lumicraft_sha256(&bytes),
        "region": region,
        "sampleRelative": [sample.x, sample.y],
        "sampleAbsolute": [region[0] + sample.x, region[1] + sample.y],
        "targetSample": sample,
        "targetStats": preview.target_stats.as_ref().unwrap(),
        "previewPixel": preview.pixels.rgba[(((sample.y * region[2]) + sample.x) * 4) as usize..(((sample.y * region[2]) + sample.x) * 4) as usize + 4].to_vec(),
        "previewNoteExpected": format!("预览不含 {} 压缩效果", encode_format.as_str().to_uppercase()),
        "capabilityNote": lumicraft_io::output_spec::capability(encode_format).note,
        "actualFileWritten": true,
    });
    Some(case)
}

#[test]
#[ignore = "需要本机样片 datasets/proto-photos/_DSC6640.JPG 与 macOS 系统编码器"]
fn export_sdr_lossless_and_lossy_and_readback_against_target_preview() {
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();
    let sample = repo_root().join(SAMPLE);
    let service = EditorService::new();
    let archive = out_dir.join("archive");
    let _ = std::fs::remove_dir_all(&archive);
    service.attach_archive(&archive).unwrap();
    let info = service.open(&sample).unwrap();
    let source_size = info.effective_size;
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Crop(Some(CropRect {
                x: CROP[0],
                y: CROP[1],
                width: CROP[2],
                height: CROP[3],
            }))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.flush_saves(Duration::from_secs(4));
    let photo = service.workspace_snapshot().unwrap().current.unwrap();
    let revision = service.revision().unwrap();
    assert_eq!(source_size, (5568, 3712), "样片尺寸");

    let reduced = OutputSize::MaxLongEdge(REDUCED_EDGE);
    let reduced_extent = preview_extent(
        &service,
        &photo,
        revision,
        reduced,
        &encode_options(
            EncodeFormat::Tiff,
            ColorDepth::Sixteen,
            OutputColor::Srgb,
            92,
        ),
    );
    let reduced_red = scale_region(RED_CAR, source_size, reduced_extent);
    let reduced_gray = scale_region(GRAY_TRACK, source_size, reduced_extent);

    let orig_regions: [([u32; 4], &str); 2] = [(RED_CAR, "redCar"), (GRAY_TRACK, "grayTrack")];
    let reduced_regions: [([u32; 4], &str); 2] = [
        (reduced_red, "redCarScaled"),
        (reduced_gray, "grayTrackScaled"),
    ];
    let mut lossless = Vec::new();
    let specs = [
        (
            "sRGB 原尺寸 PNG 8 位",
            "srgb-original.png",
            OutputFormat::Png,
            EncodeFormat::Png,
            ColorDepth::Eight,
            OutputColor::Srgb,
            OutputSize::Original,
            orig_regions.as_slice(),
        ),
        (
            "Display P3 原尺寸 PNG 8 位",
            "display-p3-original.png",
            OutputFormat::Png,
            EncodeFormat::Png,
            ColorDepth::Eight,
            OutputColor::DisplayP3,
            OutputSize::Original,
            orig_regions.as_slice(),
        ),
        (
            "sRGB 缩小 TIFF 16 位",
            "srgb-1024.tiff",
            OutputFormat::Tiff,
            EncodeFormat::Tiff,
            ColorDepth::Sixteen,
            OutputColor::Srgb,
            reduced,
            reduced_regions.as_slice(),
        ),
        (
            "Display P3 缩小 TIFF 16 位",
            "display-p3-1024.tiff",
            OutputFormat::Tiff,
            EncodeFormat::Tiff,
            ColorDepth::Sixteen,
            OutputColor::DisplayP3,
            reduced,
            reduced_regions.as_slice(),
        ),
    ];
    for (name, file, format, encode_format, depth, color, size, regions) in specs {
        lossless.push(lossless_case(
            &service,
            &out_dir,
            &photo,
            revision,
            name,
            file,
            format,
            encode_format,
            depth,
            color,
            size,
            regions,
        ));
    }

    let mut lossy = Vec::new();
    let mut skipped = Vec::new();
    let lossy_specs = [
        (
            "JPEG sRGB 缩小",
            "lossy-jpeg-512.jpg",
            OutputFormat::Jpeg,
            EncodeFormat::Jpeg,
            OutputColor::Srgb,
            88,
        ),
        (
            "WebP sRGB 缩小",
            "lossy-webp-512.webp",
            OutputFormat::Webp,
            EncodeFormat::Webp,
            OutputColor::Srgb,
            85,
        ),
        (
            "HEIC sRGB 缩小",
            "lossy-heic-512.heic",
            OutputFormat::Heic,
            EncodeFormat::Heic,
            OutputColor::Srgb,
            80,
        ),
        (
            "AVIF sRGB 缩小",
            "lossy-avif-512.avif",
            OutputFormat::Avif,
            EncodeFormat::Avif,
            OutputColor::Srgb,
            80,
        ),
    ];
    for (name, file, format, encode_format, color, quality) in lossy_specs {
        match lossy_case(
            &service,
            &out_dir,
            &photo,
            revision,
            (CROP[2], CROP[3]),
            name,
            file,
            format,
            encode_format,
            color,
            quality,
        ) {
            Some(case) => lossy.push(case),
            None => skipped.push(json!({
                "format": encode_format.as_str(),
                "reason": format!("本机编码器不可用：{}", lumicraft_io::output_spec::capability(encode_format).note),
            })),
        }
    }
    assert!(
        lossy.len() >= 2,
        "本机应至少可写 JPEG/WebP 有损输出，实际 {lossy:?}"
    );

    let manifest = json!({
        "sample": SAMPLE,
        "sourceDimensions": source_size,
        "confirmedCrop": CROP,
        "reducedDimensions": reduced_extent,
        "namedRegions": {
            "redCarOriginal": RED_CAR,
            "grayTrackOriginal": GRAY_TRACK,
            "redCarScaled": reduced_red,
            "grayTrackScaled": reduced_gray,
        },
        "lossless": lossless,
        "lossy": lossy,
        "skipped": skipped,
        "reusedV411Evidence": [
            "crates/lumicraft-service/tests/queue_formats.rs: 16 位 P3 PNG 队列冻结与 8 位预览量化差 <= 1",
            "crates/lumicraft-service/tests/service_formats.rs: 六格式正式导出容器签名与 PNG/JPEG 独立解码、P3 PNG iCCP",
            "apps/desktop/tests/export/export_capabilities.test.js: 能力驱动的位深/色彩/背景组合与不可用编码器说明",
            "apps/desktop/src/export/export_controller.ts: LOSSY_FORMATS 预览说明（预览不含 JPEG/HEIC/WEBP/AVIF/HEIF10 压缩效果）",
        ],
    });
    let manifest_path = out_dir.join("v412-readback.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    println!("V412_OUTPUT_MANIFEST={}", manifest_path.display());
    let _ = service.flush_saves(Duration::from_secs(2));
    service.close_archive().unwrap();
    let _ = std::fs::remove_dir_all(&archive);
}
