# C28 · 离线辅助选片 · 交接

**状态（2026-12-13）**：已归档。T01–T08、T10–T12 完成；`C28-02`／`C28-03` 通过（真 GUI 主串 10/10），`C28-01` 全类质量**未签通过**（用户决定不补证，按 `untested` 保留）。全部改动本地提交、未 push；全量门禁绿。增量规范已并入 [folder-workspace](../../../specs/folder-workspace/spec.md)。不代签 C23/C24。

## 交付内容

- **D1/D4 按需只读检查**：从 C22 组图网格显式发起，受理即冻结组图清单并立即回票，逐张读取经 `verify_source` 单句柄有界可取消、中性显影、1536 长边代理后跑规则；分析由 `spawn_blocking` 在门外执行，状态与停止不等后台结果。`CullingStateMachine` 以意图水位、runId、viewEpoch、resultRevision 仲裁，单页在途 + ACK、换组整体失效。
- **D2 四类建议**：`culling/rules.rs` 集中带版本的阈值常量与稳定原因码。模糊＝整图可评估块细节偏弱（纯色不判）；过曝＝近白大面积成块偏中部（孤立反光／仅边缘不触发）；相似＝组内 S 网格 dHash 两两取最佳对端，透明有效区忽略；闭眼＝rev3/76 Vision 桥单人双眼轮廓的等像素旋转不变眼裂几何，多脸／未检出／不可判只停闭眼项。
- **D3 源票三分支**：会话／组图有预期绑定按同字节核对、无档占位可首验后建基准、项目未核验占位不建基准；同路径换内容不降级采纳。
- **桌面与 UI**：`production/culling.rs` 九个命令；`culling_controller.js`（纯状态，4 node 测试）与 `culling_view.js`（薄 DOM 投影）；建议徽标为可访问 button + `aria-label`，点按不冒泡成打开照片；网格重建只重投影，不改焦点／星标／勾选／筛选。
- **平台桥**：`culling_eye_bridge.m`（弱链接 Vision，`lc_vision_eye_observe`），锁定 revision 3 + 76 点 constellation，不随包新增模型、不落盘人脸数据。

## 验证

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C28-01 闭眼类 | pass（正式入口，本机） | `artifacts/c28-verification/t09-quality-table.md`、`tests/c28_quality_table.rs` 1/1；闭眼命中、睁眼完成不命中 |
| C28-01 模糊／过曝／相似 | **untested（用户决定不补证）** | T01 无三类预标正例／对照，按止损门不签，见[缺口](../../../artifacts/c28-verification/t09-quality-table.md) |
| C28-02 | pass（定向） | `tests/c28_culling_flow.rs`、`culling/state.rs` 单测、`culling_controller.test.js` 4/4 |
| C28-03 | pass（10/10） | 同一 Release bin `417957e2…`（git `2b42c49`），`artifacts/c28-verification/gui/run/gui.json` + `gui/screenshot/grid_badges_zoom.png` |
| T03 供应者探针 | pass | `c28_eye_real_probe.rs` 1/1，眼裂比闭眼 0.196/0.159 vs 睁眼 0.442/0.341 |
| 全量门禁 | pass | `./scripts/check.sh` all gates ok，212 node tests；`c13_local_lut` 一次偶发失败单独重跑 16/16 通过 |

## 已修真缺陷（真 GUI 主串抓出，均在同构建复跑）

1. `culling_start` 同步阻塞约 10s，违背 D1 立即回票 → 拆 `culling_accept` + 后台 `culling_execute`。
2. Tauri v2 struct 命令前端需 `{req:{...}}` 包封，此前扁平参数导致点按钮不启动。
3. `cullingFetchVisible` 以 `visible/view` 为入口门而二者由 `beginView` 设置，形成自锁 → 落定后主动登记视图。
4. `prod_culling_authorize` 回执缺 `resultRevision`，前端判 stale 不渲染 → 回执补带 run/view/version。
5. `<details>/<summary>` 在本机 WKWebView 的 AX 树不暴露文本 → 改真 button + `aria-label`。
6. 徽标挂进 `.thumb-box`（`overflow:hidden`）被裁成角标 → 改挂 `.photo-card` 并补 CSS。

## 边界与未测（如实保留）

- `C28-01` 全类质量未通过：闭眼类有正式入口真证据，但模糊／过曝／相似缺预标正例与易混淆对照；用户 2026-12-13 决定不补证，按 `untested` 归档，不代签首版质量。
- `C28-03` 的 960×640 只核到窗口 frame；内容视口因本机无 DOM 几何桥标为未测。断网用环境隔离验证（未自行联网），不等于断网能力认证。
- 合照闭眼首版不支持；多人／无人／眼部不可判只影响闭眼项。C32 独占等待窗口与阶段屏障由定向测试承担，未在真机单独取峰值证据，不代签 C23 整机性能。
- 不写照片本体、人脸数据或私人路径进证据；质量表只用 ANON ID 与稳定码。

## 证据索引与复跑

- 判据索引：`implementation/README.md`；原始证据 `artifacts/c28-verification/`（不入库）。
- 构建身份：`artifacts/c28-verification/build-identity.json`（sha `417957e2…`，git `2b42c49`）。
- 真 GUI 脚本：`artifacts/c28-verification/gui/c28_gui.py`，`python3 artifacts/c28-verification/gui/c28_gui.py`（该脚本从 build-identity 读 SHA）。
- 定向：`cargo test -p lumicraft-service --test c28_culling_flow`；真样片测试需环境变量指定本机授权样片并 `-- --ignored`。
- 未 push；按工作流由用户手动同步。
