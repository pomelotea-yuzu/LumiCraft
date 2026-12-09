# FIX06 · 交接摘要（2026-12-09）

基线源码 `4491db1`；基线正式 Release `550146b215e7…`；修后正式 Release `aa7c807d1adc…`（同源码基线叠加 FIX06 工作树补丁）。构建命令与产物见 [build-identity.txt](../../../../../artifacts/fix06-verification/build-identity.txt) 与 `artifacts/fix06-verification/release-fixed-build.log`。原始日志、诊断、成片与匿名样片只在 `artifacts/fix06-verification/`，不入库。

本 Change 是「复验 + 定向修复」：目标是找出真实失败、修掉本轮能安全闭环的缺陷，并把需扩项的缺口带量测交出，不是让五条判据全部转绿。四条增量规范都为 `blocked`／`untested`／性能分流定义了合规终点，下列结果均按该口径记账；**本摘要不代签 C23／C32／C24，也不作为首版同包放行证据。**

## 五个编号的判定

| 编号 | 判定 | 构建／命令／产物 | 量测与问题判定 | 余项归属 |
| --- | --- | --- | --- | --- |
| FIX06-01 · RAW 曝光 | **性能分流（规范终点）／p95 量测 blocked** | 正式 Release `gui-raw/`、`fixed-gui-raw/`；轨迹回放 `gui_exposure.py`／`gui_exposure_fixed.py` | 基线 RAW 4 轮有确认帧但观测到 16 次 `service.budget.work`，第 5 轮复位后确认帧被隔离门拒；修后独立重试确认 r2，终帧仍被预算拒绝。普通图固定档 5/5、跨 21.6 s 仍出帧。trace 是入队口径，未测同钟原始输入与分阶段显影，不报完整 p95 | 本会话沙箱无 GUI，不再扩采；预算拒绝的实际申请点未定位，带量测交 **C23**。短轨迹不计 B11、不关 Q-009；不提高额度、不降精度、不引入近似代理 |
| FIX06-02 · 真 RAW 画笔 | **pass** | `crates/lumicraft-service/tests/fix06_raw_brush_parity.rs` macOS Release ignored 专项实跑 1/1；`raw-durable.log`；正式服务 `Region` 预览 → 冻结 Current/Original PNG | 5568×3712 sRGB；ROI 160×96 跨 2 个 256² 块（miss/insert 各 2、驻留增 2 MiB）；15,360 像素 RGBA8 最大差 0，笔内左右各 2,162／2,167 变动，笔外 0 | Q-005 关闭。未代签前端坐标，不改分带出片 |
| FIX06-03 · 构图／曲线／混色 | **手势补齐；数值精确目标值未齐** | 正式 Release `fixed-gui-quality-r2-63406/`、`fixed-gui-quality-r3-63868/`；`gui_quality*.py` | 新裁框 r1（x1336,y739,2506×1721）、两点拉水平 r2（−6.7°）、曲线拖点 r3 均有不同确认修订与常规画布帧；蓝域真实拖动到饱和度 44 落 r4。数值框提交只改蓝色饱和度轴（夹到合法上界 100，符合产品格式化），但只捕获到夹限值，未验指定合法目标值 | Q-003 关闭；既有框移位／边角缩放见 **Q-013**，交独立构图 FIX，C24 核对归属。数值精确值腿随后续有 GUI 的实机轮次补证 |
| FIX06-04 · 写失败与恢复 | **保存侧 pass；出片 GUI 腿 blocked** | 正式 Release `fixed-gui-quality-58672/`、`fixed-gui-quality-r2-63406/`；服务回归 `retry_after_target_confirmation_uses_new_directory` | 同进程 r5 落盘、隔离库 r6 写失败，UI 显示 `service.archive.write_failed` 且库仍 r5；撤触发器后从「重试保存」把原 r6 落库并独立读回。原生出片选址未取得已接纳批次，`io.publish.target_exists` 与原票换目录重试的 GUI 腿未触达，按规范记 `blocked` | Q-004 保持部分取证；真实发布失败／原票恢复 GUI 腿交 **C24-03**，服务回归不冒作真机证据 |
| FIX06-05 · 预览误隔离 | **修复已验；同 RAW 长轨迹仍受预算拒绝** | `apps/desktop/src/frame_ack.test.js` 受控时钟 9/9；正式 Release `fixed-gui-ordinary/`、`fixed-gui-unanswered/`、`stale-timeout-old.log` | 旧实现受控复现 A 结算后旧时钟仍能隔离 B；修后请求级定时器、迟到不绘制、原始 ACK 由单测定向覆盖。普通图 5/5、21.6 s 仍出帧、无隔离／预览错误；独立注入构建登记 1 租约、前端未收包、自身截止点隔离 `outstanding=1`、旧进程退出后同数据根恢复（23/23 复用 C31/T08 三腿） | Q-012 关闭。同 RAW 长轨迹被预算拒绝（非隔离），随 FIX06-01 交 **C23** |

## 门禁

`CARGO_NET_OFFLINE=true ./scripts/check.sh` 全绿：`cargo fmt --check`、`clippy -D warnings`、`cargo test`、Node 118/118（含 `frame_ack`）、仓库洁净度。证据 `artifacts/fix06-verification/check-final.log`。门禁不代签 GUI、C23、C32 或 C24。

## 本会话补做

- 复核 Q-012 修复：请求级 `withPreviewDeadline` 取代旧全局前缀查询，成功／拒绝均撤自己的定时器；`deadline.expired` 阻止迟到准备结果派帧、迟到响应只 ACK 不绘制；`frame_ack.test.js` 9 条受控时钟用例覆盖 A 成功／拒绝、B 旧截止点不误隔离、真未应答隔离、准备超时、迟到 ACK。
- 复核 `fix06_raw_brush_parity.rs` 在正式 Release 下实跑通过（非零块命中断言 + 冻结 PNG 逐像素零差）。
- 复跑全量门禁并归档证据到 `check-final.log`；把五条判据按规范终点写成可交接摘要。

## 归档与接手点

- Q-012 已关闭：预览超时只归属于本轮请求；`frame_ack.js` 的 `withPreviewDeadline` 是唯一外层截止点，晚到帧按原 key ACK 但不绘制，真未应答仍交后端隔离与最后持有者退租。
- Q-003／Q-005 关闭；Q-004 部分取证、Q-009／Q-002 的 B11 交 C23，Q-013（既有裁框移动／边角缩放）与 Q-004 的出片 GUI 腿交 C24 对口，均不因本 Change 归档改判。
- 增量规范并入四条主 specs；Q-012 代码修复、判据证据与台账在本包内就位。归档仅代表本 Change 工作完成，不代表被交出项的验收通过。
