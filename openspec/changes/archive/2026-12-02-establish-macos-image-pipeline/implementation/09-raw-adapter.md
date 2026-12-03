# 3.1 · RAW 显影接缝（macOS 适配器落地与判据）

日期：2026-12-02。状态：**已实施并在本机真样片跑通；不是 V07／V10 的验收结论**——
逐条 22 项要到 7.x 才填，本页只登记接缝形状与它已给出的证据。
后端选型见 [08](./08-raw-backend-recommendation.md) 与 `decisions.md` **D18**。

## 1. 接缝形状

| 位置 | 职责 |
| --- | --- |
| [raw.rs](../../../../../crates/lumicraft-io/src/raw.rs) | 可移植契约：`RawDeveloper` trait、`RawRequest`／`RawDevelopOutput`／`RawAdapterInfo`／`RawNeutral`／`RawSettings`、`require_uti`、`RAW_MAPPING_VERSION`，以及 `UnsupportedRawDeveloper` |
| [raw/apple.rs](../../../../../crates/lumicraft-io/src/raw/apple.rs) | **全仓库唯一**出现 Apple 对象与裸指针的文件 |
| [decode.rs](../../../../../crates/lumicraft-io/src/decode.rs) | `inspect` 的 RAW 分支（`inspect_raw`）与 `normalize` 的显影分支（`develop_raw`） |

trait 分两个入口，因为 `inspect` 不能为了拿元数据先渲染 300 MiB：

```rust
fn has_backend(&self) -> bool;
fn probe(&self, req: &RawRequest<'_>)   -> Result<RawAdapterInfo, IoError>;   // 只建滤镜
fn develop(&self, req: &RawRequest<'_>) -> Result<RawDevelopOutput, IoError>;  // 全尺寸像素
```

守住的原则：**Apple 对象与裸指针不出 `apple.rs`**。出口是 Rust 自有的 `WorkingImage`
（扩展线性 sRGB、`f32` RGBA、非预乘、带真实 stride），加一份 Rust 结构的诊断。
`lumicraft-core`、桌面壳、`decode.rs` 都不知道 `CIImage` 存在。

刻意没做的三件事，都是为了避免"半条实现"：
- `RawSettings` 只有 `exposure_ev`。色温／色调两轴要 3.4 的正负探针定案才进得来，
  在此之前不放占位字段，免得按猜好的比例先上屏。
- 不缓存 `CIContext`：适配器是 ZST，无跨线程共享状态；是否复用由 5.5 用数据决定。
- 不加 `platform_has_raw()` 之类的探测开关：调用方要的结论已经在错误码里。

## 2. 硬断言与它们的依据

| # | 判据 | 依据／证据 |
| --- | --- | --- |
| A | hint **只能**由内容推出（`Container::ciraw_uti`）；无 UTI 直接 `open/unsupported_format` | 1.4：NEF 在 ImageIO 里只报 `public.tiff` |
| B | 滤镜创建失败 → `decode/raw_decode_failed` | `filterWithImageData:identifierHint:` 返回 `nil` |
| C | **`decoderVersion` 为 `nil` → 报错**，不放行像素 | 本机实测：错误 hint 时滤镜**照样建得出**，只有这一条能拦住（§3.2） |
| D | `nativeSize` 必须非零、在预算内、可无损转 `u32` | 回退态报 160×120，与真机 5568×3712 差两个数量级 |
| E | 渲染尺寸必须等于 `oriented(nativeSize, IFD0 Orientation)` | 拦住"漏转／双转／被缩略图顶替"三种情况（V07 核心） |
| F | 预算在分配**之前**收账 | `check_develop_dims` + `estimate_bytes`（V17） |
| G | 渲染用同步 `render:toBitmap:` | 返回即完成，"渲染未完成不得交付像素"由调用形式本身保证 |
| H | 目标格式固定 `CIFormat.RGBAf` + `extendedLinearSRGB`，行跨距 64 字节对齐 | 平台整数缓冲会把 16-bit 塌成 8-bit（1.4 §1.3） |
| I | 非 macOS 不编译 Apple 模块，且**先**按内容拒掉非 RAW／未知厂商 | 否则一个 PNG 也会被报成"平台没有后端"，V02 分流会糊 |

## 3. 本机实测

### 3.1 真样片端到端

`cargo test -p lumicraft-io --test raw_e2e -- --ignored --nocapture --test-threads=1`（2026-12-02，
macOS 27.2.1／M5 Pro，调试构建）：

| 代号 | 文件 | decoder | native | IFD0 方向 | 显影尺寸 | R 区间 | `>1` 像素 | `<0` 像素 | alpha |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| R-A | `_DSC3505.NEF` | 8 | 5568×3712 | 1 | 5568×3712 | [−0, 0.925215] | 0 | 168 918 | [1, 1] |
| R-B | `_DSC6640.NEF` | 8 | 5568×3712 | 1 | 5568×3712 | [−0, 1.036038] | 3 536 | 3 | [0.9999996, 1.0000004] |
| R-C | `_DSC2916.NEF` | 8 | 5568×3712 | **6** | **3712×5568** | [−0, 1.101119] | 17 869 | 5 613 136 | [0.9999996, 1.0000004] |

R-C 那行是 V07 最想要的一条：期望尺寸来自 **IFD0 的 `Orientation=6`**（本机另用独立 TIFF 遍历
核对过三张的方向值），显影结果按它交换了宽高——方向由适配器应用且**只应用一次**。

同一输入同一设置的两次显影逐样本相等（`same_input_and_settings_develop_identically`），
这是 V16 缓存身份与 V09 单轴复位的前提。

### 3.2 错误 hint 由哪一道拦住

`cargo test -p lumicraft-io --lib -- --ignored --nocapture`：

```
public.tiff            → io.decode.raw_decode_failed (decoderVersion 为 nil：显影回退到内嵌预览)
com.canon.cr2-raw-image → io.decode.raw_decode_failed (decoderVersion 为 nil：显影回退到内嵌预览)
com.sony.arw-raw-image  → io.decode.raw_decode_failed (decoderVersion 为 nil：显影回退到内嵌预览)
```

三条都**不是**"创建失败"：`CIRAWFilter` 收到错误 hint 仍返回对象。回退态的读数由
`records_which_guard_catches_the_silent_fallback` 登记：

```
public.tiff             : decoderVersion 为 nil=true  nativeSize=160x120
com.canon.cr2-raw-image : decoderVersion 为 nil=true  nativeSize=160x120
```

也就是说 **C 与 D 都看得见静默回退**，08 的"主判据用 `nativeSize`"排序站得住，但
`decoderVersion` 不能只当辅助——它是唯一能在"滤镜已建出、尺寸看起来也自洽"之前就把回退
拦下来的信号（判据 E 依赖 `nativeSize`，若只留 E，一个恰好同尺寸的降级路径仍会漏网）。
两条都保留。成功态下绑定 getter 与可空 `msg_send` 读数一致
（`nullable_read_agrees_with_the_binding_on_the_success_path`）。

### 3.3 注入失败与预算

- 砍到 64 KiB 的真 NEF：不交付"半张图"——要么明确失败，要么仍是全尺寸且逐样本有限
  （`truncated_raw_never_delivers_a_quiet_partial_result`）。
- 只有 IFD0 `Make` 的伪 NEF：`inspect` 报 `decode` 阶段错误，不会给出源结论。
- 1000 像素预算：`budget/memory_budget`，在拿到内存之前失败。
- 无后端路径（`UnsupportedRawDeveloper`）：稳定码 `io.decode.unsupported_format`，
  且 PNG／JPEG／TIFF／未知厂商都先被判成 `open/unsupported_format`。

## 4. 修正一条"已核实事实"

HANDOFF §4 与 08 本机补测都写着"**扩展高光不存在**：`RGBAf` 读回时 0EV 与 +2EV 的 R 通道都没有
`>1` 的像素，钳位发生在 `CIRAWFilter` 内部"。本机的正式接缝不成立：

- R-B 有 **3 536** 个 `>1` 样本（上界 1.036038），R-C 有 **17 869** 个（上界 1.101119）；
  R-A 确实是 0 个——1.4 那次测的就是 R-A，**以一张推广成了全体**。
- 同时负值也活着（R-A 168 918、R-C 561 万个，量级 ~1e−9），说明工作缓冲确实是扩展域而非 `[0,1]`。

影响：V06 的"到共享输出才裁剪"**可以对 RAW 断言**，不必只限定普通图；但逐样片的钳位行为仍要
登记，不能反过来宣称"RAW 一定保留扩展高光"。已同步改 HANDOFF §4。

## 5. 依赖与许可

`[target.'cfg(target_os = "macos")'.dependencies]`（非 macOS 完全不引入）：

| crate | 版本 | license |
| --- | --- | --- |
| `objc2` | 0.6.5 | MIT |
| `objc2-foundation` | 0.3.2 | MIT |
| `objc2-core-foundation` | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| `objc2-core-graphics` | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| `objc2-core-image` | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| （传递）`objc2-metal`／`block2`／`dispatch2`／`objc2-encode`／`objc2-exception-helper` | — | MIT 或 Zlib/Apache/MIT |

全部与 MIT 兼容，满足 D9 红线；这些版本已在 `Cargo.lock` 里（桌面端 tauri 链原本就带），
本次没有引入新版本。

`unsafe` 只在 `apple.rs` 以带 `reason` 的 `#[expect(unsafe_code, ...)]` 局部放开：**生产接缝 4 处**
（`develop`、`Opened` 的滤镜创建与读数、`decoder_version` 的可空 `msg_send`、`new_context`），
外加 1 处测试里的绑定对照；每处都配 `SAFETY` 注释，不整模块允许。
workspace 的 `unsafe_code = "deny"` 与 Clippy 门禁不变。

## 6. 还没证到的（别当已过）

| 缺口 | 归属 |
| --- | --- |
| ~~行序~~ → 已由 [10 §3.3](./10-raw-reference.md) 钉住（恒等 1.1–2.3 vs 翻行 33–44 码值）。**非预乘**仍观察不到：RAW 全不透明 | 4.3／普通图侧 2.6 |
| 参数映射（两轴符号／比例／可用区间）与 `RAW_MAPPING_VERSION` 的实际取值 | 3.4 |
| 解码器版本**显式选定**（不自动挑最高）与干净系统断网首开／导出 | 08 放行顺序 3，落 7.x |
| 冷／暖显影耗时与峰值内存在正式接缝上的数值 | 6.3／7.4 |
| V07／V10 的正式结论 | 7.2 填 `verification.md` |

## 7. 复跑

```bash
cargo test -p lumicraft-io --offline                                  # 可移植单测（本机 60 项）
cargo test -p lumicraft-io --offline --lib  -- --ignored --nocapture  # 错误 hint 判据（需样片）
cargo test -p lumicraft-io --offline --test raw_e2e -- --ignored --nocapture --test-threads=1
```

样片按 `artifacts/c03-probe/sample-register.txt` 的 SHA-256 逐份复算后才使用；缺样片直接
panic 报"该样本记 blocked 而非跳过"，不会被读成通过。

可移植侧另做一次编译核对：把 `raw.rs` 的 `target_os = "macos"` 临时改成别的名字后
`cargo check -p lumicraft-io` 零告警通过，说明 Apple 依赖确实没渗进非 macOS 分支
（本机只装了 `aarch64-apple-darwin` target，真正的 Linux 结论仍以 CI 的 ubuntu job 为准）。
