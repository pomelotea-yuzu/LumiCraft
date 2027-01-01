//! V4-23：顶层与子命令的统一解析。

use crate::envelope::ErrorBody;

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub name: &'static str,
    pub flags: &'static [&'static str],
    pub values: &'static [&'static str],
    pub multi: &'static [&'static str],
    pub min_positionals: usize,
    pub max_positionals: usize,
    pub missing_message: &'static str,
}

pub const VERSION: CommandSpec = CommandSpec {
    name: "version",
    flags: &[],
    values: &[],
    multi: &[],
    min_positionals: 0,
    max_positionals: 0,
    missing_message: "缺少参数",
};
pub const PLAN: CommandSpec = CommandSpec {
    name: "plan",
    flags: &[],
    values: &[],
    multi: &[],
    min_positionals: 0,
    max_positionals: 0,
    missing_message: "缺少参数",
};
pub const REGRESS: CommandSpec = CommandSpec {
    name: "regress",
    flags: &[],
    values: &[],
    multi: &[],
    min_positionals: 2,
    max_positionals: 3,
    missing_message: "缺少输入或输出目录",
};
pub const ARCHIVE_PHOTOS: CommandSpec = CommandSpec {
    name: "archive photos",
    flags: &[],
    values: &["--archive", "--after", "--limit"],
    multi: &[],
    min_positionals: 0,
    max_positionals: 0,
    missing_message: "缺少参数",
};
pub const ARCHIVE_VERSIONS: CommandSpec = CommandSpec {
    name: "archive versions",
    flags: &[],
    values: &["--archive", "--photo"],
    multi: &[],
    min_positionals: 0,
    max_positionals: 0,
    missing_message: "缺少参数",
};
pub const ARCHIVE_PRESETS: CommandSpec = CommandSpec {
    name: "archive presets",
    flags: &[],
    values: &["--archive"],
    multi: &[],
    min_positionals: 0,
    max_positionals: 0,
    missing_message: "缺少参数",
};
pub const EXPORT: CommandSpec = CommandSpec {
    name: "export",
    flags: &["--dry-run"],
    values: &[
        "--config",
        "--archive",
        "--preset",
        "--lut",
        "--out-dir",
        "--format",
        "--long-edge",
    ],
    multi: &["--input", "--saved", "--set"],
    min_positionals: 0,
    max_positionals: 0,
    missing_message: "缺少参数",
};

#[derive(Debug)]
pub struct Parsed {
    pub command: Option<&'static str>,
    pub unknown_command: Option<String>,
    pub json: bool,
    pub help: bool,
    pub flags: Vec<String>,
    pub values: Vec<(String, String)>,
    pub positionals: Vec<String>,
}

impl Parsed {
    #[must_use]
    pub fn single(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[must_use]
    pub fn many(&self, key: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[must_use]
    pub fn has_flag(&self, key: &str) -> bool {
        self.flags.iter().any(|f| f == key)
    }
}

/// 解析全局选项与命令。返回 `Err` 表示参数合同非法（退出码 2）。
///
/// --json 与 -h/--help 可在命令前或命令后给出；`--` 之后一律按实参处理。
pub fn parse(args: &[String]) -> Result<Parsed, ErrorBody> {
    let mut parsed = Parsed {
        command: None,
        unknown_command: None,
        json: false,
        help: false,
        flags: Vec::new(),
        values: Vec::new(),
        positionals: Vec::new(),
    };
    let mut idx = 0usize;
    while idx < args.len() {
        let token = args[idx].as_str();
        if token == "--json" {
            parsed.json = true;
            idx += 1;
            continue;
        }
        if token == "-h" || token == "--help" {
            parsed.help = true;
            idx += 1;
            continue;
        }
        if is_option_like(token) {
            return Err(ErrorBody::new(
                "option.unknown",
                format!("顶层未知选项: {token}"),
            ));
        }
        break;
    }
    if idx >= args.len() {
        return Ok(parsed);
    }
    let first = args[idx].as_str();
    let (spec, next_idx) = match first {
        "version" => (&VERSION, idx + 1),
        "plan" => (&PLAN, idx + 1),
        "regress" => (&REGRESS, idx + 1),
        "export" => (&EXPORT, idx + 1),
        "archive" => {
            let group = args.get(idx + 1).map(String::as_str);
            match group {
                Some("photos") => (&ARCHIVE_PHOTOS, idx + 2),
                Some("versions") => (&ARCHIVE_VERSIONS, idx + 2),
                Some("presets") => (&ARCHIVE_PRESETS, idx + 2),
                Some(flag) if flag == "--help" || flag == "-h" => {
                    parsed.help = true;
                    parsed.command = Some("archive");
                    return Ok(parsed);
                }
                Some(other) => {
                    return Err(ErrorBody::new(
                        "command.unknown",
                        format!("未知 archive 子命令: {other}"),
                    ));
                }
                _ => {
                    return Err(ErrorBody::new(
                        "command.missing_subcommand",
                        "archive 需要子命令: photos / versions / presets",
                    ));
                }
            }
        }
        other => {
            parsed.unknown_command = Some(other.to_owned());
            return Err(ErrorBody::new(
                "command.unknown",
                format!("未知命令: {other}"),
            ));
        }
    };
    parsed.command = Some(spec.name);
    parse_options(spec, &args[next_idx..], &mut parsed)?;
    Ok(parsed)
}

/// 负数字面量（-5.1 / -.5）是位置实参而不是选项，避免 `regress ... -5.1` 被误判。
fn is_option_like(token: &str) -> bool {
    if !token.starts_with('-') || token == "-" {
        return false;
    }
    !token[1..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || c == '.')
}

fn parse_options(
    spec: &CommandSpec,
    args: &[String],
    parsed: &mut Parsed,
) -> Result<(), ErrorBody> {
    let mut idx = 0usize;
    let mut after_double_dash = false;
    while idx < args.len() {
        let token = args[idx].as_str();
        if after_double_dash {
            parsed.positionals.push(token.to_owned());
            idx += 1;
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            idx += 1;
            continue;
        }
        if token == "--json" {
            parsed.json = true;
            idx += 1;
            continue;
        }
        if token == "-h" || token == "--help" {
            parsed.help = true;
            idx += 1;
            continue;
        }
        if is_option_like(token) {
            let (name, inline) = match token.split_once('=') {
                Some((k, v)) => (k, Some(v.to_owned())),
                None => (token, None),
            };
            if spec.flags.contains(&name) {
                if inline.is_some() {
                    return Err(ErrorBody::new(
                        "option.invalid",
                        format!("{name} 不接受赋值"),
                    ));
                }
                if parsed.flags.iter().any(|f| f == name) {
                    return Err(ErrorBody::new(
                        "option.duplicate",
                        format!("重复选项: {name}"),
                    ));
                }
                parsed.flags.push(name.to_owned());
                idx += 1;
                continue;
            }
            let is_value = spec.values.contains(&name);
            let is_multi = spec.multi.contains(&name);
            if !is_value && !is_multi {
                return Err(ErrorBody::new(
                    "option.unknown",
                    format!("{} 不接受选项: {name}", spec.name),
                ));
            }
            let value = if let Some(v) = inline {
                v
            } else {
                idx += 1;
                args.get(idx).cloned().ok_or_else(|| {
                    ErrorBody::new("option.missing_value", format!("{name} 缺少值"))
                })?
            };
            if !is_multi && parsed.values.iter().any(|(k, _)| k == name) {
                return Err(ErrorBody::new(
                    "option.duplicate",
                    format!("重复选项: {name}"),
                ));
            }
            parsed.values.push((name.to_owned(), value));
            idx += 1;
            continue;
        }
        if parsed.positionals.len() >= spec.max_positionals {
            return Err(ErrorBody::new(
                "argument.extra",
                format!("{} 收到多余参数: {token}", spec.name),
            ));
        }
        parsed.positionals.push(token.to_owned());
        idx += 1;
    }
    if !parsed.help && parsed.positionals.len() < spec.min_positionals {
        return Err(ErrorBody::new("argument.missing", spec.missing_message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parses_global_json_and_double_dash() {
        let p = parse(&v(&[
            "--json",
            "regress",
            "--",
            "--help",
            "./空间 with space/out",
            "0",
        ]))
        .unwrap();
        assert_eq!(p.command, Some("regress"));
        assert!(p.json);
        assert!(!p.help);
        assert_eq!(p.positionals, ["--help", "./空间 with space/out", "0"]);
    }

    #[test]
    fn rejects_unknown_and_duplicate_options() {
        let err = parse(&v(&["version", "--json", "extra"])).unwrap_err();
        assert_eq!(err.code, "argument.extra");
        let err = parse(&v(&["export", "--format", "png", "--format", "jpeg"])).unwrap_err();
        assert_eq!(err.code, "option.duplicate");
        let err = parse(&v(&["bogus"])).unwrap_err();
        assert_eq!(err.code, "command.unknown");
    }

    #[test]
    fn collects_repeatable_options_and_inline_values() {
        let p = parse(&v(&[
            "export",
            "--input=a.png",
            "--input",
            "-b.png",
            "--set",
            "exposure.ev=0",
            "--dry-run",
            "--json",
        ]))
        .unwrap();
        assert_eq!(p.many("--input"), ["a.png", "-b.png"]);
        assert_eq!(p.many("--set"), ["exposure.ev=0"]);
        assert!(p.has_flag("--dry-run"));
        assert!(p.json);
    }
}
