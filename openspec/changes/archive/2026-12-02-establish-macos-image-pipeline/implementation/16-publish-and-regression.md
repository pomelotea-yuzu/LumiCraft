# 4.5–4.6 · 原子发布与端到端回归入口

日期：2026-12-02。状态：**已实施并在本机跑通**；V18–V20 的正式结论由 7.3 填。
落点：[`publish.rs`](../../../../../crates/lumicraft-io/src/publish.rs)、
[`regress.rs`](../../../../../crates/lumicraft-io/src/regress.rs)、
CLI 子命令 `lumicraft regress`。

## 1. 4.5 · 发布原语与不变量

沿用 [1.5 探针](./05-atomic-publish-probe.md) 选定的序列，全程 std、零 `unsafe`：

```
create_new → write → sync_all → hard_link → remove_file
```

- **不用** `exists()` 做前置判断（探针对照组证明"`!exists()` + rename"会让迟到文件被静默覆盖）；
- **不用** `renamex_np(RENAME_EXCL)`（本机退化成普通 rename）；
- 临时文件直接建在**目标的父目录**里（带 `.lumicraft-<token>-` 前缀）：跨卷不是靠运行期
  判断拦的，而是压根构造不出跨卷的 `link`；
- `link` 与 `open` 的错误**分开判**：同一个 `EPERM` 在 `open()` 上是"目录不可写"，
  在 `link()` 上是"这个卷不支持"，共用一套判据会把权限问题说成卷问题（或反过来）；
- `hard_link` 成功 = **取消截止点**，之后取消不得动成片；
- `Drop` 兜住没走到 publish/cancel 的路径，不留临时文件。

保证范围按设计写死：**进程强杀安全，不承诺断电恢复**——std 没有目录同步 API，
本切片不为一处 `fsync(dirfd)` 引入受审 `unsafe`。

## 2. 拒绝面（全部有测试）

| 场景 | 结果 |
| --- | --- |
| 目标已存在 | `publish/target_exists`，旧成片字节不变 |
| 暂存之后才出现的竞争目标 | 发布失败，竞争者内容保持原样 |
| 双线程屏障同抢一名 | **恰好一个成功**，成片是某一方的完整字节而非混合内容 |
| 目标名是原片软链／硬链 | 拒绝，原片字节一字未动 |
| 大小写别名（APFS 不敏感卷） | 拒绝，`out.png` 内容不被 `Out.PNG` 覆盖 |
| 不可写目录 | 暂存阶段就失败，不退化成"写到别处" |
| `link` 带回 `EXDEV`／`EPERM`（跨卷、网络卷、指向别卷的符号链接） | `publish/unsupported_volume`，绝不做"复制再改名" |

`Faults` 枚举注入四处失败——编码前、写入中（只落半截到临时名）、`sync_all`、发布前放弃：
任一注入都满足"目标位置一次都没出现过、原片未变、无残留临时文件、落了一个终态"。

**终态只记一次**由类型保证：`OutcomeJournal::record` 第二次调用返回错误而不是覆盖，
所以"同一任务既报成功又报失败"不是约定而是编译不过/跑不通的状态。

## 3. 4.6 · 回归入口

`regress::run_one(source, out_dir, ev, keep_alpha)` 串起完整闭环，返回可对账报告：

```
source / container / effective size
imaging id / full plan id / region plan id / stages
published path / published bytes / redecoded size
color declaration / orientation tag
九个锚点（四角、四边中点、中心）的逐点差分
```

对照的两端**不是**两个内部缓冲：一边是把成品当别人的文件用 `image` 独立解码后的像素，
一边是 100% 裁片帧。因此编码丢通道、写错标签、导出后二次旋转都会露出来。
入口同时暴露成 `lumicraft regress <输入> <输出目录> [EV]`，非零退出码即门槛未过。

编译期还断言两件事：同一快照换目标 `imaging_id` 不变（V11 前提）、`plan_id` 必须变。

## 4. 本机实测

| 用例 | 结果 |
| --- | --- |
| 合成 PNG 闭环（96×72，渐变＋方位标记＋半透明＋平坦区） | 九锚点逐通道差 **0**；alpha 逐位；声明 `Srgb`；方向标签**无**；无临时残留 |
| 合成 JPEG 闭环 | 平坦区每通道 **≤5**；亮暗方位标记各自就位 |
| 同目标重跑 | `publish/target_exists`，旧成片字节不变 |
| R-A（`_DSC3505.NEF`，方向 1） | 成片 5568×3712、22 MB，锚点差 0，`stages = raw.develop` |
| R-C（`_DSC2916.NEF`，方向 6） | 成片 3712×5568、30 MB，锚点差 0，`stages = raw.develop` |
| 普通 JPEG（`_DSC6640.JPG`） | 成片 5568×3712，锚点差 0，`stages = io.normalize`（EV=0 ⇒ 无增益步骤） |

真样片跑法：

```bash
cargo run --release -p lumicraft-cli -- regress <输入> <输出目录> [EV]
cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --nocapture --test-threads=1
```

## 5. 踩到的两条

1. **同主干名撞车**：`_DSC3505.NEF` 与 `_DSC3505.JPG` 都写成 `_DSC3505-full.png`，
   第三例被 `target_exists` 拒了。这是**发布行为的正确一面**，不是 bug——
   测试改成每例一个子目录，而不是放宽发布。
2. **`same_parent` 是同义反复，已删**：临时名既然建在目标父目录，"不同父目录"这个分支永远走不到，测试也就没在验证任何东西。改成断言真正成立的结构性事实
   （父目录恒等 + 丢弃不留临时文件）。
3. **有损门槛的位置选错会自欺**：第一版把锚点放在 2 px 棋盘硬边缘上，JPEG 偏差 9 码值
   直接爆掉。V13 的 ≤5 是**平坦区**口径，于是给合成图加了真平坦块与方位标记：
   平坦区判有损、方位块判转置、渐变判错位，各管各的。

## 6. 还没做

| 缺口 | 归属 |
| --- | --- |
| 服务层的任务态、忙拒、取消传播（发布终态只记一次已在这里保证，串联由服务负责） | 5.3 |
| 迟到取消与并发导出的注入点统一入口 | 5.6 |
| 网络卷（SMB/NFS）上的 `link` 语义 | 本机无挂载可测，V18 报告须注明"未覆盖" |
| 大小写敏感卷 | 未测，属环境边界 |
| V11–V13、V18–V20 正式结论 | 7.1／7.3 |
