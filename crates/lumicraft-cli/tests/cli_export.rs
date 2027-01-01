//! V4-23 任务 2.2–3.4：配置与选项归一化、预检计划、冻结出片、共享发布保护与重试。

#![allow(clippy::unwrap_used, reason = "CLI 契约测试按退出码与输出逐项断言")]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{EditDocument, ImageVersions, ParamValue, SourceKind, spec_for_str};
use lumicraft_io::{ReadOnlyInput, VerifiedBytes};
use lumicraft_service::archive::{Archive, DB_FILE_NAME, SourceBinding};
use lumicraft_service::patch::{AdjustmentPatch, PatchValue};
use serde_json::{Value, json};

#[path = "../../lumicraft-service/tests/support/ramp.rs"]
mod ramp;

const BIN: &str = env!("CARGO_BIN_EXE_lumicraft");

fn workdir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v423-export-{tag}-{nanos}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn write_png(path: &Path, w: u32, h: u32) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, ramp::ramp_png(w, h, 255)).unwrap();
}

fn versions() -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    }
}

fn sha256_of(path: &Path) -> String {
    let input = ReadOnlyInput::open(path, u64::MAX).unwrap();
    VerifiedBytes::establish(input).identity().as_hex()
}

fn db_fingerprint(dir: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open_with_flags(
        dir.join(DB_FILE_NAME),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut out = Vec::new();
    for sql in [
        "SELECT * FROM photo_source ORDER BY source_id",
        "SELECT * FROM photo_edit ORDER BY photo_id",
        "SELECT * FROM preset ORDER BY preset_id",
        "SELECT * FROM archive_instance ORDER BY id",
    ] {
        let mut stmt = conn.prepare(sql).unwrap();
        let cols = stmt.column_count();
        let rows = stmt
            .query_map([], |row| {
                (0..cols)
                    .map(|i| row.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        out.push(format!("{sql} => {rows:?}"));
    }
    out
}

#[allow(clippy::cast_precision_loss, reason = "2 点 LUT 夹具坐标精确可表示")]
fn valid_cube(path: &Path) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut text = String::from(
        "TITLE \"warm\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n",
    );
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                let rv = r as f32;
                let gv = g as f32;
                let bv = b as f32;
                let _ = writeln!(
                    text,
                    "{:.6} {:.6} {:.6}",
                    (rv * 0.95 + 0.05).min(1.0),
                    gv,
                    bv * 0.9
                );
            }
        }
    }
    fs::write(path, text).unwrap();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "配置覆盖与严格校验按场景逐条核对退出码"
)]
fn config_terminal_override_and_strict_validation() {
    let root = workdir("config");
    let out_config = root.join("out-config");
    let out_terminal = root.join("out-terminal");
    fs::create_dir_all(&out_config).unwrap();
    fs::create_dir_all(&out_terminal).unwrap();
    write_png(&root.join("images/a.png"), 24, 16);
    let (archive_dir, _, _, preset_id) = fixture_archive(&root, "a.png", 24, 16, 0.0);
    let config = root.join("job.json");
    fs::write(
        &config,
        json!({
            "schemaVersion": 1,
            "archive": "workspace",
            "outDir": "out-config",
            "format": "jpeg",
            "longEdge": 64,
            "preset": preset_id,
            "inputs": ["images/a.png"],
            "set": {"exposure.ev": 0.25}
        })
        .to_string(),
    )
    .unwrap();

    let out = run(&[
        "export",
        "--config",
        &s(&config),
        "--out-dir",
        &s(&out_terminal),
        "--format",
        "png",
        "--long-edge",
        "96",
        "--set",
        "exposure.ev=0.5",
        "--dry-run",
        "--json",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j = json(&out);
    let eff = &j["result"]["effectiveOptions"];
    assert_eq!(eff["archive"], s(&archive_dir));
    assert_eq!(eff["outDir"], s(&out_terminal));
    assert_eq!(eff["sources"]["archive"], "config");
    assert_eq!(eff["sources"]["outDir"], "terminal");
    assert_eq!(eff["sources"]["format"], "terminal");
    assert_eq!(eff["sources"]["longEdge"], "terminal");
    assert_eq!(eff["sources"]["inputs"], "config");
    assert_eq!(eff["sources"]["set.exposure.ev"], "terminal");
    assert_eq!(eff["format"], "png");
    assert_eq!(eff["longEdge"], 96);
    assert_eq!(j["result"]["rows"][0]["target"], "a.png");
    assert_eq!(j["result"]["rows"][0]["effectiveKeys"][0]["requested"], 0.5);
    assert!(j["result"]["dirIdentity"].is_string());

    // 终端 --input 整体替换配置中的 inputs，不混合。
    write_png(&root.join("images/b.png"), 20, 12);
    let out = run(&[
        "export",
        "--config",
        &s(&config),
        "--input",
        &s(&root.join("images/b.png")),
        "--out-dir",
        &s(&out_terminal),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(out.status.code(), Some(0));
    let j = json(&out);
    assert_eq!(j["result"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(j["result"]["rows"][0]["target"], "b.jpg");

    // 重复字段、未知字段、不支持 schemaVersion、非法规格、非法参数均在派工前拒绝。
    let cases = [
        json!({"schemaVersion": 1, "schemaVersion": 1}),
        json!({"schemaVersion": 1, "unknownField": true}),
        json!({"schemaVersion": 2}),
        json!({"schemaVersion": 1, "format": "tiff"}),
        json!({"schemaVersion": 1, "longEdge": 99999}),
        json!({"schemaVersion": 1, "set": {"exposure.ev": 0.1, "exposure.ev": 0.2}}),
        json!({"schemaVersion": 1, "set": {"bad.key": 1.0}}),
        json!({"schemaVersion": 1, "set": {"exposure.ev": 9.0}}),
    ];
    for (i, case) in cases.iter().enumerate() {
        let path = root.join(format!("bad-{i}.json"));
        fs::write(&path, case.to_string()).unwrap();
        let out = run(&["export", "--config", &s(&path), "--dry-run", "--json"]);
        assert_eq!(out.status.code(), Some(2), "case {i}: {case}");
        assert_eq!(json(&out)["status"], "invalid_request", "case {i}");
    }

    // 终端负数值、非有限数、对象值也返回 2。
    for bad in ["exposure.ev=nan", "exposure.ev=12", "exposure.ev={\"a\":1}"] {
        let out = run(&[
            "export",
            "--input",
            &s(&root.join("images/a.png")),
            "--out-dir",
            &s(&out_terminal),
            "--set",
            bad,
            "--dry-run",
            "--json",
        ]);
        assert_eq!(out.status.code(), Some(2), "{bad}");
        assert_eq!(json(&out)["status"], "invalid_request", "{bad}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dry_run_reports_conflicts_and_creates_no_output() {
    let root = workdir("dryrun");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let a = root.join("dir-a/同名.png");
    let b = root.join("dir-b/同名.png");
    write_png(&a, 24, 16);
    write_png(&b, 20, 12);
    let missing = root.join("失联.png");

    let run_out = run(&[
        "export",
        "--input",
        &s(&a),
        "--input",
        &s(&b),
        "--input",
        &s(&missing),
        "--out-dir",
        &s(&out),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(run_out.status.code(), Some(3));
    let j = json(&run_out);
    assert_eq!(j["status"], "partial");
    assert_eq!(j["result"]["summary"]["ready"], 1);
    assert_eq!(j["result"]["summary"]["blocked"], 2);
    assert_eq!(j["result"]["rows"][0]["state"], "ready");
    assert_eq!(
        j["result"]["rows"][1]["reason"]["code"],
        "output.batch_collision"
    );
    assert_eq!(
        j["result"]["rows"][2]["reason"]["code"],
        "source.unreadable"
    );
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        0,
        "--dry-run 不得写文件"
    );
    assert!(String::from_utf8_lossy(&run_out.stderr).contains("出片计划"));
    assert!(j["result"]["dirIdentity"].is_string());

    // 目标已有占位被逐行阻断，全阻断时退出 1。
    fs::write(out.join("同名.png"), b"existing").unwrap();
    let run_out = run(&[
        "export",
        "--input",
        &s(&a),
        "--out-dir",
        &s(&out),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(run_out.status.code(), Some(1));
    assert_eq!(
        json(&run_out)["result"]["rows"][0]["reason"]["code"],
        "output.target_exists"
    );

    // 受管档库工作区不得作为输出目录。
    let archive_dir = root.join("workspace");
    let _ = Archive::open(&archive_dir).unwrap();
    let run_out = run(&[
        "export",
        "--input",
        &s(&a),
        "--out-dir",
        &s(&archive_dir),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(run_out.status.code(), Some(1));
    assert_eq!(json(&run_out)["error"]["code"], "output.managed_dir");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn mixed_batch_publishes_independent_rows_and_retry_uses_selector() {
    let root = workdir("retry");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let a = root.join("a.png");
    let b = root.join("b.png");
    let missing = root.join("c.png");
    write_png(&a, 40, 20);
    write_png(&b, 24, 16);

    let first = run(&[
        "export",
        "--input",
        &s(&a),
        "--input",
        &s(&missing),
        "--input",
        &s(&b),
        "--out-dir",
        &s(&out),
        "--json",
    ]);
    assert_eq!(first.status.code(), Some(3));
    let j = json(&first);
    assert_eq!(j["result"]["summary"]["published"], 2);
    assert_eq!(j["result"]["summary"]["blocked"], 1);
    assert_eq!(j["result"]["rows"][0]["outcome"]["state"], "published");
    assert_eq!(
        j["result"]["rows"][1]["outcome"]["reason"]["code"],
        "source.unreadable"
    );
    assert_eq!(j["result"]["rows"][2]["outcome"]["state"], "published");
    assert_eq!(j["result"]["rows"][1]["selector"], s(&missing));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
    let a_img = image::open(out.join("a.png")).unwrap().to_rgba8();
    assert_eq!((a_img.width(), a_img.height()), (40, 20));
    assert_eq!(*a_img.get_pixel(0, 0), image::Rgba([0, 0, 128, 255]));
    assert_eq!(*a_img.get_pixel(39, 19), image::Rgba([255, 255, 128, 255]));

    // 只重试失败行：按结果中的 selector 单独提交即可，成功行不受影响。
    write_png(&missing, 32, 18);
    let retry = run(&[
        "export",
        "--input",
        j["result"]["rows"][1]["selector"].as_str().unwrap(),
        "--out-dir",
        &s(&out),
        "--json",
    ]);
    assert_eq!(retry.status.code(), Some(0));
    assert_eq!(json(&retry)["result"]["summary"]["published"], 1);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);

    // 重跑原请求：同名保护阻止覆盖已有成片。
    let again = run(&[
        "export",
        "--input",
        &s(&a),
        "--input",
        &s(&missing),
        "--input",
        &s(&b),
        "--out-dir",
        &s(&out),
        "--json",
    ]);
    assert_eq!(again.status.code(), Some(1));
    let j_again = json(&again);
    assert_eq!(j_again["result"]["summary"]["blocked"], 3);
    for row in j_again["result"]["rows"].as_array().unwrap() {
        assert_eq!(row["plan"]["reason"]["code"], "output.target_exists");
    }
    fs::remove_dir_all(root).unwrap();
}

fn fixture_archive(
    root: &Path,
    image_name: &str,
    w: u32,
    h: u32,
    ev: f32,
) -> (PathBuf, String, String, String) {
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let png = root.join(image_name);
    write_png(&png, w, h);
    let sha = sha256_of(&png);
    let archive = Archive::open(&workspace).unwrap();
    let binding = SourceBinding::new(png.clone(), sha);
    let mut doc = EditDocument::baseline();
    if ev != 0.0 {
        let key = &spec_for_str("exposure.ev").unwrap().key;
        doc.global
            .insert(key, ParamValue::F32(ev), SourceKind::Ordinary)
            .unwrap();
    }
    let first = archive
        .save_variant(&binding, None, 1, &doc, &versions())
        .unwrap();
    let mut preset = AdjustmentPatch::default_for_v4();
    preset.format_version = 1;
    preset.entries.insert(
        "exposure.ev".to_owned(),
        PatchValue::Set(ParamValue::F32(0.5)),
    );
    preset.entries.insert(
        "tone.contrast".to_owned(),
        PatchValue::Set(ParamValue::F32(0.25)),
    );
    let preset_rec = archive
        .create_preset_with_meta(
            "柔光",
            &preset,
            "导入",
            r#"[{"targetKey":"exposure.ev","selectedByDefault":true},{"targetKey":"tone.contrast","selectedByDefault":false}]"#,
        )
        .unwrap();
    drop(archive);
    (
        workspace,
        first.variant_id,
        first.revision_token,
        preset_rec.id,
    )
}

#[test]
fn saved_revision_preset_delta_and_desktop_consistency() {
    let root = workdir("consistency");
    let (workspace, variant_id, token, preset_id) = fixture_archive(&root, "原片.png", 40, 20, 0.5);
    let before = db_fingerprint(&workspace);
    let cli_out = root.join("cli");
    let desktop_out = root.join("desktop");
    fs::create_dir_all(&cli_out).unwrap();
    fs::create_dir_all(&desktop_out).unwrap();
    let selector = format!("1:{variant_id}:{token}");
    let out = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--preset",
        &preset_id,
        "--saved",
        &selector,
        "--set",
        "exposure.ev=0.5",
        "--out-dir",
        &s(&cli_out),
        "--json",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j = json(&out);
    let row = &j["result"]["rows"][0];
    assert_eq!(row["selector"], selector);
    assert_eq!(row["plan"]["revision"], 1);
    assert_eq!(row["plan"]["revisionToken"], token);
    assert_eq!(row["plan"]["target"], "原片.png");
    // 导入预设仅采用默认选中键：tone.contrast 不在有效键中。
    let keys = row["plan"]["effectiveKeys"].as_array().unwrap();
    assert!(
        keys.iter()
            .any(|k| k["key"] == "exposure.ev" && k["source"] == "terminal")
    );
    assert!(!keys.iter().any(|k| k["key"] == "tone.contrast"));
    assert_eq!(db_fingerprint(&workspace), before, "导出不得写档库业务数据");

    // 正式桌面路径：同一原片、同一已保存参数（exposure.ev=0.5）、同一尺寸与无损 PNG 规格。
    let service = lumicraft_service::EditorService::new();
    service.open(&root.join("原片.png")).unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".to_owned(),
                value: ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();
    let snapshot = service.committed().unwrap();
    let target = desktop_out.join("原片.png");
    match service
        .submit_export(lumicraft_service::ExportSpec {
            snapshot,
            format: lumicraft_service::OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        lumicraft_service::ExportStart::Accepted(task) => {
            let _ = service.run_export(task.id).unwrap();
        }
        lumicraft_service::ExportStart::Busy => panic!("桌面导出槽不应忙"),
    }
    let cli_img = image::open(cli_out.join("原片.png")).unwrap().to_rgba8();
    let desk_img = image::open(target).unwrap().to_rgba8();
    assert_eq!((cli_img.width(), cli_img.height()), (40, 20));
    assert_eq!((desk_img.width(), desk_img.height()), (40, 20));
    assert_eq!(
        cli_img.as_raw(),
        desk_img.as_raw(),
        "桌面与 CLI 同规格成片须逐像素一致"
    );

    // 过期令牌与整库替换后的拒读。
    let stale = format!("1:{variant_id}:stale-token");
    let out = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--saved",
        &stale,
        "--out-dir",
        &s(&cli_out),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        json(&out)["result"]["rows"][0]["reason"]["code"],
        "archive.invalid_selection"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn external_lut_replaces_group_and_runs_without_archive_writes() {
    let root = workdir("lut");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let png = root.join("照片.png");
    write_png(&png, 32, 20);
    let cube = root.join("looks/film.cube");
    valid_cube(&cube);
    let (workspace, variant_id, token, _) = fixture_archive(&root, "原片.png", 24, 16, 0.0);
    let before = db_fingerprint(&workspace);
    let selector = format!("1:{variant_id}:{token}");
    let cfg = root.join("job.json");
    fs::write(
        &cfg,
        json!({
            "schemaVersion": 1,
            "archive": "workspace",
            "lut": "looks/film.cube",
            "saved": [selector],
            "outDir": "out",
            "format": "png"
        })
        .to_string(),
    )
    .unwrap();

    let out_run = run(&["export", "--config", &s(&cfg), "--json"]);
    assert_eq!(
        out_run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out_run.stderr)
    );
    let j = json(&out_run);
    assert!(
        j["result"]["rows"][0]["plan"]["overriddenLuts"][0]
            .as_str()
            .is_some_and(|text| text.contains("100% 整组替换")),
        "实际: {:?} / contains={}",
        j["result"]["rows"][0]["plan"]["overriddenLuts"][0].as_str(),
        j["result"]["rows"][0]["plan"]["overriddenLuts"][0]
            .as_str()
            .is_some_and(|t| t.contains("100% 整组替换"))
    );
    assert_eq!(j["result"]["summary"]["published"], 1);
    assert_eq!(db_fingerprint(&workspace), before, "外部 LUT 不得导入档库");

    let bad = root.join("bad.cube");
    fs::write(&bad, "not a cube").unwrap();
    let out_bad = run(&[
        "export",
        "--input",
        &s(&png),
        "--lut",
        &s(&bad),
        "--out-dir",
        &s(&out),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(out_bad.status.code(), Some(2));
    assert_eq!(json(&out_bad)["error"]["code"], "lut.invalid");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_saved_lut_blocks_unless_external_lut_replaces_group() {
    let root = workdir("missing-lut");
    let png = root.join("原片.png");
    write_png(&png, 24, 16);
    let sha = sha256_of(&png);
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let archive = Archive::open(&workspace).unwrap();
    let binding = SourceBinding::new(png.clone(), sha);
    let doc = EditDocument::baseline().with_local_lut(Some(lumicraft_core::LocalLutRef {
        content_sha256: "a".repeat(64),
        interpretation: "style.lut.srgb.v1".into(),
        strength_percent: 100,
        mask_id: None,
    }));
    let mut lut_versions = versions();
    lut_versions.engine = lumicraft_core::LUT_ENGINE_VERSION.into();
    let saved = archive
        .save_variant(&binding, None, 1, &doc, &lut_versions)
        .unwrap();
    drop(archive);
    let selector = format!("1:{}:{}", saved.variant_id, saved.revision_token);
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();

    // 保留的已保存 LUT 缺件阻断该行。
    let blocked = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--saved",
        &selector,
        "--out-dir",
        &s(&out),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(blocked.status.code(), Some(1));
    assert_eq!(
        json(&blocked)["result"]["rows"][0]["reason"]["code"],
        "lut.missing",
        "实际: {}",
        json(&blocked)
    );

    // 先决定外部 LUT 整组替换，再核验实际生效的 LUT，被覆盖的缺件不阻断。
    let cube = root.join("looks/film.cube");
    valid_cube(&cube);
    let replaced = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--saved",
        &selector,
        "--lut",
        &s(&cube),
        "--out-dir",
        &s(&out),
        "--json",
    ]);
    assert_eq!(
        replaced.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&replaced.stderr)
    );
    let j = json(&replaced);
    assert_eq!(j["result"]["summary"]["published"], 1);
    assert!(
        j["result"]["rows"][0]["plan"]["overriddenLuts"][0]
            .as_str()
            .unwrap()
            .contains("100% 整组替换")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[allow(clippy::too_many_lines, reason = "按文档命令顺序逐条走通交付二进制")]
fn documented_walkthrough_from_delivered_binary() {
    let root = workdir("walkthrough");
    let (workspace, variant_id, token, preset_id) = fixture_archive(&root, "原片.png", 40, 20, 0.5);
    let out = root.join("out");
    let out_retry = root.join("out-retry");
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&out_retry).unwrap();
    let selector = format!("1:{variant_id}:{token}");
    let cfg = root.join("export-job.json");
    fs::write(
        &cfg,
        json!({
            "schemaVersion": 1,
            "archive": "workspace",
            "outDir": "out",
            "preset": preset_id,
            "saved": [selector],
            "format": "png",
            "longEdge": 2048,
            "set": {"exposure.ev": 0.5}
        })
        .to_string(),
    )
    .unwrap();
    let cube = root.join("looks/film.cube");
    valid_cube(&cube);

    // 文档中的主要用法逐条从交付二进制走通。
    assert_eq!(run(&["--help"]).status.code(), Some(0));
    assert_eq!(run(&["export", "--help"]).status.code(), Some(0));
    assert!(String::from_utf8_lossy(&run(&["export", "--help"]).stdout).contains("exposure.ev"));
    let version = run(&["version", "--json"]);
    assert_eq!(version.status.code(), Some(0));
    let vj = json(&version);
    assert!(vj["appVersion"].is_string() && vj["engineVersion"].is_string());
    assert_eq!(run(&["plan", "--json"]).status.code(), Some(0));

    let photos = run(&["archive", "photos", "--archive", &s(&workspace), "--json"]);
    assert_eq!(photos.status.code(), Some(0));
    assert_eq!(json(&photos)["result"]["photos"][0]["revisionToken"], token);
    let versions = run(&[
        "archive",
        "versions",
        "--archive",
        &s(&workspace),
        "--photo",
        "1",
        "--json",
    ]);
    assert_eq!(versions.status.code(), Some(0));
    assert_eq!(
        json(&versions)["result"]["versions"][0]["variantId"],
        variant_id
    );
    let presets = run(&["archive", "presets", "--archive", &s(&workspace), "--json"]);
    assert_eq!(presets.status.code(), Some(0));
    assert_eq!(json(&presets)["result"]["presets"][0]["id"], preset_id);

    let dry = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--preset",
        &preset_id,
        "--saved",
        &selector,
        "--out-dir",
        &s(&out),
        "--dry-run",
        "--json",
    ]);
    assert_eq!(dry.status.code(), Some(0));
    assert_eq!(json(&dry)["result"]["summary"]["ready"], 1);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);

    let exported = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--preset",
        &preset_id,
        "--saved",
        &selector,
        "--out-dir",
        &s(&out),
        "--json",
    ]);
    assert_eq!(exported.status.code(), Some(0));
    let fixed_selector = json(&exported)["result"]["rows"][0]["selector"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(fixed_selector, selector);
    assert!(out.join("原片.png").exists());

    // 单项重试：换目录重跑固定选择器，不覆盖已有成片。
    let retry = run(&[
        "export",
        "--archive",
        &s(&workspace),
        "--preset",
        &preset_id,
        "--saved",
        &fixed_selector,
        "--out-dir",
        &s(&out_retry),
        "--json",
    ]);
    assert_eq!(retry.status.code(), Some(0));
    assert!(out_retry.join("原片.png").exists());

    // 配置文件 + 终端覆盖 + 外部 LUT。
    let cfg_out = run(&["export", "--config", &s(&cfg), "--json"]);
    assert_eq!(cfg_out.status.code(), Some(1), "目标已存在须受同名保护");
    assert_eq!(
        json(&cfg_out)["result"]["rows"][0]["plan"]["reason"]["code"],
        "output.target_exists"
    );
    let out_lut = root.join("out-lut");
    fs::create_dir_all(&out_lut).unwrap();
    let lut_out = run(&[
        "export",
        "--config",
        &s(&cfg),
        "--lut",
        &s(&cube),
        "--out-dir",
        &s(&out_lut),
        "--set",
        "exposure.ev=0",
        "--dry-run",
        "--json",
    ]);
    assert_eq!(
        lut_out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&lut_out.stderr)
    );
    let j = json(&lut_out);
    assert_eq!(
        j["result"]["effectiveOptions"]["sources"]["lut"],
        "terminal"
    );
    assert_eq!(
        j["result"]["effectiveOptions"]["sources"]["set.exposure.ev"],
        "terminal"
    );
    assert!(
        j["result"]["rows"][0]["overriddenLuts"][0]
            .as_str()
            .is_some_and(|text| text.contains("100% 整组替换")),
        "实际结果: {j}"
    );
    assert_eq!(j["result"]["rows"][0]["effectiveKeys"][0]["requested"], 0.0);

    let regress_out = root.join("regress-out");
    fs::create_dir_all(&regress_out).unwrap();
    assert_eq!(
        run(&[
            "regress",
            &s(&root.join("原片.png")),
            &s(&regress_out),
            "0",
            "--json"
        ])
        .status
        .code(),
        Some(0)
    );
    fs::remove_dir_all(root).unwrap();
}
