# FIX04 · 基线：现有门禁与试用回执复现

基线：FIX03 归档提交 `3bc4344`。提案阶段只改文档，没有改任何产品文件。

- `CARGO_NET_OFFLINE=true ./scripts/check.sh` 在现有 macOS 工作区完成，`all gates: ok`，Node 93/93。它没有覆盖下列 UI 回包顺序，不能拿绿色基线证明该契约。
- 从 `git show 3bc4344:apps/desktop/src/production.js` 原样取 `trialTicket` 至 `notifyTrialInvalidated` 以及 `startTrial` 函数，在 Node `vm` 执行；用同提交的 `c10_ui.js::nextIntent`、`style_browser.js::{ackMatches, selectionForTrial}`，DOM 字段和 `requestPreview` 计数用桩，`invoke` 的开始成功回执用显式控制的 deferred promise。不改函数或模拟服务接纳；回执仿照真实字段，意图和激活／上下文／修订均匹配**本次已发出的**请求。

| 控制顺序 | 基线观察 |
|---|---|
| 发 A，暂扣成功回执；按旧激活 41 发无令牌取消（意图从 1 到 2），本地清令牌且隐藏；再交付 A（令牌 11）。 | 令牌重新变成 `11`，试用条可见，多请求一次预览。 |
| 发 A 再发 B；B 仍在途时先交付 A。 | A 的 `11` 被安装，`pending` 从 `true` 变为 `false`；B 此时仍未返回。 |
| 发 A 再发 B；先交付 B（令牌 12），再交付 A（令牌 11）。 | 最终令牌从 `12` 回退到 `11`。 |

这证明前端处理迟到成功回执有缺口，不是后台试用本身错误接纳或已保存，也未用真实 WebView 强制复现 IPC 重排。修正取证还要加一例：回执挂起时切换激活，再交付旧回执；本轮未运行。正式测试应调用实际控制器逻辑，而非只复制预期比较式；保留普通顺序的成功、取消与应用读回冒烟，不能用桩代替真实桌面启动。
