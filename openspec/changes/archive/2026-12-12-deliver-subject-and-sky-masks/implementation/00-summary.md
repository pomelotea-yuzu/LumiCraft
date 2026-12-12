# C18 · 实施摘要（2026-12-12）

## 交付内容

- Core：`auto_mask.rs` 定义主体／天空规范覆盖与引用；`RegionGeometry::Auto` 保存类型、对象、当前反选、按序手修（每笔带落笔时极性）；档库 schema 10／引擎标签 0.11.0 只标记自动区，不改显影键。
- 服务：前景实例并集与随包 u2netp Core ML 两套离线供应者；确认与切换、手势、普通保存共用权威段；档库 v9 加 `auto_mask` 表，BLOB 实长与乘法先核、预租复制＋解码短峰后才读样点；预览、比较、单张与批出票（含原票复取）都从冻结快照解析附件。
- 成像：`LocalOps::compile_with_all` 用 S 像素中心与双线性解释覆盖，反选取已修覆盖补集，按每笔原极性加／减；块键按实际 S 读集加入有序区、笔迹极性与反选贡献，不把整槽身份放进全局部分。
- 桌面：局部右栏新增「选择主体」「选择天空」，候选灰度预览与「未应用候选」状态、应用／替换／取消／反选、缩放修边与坏附件恢复提示（不等待准确帧）。

## 四判据证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C18-01 真实主体与修边 | 通过（服务级） | `artifacts/c18-verification/probe/T01-conclusion.md`、`witnesses.json`；`auto_region_inverts_completed_coverage_and_stroke_side`；真供应者定向测试（发丝／静物） |
| C18-02 独立天空与反选 | 通过（服务级） | 同上：天空开阔 1.00、枝间 0.80／0.92、实心枝 0.08、屋檐 0.00；亮背景静物返回 `auto.no_result`；缺组件／坏输出由合成供应者状态测试覆盖 |
| C18-03 确认、恢复与同修订出片 | 通过（服务级） | `c18_auto_masks.rs`：双类型确认、冷开恢复、替换、手势／修订／输入屏障、预设隔离、单张出票冻结；档库迁移 v8→v9 只加表 |
| C18-04 块与正式冻结 | 通过（服务级） | `auto_region_signature_tracks_inversion_and_stroke_polarity`、`single_export_ticket_freezes_auto_attachment_before_head_changes`；批票字段与三路接纳点已接线 |

## 构建、门禁与启动

- 模型资源：`scripts/c18_sky_model.json` 锁定摘要与参数；`scripts/build_sky_model.sh` 从本机已登记原件校验双摘要并生成 `apps/desktop/src-tauri/resources/SkySegSmall.mlmodelc`，产物不入库。
- 运行包络与许可：见 T01 结论；MIT 署名随许可清单交付，运行时只从主包读取模型，无联网。
- 门禁：`./scripts/check.sh` 全绿（fmt、clippy `-D warnings`、workspace 测试、node 测试、洁净度）。
- 真 GUI：候选包 AX 冒烟 9/10（`artifacts/c18-verification/gui.json`）：主体／天空入口、主体真候选可见与应用、天空真候选可见与应用均实际发生；反选按钮在同次冒烟未被触发，服务签名与核心笔迹数学已单独验过，不把该 GUI 步写成通过。
- 真供应者命令：`LUMICRAFT_C18_SAMPLES=datasets LUMICRAFT_C18_SKY_MODEL=<编译模型> cargo test -p lumicraft-service --test c18_auto_masks -- --ignored real_providers`。

## 边界与未测

- 真机 GUI 的完整 A/B、构图、冷开后 Original PNG 读回链未在本文件声称通过；已有证据是同一 Release 源码上的服务级真供应者、出票测试与 9/10 冒烟。反选 GUI 按钮、完整主链按未测记录，不冒充通过。
- 13.0 只验证启动兼容与手工局部门；自动入口承诺 14+，本机无 14.0 实机可复核。
- 不代签 C23／C24。
