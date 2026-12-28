use std::process::ExitCode;

use lumicraft_core::{
    Backend, Domain, ENGINE_VERSION, ParamKey, ParamSet, ParamValue, Pipeline, RenderCtx,
    SourceKind, backend::cpu::CpuBackend, pipeline::ExposureEffect, spec_for,
};

const APP_NAME: &str = "lumicraft";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const ENGINE_NAME: &str = "lumicraft-core";

const USAGE: &str = "\
用法:
  lumicraft --help
  lumicraft version [--json]
  lumicraft plan
  lumicraft regress <输入> <输出目录> [EV]

命令:
  version    显示应用版本与成像引擎版本；--json 输出可解析的机器结果
  plan       运行一次最小成像参数计划
  regress    对一张输入执行闭环回归并输出报告与成片
             省略 EV 使用默认 0；显式 EV 必须在 -5..=5 且为有限数
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        None => version_text(),
        Some("version") => version(&args[1..]),
        Some("plan") => plan(&args[1..]),
        Some("regress") => regress(&args[1..]),
        Some(other) => {
            eprintln!("未知命令: {other}");
            eprint!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn version_text() -> ExitCode {
    println!("{APP_NAME} {APP_VERSION}");
    println!("engine {ENGINE_NAME} {ENGINE_VERSION}");
    ExitCode::SUCCESS
}

fn version(args: &[String]) -> ExitCode {
    match args {
        [] => version_text(),
        [flag] if flag == "--json" => {
            // 应用版本与成像引擎版本分开给出；字段稳定且保持可解析 JSON。
            println!(
                "{{\"application\":{{\"name\":\"{APP_NAME}\",\"version\":\"{APP_VERSION}\"}},\"engine\":{{\"name\":\"{ENGINE_NAME}\",\"version\":\"{ENGINE_VERSION}\"}},\"version\":\"{APP_VERSION}\",\"appVersion\":\"{APP_VERSION}\",\"engineVersion\":\"{ENGINE_VERSION}\"}}"
            );
            ExitCode::SUCCESS
        }
        [flag] if flag == "--help" || flag == "-h" => {
            println!("用法: lumicraft version [--json]");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("参数错误: version 只接受可选的 --json");
            eprintln!("用法: lumicraft version [--json]");
            ExitCode::FAILURE
        }
    }
}

/// 跑一遍"参数 → op 列表 → CPU 后端"链路，验证骨架闭环。
fn plan(args: &[String]) -> ExitCode {
    if args == ["--help"] || args == ["-h"] {
        println!("用法: lumicraft plan");
        return ExitCode::SUCCESS;
    }
    if !args.is_empty() {
        eprintln!("参数错误: plan 不接受额外参数");
        eprintln!("用法: lumicraft plan");
        return ExitCode::FAILURE;
    }
    // CLI 也只能经校验入口写参数：与桌面共用同一套规格，不开第二道门
    let exposure = ParamKey::new(Domain::Exposure, "ev");
    let mut params = ParamSet::new();
    if let Err(err) = params.insert(&exposure, ParamValue::F32(1.5), SourceKind::Ordinary) {
        eprintln!("param rejected: {err}");
        return ExitCode::FAILURE;
    }

    let ctx = RenderCtx {
        width: 64,
        height: 64,
    };
    let mut pipeline = Pipeline::new();
    pipeline.push(ExposureEffect);

    let ops = match pipeline.build_ops(&ctx, &params) {
        Ok(ops) => ops,
        Err(err) => {
            eprintln!("build ops failed: {err}");
            return ExitCode::FAILURE;
        }
    };
    println!("ops: {ops:?}");

    let mut backend = CpuBackend::new();
    match pipeline.run(
        &mut backend,
        &ctx,
        &params,
        lumicraft_core::Frame::empty(64, 64),
    ) {
        Ok(frame) => {
            println!(
                "backend={} executed={} out={}x{}",
                backend.name(),
                backend.executed(),
                frame.width,
                frame.height
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("run failed: {err}");
            ExitCode::FAILURE
        }
    }
}

/// 解析 regress 的 EV：省略用默认 0；显式值必须可解析、有限且在 Core 规格内。
fn parse_ev(raw: Option<&String>) -> Result<f32, String> {
    let Some(raw) = raw else {
        return Ok(0.0);
    };
    let value: f32 = raw
        .parse()
        .map_err(|_| format!("参数错误: EV 无法解析: {raw}"))?;
    if !value.is_finite() {
        return Err(format!("参数错误: EV 必须为有限数: {raw}"));
    }
    let key = ParamKey::new(Domain::Exposure, "ev");
    let spec = spec_for(&key).ok_or_else(|| "内部错误: 缺少 exposure.ev 规格".to_string())?;
    spec.validate(&ParamValue::F32(value), SourceKind::Ordinary)
        .map_err(|err| {
            format!(
                "参数错误: EV {raw} 超出规格（{}..={}）: {err}",
                spec.min, spec.max
            )
        })?;
    Ok(value)
}

/// 端到端回归入口（C03 任务 4.6）：同一源跑完闭环并输出可对账报告。
fn regress(args: &[String]) -> ExitCode {
    if args == ["--help"] || args == ["-h"] {
        println!("用法: lumicraft regress <输入> <输出目录> [EV]");
        return ExitCode::SUCCESS;
    }
    if args.len() > 3 {
        eprintln!("参数错误: regress 接受多余参数");
        eprintln!("用法: lumicraft regress <输入> <输出目录> [EV]");
        return ExitCode::FAILURE;
    }
    let (Some(source), Some(out_dir)) = (args.first(), args.get(1)) else {
        eprintln!("参数错误: 缺少输入或输出目录");
        eprintln!("用法: lumicraft regress <输入> <输出目录> [EV]");
        return ExitCode::FAILURE;
    };
    let ev = match parse_ev(args.get(2)) {
        Ok(ev) => ev,
        Err(message) => {
            eprintln!("{message}");
            eprintln!("用法: lumicraft regress <输入> <输出目录> [EV]");
            return ExitCode::FAILURE;
        }
    };
    let path = std::path::Path::new(source);
    // 参数与输入先在创建输出目录前核验：失败路径不产生任何回归输出。
    let input =
        match lumicraft_io::ReadOnlyInput::open(path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES) {
            Ok(input) => input,
            Err(error) => {
                eprintln!("回归失败: 输入无法读取: {error}");
                return ExitCode::FAILURE;
            }
        };
    let verified = lumicraft_io::VerifiedBytes::establish(input);
    if let Err(error) = lumicraft_io::inspect(&verified, &lumicraft_io::Limits::default()) {
        eprintln!("回归失败: 输入无法识别: {error}");
        return ExitCode::FAILURE;
    }
    let out = std::path::Path::new(out_dir);
    if let Err(e) = std::fs::create_dir_all(out) {
        eprintln!("输出目录建不出来: {e}");
        return ExitCode::FAILURE;
    }
    match lumicraft_io::regress::run_one(path, out, ev, true) {
        Ok(report) => {
            print!("{}", report.text());
            println!(
                "codec policy      {}",
                lumicraft_io::regress::codec_policy()
            );
            if report.max_code_diff > 1 || !report.alpha_exact {
                eprintln!("回归未过：无损门槛被突破");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("回归失败: {e}");
            ExitCode::FAILURE
        }
    }
}
