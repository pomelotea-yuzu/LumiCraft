# 08 · 快照导出贯通到目标文件选择（任务 2.3 之二／三）

日期：2026-12-03。范围：设计 §1「文件对话框绑定发起时的会话令牌，返回后若会话过期则拒绝；
接纳点一次性验证会话并冻结当时的确认修订、源引用及目标，不分两次从可变状态取值，不等待保存」，
对应 W06 的「活跃草稿、未保存及保存失败时，导出只使用接纳时的确认状态；迟到文件对话框不得替
另一张照片接纳」。

## 1. 从"写进导出目录"改成"另存为"

06 号文档的导出只有一个 `outputName`：文件永远落进 `artifacts/…/exports`，用户选不到目标位置，
也没有会话令牌可绑定。本节补齐：

- 前端（`apps/desktop/src/production.js` 导出按钮）先记下 `state.sessionToken`（`prod_open` 返回的
  原片 sha256），再调原生 `plugin:dialog|save`；返回为空即"已取消导出：未写任何文件"；
  返回后若令牌已变（对话框迟到，期间换了图），前端先拒，Rust 在接纳点还会用同一令牌复核一次。
- `capabilities/default.json` 加 `dialog:allow-save`——只有 `dialog:allow-open` 时保存面板会被
  权限层直接拒掉。
- `prod_export` 新增 `session` 与 `targetPath` 字段。目标解析集中在纯函数
  `resolve_export_target()`：绝对路径按原样用（含中文文件名），为空则退回默认目录
  （自动化复跑不需要模态框）；相对路径拒（`target_not_absolute`）；扩展名与所选格式不一致拒
  （`target_format_mismatch`，`jpg`/`jpeg` 都算 JPEG），避免"选 PNG 写出 `.jpg`"的歧义文件。
- 会话令牌不符 ⇒ `service.stale.export_session`，不占用导出槽位。

## 2. 导出不再替用户确认草稿

设计 §1／W06 要求"导出不含活跃草稿，导出只使用接纳时的确认状态"。2.2 的实现是
"导出前若存在活跃草稿先落一次确认"——那等于用一次点击替用户新增了一个修订，
既污染撤销历史，也让「已保存」角标在导出后跳版。现在：

- 活跃草稿原样保留（用户松手后仍可继续拖），成片取点击这一刻之前最后一次确认的修订；
- UI 明示：有草稿时提示「存在未确认草稿：本次导出第 N 版的已确认编辑」，无草稿时提示
  「导出第 N 版的已确认编辑」，并带上目标路径与任务号；
- 完成／失败仍按任务号归属（`导出 #7 …`），不改写当前照片的编辑状态。

## 3. 接纳点一次性取值 + 原片别名早拒

`submit_export()`（`crates/lumicraft-service/src/lib.rs:827`）原先分两次读可变状态：
先 `committed()`，再单独取 `session`。换图正好插在中间时，任务会带着 A 的快照和 B 的重验路径入场，
只能靠 `run_export()` 的第一道身份核对兜底。现在在**同一把锁**里取会话与确认快照，
再依次做：快照相等性（`export_snapshot`）→ 原片别名（新增）→ 计划编译。

新增 `same_file()`：先比规范路径（挡符号链接别名），再比设备号＋inode（挡硬链接别名）。
`v18` 已证明"目标已存在／别名"在发布阶段撞不进去且原片字节不变；本节把它提前到接纳点，
省掉一次完整渲染，也避免"渲染完才发现选错位置"。

## 4. 证据

```
$ ./scripts/check.sh
hygiene: ok / cargo fmt --check: ok / clippy --workspace --all-targets -D warnings: ok
cargo test --workspace: ok / node tests: ok（region.test.js 14 passed / 0 failed）
all gates: ok

lumicraft-core 83 | lumicraft-io 97(3 ignored) | lumicraft-service 61
matrix_e2e 13(+1, 1 ignored) | edit_session 10 | observation 6 | composition_pixels 5 | archive_crash 3
desktop-proto 9(+1) | pipeline_e2e 3(1 ignored)
```

`matrix_e2e` 12→13 是接纳点别名用例，`desktop-proto` 8→9 是目标解析用例。

| 用例 | 断言 |
| --- | --- |
| `matrix_e2e.rs::v18b_source_alias_is_refused_at_acceptance`（新） | 目标＝原片本身：软链别名与硬链接别名都在接纳点回 `service.fault.target_is_source`；不占导出槽位；原片字节一字未动；随后正常目标仍可导出 |
| `production.rs::export_target_must_be_absolute_and_match_the_chosen_format`（新） | 无对话框路径落默认目录；绝对路径（含中文名）按原样使用；相对路径与扩展名不符各自稳定码拒绝；`jpg`/`jpeg` 都接受 |
| 既有 `v14_export_survives_draft_and_source_switch_during_run` | 入队后改草稿、撤销、切图都不影响已接纳任务的输出 |
| `matrix_e2e.rs::v18_existing_target_and_alias_are_never_overwritten`（改） | 同名目标仍在发布阶段拦住（`TargetExists`）；指回原片的软链别名改为**接纳点**拦住（`target_is_source`），两种情况下已有成片与原片字节都不变——口径变化见 §6 |
| 既有 `observation.rs::observation_never_changes_export_content` | 观察配方（「前」／工具视图）不改写成片内容与尺寸 |

## 5. 本节**没有**验的（不得当作通过）

- 原生对话框在真机上的返回值形状：`plugin:dialog|save` 与已有的 `open` 一样按"字符串路径"消费
  （插件 JS 包装层不改写返回值）。若 Tauri 某版本回 `{path}`，症状是 `targetPath` 反序列化失败并
  在错误条上显示稳定码，不会静默写错文件——真 GUI 复跑时必须确认一次。
- 保存面板被用户取消、指到只读目录、指到另一卷等真实交互路径，属 3.1／3.2 的 Release 真 GUI 取证。
- 「放弃并留下」之后重试保存：本节点结束时 `retry_save` 仍只重放"失败记录"，被 `abandon()`
  清空的待办无处重试——该洞已在 [09](09-pending-save-loop-and-injection-evidence.md) §1 修掉。
- 注入旧帧、预算拒绝在界面上的可复核证据见 [09](09-pending-save-loop-and-injection-evidence.md) §2。

## 6. 口径变更（收口时同步进 spec 的措辞）

- `prod_export` 的入参增加 `session`（原片 sha256 会话令牌）与 `targetPath`（原生另存为的绝对路径）；
  两者不符或目标扩展名与格式不符都在接纳点拒绝，不占导出槽位。
- `submit_export()` 改为在同一把锁里一次性取会话与确认快照，并新增原片别名拒绝：
  指向当前原片（软链或硬链接）的目标从"发布阶段撞 `TargetExists`"提前为"接纳阶段 `target_is_source`"。
  这条改动落在 C03 已归档的 V18 用例上，测试与结论都已随之更新，不是回归。
- 前端导出不再自动确认活跃草稿：成片始终等于点击时刻最后一次确认的修订。

