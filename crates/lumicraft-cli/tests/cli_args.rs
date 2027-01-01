//! FIX10 · 任务22：CLI 参数校验、帮助与机器可读版本契约。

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
        "lumicraft-cli-fix10-{tag}-{nanos}-{}",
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
fn help_and_version_are_machine_readable_and_distinguish_app_and_engine() {
    let help = run(&["--help"]);
    assert!(help.status.success(), "退出码: {:?}", help.status);
    let out = stdout(&help);
    for needle in ["lumicraft", "version", "--json", "plan", "regress", "EV"] {
        assert!(out.contains(needle), "帮助缺少 {needle}: {out}");
    }
    assert_eq!(stderr(&help).trim(), "");

    let json_out = run(&["version", "--json"]);
    assert!(json_out.status.success());
    let parsed: serde_json::Value =
        serde_json::from_str(stdout(&json_out).trim()).expect("version --json 必须是可解析 JSON");
    assert_eq!(parsed["application"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(parsed["engine"]["version"], lumicraft_core::ENGINE_VERSION);
    assert_eq!(parsed["appVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(parsed["engineVersion"], lumicraft_core::ENGINE_VERSION);
    assert_ne!(
        parsed["application"]["version"], parsed["engine"]["version"],
        "应用版本与引擎版本须区分"
    );

    let plain = run(&["version"]);
    assert!(plain.status.success());
    let text = stdout(&plain);
    assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
    assert!(text.contains(lumicraft_core::ENGINE_VERSION), "{text}");

    let extra = run(&["version", "--json", "extra"]);
    assert_eq!(
        extra.status.code(),
        Some(2),
        "多余参数必须返回 invalid_request"
    );
    assert!(stderr(&extra).contains("参数错误"));
    let extra_json: serde_json::Value =
        serde_json::from_str(stdout(&extra).trim()).expect("JSON 参数错误须返回统一信封");
    assert_eq!(extra_json["schemaVersion"], 1);
    assert_eq!(extra_json["status"], "invalid_request");
    assert_eq!(extra_json["error"]["code"], "argument.extra");

    let plan_extra = run(&["plan", "extra"]);
    assert!(!plan_extra.status.success());
    assert!(stderr(&plan_extra).contains("参数错误"));
}

#[test]
fn regress_validates_ev_and_args_before_any_output() {
    let root = temp_dir("invalid");
    let source = root.join("input.png");
    write_png(&source);
    let source_s = source.to_string_lossy().to_string();

    let cases: [(&[&str], &str); 6] = [
        (&["invalid"], "EV 无法解析"),
        (&["NaN"], "有限数"),
        (&["inf"], "有限数"),
        (&["6"], "超出规格"),
        (&["-5.1"], "超出规格"),
        (&["0", "extra"], "多余参数"),
    ];
    for (index, (tail, expected_error)) in cases.into_iter().enumerate() {
        let out_dir = root.join(format!("out-bad-{index}"));
        let out_s = out_dir.to_string_lossy().to_string();
        let mut args = vec!["regress", source_s.as_str(), out_s.as_str()];
        args.extend_from_slice(tail);
        let result = run(&args);
        assert!(!result.status.success(), "{tail:?} 应非零退出");
        assert!(
            stderr(&result).contains(expected_error),
            "{tail:?} 错误说明不足: {}",
            stderr(&result)
        );
        assert!(stdout(&result).is_empty(), "{tail:?} 失败路径不得输出报告");
        assert!(!out_dir.exists(), "{tail:?} 失败路径不得创建输出目录或成片");
    }

    // 缺少参数也在创建输出目录前拒绝。
    let missing_args = run(&["regress", source_s.as_str()]);
    assert!(!missing_args.status.success());
    assert!(stderr(&missing_args).contains("缺少输入"));
    // 输入缺失也在创建输出目录前拒绝。
    let missing_out = root.join("out-missing");
    let missing = run(&[
        "regress",
        root.join("missing.png").to_string_lossy().as_ref(),
        missing_out.to_string_lossy().as_ref(),
    ]);
    assert!(!missing.status.success());
    assert!(!missing_out.exists(), "输入读取失败不得留下输出目录");

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn regress_defaults_omitted_ev_and_accepts_explicit_valid_values() {
    let root = temp_dir("valid");
    let source = root.join("sample.png");
    write_png(&source);
    let source_s = source.to_string_lossy().to_string();

    // 省略 EV：默认 0，成功输出成片与报告。
    let omitted_out = root.join("out-default");
    let omitted = run(&["regress", &source_s, omitted_out.to_string_lossy().as_ref()]);
    assert!(
        omitted.status.success(),
        "省略 EV 应成功: {}",
        stderr(&omitted)
    );
    assert!(stdout(&omitted).contains("max code diff"));
    let omitted_png = omitted_out.join("sample-full.png");
    assert!(omitted_png.exists(), "省略 EV 应生成回归成片");

    // 显式合法零与省略等价。
    let zero_out = root.join("out-zero");
    let zero = run(&[
        "regress",
        &source_s,
        zero_out.to_string_lossy().as_ref(),
        "0",
    ]);
    assert!(zero.status.success(), "{}", stderr(&zero));
    assert_eq!(
        std::fs::read(zero_out.join("sample-full.png")).unwrap(),
        std::fs::read(&omitted_png).unwrap(),
        "显式 0 与省略 EV 应产生一致成片"
    );

    // 合法非零 EV 正常完成。
    let legal_out = root.join("out-legal");
    let legal = run(&[
        "regress",
        &source_s,
        legal_out.to_string_lossy().as_ref(),
        "1.5",
    ]);
    assert!(legal.status.success(), "{}", stderr(&legal));
    assert!(legal_out.join("sample-full.png").exists());
    assert_ne!(
        std::fs::read(legal_out.join("sample-full.png")).unwrap(),
        std::fs::read(&omitted_png).unwrap(),
        "显式 1.5 EV 应改变成片"
    );

    std::fs::remove_dir_all(root).unwrap();
}
