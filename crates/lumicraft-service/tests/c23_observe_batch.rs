//! C23 D3 · 逐项绝对时钟观测的批导接线核对：同一批的 claim/published 按
//! batch/item/attempt/frozen revision 配对，绝对时刻单调不倒退，详情无路径。

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c23-observe-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png() -> Vec<u8> {
    let img = DynamicImage::new_rgb8(32, 24);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn service(dir: &PathBuf) -> EditorService {
    for name in ["a.png", "b.png"] {
        std::fs::write(dir.join(name), png()).unwrap();
    }
    let service = EditorService::with_observe(true);
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(dir)).unwrap();
    service
}

#[test]
fn batch_claim_and_publish_pair_by_identity_with_monotonic_absolute_time() {
    let dir = temp_dir("group");
    let out = temp_dir("out");
    let service = service(&dir);
    let ws = service.workspace_snapshot().unwrap();
    let ids = ws
        .entries
        .iter()
        .map(|e| e.photo_id.clone())
        .collect::<Vec<_>>();

    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::All,
            intent: 1,
        })
        .unwrap();
    let req = BatchExportRequest {
        workspace_id: manifest.workspace_id.clone(),
        current_photo_id: manifest.current_photo_id.clone(),
        activation_id: manifest.activation_id,
        base_revision: manifest.base_revision,
        variant_id: manifest.variant_id.clone(),
        base_revision_token: manifest.revision_token.clone(),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("首个批次不该忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.done);

    let events = service.observe_log().events();
    let claims = events
        .iter()
        .filter(|e| e.event == "export.claim")
        .collect::<Vec<_>>();
    let published = events
        .iter()
        .filter(|e| e.event == "export.published")
        .collect::<Vec<_>>();
    assert_eq!(claims.len(), 2, "两项各领取一次");
    assert_eq!(published.len(), 2, "两项各发布一次");

    for photo in &ids {
        let claim = claims.iter().find(|e| e.photo == *photo).unwrap();
        let publish = published.iter().find(|e| e.photo == *photo).unwrap();
        assert_eq!(claim.batch_id, batch.id);
        assert_eq!(claim.batch_id, publish.batch_id);
        assert_eq!(claim.attempt, publish.attempt, "同项同尝试配对");
        assert_eq!(claim.revision, publish.revision, "同冻结修订配对");
        assert!(
            publish.t_us >= claim.t_us,
            "发布时刻不早于领取（同一绝对单调钟）"
        );
    }
    // 事件详情不含路径分隔符。
    for event in &events {
        assert!(!event.photo.contains('/'));
        assert!(!event.photo.contains('\\'));
    }
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&out).ok();
}
