# C03 · RAW 显影后端选型建议与跨平台边界

日期：2026-12-02。状态：**已定案（`decisions.md` D18）**；本页仍是选型依据，不是验收报告。本文补充[先前的平台接入对比](04-platform-access.md)和[工作像素与参数选型](06-selection.md)，不替代 [C03 验证矩阵](../verification-plan.md)，不勾选实施任务。

## 结论：首发用 Apple 显影，走 Rust 绑定

C03 首选 **B：`objc2-core-image 0.3.2` 调 `CIRAWFilter`，加一个 `lumicraft-io` 内部的 `RawDeveloper` 接口**。A 和 B 都用 Apple 的解码器，平台绑定、机型覆盖和按需资源风险相同。B 省去的是自维护的 Swift 构建和 C ABI 接缝，不是 macOS 依赖。

| 路线 | 取舍 |
| --- | --- |
| **B：Rust 调 Apple 框架** | 首选。用窄 FFI 边界处理可空返回、所有权、缓冲区及错误，不另发运行时工具。只有生产接缝通过失败与浮点测试，才确认选型。 |
| **A：构建期原生桥** | 若 B 需要维持大量自定义绑定，或异常边界难以审计，退回小型、静态链接的 ObjC 桥。Rust 端依然有 FFI；不把归档的 `rawdev.swift` 子进程接回生产。换桥不解决离线资源问题。 |
| **C：`rawler 0.8.0`** | 当前不接入。上游[机型表](https://raw.githubusercontent.com/dnglab/dnglab/v0.8.0/SUPPORTED_CAMERAS.md)列出 Z fc、Z 30 的 12/14-bit 支持，但清单不等于本项目无损 NEF 样片的可靠性或成色。该版本[上游 manifest](https://raw.githubusercontent.com/dnglab/dnglab/v0.8.0/rawler/Cargo.toml)标注 `LGPL-2.1`，不是旧对比表写的 MIT/Apache-2.0；不按当前政策视为可直接交付的替代品。 |

## 边界：只让 RAW 显影实现依赖 Apple

- **输入**：同一份已经核对内容身份的不可变字节、按内容识别的 RAW 格式、已校验的用户显影参数。用正确的厂商 UTI（本批 NEF 为 `com.nikon.raw-image`）创建原生滤镜；不传路径，不凭后缀或通用 ImageIO 返回的 `public.tiff` 分流。首版使用复制字节的 `NSData`，不引入 no-copy 所有权契约。
- **输出**：Rust 自有的扩展线性 sRGB、非预乘 `f32` RGBA 工作像素，带方向应用状态和后端诊断。Apple 对象和裸指针不出边界；`lumicraft-core` 不依赖 Apple，Tauri 不实现显影。预览和导出消费同一份成像计划，不为预览换解码器或用内嵌图替代。
- **门禁**：保留 workspace 的 `unsafe_code = "deny"` 和 Clippy 门禁。仅在 macOS 私有 FFI 子模块的必要函数上使用带原因的局部 `#[expect(unsafe_code, reason = "...")]`，逐处说明 `SAFETY`，不整模块允许。审阅必须覆盖 ObjC 异常、对象及缓冲区生命周期、尺寸与 stride 检查、渲染完成时机和错误传播。如果要求 `lumicraft-io` 本身无例外，可把边界移到同样继承门禁的内部 crate；手写 `extern` 不是绕过门禁的方法。

## 本机补测：有可行性证据，仍不是产品验收

环境：macOS 27.2.1（26B131）、Apple M5 Pro、两张本地许可 NEF；调用方是临时 ObjC 探针，不是正式 Rust 适配器。

| 观察 | 对实现的影响 |
| --- | --- |
| 缺 hint、错误 hint 都返回 `160×120`，`decoderVersion` 是真正的 ObjC `nil`；正确 hint 返回 `5568×3712`、decoder v8。 | [生成 getter](https://docs.rs/objc2-core-image/0.3.2/objc2_core_image/struct.CIRAWFilter.html#method.decoderVersion) 返回非可空 `Retained`，会在 Rust 检查之前触发 panic。只对该 selector 做可空封装，用 `Option<Retained<NSString>>` 接收；先验证识别结果，再选择并核对实际 decoder。坏 hint 必须得到稳定错误，而不是 panic 或成功像素。 |
| 显式 v8，经 `CIRenderDestination` 将两张图直接渲染为全尺寸 `kCIFormatRGBAf`，等待完成后像素全部有限。 | 普通图经 ImageIO/CGContext 的旧试验不能否定 RAW 直接浮点读回；不要绕经 RGBA8。单个 `5568×3712` 工作缓冲约 **315.4 MiB**，旧 RGBA8 RSS 不是正式预算。非预乘 alpha、行序、真实 EXIF 6、精度及峰值内存仍要实测。 |
| **同一张 NEF 用公开 `CIContext.render(toBitmap:format: CIFormat.RGBAf)` 复核，未复现"保留超 1 值"**：`exposure=0` 得 R ∈ [−2.06e−09, 0.92521]，`exposure=+2EV` 得 R ∈ [−2.33e−09, 1.00000]，**>1 的像素数为 0**，负值只有 ~1e−9 的色匹配噪声。 | 高光是被 **CIRAWFilter 自身的显影曲线**钳住的，与渲染目标格式无关。因此 V06 的"到共享输出阶段才裁剪"**只能对普通图断言**；RAW 侧改成"登记解码器自身的钳位行为"，不得宣称工作层保留扩展高光。否则 3.1 会去验一个不成立的前提。 |
| 16-bit 无声明灰阶 PNG 走 `RGBAf` + `extendedLinearSRGB` 读回，顶行 R 恰为 `code/65535`（`0.000000 0.000015 0.000031 0.000046 0.996109 …`）。 | 两点：① 平台的**整数**缓冲会塌成 8-bit，但 **float 缓冲保住 16-bit**，1.4 §1.3 的结论据此收窄；② 平台把该图**当作已是线性**处理（未套 sRGB EOTF），所以"float = 已线性化"不成立，传递函数由谁应用必须显式决定并登记。 |
| `objc2-core-image 0.3.2` 已绑定 `CIRAWFilter` 与 `CIRenderDestination`（含 `initWithBitmapData_width_height_bytesPerRow_format`、`alphaMode`），但 **`CIContext` 未绑定 `task(from:to:)`**；`decoderVersion` 声明为不可空 `Retained<CIRAWDecoderVersion>`（该类型即 `NSString`）。 | 走 B 时：渲染用绑定好的 `render(toBitmap:…format:colorSpace:)` 即可，不必手写 `CIRenderTask`；判"解码器是否真的工作"改用 **`nativeSize`**（返回 `CGSize`，无 nil 风险，回退态实测恰为 160×120），把 `decoderVersion` 降为辅助信息，避免为非空契约的 getter 先写封装再踩坑。 |

复核用的浮点读数脚本已入库：[`scripts/probes/ci_float_path.swift`](../../../../../scripts/probes/ci_float_path.swift)
（`swiftc -O scripts/probes/ci_float_path.swift -o /tmp/fp && /tmp/fp <nef|png>`）。
上表后三行为 2026-12-02 追加，与本仓库 `unsafe_code = "deny"` 门禁下的可落地性直接相关。

## 放行顺序

1. **失败路径（V01、V07、V10）**：用正式 Rust 接缝复跑正确／缺失／错误 hint、损坏或渲染失败的情形。有效版本、预期全尺寸、方向后 extent 和最终渲染成功缺一不可。渲染完成前不交付工作像素；不调用 `previewImage` 做替补，也不落入通用 ImageIO。显影失败返回 `decode/raw_decode_failed`，方向非法和预算不足沿用已有分类；不上屏、不提交文件。
2. **工作像素及参数（V06、V07、V09、V22）**：逐项确认非预乘布局、行序和精度；真 RAW 的非默认方向用不对称锚点验证只转一次。用独立原生显影参考对照曝光／色温／色调的基准、正负、组合、单轴复位与极值；平台标称值域不是产品实用值域。曝光只进 RAW 显影一次，不再追加 RGB 曝光 op。记录参数映射版本、实际 decoder 与系统 build，并纳入相应缓存身份；测正式路径峰值。
3. **干净系统离线首开与导出**：对已测 NEF 先明确选 v8，不自动挑最高版本，不在打开或导出路径调用资源下载。`supportedDecoderVersions` 不是资源驻留证明，下载 API 也不是无副作用预检。对拟承诺的系统／机型／录制模式，用未预热 RAW 资源的干净测试环境，先断网，再用 Release 包首开并全尺寸导出。暖机断网和明确报错都不算通过；无法离线交付的组合不列为支持。若首发必需的组合无法通过，重新评估支持范围或后端。最终支持清单仍由 C12 确定。

## 将来上 Windows／Linux，什么要重做？

**要接入并重新验收的是 RAW 显影后端，不是从零写解码器，也不是重做整条成像链。** 等有明确平台需求，再选满足许可与分发约束的候选库，用真样片验证机型和压缩档覆盖、方向、色彩、参数映射及无缩略图回退；也需要在新平台复验端到端交付。满足同一个工作像素契约后，内容身份校验、编辑参数、共享计划、裁剪和缩放、输出色彩转换及编码可以复用；文件定位、安全提交和打包等平台适配另行验证。

`RawDeveloper` 解决的是**后端接得上**，不是**显影结果等价**。同一 NEF、同一组旧编辑值，换解码器仍可能改观感。当前先记录后端与映射身份，不静默切换。若未来承诺跨平台打开同一项目时观感一致，须单独定义兼容口径、用旧编辑做对照，并决定是否让 macOS 也迁到同一个跨平台后端。现在不为这个可能性提前做多后端或冻结跨平台支持清单。
