//! `LumiCraft` 命令行入口：诊断、档库只读查询与批量出片（V4-23）。

#![allow(
    dead_code,
    reason = "V4-23 分阶段实现，公共解析与信封助手供后续命令使用"
)]
#![allow(
    clippy::missing_errors_doc,
    reason = "二进制入口的内部辅助不对外暴露 Rust API"
)]

mod args;
mod config;
mod diagnostics;
mod envelope;
mod export;
mod help;
mod queries;

use std::process::ExitCode;

use args::parse;
use envelope::{Envelope, Outcome, Status, emit};

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let json_mode = raw.iter().any(|a| a == "--json");
    let parsed = match parse(&raw) {
        Ok(parsed) => parsed,
        Err(error) => {
            let message = format!("参数错误: {}\n{}", error.message, help::TOP);
            let diagnostics = format!("参数错误: {}\n", error.message);
            let envelope = Envelope::new(None, Status::InvalidRequest, None, Some(error));
            return emit(json_mode, &envelope, &message, &diagnostics);
        }
    };
    if parsed.help {
        let text = help::help_text(parsed.command);
        let envelope = Envelope::new(
            parsed.command,
            Status::Ok,
            if json_mode {
                Some(help::help_json(parsed.command))
            } else {
                None
            },
            None,
        );
        return emit(json_mode, &envelope, &text, "");
    }
    let command = parsed.command;
    let outcome: Outcome = match command {
        None | Some("version") => diagnostics::version(json_mode),
        Some("plan") => diagnostics::plan(json_mode),
        Some("regress") => diagnostics::regress(&parsed),
        Some("archive photos" | "archive versions" | "archive presets") => queries::run(&parsed),
        Some("export") => export::run(&parsed),
        _ => Outcome::invalid("command.unknown", "未知命令"),
    };
    let mut human = outcome.human.clone();
    let mut diagnostics = outcome.diagnostics.clone();
    if let Some(error) = &outcome.error {
        let prefix = if outcome.status == Status::InvalidRequest {
            "参数错误"
        } else {
            "错误"
        };
        let line = format!("{prefix}: {}\n", error.message);
        if !diagnostics.contains(&error.message) {
            diagnostics.push_str(&line);
        }
        if outcome.status == Status::InvalidRequest {
            human = format!("{line}{human}");
        }
    }
    emit(
        json_mode,
        &outcome.into_envelope(command),
        &human,
        &diagnostics,
    )
}
