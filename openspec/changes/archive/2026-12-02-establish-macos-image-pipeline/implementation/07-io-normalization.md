# 2.x · 只读输入与普通图规范化

第 2 节落在 `lumicraft-core` 的 `work`／`grid` 与 `lumicraft-io` 的 6 个模块。
门禁（`./scripts/check.sh`：fmt / clippy `-D warnings` / test / 洁净度）全绿，
工作区共 **84 项测试通过**。

| 模块 | 行数 | 承担的任务 |
| --- | --- | --- |
| [core/work.rs](../../../../../crates/lumicraft-core/src/work.rs) | 416 | 2.6 工作图、溢出与扩展值 |
| [core/grid.rs](../../../../../crates/lumicraft-core/src/grid.rs) | 514 | 2.4 方向映射与区域坐标 |
| [io/input.rs](../../../../../crates/lumicraft-io/src/input.rs) | 246 | 2.1 限长只读输入与内容身份 |
| [io/probe.rs](../../../../../crates/lumicraft-io/src/probe.rs) | 240 | 2.1 按内容识别格式与厂商 RAW |
| [io/tiff.rs](../../../../../crates/lumicraft-io/src/tiff.rs) | 231 | 2.1/2.4 TIFF·EXIF 方向与 Make |
| [io/source.rs](../../../../../crates/lumicraft-io/src/source.rs) | 199 | 2.2 `SourceRef` 与分类状态 |
| [io/error.rs](../../../../../crates/lumicraft-io/src/error.rs) | 185 | 2.2 `stage + code` 稳定码 |
| [io/verify.rs](../../../../../crates/lumicraft-io/src/verify.rs) | 184 | 2.3 重取与身份核对 |
| [io/declarations.rs](../../../../../crates/lumicraft-io/src/declarations.rs) | 510 | 2.5 声明分流与 ICC 校验 |
| [io/icc.rs](../../../../../crates/lumicraft-io/src/icc.rs) | 596 | 2.5 ICC → 线性 sRGB 数值 |
| [io/decode.rs](../../../../../crates/lumicraft-io/src/decode.rs) | 695 | 2.1–2.6 端到端接缝 |
| [io/tests/fixtures_e2e.rs](../../../../../crates/lumicraft-io/tests/fixtures_e2e.rs) | 275 | 用真实夹具复验 V01/04/05/06 |

## 1. 用类型把契约钉死的地方

- **解码入口只接受 [`VerifiedBytes`](../../../../../crates/lumicraft-io/src/verify.rs#L18)**，
  而它只能由"已比对过内容身份"的路径构造。于是"先校验路径、再按路径重开给适配器"
  在类型上就写不出来（2.3、V03）。
- **`inspect(VerifiedBytes)` 完全不接收路径**：后缀不可能影响路由（2.1、V01）。
  测试用 `noext`／`lies.jpg`／`notes.txt`／`photo.NEJ` 四个名字读同一份 PNG 字节，
  断言 `container`／`identity`／`stored_size` 全等。
- **`IoError::Display` 只输出 `io.<stage>.<code> (note)`**，测试断言其中不含 `/`
  与文件名（2.2 的"不用本地路径作日志标识"）。
- **`SourceRef::log_label()` 只含内容身份短前缀 + 容器类别**。

## 2. 各条任务的可复核证据

### 2.1 只读输入与内容探测（V01、V02）

- 打不开分类：`not_found` / `permission` / `read_failed` 三者互不相同
  （[input.rs `missing_and_oversize_are_distinct_from_corrupt`](../../../../../crates/lumicraft-io/src/input.rs#L158)）。
- 空文件报 `corrupt`，超预算报 `memory_budget`，与 `unsupported_format` 分开。
- 非图像内容报 `unsupported_format`，**不是** `corrupt` 也不是 `not_found`
  （[decode.rs `non_image_is_unsupported_not_corrupt`](../../../../../crates/lumicraft-io/src/decode.rs#L672)）。
- RAW 伪装成 `.jpg`：仍按内容判成 RAW，并被普通图路径**拒绝**，错误文案点名
  "RAW 必须经显影适配器"（1.4 的静默预览教训直接写成了断言）。

### 2.2 SourceRef 与分阶段错误（V02、V03）

- `OrientationState` 三态可区分：`Missing` / `Declared` / `Illegal(v)`，
  且 `Illegal(0) ≠ Illegal(9) ≠ Missing`。
- `ColorLabel` 六类互不合并，`is_actionable()` 只放行 ICC／声明 sRGB／假设 sRGB。
- `AppliedBy` 三值显式记录方向应用者，`Pending` 是初始态。

### 2.3 字节重取与身份核对（V03）

- 同尺寸、同 PNG 魔数开头的原地替换 → `identity / source_changed`
  （[verify.rs](../../../../../crates/lumicraft-io/src/verify.rs#L128)），断言替换前后字节数确实相同。
- 文件被删 → `not_found`，与源变化不同类。
- 已核对缓冲持有的是当初那份字节：核对之后再改文件，缓冲内容不变，
  而任何"再读一次"都必须重新过身份门。
- **未做**：会话驱逐后重读、导出断点注入 —— 需要 5.6 的注入点，留给 3.x/5.x。

### 2.4 方向映射与区域坐标（V04、V07、V12）

- `canonical_to_stored` / `stored_to_canonical` 在 **320×192 整幅网格逐像素**互为逆，
  且 8 个方向都是**双射**（无重复、无遗漏）——重合或缺角都会立刻失败。
- 与 1.3 的期望表对齐的**黄金向量**：`fixtures/expected/c03_direction_table.json` 里
  `corner_TL`/`corner_BR` 的 stored 坐标被硬编码进测试，实现与夹具表谁改了就报错。
  这条测试抓到我写反了 6／8 的正逆映射（第二次犯在同一对上，已把推导依据写进注释）。
- 区域是半开区间：`x+width == bounds` 合法、`x == bounds` 越界；
  `x + width` 溢出 `u32` 时报错而不是回绕成合法区域。
- 端到端：[fixtures_e2e `directions_match_expected_table`](../../../../../crates/lumicraft-io/tests/fixtures_e2e.rs)
  对 11 组 × 2 容器共 **164 项断言**通过，含缺失方向与非法 0／9。

### 2.5 声明分流与色彩转换（V05）

- macOS 自带 profile 把 sRGB 曲线写成 `para` **函数 3**（本机实测：
  `g=2.4, a=1/1.055, b=0.055/1.055, c=1/12.92, d=0.04045`）。
  实现只接受能对上这组常数**且分段处连续**（跳变 <1e-3）的编码，其它函数类型一律
  `unsupported_color`——不做近似。
- Rust 引擎对**真实系统 Display P3 profile** 的结果与 1.3 登记的 Little CMS 期望值
  **逐通道一致**：`(124,240,244) → (64,243,246)`。
- 端到端（真实 PNG 像素 → 工作图 → `encode_u8`）在全部 strict 色块上满足 **≤2 码值**；
  同时断言至少一个色块因转换移动 ≥8 码值，即"不是只重贴标签"。
- 四类异常声明全部拒绝进入工作空间且**不被归为无声明**：
  `iCCP+sRGB` 冲突、iCCP 损坏、iCCP 截断、仅 `gAMA`+`cHRM`。
  无声明 → `AssumedSrgb` 且可继续。

### 2.6 工作图与精度边界（V06、V17）

- 分配前 `checked_mul` 估算，`estimate_bytes(5568, 3712) == 330,694,656`，
  与设计稿的 ~315 MiB 吻合；`u32::MAX` 边长报溢出而不是去分配。
- 行长独立于宽度（允许外部解码器的对齐填充），过短即报错。
- `apply_linear_gain` 不钳位：EV+1 后 R 通道最大值实测 `2.0`，负值保持为负。
- `normalize_fully_transparent` 把 `A==0` 归零，测试同时验证不误伤半透明像素。
- `Debug` 实现不输出像素值（诊断不得带图像数据）。
- 端到端：16-bit 灰阶夹具的相邻级差（0/1、1/2、32767/32768）在工作图里仍可区分；
  8-bit 输出会并档——正好是"不能先读 RGBA8 再升精度"的正反两面。

## 3. 这一节里我自己写错并被测试抓到的四处

| 错误 | 抓到它的测试 |
| --- | --- |
| 方向 6／8 的正逆映射写反 | grid 整幅网格往返恒等测试 |
| `f32.to_be_bytes()` 当成整数序列化，profile 数值全成垃圾 | icc 解析后矩阵与期望值比对 |
| 自造"损坏 ICC"只改了可选标签签名，校验器看不见 | e2e 声明分流测试 |
| e2e 里拿线性值直接 ×255 与 8-bit 期望比（漏了 sRGB 编码） | 同一条测试报出 [13,229,235] vs [64,243,246] |

## 4. 明确未完成 / 边界

- **e2e 测试是 `#[ignore]`**：夹具产物在 `artifacts/` 下不入库，CI 上没有。
  上面的通过数字来自本机执行：
  `cargo test -p lumicraft-io --test fixtures_e2e -- --ignored`。
  正式记入 V04–V06 结论由任务 7.1 完成，本节不代替它勾选。
- **JPEG 端到端只验证了方向与无声明路径**；带 ICC 的 JPEG（`c_wide.jpg`）在 e2e 中
  未做 strict 色块比对（生成器给它的期望是源码值经 P3→sRGB 的独立参考，
  而有损解码的中位值仍需按 V05 口径单独登记），留给 7.1。
- **RAW 的"适配器已校正不得双转"只做了类型层面的约束**（`AppliedBy::Adapter` 时不动像素），
  真 RAW 证据在 3.1／V07。
- `image` crate 的 JPEG 解码在本机与 Pillow 逐点一致（角点 235/28/36 相同），
  但**未覆盖** CMYK／带 Adobe APP14 的 JPEG；这类输入目前会走 `assumed_srgb`，
  是否在 C03 拒绝需要在 4.x 之前定一条。
- 无 `unsafe`、无新许可风险：新增依赖只有 `sha2`、`flate2`（rust 后端）、`image`
  （只开 png/jpeg），均为 MIT OR Apache-2.0。
