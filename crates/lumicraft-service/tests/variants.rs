//! C26 定向自动化：旧库升级、同图方案隔离、确认清单出票与并排会话。
//! 只覆盖 C26-01～04 的新语义；旧成像、导出和调度矩阵沿用既有证据。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{EditDocument, ParamValue, SourceKind};
use lumicraft_service::archive::{Archive, Lookup, SourceBinding};
use lumicraft_service::batch_export::ExportVariantChoice;
use lumicraft_service::sync::SyncTargetChoice;
use lumicraft_service::{EditorService, ParamKey, ServiceError, VariantRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c26-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let raw = RgbaImage::from_fn(24, 24, |_, _| image::Rgba([r, g, b, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn group(dir: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&[dir.to_path_buf()]).unwrap();
    service
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn req(service: &EditorService, variant: Option<String>) -> VariantRequest {
    let group = service.workspace_snapshot().unwrap();
    VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: variant,
        name: None,
        abandon: false,
        target_variant_id: None,
    }
}

fn set(service: &EditorService, key: &str, value: f32) -> u64 {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
    service.revision().unwrap()
}

fn value(service: &EditorService, key: &str) -> f32 {
    let spec = lumicraft_core::spec_for_str(key).unwrap();
    service.document().unwrap().global.f32(&spec.key)
}

#[test]
fn c26_01_v2_archive_upgrades_with_a_readable_backup_and_keeps_default_variant() {
    let dir = temp_dir("upgrade");
    let ws = dir.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    let db = ws.join("lumicraft.edits.sqlite3");
    let doc = EditDocument::baseline().to_json().unwrap();
    let versions = serde_json::to_string(&lumicraft_core::ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    })
    .unwrap();
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE photo_edit (
                 photo_id INTEGER PRIMARY KEY,
                 source_path BLOB NOT NULL,
                 source_sha256 TEXT NOT NULL,
                 revision INTEGER NOT NULL,
                 document_schema INTEGER NOT NULL,
                 image_versions TEXT NOT NULL,
                 document TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE UNIQUE INDEX photo_edit_source
                 ON photo_edit (source_path, source_sha256);
             CREATE TABLE preset (
                 preset_id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL UNIQUE,
                 patch_format INTEGER NOT NULL,
                 patch TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_edit (source_path, source_sha256, revision, document_schema,
                                     image_versions, document, updated_at)
             VALUES (?1, ?2, 3, ?3, ?4, ?5, 0)",
            rusqlite::params![
                b"/tmp/c26-original.png".as_slice(),
                "a".repeat(64),
                lumicraft_core::DOCUMENT_SCHEMA_VERSION,
                versions,
                doc,
            ],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    let archive = Archive::open(&ws).unwrap();
    let binding = SourceBinding::new(PathBuf::from("/tmp/c26-original.png"), "a".repeat(64));
    let variants = archive.list_variants(&binding).unwrap();
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0].revision, 3);
    assert!(variants[0].current);
    assert_ne!(variants[0].revision_token, "");
    let backups = std::fs::read_dir(ws.join("archive-backups"))
        .unwrap()
        .count();
    assert_eq!(backups, 1);
    drop(archive);
    // 二次打开不重复迁移也不重复备份。
    let archive = Archive::open(&ws).unwrap();
    let variants = archive.list_variants(&binding).unwrap();
    assert_eq!(variants.len(), 1);
    assert_eq!(
        std::fs::read_dir(ws.join("archive-backups"))
            .unwrap()
            .count(),
        1
    );
    // 同位置换内容不得继承旧方案。
    let changed = SourceBinding::new(PathBuf::from("/tmp/c26-original.png"), "b".repeat(64));
    assert!(matches!(
        archive
            .lookup(&changed, SourceKind::Ordinary, (24, 24))
            .unwrap(),
        Lookup::SourceChanged { .. }
    ));
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "exercise the same group through save, switch, and strict export"
)]
fn c26_02_variants_are_independent_and_late_commands_are_refused() {
    let dir = temp_dir("variants");
    std::fs::write(dir.join("a.png"), png(10, 20, 30)).unwrap();
    std::fs::write(dir.join("next.png"), png(50, 20, 30)).unwrap();
    let service = group(&dir);
    let workspace = service.workspace_snapshot().unwrap().wire();
    assert_eq!(workspace["entries"].as_array().unwrap().len(), 2);
    let activation = service.activation_id();
    let base = set(&service, "exposure.ev", 0.4);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let current = service.variant_info().unwrap();

    let mut save_as = req(&service, Some(current.variant_id.clone()));
    save_as.name = Some("B 方案".into());
    let created = service.variant_save_as(save_as).unwrap();
    assert_eq!(service.workspace_snapshot().unwrap().wire(), workspace);
    assert_ne!(created.variant.variant_id, current.variant_id);
    assert_eq!(
        service.variant_info().unwrap().variant_id,
        created.variant.variant_id
    );
    assert_ne!(activation, created.activation_id);
    assert_eq!(service.variant_list().unwrap().len(), 2);
    set(&service, "exposure.ev", -0.3);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let b_revision = service.revision().unwrap();

    let mut duplicate = req(&service, Some(created.variant.variant_id.clone()));
    duplicate.name = Some("B 方案".into());
    assert!(service.variant_save_as(duplicate).is_err());
    assert_eq!(service.variant_list().unwrap().len(), 2);

    let a_id = current.variant_id;
    let mut switch = req(&service, Some(created.variant.variant_id.clone()));
    switch.target_variant_id = Some(a_id.clone());
    let switched = service.variant_switch(switch).unwrap();
    assert_eq!(service.workspace_snapshot().unwrap().wire(), workspace);
    assert_eq!(service.variant_info().unwrap().variant_id, a_id);
    assert_eq!(value(&service, "exposure.ev"), 0.4);
    assert_eq!(service.revision().unwrap(), base);
    // 切回 A 后，会话里的方案身份必须仍是这一行，不能只剩存档当前指针可查；
    // 否则 UI 看似在 A，导出请求却会被内部空身份判成过期。
    let export_out = dir.join("export-after-switch");
    std::fs::create_dir_all(&export_out).unwrap();
    let manifest = service
        .prepare_export_manifest(&lumicraft_service::export_manifest::ExportManifestRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            current_photo_id: service.workspace_snapshot().unwrap().current.unwrap(),
            activation_id: service.activation_id(),
            scope: lumicraft_service::batch_export::ExportScope::All,
            intent: 1,
        })
        .unwrap();
    assert_eq!(manifest.rows.len(), 2);
    let export = lumicraft_service::batch_export::BatchExportRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        current_photo_id: service.workspace_snapshot().unwrap().current.unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: Some(a_id.clone()),
        base_revision_token: Some(switched.variant.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::<ExportVariantChoice>::new(),
        scope: lumicraft_service::batch_export::ExportScope::All,
        format: lumicraft_service::OutputFormat::Png,
        size: lumicraft_service::batch_export::OutputSize::Original,
        target_dir: export_out,
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let lumicraft_service::batch_export::BatchStart::Accepted(batch) =
        service.export_begin(&export).unwrap()
    else {
        panic!("same group must remain available for export");
    };
    assert_eq!(batch.items.len(), 2);
    // 发令前 A→B→A 之后，A 的旧代次撤销不得落到 B。
    assert!(matches!(
        service.undo_variant(activation, &a_id),
        Err(ServiceError::Stale(_))
    ));
    assert_eq!(service.revision().unwrap(), base);

    let mut back = req(&service, Some(a_id));
    back.target_variant_id = Some(created.variant.variant_id.clone());
    service.variant_switch(back).unwrap();
    assert_eq!(service.revision().unwrap(), b_revision);
    assert_eq!(value(&service, "exposure.ev"), -0.3);
    assert!(
        service
            .undo_variant(switched.activation_id, &created.variant.variant_id)
            .is_err()
    );
}

#[test]
fn c26_03_sync_and_export_use_displayed_variant_identities() {
    let dir = temp_dir("manifest");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    set(&service, "tone.contrast", 0.4);
    let source_variant = service.variant_info().unwrap();

    let mut request = lumicraft_service::SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        source_photo_id: a.clone(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![b.clone()],
        keys: vec!["tone.contrast".into()],
        source_variant_id: Some(source_variant.variant_id.clone()),
        source_confirmation: None,
        target_variants: Vec::new(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        lut: lumicraft_service::LutPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    };
    // 展示后目标修订推进：仍按原预期条件写入，冲突不覆盖。
    request.target_variants.push(SyncTargetChoice {
        photo_id: b.clone(),
        variant_id: None,
        expected_revision: Some(7),
        expectation: None,
        binding_sha256: None,
    });
    let job = service.sync_begin(request.clone()).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::Skipped { .. }
    ));

    // 批导只认可展示过的当前方案；过期修订身份直接拒绝。
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut export = lumicraft_service::batch_export::BatchExportRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        current_photo_id: a.clone(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: Some(source_variant.variant_id.clone()),
        base_revision_token: Some("stale-token".into()),
        current_confirmation: None,
        target_variants: Vec::<ExportVariantChoice>::new(),
        scope: lumicraft_service::batch_export::ExportScope::Current,
        format: lumicraft_service::OutputFormat::Png,
        size: lumicraft_service::batch_export::OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    assert_eq!(
        service.export_begin(&export).unwrap_err().stable_code(),
        "service.stale.variant"
    );
    export.base_revision_token = Some(source_variant.revision_token.clone());
    assert!(matches!(
        service.export_begin(&export).unwrap(),
        lumicraft_service::batch_export::BatchStart::Accepted(_)
    ));
}

#[test]
fn c26_04_compare_keeps_both_sides_independent_and_never_switches() {
    let dir = temp_dir("compare");
    std::fs::write(dir.join("a.png"), png(240, 20, 30)).unwrap();
    let service = group(&dir);
    let activation = service.activation_id();
    set(&service, "exposure.ev", 0.5);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let current = service.variant_info().unwrap();
    let mut save_as = req(&service, Some(current.variant_id.clone()));
    save_as.name = Some("另一个方案".into());
    let created = service.variant_save_as(save_as).unwrap();
    set(&service, "exposure.ev", -0.5);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    let open = service
        .compare_open(&current.variant_id, &created.variant.variant_id)
        .unwrap();
    assert_eq!(open.activation_id, service.activation_id());
    assert_eq!(open.left.variant_id, current.variant_id);
    assert_eq!(open.right.variant_id, created.variant.variant_id);
    // 「用这侧续修」按界面左右取方案；侧别映射不能倒置。
    assert_eq!(
        service.compare_variant_id(open.session_id, 0),
        Some(current.variant_id.clone())
    );
    assert_eq!(
        service.compare_variant_id(open.session_id, 1),
        Some(created.variant.variant_id.clone())
    );
    assert_eq!(
        service.variant_info().unwrap().variant_id,
        created.variant.variant_id
    );
    let target = lumicraft_service::RenderTarget::Fit {
        width: 64,
        height: 64,
    };
    let left = service
        .compare_frame(open.session_id, 0, 1, target)
        .unwrap();
    let right = service
        .compare_frame(open.session_id, 1, 1, target)
        .unwrap();
    assert!(!left.is_empty() && !right.is_empty());
    // 旧意图不覆盖本侧新帧，也不影响另一侧继续更新。
    assert!(matches!(
        service.compare_frame(open.session_id, 0, 1, target),
        Err(ServiceError::Stale(_))
    ));
    assert!(service.compare_frame(open.session_id, 1, 2, target).is_ok());
    assert!(service.compare_frame(open.session_id, 0, 2, target).is_ok());
    service.compare_close(open.session_id);
    assert!(!service.compare_active(open.session_id));
    assert_eq!(service.activation_id(), activation + 1);
    assert_eq!(service.revision().unwrap(), 2);
    let _ = ParamKey::new(lumicraft_core::Domain::Exposure, "ev");
}

#[test]
fn v303_self_compare_opens_original_and_before_and_rejects_missing_before() {
    let dir = temp_dir("self-compare");
    std::fs::write(dir.join("a.png"), png(240, 20, 30)).unwrap();
    let service = group(&dir);

    // 无上一步时选「本次修改前」必须拒绝，不用原图冒充。
    let no_before = service.compare_open_self("before");
    assert!(
        no_before.is_err(),
        "no history step must not fall back to original"
    );

    // 设一次曝光并确认，形成「上一步」。
    set(&service, "exposure.ev", 0.6);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    // 原图对照：左原图、右当前，同会话两帧。
    let opened = service.compare_open_self("original").unwrap();
    assert_eq!(opened.left.name, "原图");
    assert_eq!(opened.right.name, "当前");
    assert!(service.compare_active(opened.session_id));
    assert_eq!(
        service.compare_variant_id(opened.session_id, 0),
        Some(opened.left.variant_id.clone())
    );
    assert_eq!(
        service.compare_variant_id(opened.session_id, 1),
        Some(opened.right.variant_id.clone())
    );
    service.compare_close(opened.session_id);

    // 修改前对照：有上一步时成功，左为「本次修改前」。
    let before = service.compare_open_self("before").unwrap();
    assert_eq!(before.left.name, "本次修改前");
    assert_eq!(before.right.name, "当前");
    service.compare_close(before.session_id);

    // 非法基准被拒。
    assert!(service.compare_open_self("bogus").is_err());
}

#[test]
fn v408_step_compare_opens_without_reentrant_state_lock() {
    let dir = temp_dir("self-compare-step");
    std::fs::write(dir.join("a.png"), png(240, 20, 30)).unwrap();
    let service = group(&dir);
    set(&service, "exposure.ev", 0.6);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let step_id = service.history_view().unwrap().current.unwrap().step_id;
    // 历史步骤解析内部会加 self.state 锁；锁内调用会永久死锁。
    let open = service
        .compare_open_self(&format!("step:{step_id}"))
        .unwrap();
    assert_eq!(open.left.name, "查看步骤");
    assert_eq!(open.right.name, "当前");
    assert!(service.compare_active(open.session_id));
    service.compare_close(open.session_id);
}

#[test]
fn v303_self_compare_original_and_current_render_different_pixels() {
    let dir = temp_dir("self-compare-pixels");
    std::fs::write(dir.join("a.png"), png(60, 50, 40)).unwrap();
    let service = group(&dir);
    // 当前做一次明显提亮
    set(&service, "exposure.ev", 1.2);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    let open = service.compare_open_self("original").unwrap();
    let target = lumicraft_service::RenderTarget::Fit {
        width: 48,
        height: 48,
    };
    let left_bytes = service
        .compare_frame(open.session_id, 0, 1, target)
        .unwrap();
    let right_bytes = service
        .compare_frame(open.session_id, 1, 1, target)
        .unwrap();
    let (_, left_rgba) = lumicraft_service::frame::decode_compare(&left_bytes).unwrap();
    let (_, right_rgba) = lumicraft_service::frame::decode_compare(&right_bytes).unwrap();
    assert_eq!(left_rgba.len(), right_rgba.len());
    let mean = |buf: &[u8]| -> f64 {
        let n = f64::from(u32::try_from(buf.len().max(1)).unwrap());
        buf.iter().map(|&v| f64::from(v)).sum::<f64>() / n
    };
    let lm = mean(left_rgba);
    let rm = mean(right_rgba);
    // 当前侧经曝光提亮，均值必须高于原图侧；两侧不是同一张帧。
    assert!(
        rm > lm + 8.0,
        "current must be visibly brighter: left={lm:.1} right={rm:.1}"
    );
    service.compare_close(open.session_id);
}
