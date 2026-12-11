# C17 · 实施交接与证据索引

## 交付结论

C17 本地美妆已在同一源码树上完成：两项内建色（唇色、腮红）、独立强度与单项复位、单人范围内的可见部位定位与硬排除、候选确认事务、方案隔离冷开、共享配方与分块键、三条出片接纳分支的附件冻结，以及单右栏控件/叠加。

## 判据与证据

| 判据 | 证据 | 结论 |
| --- | --- | --- |
| C17-01 | `../../../artifacts/c17-verification/probe/T01-conclusion.md`；`../../../artifacts/c17-verification/probe/t01-*` 覆盖图与代理；`../../../artifacts/c17-verification/release-evidence/front-{makeup,neutral}.png` | T01 正面两项有效；侧片 09 近侧腮红有效；遮挡片 02/03 唇色 fail closed、腮红仍有效。Release 同包成片最大通道差 70、≥2 码值像素 5414 |
| C17-02 | `crates/lumicraft-service/tests/c17_makeup_contract.rs`；`apps/desktop/src/makeup_controller.test.js`；`../../../artifacts/c17-verification/gui/run/gui.json` | 候选/确认/草稿/撤销/离开、部分可用与不可用提示、一次拖动一个修订均有回归；真 GUI 完成人物确认→美妆识别→确认→滑杆草稿 |
| C17-03 | `crates/lumicraft-service/tests/c17_makeup_contract.rs::current_batch_freezes_active_makeup_without_reading_live_slot`；`real_makeup_probe` 的 Release 出片；`../../../artifacts/c17-verification/release-evidence/` | 当前图批次接纳并出片；Release 真样片 A/B 冷开语义由服务契约覆盖，同包原尺寸 PNG 独立解码、尺寸 1281×1920 |
| C17-04 | `crates/lumicraft-core/tests/c17_makeup_pixels.rs`；`../../../artifacts/c17-verification/check-final.log` | 中性短路、目标一致、孔洞硬门控、alpha 保留、按 S 读集的块贡献与归零失效均有回归；全门禁 ok |

## 构建与启动

- Release 二进制：`../../../artifacts/c17-verification/lumicraft-desktop-proto`
- SHA-256：`6597e06a04ee6e97f688593ee58ff933bdea47bd932d933924fb09cb8d4f9a62`
- 真 GUI 证据：`../../../artifacts/c17-verification/gui/run/gui.json`、`gui.png`
- 全门禁：`../../../artifacts/c17-verification/check-final.log`（fmt/clippy/test/hygiene + node 全绿）
- 真 GUI 记录中人物确认、美妆识别/确认、滑杆草稿与档库 schema=9/objects=1 全部 PASS；导出面板在自动化下未能触发最终按钮，故同包出片改由 Release 服务主链（真实 Vision＋原片＋正式 `submit_export`）完成并独立解码，不以 GUI 点击冒充通过。

## 已修真缺陷

- 确认路径锁重入导致候选识别后永久等待：改为锁外先算输入键、锁内只比较已有值。
- 存档引擎标签 `0.10.0` 未并入基础显影版本归一，导致上游人物附件失配：已并入 `imaging_engine()`。
- 有效人物范围身份被二次追加到供应者版本串：统一为调用方一次组串，分析与接纳两侧同源。
- 半脸特写把腮红投到发际：颊部锚改为眼与嘴之间的可见皮肤连通区，小幅外移，不取脸廓外缘。
- 唇部遮挡门槛过松：唇内高梯度/异色像素占比超阈值即整项不可用；孔洞样点按 S 中心硬门控。

## 边界

- 不代签 C23 性能收口或 C24 正式包放行。
- 未把多脸、眼妆、素材导入或跨图同步纳入本变更。
- 真 GUI 导出按钮的自动化点击未成功，已由 Release 服务同包出片补齐；不宣称 GUI 导出腿单独通过。
