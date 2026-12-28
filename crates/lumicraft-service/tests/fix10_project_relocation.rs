//! FIX10 · 任务 18：项目重连预检与提交共用判定规则，逐条回显迁移、待核验与失败原因。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::assert_is_empty,
    reason = "项目重连场景按混合成员逐项展开断言"
)]

use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use lumicraft_service::archive::NewProjectMember;
use lumicraft_service::{EditorService, ParamValue, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix10-relocate-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 独立目录树（与默认临时目录前缀不同，模拟跨卷新位置）。
fn cross_volume_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from("/tmp").join(format!(
        "lumicraft-fix10-vol-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(24, 16, |x, y| {
        Rgb([
            seed.wrapping_add(u8::try_from(x % 251).unwrap_or(0)),
            seed.wrapping_mul(3)
                .wrapping_add(u8::try_from(y % 241).unwrap_or(0)),
            seed.wrapping_mul(7),
        ])
    }));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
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

fn member<'a>(members: &'a [serde_json::Value], id: &str) -> &'a serde_json::Value {
    members
        .iter()
        .find(|row| row["memberId"] == id)
        .unwrap_or_else(|| panic!("缺少成员结果 {id}: {members:?}"))
}

struct Fixture {
    root: PathBuf,
    data: PathBuf,
    old_root: PathBuf,
    new_root: PathBuf,
    old_paths: std::collections::BTreeMap<String, PathBuf>,
    shas: std::collections::BTreeMap<String, String>,
    service: EditorService,
}

fn fixture(tag: &str) -> Fixture {
    let root = temp_dir(tag);
    let old_root = root.join("old-originals");
    std::fs::create_dir_all(&old_root).unwrap();
    let files = [
        ("A.png", png(11)),
        ("B.png", png(22)),
        ("C.png", png(33)),
        ("D.png", png(44)),
        ("E.png", png(55)),
        ("F.png", png(66)),
    ];
    let mut old_paths = std::collections::BTreeMap::new();
    let mut shas = std::collections::BTreeMap::new();
    for (name, bytes) in &files {
        let path = std::fs::canonicalize(old_root.join(name)).unwrap_or_else(|_| {
            std::fs::write(old_root.join(name), bytes).unwrap();
            std::fs::canonicalize(old_root.join(name)).unwrap()
        });
        old_paths.insert((*name).to_string(), path);
        shas.insert((*name).to_string(), sha256_hex(bytes));
    }
    // 给 A 落一条确认编辑：迁移时同时核对档案行与项目成员。
    let data = root.join("data");
    let service = EditorService::new();
    service.attach_archive(&data.join("workspace")).unwrap();
    service.open(&old_paths["A.png"]).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(std::time::Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));

    // 新位置：同名字不同内容（D），缺 E/F 的候选，其余同名同内容（跨目录树）。
    let new_root = std::fs::canonicalize(cross_volume_dir(tag)).unwrap();
    std::fs::copy(&old_paths["A.png"], new_root.join("A.png")).unwrap();
    std::fs::copy(&old_paths["B.png"], new_root.join("B.png")).unwrap();
    std::fs::write(new_root.join("C.png"), png(133)).unwrap();
    std::fs::write(new_root.join("D.png"), png(144)).unwrap();

    let member = |id: &str, name: &str, sha: Option<String>, rel: Option<&str>| NewProjectMember {
        member_id: id.to_string(),
        path: old_paths[name].clone(),
        expected_sha256: sha,
        display_name: name.to_string(),
        rel_path: rel.map(PathBuf::from),
        starred: false,
    };
    service
        .archive()
        .unwrap()
        .create_project(
            "proj-mixed",
            "混合项目",
            Some(&std::fs::canonicalize(&old_root).unwrap()),
            Some("m-match"),
            &[
                member(
                    "m-match",
                    "A.png",
                    Some(shas["A.png"].clone()),
                    Some("A.png"),
                ),
                member(
                    "m-second",
                    "B.png",
                    Some(shas["B.png"].clone()),
                    Some("B.png"),
                ),
                member("m-needs", "C.png", None, Some("C.png")),
                member(
                    "m-mismatch",
                    "D.png",
                    Some(shas["D.png"].clone()),
                    Some("D.png"),
                ),
                member(
                    "m-missing",
                    "E.png",
                    Some(shas["E.png"].clone()),
                    Some("E.png"),
                ),
                member("m-norel", "F.png", Some(shas["F.png"].clone()), None),
            ],
        )
        .unwrap();
    Fixture {
        root,
        data,
        old_root,
        new_root,
        old_paths,
        shas,
        service,
    }
}

#[test]
fn relocation_plan_and_commit_share_outcomes_and_echo_each_member() {
    let f = fixture("mixed");
    let before = f.service.project_detail("proj-mixed").unwrap();
    assert_eq!(before.members.len(), 6);

    // 预检：逐成员区分已核验匹配、需建立身份、同名异内容与无法重连。
    let plan = f
        .service
        .plan_directory_relocation("proj-mixed", &f.new_root)
        .unwrap();
    let matches = plan["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 6);
    assert_eq!(member(matches, "m-match")["outcome"], "match");
    assert_eq!(member(matches, "m-second")["outcome"], "match");
    assert_eq!(member(matches, "m-needs")["outcome"], "needs_identity");
    assert_eq!(
        member(matches, "m-needs")["reason"],
        "relocate.needs_identity"
    );
    assert_eq!(member(matches, "m-mismatch")["outcome"], "mismatch");
    assert_eq!(member(matches, "m-mismatch")["reason"], "source.mismatch");
    assert_eq!(member(matches, "m-missing")["outcome"], "no_candidate");
    assert_eq!(member(matches, "m-missing")["reason"], "source.missing");
    assert_eq!(member(matches, "m-norel")["outcome"], "no_candidate");
    assert_eq!(
        member(matches, "m-norel")["reason"],
        "relocate.no_candidate"
    );

    // 取消/仅预检不改任何成员定位。
    let detail = f.service.project_detail("proj-mixed").unwrap();
    assert_eq!(detail.members, before.members);
    assert_eq!(detail.binding_generation, before.binding_generation);

    // 选中缺身份、同名异内容或无法重连的成员：整次拒绝且不产生部分迁移。
    for (ids, code) in [
        (
            vec!["m-needs".to_string()],
            "service.fault.relocate.needs_identity",
        ),
        (
            vec!["m-mismatch".to_string()],
            "service.fault.relocate.verify",
        ),
        (
            vec!["m-missing".to_string()],
            "service.fault.relocate.verify",
        ),
        (
            vec!["m-match".to_string(), "m-needs".to_string()],
            "service.fault.relocate.needs_identity",
        ),
        (Vec::new(), "service.fault.relocate.empty"),
    ] {
        let error = f
            .service
            .commit_directory_relocation("proj-mixed", &f.new_root, &ids)
            .unwrap_err();
        assert_eq!(error.stable_code(), code, "选中 {ids:?}");
        let untouched = f.service.project_detail("proj-mixed").unwrap();
        assert_eq!(untouched.members, before.members, "失败不得部分迁移");
        assert_eq!(untouched.binding_generation, before.binding_generation);
    }

    // 只提交 m-match：实际迁移它，其余成员逐条回显未选入/仍需核验原因。
    let committed = f
        .service
        .commit_directory_relocation("proj-mixed", &f.new_root, &["m-match".to_string()])
        .unwrap();
    assert_eq!(committed["moved"], 1);
    assert!(committed["bindingGeneration"].as_u64().unwrap() > before.binding_generation);
    let results = committed["results"].as_array().unwrap();
    assert_eq!(member(results, "m-match")["outcome"], "moved");
    assert_eq!(member(results, "m-second")["outcome"], "unselected");
    assert_eq!(member(results, "m-needs")["outcome"], "needs_identity");
    assert_eq!(
        member(results, "m-needs")["reason"],
        "relocate.needs_identity"
    );
    assert_eq!(member(results, "m-mismatch")["outcome"], "mismatch");
    assert_eq!(member(results, "m-mismatch")["reason"], "source.mismatch");
    assert_eq!(member(results, "m-missing")["outcome"], "no_candidate");
    assert_eq!(member(results, "m-missing")["reason"], "source.missing");
    assert_eq!(member(results, "m-norel")["outcome"], "no_candidate");
    let pending = committed["pending"].as_array().unwrap();
    assert_eq!(pending.len(), 4, "仍需核验项逐条回显: {pending:?}");
    assert!(
        pending
            .iter()
            .all(|row| row["memberId"] != "m-second" && row["reason"].is_string()),
        "{pending:?}"
    );

    // 提交后：仅被选中的已核验成员指向新位置，其余保持原定位。
    let after = f.service.project_detail("proj-mixed").unwrap();
    let path_of = |id: &str| {
        after
            .members
            .iter()
            .find(|m| m.member_id == id)
            .unwrap()
            .path
            .clone()
    };
    assert_eq!(path_of("m-match"), f.new_root.join("A.png"));
    assert_eq!(path_of("m-second"), f.old_paths["B.png"]);
    assert_eq!(path_of("m-needs"), f.old_paths["C.png"]);
    assert_eq!(path_of("m-mismatch"), f.old_paths["D.png"]);
    // 档案行随精确旧绑定迁移；旧路径不再占档。
    f.service.close_archive().unwrap();
    drop(f.service);
    let conn =
        rusqlite::Connection::open(f.data.join("workspace/lumicraft.edits.sqlite3")).unwrap();
    let stored: Vec<u8> = conn
        .query_row(
            "SELECT source_path FROM photo_edit WHERE source_sha256 = ?1",
            [&f.shas["A.png"]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        PathBuf::from(std::ffi::OsStr::from_bytes(&stored)),
        f.new_root.join("A.png")
    );
    let _ = &f.old_root;
    let _ = std::fs::remove_dir_all(&f.root);
    let _ = std::fs::remove_dir_all(&f.new_root);
}

/// 新目标路径已被其他项目成员占用：提交整次回滚，不迁移任何成员也不改占用方。
#[test]
fn relocation_conflict_rolls_back_whole_commit() {
    let f = fixture("conflict");
    // 另一项目占住 B 的新落点。
    f.service
        .archive()
        .unwrap()
        .create_project(
            "proj-occupant",
            "占位项目",
            None,
            None,
            &[NewProjectMember {
                member_id: "occ-b".to_string(),
                path: f.new_root.join("B.png"),
                expected_sha256: Some("f".repeat(64)),
                display_name: "B.png".to_string(),
                rel_path: Some(PathBuf::from("B.png")),
                starred: false,
            }],
        )
        .unwrap();
    let before = f.service.project_detail("proj-mixed").unwrap();
    let error = f
        .service
        .commit_directory_relocation(
            "proj-mixed",
            &f.new_root,
            &["m-match".to_string(), "m-second".to_string()],
        )
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.archive.stale_write");
    let after = f.service.project_detail("proj-mixed").unwrap();
    assert_eq!(after.members, before.members, "冲突不得部分迁移");
    assert_eq!(after.binding_generation, before.binding_generation);
    let occupant = f.service.project_detail("proj-occupant").unwrap();
    assert_eq!(occupant.members[0].path, f.new_root.join("B.png"));
    f.service.close_archive().unwrap();
    let _ = &f.old_paths;
    let _ = std::fs::remove_dir_all(&f.root);
    let _ = std::fs::remove_dir_all(&f.new_root);
}

/// 单张重连对缺身份成员给出明确原因；同名异内容拒绝，正确内容接入。
#[test]
fn single_member_relocation_distinguishes_identity_and_content() {
    let f = fixture("single");
    let needs = f
        .service
        .relocate_member("proj-mixed", "m-needs", &f.new_root.join("C.png"))
        .unwrap_err();
    assert_eq!(needs.stable_code(), "service.fault.relocate.needs_identity");
    let wrong = f
        .service
        .relocate_member("proj-mixed", "m-mismatch", &f.new_root.join("D.png"))
        .unwrap_err();
    assert_eq!(wrong.stable_code(), "service.fault.relocate.verify");
    let done = f
        .service
        .relocate_member("proj-mixed", "m-second", &f.new_root.join("B.png"))
        .unwrap();
    assert!(done["bindingGeneration"].as_u64().is_some());
    let detail = f.service.project_detail("proj-mixed").unwrap();
    let second = detail
        .members
        .iter()
        .find(|m| m.member_id == "m-second")
        .unwrap();
    assert_eq!(second.path, f.new_root.join("B.png"));
    f.service.close_archive().unwrap();
    let _ = &f.old_root;
    let _ = std::fs::remove_dir_all(&f.root);
    let _ = std::fs::remove_dir_all(&f.new_root);
}
