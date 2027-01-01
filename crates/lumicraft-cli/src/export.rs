//! 出片预检与执行（V4-23 任务 2.2–3.4）。

use std::fmt::Write as _;

use lumicraft_service::cli_archive::{ReadOnlyArchive, ReadOnlyError};
use lumicraft_service::cli_export::{
    CliBatchResult, CliExportRequest, CliFailure, CliInputItem, CliInputSource, CliPlanRow,
    CliSummary, ExternalLut, RowState, execute_rows, plan_rows,
};
use lumicraft_service::export::OutputFormat;
use serde_json::{Value, json};

use crate::args::Parsed;
use crate::config::{EffectiveOptions, resolve};
use crate::envelope::{ErrorBody, Outcome, Status};

#[allow(
    clippy::result_large_err,
    reason = "Outcome 统一承载信封与退出码，CLI 入口不另设错误包装层"
)]
fn build_request(options: &EffectiveOptions) -> Result<CliExportRequest, Outcome> {
    let archive = match &options.archive {
        Some(path) => Some(ReadOnlyArchive::open(path).map_err(|error| read_only_failure(&error))?),
        None => None,
    };
    let preset = match (&options.preset, &archive) {
        (Some(id), Some(archive)) => Some(
            archive
                .load_preset(id)
                .map_err(|error| read_only_failure(&error))?,
        ),
        (Some(_), None) => {
            return Err(Outcome::invalid(
                "option.missing",
                "使用 --preset 必须指定 --archive",
            ));
        }
        _ => None,
    };
    let external_lut = match &options.lut {
        Some(path) => Some(
            ExternalLut::load(path).map_err(|error| Outcome::invalid(error.code, error.message))?,
        ),
        None => None,
    };
    let mut request = CliExportRequest {
        out_dir: options.out_dir.clone().unwrap_or_default(),
        format: if options.format == "jpeg" {
            OutputFormat::Jpeg
        } else {
            OutputFormat::Png
        },
        long_edge: options.long_edge,
        preset,
        external_lut,
        set: options.set.clone(),
        sources: options.sources.clone(),
        items: Vec::new(),
        archive,
    };
    request.items = build_items(options, request.archive.as_ref());
    Ok(request)
}

pub fn run(parsed: &Parsed) -> Outcome {
    let options = match resolve(parsed) {
        Ok(options) => options,
        Err(outcome) => return outcome,
    };
    let json_mode = parsed.json;
    let dry_run = parsed.has_flag("--dry-run");
    let request = match build_request(&options) {
        Ok(request) => request,
        Err(outcome) => return outcome,
    };
    let prepared = match plan_rows(&request) {
        Ok(prepared) => prepared,
        Err(error) => return Outcome::failed(error.code, error.message),
    };
    let plan_summary = summary_of(&prepared.iter().map(|p| p.plan.clone()).collect::<Vec<_>>());
    let plan_rows_json: Vec<Value> = prepared
        .iter()
        .map(|p| serde_json::to_value(&p.plan).unwrap_or(Value::Null))
        .collect();
    if dry_run {
        let status = if plan_summary.ready == 0 {
            Status::Failed
        } else if plan_summary.blocked > 0 {
            Status::Partial
        } else {
            Status::Ok
        };
        let error = (status == Status::Failed)
            .then(|| ErrorBody::new("export.preflight_blocked", "预检没有可继续项"));
        let human = human_plan(
            &prepared.iter().map(|p| p.plan.clone()).collect::<Vec<_>>(),
            None,
        );
        return finish(
            json_mode,
            command_result(
                &options,
                &plan_rows_json,
                None,
                &plan_summary,
                lumicraft_io::dir_fs::DirHandle::open(&request.out_dir)
                    .ok()
                    .map(|d| d.identity().as_string())
                    .as_deref(),
                request.out_dir.to_string_lossy().as_ref(),
            ),
            status,
            error,
            human,
        );
    }
    let batch = match execute_rows(&request, prepared) {
        Ok(batch) => batch,
        Err(error) => return Outcome::failed(error.code, error.message),
    };
    let (status, error) = final_state(&batch);
    let rows = combined_rows(&batch);
    let human = human_plan(&batch.rows, Some(&batch));
    finish(
        json_mode,
        command_result(
            &options,
            &rows,
            Some(&batch),
            &batch.summary,
            batch.dir_identity.as_deref(),
            request.out_dir.to_string_lossy().as_ref(),
        ),
        status,
        error,
        human,
    )
}

fn command_result(
    options: &EffectiveOptions,
    rows: &[Value],
    batch: Option<&CliBatchResult>,
    summary: &CliSummary,
    dir_identity: Option<&str>,
    out_dir: &str,
) -> Value {
    json!({
        "effectiveOptions": options.json(),
        "rows": rows,
        "summary": summary,
        "outDir": out_dir,
        "dirIdentity": dir_identity,
        "globalError": batch.and_then(|b| b.global_error.clone()),
    })
}

fn finish(
    json_mode: bool,
    result: Value,
    status: Status,
    error: Option<ErrorBody>,
    human: String,
) -> Outcome {
    Outcome {
        status,
        result: Some(result),
        error,
        human: if json_mode {
            String::new()
        } else {
            human.clone()
        },
        diagnostics: if json_mode { human } else { String::new() },
        extra: Vec::new(),
    }
}

fn read_only_failure(error: &ReadOnlyError) -> Outcome {
    let status = if matches!(error, ReadOnlyError::Invalid(_)) {
        Status::InvalidRequest
    } else {
        Status::Failed
    };
    Outcome {
        status,
        result: None,
        error: Some(ErrorBody::new(error.code(), error.to_string())),
        human: String::new(),
        diagnostics: String::new(),
        extra: Vec::new(),
    }
}

fn build_items(options: &EffectiveOptions, archive: Option<&ReadOnlyArchive>) -> Vec<CliInputItem> {
    if !options.inputs.is_empty() {
        return options
            .inputs
            .iter()
            .map(|path| CliInputItem {
                selector: path.to_string_lossy().to_string(),
                source: CliInputSource::File(path.clone()),
            })
            .collect();
    }
    options
        .saved
        .iter()
        .map(|selector| {
            let source = match archive {
                Some(archive) => match archive.resolve_selector(selector) {
                    Ok(resolved) => CliInputSource::Saved(resolved),
                    Err(error) => CliInputSource::Blocked(CliFailure::new(
                        error.code(),
                        error.to_string(),
                        false,
                    )),
                },
                None => CliInputSource::Blocked(CliFailure::new(
                    "option.missing",
                    "使用 --saved 必须显式指定 --archive".into(),
                    false,
                )),
            };
            CliInputItem {
                selector: selector.clone(),
                source,
            }
        })
        .collect()
}

fn summary_of(rows: &[CliPlanRow]) -> CliSummary {
    let mut summary = CliSummary::default();
    for row in rows {
        match row.state {
            RowState::Ready => summary.ready += 1,
            RowState::Blocked => summary.blocked += 1,
            RowState::Published => summary.published += 1,
            RowState::Failed => summary.failed += 1,
            RowState::NotAttempted => summary.not_attempted += 1,
        }
    }
    summary
}

fn final_state(batch: &CliBatchResult) -> (Status, Option<ErrorBody>) {
    let status = status_of(batch);
    let error = match status {
        Status::Ok => None,
        Status::Partial => batch.global_error.as_ref().map(|e| {
            ErrorBody::new(e.code.clone(), e.message.clone()).with_details(json!({
                "published": batch.summary.published,
                "failed": batch.summary.failed,
                "notAttempted": batch.summary.not_attempted,
            }))
        }),
        _ => {
            let first = batch
                .rows
                .iter()
                .zip(batch.outcomes.iter())
                .find_map(|(plan, outcome)| outcome.reason.as_ref().or(plan.reason.as_ref()))
                .or(batch.global_error.as_ref());
            let (code, message) = first.map_or(
                ("export.batch_failed", "导出批次没有可发布项".to_string()),
                |r| (r.code.as_str(), r.message.clone()),
            );
            Some(ErrorBody::new(code, message).with_details(json!({
                "published": batch.summary.published,
                "failed": batch.summary.failed,
                "blocked": batch.summary.blocked,
                "notAttempted": batch.summary.not_attempted,
            })))
        }
    };
    (status, error)
}

fn status_of(batch: &CliBatchResult) -> Status {
    if batch.global_error.is_some() {
        return if batch.summary.published > 0 {
            Status::Partial
        } else {
            Status::Failed
        };
    }
    let unfinished = batch.summary.failed + batch.summary.blocked + batch.summary.not_attempted;
    if batch.summary.published == 0 {
        Status::Failed
    } else if unfinished > 0 {
        Status::Partial
    } else {
        Status::Ok
    }
}

fn combined_rows(batch: &CliBatchResult) -> Vec<Value> {
    batch
        .rows
        .iter()
        .zip(batch.outcomes.iter())
        .map(|(plan, outcome)| {
            json!({
                "index": plan.index,
                "selector": plan.selector,
                "plan": plan,
                "outcome": outcome,
            })
        })
        .collect()
}

fn human_plan(rows: &[CliPlanRow], batch: Option<&CliBatchResult>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "出片计划（{} 项）:", rows.len());
    for (index, row) in rows.iter().enumerate() {
        let target = row.target.as_deref().unwrap_or("-");
        let state = match row.state {
            RowState::Ready => "ready",
            RowState::Blocked => "blocked",
            RowState::Published => "published",
            RowState::Failed => "failed",
            RowState::NotAttempted => "not_attempted",
        };
        let _ = writeln!(
            out,
            "  [{}] {} -> {}  {state}",
            row.index, row.selector, target
        );
        if let Some(reason) = &row.reason {
            let _ = writeln!(out, "        阻断: {} ({})", reason.message, reason.code);
        }
        if let Some(batch) = batch
            && let Some(outcome) = batch.outcomes.get(index)
            && let Some(reason) = &outcome.reason
        {
            let _ = writeln!(out, "        结果: {} ({})", reason.message, reason.code);
        }
        if let Some(batch) = batch
            && let Some(outcome) = batch.outcomes.get(index)
            && let Some(path) = &outcome.published
        {
            let _ = writeln!(
                out,
                "        已发布: {} ({} bytes)",
                path,
                outcome.published_bytes.unwrap_or(0)
            );
        }
    }
    if let Some(batch) = batch
        && let Some(error) = &batch.global_error
    {
        let _ = writeln!(out, "批次阻断: {} ({})", error.message, error.code);
    }
    out
}
