# 1.6 · C03 实际选型与默认值（先定后验）

本页在写实现之前定下口径；后续任务按页验证，**不得反向改测试迎合结果**。
偏离设计稿的地方单列在 §8，每条都带证据来源。

## 1. 工作格式

| 项 | 取值 |
| --- | --- |
| 工作色彩表示 | **扩展线性 sRGB**：sRGB 原色 + sRGB 白点、线性传递函数，允许 `<0` 与 `>1` |
| 像素类型 | `f32` **RGBA，非预乘**；alpha 为线性量（不做 sRGB 编码） |
| 内存布局 | 单帧 `Vec<f32>`，`stride = width * 4`（元素数，非字节） |
| 分配前校验 | `width/height > 0`、`width * height * 16` 用 `checked_mul`、`stride` 与实际行长一致，任一失败 → `budget`/`invalid_input`，不进入分配 |
| 全透明约定 | `A == 0` 规范化为 **RGBA 全 0** |
| 缩放 | 在工作空间对**预乘样本**求值后还原（见 1.3 的 V06 期望表） |
| 钳位／编码时机 | 只在共享输出变换处一次性完成 |
| 交付位深 | 8-bit（PNG／JPEG 候选）；16-bit PNG 只作输入夹具，**不代表 C03 支持高位深成品** |

实测依据：5568×3712 单张 f32 工作缓冲 = 330,694,656 B ≈ **315.4 MiB**，RGBA8→f32 线性化 **31–38 ms**（[1.4](./04-platform-access.md)）。

## 2. 输出标记

| 目标 | 标记 |
| --- | --- |
| 画布／视口帧 | sRGB，RGBA8，紧凑无跨距；帧元数据带 `source identity / view gen / viewport sig / edit gen / seq` |
| 交付 PNG | 写**明确 sRGB 声明**（`sRGB` chunk，intent = 相对色度 1），不写 `iCCP`；方向标签写 1 或省略 |
| 交付 JPEG | 写**有效 sRGB ICC**（APP2），方向写 1 或省略 |
| 通则 | 写入标签的像素必须真是 sRGB；导出重开不得再次旋转 |

## 3. 参数默认值（C03 冻结的三个稳定 key）

| key | 类型 | 单位 | 范围 | 默认 | 适用源 | 越界行为 |
| --- | --- | --- | --- | --- | --- | --- |
| `exposure.ev` | `f32` | EV | `[-5, +5]` | `0` | 普通图 + RAW | **报错**，不钳制（3.3 已实现） |
| `color.temperature` | `f32` | 归一化偏移 | `[-1, +1]` | `0` | **仅 RAW** | 普通图请求非零 → `unsupported_for_source` |
| `color.tint` | `f32` | 归一化偏移 | `[-1, +1]` | `0` | **仅 RAW** | 同上 |

- 类型／范围／非有限值（NaN、±inf）在**计划编译前**校验；`ParamSpec::clamp` 已**删除**（3.3），越界一律报错不钳制。
- 符号约定：温度负=冷、正=暖；色调负=绿、正=品红。
- 语义变更走 `engine_version` 迁移，**key 不改名**（D3）。

## 4. RAW 默认与映射

| 项 | 口径 |
| --- | --- |
| 显影器 | `CIRAWFilter(imageData:identifierHint:)`（字节入口，实测等价于 URL 入口） |
| 厂商 RAW UTI | 由**内容**识别（NEF 在 ImageIO 里只报 `public.tiff`，不可用）；本机登记 `com.nikon.raw-image` |
| 零调整基准 | **解码器原始中性值**（`neutralTemperature` / `neutralTint` 的初值），不是任何 UI 数字 |
| 用户曝光 | 只映射到 `filter.exposure`，**不再追加同一曝光 op**（3.5 已在计划层分开）；基础解码器偏置不算第二个用户增益。注意 `filter.exposure` 不是纯线性增益：本机 +1EV 实测 ×2.22（普通图增益精确 ×2.000），**同一 EV 在两类源上观感不等价** |
| 两轴独立性 | 单改一轴不得覆盖另一轴的选择或基准；组合后可各自复位 —— **3.4 实测成立**：单轴归零后画面与"只动另一轴"逐样本一致 |
| 映射版本 | `RAW_MAPPING_VERSION = "1"`（3.4 定案，见 [12](./12-raw-mapping.md)）：色温 `mired = 基准mired − 偏移×100` 再取倒数，色调 `tint = 基准tint + 偏移×100`；符号由独立扫描确认（抬高 `neutralTemperature` 变暖） |
| 可用区间 | **`[-1, +1]` 全程可用**：本机三张样片在 9 档网格上 `R−B`／`G−B` 均严格单调、相邻档不同值、无 NaN，端点换算后为 2711–5919K（R-C）／3228–9108K（R-A）／3289–9611K（R-B），全部落在独立扫描确认的单调窗口（2200–11000K）之内 |
| 塌陷区 | 平台把绝对档位推到 `±1000`／`1K` 与 `100000K` 时两极给出**同一张图**——这正是"上下两档无声同值"，故支持域必须离它一个数量级；映射满幅取 100 即为此留余量 |

## 5. 方向

| 源类型 | 应用者 | 记录 | 禁止 |
| --- | --- | --- | --- |
| 普通图（JPEG／PNG） | `lumicraft-io` **规范化层** | `orientation_applied_by = io`、原始 EXIF 值、方向后尺寸 | 元数据改了但像素没改 |
| RAW | **适配器**（`CIRAWFilter.outputImage` 已原生转向；实测 `nativeSize` 横向而输出竖幅） | `orientation_applied_by = adapter` | **再转一次**（双转） |
| 两者 | 导出像素已校正，成片方向写 1 或省略 | — | 导出后再次旋转 |

缺失方向按 1 处理；显式非法值（0、9…）报错，不替用户修正。

## 6. 编码器设置（本切片固定，不做设置面板）

| 编码 | 设置 | 理由 |
| --- | --- | --- |
| PNG | 位深 8、色彩类型 6（RGBA）或 2（RGB，无 alpha 时）、filter 逐行最小字节和、zlib level **6**、无交错 | 无损、确定性、可复跑比对 |
| JPEG | 质量 **92**、**4:4:4（不做色度二次采样）**、写 APP2 sRGB、无缩略图 | 避免色度抽样把色块边缘判据搅浑；有损门槛单独一条线 |
| 两者 | 编码器版本随构建记录，写进报告可追溯 | V13 要求"选型及对应编码器写进报告" |

门槛分开：PNG 走无损逐通道差（V11：≤1 码值、alpha 精确），JPEG 走有损中位误差
（V13：平坦区每通道 ≤5 码值，相对线性白底后的编码前参考）。

## 7. 版本标记与错误表

**版本标记**（互相独立，任一变化都要能在计划标识上区分）：

| 标记 | 覆盖 |
| --- | --- |
| `engine_version` | 成像语义／参数映射变化（含 `exposure.ev` 基准变更） |
| `source_interpretation_version` | 方向、色彩声明分流、RAW 判定的解释策略变化 |
| `raw_mapping_version` | CIRAWFilter 参数映射表版本 |
| `codec_policy_version` | 编码器固定设置与输出标记变化 |

**错误表**（`stage + code`，日志默认不含真实路径、EXIF 原文或像素）：

| stage | code |
| --- | --- |
| `open` | `not_found` / `permission` / `unsupported_format` / `corrupt` |
| `identity` | `source_changed` / `read_failed` |
| `decode` | `raw_decode_failed` / `decode_failed` / `unsupported_color` / `conflicting_declaration` |
| `geometry` | `invalid_orientation` / `invalid_region` / `dimension_overflow` |
| `param` | `invalid_value` / `out_of_range` / `unknown_key` / `unsupported_for_source` |
| `budget` | `memory_budget` / `task_busy` / `cancelled` |
| `encode` | `encode_failed` |
| `publish` | `disk_write_failed` / `target_exists` / `commit_failed` / `unsupported_volume` |

## 8. 相对设计稿的偏离（都带证据，不改测试迎合）

| 偏离 | 证据 | 影响 |
| --- | --- | --- |
| **工作像素不经平台的整数缓冲** | `CGContext` RGBA16 把 16-bit 输入塌成 8-bit 再放大（`1→256`）。float 侧二次实测：`CIFormat.RGBAf` 可达且保住 `code/65535` 的相邻级差，但 **RAW 输出没有任何 >1 的值**（0EV 与 +2EV 都钳在 1.0）（[1.4](./04-platform-access.md) §1.3） | 工作像素可以是平台给的 float，但**不能假定它已是线性、也不能对 RAW 宣称扩展高光**；传递函数与 RAW 钳位行为都要显式登记 |
| **声明分流不靠 ImageIO** | 损坏 iCCP 仍报 `has_icc=true`、`iCCP+sRGB` 冲突被静默择一、仅 `gAMA/cHRM` 与无声明混同（1.4 §1.4） | io 需自己按块级证据判定，V05 才能拒绝"只重贴标签" |
| **RAW 显影需硬断言** | hint 缺失／错误时 CIRAWFilter 静默返回 160×120 内嵌预览且 `decoderVersion` 为 ObjC `nil`（1.4 §1.1） | 3.1 以 **`nativeSize` 是否符合全尺寸**为主判据（返回 `CGSize` 结构体，无 nil 风险）。`decoderVersion` 只作辅助：objc2 绑定把它声明成不可空 `Retained<NSString>`，回退态会先违反契约再报错，必须单独做可空封装才敢读 |
| **V05 期望值以 Little CMS 为主口径** | 自造 synthetic ICC 与 Little CMS 在彩色且未钳位样本上差到 30 码值，系统 profile 上差 0（[1.3](./03-fixtures.md) §1） | 解析值降级为第二意见；若正式路径也选 Little CMS，需先解决这条独立口径 |
| **不承诺断电后成片完整性** | std 无目录同步 API；`renamex_np(RENAME_EXCL)` 在本机实测退化为覆盖（[1.5](./05-atomic-publish-probe.md)） | 发布用 `link()+unlink()`；进程强杀安全，掉电不保证，与设计一致 |

## 9. RAW 后端选型（已定案：D18）

1.4/1.6 当时倾向"构建期 Swift 桥"，已修正：平台绑定来自 `CIRAWFilter` 本身，与调用语言无关。
定案为 **objc2-core-image 0.3.2 + `RawDeveloper` trait（`decisions.md` D18）**，`rawler` 因许可证为 **LGPL-2.1**
（本表此前误记 MIT/Apache-2.0，已改）而不按现行政策视为可直接交付的替代品。
详见 [08-raw-backend-recommendation.md](08-raw-backend-recommendation.md)。
后端已定案，但 §4 的两轴可用区间与映射比例仍待 3.4 实测回填，**在此之前不算已冻结**。

## 10. 待 3.4／5.5 回填

- ~~§4 的 RAW 两轴实际可用区间、符号与比例的实测值~~ → **已由 3.4 回填**，见 [12-raw-mapping.md](./12-raw-mapping.md)。
- 默认资源预算的最终数值（[1.2](./02-baseline-and-samples.md) §3 目前只是暂定值，须由样机实测确认）。
- §6 的 JPEG 质量若被 V13 判据要求调整，须在此登记改动理由与前后误差。
