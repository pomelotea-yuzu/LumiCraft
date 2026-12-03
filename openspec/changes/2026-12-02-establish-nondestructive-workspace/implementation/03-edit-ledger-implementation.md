# 03 · 编辑文档、草稿与撤销/重做实现（任务 1.2）

日期：2026-12-03。状态：**已实现，测试通过**。契约文本见 [01](01-schema-v1-and-frozen-api.md)。

## 1. 落地位置

| 能力 | 文件 | 关键项 |
| --- | --- | --- |
| 文档类型与校验 | `crates/lumicraft-core/src/document.rs` | `EditDocument`、`CropRect`、`LinearGradient`、`ParamScope`、`DocumentError`、`DOCUMENT_SCHEMA_VERSION`、`content_key()`、`to_json()/from_json()` |
| 参数集合可序列化 | `crates/lumicraft-core/src/param.rs` | `ParamValue`/`ParamSet` 接 serde（typed 标签、`BTreeMap` 透明）；新增 `remove_many()` |
| 身份口径共用 | `crates/lumicraft-core/src/plan.rs` | `canonical_value()`/`canonical_f32()` 提为 `pub(crate)`，文档身份与快照身份共用一份规范文本 |
| 手势/草稿/历史 | `crates/lumicraft-service/src/gesture.rs` | `EditLedger`、`GestureToken`、`EditPatch`、`CommitOutcome`、`RevisionRecord`、`MAX_UNDO_HISTORY` |
| 服务入口 | `crates/lumicraft-service/src/lib.rs` | `begin_gesture`、`draft_apply`、`draft_commit`、`draft_cancel`、`undo`、`redo`、`document`、`draft_document`、`revision`、`undo_depth`、`redo_depth` |

`set_param` + `commit`（C03 兼容入口）现在走 `EditLedger::apply_implicit` /
`commit_current`——**同一条修订与历史规则**，不存在"两套提交语义"。
旧入口的对外行为不变：`commit()` 仍返回可直接导出的 `ImagingSnapshot`。

打开照片即建立确认基线：`open()` 结束时 `committed` 已就位（修订 0 或存档修订），
预览与导出都不需要先"确认一次默认值"。

## 2. 测试证据（本机执行）

```
$ cargo test -p lumicraft-service --lib
test result: ok. 61 passed; 0 failed; 0 ignored
```

`gesture::tests`（12 条，覆盖空提交、过期命令、分叉、修订递增）：

| 测试 | 钉住的规则 |
| --- | --- |
| `one_gesture_many_previews_yields_exactly_one_revision` | 连续 4 次预览只产生 1 个修订、1 个撤销项 |
| `same_value_and_empty_commit_produce_no_revision` | 空提交与同值提交不产生修订；拖回默认值相对确认内容仍是新变化 |
| `full_frame_crop_and_untouched_defaults_stay_unmodified` | 覆盖全图的裁剪归一成 `None`，不算用户编辑 |
| `cancel_restores_confirmed_state_and_blocks_late_commit` | 取消恢复确认显示；取消后的迟到确认无效 |
| `stale_tokens_from_other_session_or_older_gesture_are_refused` | 旧会话令牌与旧手势令牌分别被拒（`stale.session`／`stale.gesture`） |
| `undo_and_redo_issue_new_revisions_and_restore_full_document` | 撤销/重做各产生新修订（3→4→5→6），恢复的是完整文档 |
| `undo_restores_each_field_independently_without_cross_scope_leak` | 撤销局部不影响全局、改全局不影响局部 |
| `commit_after_undo_forks_and_clears_redo` | 撤销后新提交清空 redo 栈 |
| `history_is_bounded_and_oldest_entries_fall_off` | 125 次提交后只能撤销 100 次；重做一路回到最新内容 |
| `freeze_cancels_draft_and_refuses_new_work_until_unfrozen` | 离页冻结取消草稿并拒绝新提交，取消离页后恢复编辑 |
| `invalid_patches_leave_document_untouched` | 一批补丁含非法项时整批不落地 |
| `loaded_revision_continues_without_fake_commit` | 有档打开从存档修订继续递增，历史为空 |

`lumicraft-core` 的 `document::tests`（9 条）另钉：作用域表、半开整数裁剪边界、渐变端点
拒绝条件、权重/增益的解析值（含像素中心 `+0.5` 的取样约定）、typed JSON 往返与严格解析、
`-0.0` 与 `0.0` 合并、字段顺序无关的内容身份、错误码不带用户数值。

## 3. 与 C03 的接口关系

- 快照仍由 `lumicraft_io::snapshot_for(source, params, revision)` 构造；`revision` 不进
  `imaging_id`，但进预览票据的 `edit_generation`，所以撤销/重做天然让旧帧失效。
- 文档的裁剪与渐变**尚未**进入 `ImagingSnapshot`/`RenderPlan`：那是 2.1 的工作
  （"扩展共享计划及身份"）。当前 `content_key()` 已经把两者纳入内容身份，
  2.1 只需把同一个 `EditDocument` 折进快照结构，不必再发明第二套身份算法。
