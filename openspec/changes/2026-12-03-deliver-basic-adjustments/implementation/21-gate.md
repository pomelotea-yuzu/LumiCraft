# 21 · T21 纳入现有门禁

日期：2026-12-03。状态：**T21 完成**。圆盘映射、输入交错、帧接纳与右栏规格的 Node 用例全部接入 `scripts/check.sh`，region 回归保留。

## 1. 实现

| 位置 | 内容 |
| --- | --- |
| `disc.js`／`disc.test.js` | 三盘共用的死区、相对位移、量化、限幅与标记投影（7 条）。 |
| `patch_queue.js`／`patch_queue.test.js`（新） | 从生产页抽出的输入交错状态机：一在途、一可替换待办、最新完整目标覆盖、松手先冲刷再确认（2 条）。`production.js` 已改用该模块。 |
| `frame_gate.js`／`frame_gate.test.js`（新） | 帧接纳最后一层判定（服务状态机之外）：未接纳／错源／过期视图／过期快照／序号倒退（1 条）。`production.js` 的 `decodeFrame` 后校验改用它。 |
| `panel.test.js` | 右栏规格生成 4/4/3/3 与三个圆盘（4 条，T16 起已在门禁）。 |
| `scripts/check.sh` | `node --test` 显式列出 `region/panel/disc/patch_queue/frame_gate` 五个文件；缺 Node 时仍打印跳过，但专项通过只认实跑（本机 Node 存在，31/31）。 |

## 2. 验证

- 单独执行：`node --test apps/desktop/src/{region,panel,disc,patch_queue,frame_gate}.test.js` → **31 tests / 31 pass**（`artifacts/c05-verification/t21-node.log`）。
- 标准门禁：`./scripts/check.sh` 全绿且 Node 段命中同一批用例（`artifacts/c05-verification/t21-gate.log`）；`region.test.js` 仍在列表中。
- 门禁脚本保留 fmt／clippy／cargo test／洁净度四段，本任务未放宽任何阈值。

## 3. 边界

- 真 GUI 的连续手势、键盘连发与撤销深度由 T24 在 Release 构建复核；本任务只保证自动化用例进门禁。
