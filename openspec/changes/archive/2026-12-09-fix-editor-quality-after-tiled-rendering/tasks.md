# FIX06 · 任务

状态：实施与取证完成，五条判据按规范终点记账；按五个编号的摘要见 [交接摘要](implementation/handoff.md)，逐条证据见 [取证摘要](implementation/verification.md)。需交出的项（Q-009／Q-002 的性能、Q-004 的出片 GUI 腿、Q-013）不因本 Change 归档改判。

判据索引：[FIX06-01 曝光复测](specs/basic-adjustments/spec.md) · [FIX06-02 RAW 画笔](specs/local-adjustments/spec.md) · [FIX06-03 真手势](specs/composition-and-color-tools/spec.md) · [FIX06-04/05 写入恢复与预览隔离](specs/desktop-editor-shell/spec.md)。

- [x] **T01 · 锁来源、身份与协议。** 已冻结基线源码 `4491db1`、基线／修后正式 Release 摘要、系统／显示、隔离数据根、匿名样片与回放轨迹，登记于 `artifacts/fix06-verification/build-identity.txt` 与取证摘要；只复用条件吻合的既有分组，不拼接不同条件的数据。匿名本机证据清单见交接摘要（D1）。
- [x] **T02 · 共用 Release 做一次 GUI 复验。** 同一修后正式 Release 重放原 RAW／普通图曝光轨迹，补新裁框、两点拉水平、曲线拖点、混色真实滑杆与数值提交、保存失败／重试；原生出片失败腿未取得已接纳批次，按规范记 `blocked` 并交 C24-03。只有真实 WebView／指针／native 对话框步骤跑 GUI，故障与重试复用实际生产接缝（FIX06-01/03/04/05）。
- [x] **T03 · 做真 RAW 画笔专项。** 在正式服务入口提交画笔、冻结 PNG 票；独立解码并对照准确 100% 区域（跨 2 个 256² 块、15,360 像素 RGBA8 最大差 0）、笔迹消融与无效应区。`fix06_raw_brush_parity.rs` macOS Release ignored 专项实跑 1/1，私有样片不入库（FIX06-02）。
- [x] **T04 · 按复现分流。** Q-012 请求定时器同一性回归 9/9 并完成窄修，成功／拒绝、准备超时、真未应答与迟到 ACK 全覆盖（FIX06-05）；Q-009 预算拒绝独立记账并带量测交 C23，未定位申请点不改额度／精度／调度边界；数值精确目标值与出片发布失败 GUI 腿证据不足，按规范终点标未齐／`blocked` 并记明归属，不以分流当成功修复。
- [x] **T05 · 交付与归档。** 复跑受影响实机组与保护判据；执行 `./scripts/check.sh` 全绿（Node 118/118，含 `frame_ack`）；按五个编号留短摘要（构建／命令／产物／量测／问题判定／余项归属）。只更新实际补齐的 Q-003／Q-005（关闭）、Q-004（部分）、Q-009（改记本轮复现）、Q-012（关闭）、Q-013（新增）；规范校验通过后合并增量并归档，不代签 C23／C32／C24。
