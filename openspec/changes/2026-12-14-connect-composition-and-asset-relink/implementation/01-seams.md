# FIX08 · T01 接缝确认

日期：2026-12-14。结论：**复用接缝成立，无需改存档语义／共享引擎／扩大素材格式**；技术首审 R11–R13 仍是代码缺口，前端右栏完全未接。按提案预算继续实施。

## 后端：能力齐备，三处修复未落代码

- C19 合成引擎、有版本栈（schema v11 / engine 0.12.0）、O 网格装配、出票冻结、五条 Tauri 命令（`prod_composition_{template,apply_template,status,relink,set_stack}`，已在 `lib.rs:656-660` 注册）全部在。
- C29 `LocalFileCompositionProvider`（`composition_asset.rs`）已装正式接库，按 locator 受管定位、拒逃逸、有界读、解码重算身份。

R11–R13 代码落点（审阅修订只在提案文字，未进源码）：
- **R11 重连非条件写**：`compositing.rs:363 relink_composition_asset` 锁外取确认栈→锁外验素材→重取实时 binding/variant/revision→拼旧栈→单独加锁仅数字 `publish_relocation`→普通 `enqueue_save_ticket`，**不更新 `committed` 镜像、无意图/激活/方案守卫**。`variant_flow.rs:324` 当前图出票要求镜像与确认头一致，会拒绝。需固定异步前捕获身份、在同一仲裁段核对并使用、维护写入许可下按确切方案头条件写，成功后一起发布账本/镜像/修订/存档凭据。
- **R12 身份不全**：`provider.load` 只传 `content_id`；`CompositionAssetRef` 已有 `width/height/interpretation/operator_version/builtin`，重连须逐项核同（含同摘要异形状拒绝）。装配 `resolve_composition_binding`（`compositing.rs:148-201`）也须核解码形状/解释与引用一致。
- **R13 预算/租约**：provider 按初始 `len` 租用后 `read_to_end`（读中增长未防）；装配在解码、物化摘要之后才补样点租约（`compositing.rs:182-193`）。候选须一次有界读到独占暂存、验/摘要/无覆盖发布共用同一份字节，分配前计费。

## 前端：断层最大

- `layers_controller.js`（305 行，10 单测）孤立存在，`production.js` **零 import / 零引用**。右栏 `#panel` 只有「调整/风格」两模式（`style_controller.js` 管 `panel-mode-{adjust,style}`），无合成入口。
- **wire 不匹配**：controller 用 `content.kind`（solid/photo/image）+ `reference`，Rust 用外部标记 `{ Photo: {...} }` / `{ Solid: {...} }` / `{ Image: { asset } }`（`core/composition.rs:192-200`，`deny_unknown_fields`）；请求 `subject_cutout` 经 `rename_all=camelCase` 应为 `subjectCutout`，controller 传 snake_case。模板试用读回的是栈中照片层开关，不是根字段。需按真实 Serde 契约适配，不迁移存档格式。
- **命名冲突**：`production.js` 的 `composition` 指构图（crop/framing，`CompositionWire`），与合成栈（layers）是两套概念；新接线须用 `layers`/`compositionStack` 区分，避免污染 `state.composition`。
- 原生选文件：`invoke("plugin:dialog|open", { options })`（production.js:3358/3518/3821 等），`tauri-plugin-dialog = "2"` 已装。
- 意图守卫范式：`readEditorContext()`（production.js:714）提供 activationId/editContext/revision/variant/sessionToken；`prod_gesture_apply_intent` 与 `acceptsResult` 已有迟到/切图丢弃。合成整栈补丁已是 `EditPatch::Composition`（gesture.rs:86/1149），但当前 `set_composition` 走 `apply_implicit` 无意图绑定，须补意图提交守卫。
- 修边工具帧：`layer_transform.js::acceptsEdgeStroke/isCompositeFrame` 已备，production.js 尚未调用。

## 实施边界（不扩范围）

不改存档 schema／引擎版本／摘要布局；不新增素材格式（沿用 image crate 既有解码与方向/ICC 口径）；不重做备份/队列/性能；真 GUI 主链在同一 Release App 上做，证据写 `artifacts/fix08-verification/`。
