# 02 · T02–T04 读片与解码路径

日期：2026-12-07。状态：**T02／T03／T04 核心实现完成**，定向自动化（T08）部分落地为真实样片 e2e。

## 1. 探测与分流（T02，`probe.rs` / `tiff.rs` / `heif.rs`）

- `Container` 新增 `Heic`；`Probe` 增加 `heic: Option<HeicVerdict>` 与 `tiff_image: Option<TiffImageInfo>`。
- **HEIC 判定（`heif.rs`，纯 Rust 有界解析）**：`ftyp` 品牌限 `heic`／`heix`；`meta → pitm / iinf(infe) / iprp(ipco+ipma)` 全链核对盒长、边界与引用；主项类型限 `hvc1`／`hvc2`／`grid`，`grid` 必须有 `iref dimg` 瓦片引用（真机 iPhone 大图是 grid + 48 块 hvc1 瓦片，实测）；`pitm` 指向不存在项报损坏，品牌不符／无 meta／主项非静态报不支持。越界、溢出、矛盾结构有界拒绝。
- **TIFF／RAW 区分（D1）**：相机 `Make`／EXIF 不再单独构成 RAW 证据。分三层：结构性原始证据（CFA 32803／LinearRaw 34892／DNGVersion，扫描 IFD 链 + SubIFDs，有界）→ RAW；无原始证据但 IFD0 是普通 RGB 主图（Photometric=2、SPP=3、8/16 位、无压缩、chunky、无 SubIFDs）→ 普通 TIFF；其余维持旧 Make 分流（保守，不改变未测 RAW 行为）。真机堆栈 TIFF（Make=Nikon）实测分流为普通 TIFF，四张登记 NEF 实测维持 RAW。
- `tiff.rs` 新增 `parse_tiff_image`（IFD0 主图结构：尺寸／位深／压缩／光度／SPP／方向／SampleFormat／PlanarConfig／SubIFDs／下一 IFD／ICC 字节）与 `tiff_raw_evidence`。

## 2. HEIC 平台适配层（T03，`heic_apple.rs`）

Apple 对象接缝文件（与 `raw/apple.rs` 同等约束）：

- 探测用**有界小图**（32px）取主项色彩空间的 ICC 字节，不构造全像素缓冲；正式解码用 `image_at_index(primary)` 全尺寸渲染。
- 位图上下文用**图像自身色彩空间**建立（RGBA16、`kCGImageAlphaPremultipliedLast` + `ByteOrder16Little`），码值与存储样本一一对应；色彩转换全部在规范化层用本仓库 ICC 机制完成（与 JPEG ICC 路径同一语义），P3 经 `RgbProfile` 解析转换。
- 方向只读不应用（`AppliedBy::Pending`），由规范化层按"至多一次"语义转向。
- `CGBitmapContextCreate` 绑定缺失，在接缝文件内直接 FFI 声明（SDK 头确认仍导出）。
- 实测真机样片：4032×3024、方向 1、Display P3 ICC（536 字节，RGB matrix/TRC）、解码 alpha 全 65535。

## 3. 源结论与规范化（`decode.rs`）

- `inspect`：HEIC 走 `inspect_heic`（平台属性）；TIFF 走 `inspect_tiff`（**只接受 T01 锁定变体**：单主图、无压缩、RGB、3 通道、16 位无符号、chunky；偏离逐条明确拒绝，不静默放宽）。TIFF 无 ICC 按 `AssumedSrgb`（与无声明 JPEG 同语义）；HEIC 无 ICC 报不支持（不能独立按 SDR 解释，不当作无配置 JPEG）。
- `normalize_with`：HEIC 经适配层解码（尺寸与探测不符即拒绝），ICC 转换共用既有 `code16_to_linear_srgb`；TIFF 走 `decode_to_rgba16`（`image` crate + `tiff` feature），16 位样本原样保留。
- 独立换算对照：工作值 == 独立解码码值的 `srgb_eotf(code/65535)`（抽样 >1000 像素，误差 < 1e-6）。

## 4. 版本标记决策

`SOURCE_INTERPRETATION_VERSION` 保持 `"1"`：既有受支持输入（JPEG／PNG／实测 NEF）的解释逐位不变，仅新增此前不存在的输入类别；新输入天然是新身份，无需版本区分。若后续改动既有输入的解释规则再 bump。

## 5. 实测证据

`cargo test -p lumicraft-io --test c25_inputs_e2e -- --ignored`（4 通过）：

- 真机 HEIC：探测→源结论→规范化全链通过，线性值域 [−0.025, 1.116]（P3→sRGB 扩展值由工作图承载）
- 堆栈 TIFF：普通图分流、AssumedSrgb、5600×3728、暗部级差保留（>50k 个不同线性值）
- TIFF 暗部数值：独立换算逐像素对照 < 1e-6
- NEF：CFA 证据维持 RAW 路由
