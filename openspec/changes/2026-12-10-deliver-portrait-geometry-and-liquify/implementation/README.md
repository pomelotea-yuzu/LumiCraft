# C16 · 实施续跑记录 · 2026-12-11

**实施中，不归档。** `2ae78ed` 接通独立手推草稿、整笔事务和冷开读档；`57b85ed` 修正原尺寸锚点和两条正式出票路径；`e42009e` 按离散 W 取样、按局部依赖失效并按实际窗口选合法工作档；`1e4c3e7` 分离五官与腰身可用性，加入人物覆盖归属、确切候选凭据和条件写前仲裁。

分项真机复验都使用同一内部 Release [LumiCraft.app](../../../../artifacts/c16-verification/release-r7/LumiCraft.app)，产品源同 `1e4c3e7`，二进制 SHA-256 `8af3bf9e45074843d6bf2c8bd3588bdd99b216eee249ccc81852edb24f16674e`。双击该 `.app` 启动；不作为 C24 正式安装包。下表证据路径相对于 `artifacts/c16-verification/`，授权输入及原始产物只留本机。

| 判据 | 本轮结论 | 通过的见证与归档缺口 |
| --- | --- | --- |
| C16-01 · 五官 | `untested`（控件和近景反例已验） | `gui/face-r7-finish-33i88zr2/report.json`：近景独立分析只给四个锚，腰身不可用且有原因；确认前无像素变化。眼/鼻/嘴/下颌分别正负各一次、逐次归零，四次归零 RGBA8 零差；非零通道差不等于目标与非目标位移判据。目前眼睛仍绕两眼中点横向形变，须改成各自中心的缩放并量测非目标保护后再过画质门。 |
| C16-01 · 腰身 | `blocked`（双向与归零已验） | `gui/waist-r7-finish-r2ikusvc/report.json`：原尺寸 `+40/-41/0` 的 100% ROI 均实际绘出，最大通道差 `253/253/0`。原生肩髋观测见 `probe/native-waist-1840.log`。当前腰点来自肩髋中段，尚须闭合双侧真实腰缘与邻近背景线证据；另一授权照 `gui/body-only-r7-finish-9_mybv77/report.json` 实证仅腰身可调，四个脸部控件不可用；`probe/body-only-r7-diagnostic.json` 中所测左裙缘在正负值均未移到下一像素，附近墙线同样零移，故不能以远离有效作用的零移替代同一有效非零状态的背景保护验收。 |
| C16-02 · 手推 | `untested`（基础手势已验） | `gui/manual-r7-finish-kfkuy0nm/report.json`：未分析、按住已画草稿且未保存；首尾 `(410,354)→(452,354)` 与入库一致。松手 `r0→r1`，撤销/重做 `r2/r3`，冷开后 ROI 字节不变。旧工具尚未接当帧 `W→S` 命中/`S→W` 标记，构图与 A/B 共享源点联动不能代签。 |
| C16-03 · 重开和冻结 | `untested`（同修订实机联验已过） | 与腰身真机证据同卷：腰身与手推均非零，冷开使用原对象，实改控制后回到原成像，`r9` 正式出唯一 `1281×1920` Original RGBA PNG；`112×112@(562,870)` 与该已绘制确认帧逐通道吻合，出票身份吻合。`official_single_and_retired_manifest_keep_original_warp` 证实兼容单张/严格清单、退役缺件不改回执、恢复原引用重取；仍需组合 A/B 切换和缺件对照矩阵。 |
| C16-04 · 分析与恢复 | `untested`（分项和条件写已覆盖） | `partial_vision_groups_and_exact_confirmation_leave_no_half_writes`：仅脸/仅腰身各可确认，错凭据、活动手势和写失败不留半笔，冷开恢复原可用项。已拒绝坏值、重复与超容量输入；仍需独立的并发/坏对象及真实轮廓可信矩阵。 |
| C16-05 · 取样、失效、预算 | `untested`（主要路径已修并定向验） | `warp_discrete_alpha_and_fine_rotation_match_whole_grid_reference`：独立整张 W 参考、HDR/alpha、细转、跨缝块、不同 Fit 工作档。`local_key_follows_manual_then_auto_and_reuses_unaffected_warm_blocks`：手推搬入自动贡献、撤笔和远处键不变。`check/working-set-directed.log`：正式 100% 从 `256×256` 缩为 `128×128`、Original 从 `288` 行缩为 `36` 行，像素相同，硬不足无出帧和工作块分配；非中性 A/中性 B 各用自己的附件。未完成规范所要求同夹具的真实读/求值计数（目前是计算窗口与租约证据）、修补/局部前缀综合和框外半透明入 PNG 见证，不将成像场景整项打勾。 |

门禁：`CARGO_NET_OFFLINE=true ./scripts/check.sh` 通过（`check/analysis-split-final2.log`）。私有照片 Vision 用例显式指定样片，不作为可移植门禁夹具。

**续跑顺序**：先闭合 C16-01 的各眼独立变形、腰部双侧轮廓/固定保护，与 C16-02 的当帧工具投影；再补共用矩阵和同包重验。原门槛不变，不代签 C23/C24。
