# C16 · 人像几何与液化 · 交接（2026-12-11 · 归档）

状态：**已归档**，T01–T16 全部完成。本地提交序列截至 `6b38db7`，均未 push。全量门禁 `artifacts/c16-verification/check/c16-archive-gate.log` = `all gates: ok`（152 项 node 测试）。增量已并入 [portrait-geometry-and-liquify](../../../specs/portrait-geometry-and-liquify/spec.md)（新建 capability）、[macos-image-pipeline](../../../specs/macos-image-pipeline/spec.md)、[export-workflow](../../../specs/export-workflow/spec.md)、[analysis-results](../../../specs/analysis-results/spec.md)。

## 交付摘要

- **五官自动几何**：左右眼各一锚（各 0.5 权重、围绕自身中心缩放）、鼻/嘴/颌各一锚，五个控制独立正负/归零/撤销；Q-018 修复后每个五官锚 `outer` 收紧到最近非目标锚中心距的 0.85 倍，眼中心落在作用区外、位移严格为 0，鼻侧目标点仍有可辨变化。
- **腰身自动几何**：从有效覆盖与实际像素边缘交叉核对可见腰缘，锚 y 由肩髋粗中点 902 下移到 1103.6；双向 +40/−41/0 与背景直线 ≤2px 均过。
- **手动液化**：不依赖分析、可调半径/强度、定距重采样紧支撑衰减，一笔一修订、整笔撤销/重做、自动与手动分别复位；手推锚在构图前 W 网格，草稿不入票。
- **坐标与联动**：当帧形变投影 `WarpProjectDirection::{ToSource,ToWarp}`、`prod_warp_project`、前端投影器按当帧凭据缓存去重；非整比 Fit 双轴比例、A/B 共享源标记联动均有独立判据。
- **重开与出片**：自动对象与笔迹随确切方案保存，冷开不重推理；正式单张与批项冻结原确认与原 `plan_id`，有形变时 Original PNG 保守写 RGBA。

## 判据逐项结论（详见 implementation/README.md 判据表）

| 判据 | 结论 | 核心证据 |
|---|---|---|
| C16-01 五官 | 达标 | r11 同包真机逐项正负归零（眼 164/162、鼻 126/152、嘴 255/251、颌 255/255，归零全 0）；Q-018 眼中心位移 r8 21.713/16.681 → r11 0.0/0.0，鼻侧目标点仍 12.06px |
| C16-01 腰身 | 达标 | r11 锚 y=1103.6、`+40/−41/0`→255/255/0、背景线 14 点拟合 k/b 一致、法向偏移 0.0px |
| C16-02 手推 | 达标（分层证据） | r11 真机基础手势（草稿/入库/撤销重做/冷开）；工具投影 r10 真机 + 服务层独立锚点判据；非整比 Fit、A/B 联动定向自动化 |
| C16-03 重开冻结 | 达标 | r11 同包一次实机联验：自动+手推组合冷开 imaging_id 一致、原尺寸 RGBA PNG 112×112 ROI maxdiff=0、出票身份吻合 |
| C16-04 分析恢复 | 达标 | 仅脸/仅腰身、歧义/截断拒绝、同键复用不增供应者调用、A→B→A、坏对象/上游 fail closed、供应者版本对照、显影键不变 |
| C16-05 取样失效预算 | 达标 | 整图/分块逐通道一致、暖态失效、实际换小档与硬超限拒绝；读值计数整图 3072 inverse/3884 taps vs 冷 Region 192/384；形变+修补足迹保守全域、框外半透明回投见证 |

## 证据索引（本机 `artifacts/`，不入库）

- 构建身份：`artifacts/c16-verification/release-r11/build-identity.json`、`release-r11-build.log`；内部 Release [LumiCraft.app](../../../../artifacts/c16-verification/release-r11/LumiCraft.app)，二进制 SHA-256 `f993f19277f34b0dab3b150fc88e051181270c7684082d635930ab3f3daff69d`，源同 commit `d500f13`。双击 `.app` 启动；**不作为 C24 正式安装包**。
- 五官：`gui/face-r11-finish-cmmhy483/report.json`、`gui/mouth-r11-finish-y2qlqjxy/report.json`、`gui/jaw-r11-finish-mhilxtoe/report.json`；汇总 `gui/C16-01-face-r11-evidence.md`；Q-018 复算 `gui/q018_anchor_recompute.py`（r8 存档对照）。
- 腰身：`gui/waist-r11-localize-finish-_kxcuw0n/report.json`、`gui/waist-bkg-line-r11-finish-ixf_moos/report.json`；基线 `gui/C16-01-waist-evidence.md`。
- 手推：`gui/manual-r11-finish-2f4ysy3s/report.json`；工具投影 `gui/tool-projection-r10-finish-pwtrajlu/report.json`。
- 重开/出片：`gui/waist-r11-release-finish-awpad501/report.json`。
- 门禁：`check/c16-archive-gate.log`；诊断脚本（`gui/*.py`）非产品代码、入 artifacts、不提交。

## 归档时如实保留的边界（不是新证据，不代签）

- **C16-02 投影量化误差**（已入账 [Q-019](../../../../docs/engineering/quality-backlog.md)）：r10 真机 GUI 落点与独立连续复算差 `guiErrorPx=0.591`（含 spotCenter floor+0.5 量化 ±0.5px×2）；规范 ≤0.5px 的字面门槛由服务层独立锚点判据在连续域满足，GUI 量化差按交付方决定接受为分层证据，不宣称真机逐点 0.59px 已是算法误差。Q-019 去向为并入后续已有验证工作（如 C24-04 同包核对）用保留亚像素的取证重跑，原判据不变。
- **C16-02 真机细转/裁框后推第二笔交叉手势未单独跑**（已入账 [Q-020](../../../../docs/engineering/quality-backlog.md)）：由 r11 基础手推真机、`geometry.test.js` 源↔G↔O 互逆、`region.test.js` 非整比 Fit 独立锚点与 `warp_discrete_alpha_and_fine_rotation_match_whole_grid_reference` 分层覆盖；按交付方决定接受，保留"未单独真机交叉"事实。Q-020 为纯补验，去向 C24-04 或后续 FIX 的 GUI 专项，不新增实现任务。
- **主观画质**：五官/腰身的自然度、与真人精修的观感差距不在本 Change 的量化判据内；合成夹具与授权照片只证像素与保护语义。
- **性能与发布**：C16-05 只证形变自身的读/求值、失效与预算边界，不签 C23 真实负载帧率/吞吐；发布失败与原票 GUI 腿归 C24-03。
- **未 push**：全部本地提交未推送远端，按项目规则不 push、不打 tag。

## 不代签

C16 归档不代签 C23（真实负载门槛）、C24（首个正式安装包同包放行）或任何后续 Change；归档状态不改变各判据的原始证据强度与上文保留边界。
