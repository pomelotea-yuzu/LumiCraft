# 4.1 · `ImagingSnapshot`／`RenderPlan` 与两层身份

日期：2026-12-02。状态：**类型与身份规则已定并单测覆盖**；V11／V12／V14 的正式结论仍由 7.1／7.3 填
（那三项要拿真图、真裁片与真导出对撞，不是类型自检）。落点：
[`plan.rs`](../../../../../crates/lumicraft-core/src/plan.rs)、
[`snapshot_for`](../../../../../crates/lumicraft-io/src/decode.rs)。

## 1. 两层身份

| 身份 | 由什么决定 | 用途 |
| --- | --- | --- |
| `ImagingSnapshot::imaging_id()` | 源内容摘要 + 源类型 + 参数（含值位模式）+ 四个版本标记 | **跨目标恒定**。同一快照请求 100% 裁片、适窗、全尺寸成片都是同一个值 |
| `RenderPlan::plan_id()` | 上面全部 + 执行目标 | 目标不同就不同。缓存与任务归属用它 |

V11 要的断言是"**计划相同**"而不是"复用了同一个参数对象"，所以两侧都被钉住：
`steps` 序列逐项相等 **且** `imaging_id` 相等 **且** `plan_id` 因目标而异。
测试 `identity_survives_across_targets_but_plans_differ` 三种目标全上。

## 2. 什么进快照，什么不进

```rust
ImagingSnapshot { source: SourceIdentity, source_kind, params, versions, revision }
```

- **进**：内容摘要（`sha256` 全串，不是路径）、源类型、已提交参数、版本标记。
- **不进**：目标尺寸、区域、DPR、视口签名、窗口状态——它们只在 `RenderTarget` 里出现。
  窗口拖一下不该产生新快照，否则缓存与存档会被拖成无意义分叉（V12）。
- `revision`（提交代次）**不进 `imaging_id`**：同一组值换个代次不该改观感，
  但服务层要用它把在途任务与输入对上（V14、5.3）。
  `every_version_tag_and_source_change_is_distinguishable` 断言换代次身份不变、
  而任一版本标记变化都会翻身份。
- `RenderPlan.snapshot` 是**持有副本**，不是引用：编译完再改原快照动不了在途计划
  （`compiled_plan_owns_its_snapshot`，V14 的类型层保证）。

## 3. 步骤序列

`PlanStep` 目前只有成像侧三步：`NormalizeInput`（普通图）／`DevelopRaw{ev,temperature,tint}`
（RAW）／`WorkingLinearGain{ev}`（仅普通图且 EV≠0）。

- RAW **不产生** `WorkingLinearGain`——3.5 的分流规则在这里直接复用 `ExposurePlan` 的判定，
  不出现第二套"谁该吃曝光"的逻辑。
- 目标侧的取片／缩放由 4.2 追加，只进 `plan_id` 不进 `steps`；因此 4.2 上线不会让既有
  `imaging_id` 悄悄变化。
- 非零 EV 却没有任何步骤负责它 → `PlanError::ParameterNotApplicable("exposure.ev")`（漏调）。
- 参数自洽性在编译时再判一次：按 RAW 校验过的参数塞进普通图快照 →
  `param.unsupported_for_source`；表外 key → `param.unknown_key`。
  后者今天从 `ParamSet::insert` 就进不来，留这条是给 `engine_version` 迁移期用的
  （旧快照可能带着已下线或尚未上线的 key）。

## 4. 摘要的口径与边界

带长度前缀的 FNV-1a/64，输出 16 位十六进制。

- **不是**防篡改指纹：只承诺"输入变了看得见、输入没变就一定相同"。原片本身的内容防伪
  仍由 `lumicraft-io` 的 SHA-256 负责，快照带的是那个摘要。
- 字段之间插 `0xFF` 分隔，`digest(["ab","c"]) != digest(["a","bc"])`（专门一条测试）。
- 浮点用**位模式**入串：与十进制打印格式无关，末位可辨；同时把 `-0.0` 归一到 `0.0`，
  免得一个负零被当成另一种请求。
- `canonical_value` 覆盖 `ParamValue` 全部变体，新增参数类型时不会静默被身份漏掉。
- 规范文本与三个目标身份的取值被 `golden_identity_pins_the_canonical_format` 钉死
  （改字段顺序、加字段都会红）：`fd87b61cfa202dbd` / `76b12857826584e1` / `3e4d5a4c325988e1`。

## 5. 版本字段只留一份定义

`lumicraft-io::VersionTags` 改为 `lumicraft_core::ImageVersions` 的**类型别名**。
此前两侧字段各写一遍，加一个版本标记要记得改两处——正是设计稿 §2 里"计划／版本归 core"
要防的漂移。io 侧构造点不变，`snapshot_for` 负责把源结论翻成快照。

## 6. 测试

`crates/lumicraft-core/src/plan.rs`（9 项）：跨目标恒定与区分、参数写入顺序无关、
四个版本标记与源内容/参数末位都可区分、`-0.0` 与代次不算新、两类源身份与步骤分开、
计划持有快照副本、目标几何校验、源错配与表外 key 被拒、三个冻结 key 全部参与身份、
摘要不被字段边界混淆、规范格式金标准。

`crates/lumicraft-io/src/decode.rs`（2 项）：快照只带内容与编辑状态（含重读同字节得同一身份）、
版本串确实进入规范文本。

## 7. 还没做

| 缺口 | 归属 |
| --- | --- |
| `Fit / PixelRegion / Full` 的 CPU 参考执行与区域越界对撞 | 4.2 |
| 共享输出变换与编码（`codec_policy` 目前只参与身份，还没有消费者） | 4.3／4.4 |
| 服务入口用快照冻结导出输入、拒绝在途替换 | 5.1／5.3 |
| 缓存键接 `plan_id`（RAW 参数已在身份里） | 5.4 |
| V11／V12／V14 正式结论 | 7.1／7.3 |
