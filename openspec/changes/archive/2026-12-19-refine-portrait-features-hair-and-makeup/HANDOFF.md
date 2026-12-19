# V3-16 · 五官细节、头发与妆容 · 交接

基线 HEAD：bb3b66e（提案+设计+审阅）。交付后 HEAD：见归档提交。全程本地 commit，未 push、未打 tag。

## 交付内容

按内聚能力块分 4 次提交：

1. `3478805` 五官头发妆容文档段与成像算子地基（A）
2. `428f733` 手绘首部位建档、范围绑定覆盖与依赖诊断（B）
3. `0c8439d` 人像三组面板入口、参数手势与前后对照（C）
4. 本次：fail-closed 修复、跨图隔离取证、规范合入与归档（D）

## 关键实现口径

- **数据身份**：在 V3-15 `PortraitEntry` 下增设可选 `features: PortraitFeatures`（schema v21 / engine 0.22.0 / segment v1 / operator v1）。9 个部位稳定项 ID（左右眼/唇/牙/发/眉/眼影/腮红/唇妆），左右以人物自身为准、翻转不交换；每项独立开关、强度/不透明度、颜色与范围/保护引用；中性读档、旧档兼容。
- **成像**：core 新增 `portrait_features.rs`——`EyeParams`/`LipParams`/`TeethParams`/`HairParams`/`CosmeticParams` 各自 validate/canonical/is_neutral；`FeatureBinding` 与 `binding_from_features_ranges`/`binding_from_portrait_features` 从冻结段+范围纯构造；顺序五官→头发→妆容，在 V3-15 精修之后、旧妆容之前。眼白减偏/提亮、牙、发、妆容逐像素；虹膜细节与唇纹在块级取前序像素的局部残差，halo 向上游累计（审阅 R5）。
- **fail-closed**：生效项的范围或已确认保护对象缺失/损坏/来源不符均整项不可求值（blocked），编译期返回 AnalysisError；待设置（范围引用为空）可正常旁路出片。交互诊断 `feature_diagnostics` 区分 pending/ok/missing。范围/保护 ID 随 `range_object_ids` 冻结，接纳与执行同一身份。
- **范围编辑**：`bind_feature_range` 支持手绘人物首部位建档（entry_id 空时新建，无需先确认皮肤，审阅 R1）、按部位绑定范围/保护；`feature_overlay` 按部位渲染覆盖；碎发入口切到既有 repair 工具。
- **事务与隔离**：features 随 `EditPatch::Portrait` 整段提交，天然贯通历史/同源副本/备份/撤销；`PortraitPatch` 仍只含 V3-15 三组强度，同步/预设/粘贴不携带 features，目标新字段保留。
- **对照**：4 个 Observation 变体（features:facial/hair/cosmetic/all）临时旁路对应组，不改档库、不进历史。
- **档库**：schema v21 需 `ImageVersions::accepts_document_schema`/`is_supported_group`/`for_document` 与 `archive.rs` 打开白名单四处同步；无新表，user_version 不变。

## 验证

- 定向测试：core `portrait_features` 11 项（中性读档、组开关、复位、校验、待设置旁路、范围/保护 fail-closed、像素变化与旁路、成像身份、妆容顺序）；service `v316_feature_ranges` 5 项（手绘首部位建档与离线重开、保护绑定与覆盖位置、诊断三态、待设置不阻断、跨图补丁隔离）；前端 `portrait_features_controller` 5 项（部位枚举、眼/牙/发/妆容双向映射、颜色线性往返、对照切换）。三 crate clippy -D warnings 通过。V3-15 档库/范围/持久化回归无破坏。
- 全量 `./scripts/check.sh`：归档收尾统一跑一次，结果记于提交信息。

## 规范合入

- 新增 `openspec/specs/portrait-features-hair-and-makeup/spec.md`。
- `batch-adjustment-sync` / `resumable-export-queue` 各追加一条 V3-16 Requirement。
- `openspec/specs/README.md` 更新活动规范列表与两条增补说明。

## 已知限制（如实标注）

- **1.2 / 1.3 自动候选派生未接**：五官（眼/眉/唇/腮红）与头发的自动候选尚未按人编排既有 `makeup.rs`/`person_parts.rs` 器件；设计 §2 以手绘为交付路径、候选不可靠时手绘补足，本轮用覆盖 9 个部位的手绘建档交付。自动齿面候选按 S2 为可选优化，未做。
- **2.5 对照按组全局旁路**：与 V3-15 现状同口径，未做逐人物隔离（审阅 R3 增强项）；合照逐人物对照未取证。
- **3.2 新旧妆容重叠未自动互斥**：两段独立、默认旁路新项，用户可自行把旧项归零；未做"提示归零旧项并采用新项"的合并提交。
- **3.5 真机 GUI 逐项未实跑**：单人 JPEG / 合照 / RAW 的选人→覆盖→调整→对照→保存重开→出片全链路、高像素窄部位与翻转裁剪逐笔、重场景帧反馈本轮未逐项走查。按「卡住两三轮找人」与「未测不冒充通过」如实标注，核心/服务/前端定向测试已覆盖对应语义。
