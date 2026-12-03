# 1.4 · 平台接入办法对比

> 后续选型意见及补测见 [C03 RAW 显影后端选型建议](08-raw-backend-recommendation.md)，含 `rawler` 许可证核对；本文保留原试验和当时的方案 A 记录。

测量工具（不入库产物，代码入库，Release 运行不依赖它们）：

- [`scripts/probes/colorpath.swift`](../../../../../scripts/probes/colorpath.swift) — 同一份不可变字节走 ImageIO / CIRAWFilter
- [`scripts/probes/rust_linear_path.rs`](../../../../../scripts/probes/rust_linear_path.rs) — Rust 侧扩展线性缓冲成本
- 复用 1.3 的夹具与 1.2 登记的 `R-A`／`R-C`／`P-A`

环境：macOS 27.2.1（26B131）、Apple M5 Pro、SDK `MacOSX.sdk`。

```bash
swiftc -O scripts/probes/colorpath.swift -o /tmp/colorpath
rustc -O scripts/probes/rust_linear_path.rs -o /tmp/rustpath
/tmp/colorpath image <file> [--dump out.raw] [--dst profile.icc]
/tmp/colorpath raw <file> --iters 3
```

## 1. 四个必须记录的坏结果

### 1.1 RAW 的"成功"不代表显影了 RAW（V10 的静默回退）

`CIRAWFilter(imageData:identifierHint:)` 在 hint 缺失或不匹配时**不报错**，直接给内嵌预览：

| 调用 | nativeSize | outputImage | previewImage | decoderVersion |
| --- | --- | --- | --- | --- |
| `imageData:`，hint = `nil` | **160×120** | 160×120 | 160×120 | **空** |
| `imageData:`，hint = `public.nikon-nef` | **160×120** | 160×120 | 160×120 | **空** |
| `imageData:`，hint = `com.nikon.raw-image` | **5568×3712** | 5568×3712 | 5568×3712 | **8** |
| `CIRAWFilter(imageURL:)` | 5568×3712 | 5568×3712 | 5568×3712 | 8 |

`R-A`、`R-B`、`R-C`、`R-D` 四张表现一致。结论：

- **字节入口是可用的**——`imageData:identifierHint:` 配合正确的厂商 RAW UTI，
  显影结果与 URL 入口完全相同，满足"探测／解码消费同一份不可变字节"的设计要求；
- 但**失败是静默的**：`decoderVersion` 为空 + `nativeSize` 等于缩略图尺寸，就是回退到内嵌预览。
  3.1 必须把它做成硬断言（非空 decoder 且 nativeSize 合理），不能只看"对象创建成功／有输出图"。

### 1.2 把 RAW 交给通用 ImageIO 会拿到缩略图，且不区分后缀

```text
CGImageSourceCreateWithData(NEF bytes) → type = public.tiff → image[0] = 160×120 8-bit
改名成 nef-as-.jpg → 仍然 type = public.tiff → 仍然 160×120
```

即：**ImageIO 把 NEF 认成 TIFF**（NEF 是 TIFF 容器），通用解码路径给出的就是内嵌缩略图。
这同时说明 V01"RAW 不被路由到 JPEG／普通解码"不能靠 ImageIO 的类型判定完成——
必须自己按内容识别厂商 RAW UTI（`com.nikon.raw-image` 等）再决定路由。

### 1.3 平台的 **整数** 像素路径不保留 16-bit；float 路径可达但不给"扩展范围"

对 1.3 的 16-bit 灰阶夹具（输入 R 通道相邻值 `0,1,2,3,32767,32768,65532,65533,65534,65535`）：

| 目标缓冲 | 实测首行 R | 判定 |
| --- | --- | --- |
| RGBA16（`CGContext` bpc=16） | `0 256 512 768 255 511 65279 65535` | **先塌到 8-bit 再放大**（1→256=1/255·65535），V06 直接不成立 |
| RGBA8 | `0 0 0 0 254 254 255 255` | 8-bit 预期行为 |
| `CGContext` bpc=32 + `kCGBitmapFloatComponents` | 垃圾值／全 0 | 该组合不可用，且分配不报错 |
| `CIFormat` 的 `.RGBA16Float` | — | 该成员名不存在（我当时据此误判"拿不到 float"） |

**修正（2026-12-02 二次实测，`scripts/probes/ci_float_path.swift`）**：float 路径是**可达**的——
正确名字是 `CIFormat.RGBAf`（对应 `kCIFormatRGBAf`），走公开 API
`CIContext.render(_:toBitmap:rowBytes:bounds:format:colorSpace:)` 即可：

| 输入 | 顶行 R 逐像素实测 | 判定 |
| --- | --- | --- |
| 16-bit 灰阶 PNG（无声明）→ RGBAf + `extendedLinearSRGB` | `0.000000 0.000015 0.000031 0.000046 0.996109 0.996124 0.999985 1.000000` | **恰为 `code/65535`**：16-bit 相邻级差完整保住，未塌成 8-bit |
| `R-A` NEF，`filter.exposure = 0` → RGBAf | R ∈ [−2.06e−09, 0.92521]，>1 的像素 **0 个** | 无扩展高光 |
| `R-A` NEF，`filter.exposure = +2EV` → RGBAf | R ∈ [−2.33e−09, 1.00000]，>1 的像素 **0 个** | **高光是被 CIRAWFilter 自己的显影曲线钳掉的**，不是渲染路径钳的 |

两条由此明确：

1. **平台能把像素交成 `f32` 且保住 16-bit**，所以"必须由我们自己的解码器出 16-bit 真值"这句
   下得太死；正确表述是"**不能走平台的整数缓冲**（RGBA8/RGBA16），float 缓冲可用"。
2. **不能把"拿到 float"当成"拿到扩展值"**。RAW 侧 `>1` 一个都没有，负值只有 ~1e−9 的色匹配
   数值噪声。因此 V06 的"到共享输出阶段才裁剪"**只能对普通图断言**；RAW 要改成
   "记录解码器自身的钳位行为"，不得宣称工作层保留了扩展高光。
3. 顺带一条陷阱：上面那次 16-bit 读数说明平台把这个无声明 16-bit 灰**当作已是线性**
   （输出 `code/65535`，而不是 sRGB EOTF 后的值）。所以"float = 已线性化"不成立，
   传递函数由谁应用必须我们自己显式决定并登记。

### 1.4 ImageIO 分不清"损坏／冲突／仅 gamma-chrm"这三类声明

| 夹具 | ImageIO 报的 profile | 问题 |
| --- | --- | --- |
| `c_corrupt_icc.png`（iCCP 负载被改写） | `"This profile has no description tag"` | **仍报 `has_icc = true`**，不当损坏 |
| `c_conflicting.png`（`iCCP(P3)` + `sRGB` 同时存在） | `"Display P3"` | **静默择一**，不报冲突 |
| `c_gamma_chrm_only.png`（仅 `gAMA`+`cHRM`） | `none` | **与"完全无声明"混同**，V05 明确禁止 |
| `o_dir_6.png` | `exif_orientation = 6` | PNG `eXIf` 能被读出 ✔（这条是好的） |

结论：**声明分流必须由我们自己按块级证据判定**（PNG 的 `iCCP/sRGB/gAMA/cHRM` 组合、
JPEG 的 APP2/APP1 段），ImageIO 的属性只能作为补充，不能作为判定依据。

## 2. 可用的部分（应当保留）

| 能力 | 载体 | 实测 |
| --- | --- | --- |
| 内容类型 | `CGImageSourceGetType` | `public.png` / `public.jpeg` ✔；**NEF→`public.tiff`**（不能当 RAW 判据） |
| 尺寸／方向 | `CGImageSourceCopyPropertiesAtIndex` + TIFF 字典 | JPEG、PNG（`eXIf`）方向 1/6 均正确读回 |
| ICC 转换 | `CGContext.draw` 指定目标色彩空间 | 小图 ~0.5–1.6 ms，全尺寸 5568×3712 RGBA8 **184.8 ms** |
| RAW 显影（字节入口） | `CIRAWFilter(imageData:identifierHint:)` | 冷首显影 **38.7–50.5 ms**，暖 **8.5–9.8 ms** |
| RAW 解码器版本可控 | `decoderVersion` / `supportedDecoderVersions` | 本机 `["7","8","9"]`，可用于把显影结果钉进 `engine_version` 与缓存键 |

## 3. 成本与内存（同一不可变输入）

| 项 | 5568×3712 普通图 | 说明 |
| --- | --- | --- |
| 一次读入 8.2 MB JPEG | 1.07 ms | 受限只读输入 |
| ImageIO 解码 → RGBA8 | 184.8 ms | 含 ICC 转换到 sRGB |
| RGBA8 缓冲 | 82,673,664 B ≈ **78.8 MiB** | 探针 dump 实测 |
| 进程 RSS（该探针，仅小图集合） | 172.1 MiB | 不是应用峰值，只作平台侧量级参考 |
| RAW `R-A` 显影后 RSS | 69.9 MiB | 同上口径 |
| **Rust：RGBA8 → f32 线性工作缓冲** | 330,694,656 B ≈ **315.4 MiB**，**31–38 ms** | 单线程；与设计估的 315 MiB 吻合 |
| Rust：EV=+1 后 R 通道最大值 | **2.00000000** | 扩展值活到共享输出阶段，未被提前钳位 |
| Rust：EV=−1 后 R 最大值 | 0.5 | 倍率 0.5 ✔（V08 参考表口径） |
| Rust：192×320 → 96×160 预乘线性缩放 | 0.283 ms | 小图，非预算瓶颈 |

## 4. 依赖、许可与最低 API

| 方案 | 构建依赖 | 运行依赖 | 许可 | 最低 API | 能否提供可验证字节入口 |
| --- | --- | --- | --- | --- | --- |
| **A. 平台桥（Swift/ObjC）：ImageIO 元数据 + CIRAWFilter 显影 + Rust 自有像素链** | 构建期 `swiftc`/`clang` + 桥接代码 | 系统框架，无额外运行时；**无脚本、无外部二进制** | 系统框架无需分发 | **macOS 12.0**（`CIRAWFilter` 新类，SDK 头文件 `NS_CLASS_AVAILABLE(12_0, 15_0)`） | ✔（`imageData:` 已实测等价于 URL 入口） |
| B. 纯 Rust crate 接 CoreImage（`objc2-core-image`） | Cargo 依赖 + 链接系统框架 | 同上 | `objc2` 系 MIT/Apache-2.0，与 MIT 兼容 | 同 A | ✔；`v0.3.2` 已绑定 `CIRAWFilter`（含 `filterWithImageData_identifierHint`、`nativeSize`、`orientation`、`exposure`、`neutralTemperature/Tint`、`previewImage`）与 `CIRenderDestination`。注意 **未绑定 `CIContext.task(from:to:)`**，且 `decoderVersion` 返回**不可空** `Retained<NSString>`。`unsafe` 面在方法级，见 [08](08-raw-backend-recommendation.md) |
| C. `rawler` crate 纯 Rust RAW 解码 | 仅 Cargo | 无 | **LGPL-2.1**（已核对该版 `Cargo.toml` 与 `LICENSE`；本表此前误记为 MIT/Apache-2.0） | 任意 | ✔，但**许可不按现行政策视为可直接交付的替代品**；且机型覆盖与 Apple 解码器不同源，切换等于放弃 C02 已验证结论 |
| D. 运行时子进程桥（C02 的 `bin/rawdev` 模式） | 需 `swiftc` **在运行时或安装前** | ✘ 需要外部二进制/脚本 | — | — | **不符合**："Release 运行不要求 swift／外部工具" |

补充风险：`CIRAWFilter` 头文件说明解码器可能需要**按需下载资源**（on-demand resources）。
这与"Release 不要求网络"存在张力，3.1 需要显式处理（预热失败即报 `raw_decode_failed`，
不得因为"还没下载"就退到预览）。

## 5. 选定办法（写入 [1.6](./06-selection.md)）

> **已被修正**：本节当时选"方案 A（构建期 Swift 桥）"。后续核对发现 A 的 macOS 绑定与
> B 完全相同（都调 `CIRAWFilter`），Swift 只是额外的构建期成本，且 `objc2-core-image`
> 的绑定已够用。**已定案为 B（Rust 调 Apple 框架 + `RawDeveloper` trait），见 D18**，
> 见 [08-raw-backend-recommendation.md](08-raw-backend-recommendation.md)。
> 下面的"分层使用"原则不受影响，仍然成立。

**方案 A（当时结论）**：分层使用——

1. `lumicraft-io` 自己按内容识别格式与厂商 RAW UTI（不信任后缀，也不信任 `public.tiff`）；
2. 普通图：自有解码出**真实位深**的像素（16-bit 不被平台塌成 8-bit），声明分流按块级证据判定；
3. 色彩转换：把源 ICC 与目标工作空间交给受审的转换实现，产出 `f32` 扩展线性；
4. RAW：构建期编译的小型原生桥调 `CIRAWFilter(imageData:identifierHint:)`，
   以 `decoderVersion` 非空 + `nativeSize` 合理作为"确实显影"的硬判据；
5. 工作缓冲、增益、缩放、输出量化全部在 Rust，供 100% 帧与全尺寸导出共用同一份计划。

被排除：方案 D（运行时外部工具）不符合红线；方案 C 会把已验证的 RAW 结论推翻重做，
不在本切片范围内。

## 6. 仍未测（不得当作通过）

- 16-bit 塌缩是否也发生在 RAW 显影路径（CIRAWFilter → CIImage → 目标缓冲）——只测了普通图。
- `kCGBitmapFloatComponents` 的不可用是"此参数组合不支持"还是"该标志位定义已变"，未定论；
  由于工作缓冲已决定在 Rust 侧生成，不再需要为此继续挖平台内部。
- 网络卷（SMB/NFS）上 `link()` 与 ImageIO 行为；跨机型／跨 macOS 的 RAW 覆盖。
- `c_srgb.png` 的 `sRGB` intent=0 与 intent=1 在色彩数值上是否真的不同（1.3 已生成夹具，
  期望值尚未登记）。
