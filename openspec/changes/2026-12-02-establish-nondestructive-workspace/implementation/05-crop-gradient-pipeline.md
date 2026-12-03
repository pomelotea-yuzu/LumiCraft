# 05 · 裁剪与渐变进入共享计划与像素执行（任务 2.1）

日期：2026-12-03。状态：**已实现，合成夹具对照逐通道误差为 0**。
本节点之后，"预览与导出跑同一份 op 列表"这条红线覆盖到裁剪与局部调整。

## 1. 改了哪些类型

| 位置 | 变化 |
| --- | --- |
| `crates/lumicraft-core/src/plan.rs` | `ImagingSnapshot` 新增 `crop: Option<CropRect>`、`gradient: Option<LinearGradient>`；`canonical()` 尾部追加两项 ⇒ 进成像身份；新增 `develop_key()`／`canonical_develop()`（显影缓存键）；`PlanStep` 新增 `LocalGradientExposure{ev}` 与 `Crop` |
| `crates/lumicraft-core/src/exec.rs` | 新增 `Composition`、`execute_composed`、`execute_plan`；`crop`/`scale` 泛化为 `take_window`/`scale_window`（窗口 + 可选增益）；`execute` 保留为 `execute_composed(…, NONE, …)` |
| `crates/lumicraft-io/src/decode.rs` | 新增 `snapshot_with_document(source, &EditDocument, revision)`：全局＋裁剪＋渐变一次带入 |
| `crates/lumicraft-io/src/output.rs` | **`encode_alpha`：alpha 不再走 sRGB 传输曲线**（见 §4） |
| `crates/lumicraft-service/src/lib.rs` | 快照改由文档构造；显影缓存键换成 `develop_key()`；执行改走 `execute_plan`；预览票据冻结的是**候选文档**快照 |
| `crates/lumicraft-service/src/gesture.rs` | 新增 `render_generation`：草稿、确认、取消、撤销、重做都推进它 |
| `crates/lumicraft-service/src/preview.rs` | `PreviewTask` 携带 `snapshot`（入场即固定）；`PreviewDecision`/`PreviewEvent` 相应去掉 `Eq` |

步骤顺序被钉成：**源解释与全局调整 → 局部渐变 → 裁剪 → 取样／输出**
（`plan.stages()` 输出 `raw.develop`／`working.linear_gain` → `working.local_gradient` → `compose.crop`）。
`PlanStep::touches_exposure()` 仍只对全局曝光为真——局部渐变增益不算第二次全局曝光，
"非零 EV 恰好由一步负责"的审计因此继续有效（`v16b` 与 `steps_follow_develop_local_crop_order` 都断言了这一点）。

### 两种网格不再混用

`RenderTarget::Region` 对调用方始终是**成片（裁后）网格**的半开区间；
`execute_composed` 内部把它平移回源网格一次（`frame.x + region.x`）。
无裁剪时成片网格就是源网格 ⇒ C03 的 V11／V12 语义逐字不变（`identity_composition_is_bitwise_identical_to_c03_path`）。

## 2. 身份与缓存的分界（为什么要两个键）

- `imaging_id`：含裁剪与渐变 ⇒ 改一刀就换身份，旧成片不会被缓存端出来；
- `develop_key`：只含源、四个版本标记与全局参数 ⇒ 改裁剪／改局部**不重跑显影**，
  改全局 EV 才重跑。

`v16b_crop_and_local_change_identity_not_the_develop_cache` 实测：裁剪与局部渐变各提交一次后
`canonical_develop()` 逐字相同、`imaging_id()` 变化、`cache_stats().misses` 不增；
再改全局曝光后 `misses` 增加。

## 3. 证据

```
$ ./scripts/check.sh
hygiene: ok / fmt: ok / clippy --workspace --all-targets -D warnings: ok / cargo test --workspace: ok
node tests: ok (region.test.js 5 passed)
all gates: ok

lumicraft-core        83 passed（其中 exec:: 21、plan:: 15、document:: 9）
lumicraft-io          97 passed / 3 ignored（既有本机样片项，口径不变）
lumicraft-service     61 passed
tests/matrix_e2e      12 passed / 1 ignored（C03 回归含新拆出的 v16b）
tests/composition_pixels  5 passed
tests/edit_session     8 passed
tests/archive_crash    3 passed
```

### 3.1 像素与坐标（`tests/composition_pixels.rs`）

| 测试 | 断言 |
| --- | --- |
| `cropped_and_graduated_frame_matches_full_lossless_output_bit_for_bit` | 全局 +0.5EV、裁剪 `[9,4)+21×13`、对角渐变 −1EV：**两处非零偏移裁片**（覆盖渐变起点侧与裁剪边界、终点侧）与独立解码的全尺寸 PNG **逐通道误差为 0**；成片尺寸 = 裁剪宽高 |
| `translucent_fixture_keeps_alpha_through_crop_and_local_gain` | alpha=137 的半透明夹具：裁片与成片的 alpha 均为 137，RGB 逐位相同（局部增益没碰 alpha） |
| `crop_and_gradient_survive_save_reopen_without_endpoint_drift` | 先设渐变再裁剪 → 落库 → 重开 → 扩大裁剪：渐变端点按原源坐标回读、身份因裁剪改变、**权重场不随裁剪平移** |
| `export_freezes_confirmed_revision_and_ignores_active_draft` | 导出在途期间继续编辑并撤销：成片仍是接纳时的 6×6；第二次导出 18×18；同名目标 `io.publish.target_exists` 且旧文件逐字节不变 |
| `draft_is_previewable_but_never_reaches_the_archive` | 草稿可预览（取片尺寸即裁后 5×5），但取消后修订不变、存档里 0 条记录 |

`lumicraft-core::exec::tests` 另钉：裁后坐标→源坐标映射、裁剪越界被拒、
增益沿投影线性递增且两侧截断、均匀场缩放后列内一致、预算按成片网格判定、
以及"无裁剪无渐变时与 C03 路径逐位相同"。

### 3.2 身份（`plan::tests`）

`crop_and_gradient_change_the_imaging_identity`、`develop_key_ignores_crop_and_gradient_but_not_global_params`、
`steps_follow_develop_local_crop_order`、`empty_document_keeps_c03_identity_shape`。

## 4. 顺带修掉的真实缺陷：alpha 被当作颜色编码

C03 的 `to_srgb8` 对四个通道一律调用 `encode_u8`（线性→sRGB 曲线），而解码侧的 alpha
是线性写入的（`px[3] / 65535`）。结果：**半透明源的 alpha 会被整体提亮**——
`alpha = 137/255 ≈ 53.7%` 编码成 194（76%），羽化边缘与半透明叠印都会偏白。

C03 的 V11 只比较"100% 裁片 vs 全尺寸成片"，两条路都走同一次错误变换，所以照不出这个问题；
本节点要求"合成夹具另验 alpha 不变"，一验就露出来了。

修正：`crates/lumicraft-io/src/output.rs` 新增 `encode_alpha()`，alpha 走线性量化；
`CODEC_POLICY_VERSION` 从 `"1"` 升到 `"2"`（成像语义确实变了，身份必须能区分）。
影响面：不透明图（alpha=1）在两个政策下逐位相同，只有半透明样本的成片改变；
C03 的 V11/V12/V13 与全部既有断言在新政策下仍然通过（见上面的测试计数）。

**这是一次成像语义变更，按红线走版本标记而不是悄悄改行为。** 已按此记录，
若你认为该修正应留到单独的 Change 里做，回退方式是：把 `to_srgb8` 的第四通道改回
`encode_u8` 并把 `CODEC_POLICY_VERSION` 改回 `"1"`，其余 C04 代码不受影响。

## 5. 尚未做（属于 2.2／2.3）

桌面生产入口的裁剪框、渐变端点拖拽、前后对比、撤销／重做按钮、保存状态与导出面板；
"前"取消草稿且禁编辑、整图工具视图的几何恢复、注入旧帧／预算拒绝／输出失败的 GUI 侧证据。
本节点的证据都在服务与核心层，**不构成真 GUI 闭环**。
