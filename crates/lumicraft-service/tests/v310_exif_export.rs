//! V3-10 定向：导出隐私白名单的 EXIF 写回与回读。
//! 用自造的带四项拍摄参数 JPEG 作来源，导出后重新读回，核对白名单投影与去除规则。
#![allow(
    clippy::cast_possible_truncation,
    clippy::ptr_arg,
    clippy::cloned_ref_to_slice_refs,
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants,
    reason = "测试夹具按可读的断言式风格展开"
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_io::exif::{ExifWhitelist, Rational, ShootingMeta, inject_jpeg_exif, shooting_meta};
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::export_privacy::{PhotoTag, PrivacySpec};
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v310-exif-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn source_jpeg_with_exif() -> Vec<u8> {
    let img = RgbaImage::from_fn(24, 18, |x, y| {
        image::Rgba([x as u8 * 8, y as u8 * 8, 100, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Jpeg)
        .unwrap();
    let meta = ShootingMeta {
        exposure_time: Some(Rational {
            numerator: 1,
            denominator: 250,
        }),
        f_number: Some(Rational {
            numerator: 28,
            denominator: 10,
        }),
        iso: Some(400),
        focal_length: Some(Rational {
            numerator: 50,
            denominator: 1,
        }),
    };
    inject_jpeg_exif(&out.into_inner(), &meta).unwrap()
}

fn export_one(dir: &PathBuf, out: &PathBuf, keep: Vec<PhotoTag>) -> PathBuf {
    std::fs::write(dir.join("a.jpg"), source_jpeg_with_exif()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&[dir.clone()]).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::All,
            intent: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        })
        .unwrap();
    let variant = service.variant_info();
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format: OutputFormat::Jpeg,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: Some(PrivacySpec { keep }),
    };
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        _ => panic!("首批应被接纳"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
    out.join("a.jpg")
}

#[test]
fn whitelist_keeps_only_selected_shooting_params_and_strips_others() {
    let dir = temp_dir("keep");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let path = export_one(&dir, &out, vec![PhotoTag::Shutter, PhotoTag::FocalLength]);
    let bytes = std::fs::read(&path).unwrap();
    let meta = shooting_meta(&bytes).expect("导出应带最小 EXIF");
    assert!(meta.exposure_time.is_some());
    assert!(meta.focal_length.is_some());
    assert!(meta.f_number.is_none(), "未选光圈不应写出");
    assert!(meta.iso.is_none(), "未选 ISO 不应写出");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn default_privacy_writes_no_exif() {
    let dir = temp_dir("strip");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let path = export_one(&dir, &out, vec![]);
    let bytes = std::fs::read(&path).unwrap();
    // 默认移除全部来源元数据：要么无 EXIF，要么解析出全空。
    assert!(shooting_meta(&bytes).is_none_or(|m| m.is_empty()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn whitelist_projection_matches_io_layer() {
    let source = ShootingMeta {
        exposure_time: Some(Rational {
            numerator: 1,
            denominator: 125,
        }),
        f_number: Some(Rational {
            numerator: 20,
            denominator: 10,
        }),
        iso: Some(200),
        focal_length: Some(Rational {
            numerator: 35,
            denominator: 1,
        }),
    };
    let kept = ExifWhitelist {
        shutter: true,
        aperture: false,
        iso: true,
        focal_length: false,
    }
    .apply(&source);
    assert_eq!(
        kept,
        lumicraft_io::exif::shooting_meta_from_tiff(&lumicraft_io::exif::build_exif_tiff(&kept))
            .unwrap()
    );
}
