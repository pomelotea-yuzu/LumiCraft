# 02 · SQLite 绑定核验与选型记录（任务 1.1）

日期：2026-12-03。环境：macOS 27.2 (Darwin, arm64)、rustc 1.99.1、cargo 1.99.1。
结论：**采用 `rusqlite` + `bundled`，锁定版本见下表；传递许可全部与仓库的 MIT 政策兼容。**

## 1. 本次真正新增的包

`git diff Cargo.lock` 里净新增 6 个包（其余 `libc`/`cc`/`serde`/`smallvec` 等在本次之前
就已存在于锁文件，不是新增面）：

| 包 | 锁定版本 | 清单声明的许可 | 与 MIT 兼容 | 说明 |
| --- | --- | --- | --- | --- |
| `rusqlite` | 0.43.0 | `MIT` | 是 | SQLite 的安全 Rust 绑定 |
| `libsqlite3-sys` | 0.40.0 | `MIT` | 是 | FFI 层，`bundled` 时内含 SQLite 合并源码 |
| `fallible-iterator` | 0.3.0 | `MIT/Apache-2.0` | 是 | rusqlite 行迭代器 |
| `fallible-streaming-iterator` | 0.1.9 | `MIT/Apache-2.0` | 是 | 流式取值 |
| `fs2` | 0.4.3 | `MIT/Apache-2.0` | 是 | 安全 `flock` 封装（工作区 `unsafe_code = deny`） |
| `vcpkg` | 0.2.15 | `MIT/Apache-2.0` | 是 | `libsqlite3-sys` 的构建期探测依赖，`bundled` 路径不参与链接 |

SQLite 本体：`libsqlite3-sys-0.40.0/sqlite3/sqlite3.c`，`SQLITE_VERSION = "3.54.1"`，
**public domain**（SQLite 官方声明无许可证约束），因此不构成"引入与 MIT 不兼容的依赖"。
`libsqlite3-sys/LICENSE` 与 `rusqlite/LICENSE` 均为 MIT 原文，已随包分发。

核验方式：直接读锁定版本的 `Cargo.toml` 的 `license` 字段与分发包内的 `LICENSE` 文件，
而不是只看网页描述：

```bash
grep -m1 '^license' ~/.cargo/registry/src/*/rusqlite-0.43.0/Cargo.toml
grep -m1 '^license' ~/.cargo/registry/src/*/libsqlite3-sys-0.40.0/Cargo.toml
grep -m1 'define SQLITE_VERSION ' ~/.cargo/registry/src/*/libsqlite3-sys-0.40.0/sqlite3/sqlite3.h
```

## 2. 依赖声明（为什么这么写）

```toml
# crates/lumicraft-service/Cargo.toml
rusqlite = { version = "0.43.0", default-features = false, features = ["bundled"] }
fs2 = "0.4.3"
```

- `default-features = false`：只关掉与本项目无关的可选面（默认特性只额外要求
  `min_sqlite_version_3_45_3`，关掉它不会改变 bundled 的源码版本）；不启用
  `functions`/`chrono`/`serde_json` 之类的胶水特性，减少传递依赖面。
- `bundled`：**不用系统 SQLite**。macOS 系统库的版本随系统升级漂移，而存档语义必须跨
  系统版本可复现；自带源码由 `cc` 编译，产物自包含，也便于把"提交即落盘"的
  `synchronous = FULL` 行为钉在同一份 SQLite 实现上。

## 3. 备选方案与否决理由

| 方案 | 否决理由 |
| --- | --- |
| 原子写的 JSON 单文件 | 无法把"身份＋修订＋文档"三件事放进同一次条件写；迟到写覆盖新值与半截记录都无法在类型上排除（设计 §2 要求可验证） |
| 链接系统 SQLite（`libsqlite3-sys` 非 bundled） | 版本随系统漂移，且 macOS 未来可能移除；构建可复现性差 |
| `sqlite-wasm-rs` / 纯 Rust 存储（redb、sled、`sqlite3` 其他绑定） | 要么绑定 wasm 运行时，要么不提供 SQL 事务与 `BEGIN IMMEDIATE` 语义；C04 需要的正是"事务 + 条件更新零行可判别" |
| 每照片一个 sidecar 文件 | 直接违反"不写原片目录"的红线（proposal 交付项），且换图/重开时无法原子地跨记录比较修订 |

## 4. 构建核验（macOS 真机构建，不是纸面推断）

```bash
cargo build -p lumicraft-service          # 编译 bundled SQLite C 源，exit 0
cargo clippy --workspace --all-targets -- -D warnings
./scripts/check.sh                        # hygiene + fmt + clippy + test，all gates: ok
```

`bundled` 需要 C 工具链：本机由 `cc` 调用系统 clang 完成，构建无警告、无失败。
CI 的 Ubuntu 分支不构建桌面壳，但 `lumicraft-service` 属于可移植 crates——**注意**：
本模块的平台相关处只有 `std::os::unix`（`flock`、`OsStr` 原生字节），Linux 可编译；
macOS 才是验收目标（D14/D16），非 macOS 只作编译面，不作为通过证据。

## 5. 表结构与不变量（`user_version = 1`）

```sql
CREATE TABLE photo_edit (
  photo_id INTEGER PRIMARY KEY,
  source_path BLOB NOT NULL,           -- 规范路径的原生字节，非有损显示字符串
  source_sha256 TEXT NOT NULL COLLATE NOCASE,
  revision INTEGER NOT NULL CHECK (revision > 0),
  document_schema INTEGER NOT NULL,
  image_versions TEXT NOT NULL,        -- 四个版本标记，与 core::ImageVersions 同构
  document TEXT NOT NULL,              -- typed JSON（见 01 文档）
  updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX photo_edit_source ON photo_edit (source_path, source_sha256);
```

- 规范路径 + SHA-256 唯一；**大小或时间戳不得代替摘要**；
- `revision > 0`：会话基线（修订 0）在类型上就进不了库；
- `journal_mode = WAL` + `synchronous = FULL`：提交返回即落盘，"提交后强杀恢复完整 B"
  依赖这一条（证据见 [04](04-archive-and-save-queue-implementation.md) 的跨进程测试）；
- 锁：`workspace.lock` 上的 `flock(LOCK_EX | LOCK_NB)`，覆盖"开档→初始化→写入→关闭"
  整个生命周期；锁文件**不删除**，强杀由内核回收；不看 PID、不看"文件是否存在"；
- 缓存目录与数据库分离（本模块只在应用数据目录写 `lumicraft.edits.sqlite3*` 与锁文件）。
