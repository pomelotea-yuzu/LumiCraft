# FIX06 · 交接（2026-12-09）

C31 后的编辑质量复验与定向修复：在共用正式 Release 上先找真实失败，再修本轮能安全闭环的缺陷。Q-012（已结束预览请求的旧定时器误隔离新请求）已窄修并验证关闭；Q-005（真 RAW 画笔同快照像素对照）与 Q-003（构图／曲线／混色真实手势）补证关闭。RAW 曝光预算拒绝按规范记性能分流，带量测交 C23。

## 交付与证据

- T01–T05 全勾选；五条判据按规范终点记账，摘要见 [implementation/handoff.md](implementation/handoff.md)，逐条证据见 [implementation/verification.md](implementation/verification.md)，原始产物在 `artifacts/fix06-verification/`（不入库）。
- `fix06_raw_brush_parity.rs` macOS Release ignored 专项实跑 1/1：跨 2 个 256² 块、15,360 像素 RGBA8 最大差 0；`frame_ack.test.js` 受控时钟 9/9；正式 Release 普通图 5/5、进程级真未应答三腿复用 C31/T08 23/23；`./scripts/check.sh` 全绿（Node 118/118）。
- 增量规范并入 [basic-adjustments](../../specs/basic-adjustments/spec.md)、[local-adjustments](../../specs/local-adjustments/spec.md)、[composition-and-color-tools](../../specs/composition-and-color-tools/spec.md) 与 [desktop-editor-shell](../../specs/desktop-editor-shell/spec.md)；不改历史 Change，不代签 C23／C32／C24。

## 接手点

- **C23（性能）**：RAW 曝光 100% 轨迹在 `service.budget.work` 处挡确认帧，实际申请点未定位；带本轮量测定位普通负载预算拒绝，再决定是否动调度或显影阶段。短轨迹不计 B11，不关 Q-009；不提高额度、不降精度。
- **C24-03（出片 GUI）**：保存失败／原修订重试已有同进程证据；原生出片选址未取得已接纳批次，`io.publish.target_exists` 与原票换目录重试的 GUI 腿 `blocked`。服务回归 `retry_after_target_confirmation_uses_new_directory` 不冒作真机证据。
- **Q-013（构图）**：规范要求移动及缩放已有裁框，源码仅确认拖出新框入口；交独立构图 FIX 取证，C24 核对首版归属，不用重画充当交付。
- **FIX06-03 余项**：混色数值提交只捕获到夹限值，指定合法目标值腿随后续有 GUI 的实机轮次补证。

## 复跑

```bash
CARGO_NET_OFFLINE=true ./scripts/check.sh
FIX06_RAW=<本机已准入 NEF> FIX06_OUT=<尚未创建的隔离目录> \
  cargo test -p lumicraft-service --test fix06_raw_brush_parity --release -- --ignored
cd apps/desktop && node --test src/frame_ack.test.js
```
