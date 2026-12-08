# FIX05 · 交接（2026-12-08）

Q-008 已关闭。正式「所选／整组」出片现在按同一份只读逐图确认清单接纳：面板展示方案与确认修订，服务在提交读快照按完整原片绑定、当前指针和确切 token 唯一冻结；提交前失配只拒该项，读快照后的方案修改不改原票，批位安装前再核对权威上下文。

## 交付与证据

- 8 项任务全勾选；判据与命令见 [implementation/verification.md](implementation/verification.md)，原始产物在 `artifacts/fix05-verification/`。
- 旧端 `eddab65` 定向复现 1/1；服务定向 5/5；JS 15/15；正式 Release 真 GUI 16/16；`./scripts/check.sh` 全绿。
- 增量规范已并入 [export-workflow](../../specs/export-workflow/spec.md)；不改 C26 历史，不代签 C30。

## C30 接手点

- `prod_export_manifest` 返回一次性 `manifestId`、有序行 ID、两类确认身份与不可用原因；服务内部保留同序 `SourceBinding`，不下发前端。
- `prod_export_begin` 对所选／整组必须带 `manifestId`；旧裸请求、错范围、伪报当前、过期或已消费清单分别给出稳定拒绝码。当前范围与独立 `prod_export` 保持原契约。
- 成功冻结票含规范路径＋摘要绑定、确切 `variant_id/revision_token`、会话或存档确认来源、确认快照、规格与 `plan_id`。无票失败不派工也不可同票重试；已接纳票的重试仍走原规则。
- C30 T07/T11 从这些字段接手，不另造宽松入口；兼容单张的账本／镜像问题（C30-R02）未由本 Change 处理。

## 复跑

```bash
cargo test -p lumicraft-service --lib fix05_tests
cd apps/desktop && node --test src/export_controller.test.js src/export_ui.test.js
python3 ~/Developer/tools/uiauto/fix05_t07.py
```
