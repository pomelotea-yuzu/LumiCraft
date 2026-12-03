# 1.5 · 原子不覆盖发布原语探针（V18）

探针代码（不入库产物，代码入库）：

- [`scripts/probes/atomic_publish.rs`](../../../../../scripts/probes/atomic_publish.rs) — 纯 std、无 unsafe、无第三方依赖
- [`scripts/probes/renamex_noreplace.swift`](../../../../../scripts/probes/renamex_noreplace.swift) — 备选原生 API 的行为实测

```bash
rustc -O scripts/probes/atomic_publish.rs -o /tmp/atomic_publish && /tmp/atomic_publish
swiftc scripts/probes/renamex_noreplace.swift -o /tmp/nr2 && /tmp/nr2
```

环境：macOS 27.2.1（26B131）、APFS（`Macintosh HD`，大小写不敏感）、Apple M5 Pro。

## 1. 选定原语：同目录 `link()` + `unlink()`

```text
File::create_new(tmp)  →  write_all  →  sync_all()  →  fs::hard_link(tmp, target)  →  fs::remove_file(tmp)
   O_EXCL 独占创建                                   目标存在即 EEXIST，一步完成、不覆盖
```

理由：

- **纯安全 std 即可实现**，不引 `libc`、不需要 `unsafe`，因此不触碰工作区 `unsafe_code = "deny"` 门禁，
  符合设计"优先选不破坏门禁的安全封装"。
- `hard_link` 是单一原子操作：目标名要么此前不存在、要么整个调用失败（`EEXIST`），
  不存在"先看一眼再写"的时间窗。
- 临时文件与目标**同目录**（设计要求），因此不会跨卷；`EXDEV` 只在跨目录移动时才会出现。

## 2. 关键负结果：`renamex_np(RENAME_EXCL)` 不可用

Darwin 提供 `renamex_np(from, to, flags)`，其中 `RENAME_EXCL = 0x1` 的文档语义是
"目标已存在则失败"。本机实测：

| flags | rc | errno | 目标最终内容 | 临时文件 |
| --- | --- | --- | --- | --- |
| `RENAME_EXCL` (0x1) | **0** | 0 | **`MINE`（原 `INTRUDER` 被覆盖）** | 已消失 |
| `RENAME_SWAP` (0x2) | 0 | 0 | `MINE` | 仍存在（交换生效） |
| 无 flag (0x0) | 0 | 0 | `MINE` | 已消失 |
| `link(tmp, target)` | **−1** | **17 EEXIST** | **`INTRUDER` 保持不变** | 仍存在 |

即：**`RENAME_EXCL` 在这台机器上退化成普通 rename，静默覆盖已有目标**。若按"看起来更正规"
选它，V18 会变成上线后才发现的数据丢失。故选 `link()+unlink()`，并在正式实现里加一条
回归断言：对已存在目标发布必须返回 `AlreadyExists` 且目标 hash 不变。

## 3. 双写屏障与边界断言（探针全部通过）

`atomic_publish.rs` 共 22 条断言，结果为 0 失败：

| 场景 | 断言 | 结果 |
| --- | --- | --- |
| 目标不存在 | 发布成功、内容正确、临时文件清理 | PASS |
| 目标已存在 | 返回 `AlreadyExists`，已有目标字节不变 | PASS |
| 失败方 | 不删除自身以外的文件（保留自己的临时文件） | PASS |
| **双写屏障** | 两线程用 `Barrier` 同时抢同一目标名：**恰好一个成功、一个被拒** | PASS |
| 竞态成片 | 成内容是某一个写入方的完整字节，不是混合内容 | PASS |
| **迟到目标** | `link` 路径：检查之后出现的竞争者文件不被覆盖，内容保持原样 | PASS |
| 对照组 | `!exists()` + `rename`：发布"成功"，**迟到文件被静默覆盖** → 该路径禁用 | PASS（证明对照有效） |
| 目标名是原片**软链** | 拒绝发布，原片字节不变 | PASS |
| 目标名是原片**硬链** | 拒绝发布，原片字节不变 | PASS |
| 大小写别名（APFS 不敏感卷） | `out.png` 已存在时发布 `Out.PNG` → 拒绝，且不被覆盖 | PASS |
| 不可写目录 | `create_new` 直接失败，不退化成别处写入 | PASS |

对照组里那条"检查后覆盖"和"迟到目标"的对照，是这条红线唯一能被证明的方式：
**发布是检查之后不可分割的一步**，任何 `exists()` 判断都不能作为发布前置条件。

## 4. 可支持目标目录边界（须在 4.5 落实）

| 边界 | 结论 | 处理 |
| --- | --- | --- |
| 同目录临时文件 | 必须（`link` 不能跨卷） | 临时名与目标同父目录，带任务令牌前缀便于按任务清理 |
| 跨卷／符号链接到别的卷 | `link` 返回 `EXDEV` | 明确失败，绝不退化成"复制到别处再改名" |
| 网络卷（SMB/NFS） | 本机无挂载可测，`link` 语义由服务端决定 | **未证实**：正式实现须在打开目录时判定文件系统类型或对 `EXDEV/EPERM` 明确报错，不宣称已支持 |
| 大小写不敏感 APFS | 已验证能拦住别名 | 判据要同时按大小写不敏感方式比较，不只比字符串 |
| 大小写敏感卷（可选格式化） | 未测 | 记为环境边界，V18 报告注明"支持清单未覆盖" |
| 目录 fsync | **std 没有目录同步 API** | 已知缺口：极端掉电下"link 已落盘"可能弱于预期。要么在 io 层加一处受审的 `fsync(dirfd)`（需要 unsafe/`libc`），要么在设计里把保证写成"进程强杀安全、断电不保证"。按设计"不承诺断电恢复"，本切片先记录并在 1.6 定稿 |
| 进程强杀 | 可能留下带任务令牌的临时文件，没有成片名 | 按任务清理；不清理他人文件 |

## 5. 交给 4.5 的结论

- 发布原语：`create_new → write → sync_all → hard_link → remove_file`，
  取消截止点 = `hard_link` 成功。
- 禁用清单：`exists()+rename`、`rename(...)` 无条件覆盖、`renamex_np(RENAME_EXCL)`。
- 必测项：目标已存在、软链、硬链、大小写别名、双写竞态、迟到目标、不可写目录、`EXDEV`。
- 待决项：目录同步的实现口径（受审 unsafe vs 明确弱化保证），需在 1.6 定稿后随 4.5 落地。
