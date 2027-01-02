//! V3-25/3.1 · 生成对象持久化：备份恢复、干净目录恢复、旧库/旧备份升级、
//! 版本副本与失败采用保留旧修订。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::collections::VecDeque;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeDraftView, GenerativeOperation, GenerativeReply,
    GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, SaveState, ServiceError, VariantRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-persist-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn encode_png(image: &RgbaImage) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn mask_png_base64(width: u32, height: u32, rect: (u32, u32, u32, u32)) -> String {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let inside = x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3;
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    base64::engine::general_purpose::STANDARD.encode(encode_png(&image))
}

#[derive(Debug, Default)]
struct CandidateQueue {
    candidates: Mutex<VecDeque<Vec<u8>>>,
}

impl CandidateQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn push(&self, png: Vec<u8>) {
        self.candidates.lock().unwrap().push_back(png);
    }
}

impl GenerativeTransport for CandidateQueue {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        let Some(png) = self.candidates.lock().unwrap().pop_front() else {
            return GenerativeSubmitOutcome::Rejected {
                code: "candidate_queue_empty".to_string(),
            };
        };
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: png,
            request_id: "req-persist".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(
    tag: &str,
) -> (
    EditorService,
    PathBuf,
    PathBuf,
    PathBuf,
    Arc<CandidateQueue>,
) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let photo = RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([60, (x * 3) as u8, (y * 3) as u8, 255])
    });
    std::fs::write(&src, encode_png(&photo)).unwrap();
    let workspace = root.join("data").join("workspace");
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    let transport = CandidateQueue::new();
    service.set_generative_transport(transport.clone());
    service.attach_archive(&workspace).unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, workspace, src, transport)
}

fn wait_candidate(service: &EditorService, draft_id: u64) -> GenerativeDraftView {
    for _ in 0..400 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("候选未到达");
}

fn patch_input() -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation: GenerativeOperation::Erase,
        description: "remove mark".to_string(),
        mask_png_base64: Some(mask_png_base64(64, 64, (12, 16, 20, 20))),
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: Some(4),
        expand: None,
        inner_seam: None,
        subject_node_id: None,
        mask_object_id: None,
    }
}

fn adopt_red_patch(
    service: &EditorService,
    transport: &CandidateQueue,
) -> lumicraft_service::GenerativeAdoptView {
    let view = service.generative_draft_prepare(patch_input()).unwrap();
    transport.push(encode_png(&RgbaImage::from_pixel(
        1024,
        1024,
        image::Rgba([255, 0, 0, 255]),
    )));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(service, view.draft_id);
    service
        .generative_adopt_patch_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap()
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        rgba[index],
        rgba[index + 1],
        rgba[index + 2],
        rgba[index + 3],
    ]
}

fn variant_req(service: &EditorService, name: &str) -> VariantRequest {
    let group = service.workspace_snapshot().unwrap();
    VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: None,
        name: Some(name.to_string()),
        abandon: false,
        target_variant_id: None,
    }
}

#[test]
fn backup_restore_and_clean_directory_recover_generative_object_and_versions() {
    let (service, root, workspace, src, transport) = setup("backup");
    let adopted = adopt_red_patch(&service, &transport);
    let adopted_preview = service.export_preview(true).unwrap();
    let baseline_check = pixel(&adopted_preview.rgba, 64, 22, 26);
    assert!(baseline_check[0] > 200 && baseline_check[1] < 80);
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));

    // 版本副本与保存点引用同一不可变生成对象；切回原版本仍可预览。
    let original_variant = service.variant_info().map(|v| v.variant_id);
    service.save_point_create("生成项").unwrap();
    let copy = service
        .variant_save_as(variant_req(&service, "生成副本"))
        .unwrap();
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        adopted_preview.rgba
    );
    if let Some(original) = original_variant
        && original != copy.variant.variant_id
    {
        let mut req = variant_req(&service, "");
        req.target_variant_id = Some(original);
        service.variant_switch(req).unwrap();
        assert_eq!(
            service.export_preview(true).unwrap().rgba,
            adopted_preview.rgba
        );
    }
    assert!(service.variant_list().unwrap().len() >= 2);
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));

    let dest = root.join("generative.lcbackup");
    let summary = service.backup_create(&dest).unwrap();
    assert_eq!(
        summary.db_version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION as u32
    );
    assert_eq!(summary.digest.len(), 64);
    service.close_archive().unwrap();
    drop(service);

    // 分叉现库：删掉生成对象与分块，确认恢复来源是备份而不是残留。
    let db = workspace.join(lumicraft_service::archive::DB_FILE_NAME);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("DELETE FROM generative_chunk", []).unwrap();
        conn.execute("DELETE FROM generative_object", []).unwrap();
    }

    // 恢复到全新的干净数据目录。
    let restored_ws = root.join("clean-data").join("workspace");
    let fresh = EditorService::new();
    let candidate = fresh.backup_precheck(&dest, &restored_ws).unwrap();
    assert!(candidate.variant_count >= 2);
    fresh
        .backup_restore(&candidate.ticket, &candidate.digest, &restored_ws)
        .unwrap();
    drop(fresh);

    let boot = EditorService::new();
    assert!(boot.resolve_restore_on_boot(&restored_ws).unwrap());
    boot.attach_archive(&restored_ws).unwrap();
    boot.open_group(std::slice::from_ref(&src)).unwrap();
    let segment = boot.document().unwrap().generative.unwrap();
    assert_eq!(segment.patches.len(), 1);
    assert_eq!(segment.patches[0].object_id, adopted.object_id);
    let stored = boot
        .archive()
        .unwrap()
        .load_generative_object(&adopted.object_id)
        .unwrap()
        .expect("恢复后应带回生成对象");
    assert_eq!(stored.meta.content_id, adopted.content_id);
    assert_eq!(
        boot.export_preview(true).unwrap().rgba,
        adopted_preview.rgba
    );
    boot.close_archive().unwrap();
}

#[test]
fn old_v14_database_and_backup_upgrade_to_v15_with_generative_tables() {
    let (service, root, workspace, src, _transport) = setup("upgrade");
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    service.close_archive().unwrap();
    drop(service);
    let app_root = workspace.parent().unwrap().to_path_buf();
    let db = workspace.join(lumicraft_service::archive::DB_FILE_NAME);
    // 退回 v14：移除 v15 新增的生成式表并写回旧版本号。
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "DROP TABLE generative_chunk; DROP TABLE generative_object; DROP TABLE generative_config;
             PRAGMA user_version = 14;",
        )
        .unwrap();
    }
    assert_eq!(
        lumicraft_service::backup::upgrade::needs_upgrade(&db).unwrap(),
        Some(14)
    );

    // 旧库按原结构保留升级前整库包；私有副本迁移后通过目标结构与内容校验。
    let pre = lumicraft_service::backup::upgrade::preserve_pre_upgrade(&db, &app_root, 14).unwrap();
    let opened = lumicraft_service::backup::format::open_into_staging(
        &pre,
        &root.join("verify"),
        "old.sqlite3",
    )
    .unwrap();
    assert_eq!(opened.header.db_version, 14);
    let _ = std::fs::remove_file(opened.staged_snapshot);
    let candidate =
        lumicraft_service::backup::upgrade::prepare_candidate(&pre, &root.join("upgrade-work"), 14)
            .unwrap();
    assert_eq!(candidate.from_version, 14);
    assert_eq!(
        candidate.to_version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION
    );
    {
        let conn = rusqlite::Connection::open(&candidate.staged_snapshot).unwrap();
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION);
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
                  AND name IN ('generative_config','generative_object','generative_chunk')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 3);
        let migration_tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
                  AND name IN ('restore_identity','queue_migration_batch','queue_migration_row','queue_migration_import')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(migration_tables, 4, "升级到 v16 应建立迁移状态表");
    }

    // 旧备份也能经正式预检/恢复升级到当前结构并冷读回。
    let restored_ws = root.join("old-restore").join("workspace");
    let fresh = EditorService::new();
    let cand = fresh.backup_precheck(&pre, &restored_ws).unwrap();
    fresh
        .backup_restore(&cand.ticket, &cand.digest, &restored_ws)
        .unwrap();
    drop(fresh);
    let boot = EditorService::new();
    assert!(boot.resolve_restore_on_boot(&restored_ws).unwrap());
    boot.attach_archive(&restored_ws).unwrap();
    boot.open_group(std::slice::from_ref(&src)).unwrap();
    let preview = boot.export_preview(true).unwrap();
    assert_eq!((preview.width, preview.height), (64, 64));
    boot.generative_set_enabled(true).unwrap();
    assert!(
        boot.archive()
            .unwrap()
            .generative_config("openai")
            .unwrap()
            .unwrap()
            .enabled
    );
    boot.close_archive().unwrap();

    // 原库经 boot 升级到 v15，升级前副本独立保留。
    let upgrader = EditorService::new();
    assert!(upgrader.upgrade_on_boot(&app_root, &workspace).unwrap());
    upgrader.attach_archive(&workspace).unwrap();
    upgrader.open_group(std::slice::from_ref(&src)).unwrap();
    assert_eq!((upgrader.export_preview(true).unwrap().width, 64), (64, 64));
    upgrader.generative_set_enabled(true).unwrap();
    let pre_dir = app_root.join("pre-upgrade");
    assert!(
        std::fs::read_dir(pre_dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry
                .path()
                .extension()
                .is_some_and(|ext| ext == "lcbackup"))
    );
    upgrader.close_archive().unwrap();
}

#[test]
fn failed_adoption_keeps_previous_revision_and_draft_then_new_adoption_is_one_step() {
    let (service, root, _workspace, _src, transport) = setup("failure");
    let baseline = service.export_preview(true).unwrap();
    let revision_before = service.revision().unwrap();
    let view = service.generative_draft_prepare(patch_input()).unwrap();
    transport.push(b"not-a-png".to_vec());
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(&service, view.draft_id);
    let error = service
        .generative_adopt_patch_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.candidate_decode");
    assert_eq!(
        service.revision().unwrap(),
        revision_before,
        "失败采用不多记一步"
    );
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    assert_eq!(
        service
            .generative_draft_view(view.draft_id)
            .unwrap()
            .status
            .phase,
        "candidate",
        "对齐失败保留草稿以便放弃或重试"
    );
    service.generative_draft_discard(view.draft_id).unwrap();
    assert_eq!(service.revision().unwrap(), revision_before);

    let adopted = adopt_red_patch(&service, &transport);
    assert_eq!(adopted.revision, revision_before + 1);
    let adopted_preview = service.export_preview(true).unwrap();
    assert!(pixel(&adopted_preview.rgba, 64, 22, 26)[0] > 200);
    service.undo().unwrap();
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);

    // 生成对象写入参数非法时拒绝且不留下半成品对象行。
    let archive = service.archive().unwrap();
    let before = archive
        .load_generative_object(&adopted.object_id)
        .unwrap()
        .unwrap();
    let error = archive
        .put_generative_object("patch", 2, 2, &[0.0; 3], "p", "m", "", "")
        .unwrap_err();
    assert!(error.to_string().contains("generative_object_samples"));
    assert_eq!(
        archive
            .load_generative_object(&adopted.object_id)
            .unwrap()
            .unwrap(),
        before
    );
    assert!(
        archive
            .load_generative_object("gen-missing")
            .unwrap()
            .is_none()
    );
    drop(archive);
    service.close_archive().unwrap();
    let _ = root;
}
