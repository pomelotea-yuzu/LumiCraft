//! FIX10 · 任务 6：历史按新增步骤增量持久化，只从可达位置读回；
//! 覆盖长会话写入量、孤立坏行、可达损坏行、旧档、保存点保留、GC 与撤销重做。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty,
    reason = "服务集成测试按场景顺序展开断言"
)]

use lumicraft_service::archive::HistoryLoad;
use lumicraft_service::{EditorService, ParamValue};
use rusqlite::Connection;

#[path = "support/fix10.rs"]
mod fix10;

use fix10::Fix10Root;

const LONG_SESSION_STEPS: u32 = 20;

fn apply_ev(service: &EditorService, value: f32) {
    service
        .set_param("exposure.ev", ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
}

#[test]
fn long_session_only_inserts_new_steps_and_reopens_with_full_undo_redo() {
    let root = Fix10Root::new("history-incremental");
    let ws = root.workspace();
    let photo = root.write_png("photo.png", 41, 32, 24);
    let service = root.service();
    service.open(&photo).unwrap();
    root.sqlite_exec(
        "CREATE TABLE history_audit (op TEXT NOT NULL, step_id TEXT NOT NULL);
         CREATE TRIGGER audit_step_insert AFTER INSERT ON edit_step
         BEGIN INSERT INTO history_audit VALUES ('insert', NEW.step_id); END;
         CREATE TRIGGER audit_step_update AFTER UPDATE ON edit_step
         BEGIN INSERT INTO history_audit VALUES ('update', NEW.step_id); END;",
    );

    for index in 1..=LONG_SESSION_STEPS {
        let value = f32::from(u8::try_from(index).unwrap()) * 0.05;
        apply_ev(&service, value);
        root.flush_saved(&service, u64::from(index));
    }
    let db = root.sqlite();
    let inserts: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM history_audit WHERE op = 'insert'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let updates: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM history_audit WHERE op = 'update'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    // 首存写 s0 基线与 s1；之后每次只新增一个步骤，不重写已有行。
    assert_eq!(inserts, i64::from(LONG_SESSION_STEPS) + 1);
    assert_eq!(updates, 0, "历史步骤不可变，不得每次保存重写整栈");
    let step_rows: i64 = db
        .query_row("SELECT COUNT(*) FROM edit_step", [], |row| row.get(0))
        .unwrap();
    assert_eq!(step_rows, i64::from(LONG_SESSION_STEPS) + 1);
    drop(db);
    service.close_archive().unwrap();
    drop(service);

    // 重开：只按可达位置读回，撤销/重做与步骤数量一致。
    let reopened = EditorService::new();
    reopened.attach_archive(&ws).unwrap();
    reopened.open(&photo).unwrap();
    assert_eq!(reopened.undo_depth(), LONG_SESSION_STEPS as usize);
    assert_eq!(reopened.redo_depth(), 0);
    let view = reopened.history_view().unwrap();
    assert_eq!(view.undo.len(), LONG_SESSION_STEPS as usize);
    assert_eq!(
        view.current.unwrap().step_id,
        format!("s{LONG_SESSION_STEPS}")
    );
    let value = reopened
        .document()
        .unwrap()
        .global
        .f32(&lumicraft_service::ParamKey::new(
            lumicraft_core::Domain::Exposure,
            "ev",
        ));
    assert!((value - 1.0).abs() < 1e-6);
    reopened.undo().unwrap();
    assert_eq!(reopened.undo_depth(), LONG_SESSION_STEPS as usize - 1);
    assert_eq!(reopened.redo_depth(), 1);
    reopened.redo().unwrap();
    assert_eq!(reopened.undo_depth(), LONG_SESSION_STEPS as usize);
    reopened.close_archive().unwrap();
}

#[test]
fn orphan_corrupt_row_is_ignored_while_reachable_corruption_is_reported() {
    let root = Fix10Root::new("history-corrupt-rows");
    let ws = root.workspace();
    let photo = root.write_png("photo.png", 42, 32, 24);
    let variant_id;
    let point_step;
    {
        let service = root.service();
        service.open(&photo).unwrap();
        apply_ev(&service, 0.2);
        root.flush_saved(&service, 1);
        point_step = service.history_view().unwrap().current.unwrap().step_id;
        let point = service.save_point_create("保底").unwrap();
        assert_eq!(point.step_id, point_step);
        apply_ev(&service, 0.6);
        root.flush_saved(&service, 2);
        variant_id = service.variant_info().unwrap().variant_id;
        // 找不到的可达坏行（孤立行）：不属于当前步、两栈或保存点。
        root.sqlite_exec(&format!(
            "INSERT INTO edit_step
             (step_id, variant_id, ordinal, revision, document_schema, image_versions,
              document, content_key, created_at)
             SELECT 's999', variant_id, ordinal + 100, revision, document_schema,
                    image_versions, '{{broken', content_key, created_at
               FROM edit_step WHERE variant_id = '{variant_id}' AND step_id = 's1';"
        ));
        service.close_archive().unwrap();
    }

    // 孤立坏行不影响重开：撤销重做、保存点与 GC 都正常。
    let reopened = EditorService::new();
    reopened.attach_archive(&ws).unwrap();
    reopened.open(&photo).unwrap();
    assert_eq!(reopened.undo_depth(), 2);
    assert_eq!(reopened.redo_depth(), 0);
    let archive = reopened.archive().unwrap();
    match archive
        .load_history_outcome(&reopened.current_binding().unwrap(), &variant_id)
        .unwrap()
    {
        HistoryLoad::Loaded(snapshot) => {
            assert_eq!(snapshot.current.step_id, "s2");
            assert_eq!(snapshot.undo.len(), 2);
            assert_eq!(snapshot.save_points.len(), 1);
        }
        other => panic!("孤立坏行不应破坏可达历史: {other:?}"),
    }
    drop(archive);
    let view = reopened.history_view().unwrap();
    assert_eq!(view.save_points.len(), 1);
    assert_eq!(view.save_points[0].name, "保底");
    // 保存点目标在孤立坏行存在时仍可回到。
    reopened.history_goto_step(&point_step).unwrap();
    assert_eq!(reopened.undo_depth(), 3);
    reopened.undo().unwrap();
    assert_eq!(reopened.undo_depth(), 2);
    // GC 回收孤立坏行（以及未被引用的旧步骤），保存点目标保留。
    let removed = reopened.history_gc().unwrap();
    assert!(removed >= 1);
    let has_orphan: i64 = root
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM edit_step WHERE step_id = 's999'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(has_orphan, 0);
    let has_point_step: i64 = root
        .sqlite()
        .query_row(
            "SELECT COUNT(*) FROM edit_step WHERE variant_id = ?1 AND step_id = ?2",
            rusqlite::params![variant_id, point_step],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(has_point_step, 1, "保存点引用的步骤必须保留");
    reopened.close_archive().unwrap();

    // 可达坏行：读取结果明确报告损坏，服务仍能打开当前文档，但不能套用残缺步骤。
    root.sqlite_exec("UPDATE edit_step SET document = '{broken' WHERE step_id = 's1'");
    let reopened = EditorService::new();
    reopened.attach_archive(&ws).unwrap();
    reopened.open(&photo).unwrap();
    assert_eq!(reopened.revision(), Some(4), "当前确认文档不受历史坏行影响");
    assert_eq!(reopened.undo_depth(), 0, "可达历史损坏时不伪造栈");
    let archive = reopened.archive().unwrap();
    match archive
        .load_history_outcome(&reopened.current_binding().unwrap(), &variant_id)
        .unwrap()
    {
        HistoryLoad::Corrupt(reason) => assert_eq!(reason, "history_step_corrupt"),
        other => panic!("可达坏行必须报告损坏: {other:?}"),
    }
    drop(archive);
    let err = reopened.history_preview_step(&point_step).unwrap_err();
    assert_eq!(err.stable_code(), "service.history.step_corrupt");
    let before = reopened.document().unwrap();
    let err = reopened.history_goto_step(&point_step).unwrap_err();
    assert_eq!(err.stable_code(), "service.history.step_corrupt");
    assert_eq!(reopened.document().unwrap(), before);
    assert_eq!(reopened.revision(), Some(4));
    reopened.close_archive().unwrap();
}

#[test]
fn old_archive_history_reads_reachable_steps_and_keeps_undo_after_new_saves() {
    let root = Fix10Root::new("history-old-archive");
    let ws = root.workspace();
    let photo = root.write_png("photo.png", 43, 32, 24);
    let step_id;
    {
        let service = root.service();
        service.open(&photo).unwrap();
        apply_ev(&service, 0.3);
        root.flush_saved(&service, 1);
        apply_ev(&service, 0.7);
        root.flush_saved(&service, 2);
        step_id = service.history_view().unwrap().undo[0].step_id.clone();
        // 模拟旧档遗留的孤立行与较老格式行；可达位置读取不得受其影响。
        let db = Connection::open(ws.join("lumicraft.edits.sqlite3")).unwrap();
        db.execute(
            "INSERT INTO edit_step
             (step_id, variant_id, ordinal, revision, document_schema, image_versions,
              document, content_key, created_at)
             VALUES ('s50', 'gone-variant', 50, 99, 4, '{}', '{}', 'old', 0)",
            [],
        )
        .unwrap();
        service.save_point_create("旧档点").unwrap();
        service.close_archive().unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&photo).unwrap();
    assert_eq!(service.undo_depth(), 2);
    service.history_goto_step(&step_id).unwrap();
    assert_eq!(service.undo_depth(), 3, "回到旧步骤成为新可撤销一步");
    service.undo().unwrap();
    service.redo().unwrap();
    service.history_gc().unwrap();
    let view = service.history_view().unwrap();
    assert_eq!(view.save_points.len(), 1);
    assert_eq!(view.save_points[0].name, "旧档点");
    service.close_archive().unwrap();
}
