//! V4-23：顶层与子命令帮助文本。

use serde_json::{Value, json};

pub const TOP: &str = "\
LumiCraft 命令行与脚本出片入口

用法:
  lumicraft [--json] [--help]
  lumicraft version [--json]
  lumicraft plan [--json]
  lumicraft regress <输入> <输出目录> [EV] [--json]
  lumicraft archive photos --archive <工作区目录> [--after <source-id>] [--limit <数量>] [--json]
  lumicraft archive versions --archive <工作区目录> --photo <source-id> [--json]
  lumicraft archive presets --archive <工作区目录> [--json]
  lumicraft export [--config <JSON>] [--archive <工作区目录>]
      [--input <文件> ... | --saved <source-id>[:<variant-id>[:<revision-token>]] ...]
      [--preset <id>] [--lut <.cube 文件>] [--set <key=JSON标量> ...]
      [--out-dir <目录>] [--format png|jpeg] [--long-edge <像素>] [--dry-run] [--json]

命令:
  version   显示应用版本与成像引擎版本
  plan      运行最小成像诊断（算子、后端与输出尺寸）
  regress   单张闭环回归，默认 EV 0，输出回读指标与成片
  archive   只读列出指定档库的照片、版本与个人预设
  export    预检或批量出片；--dry-run 只核对计划，不写出成片

公共选项:
  --json     stdout 输出单个 JSON 信封（schemaVersion: 1），人读诊断走 stderr
  -h, --help 显示帮助；可在命令前或命令后给出
  --          之后的实参按原样处理，例如 regress -- --help ./out 0

退出码:
  0 ok                 帮助、查询、诊断成功，或全部项通过/发布
  1 failed             诊断或查询受阻，或批次受阻且无成功项
  2 invalid_request    命令、选项、配置或规格非法，执行前结束
  3 partial            预检或导出存在可继续项与阻断项

示例:
  lumicraft version --json
  lumicraft archive photos --archive ./LumiCraft/workspace --json
  lumicraft export --archive ./LumiCraft/workspace --saved 42:version-id:token \\
      --out-dir ./out --dry-run --json
  lumicraft export --input ./a.png --input ./b.jpg --out-dir ./out --json
";

pub const VERSION: &str = "\
用法: lumicraft version [--json]
显示应用版本与成像引擎版本。--json 保留根级 application / engine / version /
appVersion / engineVersion 字段，并附带公共信封元信息。
";

pub const PLAN: &str = "\
用法: lumicraft plan [--json]
跑一遍最小成像参数计划（exposure.ev=1.5 → op 列表 → CPU 后端）。
--json 返回结构化结果，包含检查结论、算子列表、后端与输出尺寸。
";

pub const REGRESS: &str = "\
用法: lumicraft regress <输入> <输出目录> [EV] [--json]
对单张输入执行闭环回归并独立回读对照。省略 EV 使用默认 0；
显式 EV 必须在 -5..=5 且为有限数。若已成功发布但回读或对照失败，
结果仍包含本次实际发布的路径与字节数。
";

pub const ARCHIVE: &str = "\
用法:
  lumicraft archive photos --archive <工作区目录> [--after <source-id>] [--limit <数量>] [--json]
  lumicraft archive versions --archive <工作区目录> --photo <source-id> [--json]
  lumicraft archive presets --archive <工作区目录> [--json]

只读列出已提交的照片、版本与个人预设，返回稳定 ID 与当前修订。
不会写入档库或启动桌面保存/恢复流程。照片默认每页 100 项，返回下一页游标。
";

pub const EXPORT: &str = "\
用法: lumicraft export [选项] [--dry-run] [--json]

输入选择（二选一，显式列表整体替换配置中的输入）:
  --config <JSON>         配置文件；相对路径以配置所在目录为基准，schemaVersion: 1
  --archive <目录>        含档库数据库的工作区目录；使用预设与 --saved 必需
  --input <文件> ...      直接文件路径批次（可重复）
  --saved <选择器> ...    source-id[:variant-id[:revision-token]]（可重复）

调整与输出规格:
  --preset <id>           档库个人预设（终端优先于配置）
  --lut <.cube 文件>      整组 LUT 替换，默认 sRGB/sRGB 解释 (style.lut.srgb.v1)
  --set <key=JSON标量> ... 显式全图参数，值型为有限 f32 或 \"default\" 复位；可重复，终端优先于配置
  --out-dir <目录>        必须已存在的外部目录
  --format png|jpeg       默认 png
  --long-edge <像素>      限制输出长边；省略则用裁后原尺寸
  --dry-run               只预检并输出行计划，不写出成片
  --json                  stdout 输出单对象 JSON 信封，人读计划走 stderr

公共退出码: 0 ok / 1 failed / 2 invalid_request / 3 partial
完整示例见 docs/engineering/cli-usage.md。
";

#[must_use]
pub fn supported_keys_text() -> String {
    use std::fmt::Write as _;
    let mut out =
        String::from("\n--set 支持的 key（值型均为有限 f32 数值，或 \"default\" 复位）:\n");
    for spec in lumicraft_core::specs() {
        let _ = writeln!(
            out,
            "  {:<28} {:.2}..={:.2}  (默认 {:.2})",
            spec.key.as_str(),
            spec.min,
            spec.max,
            spec.default
        );
    }
    out
}

#[must_use]
pub fn help_text(command: Option<&str>) -> String {
    let base = match command {
        Some("version") => VERSION,
        Some("plan") => PLAN,
        Some("regress") => REGRESS,
        Some("archive" | "archive photos" | "archive versions" | "archive presets") => ARCHIVE,
        Some("export") => EXPORT,
        _ => TOP,
    };
    if matches!(command, Some("export")) {
        format!("{base}{}", supported_keys_text())
    } else {
        base.to_owned()
    }
}

#[must_use]
pub fn help_json(command: Option<&str>) -> Value {
    json!({
        "usage": help_text(command),
        "commands": ["version", "plan", "regress", "archive photos", "archive versions", "archive presets", "export"],
        "exitCodes": {
            "ok": 0,
            "failed": 1,
            "invalidRequest": 2,
            "partial": 3
        },
        "supportedKeys": lumicraft_core::specs().iter().map(|s| json!({
            "key": s.key.as_str(),
            "type": "f32",
            "min": s.min,
            "max": s.max,
            "default": s.default
        })).collect::<Vec<_>>()
    })
}
