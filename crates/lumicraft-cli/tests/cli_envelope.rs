//! V4-23 任务 1.1–1.2：帮助、参数合同、JSON 信封与退出编码。

#![allow(clippy::unwrap_used, reason = "CLI 契约测试按退出码与输出逐项断言")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_lumicraft");

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v423-{tag}-{nanos}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_str(stdout(output).trim())
        .unwrap_or_else(|e| panic!("stdout 必须是单个 JSON 对象: {e}\n{}", stdout(output)))
}

fn write_png(path: &Path) {
    let (w, h) = (24u32, 16u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[
                u8::try_from((x * 7) % 256).unwrap(),
                u8::try_from((y * 11) % 256).unwrap(),
                u8::try_from((x + y) % 256).unwrap(),
                255,
            ]);
        }
    }
    let bytes = lumicraft_io::encode_png(&lumicraft_io::Srgb8 {
        width: w,
        height: h,
        rgba,
        opaque: true,
    })
    .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn help_is_available_at_every_level_and_returns_ok() {
    let cases: &[&[&str]] = &[
        &["--help"],
        &["-h"],
        &["--json", "--help"],
        &["version", "--help"],
        &["plan", "-h"],
        &["regress", "--json", "--help"],
        &["archive", "--help"],
        &["archive", "photos", "--help"],
        &["archive", "versions", "--help"],
        &["archive", "presets", "--help"],
        &["export", "--help"],
    ];
    for args in cases {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0), "帮助应成功: {args:?}");
        assert!(stdout(&out).contains("用法"), "缺少人读帮助: {args:?}");
        if args.contains(&"--json") {
            let parsed = json(&out);
            assert_eq!(parsed["schemaVersion"], 1);
            assert_eq!(parsed["status"], "ok");
            assert!(parsed["result"]["usage"].is_string());
        }
    }
    let top = stdout(&run(&["--help"]));
    for needle in [
        "archive photos",
        "archive versions",
        "archive presets",
        "export",
        "--dry-run",
        "退出码",
    ] {
        assert!(top.contains(needle), "顶层帮助缺少 {needle}");
    }
}

#[test]
fn invalid_requests_return_code_two_with_envelope() {
    let cases: &[&[&str]] = &[
        &["unknown", "--json"],
        &["archive", "bogus", "--json"],
        &["version", "--json", "extra"],
        &["plan", "extra", "--json"],
        &["export", "--format", "png", "--format", "jpeg", "--json"],
        &["export", "--out-dir"],
        &["regress", "only-one", "--json"],
    ];
    for args in cases {
        let out = run(args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "应返回 invalid_request: {args:?}"
        );
        if !args.contains(&"--json") || args == &["export", "--out-dir"] {
            assert!(!stderr(&out).trim().is_empty(), "诊断应走 stderr");
            continue;
        }
        let parsed = json(&out);
        assert_eq!(parsed["schemaVersion"], 1);
        assert_eq!(parsed["status"], "invalid_request");
        assert!(parsed["error"]["code"].is_string());
        assert!(parsed["error"]["message"].is_string());
        assert!(!stderr(&out).trim().is_empty(), "诊断应走 stderr");
    }
    let unknown = json(&run(&["unknown", "--json"]));
    assert_eq!(unknown["command"], serde_json::Value::Null);
}

#[test]
fn double_dash_keeps_literal_positional_and_accepts_spaced_names() {
    let root = temp_dir("space");
    let name = "我的 照片 --help.png";
    let source = root.join(name);
    write_png(&source);
    let out_dir = root.join("输出 目录");
    let source_s = source.to_string_lossy().to_string();
    let out_s = out_dir.to_string_lossy().to_string();

    let out = run(&["regress", "--json", "--", &source_s, &out_s, "0"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let parsed = json(&out);
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["result"]["maxCodeDiff"], 0);
    assert_eq!(
        std::path::Path::new(parsed["result"]["published"].as_str().unwrap()),
        out_dir.join("我的 照片 --help-full.png")
    );

    // --help 在 -- 后是输入路径，不触发帮助
    let literal = run(&["regress", "--", "--help", &out_s, "0"]);
    assert_eq!(literal.status.code(), Some(1), "缺失输入应作为运行失败");
    assert!(
        stderr(&literal).contains("输入无法读取"),
        "{}",
        stderr(&literal)
    );

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn version_plan_regress_return_structured_json() {
    let root = temp_dir("diag");
    let source = root.join("sample.png");
    write_png(&source);
    let source_s = source.to_string_lossy().to_string();

    let version = run(&["version", "--json"]);
    assert_eq!(version.status.code(), Some(0));
    let v = json(&version);
    assert_eq!(v["schemaVersion"], 1);
    assert_eq!(v["command"], "version");
    assert_eq!(v["status"], "ok");
    assert_eq!(v["application"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["engine"]["version"], lumicraft_core::ENGINE_VERSION);
    assert_eq!(v["appVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["engineVersion"], lumicraft_core::ENGINE_VERSION);

    let plan = run(&["plan", "--json"]);
    assert_eq!(plan.status.code(), Some(0));
    let p = json(&plan);
    assert_eq!(p["status"], "ok");
    assert_eq!(p["result"]["diagnostic"], "ok");
    assert_eq!(p["result"]["backend"], "cpu");
    assert_eq!(p["result"]["output"]["width"], 64);
    assert_eq!(p["result"]["output"]["height"], 64);

    let default_out = root.join("default");
    let zero_out = root.join("zero");
    let default_s = default_out.to_string_lossy().to_string();
    let zero_s = zero_out.to_string_lossy().to_string();
    let a = run(&["regress", "--json", &source_s, &default_s]);
    let b = run(&["regress", "--json", &source_s, &zero_s, "0"]);
    assert_eq!(a.status.code(), Some(0), "{}", stderr(&a));
    assert_eq!(b.status.code(), Some(0), "{}", stderr(&b));
    let ja = json(&a);
    let jb = json(&b);
    assert_eq!(ja["status"], "ok");
    assert_eq!(jb["status"], "ok");
    assert_eq!(ja["result"]["diagnostic"], "ok");
    assert!(ja["result"]["publication"]["dirIdentity"].is_string());
    assert_eq!(
        ja["result"]["publishedBytes"],
        jb["result"]["publishedBytes"]
    );
    assert_eq!(
        std::fs::read(ja["result"]["published"].as_str().unwrap()).unwrap(),
        std::fs::read(jb["result"]["published"].as_str().unwrap()).unwrap(),
        "省略 EV 与显式 0 应产出相同成片"
    );

    // EV 非法：请求非法、不创建输出目录，也不认领既有同名文件。
    let bad_out = root.join("bad");
    let bad_s = bad_out.to_string_lossy().to_string();
    for raw in ["invalid", "NaN", "inf", "6", "-5.1"] {
        let out = run(&["regress", "--json", &source_s, &bad_s, raw]);
        assert_eq!(out.status.code(), Some(2), "{raw} 应返回 invalid_request");
        let parsed = json(&out);
        assert_eq!(parsed["status"], "invalid_request");
        assert!(
            parsed["error"]["code"]
                .as_str()
                .unwrap()
                .starts_with("param.")
        );
        assert!(!bad_out.exists(), "{raw} 失败路径不得创建输出目录");
    }

    // 同名占用：发布前失败，不认领既有文件。
    let occupied = root.join("occupied");
    std::fs::create_dir_all(&occupied).unwrap();
    let existing = occupied.join("sample-full.png");
    std::fs::write(&existing, b"pre-existing").unwrap();
    let dup = run(&[
        "regress",
        "--json",
        &source_s,
        occupied.to_string_lossy().as_ref(),
    ]);
    assert_eq!(dup.status.code(), Some(1));
    let jd = json(&dup);
    assert_eq!(jd["status"], "failed");
    assert_eq!(jd["error"]["code"], "regress.publish_failed");
    assert!(
        jd["result"]["publication"].is_null(),
        "发布前失败不得认领成片"
    );
    assert_eq!(std::fs::read(&existing).unwrap(), b"pre-existing");

    std::fs::remove_dir_all(root).unwrap();
}
