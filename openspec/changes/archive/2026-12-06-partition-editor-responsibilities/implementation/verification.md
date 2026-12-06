# FIX04 · 验证记录

基线：`3bc4344`（FIX03 归档提交）。所有对照均在同一 macOS 工作区、同一提交基线上采集；历史未测项不因本轮搬迁改判。

## 判据逐条结果

| 判据 | 结果 | 证据 |
|---|---|---|
| FIX04-01 正式页、风格浏览与批次反馈保持原工作流 | 受控层 `pass`；真实 Release 冒烟见下节 | Node 105/105；`export_controller.test.js` 覆盖监听只注册一次、正常范围/所选范围原请求结构、挂起换激活与取消选址不提交、批次事件刷新、切图清提示不清批次；`trial_ack.test.js` 覆盖正常顺序成功仍安装令牌并预览一次。真实原生选址与混合组发布仍不在承诺内。 |
| FIX04-02 IPC 注册、wire 和事件不变 | `pass` | `ipc-registry-before.txt`/`ipc-registry-after.txt` 逐项同序，61 项（55 生产命令 + 6 根命令）无重名、无路径重复；`tauri-command-bodies.txt` 记录 55 个命令函数体规范化后零差异；仅 `open_json`/`resolve_export_target`/`export_session_guard`/`compose_next`/`to_patch` 改为 `pub(super)`，供 `production::tests` 受限导入。`cargo check -p lumicraft-desktop-proto --all-targets` 与 23 个生产单测通过。 |
| FIX04-03 开关图、已发布视图及预览票边界不变 | `pass` | T05 点名八个集成 target 全过：`c09_workspace` 6、`edit_session` 15、`viewport` 2、`pressure_interleave` 2、`exit_export_injection` 7、`frame_accounting` 2、`br02_external_inputs` 5、`ui02_style_browser` 4；`br03_02` 两个 lib 用例通过。新增 `an_executed_frame_from_a_replaced_session_cannot_paint_the_new_photo`：先真实执行并持有 A 的 `Ok(frame)`，激活 B 后交回，断言不绘制且 B 可出帧——补上旧例只交回 `Err` 未覆盖的正向路径。 |
| FIX04-04 私有测试迁移不删覆盖，成像不分叉 | `pass` | 迁移前 507 条、迁移后 508 条测试全名，`test-list-before.txt` 对照无丢失，唯一新增为上述旧帧用例；ignored 子集 20 → 20，`test-ignored-before.txt` 对照无增删、无身份变化。七块测试按原 `#[cfg(test)] mod tests;` 层级落到同模块 `tests.rs`，内部 lint 属性随文件保留。`shared_targets` 与 `fix03_export_exec` 回归通过。 |
| FIX04-05 旧开始成功回执与新意图隔离 | `pass` | 用 `git show 3bc4344:apps/desktop/src/production.js` 的真实旧函数跑同一组受控 deferred：4 个反例全失败、正例通过（修前）；修后 5/5 通过。测试直接装配 `style_controller`，不复制比较式；覆盖无 token 取消后复活、切激活、B 先/A 先后旧令牌回退、旧 `finally` 不清新 pending，以及有效回执正例。 |

## 分组搬迁记录

- **页面（D1）：** `style_controller.js` 持有模式、预设目录、全览代次/选中、缩略图与意图/请求号/令牌/pending；`export_controller.js` 持有 `pendingExport`/`currentBatch`。页面只经 `readEditorContext()` 只读投影提供当前照片、激活、上下文、修订、组图与会话；选项弹窗、保存预设、共享修订写入和预览调度仍在页面。两个控制器的绑定方法都做幂等保护，页面在原交接位置分别调用，保持同目标监听相对顺序。
- **Tauri（D3）：** 40 个生产命令与专属 wire 移入 `production/{workspace,presets,preview,export,edit}.rs`，`generate_handler!` 按原表位直指子模块路径，未加转发；根模块保留 `ProdState`、面板规格、存档/离页、诊断、boot 等 15 项。
- **Service（D4）：** 25 个编排方法移入 `session_flow.rs`／`preview_flow.rs`；`PreparedOpen` 与 `state_persisted` 随会话组走，`begin_switch` 提为 `pub(super)` 保留 `sync.rs` 的原 crate 内调用范围。`ServiceState` 锁、账本、`PreviewGate`、`PublishedView`、`sync_preview_generations`、`render`/`working_for` 与共享工作图调用未移动。方法体对照仅 `begin_switch` 有可见性字串差异。
- **测试（D5）：** 七块按原过滤名落到 `exec/tests.rs`、`plan/tests.rs`、`document/tests.rs`、`src/tests.rs`、`gesture/tests.rs`、`archive/tests.rs`、`production/tests.rs`。

## 正式桌面冒烟（D6）

构建用空目录 + 生产协议特性，identifier 只覆盖本次构建的 app_data_dir，不改产品配置：

```
mkdir -p /tmp/fix04-gui-target
CARGO_TARGET_DIR=/tmp/fix04-gui-target \
TAURI_CONFIG='{"identifier":"app.lumicraft.fix04probe"}' \
CARGO_NET_OFFLINE=true cargo build --release -p lumicraft-desktop-proto \
  --features tauri/custom-protocol
```

- 产物：`/tmp/fix04-gui-target/release/lumicraft-desktop-proto`，SHA-256 `ad15a167d54c729766c76fdfcb0eb4067b63c17ae1cc8bb7f560c2a69aed2176`；由归档提交 `78d7d0f` 的干净工作区构建（实施过程中的中间产物摘要 `f36443ed…` 不冒认为最终身份）。裸 Release profile 不作为正式 Tauri 模式证据。
- 二进制内嵌资源可查到 `/style_controller.js` 与 `/export_controller.js`；`strings` 只作嵌入证据，功能点通由下面的真 GUI 确认。
- 隔离测试根：`/tmp/fix04-gui-home/Library/Application Support/app.lumicraft.fix04probe`；启动诊断实读 `dataDirKind=app_data_dir`、`devEntry=false`、`profile=release`，确认指向该根后才布置夹具。
- 冒烟脚本：`~/Developer/tools/uiauto/fix04_smoke.py`（不入库），证据 `implementation/gui-smoke.json`。**6/6 PASS**：空白正式页与导出入口；隔离数据根与 release/profile；`LUMICRAFT_AUTOOPEN` 走 `prod_open` 后风格/导出入口出现；点「风格」呈现预设目录/空态（新 style 控制器已装配）；点「导出…」呈现按捕获上下文生成的说明（新 export 控制器已装配）；空白态退场且文件名可见。
- 边界：原生目录选址、混合组真实出片、试用试用/取消在真 WebView 的 IPC 交付顺序仍不由本轮 GUI 代签；后者由受控 deferred 测试覆盖。旧 UI02/C11 脚本硬编码正常数据域，未原样运行。

## 门禁与回归

- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`：`ok`。
- `cargo test --workspace`：全绿。两个新 lint 根因已消除：搬迁时滞留的 `open` / `publish_viewport` doc 注释归位，两个服务编排模块改用显式 `use super::{...}` 而非通配符导入。
- Node `105/105`（含新 `trial_ack.test.js` 5 与 `export_controller.test.js` 7），已列入 `scripts/check.sh` 默认列表。
- 共享回归：`shared_targets` 5 passed / 2 ignored，`fix03_export_exec` 2 passed（读回判据未重跑历史未测项）。
- 全量 `CARGO_NET_OFFLINE=true ./scripts/check.sh`：`all gates: ok`（105/105 Node、Rust 全 workspace、洁净度）。归档只改文档与目录位置，提交后复跑同一门禁仍为 `all gates: ok`。

## 未改判的历史状态

本轮不改判 Q-002／Q-003／Q-004／Q-005 的证据状态，不为 FIX03 在办重试补签未定点覆盖，不改 C12 候选包、真 RAW 混合组出片与真实原生选址的未验结论。
