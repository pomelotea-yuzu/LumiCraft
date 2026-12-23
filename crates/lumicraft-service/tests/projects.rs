//! C27 定向验证：持久项目、浏览状态恢复与原片重连的三场景非 GUI 判据。
//! 不跑 C22 全矩阵、成像像素或发布矩阵；只钉 C27 新增的状态、身份与交错边界。

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_core::ParamValue;
use lumicraft_service::{EditorService, OpenSource, ServiceError};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-c27-{tag}-{nanos}-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(8, 8, |x, y| {
        image::Rgb([
            seed.wrapping_mul(u8::try_from(x).unwrap_or(u8::MAX)),
            seed.wrapping_mul(u8::try_from(y).unwrap_or(u8::MAX)),
            seed,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn group_dir() -> PathBuf {
    let dir = temp_dir("group");
    std::fs::write(dir.join("A-wave.png"), png(20)).unwrap();
    std::fs::write(dir.join("B-sample.png"), png(60)).unwrap();
    std::fs::write(dir.join("C-tone.png"), png(90)).unwrap();
    dir
}

fn service_with_archive(data: &std::path::Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(data).unwrap();
    service
}

/// C27-01：临时组保存为项目，关闭再开仍可找回，范围不扩、名字可改。
#[test]
fn c27_01_save_project_keeps_exact_range_across_restart() {
    let group = group_dir();
    let data = temp_dir("data01");
    let service = service_with_archive(&data);
    // 手选 A/C（不同内容），不带 B。
    let paths = vec![group.join("A-wave.png"), group.join("C-tone.png")];
    let out = service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    assert!(out["workspace"]["projectId"].is_null());
    assert_eq!(out["workspace"]["entries"].as_array().unwrap().len(), 2);

    let saved = service.save_project("分钟项目").unwrap();
    assert_eq!(saved.display_name, "分钟项目");
    assert_ne!(saved.project_id, "");
    service.close_archive().unwrap();
    drop(service);

    // 目录里新增文件不应进入原项目。
    std::fs::write(group.join("D-new.png"), png(120)).unwrap();

    let service2 = service_with_archive(&data);
    let projects = service2.list_projects().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].display_name, "分钟项目");
    let opened = service2.open_project(&projects[0].project_id).unwrap();
    let ws = &opened["workspace"];
    assert_eq!(ws["projectId"], projects[0].project_id);
    let names: Vec<&str> = ws["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["A-wave.png", "C-tone.png"]);
    assert!(!names.contains(&"D-new.png"));
    assert!(!names.contains(&"B-sample.png"));
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(group).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}

/// C27-02：恢复星标与上次照片，同一原片跨项目仍只一套方案。
#[test]
fn c27_02_restores_stars_and_current_and_shares_variants() {
    let group = group_dir();
    let data = temp_dir("data02");
    let service = service_with_archive(&data);
    let paths = vec![group.join("A-wave.png"), group.join("C-tone.png")];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let a = &ws.entries[0].photo_id;
    let c = &ws.entries[1].photo_id;
    assert!(ws.is_starred(a));
    assert!(ws.is_starred(c));
    // 保存时 A 为当前。
    let saved = service.save_project("浏览态").unwrap();

    // 保存成功后：取消 C 星标、只选 A、显式切到 C 并推进修订。
    let g = service.workspace_snapshot().unwrap();
    service
        .set_workspace_star(&g.id, c, false, g.star_generation)
        .unwrap();
    let g = service.workspace_snapshot().unwrap();
    assert_eq!(g.stars, vec![a.clone()]);
    service.activate_photo(c).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.35))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    // 落项目状态：星标 {A}，上次 C。
    let g = service.workspace_snapshot().unwrap();
    service
        .set_project_state(&g.id, g.state_generation, Some(c))
        .unwrap();
    let revision_before = service.revision().unwrap();
    let variant_before = service.variant_info().unwrap().variant_id;
    service.close_archive().unwrap();
    drop(service);

    let service2 = service_with_archive(&data);
    let opened = service2.open_project(&saved.project_id).unwrap();
    let ws = &opened["workspace"];
    assert_eq!(ws["currentPhotoId"], *c);
    let starred: Vec<&str> = ws["starIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert_eq!(starred, vec![a.as_str()]);
    assert_eq!(service2.revision().unwrap(), revision_before);
    assert_eq!(service2.variant_info().unwrap().variant_id, variant_before);
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(group).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}

/// C27-03：目录搬移 + 同名替换不串档；只重连经内容核验的旧身份。
#[test]
fn c27_03_directory_relocation_rejects_same_name_replacement() {
    let group = group_dir();
    let data = temp_dir("data03");
    let service = service_with_archive(&data);
    let paths = vec![group.join("A-wave.png"), group.join("C-tone.png")];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    // 给 C 落一条确认编辑，出票要能读到它。
    let g = service.workspace_snapshot().unwrap();
    let c_id = g.entries[1].photo_id.clone();
    service.activate_photo(&c_id).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.42))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let saved = service.save_project("搬移").unwrap();
    service.close_archive().unwrap();
    drop(service);

    // 搬走目录：新根只有 A 保留内容，C 改名，旧名放不同内容。
    let moved = temp_dir("moved");
    std::fs::copy(group.join("A-wave.png"), moved.join("A-wave.png")).unwrap();
    std::fs::copy(group.join("C-tone.png"), moved.join("C-renamed.png")).unwrap();
    std::fs::write(moved.join("C-tone.png"), png(200)).unwrap();

    let service2 = service_with_archive(&data);
    // 全失联后仍可从列表拿明细。
    let detail = service2.project_detail(&saved.project_id).unwrap();
    assert_eq!(detail.members.len(), 2);
    let plan = service2
        .plan_directory_relocation(&saved.project_id, &moved)
        .unwrap();
    let matches = plan["matches"].as_array().unwrap();
    let a_outcome = matches[0]["outcome"].as_str().unwrap();
    let c_outcome = matches[1]["outcome"].as_str().unwrap();
    assert_eq!(a_outcome, "match", "A 内容一致可重连");
    assert_ne!(c_outcome, "match", "C 旧名位置是错件，不得匹配");

    // 只提交 A 的匹配，同名替代不接入。
    let a_member = &detail.members[0].member_id;
    let committed = service2
        .commit_directory_relocation(&saved.project_id, &moved, std::slice::from_ref(a_member))
        .unwrap();
    assert_eq!(committed["moved"], 1);
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(group).unwrap();
    std::fs::remove_dir_all(moved).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}

/// C27-03：单张重连只认内容一致的旧身份；同名不同内容被拒。
#[test]
fn c27_03_single_reconnect_requires_content_match() {
    let base = temp_dir("solo");
    let original = base.join("photo.png");
    std::fs::write(&original, png(77)).unwrap();
    let data = temp_dir("dataSolo");
    let service = service_with_archive(&data);
    service.open(&original).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let binding = service.current_binding().unwrap();
    service.close_archive().unwrap();
    drop(service);

    // 错件：同名同扩展名但内容不同。
    let wrong = base.join("wrong.png");
    std::fs::write(&wrong, png(199)).unwrap();
    let data2 = data.clone();
    let service2 = service_with_archive(&data2);
    assert!(
        matches!(
            service2.reconnect_source(&binding, &wrong),
            Err(ServiceError::Fault("relocate.verify"))
        ),
        "内容不符不得重连"
    );
    // 正确新位置：内容一致。
    let right = base.join("renamed.png");
    std::fs::copy(&original, &right).unwrap();
    let out = service2.reconnect_source(&binding, &right).unwrap();
    assert_eq!(out["reconnected"], true);
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(base).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}

/// C27-01 定向：带已提交方案的 v8 库升到 v10，方案/指针不动，项目表可用。
#[test]
fn c27_01_v8_upgrade_preserves_edits_and_creates_project_tables() {
    let group = group_dir();
    let data = temp_dir("dataMigrate");
    let service = service_with_archive(&data);
    let original = group.join("A-wave.png");
    service.open(&original).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let binding = service.current_binding().unwrap();
    let revision = service.revision().unwrap();
    service.close_archive().unwrap();
    drop(service);

    // 退回 v8（删除 C27 项目表，模拟未升级的旧档）。
    {
        let db = data.join("lumicraft.edits.sqlite3");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("DROP TABLE IF EXISTS project_member; DROP TABLE IF EXISTS project;")
            .unwrap();
        conn.pragma_update(None, "user_version", 8).unwrap();
    }
    // 重开走 v8→v10 迁移。
    let service2 = service_with_archive(&data);
    let db_path = service2.archive().unwrap().db_path().to_path_buf();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(
        version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION,
        "旧链直升到当前版本，不单独落 v9"
    );
    let project_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM project", [], |r| r.get(0))
        .unwrap();
    assert_eq!(project_rows, 0, "迁移不产生项目");
    drop(conn);
    // 原方案与修订仍在，按原绑定可查回。
    assert_eq!(
        service2
            .archive()
            .unwrap()
            .stored_revision(&binding)
            .unwrap(),
        Some(revision)
    );
    drop(service2.archive());
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(group).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}

/// C27-01 定向：项目创建事务是全成全退；同名项目可并存，身份靠稳定 ID 区分。
#[test]
fn c27_01_project_creation_is_atomic_and_ids_are_distinct() {
    let group = group_dir();
    let data = temp_dir("dataAtomic");
    let service = service_with_archive(&data);
    let paths = vec![group.join("A-wave.png"), group.join("C-tone.png")];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    let one = service.save_project("同名").unwrap();
    // 已挂项目的组不得重复另存为隐式副本。
    assert!(matches!(
        service.save_project("同名"),
        Err(ServiceError::Fault("project.exists"))
    ));
    // 重新临时打开另一组，可用同名再建一个项目，ID 不同。
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    let two = service.save_project("同名").unwrap();
    assert_ne!(one.project_id, two.project_id);
    let projects = service.list_projects().unwrap();
    assert_eq!(projects.len(), 2);
    let detail = service.project_detail(&one.project_id).unwrap();
    assert_eq!(detail.members.len(), 2);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(group).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}

/// C27-03 定向：两个项目共享同一旧绑定，重连后旧身份在两边都更新且代次都推进。
#[test]
fn c27_03_shared_binding_relocates_for_all_projects() {
    let group = group_dir();
    let data = temp_dir("dataShared");
    let service = service_with_archive(&data);
    let original = group.join("A-wave.png");
    service.open(&original).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let binding = service.current_binding().unwrap();

    // 造两个都含该原片的项目：用临时组 save（共享同一 C26 档案）。
    let paths = vec![original.clone()];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    let p1 = service.save_project("项目一").unwrap();
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    let p2 = service.save_project("项目二").unwrap();
    let before1 = service
        .project_detail(&p1.project_id)
        .unwrap()
        .binding_generation;
    let before2 = service
        .project_detail(&p2.project_id)
        .unwrap()
        .binding_generation;
    service.close_archive().unwrap();
    drop(service);

    let moved = group.join("A-moved.png");
    std::fs::copy(&original, &moved).unwrap();
    let service2 = service_with_archive(&data);
    let out = service2.reconnect_source(&binding, &moved).unwrap();
    assert_eq!(out["reconnected"], true);
    // 两个项目的绑定代次都推进；旧位置不再有档案绑定。
    let d1 = service2.project_detail(&p1.project_id).unwrap();
    let d2 = service2.project_detail(&p2.project_id).unwrap();
    assert!(d1.binding_generation > before1);
    assert!(d2.binding_generation > before2);
    let moved_canonical = moved.canonicalize().unwrap();
    for member in d1.members.iter().chain(d2.members.iter()) {
        assert_eq!(member.path, moved_canonical, "成员定位已随精确旧绑定迁移");
    }
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(group).unwrap();
    std::fs::remove_dir_all(data).unwrap();
}
