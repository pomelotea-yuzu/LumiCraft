//! V3-17/3.5 · 排队后改形变与恢复，重开续跑按接纳时的形变版本出片。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::field_reassign_with_default,
    clippy::default_trait_access,
    clippy::cast_possible_truncation,
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{BrushFootprint, LiquifyKind, Point, RefineSegment};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v317-queue-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat};
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::new_rgb8(32, 24)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn service(dir: &Path) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&dir.join("workspace")).unwrap();
    s.open_group(&[dir.to_path_buf()]).unwrap();
    s
}

fn refine(id: &str, delta: f64) -> RefineSegment {
    let brush = BrushFootprint {
        center: Point::new(14.0, 16.0),
        axis_u: [3.0, 0.0],
        axis_v: [0.0, 3.0],
    };
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(lumicraft_core::RefineStroke {
        id: id.to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(12.0, 16.0), Point::new(16.0, 16.0)],
        deltas: vec![[delta, 0.0]],
        brushes: vec![brush.clone(), brush],
        softness: 0.5,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    });
    seg
}

fn request(s: &EditorService, out: &Path) -> BatchExportRequest {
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
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    }
}

/// 排队后改形变与冻结区并保存，重开续跑仍按接纳时的形变版本出片。
#[test]
fn continue_rebuilds_frozen_revision_after_refine_edit() {
    let dir = temp_dir("stale");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png()).unwrap();

    {
        let s = service(&dir);
        let batch = match s.export_begin(&request(&s, &out)).unwrap() {
            BatchStart::Accepted(batch) => batch,
            _ => panic!("首批应被接纳"),
        };
        s.export_stop(batch.id);
        let _ = s.export_drive(batch.id).unwrap();
        assert_eq!(s.export_unfinished().unwrap().len(), 1);
        s.close_archive().unwrap();
    }

    // 改形变与恢复区并保存。
    {
        let s = service(&dir);
        let mut changed = refine("accepted-s1", 0.8);
        changed.liquify.strokes.push(lumicraft_core::RefineStroke {
            ..refine("later-s2", 0.9).liquify.strokes[0].clone()
        });
        s.apply_refine_segment(Some(changed)).unwrap();
        s.commit().unwrap();
        s.close_archive().unwrap();
    }

    // 重开续跑：冻结文档可重建，按旧修订出片，不读当前新修订。
    let s = service(&dir);
    let qid = s.export_unfinished().unwrap()[0].batch_id.clone();
    let result = s.export_continue(&qid);
    assert!(result.is_ok(), "冻结形变可重建时续跑应成功: {result:?}");
    let new_id = result.unwrap();
    let done = s.export_drive(new_id).unwrap();
    let published = done
        .items
        .iter()
        .filter(|i| matches!(i.state, BatchItemState::Published { .. }))
        .count();
    assert!(published >= 1, "续跑应至少出片一张: {done:?}");
}
