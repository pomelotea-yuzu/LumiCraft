//! FIX10 · 任务 15：同字节两张原片的完整备份去重搬运、恢复重绑与各自来源解析。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::cast_precision_loss,
    reason = "端到端恢复测试按场景顺序展开断言"
)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::spec_for_str;
use lumicraft_service::archive::{PhotoSetLayout, SharedFlag};
use lumicraft_service::batch_export::{BatchStart, ExportScope};
use lumicraft_service::curation_flow::{MarkRequest, MarkRequestItem};
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{
    EditorService, OpenSource, ParamValue, RowState, SaveState, SyncOutcome, SyncRequest,
    VariantRequest,
};

#[path = "support/fix10.rs"]
mod fix10;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix10-roundtrip-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn twin_bytes() -> Vec<u8> {
    let image = RgbaImage::from_fn(48, 32, |x, y| {
        let v = 110u8.wrapping_add(u8::try_from((x + y) / 8).unwrap_or(0));
        image::Rgba([v, v, v, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(bytes);
    let mut out = String::new();
    for byte in hash.finalize() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn file_sha(path: &Path) -> String {
    sha256_hex(&std::fs::read(path).unwrap())
}

fn photo_id_by_name(service: &EditorService, name: &str) -> String {
    let ws = service.workspace_snapshot().unwrap();
    ws.entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap()
        .photo_id
        .clone()
}

fn flush_ok(service: &EditorService) {
    let state = service.flush_saves(Duration::from_secs(15));
    assert!(
        matches!(state, SaveState::Saved { .. }),
        "保存未落定: {state:?}"
    );
}

fn exposure_of(service: &EditorService) -> Option<f32> {
    let spec = spec_for_str("exposure.ev").unwrap();
    service
        .document()
        .unwrap()
        .global
        .get(&spec.key)
        .and_then(ParamValue::as_f32)
}

fn contrast_of(service: &EditorService) -> Option<f32> {
    let spec = spec_for_str("tone.contrast").unwrap();
    service
        .document()
        .unwrap()
        .global
        .get(&spec.key)
        .and_then(ParamValue::as_f32)
}

fn set_value(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
}

fn mean_luma(path: &Path) -> f64 {
    let img = image::open(path).unwrap().to_rgba8();
    let sum: u64 = img
        .pixels()
        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
        .sum();
    sum as f64 / (f64::from(img.width()) * f64::from(img.height()) * 3.0)
}

fn rect_luma(img: &image::RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> f64 {
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let px = img.get_pixel(x, y).0;
            if px[3] > 0 {
                sum += u64::from(px[0]) + u64::from(px[1]) + u64::from(px[2]);
                count += 3;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        sum as f64 / count as f64
    }
}

fn restored_paths(db: &Path, sql: &str, param: Option<&str>) -> Vec<PathBuf> {
    let conn = rusqlite::Connection::open_with_flags(
        db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    let rows: Vec<Vec<u8>> = match param {
        Some(value) => stmt
            .query_map([value], |row| row.get::<_, Vec<u8>>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
        None => stmt
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
    };
    rows.into_iter()
        .map(|bytes| PathBuf::from(OsStr::from_bytes(&bytes)))
        .collect()
}

fn is_under(path: &Path, dir: &Path) -> bool {
    std::fs::canonicalize(dir).is_ok_and(|canonical| path.starts_with(canonical))
}

/// 同字节两张原片：包内像素只带一份；恢复后各得独立路径与身份，
/// 版本/编辑/标记/精选/项目成员/组图随各自路径保留，冻结原票仍各自出片。
#[test]
fn twins_backup_roundtrip_keeps_two_identities_entities_and_tickets() {
    let root = temp_dir("twins");
    let originals = root.join("originals");
    std::fs::create_dir_all(&originals).unwrap();
    let bytes = twin_bytes();
    let src_a = originals.join("twin-a.png");
    let src_b = originals.join("twin-b.png");
    std::fs::write(&src_a, &bytes).unwrap();
    std::fs::write(&src_b, &bytes).unwrap();
    let twin_sha = sha256_hex(&bytes);

    let data_a = root.join("data-a");
    let ws_a = data_a.join("workspace");
    std::fs::create_dir_all(&ws_a).unwrap();
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    service_a.attach_archive(&ws_a).unwrap();
    service_a
        .open_group_with_source(&[src_a.clone(), src_b.clone()], OpenSource::Files)
        .unwrap();
    let id_a = photo_id_by_name(&service_a, "twin-a.png");
    let id_b = photo_id_by_name(&service_a, "twin-b.png");

    // 两张同字节照片各有不同修法：A 提亮、B 压暗，B 另存第二个版本。
    service_a.activate_photo(&id_a).unwrap();
    set_value(&service_a, "exposure.ev", 1.5);
    flush_ok(&service_a);
    service_a.activate_photo(&id_b).unwrap();
    set_value(&service_a, "exposure.ev", -1.5);
    flush_ok(&service_a);
    let info_b = service_a.variant_info().unwrap();
    let ws = service_a.workspace_snapshot().unwrap();
    service_a
        .variant_save_as(VariantRequest {
            workspace_id: ws.id.clone(),
            photo_id: ws.current.clone().unwrap(),
            activation_id: service_a.activation_id(),
            variant_id: Some(info_b.variant_id.clone()),
            name: Some("B-第二版".to_string()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap();
    flush_ok(&service_a);

    // 标记与精选：A 精选、B 初选，绑定到各自路径。
    let ws = service_a.workspace_snapshot().unwrap();
    service_a
        .curation_apply_marks(&MarkRequest {
            scope: ws.id.clone(),
            binding_generation: ws.binding_generation,
            items: vec![
                MarkRequestItem::File {
                    photo_id: id_a.clone(),
                    expected_revision: 0,
                    flag: SharedFlag::Selected,
                },
                MarkRequestItem::File {
                    photo_id: id_b.clone(),
                    expected_revision: 0,
                    flag: SharedFlag::Picked,
                },
            ],
        })
        .unwrap();

    // 项目成员：把当前组保存为项目。
    let project = service_a.save_project("孪生项目").unwrap();

    // 组图：两名成员同摘要不同路径。
    let set = service_a
        .create_photo_set(
            "孪生组图",
            &PhotoSetLayout::default(),
            &[
                serde_json::json!({
                    "memberId": "m-a",
                    "path": std::fs::canonicalize(&src_a).unwrap(),
                    "displayName": "twin-a.png",
                    "sha256": twin_sha,
                }),
                serde_json::json!({
                    "memberId": "m-b",
                    "path": std::fs::canonicalize(&src_b).unwrap(),
                    "displayName": "twin-b.png",
                    "sha256": twin_sha,
                }),
            ],
        )
        .unwrap();
    let set_id = set["setId"].as_str().unwrap().to_string();

    // 原票：冻结两张照片的导出队列（未执行）。
    let out_a = root.join("out-a");
    std::fs::create_dir_all(&out_a).unwrap();
    let BatchStart::Accepted(batch) = service_a
        .export_begin(&fix10::batch_request(&service_a, &out_a, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service_a.export_stop(batch.id);
    let _ = service_a.export_drive(batch.id).unwrap();
    let queues = service_a.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].items.len(), 2, "两张同字节照片各有冻结行");
    let queue_id = queues[0].batch_id.clone();

    // 备份：携带原片；同字节两张只带一份包内像素载荷。
    let bundle_dir = root.join("backup.bundle");
    let published = service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let originals_payload: Vec<_> = published
        .manifest
        .payload
        .iter()
        .filter(|entry| entry.path.starts_with("payload/original-"))
        .collect();
    assert_eq!(
        originals_payload.len(),
        1,
        "同字节两张原片只复制一份包内像素: {:?}",
        published.manifest.payload
    );
    assert_eq!(originals_payload[0].sha256, twin_sha);
    assert!(
        published.manifest.missing.is_empty(),
        "源素材应全部核验: {:?}",
        published.manifest.missing
    );
    service_a.close_archive().unwrap();
    drop(service_a);

    // 目标机：全新数据根预检并确认恢复，旧原片目录与备份包在确认前离线。
    let data_b = root.join("data-b");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let ticket_id = summary.ticket.clone();
    let digest = summary.snapshot_digest.clone();
    std::fs::rename(&originals, root.join("originals-offline")).unwrap();
    std::fs::remove_dir_all(&bundle_dir).unwrap();

    let restored_dir = root.join("restored-originals");
    let outcome = service_b
        .bundle_confirm_at(&ticket_id, &digest, Some(&restored_dir))
        .unwrap();
    assert!(
        outcome.rebound_rows >= 8,
        "两张照片的来源/版本/标记/项目/组图均应重绑: {}",
        outcome.rebound_rows
    );
    assert!(
        outcome.published_files >= 2,
        "两张照片应各有独立恢复落点: {}",
        outcome.published_files
    );

    let restored_files: Vec<PathBuf> = std::fs::read_dir(&restored_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(restored_files.len(), 2, "恢复后保留两个独立照片路径");
    for path in &restored_files {
        assert_eq!(file_sha(path), twin_sha, "每个恢复落点都是同一原片字节");
    }

    // 重开恢复库：核对版本、编辑、标记、项目成员、组图都绑定到各自新路径。
    let service_c = EditorService::new();
    service_c.set_data_root(data_b.clone());
    service_c.attach_archive(&ws_b).unwrap();
    let db = ws_b.join("lumicraft.edits.sqlite3");

    let source_paths = restored_paths(
        &db,
        "SELECT DISTINCT source_path FROM photo_source WHERE source_sha256 = ?1",
        Some(&twin_sha),
    );
    assert_eq!(source_paths.len(), 2, "两张独立照片各有来源行");
    for path in &source_paths {
        assert!(is_under(path, &restored_dir));
    }

    let marked = restored_paths(
        &db,
        "SELECT path_bytes FROM photo_mark WHERE flag = 2",
        None,
    );
    assert_eq!(marked.len(), 1, "精选标记只属于 A");
    assert!(is_under(&marked[0], &restored_dir));
    let picked = restored_paths(
        &db,
        "SELECT path_bytes FROM photo_mark WHERE flag = 1",
        None,
    );
    assert_eq!(picked.len(), 1, "初始标记只属于 B");
    assert_ne!(marked[0], picked[0], "两条标记各回自己的照片路径");

    let members = restored_paths(
        &db,
        "SELECT path_bytes FROM project_member WHERE project_id = ?1",
        Some(&project.project_id),
    );
    assert_eq!(members.len(), 2, "项目成员保留两张独立照片");
    for path in &members {
        assert!(is_under(path, &restored_dir));
    }

    let set_members = restored_paths(
        &db,
        "SELECT path_bytes FROM photo_set_member WHERE set_id = ?1",
        Some(&set_id),
    );
    assert_eq!(set_members.len(), 2, "组图成员保留两张独立照片");
    for path in &set_members {
        assert!(is_under(path, &restored_dir));
    }

    // 冻结原票在恢复库续跑：V4-02 迁移确认后按恢复后的原片各自出片（旧目录已离线）。
    let migrated_out = root.join("out-migrated");
    std::fs::create_dir_all(&migrated_out).unwrap();
    let confirmed = service_c
        .bundle_migration_confirm("photo", &queue_id, &migrated_out)
        .expect("恢复后确认迁移目标应可续原票");
    assert!(
        confirmed.failed.is_empty(),
        "续跑失败: {:?}",
        confirmed.failed
    );
    let continued = confirmed.continued_batch.expect("应派工原票续跑");
    let done = service_c.export_drive(continued.parse().unwrap()).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "{done:?}"
    );
    let bright = mean_luma(&migrated_out.join("twin-a.png"));
    let dark = mean_luma(&migrated_out.join("twin-b.png"));
    assert!(
        bright > dark + 20.0,
        "同字节两张照片应各按自身冻结修法出片: bright={bright} dark={dark}"
    );

    // 打开恢复后的两张照片：修法与版本各自保留。
    for path in &source_paths {
        service_c
            .open_group_with_source(std::slice::from_ref(path), OpenSource::Files)
            .unwrap();
        let exposure = exposure_of(&service_c).unwrap();
        let variants = service_c.variant_list().unwrap().len();
        if (exposure - 1.5).abs() < 1e-4 {
            assert_eq!(variants, 1, "A 保留单一版本");
        } else {
            assert!(
                (exposure + 1.5).abs() < 1e-4,
                "修法必须仍是各自的: {exposure}"
            );
            assert_eq!(variants, 2, "B 保留另存的第二个版本");
        }
    }
    service_c.close_archive().unwrap();
    std::fs::remove_dir_all(&root).ok();
}

fn source_confirmation(service: &EditorService, source: &str) -> SyncSourceConfirmation {
    let variant = service.variant_info();
    let no_record = variant
        .as_ref()
        .is_none_or(|v| v.variant_id.is_empty() || v.revision_token.is_empty());
    SyncSourceConfirmation {
        saved_reference: false,
        source_photo_id: source.to_string(),
        binding_sha256: service.current_binding().unwrap().sha256,
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        no_record,
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        revision: Some(service.revision().unwrap()),
        revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
    }
}

/// 同字节两张原片：恢复后的排版框预检/实际求值与同步撤回仍各取各自来源与修订。
#[test]
fn restored_twins_layout_ticket_and_sync_undo_use_own_bindings() {
    let root = temp_dir("layout-undo");
    let originals = root.join("originals");
    std::fs::create_dir_all(&originals).unwrap();
    let bytes = twin_bytes();
    let src_a = originals.join("twin-a.png");
    let src_b = originals.join("twin-b.png");
    std::fs::write(&src_a, &bytes).unwrap();
    std::fs::write(&src_b, &bytes).unwrap();

    let data_a = root.join("data-a");
    let ws_a = data_a.join("workspace");
    std::fs::create_dir_all(&ws_a).unwrap();
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    service_a.attach_archive(&ws_a).unwrap();
    service_a
        .open_group_with_source(&[src_a.clone(), src_b.clone()], OpenSource::Files)
        .unwrap();
    let id_a = photo_id_by_name(&service_a, "twin-a.png");
    let id_b = photo_id_by_name(&service_a, "twin-b.png");

    service_a.activate_photo(&id_a).unwrap();
    set_value(&service_a, "exposure.ev", 1.5);
    flush_ok(&service_a);
    set_value(&service_a, "tone.contrast", 0.5);
    flush_ok(&service_a);
    service_a.activate_photo(&id_b).unwrap();
    set_value(&service_a, "exposure.ev", -1.5);
    flush_ok(&service_a);
    set_value(&service_a, "tone.contrast", 0.1);
    flush_ok(&service_a);

    // 排版作品：两个画框分别绑定同摘要的两张照片（各自版本与修订）。
    service_a.activate_photo(&id_a).unwrap();
    let created = service_a.layout_create_blank(320, 200, "孪生排版").unwrap();
    let binding_a = service_a.layout_freeze_current_source().unwrap();
    let (after_a, frame_a) = service_a
        .layout_add_frame(&created.asset_id, 1, binding_a.clone(), "帧A")
        .unwrap();
    service_a.activate_photo(&id_b).unwrap();
    let binding_b = service_a.layout_freeze_current_source().unwrap();
    let (after_b, frame_b) = service_a
        .layout_add_frame(&created.asset_id, after_a, binding_b.clone(), "帧B")
        .unwrap();
    assert_eq!(binding_a.content_id, binding_b.content_id, "同字节摘要");
    assert_ne!(
        binding_a.variant_id, binding_b.variant_id,
        "两张独立照片各有版本身份"
    );
    let mut document = service_a.layout_open(&created.asset_id).unwrap().document;
    for node in &mut document.root.children {
        if node.node_id == frame_a {
            node.transform.x = 10;
            node.transform.y = 10;
            node.transform.width = 140;
            node.transform.height = 180;
        } else if node.node_id == frame_b {
            node.transform.x = 170;
            node.transform.y = 10;
            node.transform.width = 140;
            node.transform.height = 180;
        }
    }
    service_a
        .layout_commit_step(&created.asset_id, after_b, "孪生排版", &document, "")
        .unwrap();

    // 同步 A -> B（替换 B 的第二个修订），生成真实同步撤回凭据。
    let pre = service_a
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: service_a.workspace_snapshot().unwrap().id,
            target_ids: vec![id_b.clone()],
        })
        .unwrap();
    let row = &pre.rows[0];
    let header = row.variants.iter().find(|v| v.current).unwrap();
    let target_sha = row.binding_sha256.clone().unwrap();
    let expectation = SyncTargetExpectation::Exact {
        variant_id: header.variant_id.clone(),
        revision: header.revision,
        revision_token: header.revision_token.clone(),
    };
    service_a.activate_photo(&id_a).unwrap();
    let ws = service_a.workspace_snapshot().unwrap();
    let mut req = SyncRequest {
        workspace_id: ws.id.clone(),
        source_photo_id: id_a.clone(),
        activation_id: service_a.activation_id(),
        edit_context: service_a.edit_context().unwrap(),
        base_revision: service_a.revision().unwrap(),
        target_ids: vec![id_b.clone()],
        keys: vec!["tone.contrast".into()],
        source_variant_id: service_a.variant_info().map(|v| v.variant_id),
        source_confirmation: Some(source_confirmation(&service_a, &id_a)),
        target_variants: vec![SyncTargetChoice {
            photo_id: id_b.clone(),
            variant_id: Some(header.variant_id.clone()),
            expected_revision: None,
            expectation: Some(expectation),
            binding_sha256: Some(target_sha),
        }],
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    };
    req.row_actions = req
        .target_variants
        .iter()
        .map(|variant| lumicraft_service::sync::SyncRowChoice {
            photo_id: variant.photo_id.clone(),
            variant_id: variant.variant_id.clone(),
            action: lumicraft_service::sync::SyncRowConflictAction::Replace,
        })
        .collect();
    let job = service_a.sync_begin(req).unwrap();
    let batch = service_a.sync_drive(job.id).unwrap();
    assert!(
        matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }),
        "{:?}",
        batch.items[0].outcome
    );
    flush_ok(&service_a);

    // 备份前冻结一份排版工作票，恢复后经迁移预检与实际求值仍按各自来源。
    let pre_out = root.join("out-prefrozen");
    std::fs::create_dir_all(&pre_out).unwrap();
    let pre_frozen = service_a
        .layout_export_freeze(&created.asset_id, &pre_out, 320, "png", "预冻排版")
        .unwrap();

    // 备份并恢复到新数据根；确认前旧目录离线。
    let bundle_dir = root.join("backup.bundle");
    service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    service_a.close_archive().unwrap();
    drop(service_a);

    let data_b = root.join("data-b");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let ticket_id = summary.ticket.clone();
    let digest = summary.snapshot_digest.clone();
    std::fs::rename(&originals, root.join("originals-offline")).unwrap();
    std::fs::remove_dir_all(&bundle_dir).unwrap();
    let restored_dir = root.join("restored-originals");
    service_b
        .bundle_confirm_at(&ticket_id, &digest, Some(&restored_dir))
        .unwrap();

    // 恢复库：排版预检与实际求值按各自画框的版本/修订取各自来源。
    let service_c = EditorService::new();
    service_c.set_data_root(data_b.clone());
    service_c.attach_archive(&ws_b).unwrap();
    let out_layout = root.join("out-layout");
    std::fs::create_dir_all(&out_layout).unwrap();
    let ticket = service_c
        .layout_export_freeze(&created.asset_id, &out_layout, 320, "png", "孪生排版")
        .expect("恢复后排版预检应能解析两张同摘要照片各自的来源");
    let done = service_c.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        done.rows[0].state,
        RowState::Published,
        "恢复后排版成片应发布: {:?}",
        done.rows[0]
    );
    let produced = out_layout.join(&done.rows[0].file_name);
    let image = image::open(&produced).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (320, 200));
    let bright = rect_luma(&image, 30, 40, 120, 160);
    let dark = rect_luma(&image, 190, 40, 280, 160);
    assert!(
        bright > dark + 30.0,
        "两个画框应各按各自修订出片: bright={bright} dark={dark}"
    );

    // 恢复后经迁移预检确认原冻结排版票：预检与实际求值同样按各画框来源解析。
    let migrated_layout_out = root.join("out-layout-migrated");
    std::fs::create_dir_all(&migrated_layout_out).unwrap();
    let status = service_c
        .bundle_migration_status()
        .unwrap()
        .expect("恢复后应有迁移暂停记录");
    assert!(
        status.batch("layout", &pre_frozen.batch_id).is_some(),
        "原冻结排版票应随恢复暂停待确认"
    );
    let confirmed = service_c
        .bundle_migration_confirm("layout", &pre_frozen.batch_id, &migrated_layout_out)
        .expect("恢复后排版票迁移预检应能解析两张同摘要照片各自的来源");
    assert!(
        confirmed.failed.is_empty(),
        "续跑失败: {:?}",
        confirmed.failed
    );
    assert_eq!(confirmed.continued.len(), 1, "原冻结排版票应已发布");
    let migrated_png = std::fs::read_dir(&migrated_layout_out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "png"))
        .expect("迁移目标应有排版成片");
    let migrated = image::open(&migrated_png).unwrap().to_rgba8();
    let bright = rect_luma(&migrated, 30, 40, 120, 160);
    let dark = rect_luma(&migrated, 190, 40, 280, 160);
    assert!(
        bright > dark + 30.0,
        "恢复后原票应各按各自来源出片: bright={bright} dark={dark}"
    );

    // 同步撤回：恢复库按版本身份找回 B 的恢复路径并回退前态。
    let undone = service_c
        .sync_undo_batch()
        .expect("恢复后同步撤回应按原片与版本身份可定位");
    assert_eq!(undone.entries.len(), 1);
    let restored_b = restored_paths(
        &ws_b.join("lumicraft.edits.sqlite3"),
        "SELECT DISTINCT source_path FROM photo_edit WHERE variant_id = ?1",
        Some(&binding_b.variant_id),
    );
    assert_eq!(restored_b.len(), 1, "B 版本只在恢复后的一个路径上");
    assert!(is_under(&restored_b[0], &restored_dir));
    let restored_a = restored_paths(
        &ws_b.join("lumicraft.edits.sqlite3"),
        "SELECT DISTINCT source_path FROM photo_edit WHERE variant_id = ?1",
        Some(&binding_a.variant_id),
    );
    assert_eq!(restored_a.len(), 1, "A 版本只在恢复后的一个路径上");
    assert_ne!(restored_a[0], restored_b[0]);

    service_c
        .open_group_with_source(std::slice::from_ref(&restored_b[0]), OpenSource::Files)
        .unwrap();
    assert_eq!(contrast_of(&service_c), Some(0.1), "B 应回退到同步前态");
    assert!(
        exposure_of(&service_c).is_some_and(|ev| (ev + 1.5).abs() < 1e-4),
        "B 自己的修法不变"
    );
    service_c
        .open_group_with_source(std::slice::from_ref(&restored_a[0]), OpenSource::Files)
        .unwrap();
    assert_eq!(contrast_of(&service_c), Some(0.5), "A 不受 B 撤回影响");
    assert!(
        exposure_of(&service_c).is_some_and(|ev| (ev - 1.5).abs() < 1e-4),
        "A 自己的修法不变"
    );
    service_c.close_archive().unwrap();
    std::fs::remove_dir_all(&root).ok();
}
