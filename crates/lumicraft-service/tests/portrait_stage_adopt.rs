//! V4-17/4 · 人像临时范围、显式采用、手工建人与多附件事务回滚。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, CoverageMap, CoverageRect, GradientEnd};
use lumicraft_service::EditorService;
use lumicraft_service::batch_export::OutputSize;
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::skin::{RawSkin, SkinProvider};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-stage-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(24, 16, |x, y| {
        image::Rgba([40 + x as u8 * 6, 60 + y as u8 * 8, 90, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

#[derive(Debug)]
struct OnePerson;

impl PersonProvider for OnePerson {
    fn version(&self) -> String {
        "synthetic-person-v417".to_string()
    }

    fn segment(
        &self,
        proxy: &ProxyImage,
        _max_candidates: u32,
    ) -> Result<Vec<RawCandidate>, lumicraft_service::ServiceError> {
        let width = (proxy.width / 2).max(1);
        let height = (proxy.height / 2).max(1);
        Ok(vec![RawCandidate {
            instance: 1,
            width,
            height,
            rect: CoverageRect {
                x0: proxy.width / 4,
                y0: proxy.height / 4,
                x1: proxy.width / 4 + width,
                y1: proxy.height / 4 + height,
            },
            samples: vec![0.85; (width as usize) * (height as usize)],
            fraction: 0.25,
        }])
    }
}

#[derive(Debug)]
struct FullSkin;

impl SkinProvider for FullSkin {
    fn version(&self) -> String {
        "synthetic-skin-v417".to_string()
    }

    fn analyze(
        &self,
        proxy: &ProxyImage,
        _person: &CoverageMap,
    ) -> Result<RawSkin, lumicraft_service::ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(RawSkin {
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![0.8; count],
            exclusion: vec![0; count],
            fraction: 0.8,
        })
    }
}

fn fixture_service(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(OnePerson))
        .unwrap();
    service
        .set_skin_provider_for_test(Arc::new(FullSkin))
        .unwrap();
    (service, source)
}

fn stroke(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn table_count(service: &EditorService, table: &str) -> i64 {
    let archive = service.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(
        !service.has_unsaved_edits(),
        "采用前基线修订应完成保存，避免与后台保存竞态"
    );
}

fn stage_person_skin_protection(
    service: &EditorService,
    request_id: &str,
) -> (u64, u64, String, String) {
    let detection = service.request_person_candidates().unwrap();
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let person = service
        .stage_portrait_person_candidate(
            request_id,
            activation,
            revision,
            "",
            "person-1",
            Some(&detection.key),
        )
        .unwrap();
    assert_eq!(person.objects.len(), 1);
    assert_eq!(person.objects[0].role, "person");
    let skin_detect = service
        .request_skin_candidates_for(&person.person_object_id)
        .unwrap();
    assert!(
        !skin_detect.key.is_empty(),
        "暂存的本人边界应能用于皮肤候选"
    );
    let staged = service
        .stage_portrait_skin_candidate(
            request_id,
            activation,
            revision,
            "",
            &person.person_object_id,
            Some(&skin_detect.key),
        )
        .unwrap();
    assert_eq!(staged.objects.len(), 2);
    let staged = service
        .stage_portrait_painted(
            request_id,
            activation,
            revision,
            "",
            &person.person_object_id,
            "protection",
            &[stroke(4.0, 4.0, 2.0)],
        )
        .unwrap();
    assert_eq!(staged.objects.len(), 3);
    (activation, revision, person.person_object_id, detection.key)
}

#[test]
fn staged_preview_and_adopt_are_neutral_and_write_all_attachments_once() {
    let root = dir("multi");
    let (service, source) = fixture_service(&root);
    let before_preview = service
        .export_preview_for_size(OutputSize::Original)
        .unwrap();
    let (activation, revision, staged_person_id, _) =
        stage_person_skin_protection(&service, "req-multi");

    // 暂存只进内存：不写对象、不改文档、不改修订，预览像素不变（无提亮）。
    assert_eq!(table_count(&service, "range_object"), 0);
    assert_eq!(table_count(&service, "edit_step"), 0);
    assert!(service.document().unwrap().portrait.is_none());
    assert_eq!(service.revision().unwrap(), revision);
    let during_preview = service
        .export_preview_for_size(OutputSize::Original)
        .unwrap();
    assert_eq!(
        before_preview.rgba, during_preview.rgba,
        "范围预览不得提亮或改动照片"
    );
    let overlay = service
        .portrait_stage_overlay("req-multi", activation, "gray")
        .unwrap();
    assert!(overlay.width > 0 && overlay.height > 0);
    let _ = staged_person_id;

    let undo_before = service.undo_depth();
    let adopted = service
        .adopt_portrait_stage("req-multi", activation, revision)
        .unwrap();
    assert!(adopted.created_entry);
    assert_eq!(adopted.revision, revision + 1);
    assert_eq!(adopted.object_ids.len(), 3);
    assert!(adopted.object_ids[0].starts_with("auto-person-"));
    assert!(adopted.object_ids[1].starts_with("portrait-skin-"));
    assert!(adopted.object_ids[2].starts_with("portrait-protect-"));
    assert_eq!(table_count(&service, "range_object"), 3);
    assert!(table_count(&service, "edit_step") >= 1);
    assert_eq!(service.undo_depth(), undo_before + 1, "采用只记一步历史");

    // 采用后仍是中性条目：无参数变化、无局部曝光，不产生提亮。
    let doc = service.document().unwrap();
    let entry = doc
        .portrait
        .as_ref()
        .unwrap()
        .find(&adopted.entry_id)
        .unwrap();
    assert_eq!(entry.person_object_id, adopted.person_object_id);
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(adopted.object_ids[1].as_str())
    );
    assert_eq!(
        entry.protection_object_id.as_deref(),
        Some(adopted.object_ids[2].as_str())
    );
    assert!(entry.texture.is_neutral() && entry.tone.is_neutral() && entry.light.is_neutral());
    assert!(doc.local_regions.is_empty(), "采用范围不建立局部曝光区");
    let after_preview = service
        .export_preview_for_size(OutputSize::Original)
        .unwrap();
    assert_eq!(
        before_preview.rgba, after_preview.rgba,
        "采用中性范围不得提亮"
    );

    // 回执丢失按原请求查回同一结算；重复调用不写第二次历史。
    assert_eq!(
        service.query_portrait_adopt("req-multi", Some(activation)),
        Some(adopted.clone())
    );
    assert_eq!(
        service
            .adopt_portrait_stage("req-multi", activation, revision)
            .unwrap(),
        adopted
    );
    assert_eq!(service.revision().unwrap(), adopted.revision);
    assert_eq!(table_count(&service, "range_object"), 3);

    // 重开：条目、对象与历史仍在；撤销移除条目但对象仍可读；重做恢复。
    settle_saves(&service);
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(std::slice::from_ref(&source)).unwrap();
    let reopened_doc = reopened.document().unwrap();
    let persisted = reopened_doc
        .portrait
        .as_ref()
        .unwrap()
        .find(&adopted.entry_id)
        .unwrap();
    assert_eq!(persisted.person_object_id, adopted.person_object_id);
    assert_eq!(
        persisted.skin_object_id.as_deref(),
        Some(adopted.object_ids[1].as_str())
    );
    let archive = reopened.archive().unwrap();
    for id in &adopted.object_ids {
        assert!(
            archive.load_range_object(id).unwrap().is_some(),
            "重开后对象 {id} 仍可读取"
        );
    }
    drop(archive);
    reopened.undo().unwrap();
    assert!(
        reopened.document().unwrap().portrait.is_none(),
        "撤销恢复到采用前原修订文档"
    );
    assert_eq!(
        table_count(&reopened, "range_object"),
        3,
        "撤销不改写不可变范围对象"
    );
    reopened.redo().unwrap();
    assert!(
        reopened
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .is_some_and(|segment| segment.find(&adopted.entry_id).is_some()),
        "重做恢复采用后的条目"
    );
    reopened.close_archive().unwrap();
}

#[test]
fn second_object_failure_rolls_back_whole_adopt_and_allows_retry() {
    let root = dir("rollback-obj");
    let (service, _) = fixture_service(&root);
    let (activation, revision, _, _) = stage_person_skin_protection(&service, "req-obj");
    let before_doc = service.document().unwrap();
    let before_undo = service.undo_depth();

    let archive = service.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fault_block_second BEFORE INSERT ON range_object
         WHEN NEW.object_id LIKE 'portrait-skin-%'
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    let error = service
        .adopt_portrait_stage("req-obj", activation, revision)
        .unwrap_err();
    assert!(
        error.stable_code().contains("archive"),
        "失败必须来自存档事务: {error}"
    );
    conn.execute_batch("DROP TRIGGER fault_block_second")
        .unwrap();
    drop(conn);

    // 整批回滚：第一个对象也不留、文档/修订/历史不变，暂存候选保留可重试。
    assert_eq!(table_count(&service, "range_object"), 0);
    assert_eq!(table_count(&service, "edit_step"), 0);
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), revision);
    assert_eq!(service.undo_depth(), before_undo);

    let adopted = service
        .adopt_portrait_stage("req-obj", activation, revision)
        .unwrap();
    assert_eq!(adopted.revision, revision + 1);
    assert_eq!(table_count(&service, "range_object"), 3);
    assert!(service.undo_depth() > before_undo);
}

#[test]
fn history_write_failure_rolls_back_objects_and_revision() {
    let root = dir("rollback-history");
    let (service, _) = fixture_service(&root);
    let (activation, revision, _, _) = stage_person_skin_protection(&service, "req-history");
    let before_doc = service.document().unwrap();

    let archive = service.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fault_block_history BEFORE INSERT ON edit_step
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    let error = service
        .adopt_portrait_stage("req-history", activation, revision)
        .unwrap_err();
    assert!(
        error.stable_code().contains("archive"),
        "历史写失败必须来自存档事务: {error}"
    );
    conn.execute_batch("DROP TRIGGER fault_block_history")
        .unwrap();
    drop(conn);

    assert_eq!(
        table_count(&service, "range_object"),
        0,
        "对象随历史失败整批回滚"
    );
    assert_eq!(table_count(&service, "edit_step"), 0);
    assert_eq!(service.document().unwrap(), before_doc);
    assert_eq!(service.revision().unwrap(), revision);

    let adopted = service
        .adopt_portrait_stage("req-history", activation, revision)
        .unwrap();
    assert_eq!(adopted.revision, revision + 1);
    assert_eq!(table_count(&service, "range_object"), 3);
    assert!(table_count(&service, "edit_step") >= 1);
}

#[test]
fn manual_person_and_first_part_save_in_one_step() {
    let root = dir("manual");
    let (service, source) = fixture_service(&root);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();

    let person = service
        .stage_portrait_painted(
            "req-manual",
            activation,
            revision,
            "",
            "",
            "person",
            &[stroke(8.0, 8.0, 5.0)],
        )
        .unwrap();
    assert!(person.person_object_id.starts_with("stage-person-"));
    let staged = service
        .stage_portrait_painted(
            "req-manual",
            activation,
            revision,
            "",
            &person.person_object_id,
            "hair",
            &[stroke(8.0, 4.0, 3.0)],
        )
        .unwrap();
    assert_eq!(staged.objects.len(), 2);

    let adopted = service
        .adopt_portrait_stage("req-manual", activation, revision)
        .unwrap();
    assert!(adopted.created_entry);
    assert_eq!(adopted.part, "hair");
    assert!(adopted.person_object_id.starts_with("auto-person-"));
    assert_eq!(adopted.object_ids.len(), 2);
    assert!(adopted.object_ids[1].starts_with("portrait-part-"));
    let doc = service.document().unwrap();
    let entry = doc
        .portrait
        .as_ref()
        .unwrap()
        .find(&adopted.entry_id)
        .unwrap();
    assert_eq!(entry.person_object_id, adopted.person_object_id);
    assert!(entry.skin_object_id.is_none());
    let hair = entry.features.as_ref().unwrap().hair.hair.as_ref().unwrap();
    assert_eq!(
        hair.range_object_id.as_deref(),
        Some(adopted.object_ids[1].as_str())
    );
    assert!(hair.enabled && hair.params.is_neutral());
    assert_eq!(table_count(&service, "range_object"), 2);
    assert!(table_count(&service, "edit_step") >= 1);

    // 重开保留手工人物与首部位；撤销移除条目，重做恢复。
    settle_saves(&service);
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(std::slice::from_ref(&source)).unwrap();
    let persisted = reopened.document().unwrap();
    let entry = persisted
        .portrait
        .as_ref()
        .unwrap()
        .find(&adopted.entry_id)
        .unwrap();
    assert_eq!(entry.person_object_id, adopted.person_object_id);
    reopened.undo().unwrap();
    assert!(reopened.document().unwrap().portrait.is_none());
    reopened.redo().unwrap();
    assert!(
        reopened
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .is_some_and(|segment| segment.find(&adopted.entry_id).is_some())
    );
    reopened.close_archive().unwrap();
}

#[test]
fn same_person_coverage_reuses_existing_entry_instead_of_duplicating() {
    let root = dir("reuse");
    let (service, _) = fixture_service(&root);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let person_strokes = [stroke(8.0, 8.0, 5.0)];

    service
        .stage_portrait_painted(
            "req-first",
            activation,
            revision,
            "",
            "",
            "person",
            &person_strokes,
        )
        .unwrap();
    service
        .stage_portrait_painted(
            "req-first",
            activation,
            revision,
            "",
            "",
            "skin",
            &[stroke(8.0, 8.0, 3.0)],
        )
        .unwrap();
    let first = service
        .adopt_portrait_stage("req-first", activation, revision)
        .unwrap();
    assert!(first.created_entry);

    // 再识别到同一覆盖：复用已有条目，只补写新对象，不重复建人。
    service
        .stage_portrait_painted(
            "req-second",
            activation,
            first.revision,
            "",
            "",
            "person",
            &person_strokes,
        )
        .unwrap();
    service
        .stage_portrait_painted(
            "req-second",
            activation,
            first.revision,
            "",
            "",
            "protection",
            &[stroke(4.0, 4.0, 2.0)],
        )
        .unwrap();
    let second = service
        .adopt_portrait_stage("req-second", activation, first.revision)
        .unwrap();
    assert!(!second.created_entry, "同覆盖应复用原条目");
    assert_eq!(second.entry_id, first.entry_id);
    assert_eq!(second.person_object_id, first.person_object_id);
    assert_eq!(second.object_ids.len(), 1, "本人边界不重复写入");
    let doc = service.document().unwrap();
    let segment = doc.portrait.as_ref().unwrap();
    assert_eq!(segment.entries.len(), 1);
    assert_eq!(
        segment
            .find(&first.entry_id)
            .unwrap()
            .protection_object_id
            .as_deref(),
        Some(second.object_ids[0].as_str())
    );
    assert_eq!(table_count(&service, "range_object"), 3);
}

#[test]
fn stale_out_of_order_and_cancelled_stages_are_rejected() {
    let root = dir("order");
    let (service, _) = fixture_service(&root);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();

    // 同一目标先后暂存 A、B：新候选 B 作废旧候选 A。
    for (request, x) in [("req-a", 5.0_f32), ("req-b", 11.0_f32)] {
        service
            .stage_portrait_painted(
                request,
                activation,
                revision,
                "",
                "",
                "person",
                &[stroke(x, 8.0, 4.0)],
            )
            .unwrap();
        service
            .stage_portrait_painted(
                request,
                activation,
                revision,
                "",
                "",
                "skin",
                &[stroke(x, 8.0, 3.0)],
            )
            .unwrap();
    }
    let stale = service
        .adopt_portrait_stage("req-a", activation, revision)
        .unwrap_err();
    assert!(
        matches!(stale, lumicraft_service::ServiceError::Stale(code) if code.contains("portrait.stage")),
        "迟到候选不得采用: {stale}"
    );
    assert_eq!(table_count(&service, "range_object"), 0);

    // 取消后不可采用，也不产生历史。
    service
        .stage_portrait_painted(
            "req-c",
            activation,
            revision,
            "",
            "",
            "person",
            &[stroke(7.0, 7.0, 3.0)],
        )
        .unwrap();
    assert!(
        service
            .cancel_portrait_stage(Some("req-c"), Some(activation))
            .unwrap()
    );
    let cancelled = service
        .adopt_portrait_stage("req-c", activation, revision)
        .unwrap_err();
    assert!(
        matches!(cancelled, lumicraft_service::ServiceError::Stale(_)),
        "取消后的候选必须拒绝: {cancelled}"
    );

    let adopted = service
        .adopt_portrait_stage("req-b", activation, revision)
        .unwrap();
    assert_eq!(adopted.revision, revision + 1);
    assert_eq!(table_count(&service, "range_object"), 2);

    // 基线修订已推进：旧修订的暂存/采用按 stale 拒绝。
    let old = service
        .stage_portrait_painted(
            "req-old",
            activation,
            revision,
            "",
            "",
            "person",
            &[stroke(4.0, 4.0, 2.0)],
        )
        .unwrap_err();
    assert!(
        matches!(old, lumicraft_service::ServiceError::Stale(_)),
        "旧基线修订不得暂存: {old}"
    );
}

#[test]
fn receipt_loss_then_version_switch_keeps_original_revision_and_objects() {
    let root = dir("switch");
    let source_a = root.join("a.png");
    let source_b = root.join("b.png");
    fs::write(&source_a, fixture_png()).unwrap();
    fs::write(&source_b, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source_a)).unwrap();
    let activation_a = service.activation_id();
    let revision_a = service.revision().unwrap();

    service
        .stage_portrait_painted(
            "req-lost",
            activation_a,
            revision_a,
            "",
            "",
            "person",
            &[stroke(8.0, 8.0, 4.0)],
        )
        .unwrap();
    service
        .stage_portrait_painted(
            "req-lost",
            activation_a,
            revision_a,
            "",
            "",
            "skin",
            &[stroke(8.0, 8.0, 3.0)],
        )
        .unwrap();
    let adopted = service
        .adopt_portrait_stage("req-lost", activation_a, revision_a)
        .unwrap();
    // 回执丢失：同一激活按原请求查回同一结算。
    assert_eq!(
        service.query_portrait_adopt("req-lost", Some(activation_a)),
        Some(adopted.clone())
    );

    // 切版本：旧请求在新激活下查不到；原版本落定的修订与对象保持完整。
    service.open_group(std::slice::from_ref(&source_b)).unwrap();
    let activation_b = service.activation_id();
    assert_ne!(activation_a, activation_b);
    assert!(
        service
            .query_portrait_adopt("req-lost", Some(activation_a))
            .is_none()
    );
    assert!(service.document().unwrap().portrait.is_none());

    settle_saves(&service);
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened
        .open_group(std::slice::from_ref(&source_a))
        .unwrap();
    assert_eq!(reopened.revision().unwrap(), adopted.revision);
    let doc = reopened.document().unwrap();
    let entry = doc
        .portrait
        .as_ref()
        .unwrap()
        .find(&adopted.entry_id)
        .unwrap();
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(adopted.object_ids[1].as_str())
    );
    let archive = reopened.archive().unwrap();
    for id in &adopted.object_ids {
        assert!(archive.load_range_object(id).unwrap().is_some());
    }
    drop(archive);
    reopened.undo().unwrap();
    assert!(reopened.document().unwrap().portrait.is_none());
    assert_eq!(table_count(&reopened, "range_object"), 2);
    reopened.close_archive().unwrap();
}
