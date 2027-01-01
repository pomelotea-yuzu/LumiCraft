# LumiCraft 命令行与脚本出片（V4-23）

`lumicraft` 二进制既提供诊断与只读档库查询，也支持无界面批量出片。所有出片都复用桌面同一套成像配方、参数规格、LUT 解析、冻结执行与原子发布原语；不写档库业务记录、不启动保存/恢复线程、不写桌面发布日志。

## 取得二进制

```sh
cargo build -p lumicraft-cli
./target/debug/lumicraft --help
```

正式发布包中 `lumicraft` 与桌面应用一同交付；开发阶段使用上面的 Cargo 命令构建。所有路径示例均为 UTF-8；命令行选项和配置文件均支持绝对路径与相对路径（终端相对当前工作目录，配置文件中的相对路径相对配置所在目录）。

## 公共约定

- `--json` 可放在命令前或命令选项中：stdout 只输出一个 JSON 对象和换行，人读计划与诊断走 stderr；普通模式把人读文本输出到 stdout 或 stderr。
- 顶层、命令组与子命令均支持 `-h` / `--help`。
- `--` 之后的实参按字面处理，例如 `lumicraft regress -- --help ./out 0` 把 `--help` 当作输入路径；显式 `--input=--weird.png` 也能传递短横线开头的文件名。
- 公共 JSON 信封含 `schemaVersion: 1`、`command`、`status`，以及 `result` 或 `error`（含稳定 `code` 与可读 `message`）。`version --json` 成功时额外保留根级 `application`、`engine`、`version`、`appVersion`、`engineVersion`。

| 退出码 | status | 含义 |
| --- | --- | --- |
| 0 | `ok` | 帮助、查询、诊断成功；导出全部发布或纯预检全部可继续 |
| 1 | `failed` | 诊断/查询受阻，或导出受阻且无成功发布项 |
| 2 | `invalid_request` | 命令、选项、配置或全局规格非法，执行前结束 |
| 3 | `partial` | 纯预检存在可继续项与阻断项；导出有成功发布项及未完成项 |

## 只读查询

```sh
./target/debug/lumicraft version --json
./target/debug/lumicraft plan --json
./target/debug/lumicraft archive photos --archive ./LumiCraft/workspace --json
./target/debug/lumicraft archive versions --archive ./LumiCraft/workspace --photo 42 --json
./target/debug/lumicraft archive presets --archive ./LumiCraft/workspace --json
```

`--archive` 指向包含 `lumicraft.edits.sqlite3` 的工作区目录，只读打开已提交数据（包含可读 WAL），不取工作区独占锁。`photos` 默认每页 100 项，可用 `--after <source-id>` 与 `--limit <数量>` 翻页，返回稳定照片 ID、当前修订和修订令牌；`versions` 返回版本 ID、名称、修订号、令牌和当前标记；`presets` 返回可用于 `--preset` 的 ID、名称与可用性。ID 用查询返回的真实值替换，不使用显示名称选择版本或预设。

## 预检与导出

输出目录必须已存在，且不能位于档库工作区或 `~/Library/Application Support/LumiCraft` 之下。同名目标受保护：已存在文件会阻断对应行，不覆盖；批内多行解析到同一文件名时统一报 `output.batch_collision`。

```sh
# 从查询结果取出的确切选择器先做只读预检，不写出成片
./target/debug/lumicraft export --archive ./LumiCraft/workspace \
  --preset preset-id \
  --saved 42:version-id:revision-token --saved 57:other-version:other-token \
  --out-dir ./out --dry-run --json

# 同一份计划正式出片
./target/debug/lumicraft export --archive ./LumiCraft/workspace \
  --preset preset-id \
  --saved 42:version-id:revision-token --saved 57:other-version:other-token \
  --out-dir ./out --json
```

结果 `result.rows` 按输入顺序给出每行 `index`、`selector`、`plan`；执行时另有 `outcome`（`published`、`failed` 或 `not_attempted`，含实际路径、字节数或原因码）。`--saved` 的完整选择器会带上已固定的版本 ID 和修订令牌，可直接用于单项重试：

```sh
./target/debug/lumicraft export --archive ./LumiCraft/workspace \
  --preset preset-id \
  --saved 57:other-version:other-token \
  --out-dir ./out-retry --json
```

直接文件路径批次以每份文件的正常成像基线开始，与 `--saved` 二选一：

```sh
./target/debug/lumicraft export \
  --input ./a.png --input ./b.jpg \
  --out-dir ./out --format png --long-edge 2048 --json
```

## 配置文件与显式参数

首版配置文件要求 `schemaVersion: 1`，字段与导出选项对应：`archive`、`outDir`、`format`、`longEdge`、`preset`、`lut`、`inputs`、`saved`、`set`。未知字段与同层重复字段在派工前拒绝；终端选项覆盖配置，显式 `--input` 或 `--saved` 列表整体替换配置中的输入列表。

```json
{
  "schemaVersion": 1,
  "archive": "LumiCraft/workspace",
  "outDir": "out",
  "preset": "preset-id",
  "saved": ["42:version-id:revision-token"],
  "format": "png",
  "longEdge": 2048,
  "lut": "looks/film.cube",
  "set": {"exposure.ev": 0.25}
}
```

```sh
./target/debug/lumicraft export --config ./export-job.json --json
./target/debug/lumicraft export --config ./export-job.json --set exposure.ev=0.5 --dry-run --json
```

`lut` 相对配置目录查找，使用桌面默认 sRGB/sRGB 解释（`style.lut.srgb.v1`），100% 强度整组替换有效 LUT，不导入档库。`--set` 接受 `key=JSON数值标量`（有限 f32）或 `key="default"` 复位；合法零是显式值。支持 key 与范围随 `lumicraft export --help` 列出，与核心参数规格一致。全局参数类型、有限性与范围错误返回 2；取决于原片类型或已保存编辑的适用性、组暂停与预设冲突反馈到对应计划行的 `effectiveKeys` 和 `reason`。

## 闭环回归

```sh
./target/debug/lumicraft regress ./source.png ./out 0 --json
```

省略 EV 使用默认 0，显式值须在 `-5..=5` 且为有限数。若已成功发布但后续回读或对照失败，结果仍包含本次实际发布的 `publication`、路径与字节数；发布前失败不认领已有同名文件。
