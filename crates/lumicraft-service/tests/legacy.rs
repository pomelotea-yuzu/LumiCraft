//! BR01-01：在隔离副本上重开旧档、继续确认、按项应用旧预设并读回。
//! 需要环境变量 `BR01_LEGACY_DB` / `BR01_LEGACY_SOURCE`；默认 ignored，由定点取证显式开启。

use std::env;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use lumicraft_core::{Domain, ParamKey};
use lumicraft_service::EditorService;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-br01-legacy-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rows(db: &Path) -> Vec<(i64, String, i64, i64, String)> {
    let con = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let mut stmt = con
        .prepare(
            "select photo_id, source_sha256, revision, document_schema, image_versions \
             from photo_edit order by photo_id",
        )
        .unwrap();
    stmt.query_map([], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .unwrap()
    .collect::<Result<Vec<_>, _>>()
    .unwrap()
}

fn contrast(service: &EditorService) -> f32 {
    service
        .document()
        .unwrap()
        .global
        .f32(&ParamKey::new(Domain::Tone, "contrast"))
}

#[test]
#[ignore = "需要 BR01_LEGACY_DB / BR01_LEGACY_SOURCE 指向隔离副本"]
fn legacy_edit_reopens_continues_and_reads_back() {
    let db = PathBuf::from(env::var("BR01_LEGACY_DB").expect("BR01_LEGACY_DB"));
    let source = PathBuf::from(env::var("BR01_LEGACY_SOURCE").expect("BR01_LEGACY_SOURCE"));
    let before = rows(&db);
    let id = before
        .iter()
        .find(|r| r.1 == sha256_of(&source))
        .expect("隔离库里应有该原片的编辑")
        .0;
    let dir = temp_dir("isolated");
    let workspace = dir.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let copy = workspace.join("lumicraft.edits.sqlite3");
    std::fs::copy(&db, &copy).unwrap();

    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open(&source).unwrap();
    let revision = service.revision().unwrap();
    assert_eq!(
        i64::try_from(revision).unwrap(),
        before.iter().find(|r| r.0 == id).unwrap().2
    );
    let original_contrast = contrast(&service);

    service
        .set_param("tone.contrast", lumicraft_service::ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(service.revision().unwrap(), revision + 1);
    assert!((contrast(&service) - 0.5).abs() < f32::EPSILON);

    let presets = service.list_presets().unwrap();
    let preset = presets.iter().find(|p| p.usable).expect("旧预设可用");
    let ack = service
        .trial_begin(1, &preset.id, &["tone.contrast".into()], None, None, None)
        .unwrap();
    service
        .trial_apply(ack.intent, ack.token, None, None, None)
        .unwrap();
    assert_eq!(contrast(&service), 0.0, "预设只改所选项目（use_default）");
    assert_eq!(service.revision().unwrap(), revision + 2);
    assert_ne!(original_contrast, 0.5, "旧值确实被读过");
    service.close_archive().unwrap();
    drop(service);

    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open(&source).unwrap();
    assert_eq!(
        reopened.revision().unwrap(),
        revision + 2,
        "重开读到最后确认值"
    );
    assert_eq!(contrast(&reopened), 0.0);
    reopened.close_archive().unwrap();
    drop(reopened);

    let after = rows(&copy);
    assert_eq!(after.len(), before.len(), "不新增编辑行");
    let old = before.iter().find(|r| r.0 == id).unwrap();
    let new = after.iter().find(|r| r.0 == id).unwrap();
    assert_eq!(new.1, old.1, "源摘要不变");
    assert_eq!(new.3, old.3, "文档版本标记不变");
    assert_eq!(new.4, old.4, "成像版本标记不变");
    assert_eq!(new.2, old.2 + 2, "只推进两次确认");
    std::fs::remove_dir_all(dir).ok();
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(std::fs::read(path).unwrap());
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    hex
}
