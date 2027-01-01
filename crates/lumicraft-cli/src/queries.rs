//! 档库只读查询命令：photos / versions / presets（V4-23 任务 2.1）。

use std::fmt::Write as _;
use std::path::Path;

use lumicraft_service::cli_archive::{
    CliPhotoRow, CliPresetRow, CliVersionRow, ReadOnlyArchive, ReadOnlyError,
};
use serde_json::{Value, json};

use crate::args::Parsed;
use crate::envelope::{ErrorBody, Outcome, Status};

pub const DEFAULT_PAGE_SIZE: usize = 100;
pub const MAX_PAGE_SIZE: usize = 1000;

pub fn run(parsed: &Parsed) -> Outcome {
    let Some(archive_arg) = parsed.single("--archive") else {
        return Outcome::invalid(
            "option.missing",
            format!(
                "{} 需要 --archive <工作区目录>",
                parsed.command.unwrap_or("archive")
            ),
        );
    };
    let archive = match ReadOnlyArchive::open(Path::new(archive_arg)) {
        Ok(archive) => archive,
        Err(error) => return failure(&error),
    };
    match parsed.command {
        Some("archive photos") => photos(&archive, parsed),
        Some("archive versions") => versions(&archive, parsed),
        Some("archive presets") => presets(&archive),
        _ => Outcome::invalid("command.unknown", "未知 archive 子命令"),
    }
}

fn failure(error: &ReadOnlyError) -> Outcome {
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

fn identity_json(archive: &ReadOnlyArchive) -> Value {
    let identity = archive.identity();
    json!({
        "generation": identity.generation,
        "fileIdentity": identity.file_identity,
    })
}

fn photos(archive: &ReadOnlyArchive, parsed: &Parsed) -> Outcome {
    let after = match parsed.single("--after") {
        Some(raw) => match raw.parse::<i64>() {
            Ok(v) if v >= 0 => Some(v),
            _ => return Outcome::invalid("option.invalid", format!("--after 需要非负整数: {raw}")),
        },
        None => None,
    };
    let limit = match parsed.single("--limit") {
        Some(raw) => match raw.parse::<usize>() {
            Ok(v) if (1..=MAX_PAGE_SIZE).contains(&v) => v,
            _ => {
                return Outcome::invalid(
                    "option.invalid",
                    format!("--limit 需要 1..={MAX_PAGE_SIZE} 的整数: {raw}"),
                );
            }
        },
        None => DEFAULT_PAGE_SIZE,
    };
    let rows = match archive.photos(after, limit) {
        Ok(rows) => rows,
        Err(error) => return failure(&error),
    };
    let next_after = (rows.len() == limit)
        .then(|| rows.last().map(|row| row.source_id))
        .flatten();
    let result = json!({
        "archiveIdentity": identity_json(archive),
        "photos": rows.iter().map(photo_json).collect::<Vec<_>>(),
        "nextAfter": next_after,
        "limit": limit,
    });
    let mut human = String::new();
    for row in &rows {
        let path = row.source_path.as_deref().unwrap_or("<非 UTF-8 路径>");
        let _ = writeln!(
            human,
            "{}  {}  rev={}  token={}  variant={}",
            row.source_id, path, row.revision, row.revision_token, row.current_variant_id
        );
    }
    if rows.is_empty() {
        human.push_str("（没有已提交照片）\n");
    }
    Outcome {
        status: Status::Ok,
        result: Some(result),
        error: None,
        human,
        diagnostics: String::new(),
        extra: Vec::new(),
    }
}

fn photo_json(row: &CliPhotoRow) -> Value {
    json!({
        "sourceId": row.source_id,
        "fileName": row.file_name,
        "sourcePath": row.source_path,
        "pathUtf8": row.path_utf8,
        "currentVariantId": row.current_variant_id,
        "revision": row.revision,
        "revisionToken": row.revision_token,
        "updatedAt": row.updated_at,
    })
}

fn versions(archive: &ReadOnlyArchive, parsed: &Parsed) -> Outcome {
    let Some(raw) = parsed.single("--photo") else {
        return Outcome::invalid(
            "option.missing",
            "archive versions 需要 --photo <source-id>",
        );
    };
    let Ok(source_id) = raw.parse::<i64>() else {
        return Outcome::invalid("option.invalid", format!("--photo 需要照片 ID: {raw}"));
    };
    let rows: Vec<CliVersionRow> = match archive.versions(source_id) {
        Ok(rows) => rows,
        Err(error) => return failure(&error),
    };
    let result = json!({
        "archiveIdentity": identity_json(archive),
        "sourceId": source_id,
        "versions": rows.iter().map(version_json).collect::<Vec<_>>(),
    });
    let mut human = String::new();
    for row in &rows {
        let _ = writeln!(
            human,
            "{}:{}  {}  rev={}  token={}{}",
            row.source_id,
            row.variant_id,
            row.variant_name,
            row.revision,
            row.revision_token,
            if row.current { "  [当前]" } else { "" }
        );
    }
    if rows.is_empty() {
        human.push_str("（该照片没有已提交版本）\n");
    }
    Outcome {
        status: Status::Ok,
        result: Some(result),
        error: None,
        human,
        diagnostics: String::new(),
        extra: Vec::new(),
    }
}

fn version_json(row: &CliVersionRow) -> Value {
    json!({
        "sourceId": row.source_id,
        "variantId": row.variant_id,
        "variantName": row.variant_name,
        "revision": row.revision,
        "revisionToken": row.revision_token,
        "current": row.current,
        "updatedAt": row.updated_at,
    })
}

fn presets(archive: &ReadOnlyArchive) -> Outcome {
    let rows: Vec<CliPresetRow> = match archive.presets() {
        Ok(rows) => rows,
        Err(error) => return failure(&error),
    };
    let result = json!({
        "archiveIdentity": identity_json(archive),
        "presets": rows.iter().map(preset_json).collect::<Vec<_>>(),
    });
    let mut human = String::new();
    for row in &rows {
        let _ = writeln!(
            human,
            "{}  {}{}",
            row.id,
            row.name,
            row.reason.map_or(String::new(), |r| format!("  [{r}]"))
        );
    }
    if rows.is_empty() {
        human.push_str("（没有个人预设）\n");
    }
    Outcome {
        status: Status::Ok,
        result: Some(result),
        error: None,
        human,
        diagnostics: String::new(),
        extra: Vec::new(),
    }
}

fn preset_json(row: &CliPresetRow) -> Value {
    json!({
        "id": row.id,
        "name": row.name,
        "usable": row.usable,
        "reason": row.reason,
    })
}
