# V3-16 · 五官细节、头发与妆容 · 交接

基线 HEAD：bb3b66e（提案+设计+审阅）。交付后 HEAD：见归档提交。全程本地 commit，未 push、未打 tag。

## 交付内容

按内聚能力块分 8 次提交：

1. `3478805` 五官头发妆容文档段与成像算子地基（A）
2. `428f733` 手绘首部位建档、范围绑定覆盖与依赖诊断（B）
3. `0c8439d` 人像三组面板入口、参数手势与前后对照（C）
4. `3b4b0a2` fail-closed 修复、跨图隔离取证、规范合入与归档（D）
5. `f9e9639` 三组对照按稳定人物 ID 隔离旁路（R3 补齐）
6. `44db00e` 五官妆容头发候选派生与采用建档（1.2/1.3 补齐）
7. `28886c1` 新旧妆容重叠检测与归零采用一步撤销（3.2 补齐）
8. 本次：真机走查收尾、验证汇总与归档更新

## 关键实现口径

- **数据身份**：在 V3-15 `PortraitEntry` 下增设可选 `features: PortraitFeatures`（schema v21 / engine 0.22.0 / segment v1 / operator v1）。9 个部位稳定项 ID（左右眼/唇/牙/发/眉/眼影/腮红/唇妆），左右以人物自身为准、翻转不交换；每项独立开关、强度/不透明度、颜色与范围/保护引用；中性读档、旧档兼容。
- **成像**：core 新增 `portrait_features.rs`——`EyeParams`/`LipParams`/`TeethParams`/`HairParams`/`CosmeticParams` 各自 validate/canonical/is_neutral；`FeatureBinding` 与 `binding_from_features_ranges`/`binding_from_portrait_features` 从冻结段+范围纯构造；顺序五官→头发→妆容，在 V3-15 精修之后、旧妆容之前。眼白减偏/提亮、牙、发、妆容逐像素；虹膜细节与唇纹在块级取前序像素的局部残差，halo 向上游累计（审阅 R5）。
- **fail-closed**：生效项的范围或已确认保护对象缺失/损坏/来源不符均整项不可求值（blocked），编译期返回 AnalysisError；待设置（范围引用为空）可正常旁路出片。交互诊断 `feature_diagnostics` 区分 pending/ok/missing。范围/保护 ID 随 `range_object_ids` 冻结，接纳与执行同一身份。
- **范围编辑**：`bind_feature_range` 支持手绘人物首部位建档（entry_id 空时新建，无需先确认皮肤，审阅 R1）、按部位绑定范围/保护；`feature_overlay` 按部位渲染覆盖；碎发入口切到既有 repair 工具。
- **事务与隔离**：features 随 `EditPatch::Portrait` 整段提交，天然贯通历史/同源副本/备份/撤销；`PortraitPatch` 仍只含 V3-15 三组强度，同步/预设/粘贴不携带 features，目标新字段保留。
- **对照**：observe 串 `features:<group>@<entryId>`，Observation 逐人物变体（R3）只旁路指定稳定条目对应组，另一人同名效果与 V3-15 三组保留；无 `@` 后缀沿用全局旁路。不改档库、不进历史。
- **候选（1.2/1.3）**：复用本机 Vision 语义地标与人物归属，按人派生左右眼/眉/眼影/腮红/唇/头发候选矩形，绑定条目/源/修订/激活；点数不足/溢出标不可靠，交手绘补足。牙齿按设计手绘交付、不出自动候选。采用候选走既有手绘覆盖命令建档。
- **新旧妆容互斥（3.2）**：`makeup_conflict` 按覆盖采样算重叠比例，超阈值提示；同意后 `adopt_with_old_makeup_reset` 把旧项归零与采用新段放进同一账本批次，整步撤销恢复旧值。
- **档库**：schema v21 需 `ImageVersions::accepts_document_schema`/`is_supported_group`/`for_document` 与 `archive.rs` 打开白名单四处同步；无新表，user_version 不变。

## 验证

- 定向测试：core `portrait_features` 11 项（中性读档、组开关、复位、校验、待设置旁路、范围/保护 fail-closed、像素变化与旁路、成像身份、妆容顺序）；service `v316_feature_ranges` 7 项（手绘首部位建档与离线重开、保护绑定与覆盖位置、诊断三态、待设置不阻断、跨图补丁隔离、重叠纯函数、合并提交可撤销）；service `feature_observe_tests` 5 项（逐人物对照只旁路目标、三组全旁路、不动 V3-15、构造与串往返、全局旁路）；service `portrait_features::tests` 5 项（地标矩形派生、y 翻转、点不足、边界钳制、代理回投、重叠比例）；前端 `portrait_features_controller` 5 项。三 crate clippy -D warnings 通过。V3-15 回归无破坏。
- 真机服务层：本机 Vision 在真实单人 JPEG（`1CR58824.jpg`）上派生左右眼/唇/眉/头发候选通过（`#[ignore]` 探针，`LUMICRAFT_PERSON_SAMPLE` 指定样片）。
- release 构建成功（28s）。GUI 冒烟脚本与截图留 `artifacts/v3-16-verification/gui/`。
- 全量 `./scripts/check.sh`：归档收尾统一跑一次，结果记于提交信息。

## 规范合入

- 新增 `openspec/specs/portrait-features-hair-and-makeup/spec.md`。
- `batch-adjustment-sync` / `resumable-export-queue` 各追加一条 V3-16 Requirement。
- `openspec/specs/README.md` 更新活动规范列表与两条增补说明。

## 已知限制（如实标注）

- **自动齿面候选（S2 可选优化）未做**：牙齿按设计以手绘可见齿面为交付路径；自动齿面候选需验证能可靠区分齿面与口腔后再加，本轮未做。
- **候选采用为粗覆盖**：五官/妆容候选由语义地标外接矩形派生，头发候选为脸框上方带状近似；用户采用时走既有手绘覆盖命令生成范围对象，细发丝/窄眼白/唇缘仍需补擦与保护笔迹。候选不自动采用，眼镜反光/侧脸等不可靠时标 reason 交手绘。
- **3.5 真机 GUI 逐项未实跑**：release 启动与打开样片通过（AX 读到 person.jpg）；三组控件 AX 走查在本机受阻——WorkBuddy 常驻前台遮挡 LumiCraft 窗口，坐标点击落到 WorkBuddy，`osascript` 置前台被系统权限拒绝（-10004），按「卡住两三轮找人」停止。合照/RAW 全链路、高像素窄部位与翻转裁剪逐笔、重场景帧反馈未逐项走查。核心/服务/前端定向测试与真机服务层候选探针已覆盖对应语义，如实标注，不冒充通过。
