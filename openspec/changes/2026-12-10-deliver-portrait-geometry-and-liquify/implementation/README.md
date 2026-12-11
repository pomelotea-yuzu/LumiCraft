# C16 · 实施续跑记录 · 2026-12-11

**实施中，不归档。** `2ae78ed` 接通独立手推草稿、整笔事务和冷开读档；`57b85ed` 修正原尺寸锚点和两条正式出票路径；`e42009e` 按离散 W 取样、按局部依赖失效并按实际窗口选合法工作档；`1e4c3e7` 分离五官与腰身可用性，加入人物覆盖归属、确切候选凭据和条件写前仲裁。工作树另有一处内核修正（尚未提交）：眼睛由「两眼中点单锚、横向改变眼距」改为「左右眼各一锚、围绕各自中心缩放」，锚点带分摊权重 (0…1]，双眼各 0.5，使位移与 Lipschitz 上界与旧单锚等价；`weight==1` 的旧对象规范串不变，既有存档 content_id 不受影响。新增 `two_eye_anchors_scale_each_eye_about_its_own_center`／`anchor_weight_is_validate_bounded` 单测，并更新候选/锚点数为 6（双眼各一＋鼻/嘴/颌/腰身）、五官候选为 5。全门禁绿。

分项真机复验都使用同一内部 Release [LumiCraft.app](../../../../artifacts/c16-verification/release-r7/LumiCraft.app)，产品源同 `1e4c3e7`，二进制 SHA-256 `8af3bf9e45074843d6bf2c8bd3588bdd99b216eee249ccc81852edb24f16674e`。双击该 `.app` 启动；不作为 C24 正式安装包。下表证据路径相对于 `artifacts/c16-verification/`，授权输入及原始产物只留本机。

眼睛逐中心修正后的复验使用内部 Release [r8](../../../../artifacts/c16-verification/release-r8/LumiCraft.app)（二进制 SHA-256 `55a76d1e794f6c97841a01d37d1a55f5d42576293014cc677a4c3995c6df9059`，构建身份见 `release-r8/build-identity.json`，工作树含未提交的该修正）。`gui/face-r8-finish-v99a550j/report.json`：同一近景肖像候选由 4 锚改为 **5 锚**（左右眼各一＋鼻/嘴/颌），腰身仍明确不可用；眼/鼻/嘴/颌逐项正、负、归零三态均通过，归零三帧 imaging_id 收敛到同一中性值；这只是眼睛语义修正的定向分项，不单独把 C16-01 判为通过（保护／背景直线判据仍需按原门槛核对）。

**腰缘定位修正（D1，配合 12-11 口径更新，工作树未提交）。** 口径改为「缺样片不作停点、背景线不必竖直/水平、先闭合实际腰缘定位」。原腰身锚取肩髋中点（IMG_1840 上 y≈902），而可见腰缘在 y≈1100，控制推不到位。新增 `refine_waist_anchor`（纯函数，`warp_analysis.rs`）：肩髋之间逐行取有效覆盖的双侧连续轮廓，找最窄且至少一侧有可见像素边缘的一行作为腰缘；证据不足（轮廓不连续、宽度异常、无边缘、复核不合法）则保留粗锚，不猜。服务在候选分析处以已确认人物覆盖＋方向已校正工作图亮度调用；两侧像素边缘只要求一侧明显（真实照片常见一侧贴高对比背景、另一侧同色邻近）。新增单测 `waist_localization_tracks_narrowest_continuous_bilateral_edge` 与 `waist_localization_fails_closed_without_visible_edges`。全门禁绿。

内部 Release [r9](../../../../artifacts/c16-verification/release-r9/LumiCraft.app)（SHA-256 `2e6c16641413d92eace43c017707925d81c9b9f7228fbed20b82dcbc219a4f32`，`release-r9/build-identity.json`）真机 `gui/waist-r9-localize-finish-ea3m8zpz/report.json`：IMG_1840 候选 **6 锚**，读回腰身锚 `center.y=1103.6`（粗中点 902.4 → 下移到可见腰缘）、`inner=218/outer=370`；腰身宽 +40/−41/0 三态像素差 255/255/0。**这是定位修正的定向见证**：证明锚点已落在可见腰缘且控制有效；背景线法向偏移 ≤2px 未用该 ROI 稳定量到（窄 ROI 128×128、边缘归属在形变后跳变），按新口径仍需单独定位一段可量测背景边再核，**不冒充 C16-01 通过**。

| 判据 | 本轮结论 | 通过的见证与归档缺口 |
| --- | --- | --- |
| C16-01 · 五官 | `untested`（控件和近景反例已验） | `gui/face-r7-finish-33i88zr2/report.json`：近景独立分析只给四个锚，腰身不可用且有原因；确认前无像素变化。眼/鼻/嘴/下颌分别正负各一次、逐次归零，四次归零 RGBA8 零差；非零通道差不等于目标与非目标位移判据。目前眼睛仍绕两眼中点横向形变，须改成各自中心的缩放并量测非目标保护后再过画质门。 |
| C16-01 · 腰身 | `blocked`（双向与归零已验） | `gui/waist-r7-finish-r2ikusvc/report.json`：原尺寸 `+40/-41/0` 的 100% ROI 均实际绘出，最大通道差 `253/253/0`。原生肩髋观测见 `probe/native-waist-1840.log`。当前腰点来自肩髋中段，尚须闭合双侧真实腰缘与邻近背景线证据；另一授权照 `gui/body-only-r7-finish-9_mybv77/report.json` 实证仅腰身可调，四个脸部控件不可用；`probe/body-only-r7-diagnostic.json` 中所测左裙缘在正负值均未移到下一像素，附近墙线同样零移，故不能以远离有效作用的零移替代同一有效非零状态的背景保护验收。 |
| C16-02 · 手推 | `untested`（基础手势已验） | `gui/manual-r7-finish-kfkuy0nm/report.json`：未分析、按住已画草稿且未保存；首尾 `(410,354)→(452,354)` 与入库一致。松手 `r0→r1`，撤销/重做 `r2/r3`，冷开后 ROI 字节不变。旧工具尚未接当帧 `W→S` 命中/`S→W` 标记，构图与 A/B 共享源点联动不能代签。 |
| C16-03 · 重开和冻结 | `untested`（同修订实机联验已过） | 与腰身真机证据同卷：腰身与手推均非零，冷开使用原对象，实改控制后回到原成像，`r9` 正式出唯一 `1281×1920` Original RGBA PNG；`112×112@(562,870)` 与该已绘制确认帧逐通道吻合，出票身份吻合。`official_single_and_retired_manifest_keep_original_warp` 证实兼容单张/严格清单、退役缺件不改回执、恢复原引用重取；仍需组合 A/B 切换和缺件对照矩阵。 |
| C16-04 · 分析与恢复 | `untested`（分项和条件写已覆盖） | `partial_vision_groups_and_exact_confirmation_leave_no_half_writes`：仅脸/仅腰身各可确认，错凭据、活动手势和写失败不留半笔，冷开恢复原可用项。已拒绝坏值、重复与超容量输入；仍需独立的并发/坏对象及真实轮廓可信矩阵。 |
| C16-05 · 取样、失效、预算 | `untested`（主要路径已修并定向验） | `warp_discrete_alpha_and_fine_rotation_match_whole_grid_reference`：独立整张 W 参考、HDR/alpha、细转、跨缝块、不同 Fit 工作档。`local_key_follows_manual_then_auto_and_reuses_unaffected_warm_blocks`：手推搬入自动贡献、撤笔和远处键不变。`check/working-set-directed.log`：正式 100% 从 `256×256` 缩为 `128×128`、Original 从 `288` 行缩为 `36` 行，像素相同，硬不足无出帧和工作块分配；非中性 A/中性 B 各用自己的附件。未完成规范所要求同夹具的真实读/求值计数（目前是计算窗口与租约证据）、修补/局部前缀综合和框外半透明入 PNG 见证，不将成像场景整项打勾。 |

门禁：`CARGO_NET_OFFLINE=true ./scripts/check.sh` 通过（`check/analysis-split-final2.log`）。私有照片 Vision 用例显式指定样片，不作为可移植门禁夹具。

**提交记录**：眼睛逐中心修正与腰缘定位修正已提交到本地 `main`（见本文件所在 commit）（含上面的 r8／r9 定向见证与全门禁绿）。上文「工作树未提交」是提交当时措辞；两处修正现已入库，但均**不代签**尚未闭合的判据，C16 仍不归档。本地提交未 push。

**续跑顺序**：先闭合 C16-01 的背景线 ≤2px 稳定量测、腰部双侧轮廓/固定保护，与 C16-02 的当帧工具投影；再补共用矩阵和同包重验。原门槛不变，不代签 C23/C24。
