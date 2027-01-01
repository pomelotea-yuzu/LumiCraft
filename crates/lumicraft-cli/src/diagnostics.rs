//! version / plan / regress 的统一诊断结果。

use std::fmt::Write as _;
use std::path::Path;

use lumicraft_core::{
    Backend, Domain, ENGINE_VERSION, ParamKey, ParamSet, ParamValue, Pipeline, SourceKind,
    backend::cpu::CpuBackend, pipeline::ExposureEffect, spec_for,
};
use serde_json::{Value, json};

use crate::args::Parsed;
use crate::envelope::{ErrorBody, Outcome, Status};

const APP_NAME: &str = "lumicraft";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const ENGINE_NAME: &str = "lumicraft-core";

pub fn version_json_fields() -> Vec<(&'static str, Value)> {
    vec![
        (
            "application",
            json!({"name": APP_NAME, "version": APP_VERSION}),
        ),
        (
            "engine",
            json!({"name": ENGINE_NAME, "version": ENGINE_VERSION}),
        ),
        ("version", json!(APP_VERSION)),
        ("appVersion", json!(APP_VERSION)),
        ("engineVersion", json!(ENGINE_VERSION)),
    ]
}

pub fn version_text() -> String {
    format!("{APP_NAME} {APP_VERSION}\nengine {ENGINE_NAME} {ENGINE_VERSION}\n")
}

pub fn version(json_mode: bool) -> Outcome {
    let mut outcome = Outcome::ok(Value::Null);
    outcome.extra = version_json_fields();
    if !json_mode {
        outcome.human = version_text();
    }
    outcome
}

pub fn plan(json_mode: bool) -> Outcome {
    // CLI 也只能经校验入口写参数：与桌面共用同一套规格，不开第二道门
    let exposure = ParamKey::new(Domain::Exposure, "ev");
    let mut params = ParamSet::new();
    if let Err(err) = params.insert(&exposure, ParamValue::F32(1.5), SourceKind::Ordinary) {
        return Outcome::failed("param.invalid", format!("param rejected: {err}"));
    }
    let ctx = lumicraft_core::RenderCtx {
        width: 64,
        height: 64,
    };
    let mut pipeline = Pipeline::new();
    pipeline.push(ExposureEffect);
    let ops = match pipeline.build_ops(&ctx, &params) {
        Ok(ops) => ops,
        Err(err) => {
            return Outcome::failed("plan.compile_failed", format!("build ops failed: {err}"));
        }
    };
    let mut backend = CpuBackend::new();
    match pipeline.run(
        &mut backend,
        &ctx,
        &params,
        lumicraft_core::Frame::empty(64, 64),
    ) {
        Ok(frame) => {
            let ops_text = format!("{ops:?}");
            let result = json!({
                "diagnostic": "ok",
                "ops": ops_text,
                "backend": backend.name(),
                "executed": backend.executed(),
                "output": {"width": frame.width, "height": frame.height},
            });
            let mut outcome = Outcome::ok(result);
            if !json_mode {
                outcome.result = None;
                outcome.human = format!(
                    "ops: {ops_text}\nbackend={} executed={} out={}x{}\n",
                    backend.name(),
                    backend.executed(),
                    frame.width,
                    frame.height
                );
            }
            outcome
        }
        Err(err) => Outcome::failed("plan.run_failed", format!("run failed: {err}")),
    }
}

/// 解析 regress 的 EV：省略用默认 0；显式值必须可解析、有限且在 Core 规格内。
pub fn parse_ev(raw: Option<&str>) -> Result<f32, ErrorBody> {
    let Some(raw) = raw else {
        return Ok(0.0);
    };
    let value: f32 = raw
        .parse()
        .map_err(|_| ErrorBody::new("param.invalid", format!("参数错误: EV 无法解析: {raw}")))?;
    if !value.is_finite() {
        return Err(ErrorBody::new(
            "param.non_finite",
            format!("参数错误: EV 必须为有限数: {raw}"),
        ));
    }
    let key = ParamKey::new(Domain::Exposure, "ev");
    let spec = spec_for(&key).ok_or_else(|| {
        ErrorBody::new("internal.spec_missing", "内部错误: 缺少 exposure.ev 规格")
    })?;
    spec.validate(&ParamValue::F32(value), SourceKind::Ordinary)
        .map_err(|err| {
            ErrorBody::new(
                "param.out_of_range",
                format!(
                    "参数错误: EV {raw} 超出规格（{}..={}）: {err}",
                    spec.min, spec.max
                ),
            )
        })?;
    Ok(value)
}

#[allow(
    clippy::too_many_lines,
    reason = "回归命令按输入、发布、回读阶段顺序展开"
)]
pub fn regress(parsed: &Parsed) -> Outcome {
    let source = parsed.positionals[0].as_str();
    let out_dir = parsed.positionals[1].as_str();
    let ev = match parse_ev(parsed.positionals.get(2).map(String::as_str)) {
        Ok(ev) => ev,
        Err(error) => return Outcome::invalid(&error.code, error.message),
    };
    let path = Path::new(source);
    // 参数与输入先在创建输出目录前核验：失败路径不产生任何回归输出。
    let input =
        match lumicraft_io::ReadOnlyInput::open(path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES) {
            Ok(input) => input,
            Err(error) => {
                return Outcome::failed(
                    "regress.source_unreadable",
                    format!("回归失败: 输入无法读取: {error}"),
                );
            }
        };
    let verified = lumicraft_io::VerifiedBytes::establish(input);
    if let Err(error) = lumicraft_io::inspect(&verified, &lumicraft_io::Limits::default()) {
        return Outcome::failed(
            "regress.source_unrecognized",
            format!("回归失败: 输入无法识别: {error}"),
        );
    }
    let out = Path::new(out_dir);
    if let Err(error) = std::fs::create_dir_all(out) {
        return Outcome::failed("regress.output_dir", format!("输出目录建不出来: {error}"));
    }
    let run = lumicraft_io::regress::run_one_detailed(path, out, ev, true);
    let publication = run.publication.as_ref().map(|p| {
        json!({
            "path": p.path.to_string_lossy(),
            "bytes": p.bytes,
            "dirIdentity": p.dir_identity,
        })
    });
    let published_json = publication.clone().unwrap_or(Value::Null);
    match run.result {
        Ok(report) => {
            let mut result = report_json(&report);
            result["publication"] = published_json;
            result["codecPolicy"] = json!(lumicraft_io::regress::codec_policy());
            let within_gate = report.max_code_diff <= 1 && report.alpha_exact;
            let mut human = report.text();
            let _ = writeln!(
                human,
                "codec policy      {}",
                lumicraft_io::regress::codec_policy()
            );
            if parsed.json {
                human.clear();
            }
            if within_gate {
                Outcome {
                    status: Status::Ok,
                    result: Some(result),
                    error: None,
                    human,
                    diagnostics: String::new(),
                    extra: Vec::new(),
                }
            } else {
                Outcome {
                    status: Status::Failed,
                    result: Some(result),
                    error: Some(ErrorBody::new(
                        "regress.lossless_gate",
                        "回归未过：无损门槛被突破",
                    )),
                    human,
                    diagnostics: "回归未过：无损门槛被突破\n".into(),
                    extra: Vec::new(),
                }
            }
        }
        Err(error) => {
            let code = match error.stage() {
                lumicraft_io::Stage::Publish => "regress.publish_failed",
                lumicraft_io::Stage::Encode => "regress.readback_failed",
                _ => "regress.execution_failed",
            };
            let mut result = json!({
                "diagnostic": "failed",
                "publication": published_json,
            });
            if let Some(published_fact) = &run.publication {
                result["published"] = json!(published_fact.path.to_string_lossy());
                result["publishedBytes"] = json!(published_fact.bytes);
            }
            Outcome {
                status: Status::Failed,
                result: Some(result),
                error: Some(
                    ErrorBody::new(code, format!("回归失败: {error}"))
                        .with_details(json!({"stage": format!("{:?}", error.stage()), "code": format!("{:?}", error.code())})),
                ),
                human: String::new(),
                diagnostics: format!("回归失败: {error}\n"),
                extra: Vec::new(),
            }
        }
    }
}

fn report_json(report: &lumicraft_io::regress::Report) -> Value {
    json!({
        "diagnostic": "ok",
        "sourceLabel": report.source_label,
        "container": report.container,
        "effectiveSize": {"width": report.effective_size.0, "height": report.effective_size.1},
        "imagingId": report.imaging_id,
        "fullPlanId": report.full_plan_id,
        "regionPlanId": report.region_plan_id,
        "stages": report.stages,
        "published": report.published.to_string_lossy(),
        "publishedBytes": report.published_bytes,
        "redecodedSize": {"width": report.redecoded_size.0, "height": report.redecoded_size.1},
        "colorDeclaration": report.color_declaration,
        "orientationTag": report.orientation_tag,
        "anchors": report.anchors.iter().map(|a| json!({
            "label": a.label, "x": a.x, "y": a.y, "maxChannel": a.max_channel,
            "published": a.published, "frame": a.frame
        })).collect::<Vec<_>>(),
        "maxCodeDiff": report.max_code_diff,
        "alphaExact": report.alpha_exact,
    })
}
