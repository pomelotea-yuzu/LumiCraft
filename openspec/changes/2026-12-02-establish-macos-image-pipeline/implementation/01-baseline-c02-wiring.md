# 1.1 · C02 桌面接线基线与正式化差异清单

登记日期：2026-12-02。基线提交：`ff19b8b`（C03 变更文档建立，工作树洁净）。
只读盘点，不改动 C02 原型代码；本文标注的是"哪些可复用、哪些必须移除、哪些骨架要改"，实际选型见 [1.6](./06-selection.md)。

## 1. 调用图（现状）

```text
【启动 · 生产路径上混入验证材料】
run() apps/desktop/src-tauri/src/lib.rs:491
 ├─ workspace_root()                        lib.rs:482   从 CARGO_MANIFEST_DIR 反推仓库根
 ├─ fixture_dir = artifacts/tauri-editing-pipeline/fixtures   lib.rs:493
 ├─ load_photos()                           lib.rs:465
 │   └─ fixtures::ensure_fixtures()         fixtures.rs:126  首次运行把生成图写盘（PNG 8-bit）
 │       └─ image::open → orient()          lib.rs:468 / :393  EXIF 方向在登记时应用一次
 │            └─ into_rgb8()                lib.rs:406      ★ 精度坍缩到 8-bit
 ├─ register_raw_samples()                  lib.rs:411
 │   ├─ root.join("apps/desktop/bin/rawdev") 存在性判定      lib.rs:417
 │   │   不存在 → println 后直接 return       ★ 启动即跳过 RAW（生产回退）
 │   ├─ std::process::Command::new(rawdev) "dev" --out <png> --probe  lib.rs:438
 │   │   ★ 运行时外部二进制 + 预生成 RAW PNG
 │   └─ image::open(显影出的 PNG) → orient → Photo  lib.rs:450
 │       ★ 下游消费的是 8-bit sRGB PNG，不是 RAW 字节
 └─ photos: Mutex<HashMap<String, Arc<Photo>>>  lib.rs:519  全应用唯一的源缓存

【预览 · 二进制帧】
main.js:87 requestPreview → :103 send → invoke("preview")
 lib.rs:105 preview() → imaging::render()   imaging.rs:143
   ├─ Fit  : bilinear_rgb(imaging.rs:102) 在 RGB8 上缩放 → expose_region_to_rgba
   └─ Crop : expose_region_to_rgba(imaging.rs:73) 线性增益 2^EV 后 :93 立即 clamp
 → encode_frame(lib.rs:76) = 4B LE 元数据长度 + JSON + 紧凑 RGBA8
 → main.js:194 decodeFrame → :139 isStale(photo/epoch/revision/seq) → :153 drawFrame

【导出】
main.js:509 / :585 / :664 invoke("export_batch")
 lib.rs:190 export_batch → 入队快照（Photo Arc + 参数）
   ├─ 命名：while out.exists() 递增后缀      lib.rs:201  ★ 检查后覆盖式写，非原子不覆盖
   └─ run_export_item                        lib.rs:176
       ├─ render_full_rgb8(imaging.rs:194)   与预览同一 expose_region_to_rgba ✔
       └─ img.save_with_format(PNG)          直接写目标名  ★ 无临时文件、无同步、无发布语义

【对照与观测】
 main.js:614 / :708 invoke("compare_crop") → lib.rs:300  独立 image::open 重解码成片做像素差分
 main.js:328 invoke("report_samples")       → lib.rs:354  写 js-samples.jsonl
 lib.rs:279 autotest_config                 读 LUMICRAFT_AUTOTEST 环境变量
```

## 2. 可保留（协议与验证材料）

| 项 | 位置 | 保留理由 |
| --- | --- | --- |
| 二进制视口帧封包 | `lib.rs:76` encode_frame / `main.js:194` decodeFrame | 小端 4 字节元数据长度 + JSON + 紧凑像素，与 C03 "控制消息不含 base64 像素"一致；正式化只换载荷来源（6.2） |
| 帧身份四元组 + seq | `main.js:33/:139` epoch、revision、seq、photoId | 迟到帧/旧错误拒绝的骨架成立；C03 需补 viewport signature 与源身份（5.2） |
| 预览与导出共用同一像素入口 | `imaging.rs:73` 被 `render` 与 `render_full_rgb8` 同时调用 | 满足红线"同一份 op 列表"，只需把精度和色彩阶段搬进正式实现 |
| 导出入队快照 | `lib.rs:194` 注释与 `snapshots` 构造 | 固定值而非实时草稿的语义已有；C03 扩为 `ImagingSnapshot` + 源身份重验 |
| 导出串行信号量 | `lib.rs:26` EXPORT_SEM / EXPORT_CONCURRENCY=1 | 与"全局先允许一项在途"同构（5.3） |
| `compare_crop` 独立重解码对照 | `lib.rs:300` | 独立读成片、逐通道最大误差、不用编码前缓冲——V11 取证办法可直接沿用（4.6） |
| `report_samples` + `append_line` 观测落盘 | `lib.rs:354/:361` | 分阶段计时与 JSONL 记录形态可复用为 V21/V22 观测（6.3） |
| 夹具生成确定性 LCG | `fixtures.rs:15` | 可复现合成图的思路保留；C03 的 O/C 夹具另立工具（1.3） |
| 归档的 C02 验证报告 | `openspec/changes/archive/2026-12-01-validate-tauri-editing-pipeline/implementation/verification.md` | 仅作复现资料与选型输入，不代签 C03 任一项 |

## 3. 必须移除的生产回退

| 回退 | 位置 | 为什么必须移除 |
| --- | --- | --- |
| RAW → 预生成 PNG → `image::open` | `lib.rs:438/:450` | 下游消费的是已显影的 8-bit sRGB，违反"真实 RAW 作为编辑与导出输入"（V07、V10） |
| `bin/rawdev` 缺失即静默跳过 | `lib.rs:417` | 启动前需 `npm run rawdev`，Release 不允许运行时外部工具；失败必须显式报错，不得降级 |
| 登记时 `into_rgb8()` 精度坍缩 | `lib.rs:406` | 工作表示要求扩展线性 `f32` RGBA，16-bit 级差不得先坍缩（V06） |
| `orient()` 只看 EXIF、忽略 ICC 与色彩声明分流 | `lib.rs:377/:393` | 色彩按实际配置转换、缺失与异常不混同（V05） |
| `while out.exists()` 递增命名后直接写目标 | `lib.rs:201` | 检查后写入存在竞态且无原子不覆盖语义（V18） |
| `img.save_with_format(&out)` 无临时文件/同步/发布 | `lib.rs:183` | 失败可留下部分成片（V19） |
| 全局 `photos` 缓存以 `photo_id` 为键 | `lib.rs:30/:519` | 缺源内容身份、显影参数、色彩策略版本，缓存可绕校验（V16） |
| `expose_region_to_rgba` 在 :93 立即 clamp | `imaging.rs:93` | 高光在共享输出变换前被裁掉（V06、V08） |
| Fit 先在 RGB8 上双线性再调曝光 | `imaging.rs:148-153` | 缩放与取样规则不在工作空间执行（V12） |
| 夹具写盘 `if !path.exists()` | `fixtures.rs:138` | 生产启动路径不得生成/依赖素材文件 |

## 4. 需要调整的 core／io 骨架

- `crates/lumicraft-core/src/backend/mod.rs:9` `Frame{width,height,data:Vec<u8>}`：8-bit RGBA、无 stride、无色彩/精度标签。C03 需要带 `stride`、扩展线性 sRGB `f32`、alpha 约定的工作图（任务 2.6）；设计明确"不受既有 `Frame`／`Op::Grade` 骨架约束"。
- `crates/lumicraft-core/src/op.rs`：无曝光/白平衡 op，`Grade{curve,lut,strength}`（:11）属 C05 调色。C03 只需普通图一次线性增益 + RAW 显影参数分流（任务 3.5）。
- `crates/lumicraft-core/src/param.rs:114` `ParamSpec::clamp` 越界静默钳制：C03 要求越界返回错误而非钳制（V08、任务 3.3）。`ParamKey` 的 `domain.key`（:40）与 `Domain::{Exposure,Color}`（:6）可复用，直接支撑 `exposure.ev`、`color.temperature`、`color.tint` 三个稳定 key。
- `crates/lumicraft-core/src/lib.rs:20` `ENGINE_VERSION = CARGO_PKG_VERSION`（0.1.0）：需能区分源解释版本与成像语义版本（任务 4.1）。
- `crates/lumicraft-io/src/lib.rs:50` `Codec::probe/decode/encode` 全部以 `&Path` 为入口：与"同一份不可变只读字节"契约冲突（任务 2.1、2.3）。`IoError`（:30）缺 `stage + code`、缺源变化/权限/预算/不支持色彩等分类（任务 2.2）。`ImageFormat::{WebP,Tiff}`（:12）超出本切片候选集（JPEG／PNG），保留但不实现。

## 5. 「验证入口不是另一个实现」的检查办法

C03 的桌面诊断入口必须调用与 C04 相同的普通 Rust 服务。落地时按以下四条自检，任一不成立即视为又写了演示成像：

1. **单一服务实例**：Tauri command 只做参数解析与转发，`apps/desktop` 内不出现像素处理函数；`grep -rn "fn render\|fn expose\|rgb\[" apps/desktop/src-tauri/src` 在 6.1 完成后应只命中 IPC 封包，不命中成像逻辑（当前 `imaging.rs` 整个文件属于待迁移对象）。
2. **同一入口两类目标**：100% 帧与全尺寸导出必须由同一 `RenderPlan` 的 `PixelRegion`／`Full` 目标派生（任务 4.2/4.3）；检查方式是断言二者计划标识相同（任务 4.1），而不是只断言参数对象相同。
3. **可脱离桌面壳运行**：存在不依赖 Tauri 类型的回归入口，能从同一源产出计划 trace、100% 帧和已发布文件（任务 4.6、5.1）。若该入口需要 Tauri `AppHandle` 才能跑，说明服务还没独立出来。
4. **禁用 C02 残留路径**：正式 Release 装载记录（任务 6.3）须能证明未读取 `bin/rawdev`、`artifacts/**/fixtures/*.png`；启动日志出现 RAW 走外部进程或夹具预生成，即判 V21 未接线。

## 6. 仍待补的输入

- C02 原型的 `export_batch` 无"目标已存在即拒绝"能力（只有递增改名），V18/V19 需要全新提交实现（任务 1.5、4.5）。
- 方向处理只在登记时应用一次，但没有记录"由哪个阶段应用"，RAW 侧的应用者归属尚未定义（任务 2.4、3.1）。
- 前端无原生文件选择（`list_photos` 只列预登记夹具，`main.js:748`），C03 需新增（任务 6.1）。
