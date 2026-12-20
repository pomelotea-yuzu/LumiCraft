# V3-17 · 液化、脸形与身形 · 交接

基线 HEAD：b55de3e（提案+设计+审阅）。交付后 HEAD：见归档提交。全程本地 commit，未 push、未打 tag。

## 交付内容

按内聚能力块分 9 次提交：

1. `8a37902` 形变段文档地基与局部位移双向映射（1.1/1.2）
2. `c47a2c2` 形变段接入配方求值、分块足迹与缓存身份（1.3）
3. `eccd3b8` 形变段账本提交、服务入口与命令接线（2.1/2.2 服务基础）
4. `da6ebc3` 液化与形变桌面入口、画布笔刷与对照接线（2.1/2.2/2.6/2.7 UI）
5. `fec7f6d` 脸形身形候选派生、部位模板与选人入口（2.3/2.4/2.5 候选）
6. `e6e83c9` 旧形变兼容、跨片隔离与冻结出片验证（3.2/3.4/3.5）
7. `32a159c` 拖动取消、落点回投与依赖诊断（2.8/3.1/3.3）
8. `71a87e9` 部位位移滑杆实时草稿与提交（2.4/2.5 滑杆）
9. `7377105` 真实素材正常入口走查探针（4.1 服务层）

## 关键实现口径

- **数据身份**：`EditDocument` 新增可选 `refine: RefineSegment`（schema v22 / engine 0.23.0 / segment v1 / operator v1），与旧 `warp` 槽完全独立。两组总开关；自由液化笔迹保存起笔基线源锚点、逐段推力向量、笔刷范围（中心+两条半径向量）、软硬、实际力度、冻结版本引用与单笔停用；冻结区独立轮廓；恢复笔保存受影响稳定笔迹 ID 与实际权重。逐人条目稳定 `entry_id` + 本人范围对象 ID + 部位（侧别/标定几何/参数/范围/保护/排除引用/独立恢复）。停用值与笔序进内容身份；成像身份只取生效组。
- **双向映射**：`refine_field.rs` 的 `RefineField` 编译需 Lipschitz 上界 <0.98；`displacement_with` 按组查询；`forward/inverse` 有界迭代（收敛判据看 forward 残差而非位移量，内区恒定非零位移也能收敛）；恢复按 targets 连乘衰减、冻结按 freeze_ref 与当前冻结区、径向笔沿笔心方向。`composed_inverse=T⁻¹(B(w))`、`composed_forward=B⁻¹(T(s))`。
- **成像配方**：`ImagingSnapshot.refine` → `ImageRecipe.refine` + `GeometricWarp` step；`DeformField` 合成旧槽与新段统一 exec 反查，足迹外扩叠加新段位移上界；`snapshot_with_document` 传递段，预览与出片同源。成像身份只取生效组、停用不击穿缓存；`canonical_no_local` 保留形变进块键全局部分。显影键不含形变。
- **事务**：`EditPatch::Refine` 整段提交，走同一撤销/重做账本；service 提供整段提交、两组开关、按人/按部位启停与复位、当帧投影（激活+修订双核验）。预设/粘贴/同步从目标文档起算，天然保留目标自身形变。
- **候选与标定**：`refine_candidates.rs` 复用本机 Vision 语义地标与人物归属派生 16 项部位模板（脸侧/下颌/眼/眉/鼻/嘴/肩颈/腰身/四肢，左右以人物自身为准），归属可信才给初值，缺关节标不可靠交手绘；可靠候选采用为零位移起步部位；迟到响应按条目/修订/激活丢弃。
- **fail-closed**：`refine_diagnostics` 报 pending（待标定/停用）与 missing（范围/保护/排除对象缺件或来源不符）；缺件整项受阻、成片逐行阻塞，编辑端标注但不改编辑。
- **旧档兼容**：旧手推槽与新段共存，两组独立开关；显影键不因新段改变；撤销重做每项只作用一次；旧档无 refine 段正常打开。
- **存档**：schema v22 需 `ImageVersions::accepts_document_schema`/`is_supported_group`/`for_document` 与 `archive.rs` 打开白名单四处同步；无新表，user_version 不变。

## 验证

- 定向测试：core `refine::tests` 6 项（空段/停用身份/笔序/悬空引用/侧别/生效判定）、`refine_field::tests` 7 项（远处多笔、往返、分组开关、恢复、冻结、强重叠拒绝、来源）、`v317_refine_field` 6 项（标记网格往返、远处多笔、贴边、冲突、求解失败保留、不可逆上报）、`v317_refine_pixels` 8 项（像素变化、身份、停用、跨块一致、足迹、取消、撤回）；service `v317_refine_document` 6 项、`v317_refine_gesture` 5 项、`v317_warp_compat` 4 项、`v317_queue_frozen` 1 项、候选 4 项、跨片 1 项；前端 `refine_tools` 12 项。三 crate clippy -D warnings 通过。
- 真机服务层：3 项 `#[ignore]` 探针本机实跑 3/3 通过——真实 JPEG 液化/冻结/恢复/重开、真实人像选人+部位候选、真实 RAW 显影键不变（样片 `DSC_0055.JPG` / `1CR59352.jpg` / `_DSC3073.NEF`）。
- 全量 `./scripts/check.sh`：483 node 测试 + Rust 全测 + clippy + fmt + hygiene 全绿。

## 规范合入

- 新增 `openspec/specs/liquify-and-portrait-shaping/spec.md`。
- `batch-adjustment-sync` / `resumable-export-queue` 各追加一条 V3-17 Requirement。
- `openspec/specs/README.md` 与 `openspec/changes/README.md` 更新活动/归档索引。

## 初次归档时的限制

本轮复测结果以 [4.1 正常入口走查](tasks.md#4-开发者走查与收尾) 为准。以下保留初次归档记录。

- **4.1 真机 GUI 点击走查受阻**：正式二进制启动与打开样片通过（AX 读到 `person.jpg`），面板控件存在（18 个 AXCheckBox）；但 `osascript` 置前台被系统权限拒绝（-10004），与 V3-16 完全一致，WorkBuddy 常驻前台会遮挡点击；工具页签非 AXButton/AXTab，纯 AX 按标题取不到，坐标点击会落到前台 WorkBuddy，按「卡住两三轮找人」停止。保留 `artifacts/v3-17-verification/gui/` 下的脚本、记录与待人工验收清单。真实素材服务层数据路径已走通，GUI 点击未冒充通过。
- **遮挡合照与四肢/过渡带逐项未实跑**：真机走查用单人 JPEG/人像/RAW，真实多人遮挡合照的邻人排除、肩线重叠、背景直线保护、固定端/过渡带显示与缺过渡空间提示未逐项肉眼验收；核心足迹/排除引用字段与定向测试覆盖对应语义。
- **候选采用为粗覆盖**：脸形五官候选由语义地标外接矩形派生，采用为零位移起步，窄部位/侧脸/眼镜反光需补擦与保护；无自动齿面候选（沿用 V3-16 手绘交付）。
- **窄窗定位与快捷键未逐项走查**：工具目录已加自由液化/脸形身形两入口，查找可定位；窄窗折叠与快捷键冲突处理未做 GUI 取证。

## 补测构建

补测修复了工具定位、液化与部位滑杆的手势提交、局部恢复和冻结版本、部位范围求值，以及翻转后预览帧的构图身份。形变范围外跳过位移迭代。同一 JPEG 的多笔适窗末帧样本中，取帧调用至收到像素由约 3.4–3.9 秒降至约 0.36–0.38 秒。新形变段采用解释 2 与引擎标签 0.24.0，已有解释 1 继续按 0.23.0 读取。

本机应用包位于 `artifacts/release-evidence/v3-17-c52ed057/LumiCraft.app`。使用临时签名并完成包签名校验，包内二进制 SHA-256 为 `4f88b31b8aa84f2c764037878a06a09d64f3610da2cd87b7fba08c6128c2dc75`。
