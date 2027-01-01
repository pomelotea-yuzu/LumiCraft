# V4-23 · 设计

## 1. 命令入口

```text
lumicraft [--help] [--json]
lumicraft version [--json]
lumicraft plan [--json]
lumicraft regress <输入> <输出目录> [EV] [--json]
lumicraft archive photos --archive <工作区目录> [--after <source-id>] [--limit <数量>] [--json]
lumicraft archive versions --archive <工作区目录> --photo <source-id> [--json]
lumicraft archive presets --archive <工作区目录> [--json]
lumicraft export [--config <JSON>] [--archive <工作区目录>]
    [--input <文件> ... | --saved <source-id>[:<variant-id>[:<revision-token>]] ...]
    [--preset <id>] [--lut <.cube 文件>] [--set <key=JSON标量> ...]
    [--out-dir <目录>] [--format png|jpeg] [--long-edge <像素>]
    [--dry-run] [--json]
```

裸调用保留现有版本信息。顶层、命令组和各子命令提供 `-h` / `--help`，说明用途、缺省值、示例和公共退出码。可在命令前或命令选项中指定 `--json`。遇到路径值与选项同名时可用 `--input=路径` 或 `--out-dir=路径` 等形式。选项值和 `--` 后的位置参数按实参处理，例如 `regress -- --help ./output 0` 中的 `--help` 是输入路径。支持空格、中文与显式传递的短横线开头文件名。首版机器接口使用 UTF-8 路径，遇到不可表示的路径返回明确原因，目录查询仍可列出同页其他照片。禁止从有损显示字符串重建源路径。

`version` 继续分别返回应用版本和引擎版本，保留现有 JSON 字段 `application`、`engine`、`version`、`appVersion`、`engineVersion`。`plan` 继续运行最小成像诊断并结构化返回算子、后端及输出尺寸。正式出片预检通过 `export --dry-run`。`regress` 保留既有位置参数、报告语义与默认 EV 0，返回回读指标、成片路径和字节数。非法 EV 用核心规格拒绝，先于读取原片、创建目录或成像。回归输出层分别记录发布与回读结论。链接成功后即保留本次发布的路径和字节数，随后读取标签、解码或像素对照失败时仍返回这些信息及回归失败原因。发布前失败不会认领已有同名文件。

例如，从下列查询结果取出照片 ID、版本 ID、修订令牌和预设 ID。示例中的 ID 替换为实际值，`./out` 与 `./out-retry` 为已选的现有目录。

```sh
lumicraft archive photos --archive ./LumiCraft/workspace --json
lumicraft archive versions --archive ./LumiCraft/workspace --photo 42 --json
lumicraft archive presets --archive ./LumiCraft/workspace --json
lumicraft export --archive ./LumiCraft/workspace --preset preset-id \
  --saved 42:version-id:revision-token --saved 57:other-version:other-token \
  --out-dir ./out --dry-run --json
lumicraft export --archive ./LumiCraft/workspace --preset preset-id \
  --saved 42:version-id:revision-token --saved 57:other-version:other-token \
  --out-dir ./out --json
```

如果第二项因同名占用失败，使用结果中该行的已解析选择器，沿用原预设与输出规格并换输出目录。若只是输入暂时离线，修正后可以沿用原输出目录。

```sh
lumicraft export --archive ./LumiCraft/workspace --preset preset-id \
  --saved 57:other-version:other-token --out-dir ./out-retry --json
```

配置文件中如填 `"lut": "looks/film.cube"`，文件从配置所在目录查找。

## 2. 脚本结果与退出约定

处理完成时，`--json` 在 stdout 写一个 JSON 对象和换行，适用于帮助和可报告的错误。外层含 `schemaVersion: 1`、`command`（未知命令为 `null`）、`status`，以及适用的 `result` 或 `error`。`version --json` 成功时在根级保留既有版本字段，并在同一层追加公共元信息。带 `--json` 的非法请求今后返回 JSON 错误，包括现有测试中 stdout 为空的 `version --json extra`。批次的 `result` 包含 `effectiveOptions`（有效设置及来源）、`rows`（按输入排序，每行含 `plan`，执行时另有 `outcome`）和 `summary`（各状态的计数）。有计划后遇到全局失败时，保留逐项结果，同时返回全局 `error`。错误对象含稳定的 `code` 和可读的 `message`。JSON 模式的人读诊断与进度走 stderr，普通模式仍保留人读输出。文字解释可变化。

| 退出码 | `status` | 含义 |
| --- | --- | --- |
| 0 | `ok` | 帮助、查询或诊断成功，或全部导出项已发布。纯预检中全部项通过当前检查。 |
| 1 | `failed` | 诊断失败、查询运行受阻，或导出批次受阻且无成功项。包含原因，已建立的行计划保留。 |
| 2 | `invalid_request` | 命令、选项、配置或全局规格非法，执行前结束。 |
| 3 | `partial` | 预检有可继续项和阻断项，或导出有成功发布项及未完成项。 |

能正常返回结果的批次中，非法请求在派工前返回 2。执行开始后，只要有项已发布且仍有失败或未派工项，即使后续遇到共同阻断也返回 3。没有任何成片发布且批次受阻时返回 1。纯预检以可继续项数作为同一分类依据。

批次行含原请求序号 `index`、可单独提交的 `selector`（对应 `--input` 或 `--saved` 的值）和预期目标。预检行状态为 `ready` 或 `blocked`。发布结果为 `published`、`failed` 或 `not_attempted`。发布成功给出实际路径及字节数。若链接成功后原路径已不可核对，则保留发布状态、原计划路径、字节数及目录身份，附路径变化原因。其余行给出稳定原因码、可读说明和可重试条件。请求为已保存版本时，行选择器返回已固定的版本和修订令牌，用它重试时若修订已更替，报告过期。重跑相同请求仍受同名保护。

## 3. 档库与输入选择

- `--archive` 显式指定包含档库数据库的工作区目录。服务复用档库查询、确切版本解释和受管对象定位。以 SQLite 只读连接读取已提交数据，包含可读的 WAL。`photos` 以原片 ID 稳定分页，默认每页 100 项，并报告下一页游标。`versions` 返回版本 ID、名称、修订号、修订令牌与当前标记。`presets` 返回可用于 `--preset` 的 ID 和名称。不存在的档库、无权限、无法稳定读取或需升级的结构返回可处理诊断。已提交数据可在线读取时，桌面未保存的草稿保持隔离。
- [普通接库](../../../crates/lumicraft-service/src/archive.rs)会建库、补表、迁移和处理队列旁文件。为服务提供独立的只读读取与依赖解析上下文，复用现有版本与资源读逻辑。查询和出片禁止启动保存、恢复、迁移、重连、导入及持久化桌面队列，禁止新增桌面发布日志。SQLite 为读取 WAL 可能维护协调侧文件，档库业务记录和 LumiCraft 应用持久状态保持原样。库内缺少已保存修订或必需资源时逐项失败，保留原片和已有编辑。旧结构若需要写入升级，提示先用支持的桌面流程升级副本，再重新查询。
- 导出有效输入必须恰好是一组文件路径或一组档库选择器。文件项从该文件的正常成像基线开始。档库选择器要求 `--archive`。省略版本 ID 就在预检的一致读取中选取当前已保存版本；给令牌时要求精确匹配。用短读事务获取所选已提交身份和修订令牌，绑定档库实例代号与数据库文件身份。预检逐行读取确切文档，提取计划摘要后释放重资源。实际执行在同一档库实例内按已固定令牌重读文档与依赖描述后释放读事务，再核对原片及依赖字节，冻结该行。已提交修订更替或整库替换影响到尚未冻结的行时报告过期。来源替换、失联、旧方案不可解释等都给出该行原因。版本目录和计划展示名称供核对，实际选择用 ID。

## 4. 配置、参数和 LUT

`--config` 读取一个 JSON 对象，首版要求 `schemaVersion: 1`。余下字段与导出选项对应，`archive`、`outDir`、`format`、`longEdge`、`preset`、`lut` 是单值，`inputs` 和 `saved` 是字符串列表，`set` 是稳定参数 key 到 JSON 标量的对象。相对路径以配置目录为基准，终端实参以当前工作目录为基准。给出显式输入列表就整体替换配置中的输入选择，保持列表原顺序。未指定格式时用 PNG，未指定长边时用裁后原尺寸。输出规格沿用共享编码能力，采用 SDR 8 位 sRGB、格式默认编码参数和移除来源元数据的隐私默认值。未知字段、重复字段或同层重复选项、非法 JSON 值、全局不支持的规格，均在派工前拒绝。

按已保存版本或文件基线、选中的预设、配置里的显式调整、终端显式调整依序覆盖。预设由 `--preset` 或配置选定，终端选择优先，两种用法都需要指定档库。预设投影和桌面「试全部」一致，带默认选择的导入预设只采用该集合，旧预设及未记录默认选择的手工预设沿用已保存项。合并使用现有风格预检和有效补丁规则，包括显式复位和暂停组。直接参数第一批支持现有全图光色标量入口能校验并写入成像配方的稳定 key，合法零视为显式设置。帮助列出支持 key 与值型。参数类型、有限性、核心规格范围等全局错误在预检前拒绝，取决于原片类型或已保存编辑才能判断的不兼容标记到对应行。各 key 的覆盖来源、复位及因组状态未生效的项目随计划返回。

给 `--lut` 或在配置填 `lut` 表示以该全图 LUT、100% 强度替换有效配方的整组 LUT。文件 LUT 首版采用桌面默认的 sRGB 色域与 sRGB 传递曲线（`style.lut.srgb.v1`）。终端文件优先于配置，再优先于预设或基线 LUT 组。先确定整组覆盖，再应用其他预设项和核验生效的 LUT。被覆盖的组只进入计划说明，包括被替换的局部 LUT、被覆盖的预设 LUT 和新 LUT 的解释与内容身份。只用预设时，旧单条 LUT 碰到多条基线需要替换确认，首版在该行给出冲突原因，用户可显式传入文件 LUT 确认整组替换，或改用带明确序列的预设。外部文件用桌面的 3D `.cube` 解析、规范表身份及限额绑定为本次运行的只读资源。来自预设或已保存修订的生效 LUT 继续按档库内容身份核验。

## 5. 出片计划与执行

- `--out-dir` 指向已有的外部目录。预检解析真实目录位置，拒绝写入已知的 LumiCraft 受管数据目录及其后代。共用桌面的基础文件名清理和格式扩展名。CLI 对生成相同文件名的行统一报冲突，保持单项重试时的名称稳定。对目标目录内可查明的文件、目录和符号链接记录已有占位。文件系统别名以实际占位查询和最终独占发布为准。可选出冲突行分别写到其他明确选定的目录。
- `export --dry-run` 提供独立、可解析的执行前清单。普通 `export` 从同一个计划入口重新预检，派工前显示人读计划，无交互询问。JSON 模式把人读计划写到 stderr，stdout 的最终文档包含机器计划和结果。预检说明已核对的输入、版本、资源、规格和冲突，成片解码、实际分配、编码以及发布期间的变化留给执行阶段。每次运行冻结已解析身份、有效调整、目标名和目录身份。单独运行过的预检不产生目录授权，脚本可从预检结果取确切的已保存版本选择器传给执行。
- 在 [桌面正式预检](../../../crates/lumicraft-service/src/export_preflight.rs)和[冻结出片准备](../../../crates/lumicraft-service/src/batch_export/accept.rs)中提取可复用的行级逻辑。CLI 用只读资源上下文装配同一份配方与依赖，将已核验的附件（包括实际生效的已保存生成补片和扩图对象）交给 [冻结执行器](../../../crates/lumicraft-service/src/export_exec.rs)与[输出收尾](../../../crates/lumicraft-service/src/export_finish.rs)。素材按绑定过的档库实例和内容身份读取。共用执行接收冻结附件。桌面旧票尚需读取依赖时仍按既有服务入口解析。CLI 使用无桌面持久日志的原子发布策略，桌面的持久回执与续跑策略沿用原入口。CLI 绑定共享的 `DirHandle` 到预检凭证，用同一句柄相对暂存与独占链接，链接前检查明确选定的路径仍解析到该目录。目录重命名或被替换时，已检测到的变化阻断发布；检查与链接间发生的竞争仍只在原句柄对应的目录上操作。若链接已成功但路径随后不再指向原目录，保留已发布事实，按逐项结果约定报告可核对的目录身份。强制中止后，下一次运行通过重新预检定位已占用目标。
- 首版按顺序处理可继续的行，复用已有输入、附件、像素与编码预算，逐行释放重资源。局部 I/O、依赖、预算或编码失败后可继续独立的行；输出目录失效等共同阻断会停止派工并结清剩余行。用代表性 RAW/JPEG 混合批次验证资源能释放，观察耗时和峰值内存供后续优化。
