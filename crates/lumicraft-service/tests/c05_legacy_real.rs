//! T06：真实 C04 旧档的只读打开与迁移复跑（ignored，需环境变量）。
//!
//! 输入 `C05_LEGACY_DB`：T02 真写出的 C04 存档（含普通图与 RAW 两条 0.1.0 记录）；
//! `C05_MIGRATED_OUT`：迁移后数据库副本的落点。夹具沿用登记过的真实源路径。
//!
//! 运行：
//! `C05_LEGACY_DB=… C05_MIGRATED_OUT=… C05_ORDINARY=… C05_RAW=… \
//!  cargo test -p lumicraft-service --test c05_legacy_real -- --ignored --nocapture`

use std::path::{Path, PathBuf};

use lumicraft_service::{ArchiveNote, EditPatch, EditorService, ParamValue};

fn env(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("missing env {name}")))
}

#[derive(Debug, PartialEq)]
struct Row {
    revision: i64,
    document: String,
    image_versions: String,
    document_schema: i64,
    source_sha256: String,
}

fn rows(db: &Path) -> Vec<Row> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT revision, document, image_versions, document_schema, source_sha256
               FROM photo_edit ORDER BY photo_id",
        )
        .unwrap();
    stmt.query_map([], |r| {
        Ok(Row {
            revision: r.get(0)?,
            document: r.get(1)?,
            image_versions: r.get(2)?,
            document_schema: r.get(3)?,
            source_sha256: r.get(4)?,
        })
    })
    .unwrap()
    .collect::<Result<Vec<_>, _>>()
    .unwrap()
}

fn migrate_one(dir: &Path, source: &Path) -> (u64, String) {
    let service = EditorService::new();
    service.attach_archive(dir).unwrap();
    service.open(source).unwrap();
    let note = service.archive_note().expect("archive note");
    let (revision, content_key) = match note {
        ArchiveNote::Restored { revision } => (
            revision,
            service.document().expect("restored doc").content_key(),
        ),
        other => panic!("期望 Restored，实际 {other:?}"),
    };
    assert_eq!(service.undo_depth(), 0, "重开不带历史");
    let ev = service
        .document()
        .and_then(|d| {
            d.global
                .iter()
                .find(|(k, _)| *k == "exposure.ev")
                .and_then(|(_, v)| v.as_f32())
        })
        .unwrap_or(0.0);
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(ev + 0.05),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(10));
    assert!(
        matches!(
            service.save_state(),
            lumicraft_service::SaveState::Saved { .. }
        ),
        "迁移保存必须落定"
    );
    service.close_archive().unwrap();
    (revision, content_key)
}

#[test]
#[ignore = "T06 real C04 archive migration; needs env paths"]
fn real_c04_archive_opens_without_write_then_migrates() {
    let legacy = env("C05_LEGACY_DB");
    let out = env("C05_MIGRATED_OUT");
    let ordinary = env("C05_ORDINARY");
    let raw = env("C05_RAW");
    let work = std::env::temp_dir().join(format!("lumicraft-c05-migrate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    let db = work.join("lumicraft.edits.sqlite3");
    std::fs::copy(&legacy, &db).unwrap();

    // 只读打开副本：不写库、保留修订与内容身份
    let ro_dir = work.join("readonly");
    std::fs::create_dir_all(&ro_dir).unwrap();
    std::fs::copy(&legacy, ro_dir.join("lumicraft.edits.sqlite3")).unwrap();
    let ro_db = ro_dir.join("lumicraft.edits.sqlite3");
    let before_open = rows(&ro_db);
    assert_eq!(before_open.len(), 2, "T02 旧档应有两条记录");
    {
        let service = EditorService::new();
        service.attach_archive(&ro_dir).unwrap();
        service.open(&ordinary).unwrap();
        assert!(matches!(
            service.archive_note(),
            Some(ArchiveNote::Restored { revision: 6 })
        ));
        assert_eq!(service.undo_depth(), 0);
        service.close_archive().unwrap();
    }
    assert_eq!(rows(&ro_db), before_open, "打开旧档不得写库");
    let _ = ro_dir;

    // 迁移：各改一项 EV，下一次有效确认落新标签
    let (ord_rev, ord_key) = migrate_one(&work, &ordinary);
    let (raw_rev, raw_key) = migrate_one(&work, &raw);
    assert_eq!((ord_rev, raw_rev), (6, 6), "旧档修订保持");
    assert_eq!(ord_key.len(), 16);
    assert_eq!(raw_key.len(), 16);

    let after = rows(&db);
    assert_eq!(after.len(), 2);
    for (row, old) in after.iter().zip(before_open.iter()) {
        assert_eq!(row.revision, old.revision + 1, "恰好推进一版");
        assert!(
            row.image_versions.contains("\"engine\":\"0.2.0\""),
            "迁移后必须写新标签: {}",
            row.image_versions
        );
        assert_eq!(row.document_schema, old.document_schema);
        assert_eq!(row.source_sha256, old.source_sha256);
    }

    std::fs::copy(&db, &out).unwrap();
    println!(
        "migrated={} ord_rev={ord_rev} raw_rev={raw_rev}",
        out.display()
    );
    std::fs::remove_dir_all(&work).ok();
}
