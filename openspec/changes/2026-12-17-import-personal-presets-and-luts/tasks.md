# V3-09 · 实施任务

- [x] **1. 扩展按项补丁。** 实现 V3-08 光色项目和组开关的捕获、选择、预检与合并，服务层将同一合并结果用于试套和单张确认。用旧三版补丁以及停用组、黑白、显式复位、空选择的组合验证兼容与覆盖范围，重新启用被跳过的组后核对旧值仍在。
  - 落点：core `light_color_patch.rs`（有类型光色补丁、22 个稳定选择键、select/捕获、指纹、组归属）；service `style_preflight.rs`（唯一合并入口，预检摘要 changed/reset/skippedPaused/inactiveByMono）；`patch.rs` v4 信封 + `capture_light`；`trial.rs` 空选择区分（`trial_begin_selected` 的 all 标志）、确认消费同一候选文档（`EditLedger::commit_exact_document`，不再重放补丁）；Tauri `presets.rs` 透传 all 与 effects、candidates 增加光色项。
  - 验证：core 3 + 预检 4 + trial 3 单测；service lib 330、C10/UI02/C13/BR01 集成测试无回归。 Front 接线与实际预设导入在任务 5/6 覆盖。
- [x] **2. 识别并转换显影预设。** 用两种真实显影预设核对读入与可用映射。比较包含可转换及不可转换字段的合法 XMP 与含同样显影字段的逐片 XMP，检查缺失或未知处理版本、重复字段、越界与无可用项，留下可复现的最小夹具。
  - 落点：io `develop_preset.rs`（有界读取 `.lrtemplate` Lua 字面量表 / `.xmp` RDF；文件级归属与逐片 XMP 拒绝、禁 DTD/外部实体、深度/字段/字符串/文件上限）；service `preset_convert.rs`（直接/近似/无法转换逐项报告，除以 100 量程映射，无版本只放行 Vibrance/Saturation，规则版本冻结）。
  - 夹具：`fixtures/develop-presets/` 四份自造最小样本 + README（明确标注非真实 Lightroom 导出，真实版本/正负方向待交付环境补样本核对）。
  - 验证：io 6 + 转换 5 单测、`v309_develop_preset` 端到端 4 项（合法 XMP/LRTemplate 导入、逐片 XMP 文件级拒绝、无版本只放行双边字段）。真实 Lightroom 导出文件未纳入仓库（红线不复制第三方素材），此项如实受限。
- [x] **3. 接通本机风格目录。** 为预设和 LUT 接通逐文件导入、判重、来源说明、收藏、搜索与重命名，保存预设转换报告并处理旧条目。验证同名、重复、中途取消、索引写失败和重开；如新增档表，验证副本迁移和恢复。
  - 落点：archive `style_catalog.rs`（独立 `style_meta` 表，幂等建表、不升档库版本，收藏/显示名/来源/导入报告，旧条目合理缺省）；`style_catalog_service.rs`（显影预设逐文件导入、补丁指纹判重、同名带序号、报告冻结、收藏/重命名）；Tauri `prod_style_import_preset/favorite/rename`。
  - 验证：目录 DB 3 项（读写/重开持久化/改名不扰其它元数据）、目录服务 3 项、档库 lib 341 无回归。搜索为内存过滤（任务 5 前端）；LUT 侧判重沿用既有 `DuplicateContent`。
  - 说明：未升 `user_version`——独立新表幂等补建、旧构建忽略即可，不触发数据迁移；档库备份/升级保护路径照旧覆盖。
- [x] **4. 增加 LUT 输入解释及恢复。** 扩展有版本的引用与共用算子，接通正常打开、切换版本和出片路径中的绑定或恢复状态。用恒等表、非恒等表、超域与含透明样点区分不同解释，回归旧解释和零强度。模拟对象和索引缺失，检查冷开、重连失败保留文档、成功后恢复出片。
  - 落点：core `lut.rs` 三种解释（默认 sRGB 逐字节不变 + sRGB 线性 + P3/ Bradford 色域矩阵往返），`is_supported_interpretation`/`interpretation_label`，`LocalLutRef::validate` 放开；service `prepare_lut_for_view`（失联降级无 LUT 临时配方，预算不足照常报错）、`reconnect_lut_from_path`（按文档摘要核对、索引缺失可重建、误选不改引用）；`ServiceState.lut_recovery` 标注；Tauri `prod_lut_recovery_status/reconnect`。
  - 验证：core LUT 11 项（三解释恒等表中性/非恒等区分/超域旁路/旧解释逐字节）、`v309_lut_interpretation` 端到端 2 项（冷开恢复态、误选拒绝、重连成功清除）、C13 16 项无回归。
  - 限制：P3 解释为公开标准色度矩阵，未做真机广色域屏对照（本机无设备，按 design 允许如实标注）。
- [ ] **5. 接上风格工作区。** 在正常入口接通文件选择和拖入、导入结果、分类管理、兼容项目选择、LUT 输入和强度、按项保存本机预设。检查键盘、窄窗口、无图可管理、停用项反馈和资源重连入口。由 UI 验证仅含近似项初始不应用、清空选择禁用应用、强度零正确送达。
- [ ] **6. 接通缩略图和试套调度。** 让当前照片的可见条目按需出小图，接统一候选切换、临时对照、取消、应用和过期结果守卫。交错两类候选的回执，覆盖候选失联及预算压力、切图、切版本和裁剪草稿决策。确认只留实际的一步。
- [ ] **7. 从交付入口走通并收尾。** 用本机交付构建打开真实 JPEG 和 RAW，走通外部导入、筛选、试套、取消、确认、微调、另存、撤销、重开、LUT 重连和同一版本导出回读。记录浏览与强度调节的典型表现及实际限制，修复并复测失败项。整合后运行一次 `./scripts/check.sh`，通过后合入活动规范并归档。
