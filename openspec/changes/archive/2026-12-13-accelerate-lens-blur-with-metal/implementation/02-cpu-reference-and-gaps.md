# 02 · T02 CPU 参照冻结与 D1／D2 停点登记

## 1. 已冻结：叶算子整图 CPU 参照

文件：`crates/lumicraft-core/tests/c33_cpu_reference.rs`（3/3 定向测试绿，clippy -D warnings 净）。

这是在看任何 Metal 输出**之前**锁定的像素参照。它直接调叶算子 `sample_depth_grid` + `apply_lens_blur`，**不经过**待测的正式分派、窗口、块缓存或 `RenderPlan` 快路；夹具非对称（300×160），同时越过 256×128 的 x／y 块边。

锁定的锚：

| 锚 | 实现断言 | 判据 |
| --- | --- | --- |
| pre-Metal 基线身份 | `c33_cpu_frozen_reference_matches_current_production_path` | 叶算子参照与现行 `compile_with_lens_blur` + `execute_plan` 路径逐位一致（max_abs_diff == 0）。这是替换内核前必须留下的对照起点。 |
| 焦内／离焦 | `c33_cpu_frozen_reference_locks_kernel_anchors` | 焦内纹理 > 基线 0.9×，离焦 < 0.6×。 |
| 透明与隐藏 RGB | 同上 | 全透明接收点 RGBA 清零；透明列下 RGB 从 0.7 改为 0.0，非透明接收点逐点零差（隐藏 RGB 不污染邻域）。 |
| 无效深度 | 同上 | 非透明且无效深度的接收点保持原值（D1 顺序：先清零全透明点，再保非透明无效点）。 |
| alpha 保留 | 同上 | 每个非透明接收点 alpha 逐点保留（含半像素台阶语义的入口）。 |
| 近侧遮挡 | `c33_cpu_frozen_reference_near_side_occlusion_is_active` | 近处岛深度从 0.95 改为 0.1 会改变输出，证明近侧分支生效，不是恒等。 |

**注意**：此参照固化的是**当前已交付的散景解释**，不是 C21-03 语义合同已通过的证明。下列 D1／D2 差异在合同裁决前，CPU 与 Metal 会「同错同像素」——同目标像素相等不能单独作通过。

## 2. D1 语义合同差异（R05，移植停点）

三处现行实现与 C21 设计的差异，均已回到源码核对：

| 项 | 现行实现（冻结参照采用） | C21 设计 D3 | 出处 |
| --- | --- | --- | --- |
| 近侧遮挡距离 | `let distance = ox.hypot(oy)`，即**盘偏移**到接收点的距离 | `L` 是**子 tap 中心**到接收点中心的欧氏距离（"子 tap 中心距"） | `lens_blur.rs:511-515` vs `archive/.../design.md` D3 遮挡段 |
| 引导亮度 | 深度采样 `y_source = 0.5` 中性；`guide_field` 全填 0.5；核内 `guide` 参数只做长度校验、未参与计算 | `Y_s` 用分析实际显影前缀的 SDR 线性亮度，经 `1/(1+((Y_s−Y格)/0.10)^2)` 门控 | `exec.rs:668`、`lens_blur.rs:438-455`、`sample_depth_grid` 的 `y_source` 用法 vs C21 D3 深度对齐段 |
| 有效带映射 | `lens_grid_coord` 按 O 格比例等比映射到带内格（先除整图再乘带宽），铺边 | C21 D3 语义一致（等比 + 铺边）；此项无冲突，仅记录供移植 | `exec.rs:577-592` |

**裁决请求**：合同改向哪一边？
- 选项 A（保现行）：把已交付解释定为 C33 的合同，Metal 逐位照搬 `apply_lens_blur`（含盘偏移距离与中性引导）。不动算子版本、不改已发布语义。代价：C21-03 中"子 tap 中心距 / 实际显影亮度引导"两条字面口径仍未被兑现，需在变更记录里明说，不能靠 CPU／Metal 相等补签。
- 选项 B（回 C21-03）：按设计改距离与引导源，推进 `LENS_OPERATOR_VERSION` 与 `imaging_engine()` 归一，属改已发布解释——须所有者授权，且会影响 C21 旧档兼容与 C23 像素参照，**不在未授权下做**。

无论哪项，移植前必须锁定单一口径，禁止静默换公式或 CPU／Metal 同错。

## 3. D2 共享照片放置缺口（R03，历史定位；落地见 06）

代码实证：`compose_stack_on_o_band` 在照片层分支按同下标读回照片帧，忽略该层的 `transform`：

```rust
// composition.rs:825-848（节选）
let src = if layer_index == photo_index {
    let p = &photo_frame[index * 4..index * 4 + 4]; // 同下标，无放置
    [p[0], p[1], p[2], p[3]]
} else {
    ...
    sample_layer_bilinear_premul(..., &layer.transform, contain) // transform 只作用非照片层
};
```

即存档里的非中性照片位移／缩放没有被兑现。C21-03 主规范（`openspec/specs/macos-image-pipeline/spec.md` 的 C21-03 场景）要求「照片锚点确实移动到放置后的预期位置，停用仅去虚化」；C21 设计 D3 把这条明确列为「共享接缝修复」，要求在 C19 `compose_stack_on_o_band` 照片分支消费带全局原点的 P 窗口（反投 `(o−center_O)/scale + size_P/2`，预乘双线性，超域子样点透明），并与正投影／点焦／足迹共用同一放置。

**本页冻结时状态**：该接缝**未修**。后续见 [06](06-r03-and-mixed-window.md)。冻结参照的夹具刻意让 `composition = None`（无照片层），因此本轮 CPU 参照不覆盖这条；一旦组合启用，CPU 与 Metal 都会沿用同下标读值而「同错像素相等」，不能签 C33-01 的绝对放置锚与半像素 alpha 锚。

**裁决请求**：这条 C19 共享接缝由谁、在哪个 change 补？提案要求只做 C21-03 的最小范围窄修（不扩 C19 其他功能、不在 Metal 内核里另做第二套放置），获授权后再落点。未补前不签组合验收，不以 CPU／Metal 同错代签。

## 4. 本轮未做的事（诚实边界）

- 未写任何 Metal／shader／objc 代码，未改 `exec.rs`／`composition.rs`／`export_exec.rs` 的分派或合成。
- 未把引导源改为实际显影亮度、未改近侧距离公式、未推进算子版本（均为选项 B 内容，需授权）。
- 未接 T03+ 的资源打包／服务注入／预算／取消／重试／出片与预览生产者。
- 未跑 GUI、正式出片、共采；未签 C33-01／02／03，未代签 C23／C24。
