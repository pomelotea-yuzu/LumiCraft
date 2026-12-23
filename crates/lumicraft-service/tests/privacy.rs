//! V3-18/2.3 · 隐私白名单按编码器写入能力校验。
//!
//! 格式不支持写回拍摄参数而用户要求保留时，接纳必须明确拒绝（不静默丢弃勾选字段）。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_privacy
//! ```

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::export_privacy::{PhotoTag, PrivacySpec};
use lumicraft_service::{EditorService, OutputFormat, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v318-privacy-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = DynamicImage::new_rgb8(w, h);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn service(dir: &Path) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&dir.join("workspace")).unwrap();
    s.open_group(&[dir.to_path_buf()]).unwrap();
    s
}

fn request(s: &EditorService, out: &Path, format: OutputFormat) -> BatchExportRequest {
    let ws = s.workspace_snapshot().unwrap();
    let manifest = s
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: s.activation_id(),
            scope: ExportScope::All,
            intent: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        })
        .unwrap();
    let variant = s.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: s.activation_id(),
        base_revision: s.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    }
}

#[test]
fn unsupported_formats_reject_kept_shooting_params() {
    for format in [
        OutputFormat::Tiff,
        OutputFormat::Heic,
        OutputFormat::Webp,
        OutputFormat::Avif,
    ] {
        let dir = temp_dir(format.as_str());
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();
        let s = service(&dir);
        let mut req = request(&s, &out, format);
        req.privacy = Some(PrivacySpec {
            keep: vec![PhotoTag::Iso],
        });
        assert_eq!(
            s.export_begin(&req).unwrap_err(),
            ServiceError::Fault("export.privacy.unsupported"),
            "{format:?} 不支持写回拍摄参数时应拒绝"
        );
    }
}

#[test]
fn jpeg_png_keep_allows_privacy_whitelist() {
    for format in [OutputFormat::Png, OutputFormat::Jpeg] {
        let dir = temp_dir(format.as_str());
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();
        let s = service(&dir);
        let mut req = request(&s, &out, format);
        req.privacy = Some(PrivacySpec {
            keep: vec![PhotoTag::Iso],
        });
        assert!(s.export_begin(&req).is_ok(), "{format:?} 支持写回，应接纳");
    }
}
