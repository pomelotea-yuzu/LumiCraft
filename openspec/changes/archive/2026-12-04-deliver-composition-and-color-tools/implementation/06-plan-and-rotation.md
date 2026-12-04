# 06 · 计划携带构图与颜色，执行按反投取样（T06）

日期：2026-12-04。范围：D2／D4，C06-04 的引擎侧。不含桌面回执与视口（T07）、画布工具（T08）、
右栏面板（T09／T10）；真 RAW 与半透明合成图的端到端对照留给 T11／T12。

## 做了什么

**计划一侧（D2／D3）**

- `ImagingSnapshot` 增 `framing: Framing`、`curves: Curves`、`color_mix: ColorMix`；`crop` 的语义
  改成**构图网格 G 上的整数框**（零旋转时 G＝S，C05 的语义原样保留）。
- `canonical()` 追加 `framing`（仅非中性）、`curves`、`color_mix`：三组输入都进 `imaging_id`，
  预览缓存因此能区分"有没有旋转／曲线／混色"。`develop_key()` 不动——曲线与混合在显影之后，
  改它们不得重跑显影。
- `steps()` 在局部渐变**之前**插入 `Curves`、`ColorMix`，在裁剪之前插入 `Framing`；
  阶段名为 `working.curves`、`working.color_mix`、`compose.framing`。
- `RenderPlan` 编译时把 `CurveOps`（查表）与 `ColorMixOps` 建一次并随计划持有，
  `curves_ops()`／`mix_ops()` 取用；执行侧不再逐帧重建。
- 新增 `ImagingSnapshot::geometry(source)`、`RenderPlan::geometry`／`output_extent`：
  缺裁框且零细转＝整幅，缺裁框又有细转＝"看完整 G"（只有构图工具的查看视图会造出来）。

**执行一侧（D4）**

- `Composition` 增 `framing`；`execute_with` 在**构图角中性**时走 C05 原路径一行不改（零角快路），
  非中性时转 `execute_rotated`。
- 反投取样器：`geometry.source_footprint` 取可见片的源足迹 → `processed_region` 在 S 上跑完整条
  逐像素链（点算子 → 质感 → 曲线 → 颜色混合 → 局部增益）→ 按 O 像素中心反投。
  - **纯 90°**（`angle_tenths == 0`）走 `quarter_turn_sample`：反投点正好落在源像素中心，整数取一个
    tap，**不做插值**；
  - **细转**走 `bilinear_sample`：先判反投点是否在源域内（域外给全透明，不把域外颜色混进来），
    域内把 tap 钳到足迹边缘（边缘延伸，不越界读取）；在工作域按**预乘 alpha** 加权，再反预乘。
- 三种目标同一取样器：`Full` 内部按 4 MiB 行带切段逐带取样再拼；`Region` 一片；
  `Fit` 走 `fit_rotated`——在 O 上做面积平均，每个 G 像素中心反投一次（先取样、后缩放）。
- `execute_full_band` 的成片尺寸改成 `geometry.output()`，分带导出因此能逐带取旋转后的行。
- 预算：成片尺寸与**每块源足迹**都在分配前 `require_budget`；超限报 `budget.memory_budget`，
  几何不自洽报新的 `geometry.invalid_composition`（不再冒充尺寸溢出）。

**服务一侧**

- `frame_size` 用 `plan.output_extent`（转 90° 后宽高互换），几何失败**报错**而不是退回源尺寸。
- `frame_is_opaque`：有构图角一律 `false` ⇒ PNG 用 RGBA（旧的源网格轴对齐扫描不能证明 G 是全不透明）；
  零旋转保留扫描与 RGB 快路。
- `snapshot_with_document` 把 `framing`／`curves`／`color_mix` 一起带进快照：预览与导出仍只有
  一份成像描述。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 新步骤顺序：曲线 → 混合 → 局部 → 构图 → 裁剪 | pass | `cargo test -p lumicraft-core plan::tests::curves_and_mix_sit_between_detail_and_local_gradient` |
| 三组输入都进身份；只改下游不改显影键 | pass | 同上（`imaging_id` 三条 `assert_ne!` + `develop_key` 相等） |
| 90° 是整数重排、宽高互换、逐位等于原像素 | pass | `cargo test -p lumicraft-core exec::tests::quarter_turn_reorders_pixels_without_resampling` |
| 细转：中心取到原色、域外角全透明且无底色 | pass | `cargo test -p lumicraft-core exec::tests::fine_rotation_keeps_the_centre_and_leaves_the_corners_transparent` |
| 分带与全幅逐位一致；`Region` 与全幅一致 | pass | `cargo test -p lumicraft-core exec::tests::rotated_region_and_full_agree_band_by_band` |
| 渐变仍按源坐标加权（旋转不移动局部） | pass | `cargo test -p lumicraft-core exec::tests::gradient_still_follows_source_coordinates_after_rotation` |
| Fit 在取样之后平均，边缘不被域外拉暗 | pass | `cargo test -p lumicraft-core exec::tests::fit_of_a_rotated_frame_does_not_darken_the_edges` |
| 半透明区域随构图走，不被不透明邻居填色 | pass | `cargo test -p lumicraft-core exec::tests::rotation_carries_transparency_instead_of_inventing_colour` |
| 旋转输出同样受像素预算约束 | pass | `cargo test -p lumicraft-core exec::tests::rotated_output_still_respects_the_pixel_budget` |
| 同一确认快照：预览帧与 PNG 逐像素一致；有旋转时 PNG 为 RGBA | pass | `cargo test -p lumicraft-service fine_rotation_export_matches_preview_and_uses_rgba` |
| C05 行为不变（零角、裁框、渐变、质感、分带、缓存键） | pass | 既有 `exec::tests::*`、`plan::tests::*`、`composition_pixels` 全绿 |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 37 条／洁净度） |

金值（`golden_identity_pins_the_canonical_format`）随身份串新增三项一起更新：
`RAW_ID 673b5efb4887796b`、`RAW_FULL 3b8b5519a9687e83`、`RAW_FIT 655808e5e2c1ffbf`。
这是有意识的换值：存档依赖文档与版本标记，缓存是进程内的，持久化语义不变。

## 边界与已知缺口（如实）

- **不生成整张旋转中间图**：导出与 PNG 分带按可见片反查足迹，峰值≈一个行带的足迹 + 成片行带。
  但 `execute_plan(Full)` 仍要**返回**一整幅 `WorkingImage`——这是 API 的返回值，不是中间图；
  需要低峰值的路径用 `execute_full_band`（服务导出已如此）。
- **90° 的整数分支只覆盖 `angle_tenths == 0`**；四分之一转 + 细转走双线性（正确，但是插值）。
- **Fit 的次序**：先在 G 像素中心取样、再在 O 上做面积平均（设计 §D2 的"构图取样 → 目标与输出"）。
  零旋转时 G＝S，与 C05 的 `scale_window` 完全等价；有旋转时两者不可交换，这是有意为之。
- **足迹是保守 AABB**：旋转后的矩形在 S 上是斜的，会多读一点边缘；域外像素不参与（先判域），
  所以多读不改变结果，只是多一点算力。
- **每块足迹按行带重算**：相邻带在 1 tap／质感 halo 上有重叠，导出时这部分源像素会被处理两次。
  正确性无影响，后续可用"带间缓存最后几行"优化。
- **几何错误没有细分**：`ExecError::Geometry` 只给一个稳定码，`DocumentError` 的具体分类在
  `Composition::geometry` 处被折叠。
- **桌面几何仍不在计划里**：视口、DPR、平移、`Cancel` 之后的旧帧丢弃都由 T07 的 IPC 契约负责；
  本任务只保证"服务拿着同一份确认快照能算出同样的 G/O"。
- **没有真样片证据**：C06-04 的"真 RAW + 旋转后半透明边缘无底色晕边"仍要 T11／T12 在同一二进制里
  用真输入复跑；目前由合成图钉住。
