//! C29 · 可回退整库切换与启动判定（D4／R02／R03）。
//!
//! 调用方保证：已在同一个 `workspace.lock` guard 下排空写入、checkpoint 实际完成、
//! 显式关闭所有 SQLite 连接，并把 guard 连续交接到本模块直到安全退出。本模块只做文件
//! 事务，不碰连接，也不碰素材目录与发布账本。
//!
//! 文件角色（都在档库位的私有父目录下）：
//! - `original.sqlite3`：旧库留存副本（原来无库时不存在，由记录的 `had_original` 标记）；
//! - `candidate.sqlite3`：候选留存件，与安装件**不同 inode**；
//! - `install.sqlite3`：安装件，同卷原子替换到档库位；
//! - 阶段记录 `prepare`／`commit`／`done`／`rollback`：单槽、原子换名发布、同步父目录。
//!
//! 启动在共同持锁入口按可见记录与档库位摘要裁决；记录损坏、操作 ID 不符或 I/O 无法
//! 裁决时阻写并保全双方，绝不自动新建空库或报成功。

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::BackupError;
use super::format::hex_digest;

const RESTORE_DIR: &str = ".c29-restore";
/// V3-02/R2：已落定操作的独立归档目录前缀。与活动目录同卷，整体原子换名。
const SETTLED_DIR_PREFIX: &str = ".c29-restore-settled-";
const PREPARE_FILE: &str = "prepare.json";
const COMMIT_FILE: &str = "commit.json";
const DONE_FILE: &str = "done.json";
const ROLLBACK_FILE: &str = "rollback.json";
const ORIGINAL_FILE: &str = "original.sqlite3";
const CANDIDATE_FILE: &str = "candidate.sqlite3";
const INSTALL_FILE: &str = "install.sqlite3";
const COPY_BUF: usize = 64 * 1024;

/// 一次切换的输入。档库位 = `workspace_dir` 下的 DB 文件；所有文件角色由此目录派生。
#[derive(Debug, Clone)]
pub struct SwitchPlan {
    pub op_id: String,
    /// 档库所在目录（含锁文件），不是应用数据根。
    pub workspace_dir: PathBuf,
    /// 校验通过的私有暂存快照（来自候选预检）。
    pub staged_snapshot: PathBuf,
    pub candidate_sha: String,
    /// 切换前档库确有可保存的旧库；`original_sha` 为其摘要。
    pub had_original: bool,
    pub original_sha: Option<String>,
    /// 调用方已确认 WAL checkpoint 实际完成且连接全关。
    pub checkpoint_verified: bool,
}

/// 同进程可注入的中断点。生产路径全为 `None`；子进程脚手架用它模拟阶段强杀与同步失败。
/// 命中即 `abort()`，由外层重启后从记录裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breakpoint {
    /// 准备记录已落、安装尚未发生。
    AfterPrepare,
    /// 档库位已换成候选、提交记录尚未发布。
    AfterInstall,
    /// 提交文件已换名可见，但父目录同步尚未完成（待裁决窗口）。
    CommitBeforeSync,
    /// 提交可证、尚未回报成功。
    AfterCommit,
    /// 回退文件已装回、完成记录尚未发布。
    AfterRollbackInstall,
}

#[derive(Debug, Clone, Default)]
pub struct SwitchHooks {
    pub break_at: Option<Breakpoint>,
    /// 让 `sync_dir` 在该阶段返回失败（模拟目录同步失败后的待裁决）。
    pub fail_sync_at: Option<Breakpoint>,
}

/// 切换结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchOutcome {
    /// 候选已提交并交接可写。
    Committed,
    /// 已回退到旧库（或原来无库）。
    RolledBack,
    /// 提交决定可见但同步结果不明：不回退、不接库，等待重启裁决。
    PendingDecision,
}

/// 启动裁决结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootPhase {
    /// 没有进行中的切换，正常接库。
    None,
    /// 只见到有效准备记录：档库位仍是旧库或候选，按身份回退。
    Prepared,
    /// 提交决定可见、未交接：档库位确为候选时落实提交。
    CommitVisible,
    /// 交接完成：正常接库（档库位已是新库）。
    Done,
    /// 回退完成：正常接库（档库位已是旧库）。
    RolledBack,
    /// 记录损坏／角色不符／无法裁决：阻写并保全。
    Undecidable,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct PrepareRecord {
    op_id: String,
    candidate_sha: String,
    had_original: bool,
    original_sha: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct IdRecord {
    op_id: String,
}

fn restore_dir(plan: &SwitchPlan) -> PathBuf {
    plan.workspace_dir.join(RESTORE_DIR)
}

fn db_path(plan: &SwitchPlan) -> PathBuf {
    plan.workspace_dir.join(crate::archive::DB_FILE_NAME)
}

fn wal_paths(plan: &SwitchPlan) -> (PathBuf, PathBuf) {
    let db = db_path(plan);
    let wal = PathBuf::from(format!("{}-wal", db.to_string_lossy()));
    let shm = PathBuf::from(format!("{}-shm", db.to_string_lossy()));
    (wal, shm)
}

fn maybe_break(hooks: &SwitchHooks, point: Breakpoint) {
    if hooks.break_at == Some(point) {
        std::process::abort();
    }
}

fn sync_dir_guarded(dir: &Path, hooks: &SwitchHooks, point: Breakpoint) -> Result<(), BackupError> {
    if hooks.fail_sync_at == Some(point) {
        return Err(BackupError::Undecidable("sync_failed"));
    }
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| BackupError::Undecidable("sync_failed"))
}

/// 把字节原子写到同目录目标：写唯一临时、同步文件、换名、同步父目录。
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), BackupError> {
    let parent = path.parent().ok_or(BackupError::Io("no_parent"))?;
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().unwrap_or_default().to_string_lossy()
    ));
    let _ = std::fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|_| BackupError::Io("record_create"))?;
    f.write_all(bytes)
        .map_err(|_| BackupError::Io("record_write"))?;
    f.sync_all().map_err(|_| BackupError::Io("record_sync"))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|_| BackupError::Io("record_rename"))?;
    File::open(parent)
        .and_then(|d| d.sync_all())
        .map_err(|_| BackupError::Undecidable("record_dir_sync"))?;
    Ok(())
}

/// 流式复制并算摘要；`forbid_same_inode` 时确认目标与来源不是同一 inode。
fn copy_digest(src: &Path, dst: &Path, forbid_same_inode: bool) -> Result<String, BackupError> {
    use std::os::unix::fs::MetadataExt;
    let mut input = File::open(src).map_err(|_| BackupError::Io("copy_open_src"))?;
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|_| BackupError::Io("copy_create_dst"))?;
    if forbid_same_inode {
        let si = input
            .metadata()
            .map_err(|_| BackupError::Io("copy_meta_src"))?;
        let di = out
            .metadata()
            .map_err(|_| BackupError::Io("copy_meta_dst"))?;
        if si.ino() == di.ino() {
            return Err(BackupError::Io("copy_same_inode"));
        }
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; COPY_BUF];
    loop {
        let n = input
            .read(&mut buf)
            .map_err(|_| BackupError::Io("copy_read"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|_| BackupError::Io("copy_write"))?;
    }
    out.sync_all().map_err(|_| BackupError::Io("copy_sync"))?;
    Ok(hex_digest(hasher.finalize()))
}

fn sha_of(path: &Path) -> Result<String, BackupError> {
    let mut input = File::open(path).map_err(|_| BackupError::Io("sha_open"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; COPY_BUF];
    loop {
        let n = input
            .read(&mut buf)
            .map_err(|_| BackupError::Io("sha_read"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_digest(hasher.finalize()))
}

/// 阶段 1 · 准备：持久化旧副本与候选留存／安装件（各自独立文件），核对摘要，
/// 先同步文件与目录再原子发布准备记录。失败或空间不足不切换。
///
/// # Errors
///
/// 文件／空间／摘要异常返回 [`BackupError`]。
pub fn prepare(plan: &SwitchPlan) -> Result<(), BackupError> {
    if !plan.checkpoint_verified {
        return Err(BackupError::Unsettled("checkpoint"));
    }
    let dir = restore_dir(plan);
    std::fs::create_dir_all(&dir).map_err(|_| BackupError::Io("restore_dir"))?;
    if dir.join(PREPARE_FILE).exists() || dir.join(COMMIT_FILE).exists() {
        return Err(BackupError::Undecidable("op_in_progress"));
    }

    // 候选留存件与安装件各自独立文件，绝不共用 inode。
    let retained = dir.join(CANDIDATE_FILE);
    let install = dir.join(INSTALL_FILE);
    let _ = std::fs::remove_file(&retained);
    let _ = std::fs::remove_file(&install);
    let retained_sha = copy_digest(&plan.staged_snapshot, &retained, true)?;
    if !retained_sha.eq_ignore_ascii_case(&plan.candidate_sha) {
        return Err(BackupError::Rejected("candidate_digest"));
    }
    let install_sha = copy_digest(&retained, &install, true)?;
    if !install_sha.eq_ignore_ascii_case(&plan.candidate_sha) {
        return Err(BackupError::Rejected("install_digest"));
    }

    let mut original_sha = String::new();
    if plan.had_original {
        let original = dir.join(ORIGINAL_FILE);
        let _ = std::fs::remove_file(&original);
        let sha = copy_digest(&db_path(plan), &original, true)?;
        if plan
            .original_sha
            .as_deref()
            .is_some_and(|want| !sha.eq_ignore_ascii_case(want))
        {
            return Err(BackupError::Rejected("original_digest"));
        }
        original_sha = sha;
    }

    let record = PrepareRecord {
        op_id: plan.op_id.clone(),
        candidate_sha: plan.candidate_sha.clone(),
        had_original: plan.had_original,
        original_sha,
    };
    let bytes = serde_json::to_vec(&record).map_err(|_| BackupError::Io("record_encode"))?;
    atomic_write(&dir.join(PREPARE_FILE), &bytes)?;
    sync_dir_guarded(&dir, &SwitchHooks::default(), Breakpoint::AfterPrepare)?;
    Ok(())
}

/// 阶段 2 · 安装：确认档库位仍是旧身份，删已 checkpoint 的旧旁文件，同卷原子换入候选，
/// 同步档库位与目录，再发布可校验的提交记录。提交同步结果不明时返回 [`SwitchOutcome::PendingDecision`]。
///
/// # Errors
///
/// 档库位身份不符、记录损坏或 I/O 异常返回 [`BackupError`]。
pub fn install(plan: &SwitchPlan, hooks: &SwitchHooks) -> Result<SwitchOutcome, BackupError> {
    let dir = restore_dir(plan);
    let record = read_prepare(&dir, &plan.op_id)?;
    let install = dir.join(INSTALL_FILE);
    if sha_of(&install)? != record.candidate_sha {
        return Err(BackupError::Undecidable("install_tampered"));
    }
    // 原位身份必须是旧库（或原来无库）；否则拒绝，防止覆盖后来写入。
    let db = db_path(plan);
    if db.exists() {
        if !record.had_original {
            return Err(BackupError::Undecidable("unexpected_db"));
        }
        if sha_of(&db)? != record.original_sha {
            return Err(BackupError::Undecidable("db_changed"));
        }
    } else if record.had_original {
        return Err(BackupError::Undecidable("db_missing"));
    }
    if commit_file_exists(&dir) {
        return Ok(SwitchOutcome::PendingDecision);
    }

    let (wal, shm) = wal_paths(plan);
    let _ = std::fs::remove_file(&wal);
    let _ = std::fs::remove_file(&shm);
    std::fs::rename(&install, &db).map_err(|_| BackupError::Io("install_rename"))?;
    sync_dir_guarded(&plan.workspace_dir, hooks, Breakpoint::AfterInstall)?;
    if sha_of(&db)? != record.candidate_sha {
        return Err(BackupError::Undecidable("install_identity"));
    }
    maybe_break(hooks, Breakpoint::AfterInstall);

    // 提交记录：先换名可见，再同步父目录；同步失败停在待裁决，不盲目回退。
    let commit = serde_json::to_vec(&IdRecord {
        op_id: plan.op_id.clone(),
    })
    .map_err(|_| BackupError::Io("commit_encode"))?;
    atomic_write(&dir.join(COMMIT_FILE), &commit)?;
    maybe_break(hooks, Breakpoint::CommitBeforeSync);
    if sync_dir_guarded(&dir, hooks, Breakpoint::CommitBeforeSync).is_err() {
        return Ok(SwitchOutcome::PendingDecision);
    }
    maybe_break(hooks, Breakpoint::AfterCommit);
    Ok(SwitchOutcome::Committed)
}

fn commit_file_exists(dir: &Path) -> bool {
    dir.join(COMMIT_FILE).exists()
}

/// 阶段 3 · 交接完成：发布 `done`，此后允许生产接库，后续写入可改变库摘要。
///
/// # Errors
///
/// 准备记录缺失、无提交记录或写记录失败。
pub fn finish(plan: &SwitchPlan) -> Result<(), BackupError> {
    let dir = restore_dir(plan);
    let _ = read_prepare(&dir, &plan.op_id)?;
    if !dir.join(COMMIT_FILE).exists() {
        return Err(BackupError::Undecidable("no_commit"));
    }
    let bytes = serde_json::to_vec(&IdRecord {
        op_id: plan.op_id.clone(),
    })
    .map_err(|_| BackupError::Io("done_encode"))?;
    atomic_write(&dir.join(DONE_FILE), &bytes)
}

/// 阶段 3 的回退分支：在档库位已换成候选且旧副本可验时，用旧副本原子装回（原来无库则撤走
/// 候选），同步档库位与目录后发布回退完成记录。可重复调用，幂等。
///
/// # Errors
///
/// 记录损坏、旧副本不符或同步／写记录失败。
pub fn rollback(plan: &SwitchPlan, hooks: &SwitchHooks) -> Result<(), BackupError> {
    let dir = restore_dir(plan);
    let record = read_prepare(&dir, &plan.op_id)?;
    if dir.join(ROLLBACK_FILE).exists() {
        return Ok(());
    }
    let db = db_path(plan);
    if record.had_original {
        let original = dir.join(ORIGINAL_FILE);
        if sha_of(&original)? != record.original_sha {
            return Err(BackupError::Undecidable("original_tampered"));
        }
        let (wal, shm) = wal_paths(plan);
        let _ = std::fs::remove_file(&wal);
        let _ = std::fs::remove_file(&shm);
        if db.exists() {
            std::fs::remove_file(&db).map_err(|_| BackupError::Io("rollback_remove"))?;
        }
        std::fs::rename(&original, &db).map_err(|_| BackupError::Io("rollback_rename"))?;
        sync_dir_guarded(&plan.workspace_dir, hooks, Breakpoint::AfterRollbackInstall)?;
        if sha_of(&db)? != record.original_sha {
            return Err(BackupError::Undecidable("rollback_identity"));
        }
    } else if db.exists() {
        std::fs::remove_file(&db).map_err(|_| BackupError::Io("rollback_remove_new"))?;
        let (wal, shm) = wal_paths(plan);
        let _ = std::fs::remove_file(&wal);
        let _ = std::fs::remove_file(&shm);
        sync_dir_guarded(&plan.workspace_dir, hooks, Breakpoint::AfterRollbackInstall)?;
    }
    maybe_break(hooks, Breakpoint::AfterRollbackInstall);
    let bytes = serde_json::to_vec(&IdRecord {
        op_id: plan.op_id.clone(),
    })
    .map_err(|_| BackupError::Io("rollback_encode"))?;
    atomic_write(&dir.join(ROLLBACK_FILE), &bytes)
}

/// 启动在共同持锁入口调用：只依据可见记录与档库位摘要裁决，不执行任何 DDL。
/// 返回裁决阶段；`Prepared`／`CommitVisible` 由调用方分别调用 [`rollback`]／落实提交。
///
/// # Errors
///
/// 记录损坏或无法核对摘要返回 [`BackupError::Undecidable`]。
pub fn resolve_on_boot(workspace_dir: &Path) -> Result<BootPhase, BackupError> {
    let dir = workspace_dir.join(RESTORE_DIR);
    if !dir.exists() {
        return Ok(BootPhase::None);
    }
    let has = |f: &str| dir.join(f).exists();
    let prepare_exists = has(PREPARE_FILE);
    let commit_exists = has(COMMIT_FILE);
    let done_exists = has(DONE_FILE);
    let rollback_exists = has(ROLLBACK_FILE);

    if !prepare_exists {
        // 没有任何准备记录的孤立提交／完成记录都是不可判定，绝不接库。
        if commit_exists || done_exists || rollback_exists {
            return Ok(BootPhase::Undecidable);
        }
        return Ok(BootPhase::None);
    }
    let prepare: PrepareRecord =
        match serde_json::from_slice(&std::fs::read(dir.join(PREPARE_FILE)).unwrap_or_default()) {
            Ok(rec) => rec,
            Err(_) => return Ok(BootPhase::Undecidable),
        };

    // 交叉记录必须同一操作 ID，且 done/rollback 不能同时出现。
    if done_exists && rollback_exists {
        return Ok(BootPhase::Undecidable);
    }
    let check_id = |f: &str| -> Result<(), BackupError> {
        let rec: IdRecord = serde_json::from_slice(
            &std::fs::read(dir.join(f)).map_err(|_| BackupError::Undecidable("read_record"))?,
        )
        .map_err(|_| BackupError::Undecidable("parse_record"))?;
        if rec.op_id != prepare.op_id {
            return Err(BackupError::Undecidable("op_mismatch"));
        }
        Ok(())
    };
    if (commit_exists && check_id(COMMIT_FILE).is_err())
        || (done_exists && check_id(DONE_FILE).is_err())
        || (rollback_exists && check_id(ROLLBACK_FILE).is_err())
    {
        return Ok(BootPhase::Undecidable);
    }

    let db = workspace_dir.join(crate::archive::DB_FILE_NAME);
    if done_exists {
        return Ok(BootPhase::Done);
    }
    if rollback_exists {
        return Ok(BootPhase::RolledBack);
    }
    if commit_exists {
        // 提交决定可见：只有档库位确为候选才落实提交，否则无法裁决。
        if db.exists() && sha_of(&db)? == prepare.candidate_sha {
            return Ok(BootPhase::CommitVisible);
        }
        return Ok(BootPhase::Undecidable);
    }
    // 只见准备记录：按档库位身份决定回退路径。
    if db.exists() {
        let sha = sha_of(&db)?;
        if prepare.had_original && sha == prepare.original_sha {
            return Ok(BootPhase::Prepared);
        }
        if sha == prepare.candidate_sha && dir.join(ORIGINAL_FILE).exists() {
            return Ok(BootPhase::Prepared);
        }
    } else if !prepare.had_original {
        return Ok(BootPhase::Prepared);
    }
    Ok(BootPhase::Undecidable)
}

/// 重启后落实「提交可见」决定：确认档库位为候选并同步，再写 `done`。
///
/// # Errors
///
/// 记录损坏、档库位身份不符或同步／写记录失败。
pub fn commit_visible_finish(workspace_dir: &Path) -> Result<(), BackupError> {
    let dir = workspace_dir.join(RESTORE_DIR);
    let prepare: PrepareRecord = serde_json::from_slice(
        &std::fs::read(dir.join(PREPARE_FILE))
            .map_err(|_| BackupError::Undecidable("read_prepare"))?,
    )
    .map_err(|_| BackupError::Undecidable("parse_prepare"))?;
    let db = workspace_dir.join(crate::archive::DB_FILE_NAME);
    if !db.exists() || sha_of(&db)? != prepare.candidate_sha {
        return Err(BackupError::Undecidable("commit_identity"));
    }
    File::open(workspace_dir)
        .and_then(|d| d.sync_all())
        .map_err(|_| BackupError::Undecidable("commit_sync"))?;
    atomic_write(
        &dir.join(DONE_FILE),
        &serde_json::to_vec(&IdRecord {
            op_id: prepare.op_id,
        })
        .map_err(|_| BackupError::Io("done_encode"))?,
    )
}

/// V3-02/R2 · 读取已落定操作的编号，供启动裁决确认后归档。未落定时返回 `None`。
#[must_use]
pub fn settled_op_id(workspace_dir: &Path) -> Option<String> {
    let dir = workspace_dir.join(RESTORE_DIR);
    let record_path = [DONE_FILE, ROLLBACK_FILE]
        .iter()
        .map(|f| dir.join(f))
        .find(|path| path.exists())?;
    let rec: IdRecord = serde_json::from_slice(&std::fs::read(record_path).ok()?).ok()?;
    Some(rec.op_id)
}

/// V4-02 · 从落盘准备记录重建回退／交接计划（调用方持有工作区锁）。
/// 记录缺失或损坏返回 `None`，由启动裁决按不可判定处理。
#[must_use]
pub fn plan_from_prepare(workspace_dir: &Path) -> Option<SwitchPlan> {
    let dir = workspace_dir.join(RESTORE_DIR);
    let rec: PrepareRecord =
        serde_json::from_slice(&std::fs::read(dir.join(PREPARE_FILE)).ok()?).ok()?;
    Some(SwitchPlan {
        op_id: rec.op_id,
        workspace_dir: workspace_dir.to_path_buf(),
        staged_snapshot: dir.join(CANDIDATE_FILE),
        candidate_sha: rec.candidate_sha,
        had_original: rec.had_original,
        original_sha: rec.had_original.then_some(rec.original_sha),
        checkpoint_verified: true,
    })
}

/// V4-02 · 仅在尚未尝试安装时撤走本次准备与回退件：核对准备记录归属，且不得已有
/// 提交／完成／回退记录；撤走后同步工作区目录。重复调用幂等。
///
/// # Errors
///
/// 记录已进入提交／完成／回退或操作号不符时返回 [`BackupError::Undecidable`]。
pub fn abort_prepared(workspace_dir: &Path, op_id: &str) -> Result<(), BackupError> {
    let dir = workspace_dir.join(RESTORE_DIR);
    if !dir.exists() {
        return Ok(());
    }
    let settled = [COMMIT_FILE, DONE_FILE, ROLLBACK_FILE]
        .iter()
        .any(|file| dir.join(file).exists());
    if settled {
        return Err(BackupError::Undecidable("op_in_progress"));
    }
    if dir.join(PREPARE_FILE).exists() {
        let _rec = read_prepare(&dir, op_id)?;
    }
    std::fs::remove_dir_all(&dir).map_err(|_| BackupError::Io("abort_remove"))?;
    File::open(workspace_dir)
        .and_then(|handle| handle.sync_all())
        .map_err(|_| BackupError::Undecidable("abort_sync"))?;
    Ok(())
}

/// V3-02/R2 · 交接完成后把已落定的整库切换目录**整体原子移出**活动位，让下一次
/// 升级／恢复能重新建准备记录；独立的升级前副本不在这里删除。
///
/// 只在核对了终态记录（`done`／`rollback`）与本次操作编号一致后移动，防止误把
/// 未决或换选的操作目录搬走；目标同卷、原先不存在。可重复调用（已移走即成功）。
///
/// # Errors
///
/// 记录损坏、操作 ID 不符或同卷换名失败时返回错误。
pub fn archive_settled(workspace_dir: &Path, op_id: &str) -> Result<(), BackupError> {
    let dir = workspace_dir.join(RESTORE_DIR);
    if !dir.exists() {
        return Ok(());
    }
    let done = dir.join(DONE_FILE);
    let rollback = dir.join(ROLLBACK_FILE);
    let record_path = if done.exists() {
        done
    } else if rollback.exists() {
        rollback
    } else {
        // 只有准备／提交记录说明尚未落定，不能搬走。
        return Ok(());
    };
    let settled_id: IdRecord = serde_json::from_slice(
        &std::fs::read(&record_path).map_err(|_| BackupError::Undecidable("archive_read"))?,
    )
    .map_err(|_| BackupError::Undecidable("archive_parse"))?;
    if settled_id.op_id != op_id {
        return Err(BackupError::Undecidable("archive_op_mismatch"));
    }
    let target = workspace_dir.join(format!("{SETTLED_DIR_PREFIX}{op_id}"));
    if target.exists() {
        return Ok(());
    }
    std::fs::rename(&dir, &target).map_err(|_| BackupError::Io("archive_rename"))?;
    sync_dir_guarded(
        workspace_dir,
        &SwitchHooks::default(),
        Breakpoint::AfterCommit,
    )
}

/// # Errors
///
/// 记录损坏或操作 ID 不符。
fn read_prepare(dir: &Path, op_id: &str) -> Result<PrepareRecord, BackupError> {
    let rec: PrepareRecord = serde_json::from_slice(
        &std::fs::read(dir.join(PREPARE_FILE))
            .map_err(|_| BackupError::Undecidable("read_prepare"))?,
    )
    .map_err(|_| BackupError::Undecidable("parse_prepare"))?;
    if rec.op_id != op_id {
        return Err(BackupError::Undecidable("op_mismatch"));
    }
    Ok(rec)
}

/// 清理已落定且不再作为回退点的旧操作暂存。只动 `done`／`rollback` 记录拥有的目录，
/// 且由调用方传入确认的 `op_id`；恢复成功后的新回退点由下一次 `prepare` 建立。
pub fn cleanup_settled(workspace_dir: &Path, op_id: &str) {
    let dir = workspace_dir.join(RESTORE_DIR);
    let settled = [DONE_FILE, ROLLBACK_FILE]
        .iter()
        .any(|f| dir.join(f).exists());
    if !settled {
        return;
    }
    let done = dir.join(DONE_FILE);
    let record_path = if done.exists() {
        done
    } else {
        dir.join(ROLLBACK_FILE)
    };
    if let Ok(rec) =
        serde_json::from_slice::<IdRecord>(&std::fs::read(record_path).unwrap_or_default())
        && rec.op_id == op_id
    {
        for file in [
            PREPARE_FILE,
            COMMIT_FILE,
            DONE_FILE,
            ROLLBACK_FILE,
            ORIGINAL_FILE,
            CANDIDATE_FILE,
            INSTALL_FILE,
        ] {
            let _ = std::fs::remove_file(dir.join(file));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-c29-switch-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_staged(dir: &Path, bytes: &[u8]) -> (PathBuf, String) {
        let p = dir.join("staged.sqlite3");
        std::fs::write(&p, bytes).unwrap();
        let sha = sha_of(&p).unwrap();
        (p, sha)
    }

    fn make_plan(dir: &Path, staged: &Path, sha: &str, with_original: bool) -> SwitchPlan {
        let (orig_sha, had) = if with_original {
            let db = dir.join(crate::archive::DB_FILE_NAME);
            std::fs::write(&db, b"old database bytes").unwrap();
            (Some(sha_of(&db).unwrap()), true)
        } else {
            (None, false)
        };
        SwitchPlan {
            op_id: "op-1".into(),
            workspace_dir: dir.to_path_buf(),
            staged_snapshot: staged.to_path_buf(),
            candidate_sha: sha.to_string(),
            had_original: had,
            original_sha: orig_sha,
            checkpoint_verified: true,
        }
    }

    #[test]
    fn commit_path_is_durable_across_reboot() {
        let dir = temp("commit");
        let (staged, sha) = make_staged(&dir, b"new database bytes");
        let plan = make_plan(&dir, &staged, &sha, true);
        prepare(&plan).unwrap();
        assert_eq!(
            install(&plan, &SwitchHooks::default()).unwrap(),
            SwitchOutcome::Committed
        );
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::CommitVisible);
        commit_visible_finish(&dir).unwrap();
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::Done);
        assert_eq!(
            std::fs::read(dir.join(crate::archive::DB_FILE_NAME)).unwrap(),
            b"new database bytes"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rollback_restores_old_bytes_and_no_db_case() {
        let dir = temp("rollback");
        let (staged, sha) = make_staged(&dir, b"new database bytes");
        let plan = make_plan(&dir, &staged, &sha, true);
        prepare(&plan).unwrap();
        install(&plan, &SwitchHooks::default()).unwrap();
        // 模拟安装后、交接前决定回退。
        std::fs::remove_file(dir.join(RESTORE_DIR).join(COMMIT_FILE)).unwrap();
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::Prepared);
        rollback(&plan, &SwitchHooks::default()).unwrap();
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::RolledBack);
        assert_eq!(
            std::fs::read(dir.join(crate::archive::DB_FILE_NAME)).unwrap(),
            b"old database bytes"
        );
        std::fs::remove_dir_all(dir).unwrap();

        let dir2 = temp("nododb");
        let (staged_new, sha_new) = make_staged(&dir2, b"candidate only");
        let plan_new = make_plan(&dir2, &staged_new, &sha_new, false);
        prepare(&plan_new).unwrap();
        install(&plan_new, &SwitchHooks::default()).unwrap();
        std::fs::remove_file(dir2.join(RESTORE_DIR).join(COMMIT_FILE)).unwrap();
        rollback(&plan_new, &SwitchHooks::default()).unwrap();
        assert!(!dir2.join(crate::archive::DB_FILE_NAME).exists());
        std::fs::remove_dir_all(dir2).unwrap();
    }

    #[test]
    fn undecidable_records_block_without_touching_db() {
        let dir = temp("undecidable");
        let (staged, sha) = make_staged(&dir, b"candidate");
        let plan = make_plan(&dir, &staged, &sha, false);
        prepare(&plan).unwrap();
        // 伪造一个不同 op 的提交记录。
        atomic_write(
            &dir.join(RESTORE_DIR).join(COMMIT_FILE),
            &serde_json::to_vec(&IdRecord {
                op_id: "other".into(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::Undecidable);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settled_op_is_archived_and_a_fresh_op_can_start() {
        let dir = temp("archive");
        let (staged, sha) = make_staged(&dir, b"candidate");
        let plan = make_plan(&dir, &staged, &sha, true);
        prepare(&plan).unwrap();
        assert_eq!(
            install(&plan, &SwitchHooks::default()).unwrap(),
            SwitchOutcome::Committed
        );
        finish(&plan).unwrap();
        // R2：核对终态与 op 后整体移出，不能删掉升级前副本语义（这里只验目录搬家）。
        archive_settled(&dir, &plan.op_id).unwrap();
        assert!(!dir.join(RESTORE_DIR).exists());
        assert!(
            dir.join(format!("{SETTLED_DIR_PREFIX}{}", plan.op_id))
                .exists()
        );
        // 归档后 resolve 视为无进行中操作，可再开一次切换。
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::None);
        // 新操作基于当前档库位（已是 candidate）重新取身份。
        let (staged2, sha2) = make_staged(&dir, b"candidate-2");
        let new_db_sha = sha_of(&dir.join(crate::archive::DB_FILE_NAME)).unwrap();
        let plan2 = SwitchPlan {
            op_id: "op-2".into(),
            staged_snapshot: staged2,
            candidate_sha: sha2,
            original_sha: Some(new_db_sha),
            ..plan.clone()
        };
        prepare(&plan2).unwrap();
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::Prepared);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn undecided_op_is_not_archived() {
        let dir = temp("archive-undecided");
        let (staged, sha) = make_staged(&dir, b"candidate");
        let plan = make_plan(&dir, &staged, &sha, false);
        prepare(&plan).unwrap();
        // 只有准备记录，没有终态，不能搬走。
        archive_settled(&dir, &plan.op_id).unwrap();
        assert!(dir.join(RESTORE_DIR).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sync_failure_is_pending_not_rollback() {
        let dir = temp("pending");
        let (staged, sha) = make_staged(&dir, b"candidate");
        let plan = make_plan(&dir, &staged, &sha, false);
        prepare(&plan).unwrap();
        let hooks = SwitchHooks {
            fail_sync_at: Some(Breakpoint::CommitBeforeSync),
            ..SwitchHooks::default()
        };
        assert_eq!(
            install(&plan, &hooks).unwrap(),
            SwitchOutcome::PendingDecision
        );
        // 提交记录已可见且档库位是候选 ⇒ 重启落实提交，不回退。
        assert_eq!(resolve_on_boot(&dir).unwrap(), BootPhase::CommitVisible);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
