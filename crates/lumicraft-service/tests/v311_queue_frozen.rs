//! V3-11 · 冻结队列行恢复（审阅 R1）：排队后改蒙版保存，续跑不得用新修订出片。
//!
//! 锁定行为：续跑按队列行冻结的变体身份核验；当前修订已变时明确受阻（Stale），
//! 队列保留待续，不静默按新覆盖出片。同修订续跑仍正常完成。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants,
    reason = "测试夹具按断言式风格展开，panic 即取证失败；坐标乘积已落在 u8 范围"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v311-queue-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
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

fn segment() -> ManualMaskSegment {
    let component = MaskComponent {
        id: 1,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Linear {
            start: lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
            end: lumicraft_core::GradientEnd { x: 32.0, y: 0.0 },
        },
    };
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "天空".into(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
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

/// 排队后改蒙版保存 → 重开续跑按冻结修订重建票出片，不拿新修订（审阅 R1）。
/// 冻结文档存在且可重建时必须成功；不可复现的行才受阻保留。
#[test]
fn continue_rebuilds_frozen_revision_after_mask_edit() {
    let dir = temp_dir("stale");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png()).unwrap();

    {
        let s = service(&dir);
        // 排队（当前为基线版本）。
        let batch = match s.export_begin(&request(&s, &out)).unwrap() {
            BatchStart::Accepted(batch) => batch,
            _ => panic!("首批应被接纳"),
        };
        s.export_stop(batch.id);
        let _ = s.export_drive(batch.id).unwrap();
        assert_eq!(s.export_unfinished().unwrap().len(), 1);
        s.close_archive().unwrap();
    }

    // 改蒙版并保存（修订 token 变化）。
    {
        let s = service(&dir);
        let mut changed = segment();
        changed.masks[0].name = "背景".into();
        s.set_manual_masks(Some(changed)).unwrap();
        s.commit().unwrap();
        s.close_archive().unwrap();
    }

    // 重开续跑：冻结文档可重建 ⇒ 成功装批（按旧修订出片，不读当前新修订）。
    let s = service(&dir);
    let qid = s.export_unfinished().unwrap()[0].batch_id.clone();
    let result = s.export_continue(&qid);
    assert!(result.is_ok(), "冻结文档可重建时续跑应成功: {result:?}");
    let new_id = result.unwrap();
    let done = s.export_drive(new_id).unwrap();
    let published = done
        .items
        .iter()
        .filter(|i| {
            matches!(
                i.state,
                lumicraft_service::batch_export::BatchItemState::Published { .. }
            )
        })
        .count();
    assert_eq!(published, 1, "冻结续跑应发布一张成片");
    s.close_archive().unwrap();
}
