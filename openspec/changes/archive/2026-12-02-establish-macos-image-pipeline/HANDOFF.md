# C03 交接（HANDOFF）

日期：2026-12-02。用途：换会话后接手 C03。**读完这一页就够开工**，细节按链接进对应文档。

## 1. 一句话状态

第 1 节（基线／夹具／选型）与第 2 节（只读输入、方向、ICC 规范化链）已完成并提交；
RAW 后端已定案（**D18**＝方案 B）；**3.1–3.4 已在真样片上跑通并落地**，见
[09](implementation/09-raw-adapter.md)、[10](implementation/10-raw-reference.md)、
[11](implementation/11-param-spec.md)、[12](implementation/12-raw-mapping.md)、
[13](implementation/13-exposure-split.md)。**第 3、4 节全部完成**（14–16 是第 4 节的证据）；**第 5 节**（17）与**第 6 节**（18）也已完成；7.1–7.7 全部执行并写证据（[验证矩阵](implementation/verification.md)、[C04 交接](implementation/19-c04-handoff.md)）。V21/V22 由辅助功能授权后的 AX 真 GUI 自动化收口（10/10 + 5 真冷开/20 暖/5 重叠），**C03 满足归档判据**。

## 2. 提交与门禁状态

| 项 | 值 |
| --- | --- |
| 提交 | `9dfe6ea chore(c03): 完成第 1 节基线、夹具与平台选型`<br>`469b5f6 feat(io): 建立只读输入、方向映射与 ICC 规范化链`<br>`d4ec44e docs(c03): 修正平台接入结论并加 RAW 后端交接` |
| 工作树 | 1–6 节与已完成的 7.x 子任务均已本地提交（7.x 见 git log）；未推送 |
| 门禁 | `./scripts/check.sh` 全绿（fmt／clippy `-D warnings`／test／洁净度） |
| 测试 | **209 通过、0 失败、22 ignored**（新增缓存预检回归 1 条；V21/V22 自动化复跑见验证文档末节）（夹具 2 + RAW 判据 3 + RAW e2e 9 + RAW 对照 6 + 闭环 1；全都要本机样片、扫描产物或夹具） |
| 任务勾选 | [tasks.md](tasks.md)：39/39 全部勾选（含 7.4、7.7）；V01–V22 全有通过证据，满足归档判据 |
| 是否推送 | 1–4 节的提交已与 `origin/main`／`gitee/main` 同步；第 5 节只做本地 commit，**未经指示不 push** |

那 13 个 ignored 分三批：`tests/fixtures_e2e.rs` 读 `artifacts/c03-fixtures/`（夹具不入库）；
`tests/raw_e2e.rs` 与 `raw/apple.rs` 的 3 条判据读登记过的真 NEF；
`tests/raw_reference_e2e.rs` 另需先跑 `raw_reference.swift` 生成 `artifacts/c03-raw-ref/`——
CI 上都跑不到，**不代表通过**。本机执行：

```bash
python3 fixtures/tools/gen_c03_fixtures.py            # 生成夹具 + 期望表（可复现，逐字节一致）
python3 fixtures/tools/verify_c03_fixtures.py          # 用独立解码器复验期望表
cargo test -p lumicraft-io --test fixtures_e2e -- --ignored   # 真实夹具端到端
cargo test -p lumicraft-io --test raw_e2e -- --ignored --nocapture --test-threads=1
cargo test -p lumicraft-io --lib -- --ignored --nocapture     # 错误 hint / 回退态读数
swiftc -O scripts/probes/raw_reference.swift -o /tmp/raw_ref  # 独立对照（见 implementation/10）
swiftc -O scripts/probes/raw_param_sweep.swift -o /tmp/raw_sweep  # 两轴扫描（见 implementation/12）
for f in datasets/raw-samples/_DSC3505.NEF datasets/raw-samples/_DSC6640.NEF ~/Pictures/精选/_DSC2916.NEF; do /tmp/raw_ref "$f" artifacts/c03-raw-ref; /tmp/raw_sweep "$f" artifacts/c03-raw-ref; done
cargo test -p lumicraft-io --test raw_reference_e2e -- --ignored --nocapture --test-threads=1
```

本机实测记录：方向 **164 项断言**通过；strict 色块逐通道 **≤2 码值**；四类异常声明全部
拒绝且不被归为"无声明"；16-bit 相邻级差在工作图里仍可区分。
RAW 侧：三张真 NEF 显影到 5568×3712（R-C 按 IFD0 方向 6 交换成 3712×5568）、decoder 8、
同输入两次逐样本一致；三种错误 hint 全部报 `decode/raw_decode_failed` 而非预览像素；
与独立对照（URL 入口 + `CIRenderDestination`）在 108 个浮点锚点上最大差 **2.98e−8**，
行序由"恒等 1.1–2.3 vs 翻行 33–44 码值"钉死，预览差异 max 0.53–1.00 证明交付的不是预览。

## 3. 唯一挡路的决定（已定案 · D18）

**RAW 显影后端**：用户于 2026-12-02 选定 **B：`objc2-core-image` 从 Rust 调 `CIRAWFilter` + `RawDeveloper` trait**，
已登记为 `docs/knowledge/decisions.md` **D18**；`08` 与 `06` §9 的状态同步改为"已定案"。第 3 节自此**不再阻塞**。

- 落选理由：**A 构建期 Swift 桥**——第二条工具链与 C ABI 接缝没有收益，macOS 耦合与 B 相同；
  **C 纯 Rust `rawler`**——`rawler 0.8.0` 实测是 **LGPL-2.1**（其 `Cargo.toml` 与 `LICENSE` 已核对），
  与 D9 的 MIT 兼容红线冲突。我 1.4 原先记成 MIT/Apache-2.0，属事实错误，已在 `04` §4 改正。
- 绑定点是 `CIRAWFilter` 这个 Apple 框架 API，与调用语言无关；B 省掉的是工具链，不是平台依赖。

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
- **扩展高光"一定被钳掉"是以偏概全**（本节上一条结论已由 3.1 实测推翻）：正式接缝读回
  R-A 确实没有 `>1` 样本，但 R-B 有 3 536 个（上界 1.036）、R-C 有 17 869 个（上界 1.101），
  负值同样活着。1.4 当时只测了 R-A 一张。所以 V06 的"到共享输出才裁剪"**对 RAW 也能断言**，
  但逐样片的钳位行为要登记，反过来宣称"RAW 必保留扩展高光"同样不成立。见
  [09 §4](implementation/09-raw-adapter.md)。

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
crates/lumicraft-io/src/decode.rs      inspect / normalize 端到端接缝（含 RAW 分支）
crates/lumicraft-io/src/raw.rs         RAW 显影契约：trait、判据、无后端 stub（可移植）
crates/lumicraft-io/src/raw/apple.rs   全仓库唯一的 Apple FFI 接缝（CIRAWFilter → 工作像素）
fixtures/tools/                        夹具生成、独立复验、色彩数学、chunk 级 PNG 写入
scripts/probes/                        原子发布、平台接入、浮点路径探针（仅测量，不入库产物）
```

设计原则（写新代码时守住）：**平台耦合只能出现在一个文件里**，`lumicraft-core` 不得出现
路径／Apple 对象／WebView 像素封包；预览与导出必须消费同一份 `RenderPlan`。

## 7. 下一步顺序

1. ~~让用户确认 §3 的后端选择~~ → **已确认 B，登记为 D18**，可直接写 3.1。
2. ~~`3.1` 定 `RawDeveloper` trait~~ → **已完成**，见
   [09-raw-adapter.md](implementation/09-raw-adapter.md)。补一条本机测量：错误 hint 时滤镜
   **仍然建得出来**，但 `nativeSize` 报 `160×120` 且 `decoderVersion` 为 `nil`——两条判据都看得见
   回退，所以 `nativeSize` 与可空 `decoderVersion` **都要留**，别只信一条。
3. ~~`3.2` 建独立全尺寸显影对照~~ → **已完成**，见
   [10-raw-reference.md](implementation/10-raw-reference.md)。顺带得到一条影响 4.3／4.4 的事实：
   CI 的 8-bit 直出与 RGBAf 工作值单点可差到 12 码值，**成片必须自己从工作像素编码**，不能拿
   `writePNGRepresentation` 当等价输出。
4. ~~`3.3` 最小 `ParamSpec`~~ → **已完成**（[11](implementation/11-param-spec.md)）：
   三个 key 冻结、越界**报错**而非钳制，`ParamSpec::clamp` 直接删掉（当时只有自己的单测在用），
   `ParamSet` 只剩 `insert` 一个写入口。
5. ~~`3.4` 定 RAW 参数映射~~ → **已完成**（[12](implementation/12-raw-mapping.md)）：
   色温走 **mired 空间**（`mired₀ − offset×100`，实测响应在 mired 上线性、在开尔文上不对称），
   色调 `tint₀ + offset×100`；`RAW_MAPPING_VERSION = "1"`，`[-1,+1]` 全程单调可用。
   符号由独立扫描钉死：抬高 `neutralTemperature` **变暖**，所以正偏移要降 mired。
6. ~~`3.5` 曝光按源分流~~ → **已完成**（[13](implementation/13-exposure-split.md)）：
   `ExposurePlan::compile` 是唯一分流点，RAW 分支不产生增益步骤；漏调／双调／源错配都有审计，
   判据是 **+1EV 倍率落在 (1.2, 3.0)**（叠两次会跳到 ≈4.9），不是"看着变亮了"。
   留一条给 4.x 与文档口径：`filter.exposure` 不是纯线性增益（0→+1EV 实测 ×2.22 而非 ×2.0），
   与普通图的 `apply_linear_gain` **观感不等价**，别在验收与说明里当成同一件事。
7. `4.1` **已完成**（[14](implementation/14-plan-identity.md)）：两层身份——
   `imaging_id` 跨目标恒定，`plan_id` = 身份 + 目标。目标几何（尺寸／区域／DPR）
   **进不了快照**，`revision` 不进身份。`io::VersionTags` 已改成 core 的
   `ImageVersions` 别名，版本字段不再有第二份定义。摘要用带长度前缀的 FNV-1a/64，
   是**对照身份**而非防篡改指纹（原片防伪仍归 io 的 SHA-256）。
8. **第 4 节全部完成**（4.2 执行／4.3 输出变换／4.4 编码／4.5 发布／4.6 回归入口），
   证据见 [15](implementation/15-execution-and-output.md)、
   [16](implementation/16-publish-and-regression.md)。两条必须记住的事实：
   `image` 的 JPEG 编码器**不暴露取样与 ICC**，靠解析 SOF0 + 自拼 APP2 兜住，
   **换编码器要重跑 15 §4 全部断言**；`"ICC_PROFILE\0"` 是 12 字节，段号在第 12、13 字节。
   有损门槛只能按**平坦区**判——硬边缘的 DCT 过冲实测 9 码值，放锚点时别混。
9. **第 5 节全部完成**（[17](implementation/17-service-and-scheduling.md)）：服务独立成 `lumicraft-service`，不依赖 Tauri；RAW 两轴经 `working_with_axes` 在同一次显影里生效，曝光分流仍只有 3.5 一处；缓存键用 `imaging_id`，不做计划输出缓存；预算分项 + 租约归还；注入默认关闭。预算是进程内计数，不是 RSS 保证。
10. **第 6 节全部完成**（[18](implementation/18-desktop-integration.md)）：桌面新增独立生产验证页，走 dialog 插件选文件 → 生产服务 → 二进制 sRGB 帧；C02 原型页只作复现资料，不是生产路径。帧协议在可移植的 service crate，前端与 Rust 双侧校验；观测事件带 source/seq/task，内存与跨进程时钟边界显式标注。
11. 之后按 7.x 顺序；**7.x 才正式填 `verification.md` 的 22 项结论**，
   本节 e2e 通过不等于 V11–V13、V18–V20 已验收。

## 8. 红线提醒

未测／受阻不得当通过；不以放宽边界冒充通过；参数 `key` 发布后不改名，语义变化走
`engine_version`；不复制第三方代码／模型／素材；未经明确指示不 push、不打 tag、不改全局 git 配置。
新能力先在 change 目录写 proposal/design/tasks/spec，由**非作者**写 `review.md`，双审确认后再提交。
