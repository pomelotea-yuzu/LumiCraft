use std::process::ExitCode;

use lumicraft_core::{
    Backend, Domain, ENGINE_VERSION, ParamKey, ParamSet, ParamValue, Pipeline, RenderCtx,
    SourceKind, backend::cpu::CpuBackend, pipeline::ExposureEffect,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("version") => {
            println!("lumicraft {ENGINE_VERSION}");
            ExitCode::SUCCESS
        }
        Some("plan") => plan(),
        Some(other) => {
            eprintln!("unknown command: {other}");
            eprintln!("usage: lumicraft [version|plan]");
            ExitCode::FAILURE
        }
    }
}

/// 跑一遍"参数 → op 列表 → CPU 后端"链路，验证骨架闭环。
fn plan() -> ExitCode {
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
