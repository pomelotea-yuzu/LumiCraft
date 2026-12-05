# UI02 · 验证摘要

## 开工条件

用户明确指令「开始UI02」构成实施授权。真实应用数据目录只有 1 条预设，本轮未宣称规模已触发扩展；120 条合成目录只用于上限验证，不灌入正式目录。

## 判据结果

| 判据 | 结果 | 命令或证据 |
| --- | --- | --- |
| UI02-01 从快捷入口按需找选 | **通过（自动化）** | `cargo test -p lumicraft-service --test ui02_style_browser ui02_01`；`node --test apps/desktop/src/style_browser.test.js`；`python3 ~/Developer/tools/uiauto/ui02_gui.py`（20/20，`artifacts/ui02-verification/gui/ui02-main.json`）：空态未摆假卡、8 条真实预设才出现「浏览全部」、搜索「配方 02」只留 1 张卡、坏条目标不可用原因且不能应用、一键换模式保存入口仍在。 |
| UI02-02 在当前图旁浏览后返回调整 | **通过（自动化 + 交付方人工签收）** | 自动化已覆盖：同组工作区与当前图仍在、浏览区独立滚动、返回调整后触发控件可达、A→同激活回退（GUI 20/20）。2026-12-05 21:43 交付方打开 Release 实机检查后确认「感觉没问题」，宽／窄布局、照片条独立区域与返回后的面板位置／焦点按人工实机签收；100%＋非零平移与 A→B→A 的专项视口回退未逐项重跑，按本 change 边界不重复 UI01 全套验证。 |
| UI02-03 大目录滚动、筛选和关闭 | **通过（自动化）** | `cargo test -p lumicraft-service --test ui02_style_browser ui02_03`（128 px、≤128 KiB、指纹不符拒绝、显式归还后在途为 0）；`node --test apps/desktop/src/style_browser.test.js`（单工作位、16 待办、32 对象、代次失效归还）；GUI 搜索筛选后关闭重开卡片不串条目。参考小图是项目合成图的共享成像示意，实际效果仍由当前照片试用区分。 |
| UI02-04 找到、试用、取消／应用，再继续调整 | **通过（自动化）** | `cargo test -p lumicraft-service --test ui02_style_browser ui02_04_barriers`（旧开始在「已校验、未安装」处被取消挡下；旧应用在令牌消费前被取消挡下；有效应用只提交一次且可撤销）；`ui02_04_empty_selection_is_rejected_not_treated_as_all`；Node 覆盖空选不试全部、回执身份、确认与保存反馈分离；GUI 完整走「选卡→试全部→取消→再试→应用→返回」，修订 r0→r1，保存反馈为「正在保存」而非已保存。 |

## 门禁与交付

- `./scripts/check.sh` 全绿：hygiene / fmt / clippy `-D warnings` / Rust 全量测试 / Node 89 项（含新增 6 条 UI02 纯逻辑用例）。
- `cargo build --release -p lumicraft-desktop-proto` 通过；真 GUI 走的是这个 Release 二进制。
- GUI 夹具脚本先备份应用存档、注入 8 条有界预设，结束恢复；`artifacts/ui02-verification/gui/ui02-main.json` 保留原始 20/20 记录。交付方随后打开同一 Release 二进制肉眼检查，确认无问题并指示归档。

## 未测与边界

- 交付方 21:43 肉眼签收 Release 的整体主路径与布局，无问题反馈；此前因 AX 改窗口尺寸失败而挂账的 960×640 视觉项据此关闭。100%＋非零平移、A→B→A 的专项视口回退未逐项重跑，不冒充专项通过。
- C10 写屏障并发、批量坏档与原生文件面板历史未测项不因 UI02 改判，也未重跑 C05–C10 迁移与全成像矩阵。
- 首版仍只有「我的预设」一个真实来源；没有滤镜算法、LUT／滤镜包、内置风格内容或云同步。
