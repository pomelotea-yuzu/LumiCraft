# FIX04 · 交接：整理桌面编辑器的模块边界

一次交付完成页面、Tauri、服务与测试四组搬迁，以及唯一获授权的行为窄修。FIX04-01～05 均有证据，门禁全绿。基线 `3bc4344`，没有 push、没有改产品配置、没有新增 IPC。

## 已核实事实

- **页面职责**：`apps/desktop/src/style_controller.js` 持有模式、预设目录、全览代次/选中、缩略图与试用意图/请求号/令牌/pending；`export_controller.js` 持有 `pendingExport`/`currentBatch`。`production.js` 只经 `readEditorContext()` 只读投影提供上下文；选项弹窗、共享修订写入和预览调度仍留页面。绑定方法幂等，页面在原交接位置分别调用，监听相对顺序未变。
- **回执窄修**：发 `prod_preset_trial` 前推进意图并记请求号，回包时要求票仍属当前意图/请求号/激活/上下文/基修订；`finally` 只清自己仍持有的 pending。修前基线 4 个反例全失败、正例通过；修后 5/5 通过。`trialRequestOwned` 在 `style_browser.js`，是此次唯一行为变更。
- **Tauri**：40 个生产命令与专属 wire 分到 `production/{workspace,presets,preview,export,edit}.rs`，`generate_handler!` 直指子模块；61 项登记逐项同序，55 个命令函数体规范化后零差异。根模块留 15 项与 `ProdState`、面板规格、存档/离页、诊断、boot。
- **Service**：25 个编排方法分到 `session_flow.rs`／`preview_flow.rs`；`PreparedOpen`、`state_persisted` 随会话组；`begin_switch` 提为 `pub(super)` 保留 `sync.rs` 的 crate 内可达性。锁、账本、`PreviewGate`、`PublishedView`、账本联动与共享工作图调用都没动。
- **测试迁移**：七块尾部测试落到同模块 `tests.rs`，原过滤名与 ignored 子集不变；全量测试 507 → 508，唯一新增是旧会话 `Ok(frame)` 的正向拒绝用例。
- **正式构建**：空 `CARGO_TARGET_DIR` + `--features tauri/custom-protocol` + 临时 identifier `app.lumicraft.fix04probe`，隔离数据根下真 GUI 6/6 PASS；二进制内嵌新 ESM。

## 踩过的坑

1. **切块边界要包含 doc 注释**：按函数签名切片会把下一段的 `/// # Errors` 留到根模块，clippy 直接报 `empty line after doc comment` 与 `missing_errors_doc`。归位注释后才过。
2. **显式导入胜过 `use super::*`**：service crate 开了 pedantic，新模块的通配符导入触发 `wildcard_imports`；改成显式 `use super::{...}`。
3. **测试桩要拆 `{ req }`**：`invoke` 的第二参是 `{ req: {...} }`，直接存整包会让意图号变成 `undefined`，误判成修正失败。
4. **AX 谓词要对列表元素做子串匹配**：`'文本' in texts列表` 检查的是元素相等，不是子串；自动开图的 `photos` 字段在 `session-start` 时就固定，开图证据取空白态退场与文件名。

## 接手点

- 后续要改风格/导出 UI，先读两个控制器，不要再往 `production.js` 加专属状态；新增绑定记得保持幂等与页面调用位置。
- `trial_ack.test.js` 直接装配真控制器，用受控 deferred 验回包顺序；改 `startTrial` 的票语义必须先跑它。
- 真实试用开始回执的 WebView 交付顺序、原生选址、混合组出片仍未取证；Q-002～Q-005 与 C12 候选包未验状态不因本轮改判。FIX03 在办重试的未定点覆盖仍不代签。

证据、命令与边界见 [implementation/verification.md](implementation/verification.md)；运行记录见 [gui-smoke.json](implementation/gui-smoke.json)。
