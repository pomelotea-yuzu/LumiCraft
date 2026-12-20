//! V3-18 · 新格式在可继续队列中的冻结与续跑。
//!
//! 批量导出 TIFF/AVIF 后停止并重开，验证队列持久的格式串正确、续跑按原格式出片，
//! 成片容器签名与首次格式一致（审阅 R4：续跑按同一冻结规格）。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_queue_formats
//! ```

#![allow(
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants,
    reason = "测试夹具按可读的断言式风格展开"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v318-queue-{tag}-{}-{}",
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

fn is_tiff(path: &Path) -> bool {
    let b = std::fs::read(path).unwrap();
    b.len() > 2 && (&b[0..2] == b"II" || &b[0..2] == b"MM")
}

fn is_isobmff(path: &Path) -> bool {
    let b = std::fs::read(path).unwrap();
    b.len() > 8 && &b[4..8] == b"ftyp"
}

#[test]
fn tiff_queue_persists_format_and_recontinues() {
    let dir = temp_dir("tiff");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();
    std::fs::write(dir.join("b.png"), png(24, 32)).unwrap();

    let s = service(&dir);
    let batch = match s
        .export_begin(&request(&s, &out, OutputFormat::Tiff))
        .unwrap()
    {
        BatchStart::Accepted(b) => b,
        _ => panic!("首批应被接纳"),
    };
    s.export_stop(batch.id);
    let _ = s.export_drive(batch.id).unwrap();

    let queues = s.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].format, "tiff", "TIFF 格式串必须持久化");

    s.close_archive().unwrap();
    drop(s);
    let reopened = service(&dir);
    let qid = reopened.export_unfinished().unwrap()[0].batch_id.clone();
    let new_id = reopened.export_continue(&qid).unwrap();
    let done = reopened.export_drive(new_id).unwrap();
    assert!(done.done);
    let tiffs: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("tiff"))
        .collect();
    assert_eq!(tiffs.len(), 2, "续跑应产出两张 TIFF");
    assert!(tiffs.iter().all(|p| is_tiff(p)), "每张都应是真 TIFF 容器");
}

#[test]
fn avif_queue_recontinues_with_isobmff_output() {
    let dir = temp_dir("avif");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();

    let s = service(&dir);
    let batch = match s
        .export_begin(&request(&s, &out, OutputFormat::Avif))
        .unwrap()
    {
        BatchStart::Accepted(b) => b,
        _ => panic!("首批应被接纳"),
    };
    s.export_stop(batch.id);
    let _ = s.export_drive(batch.id).unwrap();
    let queues = s.export_unfinished().unwrap();
    assert_eq!(queues[0].format, "avif");

    s.close_archive().unwrap();
    drop(s);
    let reopened = service(&dir);
    let qid = reopened.export_unfinished().unwrap()[0].batch_id.clone();
    let new_id = reopened.export_continue(&qid).unwrap();
    let done = reopened.export_drive(new_id).unwrap();
    assert!(done.done);
    let avifs: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("avif"))
        .collect();
    assert_eq!(avifs.len(), 1);
    assert!(is_isobmff(&avifs[0]), "续跑成片应是 ISO BMFF 容器");
}
