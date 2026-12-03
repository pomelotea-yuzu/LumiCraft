# 3.2 · 独立全尺寸显影对照与几何见证

日期：2026-12-02。状态：**对照已建立并在本机三张真 NEF 上跑通；不是 V07 的验收结论**（填表在 7.2）。
本页记录对照工具、它与被测接缝的差异、以及它新钉住的判据。任务文本见 [tasks.md 3.2](../tasks.md)。

## 1. 对照工具

[`scripts/probes/raw_reference.swift`](../../../../../scripts/probes/raw_reference.swift)——**只作测量**，
不进运行依赖、不被产品路径调用、与 `raw/apple.rs` 不共用一行代码：

```bash
swiftc -O scripts/probes/raw_reference.swift -o /tmp/raw_ref
mkdir -p artifacts/c03-raw-ref
/tmp/raw_ref datasets/raw-samples/_DSC3505.NEF artifacts/c03-raw-ref
/tmp/raw_ref datasets/raw-samples/_DSC6640.NEF artifacts/c03-raw-ref
/tmp/raw_ref ~/Pictures/精选/_DSC2916.NEF        artifacts/c03-raw-ref
cargo test -p lumicraft-io --test raw_reference_e2e -- --ignored --nocapture --test-threads=1
```

产物 `<stem>.json`（锚点与诊断）与 `<stem>.png` 落在 `artifacts/c03-raw-ref/`（不入库）。
对照测试先按 JSON 里登记的 SHA-256 **复算原片身份**才使用，防止"对照与被测吃的不是同一份文件"。

刻意与被测接缝不同的三处，避免自己对自己：

| 维度 | 被测（`raw/apple.rs`） | 对照 |
| --- | --- | --- |
| 滤镜入口 | `CIRAWFilter(imageData:identifierHint:)`，字节 + 内容推出的厂商 UTI | `CIRAWFilter(imageURL:)`，不给 hint |
| 渲染 | 同步 `CIContext.render(toBitmap:…)` | `CIRenderDestination` + `startTask(toRender:to:)` + `waitUntilCompleted` |
| 载体 | 只有 Rust 工作像素 | 另出一张 8-bit sRGB PNG，由 Rust 的 `image` 解码器独立读回 |

## 2. `CIRenderDestination` 的三个坑（不显式钉住，对照本身就是错的）

| 属性 | 默认 | 不设置的后果 | 本页取值 |
| --- | --- | --- | --- |
| `isFlipped` | `false` | 逻辑坐标是**笛卡尔**的，`false` 时内存首行是**图像底行** → 与被测路径逐点反号 | `true` |
| `colorSpace` | bitmap 目标默认 **sRGB（带 gamma）** | 拿到的是编码后值，不是线性工作值 | `extendedLinearSRGB` |
| `isDithered` | 可能为真 | 掺伪随机噪声，逐样本比对直接失效 | `false` |
| `isClamped` | 格式支持扩展域时默认 `false` | 显式关掉，免得日后换格式悄悄夹掉 `>1` | `false` |
| `alphaMode` | 按初始化对象推断 | 非预乘契约要写死 | `.unpremultiplied` |

另外：`CIContext.task(from:to:)` 在本机 SDK 上**不存在**，实际 API 是
`try ctx.startTask(toRender: image, to: destination) -> CIRenderTask`。08 里"绑定未覆盖
`task(from:to:)`"这条观察仍然成立，但产品路径本来就没用它。

## 3. 对照给出的事实

### 3.1 默认设置与零调整基准

| 样片 | decoder | IFD0 方向 | native | 输出尺寸 | `exposure` | `baselineExposure` | 中性色温 | 中性色调 | 其他默认 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| R-A `_DSC3505` | 8 | 1 | 5568×3712 | 5568×3712 | 0 | 0.300 | 4766.54 K | +11.180 | gamutMapping / highlightRecovery / lensCorrection 均开 |
| R-B `_DSC6640` | 8 | 1 | 5568×3712 | 5568×3712 | 0 | 0.300 | 4900.69 K | +1.383 | 同上 |
| R-C `_DSC2916` | 8 | **6** | 5568×3712 | **3712×5568** | 0 | 0.350 | 3718.27 K | −8.829 | 同上 |

中性列就是选型 §4 说的"零调整基准"——**解码器原始中性值，不是任何 UI 数字**。
3.4 的两轴映射以它们为原点，映射表版本记进 `RAW_MAPPING_VERSION`。

### 3.2 与被测接缝的像素一致性

`adapter_matches_the_independent_reference_at_asymmetric_anchors`：9 个不点对称锚点
（四角、中心、三处偏心点）× 3 张 × 4 通道 = 108 个样本，
**最大偏差 2.98e−8**。URL 入口 vs 字节入口、`render:toBitmap:` vs `CIRenderDestination`
——两条路径在浮点噪声内一致。

### 3.3 行序与方向

`reference_png_pins_row_order_and_orientation`：40×40 网格、每张 1600 点，把同一张 PNG 按
"首行=顶行"和"首行=底行"两种解释各比一次：

| 样片 | 恒等解释 | 翻行解释 |
| --- | --- | --- |
| R-A | 2.25 码值 | 43.97 码值 |
| R-B | 1.12 码值 | 40.49 码值 |
| R-C | 2.11 码值 | 33.16 码值 |

恒等比翻行好 **15–40 倍**，这是判决式的而不是靠放宽容差得到的结论：
**`CIContext.render(toBitmap:)` 写出的首行确实是图像顶行**，09 §6 的"行序未证"就此关闭。

R-C 另外给出一条独立见证：**输出（3712×5568）是内嵌预览（5568×3712）的转置**。
预览不转向、输出转向 ⇒ 方向由显影应用且只应用一次。

### 3.4 与内嵌预览的差异

对照自己算的 200×200 归一化网格（120 000 采样，与接缝无关）：

| 样片 | 预览差异 max | mean | `identical_to_preview` |
| --- | --- | --- | --- |
| R-A | 0.533 | 0.338 | 否 |
| R-B | 0.663 | 0.308 | 否 |
| R-C | 1.000 | 0.135 | 否 |

交付的像素不是内嵌预览——V07 要的"非预览证据"到这里是**对照侧独立算出来的**，
不是被测路径自证。

## 4. 新发现：CI 的 8-bit 直出不等价于工作像素

`CIContext.writePNGRepresentation(of:format:.RGBA8, colorSpace:sRGB)` 与 RGBAf 工作值之间：
恒等解释的网格均值 1.1–2.3 码值，**单点最大 12 码值**（`_DSC6640` (4788,445) R 通道 122 vs 110）。
这不是错位（区块均值只差 3–10），也不是 gamma 漏套（补上后从 73 降到 12），而是 CI 那条
8-bit 输出路径在饱和／高频处的固有差。

**影响 4.3／4.4**：成片必须从 Rust 侧工作像素自己编码并自己写 sRGB 声明，
**不能**图省事拿 CI 的 PNG／JPEG 直出当"等价输出"，否则导出与预览两套算法（红线）之外，
还会带上这最多 12 码值的未知偏差。顺带：`writePNGRepresentation` 需换一个
**默认工作色彩空间**的 `CIContext`——用 `workingColorSpace: NSNull()` 那个 context 写 PNG
会把线性值原样落盘（本机实测偏差 73 码值）。

## 5. 仍未闭合

| 缺口 | 说明 | 归属 |
| --- | --- | --- |
| 非预乘 alpha | RAW 全不透明（对照实测 alpha 区间 [0.9999996, 1.0000004]），预乘与否**在这条路上观察不到**。已核对照侧显式 `alphaMode = .unpremultiplied` 与被测一致，但要真正证伪得靠带部分透明的源 | 普通图侧由 2.6 的透明夹具覆盖；导出侧 4.3 |
| 参数两轴映射 | 中性基准已拿到（§3.1），符号／比例／可用区间未定 | 3.4 |
| V07 正式结论 | 本页是证据，不是验收 | 7.2 |
