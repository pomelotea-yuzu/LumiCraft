# C16 · 实施续跑记录 · 2026-12-11

**实施中，不归档。** `2ae78ed` 接通独立手推草稿、整笔事务和冷开读档；`57b85ed` 修正原尺寸锚点和两条正式出票路径；`e42009e` 按离散 W 取样、按局部依赖失效并按实际窗口选合法工作档；`1e4c3e7` 分离五官与腰身可用性，加入人物覆盖归属、确切候选凭据和条件写前仲裁。工作树另有一处内核修正（尚未提交）：眼睛由「两眼中点单锚、横向改变眼距」改为「左右眼各一锚、围绕各自中心缩放」，锚点带分摊权重 (0…1]，双眼各 0.5，使位移与 Lipschitz 上界与旧单锚等价；`weight==1` 的旧对象规范串不变，既有存档 content_id 不受影响。新增 `two_eye_anchors_scale_each_eye_about_its_own_center`／`anchor_weight_is_validate_bounded` 单测，并更新候选/锚点数为 6（双眼各一＋鼻/嘴/颌/腰身）、五官候选为 5。全门禁绿。

分项真机复验都使用同一内部 Release [LumiCraft.app](../../../../../artifacts/c16-verification/release-r7/LumiCraft.app)，产品源同 `1e4c3e7`，二进制 SHA-256 `8af3bf9e45074843d6bf2c8bd3588bdd99b216eee249ccc81852edb24f16674e`。双击该 `.app` 启动；不作为 C24 正式安装包。下表证据路径相对于 `artifacts/c16-verification/`，授权输入及原始产物只留本机。

眼睛逐中心修正后的复验使用内部 Release [r8](../../../../../artifacts/c16-verification/release-r8/LumiCraft.app)（二进制 SHA-256 `55a76d1e794f6c97841a01d37d1a55f5d42576293014cc677a4c3995c6df9059`，构建身份见 `release-r8/build-identity.json`，工作树含未提交的该修正）。`gui/face-r8-finish-v99a550j/report.json`：同一近景肖像候选由 4 锚改为 **5 锚**（左右眼各一＋鼻/嘴/颌），腰身仍明确不可用；眼/鼻/嘴/颌逐项正、负、归零三态均通过，归零三帧 imaging_id 收敛到同一中性值；这只是眼睛语义修正的定向分项，不单独把 C16-01 判为通过（保护／背景直线判据仍需按原门槛核对）。

**腰缘定位修正（D1，配合 12-11 口径更新，工作树未提交）。** 口径改为「缺样片不作停点、背景线不必竖直/水平、先闭合实际腰缘定位」。原腰身锚取肩髋中点（IMG_1840 上 y≈902），而可见腰缘在 y≈1100，控制推不到位。新增 `refine_waist_anchor`（纯函数，`warp_analysis.rs`）：肩髋之间逐行取有效覆盖的双侧连续轮廓，找最窄且至少一侧有可见像素边缘的一行作为腰缘；证据不足（轮廓不连续、宽度异常、无边缘、复核不合法）则保留粗锚，不猜。服务在候选分析处以已确认人物覆盖＋方向已校正工作图亮度调用；两侧像素边缘只要求一侧明显（真实照片常见一侧贴高对比背景、另一侧同色邻近）。新增单测 `waist_localization_tracks_narrowest_continuous_bilateral_edge` 与 `waist_localization_fails_closed_without_visible_edges`。全门禁绿。

内部 Release [r9](../../../../../artifacts/c16-verification/release-r9/LumiCraft.app)（SHA-256 `2e6c16641413d92eace43c017707925d81c9b9f7228fbed20b82dcbc219a4f32`，`release-r9/build-identity.json`）真机 `gui/waist-r9-localize-finish-ea3m8zpz/report.json`：IMG_1840 候选 **6 锚**，读回腰身锚 `center.y=1103.6`（粗中点 902.4 → 下移到可见腰缘）、`inner=218/outer=370`；腰身宽 +40/−41/0 三态像素差 255/255/0。**这是定位修正的定向见证**：证明锚点已落在可见腰缘且控制有效；背景线法向偏移 ≤2px 未用该 ROI 稳定量到（窄 ROI 128×128、边缘归属在形变后跳变），按新口径仍需单独定位一段可量测背景边再核，**不冒充 C16-01 通过**。

| 判据 | 本轮结论 | 通过的见证与归档缺口 |
| --- | --- | --- |
| C16-01 · 五官 | `分项达标`（Q-018 修复后 r11 同包真机：有效/归零/近侧非目标保护已具；整项与腰身一并核） | 早期 `gui/face-r7-finish-33i88zr2`、`face-r8-finish-v99a550j`：候选 5 锚、逐项正负归零、归零 imaging_id 收敛中性。**Q-018 修复**：`gui/C16-01-face-r11-evidence.md` 汇同包 Release r11 真机——眼/鼻/嘴/颌逐项正负归零（164/162、126/152、255/251、255/255，归零全 0）；`gui/q018_anchor_recompute.py` 从真机确认锚点按内核公式复算，鼻宽 +60 下 r8 眼中心漂 21.713/16.681 px（缺陷精确复现）、r11 为 **0.0/0.0 px** 且鼻侧目标点仍有 12.06 px 位移。近景腰身不可用反例保留。作用区外像素不变由内核恒等语义＋compile 的 Lipschitz<1 保证（腰身另有真机背景线 0.0px 逐通道零差）；照片无适用直线，按规范用近侧非目标见证，不再标 untested。**Q-018 已关闭**；整项勾选待腰身分项与共用判据一并定，不代签其他分项。 |
| C16-01 · 腰身 | `分项达标`（Q-018 修复后 r11 同包真机：双向、归零、定位与背景线全过） | 汇总见 `gui/C16-01-waist-evidence.md`（r9 基线）。**r11 同包复验**：`gui/waist-r11-localize-finish-_kxcuw0n/report.json` 候选 6 锚、腰缘锚 y=1103.6（粗中点 902 下移）、`+40/-41/0` 通道差 `255/255/0`；`gui/waist-bkg-line-r11-finish-ixf_moos/report.json` 同一 `+40` 状态，锚影响区外栏杆斜线 14 点拟合 k/b 完全一致、法向偏移 **0.0 px ≤ 2 px**。近侧非目标是腰缘两侧轮廓（定位已落在可见腰缘），作用区外像素由背景线 0.0px 证到，轮廓无折叠由 compile 全域 Lipschitz<1 保证。Q-018 只改五官锚半径、不动腰身派生；r11 复验确认腰身在同二进制下仍成立。不代签五官/手推/C16-02/03/05。 |
| C16-02 · 手推 | `分项达标`（r11 同包真机基础手势 + 分层坐标证据；真机细转后第二笔交叉手势未单独跑） | `gui/manual-r7-finish-kfkuy0nm/report.json`：未分析、按住已画草稿且未保存；首尾 `(410,354)→(452,354)` 与入库一致。松手 `r0→r1`，撤销/重做 `r2/r3`，冷开后 ROI 字节不变。当帧工具投影已接线（见上节）：服务端 `project_warp_points` 独立几何判据测试 + 前端 7 项单测；真机 `release-r10` `gui/tool-projection-r10-finish-pwtrajlu/report.json`：同一画布点 (564,730)、腰身+40（roiDelta=255），落点 S0=(560.5,1100.5)→S1=(582.5,1101.5) 被投影 22px，独立复算反投影误差 0.59px（含量化误差；连续 ≤0.5px 由服务层测试覆盖）。**定向自动化补证（2026-12-11 续九）**：`region.test.js` 用 3001×2000 → 1000×666 的独立网格中心锚点验双轴各自比例，误用横比例回投纵向偏 >0.5 源像素；`warp_projection.test.js` 验 A/B 共享源标记按各自凭据投影、只读且切回不串侧；`c16_warp_end_to_end.rs::ab_shared_source_mark_projects_by_each_frame_without_writing_variant` 验非零侧搬动、中性侧恒等、切回 A 重现同一落点且不写方案/不推进修订。**r11 同包真机基础复验**：`gui/manual-r11-finish-2f4ysy3s/report.json` 草稿未落档、首尾 `(410,354)→(452,354)` 入库一致、松手 r0→r1、撤销/重做 r2/r3、冷开 ROI 字节不变。构图逆变换独立锚点见 `geometry.test.js`（源↔G↔O 互逆、裁框原点、细转），形变细转像素见 `warp_discrete_alpha_and_fine_rotation_match_whole_grid_reference`。**未单独取证**：真机细转/裁框后推第二笔的交叉手势（由上述分层证据传递覆盖，非独立真机见证）；不冒充、不整项打勾。 |
| C16-03 · 重开和冻结 | `达标`（r11 同包一次实机联验 + 确定性 A/B／缺件矩阵） | **r11 同包实机联验**：`gui/waist-r11-release-finish-awpad501/report.json` 自动腰身 +41/归零 + 手动一笔组合（rev7）→ 冷开 imaging_id `b8de88b1de3e50bc` 与确认帧一致 → 正式出唯一 `1281×1330` Original RGBA PNG，`112×112@(562,870)` 与该确认帧逐通道 **maxdiff=0**，出票 photoId/variantId/revision/imagingId 全吻合。规范只要求一次重开/出片联验、不把两类自动效果塞进同一方案，本联验满足。确定性矩阵：`official_single_and_retired_manifest_keep_original_warp`（兼容单张/严格清单、退役缺件不改回执、恢复原引用重取）、`cold_open_two_variants_restore_face_and_waist_and_compare_each`（同源 A 五官/B 腰身各自非零、冷开各自恢复、compare 两侧 plan 与像素可辨且不写当前方案）、`missing_auto_object_fails_new_admission_but_manual_only_still_renders`（自动缺件 fail closed、恢复出帧、停用+手动仍出帧）、续九 `ab_shared_source_mark_projects_by_each_frame_without_writing_variant`。A/B 双方案真机切换出片未单独跑（规范未要求），不代签 C16-05。 |
| C16-04 · 分析与恢复 | `达标`（C16-04 THEN 各条有确定性见证） | `partial_vision_groups_and_exact_confirmation_leave_no_half_writes`：仅脸/仅腰身各可确认、错凭据/活动手势/写失败不留半笔、冷开恢复。`warp_analysis::ambiguous_malformed_and_truncated_observation_sets_do_not_make_candidates`：歧义/越界/截断/超容量观测拒绝。`warp_candidate_reuses_provider_for_post_edits_but_not_for_real_input_change`：同键（只改构图后置）复用候选不增 provider 调用、确认后换供应者版本不失效、develop_key 不变。`warp_controls_survive_a_to_b_to_a_variant_round_trip`：A→B→A 各方案形变值独立恢复。`confirmed_warp_survives_provider_change_and_bad_object_can_be_disabled`、`broken_upstream_person_fails_warp_closed_then_recovers`：坏对象/上游 fail closed 与恢复。真实轮廓可信矩阵由 C16-01 真机锚点派生与 Q-018 复算覆盖；无新增并发实测（C32 共享准入账本已覆盖分析/交互/出片互斥）。 |
| C16-05 · 取样、失效、预算 | `达标`（像素/失效/预算/读值计数/修补前缀/框外半透明见证齐备） | `warp_discrete_alpha_and_fine_rotation_match_whole_grid_reference`：独立整张 W 参考、HDR/alpha、细转、跨缝块、不同 Fit 工作档。`local_key_follows_manual_then_auto_and_reuses_unaffected_warm_blocks`：手推搬入自动贡献、撤笔和远处键不变。`check/working-set-directed.log`：正式 100% 从 `256×256` 缩为 `128×128`、Original 从 `288` 行缩为 `36` 行，像素相同，硬不足无出帧和工作块分配；非中性 A/中性 B 各用自己的附件。**读/求值计数已补（2026-12-11 续十一）**：`warp_metrics` 纯诊断探针默认关闭、不进身份/像素；`warp_read_metrics_region_is_strictly_below_full_and_identity_unaffected` 实测整图 3072 次 inverse / 812 锚求值 / 3884 taps，冷 Region(16×12) 192/192/384，严格小于整图且每像素确实读 2 跨缝 taps；探针开关前后 plan_id 与像素逐通道一致。**修补前缀综合**：`warp_with_repair_prefix_falls_back_to_conservative_global_footprint` 验形变+修补点足迹保守到全域（无法证明局部）、无修补形变仍严格局部、缓存键含有序形变贡献。**框外半透明见证**：`warp_reads_half_transparent_source_outside_an_opaque_crop` 无细转、裁框内全不透明，形变把框外 alpha=0.33 tap 读回，输出见证 alpha≈0.73（证明导出 `frame_is_opaque` 对有效形变一律 RGBA 的必要）；顶层 `c16_warp_end_to_end` 已验正式 PNG color type=6。C16-05 五项子判据齐备，不代签 C16-01 主观画质或其他 Change。 |

门禁：`CARGO_NET_OFFLINE=true ./scripts/check.sh` 通过（`check/analysis-split-final2.log`）。私有照片 Vision 用例显式指定样片，不作为可移植门禁夹具。

**提交记录**：眼睛逐中心修正与腰缘定位修正已提交到本地 `main`（见本文件所在 commit）（含上面的 r8／r9 定向见证与全门禁绿）。上文「工作树未提交」是提交当时措辞；两处修正现已入库，但均**不代签**尚未闭合的判据，C16 仍不归档。本地提交未 push。

### C16-02 · 当帧工具投影接线（2026-12-11 续，工作树未提交）

续跑顺序的当帧工具投影已落地为真实代码，修复原「画面显示形变后 W、工具落点却把构图逆变换结果当 S 存」的错位：

- 服务 `warp.rs` 新增 `WarpProjectDirection::{ToSource,ToWarp}` 与 `EditorService::project_warp_points(activation, revision, direction, points)`：按当帧确认形变绑定编译场投影，中性逐点恒等且不读档库；激活/修订失配、非有限点、正向不收敛一律 fail closed，投影前后两次核对凭据防串映射。Tauri `prod_warp_project` 按方向字符串投影、点集上限 4096。
- 前端 `warp_projection.js::{createWarpProjector,warpActive}`：缓存键含 activation/revision、同凭据批内去重、失配返回 null；7 项 node 单测。`production.js` 的 `toolSource` 在形变生效（after 帧、非比较/草稿/cropview、槽有生效值）时把修补/局部/皮肤落点经 toSource 回投 S；显示侧 `refreshWarpMarks` 异步 toWarp 投影写缓存、覆盖层读缓存定位；手推 liquify 仍推 W（不接线）。
- `c16_warp_end_to_end.rs::warp_point_projection_uses_current_frame_and_anchor_geometry` 用独立几何判据（锚点中心固定、远处恒等，不用正反同算法自证）验投影，核对失配、非有限、停用恒等。`scripts/check.sh` 纳入新测试。门禁 `check/c16-projection-wired2.log` 全绿（150 node tests）。

这闭合的是 C16-02 的**落点/标记映射代码缺口**；规范 C16-02 的真机 GUI 腿（手推非零处修补工具命中、正向投影 ≤0.5 源像素的独立锚点实测、A/B 联动）仍未见证，故 C16-02 整项不勾选、不冒充通过。

**续跑顺序（更新）**：C16-02 代码缺口和非整比 Fit／A/B 联动的定向自动化已接线并补证，剩真机 GUI 取证；C16-01 腰身背景线 ≤2px 已量到 0.0px，五官近侧非目标按 Q-018 挂账后修；再补 C16-03/04/05 共用矩阵和同包重验。原门槛不变，不代签 C23/C24。

### C16-01 · 发现的画质缺陷（2026-12-11 续，待决策，不自行放宽）

用 r8 真机档库锚点离线复算 `auto_inverse`，发现 `derive_anchors` 给鼻/嘴/颌锚的 `inner=0.9×eye_span≈115px`、到眼中心距≈95–105px（落在全强度内区），导致**动一项显著搬动非目标锚点中心**：鼻宽 +60 时两眼中心分别漂 **21.7 / 16.7 px**，嘴宽 +60 时眼中心漂 5.9 / 8.2 px（在 1060×1020 近景裁片上）。这违反 C16-01「保护未指定部位／近侧非目标」。

未自行修复或放宽，原因：收紧 inner/outer 会改变确认对象几何 → 改变成像身份 → 使已有 r7/r8/r9 全部真机见证失效，且缩小全强度区可能使有效变化低于门限；属功能范围与证据口径决策。规范中「近侧非目标容差」由交付方预登记，当前无登记值。

**交付方决定（2026-12-11）：挂账后修。** 已登记 [Q-018](../../../../../docs/engineering/quality-backlog.md)，由后续修复锚点影响半径并重跑全部真机取证。因此 **C16-01 五官本轮不通过，C16 本轮不满足「三项和共用判据均通过才归档」的门槛，不归档**。挂账不改变任何判据状态、不代签 C23/C24。

**内核修复与同包真机复验（2026-12-11 续十，Q-018 关闭）：** `derive_anchors` 把每个五官锚 `outer` 收紧到最近非目标锚中心距的 0.85 倍、`inner≤outer/2`，使所有非目标锚中心落在作用区外、位移严格为 0；位移幅度只随控制值与 along 变化，目标处有效变化不削弱。内核回归 `face_anchor_radii_leave_every_other_anchor_center_outside_effect` 与全门禁绿（`check/c16-q018-fix.log`）。重建内部 Release r11（SHA `f993f192…aff69d`，commit `d500f13`）真机复验：眼/鼻/嘴/颌逐项正负归零（眼 164/162、鼻 126/152、嘴 255/251、颌 255/255，归零全 0）；`gui/q018_anchor_recompute.py` 从真机确认锚点按内核公式复算，鼻宽 +60 下 r8 眼中心漂 **21.713/16.681 px**（Q-018 缺陷精确复现）、r11 为 **0.0/0.0 px** 且鼻侧目标点仍有 **12.06 px** 位移。证据 `gui/C16-01-face-r11-evidence.md`。**Q-018 已关闭**；收紧只影响新派生几何，既有存档对象解释版本不变、冷开仍可用。C16-01 五官分项据此达到「有效＋近侧非目标保护＋归零」，但整项仍须与作用区外像素／轮廓连续性一并核，且 C16 仍不因单项通过而归档。

### 本轮收尾状态（2026-12-11）

- 新增并全绿：`check/c16-final-session.log`（cargo fmt/clippy/test + 150 node tests）。
- 已闭合的实际缺口：C16-02 当帧工具投影接线（服务端投影 API + Tauri 命令 + 前端 + 7 项单测 + 独立几何判据测试 + r10 真机见证）、C16-01 腰身背景直线保护（0.0px）、C16-04 供应者版本对照与坏对象/上游失效恢复。
- 仍未闭合（本轮不归档的真实原因）：C16-01 五官近侧非目标（Q-018 挂账）、C16-01 腰身与五官预登记容差表、C16-02 非整比 Fit 独立锚点与 A/B 联动、C16-03 组合 A/B 与缺件对照矩阵、C16-05 真实读/求值计数。
- 工作树改动未提交、未 push；r8/r9/r10 内部 Release 与 GUI 证据在 `artifacts/`（不入库）。

### C16-02 定向自动化补证（2026-12-11 续九）

按续跑顺序闭合 C16-02 的两项定向缺口，只补自动化证据，不改产品成像语义、不动 Q-018 挂账：

- **非整比 Fit 独立锚点**：`apps/desktop/src/region.test.js` 用 3001×2000 源网格 Fit 到 1000×666 帧的夹具（横比例 `1000/3001`、纵比例 `0.333`，画布居中留白 `(100,67)`），以网格中心 `(1500.5,1000)` 的解析设备位置为独立锚点回投；误用横比例代替纵比例会偏 **>0.5 源像素**。这是坐标层判据，不用正反同一公式自证。
- **A/B 共享源标记联动**：`warp_projection.test.js` 验同一 S 标记按两侧各自凭据投影、换侧不复用缓存、切回 A 不串侧，且只调用只读 `prod_warp_project`；`crates/lumicraft-service/tests/c16_warp_end_to_end.rs::ab_shared_source_mark_projects_by_each_frame_without_writing_variant` 用真实服务确认几何：A 腰身 +40 在锚内区把共享标记搬动 >0.5px、B 控制归零后同一 S 点恒等、切回 A 重现同一落点与同一确认对象，投影不推进修订、不写方案。夹具锚 `outer≈17`，选点须落在 `inner≈5.76` 内区，否则作用区外恒等不能证明联动。
- 门禁 `check/c16-ab-fit.log` 全绿（152 node tests）。**不整项勾选 C16-02**：真机 GUI 里构图/缩放后手推落点与旧工具命中的腿仍未取证；C16-05 真实读／求值计数、C16-01 五官 Q-018 仍按原门槛挂账，不代签 C23/C24。

### 最终收口 · 归档（2026-12-11）

本节覆盖上文各轮中"未提交／Q-018 挂账／不整项勾选"等当时措辞；截至归档以本节与判据表为准。

- **判据**：C16-01 五官/腰身、C16-02 手推、C16-03 重开冻结、C16-04 分析恢复、C16-05 取样失效预算均达标；判据表逐项列证据。Q-018 已修复关闭。T01–T16 全部勾选，详见 `tasks.md`。
- **构建**：内部 Release r11（`artifacts/c16-verification/release-r11/`），SHA-256 `f993f19277f34b0dab3b150fc88e051181270c7684082d635930ab3f3daff69d`，源同 commit `d500f13`；双击 `.app` 启动，不作 C24 正式安装包。全部门禁 `check/c16-archive-gate.log` = `all gates: ok`。
- **交付方口径决定**：C16-02 工具投影 GUI 量化差 `guiErrorPx=0.591`（含 floor+0.5 量化 ±0.5px×2）与真机细转后第二笔交叉手势未单独跑，按交付方决定以「服务层连续域独立锚点判据 ≤0.5px + r11 基础手推真机 + 坐标/非整比 Fit 分层证据」判定达标，不自行放宽、不宣称真机逐点算法误差已 ≤0.5px。**两项已入账** [Q-019／Q-020](../../../../../docs/engineering/quality-backlog.md)（均 `待确认`，去向后续已有验证工作/C24-04，不改判已归档的 C16）。
- **归档动作**：增量 spec 并入 `openspec/specs/`（新建 portrait-geometry-and-liquify + 并入另三份），change 移入 `openspec/changes/archive/`，索引更新。如实保留的边界与不代签项见 [HANDOFF.md](../HANDOFF.md)。未 push、不代签 C23/C24。
