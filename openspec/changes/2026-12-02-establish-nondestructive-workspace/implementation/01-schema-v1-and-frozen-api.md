# 01 · Schema v1 与修订/手势 API 冻结（任务 1.1）

日期：2026-12-03。状态：**已冻结并落地为类型**，不是纸面约定。
落点：`crates/lumicraft-core/src/document.rs`、`crates/lumicraft-service/src/gesture.rs`。

对照输入：[C03 主规范](../../../specs/macos-image-pipeline/spec.md)、
[C03→C04 交接](../../archive/2026-12-02-establish-macos-image-pipeline/implementation/19-c04-handoff.md)、
现行源码 `crates/lumicraft-core/src/plan.rs`、`crates/lumicraft-service/src/lib.rs`。

## 1. 文档结构（存档里唯一被持久化的东西）

| 字段 | 类型 | 约束 | 空值含义 |
| --- | --- | --- | --- |
| `schema` | `u32` | 必须等于 `DOCUMENT_SCHEMA_VERSION = 1` | — |
| `global` | `{ "exposure.ev": {"f32": v}, ... }` | 只接受 C03 冻结表的三个 key；写回默认值时整条移除 | 空对象＝没动过 |
| `crop` | `{"x","y","width","height"}`（`u32`）| 半开区间，宽高 ≥ 1，右下角 ≤ 方向校正后的源尺寸 | `null`＝全图 |
| `gradient` | `{"start":{"x","y"},"end":{"x","y"},"exposure_ev":f32}` | 端点是源像素边界坐标，有限、落在 `[0,w]×[0,h]`、距离 ≥ 1 源像素；EV 复用 `exposure.ev` 规格 | `null`＝无局部调整 |

不进文档（写死在类型之外的约定里）：视口尺寸、缩放、平移、前后对比状态、当前工具、
撤销历史、派生像素、渲染计划。它们在 [`EditLedger`] 与渲染票据里，会话结束即消失。

`serde` 用 `deny_unknown_fields`：存档里出现陌生字段就当坏记录处理，不忽略、不"尽力解析"。
`ParamValue` 序列化带类型标签（`{"f32":0.5}`），所以 `0.5` 与 `"0.5"` 不是同一个值。

## 2. 参数作用域

`ParamScope::{Global, Local}` 是**目标维度**，不是第二套 key：

- 全局：`exposure.ev`、`color.temperature`、`color.tint`（= C03 的 `C03_KEYS`，逐字复用）；
- 局部：只有 `exposure.ev`（`LOCAL_PARAM_KEYS`），值域/单位/默认值取自同一份 `ParamSpec`
  （`local_exposure_spec()`），不再复制一份数字；
- 不存在 `local.color.temperature` 这类同义 key；把局部 key 走全局通道提交会得到
  `service.param.scope_mismatch`。

RAW 专用 key 的源适用性仍在 `ParamSpec::validate` 里判一次（普通图提交非默认值即拒绝），
文档层不重复实现第二套规则。

## 3. 渐变取样公式（与像素执行同一份定义）

源像素中心 `p = (x + 0.5, y + 0.5)`：

```
w(p) = clamp( dot(p − a, b − a) / dot(b − a, b − a), 0, 1 )      // a=起点 w=0, b=终点 w=1
gain(p) = 2 ^ (w(p) × EV)                                        // 不提前钳位
```

`LinearGradient::weight_at / weight_at_pixel / gain_at / gain_at_pixel` 就是这个公式的直接
翻译；2.1 的像素执行器必须调用同一份函数，不得在 shader 或 CPU 里另写一份判据。
裁剪不参与权重计算：端点始终存源坐标，所以"先设渐变再改裁剪"不会让端点漂移。

## 4. 修订与手势 API（`lumicraft-service::gesture`）

| 入口 | 语义 | 拒绝条件 |
| --- | --- | --- |
| `begin_gesture()` | 从**当前确认文档**复制草稿，返回 `GestureToken{session, gesture}` | 离页冻结 → `service.stale.frozen` |
| `draft_apply(token, patches)` | 整批校验通过后一次性落地草稿，返回候选文档（渲染用） | 令牌过期／内容非法 |
| `draft_commit(token)` | 内容变了才 `revision += 1` 并入队保存 | 同上 |
| `draft_cancel(token)` | 丢弃草稿并使令牌失效 | 迟到确认一律被拒 |
| `undo()` / `redo()` | 恢复完整文档内容，作为**新修订**发布 | 历史空 → `service.history.empty` |
| `set_param` + `commit` | C03 兼容入口：内部走"隐式手势"，与上面共用同一套修订语义 | — |

钉住的规则：

1. **一次手势一个修订**：手势内任意次预览都不递增修订；
2. **同值不产生修订**：`EditDocument::content_key()`（带长度前缀的 FNV-1a）与当前确认内容
   相同 ⇒ `CommitOutcome::Unchanged`，不写历史、不写库；
3. **空提交**：无草稿的确认 = `Unchanged`；
4. **过期命令**：会话代次不符 → `stale.session`；手势编号不符 → `stale.gesture`；
   草稿已取消 → `gesture.none`；
5. **分叉**：撤销后的新提交清空 redo 栈；
6. **有界**：撤销历史最近 `MAX_UNDO_HISTORY = 100` 次可撤销提交，超出丢最旧；重开历史为空；
7. **单调**：修订号只增不减，撤销/重做也推进它——存档的"严格较新才写"与在途任务归属都
   以此为参照。

## 5. 为什么这样切分

`EditLedger` 不认识 SQLite，`Archive` 不认识手势，`SaveQueue` 不认识渲染票据。
好处在验收时直接体现：W02 的"连续拖动一次撤销"是纯内存断言，W03 的"已写未提交强杀"
是纯事务断言，两边都能各自失败而不互相掩盖。
