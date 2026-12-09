# FIX06 · 取证与实施摘要（2026-12-09）

基线源码 `4491db1`，正式 Release `550146b215e7…`；修后正式 Release `aa7c807d1adc…`（同源码基线叠加 FIX06 工作树补丁，未提交）。真实样片、诊断、原始日志和成片仅在 `artifacts/fix06-verification/`。样片用匿名标识，均为本机已准入输入。

| 判据 | 状态 | 结果与证据 |
| --- | --- | --- |
| FIX06-01 · RAW 曝光 | **fail / 量测未齐** | 基线 RAW-A 的 100% 轨迹：四次有确认帧，观测到 16 次 `service.budget.work`，第 5 轮复位后的确认帧被隔离门拒（`outstanding=0`）。修后独立重试：确认 r2，但终帧仍被 `service.budget.work` 拒；未见隔离。普通图固定档 5/5，跨 21.6 秒仍出帧。现有 trace 是入队口径，未测同钟原始输入、分阶段显影及真实五轮 RAW，不报完整 p95、不关闭 Q-009、不计 B11。`gui-raw/`、`fixed-gui-raw/`、`fixed-gui-ordinary/`。 |
| FIX06-02 · 真 RAW 画笔 | **pass** | 正式服务 `Region` 对同确认的冻结 Current/Original PNG：5568×3712 sRGB；ROI 160×96，实际 2 个 256² 块 miss＋insert，跨块 RGBA8 15,360 像素最大差 0。停用画笔后左右各 2,162／2,167 个变动像素，笔外 0。`raw-durable.log`：仓内 `fix06_raw_brush_parity` 的 macOS Release ignored 专项已实跑 1/1（`FIX06_RAW` 及 `FIX06_OUT` 由本机环境提供）；`raw-run-04.log` 是独立预探针。 |
| FIX06-03 · 真实构图、曲线与混色 | **四条手势补齐；数值精确腿未齐** | 真实普通图：拖出新裁框 r1、两点拉水平 r2（−6.7°）、曲线拖点 r3，分别有常规画布的不同像素摘要；蓝域饱和度真实拖到 44 并落 r4，另在配色夹具实测同动作的照片区域摘要改变。数值框曾提交并只改该轴，但只捕获到夹限值 100，未验指定合法目标值。见 `fixed-gui-quality-r2-*/`、`fixed-gui-quality-r3-*/`；既有框移位／边角缩放未代签。 |
| FIX06-04 · 写失败与恢复 | **部分取证** | 正式 Release 同进程实测：r5 落盘，隔离库写失败 r6，UI 显示 `service.archive.write_failed` 且库仍为 r5；撤测试触发器后从「重试保存」入口把原 r6 落库并由独立连接读回，未另验关闭重开。原生出片选址未取得已接纳批次，实际发布失败与原票重试的 GUI 腿仍未测；服务回归 `retry_after_target_conflict_uses_new_directory` 通过，不代签。 |
| FIX06-05 · 预览误隔离 | **修复已验；同 RAW 长轨迹仍受预算拒绝** | `stale-timeout-old.log` 在旧实现受控复现 A 结算后旧时钟仍能隔离 B。修后请求绑定的定时器、迟到不绘制和原始 ACK 由 `frame_ack.test.js` 验证。修后普通图 5/5 且在 21.6 秒仍出确认帧，无隔离／预览错误（`fixed-gui-ordinary/report.json`）。同修订独立注入构建：真实后端登记 1 个租约，前端未收包，自己的截止点隔离保持 `outstanding=1`，新帧被拒、进程退出后同隔离数据根恢复（`fixed-gui-unanswered/report.json`）。同 RAW 的修后首轮到达正常预算拒绝，不能称长轨迹完整。 |

门禁：`CARGO_NET_OFFLINE=true ./scripts/check.sh` 全绿（含 Node 118/118、有 `frame_ack`）；OpenSpec change `--strict` 校验通过。不以门禁当 GUI、C23、C32 或 C24 验收。Q-009 的短轨迹分配失败是独立风险，正式批导并发不是前置成因；未定位到实际申请点，不在本次提高额度或更改精度。
