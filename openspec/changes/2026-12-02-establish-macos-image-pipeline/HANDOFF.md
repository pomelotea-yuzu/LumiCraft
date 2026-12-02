# C03 交接（HANDOFF）

日期：2026-12-02。用途：换会话后接手 C03。**读完这一页就够开工**，细节按链接进对应文档。

## 1. 一句话状态

第 1 节（基线／夹具／选型）与第 2 节（只读输入、方向、ICC 规范化链）已完成并提交；
**第 3 节被一个待确认的后端选型挡住**：RAW 显影用哪种方式调 Apple 框架。

## 2. 提交与门禁状态

| 项 | 值 |
| --- | --- |
| 提交 | `9dfe6ea chore(c03): 完成第 1 节基线、夹具与平台选型`<br>`469b5f6 feat(io): 建立只读输入、方向映射与 ICC 规范化链` |
| 工作树 | 本次交接的文档修订未提交（`04`／`06`／`08` + `scripts/probes/ci_float_path.swift` + 本文件） |
| 门禁 | `./scripts/check.sh` 全绿（fmt／clippy `-D warnings`／test／洁净度） |
| 测试 | **84 通过、0 失败、2 ignored** |
| 任务勾选 | [tasks.md](tasks.md)：12 项已勾（1.1–1.6、2.1–2.6），27 项待办（3.x–7.x） |
| 是否推送 | **未推送**（AGENTS.md：未经指示不 push；要推需同时推 gitee 与 origin） |

那 2 个 ignored 是 `crates/lumicraft-io/tests/fixtures_e2e.rs`：它要读 `artifacts/c03-fixtures/`
（夹具图片不入库，CI 上没有），**不代表通过**。本机执行：

```bash
python3 fixtures/tools/gen_c03_fixtures.py            # 生成夹具 + 期望表（可复现，逐字节一致）
python3 fixtures/tools/verify_c03_fixtures.py          # 用独立解码器复验期望表
cargo test -p lumicraft-io --test fixtures_e2e -- --ignored   # 真实夹具端到端
```

本机实测记录：方向 **164 项断言**通过；strict 色块逐通道 **≤2 码值**；四类异常声明全部
拒绝且不被归为"无声明"；16-bit 相邻级差在工作图里仍可区分。

## 3. 唯一挡路的决定（需要用户拍板）

**RAW 显影后端**：A 构建期 Swift 桥 / B `objc2-core-image` 从 Rust 调 / C 纯 Rust `rawler`。

- 建议：**B + `RawDeveloper` trait**。理由与核对结果见
  [08-raw-backend-recommendation.md](08-raw-backend-recommendation.md)。
- 用户曾质疑"用 Swift 是不是就等于绑定 Mac"。答案：**不是**——绑定点是 `CIRAWFilter`
  这个 Apple 框架 API，与调用语言无关；A 和 B 的 macOS 耦合完全相同，B 省掉的是
  第二条工具链和 C ABI 接缝，不是平台依赖。真正"不绑 Mac"的只有 C。
- **C 已被许可挡下**：`rawler 0.8.0` 实测是 **LGPL-2.1**（其 `Cargo.toml` 与 `LICENSE` 已核对）。
  我 1.4 原先记成 MIT/Apache-2.0，属事实错误，已在 `04` §4 改正。

## 4. 已核实事实（别重新推导，也别与之矛盾）

环境：macOS 27.2.1（26B131）、Apple M5 Pro、24 GB、arm64、内置屏 3024×1964 @ DPR 2、APFS（大小写不敏感）。

**RAW**
- `CIRAWFilter(imageData:identifierHint:)` 用**正确的厂商 UTI**（本机 NEF 为
  `com.nikon.raw-image`）显影结果与 `imageURL:` 入口完全等价 → **字节入口可用**，满足输入契约。
- hint 为 `nil` 或错误值时**静默返回 160×120 内嵌预览**，`decoderVersion` 为 ObjC `nil`。
- 把 NEF 交给通用 ImageIO：`type = public.tiff`，解出 160×120 缩略图，**无错误**。
- 方向：`outputImage` **已原生应用 EXIF 方向**（真·方向 6 样片输出 3712×5568），
  而 `nativeSize`／`previewImage` 仍是传感器横向。→ RAW 的方向应用者是**适配器**，不得再转。
- 时序：冷首显影 38.7–50.5 ms，暖 8.5–9.8 ms。
- **扩展高光不存在**：`RGBAf` 读回时 0EV 与 +2EV 的 R 通道**都没有 >1 的像素**（钳位发生在
  CIRAWFilter 内部）。所以 V06 的"到共享输出才裁剪"只能对普通图断言。

**色彩／像素路径**
- 平台**整数**缓冲会塌精度：`CGContext` RGBA16 把 16-bit 输入变成 `1→256`。
- 平台 **float 可达**：`CIContext.render(toBitmap:format: CIFormat.RGBAf, colorSpace: extendedLinearSRGB)`，
  16-bit 级差完整（`code/65535`）。注意平台把无声明 16-bit 灰**当作已是线性**，
  所以"float = 已线性化"不成立。
- ImageIO 属性不可作为声明判据：损坏 iCCP 仍报 `has_icc=true`、`iCCP+sRGB` 冲突被静默择一、
  仅 `gAMA`+`cHRM` 与"无声明"混同。→ 声明分流必须自己做（已做）。
- 自造 synthetic ICC 与 Little CMS 在彩色未钳位样本上差到 30 码值，**系统 profile 上差 0**。
  所以 V05 期望值以 Little CMS 为主口径，解析值降为第二意见。

**提交原子性**
- `renamex_np(RENAME_EXCL)` 在本机**退化成普通 rename 并静默覆盖已有目标**——不能用。
- 选定 `create_new → write → sync_all → hard_link → remove_file`：纯安全 std、零 `unsafe`，
  22 条断言全过（含双写屏障竞态、迟到目标、软／硬链别名、大小写别名、不可写目录）。
  std 无目录 fsync，故只承诺"进程强杀安全，不承诺断电恢复"。

**样片（不入库，`artifacts/c03-probe/sample-register.txt`）**
- `R-A`/`R-B`：Z fc，方向 1，在 `datasets/raw-samples/`。
- **`R-C`：Z fc，真实方向 6，`~/Pictures/精选/_DSC2916.NEF`** → **V07 不必 blocked**。
- `R-D`：Z 30，方向 1，iCloud 已物化，**有被回收成数据占位符的风险**，不作 V07 必需项。
- 录制模式的压缩档**未判定**（TIFF `Compression=34713` 含义无可靠依据），显式记 `unknown`。

## 5. 我踩过的坑（新会话别再踩）

| 坑 | 症状 | 结论 |
| --- | --- | --- |
| `f32::to_be_bytes()` 当整数序列化 | ICC 数值全成垃圾（`0.5151` → `18179.87`） | 必须先 `as i32` 再 `to_be_bytes()` |
| ICC 头部字段位置记错 | LCMS 拒收 profile / 渲染全黑 | device class 在 12、色彩空间 16、PCS 20、日期 24–36、`acsp` 36、渲染意图 64、照度器 68–80；`para` 参数字段是 **4 字节 s15Fixed16 不是 2 字节** |
| macOS 用 `para` **函数 3** 编码 sRGB 曲线 | 解析出 30 码值偏差 | 参数为 `g=2.4, a=1/1.055, b=0.055/1.055, c=1/12.92, d=0.04045`，语义 `X>d → (aX+b)^g`、否则 `cX`；只接受能对上这组常数且分段连续（跳变 <1e-3）的编码，其余 `unsupported_color` |
| alpha 被当成颜色走了 sRGB EOCF | 期望值 a=137/188 而非 64/128 | alpha 是线性量：只 `round(A·255)` |
| 方向 6／8 正逆映射互换（犯了两次） | 整幅网格往返恒等测试失败 | 6：`u=sh-1-y, v=x`；8：`u=y, v=sw-1-x`。测试里已钉黄金向量 |
| Little CMS 内置 sRGB profile 每次导出都写当前时间 | 夹具不可复现 | 生成器把 profile 头部 24–35 字节日期清零 |
| 工作图存的是线性值 | 拿它 ×255 与 8-bit 期望比 → 差出 51 码值 | 比较前必须过 `encode_u8`（sRGB EOCF） |
| 自造"损坏 ICC"只改了可选标签签名 | 校验器看不见，被当成有效 profile | 破坏头部声明尺寸 + 校验**全部**标签签名字符集 |

## 6. 代码地图

```
crates/lumicraft-core/src/work.rs      工作图：f32 RGBA 非预乘、扩展值、溢出与预算、A==0 归零
crates/lumicraft-core/src/grid.rs      方向 1–8 双向映射、半开区域、非法方向
crates/lumicraft-io/src/input.rs       限长只读输入 + SHA-256 内容身份
crates/lumicraft-io/src/probe.rs       按内容识别容器与厂商 RAW UTI
crates/lumicraft-io/src/tiff.rs        最小 TIFF/EXIF IFD0 读取（Make/Model/Orientation）
crates/lumicraft-io/src/source.rs      SourceRef / OrientationState / ColorLabel / AppliedBy / VersionTags
crates/lumicraft-io/src/error.rs       stage + code 稳定码（Display 不含路径）
crates/lumicraft-io/src/verify.rs      VerifiedBytes：解码入口只接受已核对字节
crates/lumicraft-io/src/declarations.rs PNG 块级/JPEG 段级声明分流 + validate_icc
crates/lumicraft-io/src/icc.rs         ICC → 线性 sRGB（复现 Little CMS 数值）
crates/lumicraft-io/src/decode.rs      inspect / normalize 端到端接缝
fixtures/tools/                        夹具生成、独立复验、色彩数学、chunk 级 PNG 写入
scripts/probes/                        原子发布、平台接入、浮点路径探针（仅测量，不入库产物）
```

设计原则（写新代码时守住）：**平台耦合只能出现在一个文件里**，`lumicraft-core` 不得出现
路径／Apple 对象／WebView 像素封包；预览与导出必须消费同一份 `RenderPlan`。

## 7. 下一步顺序

1. **让用户确认 §3 的后端选择**（倾向 B）。未定案前不要开写 3.1。
2. `3.1` 定 `RawDeveloper` trait：macOS impl + 显式"此平台不支持" stub；
   判据用 **`nativeSize`**（返回 `CGSize`，无 nil 风险），别去读那个不可空 getter。
3. `3.2` 建独立全尺寸显影对照（只作测量，不进运行依赖）；`3.3` 最小 `ParamSpec`
   （三个稳定 key，越界**报错**而非钳制——`param.rs:114` 现有 `clamp` 语义要换掉）。
4. `3.4` 定 RAW 参数映射；`3.5` 普通图一次曝光，RAW 不再叠加同一增益 op。
5. 之后按 4.x → 5.x → 6.x → 7.x 顺序；**7.x 才正式填 `verification.md` 的 22 项结论**，
   本节 e2e 通过不等于 V04–V06 已验收。

## 8. 红线提醒

未测／受阻不得当通过；不以放宽边界冒充通过；参数 `key` 发布后不改名，语义变化走
`engine_version`；不复制第三方代码／模型／素材；未经明确指示不 push、不打 tag、不改全局 git 配置。
新能力先在 change 目录写 proposal/design/tasks/spec，由**非作者**写 `review.md`，双审确认后再提交。
