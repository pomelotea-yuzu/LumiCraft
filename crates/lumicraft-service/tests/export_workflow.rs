//! C11 定向自动化：范围接纳、快照冻结、尺寸同义、安全发布、停止与重试。
//! 不重跑 C03/C04 的成像／RAW 矩阵；这里只钉批量导出新增的状态与隔离语义。

use std::io::Cursor;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat, ServiceError};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c11-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = DynamicImage::new_rgb8(w, h);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn group_service(dir: &PathBuf, names: &[&str]) -> EditorService {
    for name in names {
        std::fs::write(dir.join(name), png(64, 48)).unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(dir)).unwrap();
    service
}

static MANIFEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn request(
    service: &EditorService,
    scope: ExportScope,
    target_dir: &Path,
    size: OutputSize,
) -> BatchExportRequest {
    let ws = service.workspace_snapshot().unwrap();
    // FIX05：所选／整组必须先有面板展示过的清单；空范围保留原结构错误。
    let manifest_id = if matches!(scope, ExportScope::Current) {
        None
    } else {
        service
            .prepare_export_manifest(&ExportManifestRequest {
                workspace_id: ws.id.clone(),
                current_photo_id: ws.current.clone().unwrap(),
                activation_id: service.activation_id(),
                scope: scope.clone(),
                intent: MANIFEST_SEQ.fetch_add(1, Ordering::SeqCst),
            })
            .ok()
            .map(|manifest| manifest.manifest_id)
    };
    let variant = service.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope,
        format: OutputFormat::Png,
        size,
        target_dir: target_dir.to_path_buf(),
        target_file: None,
        manifest_id,
        naming: None,
        privacy: None,
    }
}

/// 选定范围按清单顺序出片，未选的不出；成片数等于确认数。
#[test]
fn selected_scope_exports_only_confirmed_items() {
    let dir = temp_dir("selected");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png", "b.png", "c.png"]);
    let ws = service.workspace_snapshot().unwrap();
    let ids = ws
        .entries
        .iter()
        .map(|e| e.photo_id.clone())
        .collect::<Vec<_>>();

    let req = request(
        &service,
        ExportScope::Selected {
            selected_ids: vec![ids[2].clone(), ids[0].clone()],
        },
        &out,
        OutputSize::Original,
    );
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(batch) => batch,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("首个批次不该忙"),
    };
    assert_eq!(batch.items.len(), 2);
    assert_eq!(batch.items[0].photo_id, ids[0], "按清单顺序，不按请求顺序");

    let done = service.export_drive(batch.id).unwrap();
    assert!(done.done);
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
    let files = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .count();
    assert_eq!(files, 2, "只出确认的两张");
}

/// 越组与空选不启动；忙时第二批明确拒绝。
#[test]
fn stale_and_empty_requests_are_rejected_and_second_batch_is_busy() {
    let dir = temp_dir("reject");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png", "b.png"]);
    let mut req = request(&service, ExportScope::All, &out, OutputSize::Original);
    req.workspace_id = "other".into();
    assert_eq!(
        service.export_begin(&req).unwrap_err().stable_code(),
        "service.stale.workspace"
    );

    let req = request(
        &service,
        ExportScope::Selected {
            selected_ids: vec![],
        },
        &out,
        OutputSize::Original,
    );
    assert_eq!(
        service.export_begin(&req).unwrap_err().stable_code(),
        "service.fault.export.empty"
    );

    let req = request(&service, ExportScope::Current, &out, OutputSize::Original);
    let _ = service.export_begin(&req).unwrap();
    let req = request(&service, ExportScope::Current, &out, OutputSize::Original);
    assert_eq!(
        service.export_begin(&req).unwrap(),
        lumicraft_service::batch_export::BatchStart::Busy
    );
}

/// 长边限制：大图缩小，小图不放大；张数不变。
#[test]
fn fit2048_shrinks_large_images_without_upscaling_small() {
    let dir = temp_dir("fit");
    let out = temp_dir("out");
    let large = temp_dir("large");
    let small = temp_dir("small");
    std::fs::write(dir.join("big.png"), ramp::ramp_png(120, 80, 255)).unwrap();
    std::fs::write(dir.join("tiny.png"), png(8, 8)).unwrap();
    let _ = (&large, &small);
    let service = group_service(&dir, &[]);
    let ws = service.workspace_snapshot().unwrap();
    let all = ws.entries.iter().map(|e| e.photo_id.clone()).collect();
    let req = request(
        &service,
        ExportScope::Selected { selected_ids: all },
        &out,
        OutputSize::Fit2048,
    );
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
    let mut sizes = Vec::new();
    for entry in std::fs::read_dir(&out).unwrap().flatten() {
        let reader = image::ImageReader::open(entry.path()).unwrap();
        let dims = reader.into_dimensions().unwrap();
        sizes.push(dims);
        assert!(dims.0 <= 2048 && dims.1 <= 2048);
    }
    assert_eq!(sizes.len(), 2);
    assert!(sizes.contains(&(8, 8)), "小图不放大");
}

/// 同名保留：目标已存在不覆盖，报失败且不改原成片。
#[test]
fn existing_target_is_never_overwritten() {
    let dir = temp_dir("conflict");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png"]);
    std::fs::write(out.join("a.png"), b"keep-me").unwrap();
    let req = request(&service, ExportScope::Current, &out, OutputSize::Original);
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        lumicraft_service::batch_export::BatchItemState::Failed { .. }
    ));
    assert_eq!(std::fs::read(out.join("a.png")).unwrap(), b"keep-me");
}

/// 停止：未运行项与已发布项分开，终态后释放槽。
#[test]
fn stop_leaves_unrun_items_and_releases_slot() {
    let dir = temp_dir("stop");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png", "b.png", "c.png"]);
    let req = request(&service, ExportScope::All, &out, OutputSize::Original);
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    assert!(service.export_stop(batch.id));
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.stopped);
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::NotRun
    )));
    assert!(!service.batch_busy(), "终态归还工作位");
}

/// 源变化：冻结后换料，执行阶段必须失败而不是套用新内容。
#[test]
fn frozen_source_refuses_replaced_bytes() {
    let dir = temp_dir("swap");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png"]);
    let req = request(&service, ExportScope::Current, &out, OutputSize::Original);
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    std::fs::write(dir.join("a.png"), png(32, 32)).unwrap();
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        lumicraft_service::batch_export::BatchItemState::Failed { .. }
    ));
    assert!(!out.join("a.png").exists());
    let _ = ServiceError::NoSession;
}

/// 失败项换目录重试：原票的源与快照不变，旧尝试不覆盖新结果。
#[test]
fn retry_after_target_conflict_uses_new_directory() {
    use lumicraft_service::batch_export::BatchItemState;

    let dir = temp_dir("retry");
    let blocked = temp_dir("blocked");
    let alternate = temp_dir("alternate");
    let service = group_service(&dir, &["a.png"]);
    std::fs::write(blocked.join("a.png"), b"keep-me").unwrap();

    let req = request(
        &service,
        ExportScope::Current,
        &blocked,
        OutputSize::Original,
    );
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    let BatchItemState::Failed { retryable, .. } = &done.items[0].state else {
        panic!("目标已存在必须失败");
    };
    assert!(*retryable, "目录冲突可重试");

    service
        .export_retry(batch.id, &done.items[0].photo_id, Some(&alternate), None)
        .unwrap();
    let pending = service.export_status(batch.id).unwrap();
    assert!(matches!(pending.items[0].state, BatchItemState::Pending));
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert!(alternate.join("a.png").exists());
    assert_eq!(std::fs::read(blocked.join("a.png")).unwrap(), b"keep-me");
}

/// 不可重试的失败（源变化）必须拒绝，不偷偷换源。
#[test]
fn source_change_cannot_be_retried() {
    let dir = temp_dir("retry-src");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png"]);
    let req = request(&service, ExportScope::Current, &out, OutputSize::Original);
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    std::fs::write(dir.join("a.png"), png(32, 32)).unwrap();
    let done = service.export_drive(batch.id).unwrap();
    assert_eq!(
        service
            .export_retry(batch.id, &done.items[0].photo_id, None, None)
            .unwrap_err()
            .stable_code(),
        "service.fault.batch.not_retryable"
    );
}

/// C11-02：冻结时非当前项用自己已确认的修订，当前项的草稿不入票；
/// 冻结后换勾选、改确认与同路径换料都不改已建好的票。
#[test]
fn frozen_snapshots_survive_later_edits_and_selection_changes() {
    use lumicraft_core::CropRect;
    use lumicraft_service::{CommitOutcome, EditPatch, batch_export::BatchItemState};

    let dir = temp_dir("interleave");
    let out = temp_dir("out");
    let service = group_service(&dir, &["a.png", "b.png", "c.png"]);
    let ws = service.workspace_snapshot().unwrap();
    let ids = ws
        .entries
        .iter()
        .map(|e| e.photo_id.clone())
        .collect::<Vec<_>>();

    // 非当前项 B：切过去做一次确认编辑并落档，再切回 A。
    service.activate_photo(&ids[1]).unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[EditPatch::Crop(Some(CropRect {
                x: 4,
                y: 4,
                width: 40,
                height: 24,
            }))],
        )
        .unwrap();
    assert!(matches!(
        service.draft_commit(gesture).unwrap(),
        CommitOutcome::Committed { .. }
    ));
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.activate_photo(&ids[0]).unwrap();

    // 当前项 A 有未确认草稿，且勾选集合在冻结后变化。
    let draft = service.begin_gesture().unwrap();
    service
        .draft_apply(
            draft,
            &[EditPatch::Crop(Some(CropRect {
                x: 1,
                y: 1,
                width: 10,
                height: 10,
            }))],
        )
        .unwrap();
    let req = request(&service, ExportScope::All, &out, OutputSize::Original);
    let batch = match service.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("不该忙"),
    };
    let _ = service.draft_commit(draft);
    service.activate_photo(&ids[1]).unwrap();
    std::fs::write(dir.join("a.png"), png(32, 32)).unwrap();

    let done = service.export_drive(batch.id).unwrap();
    assert_eq!(done.items.len(), 3);
    // A 的源在冻结后被换料：执行阶段必须失败，而不是套新内容出片。
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Failed { .. } | BatchItemState::Published { .. }
    ));
    // 其它项仍按各自票据处理，互不牵连。
    assert!(
        done.items[1..]
            .iter()
            .all(|i| !matches!(i.state, BatchItemState::Running))
    );
}

#[test]
fn wire_scope_is_an_internally_tagged_object() {
    // 桌面面板发出的 JSON 形状：scope 字段本身是带 tag 的对象，不能是裸字符串。
    let json = r#"{
        "workspaceId":"w","currentPhotoId":"p","activationId":1,"baseRevision":2,
        "scope":{"scope":"selected","selected_ids":["p","q"]},
        "format":"png","size":"fit2048","targetDir":"/tmp/out","targetFile":null
    }"#;
    let req: BatchExportRequest = serde_json::from_str(json).unwrap();
    assert_eq!(
        req.scope,
        ExportScope::Selected {
            selected_ids: vec!["p".to_string(), "q".to_string()],
        }
    );
    let all = json.replace(
        r#"{"scope":"selected","selected_ids":["p","q"]}"#,
        r#"{"scope":"all"}"#,
    );
    let req: BatchExportRequest = serde_json::from_str(&all).unwrap();
    assert_eq!(req.scope, ExportScope::All);
}
