# 01 · T01 样片登记与格式边界

日期：2026-12-07。状态：**T01 完成**。三份实测输入全部就位并登记到本机登记表（`artifacts/c03-probe/sample-register.txt`，不入库），改动前 NEF 基线显影实测通过。

## 1. 目标系统

| 项 | 值 |
| --- | --- |
| macOS | 27.2.1（Build 26B131） |
| 架构 | arm64 |

## 2. 登记样片（本机，SHA-256 见登记表）

| 代号 | 路径 | 特征 |
| --- | --- | --- |
| HEIC | `datasets/heic-samples/IMG_1054.HEIC` | iPhone 静态 HEIC；单主项（ImageIO count=1，primary=0）；方向 1（默认）；8-bit；4032×3024；Display P3 ICC；无增益图 |
| 堆栈 TIFF | `datasets/tiff-samples/星轨2.tif` | Sequator 1.6.0 星轨堆栈输出；5600×3728；16-bit 无符号整数 RGB（无 SampleFormat 标签 → 默认 uint）；Photometric=2；SPP=3；无压缩（Comp=1）；单主图单 IFD；chunky；方向 1；**无 ICC**；IFD0 带 EXIF（Make=Nikon、Model=Z fc，为源机继承） |
| 基线 NEF | `datasets/raw-samples/_DSC3505.NEF` | 既有 C03 R-A 样片，Z fc，5568×3712 |

许可依据：用户本人拍摄／生成。不找其他 RAW 或特殊方向样片（按任务 T01 边界）。

## 3. TIFF 变体与 RAW 的区分依据（D1 确认）

实测对照（同一解析器读两份文件）：

| 结构特征 | 堆栈 TIFF（普通图） | `_DSC3505.NEF`（RAW） |
| --- | --- | --- |
| IFD0 主图 | 全尺寸 5600×3728 RGB，Photometric=2，SPP=3，Bits=16/16/16 | 160×120 缩略图，NewSubfileType=1 |
| SubIFDs（tag 330） | 无 | 3 个；raw SubIFD 为 NewSubfileType=0、5600×3728、Bits=14、Comp=34713、**Photometric=32803（CFA）**、SPP=1、CFAPattern 存在 |
| DNGVersion（50706） | 无 | （NEF 无，DNG 有——DNG 证据另计） |

**结论**：现有 probe 的「TIFF 容器 + Make 含相机厂商 → RAW」判据会把堆栈 TIFF 误路由成 RAW（它的 Make=Nikon）。区分依据改为：**相机 Make／EXIF 不再单独构成 RAW 证据**；TIFF 容器路由 RAW 需要结构性原始证据（某 IFD 的 Photometric 为 32803/34892，或存在 DNGVersion），否则按普通 TIFF。回归约束：该规则不得改变既有四张登记 NEF 的分流（全部含 CFA SubIFD，实测覆盖）。

## 4. 精度与资源边界（D2／D4）

| 项 | 值 | 判定 |
| --- | --- | --- |
| 源字节硬上限 | 512 MB（`DEFAULT_MAX_SOURCE_BYTES`） | 堆栈 TIFF 125,306,358 B ≈ 119.5 MB，装得下 |
| 像素上限 | 200 MP | TIFF 20.87 MP、HEIC 12.2 MP，均装得下 |
| Work 预算（f32 RGBA） | 5600×3728×16 B ≈ 318 MB | 现行 max_pixels 之下可分配；解码临时量（16-bit RGB ≈ 119 MB）可控 |
| 缩略图输入上限 | 64 MB（`THUMBNAIL_MAX_INPUT_BYTES`） | 堆栈 TIFF 超限 → 按 D1 走 C09 占位，不冒充小图 |
| HEIC 精度 | 8-bit → f32 | 平台解码保真，无降精度问题 |
| TIFF 精度 | 16-bit uint → f32（÷65535） | `image` crate TIFF 16-bit 路径可保持 16-bit 样本精确；现有 RGBA16 中转对本变体逐样本保真（uint16→uint16 加 alpha=1），不构成降精度 |

**颜色假设（D2）**：堆栈 TIFF 无 ICC。锁定假设：无声明时按 sRGB 解释（与既有无声明 JPEG 的处理一致，实施时对齐既有声明分支语义）；HEIC 按实际 ICC（Display P3）转到扩展线性 sRGB。

## 5. 改动前 NEF 基线

`cargo test -p lumicraft-io --test raw_e2e real_nef_develops_full_size_and_rotates_exactly_once -- --ignored` 通过：

- R-A `_DSC3505.NEF`：decoder=8，native=5568×3712，effective=5568×3712（真显影全尺寸）
- R-B/R-C 同批通过（方向 1／6 各转一次）

基线成立，留给 C25-03 回归。

## 6. 平台路径确认

- HEIC：ImageIO 可建 source，`CGImageSourceGetPrimaryImageIndex`=0，主项属性含 ProfileName=Display P3、Orientation=1。适配层用既有 objc2-core-graphics/foundation 依赖即可。
- TIFF：ImageIO 可解（sips 报 16-bit）；`image` crate 加 `tiff` feature 后走 Rust 侧解码（16-bit 保真），优先用现有 `decode_to_rgba16` 同层路径，不新增 ImageIO TIFF 依赖。
