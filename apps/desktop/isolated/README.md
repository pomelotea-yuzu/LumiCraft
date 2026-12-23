# isolated · 未接入正式入口的备用实现

V4-01/2.2 逐项核对随记 37 点名的七个模块后，从 `src/` 与 `tests/` 移入本隔离区。它们不进入默认构建、不放进自动发现的正式测试树，但仍可用 `node --test isolated/*/*.test.js` 独立复跑（44 项全通过）。保留依据是后续 Change 的明确接入项；接回正式入口时须把有效断言迁至实际运行的模块或入口，而不是把旧实现作为正式覆盖。

| 模块（隔离测试） | 正式对应路径 | 验证方式 | 处理结论 |
| --- | --- | --- | --- |
| `develop/edr_controller.js`（6 项） | `src/production.js:6061+` 内联 EDR 呈现控制器（`prod_edr_capabilities`/`prod_edr_present`/`prod_edr_hide`）；`src/develop/hdr_view.js` 为正式可达查看决策 | 正式入口源码核对、开发版正式窗口启动、`hdr_view.test.js` | `createEdrController` 未接入正式窗口；隔离保留能力失败回退、HDR 才附着、非法矩形隐藏、长度拒收、上传失败失效等断言，待原生 EDR 控制器抽离时迁移。 |
| `develop/generative_status.js`（4 项） | `src/develop/generative_confirm.js`、`generative_confirm_controller.js`、`generative_prefs*.js`（正式入口已导入） | `generative_confirm.test.js`、`generative_prefs.test.js`、正式导入图核对 | `PHASE_LABELS`/`statusActions`/`retryNote`/`shouldPollStatus` 无正式调用者，属备用纯展示逻辑；隔离保留待生成式状态面板接入。 |
| `develop/layer_tree_transform.js`（8 项） | `src/develop/layer_transform.js`（`SCALE_MIN/MAX`、`oPointToCenter`、`centerToOPoint`、`scaleFromAnchor`、`acceptsEdgeStroke`） | `tests/develop/layer_transform.test.js` 已覆盖中心投影往返、锚点等比缩放及夹紧、同修订工具帧/合成帧落点守卫 | 有效断言已在正式模块测试中存在；值域夹紧、旋转毫度、外接框命中、多选对齐与分布属未接入的图层树草稿，隔离保留待 V4-08 图层树接入。 |
| `layout/layout_batch_ui.js`（6 项） | `src/layout/layout_workspace.js`、`layout_panel.js` 内联逐张套版草稿 | `tests/layout/layout_workspace.test.js`、`layout_panel.test.js`、正式入口源码核对 | 独立草稿实现未被正式入口导入；隔离保留供排版套版批量操作重构复用。 |
| `layout/layout_preview.js`（9 项） | `src/layout/layout_canvas_view.js`、`layout_workspace.js` 内联预览请求代次与回执归属 | `tests/layout/layout_canvas_view.test.js`、`layout_workspace.test.js`、正式入口源码核对 | 独立调度器未接入正式入口；隔离保留供排版预览统一调度时复用。 |
| `develop/manual_mask_controller.js`（5 项） | `src/develop/manual_mask_tools.js`（正式可达，纯函数已覆盖）；`prod_set_manual_masks` 命令在 `src/production.js` 内联 | `tests/develop/manual_mask_tools.test.js`、正式导入图核对 | 段构造断言已由正式模块测试覆盖；控制器命令封装隔离保留，待右栏生命周期重构时抽离。 |
| `shell/share_controller.js`（6 项） | 无正式入口调用者（V3-26 分享 GUI 闭环未接）；服务层 `share_package`/`share_import` 已实现 | 全仓导入图核对（0 个正式引用）、隔离测试独立执行 | 备用状态控制器隔离保留并标注为后续接入项，不为了保留用例数接回正式构建。 |
