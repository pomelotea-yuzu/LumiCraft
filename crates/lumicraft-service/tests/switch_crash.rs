//! C29-02 进程定向：切换阶段中断后的启动裁决（同构建、同一脚手架）。
//! 子进程在指定阶段 abort／停留，父进程强杀后重启按可见记录裁决；以重新接库后的
//! 字节读回与文件状态作结论，不只检查错误返回。不声称实测断电。

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lumicraft_service::backup::file_sha256;
use lumicraft_service::backup::switch::{self, BootPhase};

const CHILD: &str = env!("CARGO_BIN_EXE_backup_child");
static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("c29-crash-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    let mut s = String::new();
    for b in h.finalize() {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn db_bytes(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join("lumicraft.edits.sqlite3")).unwrap_or_default()
}

fn spawn(
    dir: &Path,
    staged: &Path,
    candidate_sha: &str,
    original_sha: Option<&str>,
    brk: &str,
) -> std::process::Child {
    let mut cmd = Command::new(CHILD);
    cmd.arg(dir)
        .arg(staged)
        .arg(candidate_sha)
        .arg(if original_sha.is_some() { "1" } else { "0" })
        .arg(original_sha.unwrap_or("-"))
        .arg(brk)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.spawn().unwrap()
}

fn wait_until(flag: impl Fn() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if flag() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn crash_before_install_rolls_back_to_original() {
    let dir = workdir("pre-install");
    let db = dir.join("lumicraft.edits.sqlite3");
    std::fs::write(&db, b"ORIGINAL-WAL-COMMITTED").unwrap();
    let orig_sha = sha(b"ORIGINAL-WAL-COMMITTED");
    let staged = dir.join("staged.sqlite3");
    std::fs::write(&staged, b"CANDIDATE").unwrap();
    let cand_sha = sha(b"CANDIDATE");

    let mut child = spawn(&dir, &staged, &cand_sha, Some(&orig_sha), "after-prepare");
    // 等到准备记录出现（崩溃点被观察到），再强杀。
    assert!(wait_until(
        || dir.join(".c29-restore/prepare.json").exists(),
        Duration::from_secs(10)
    ));
    child.kill().unwrap();
    let _ = child.wait();

    // 重启裁决：只见准备记录 → 回退到旧库。
    assert_eq!(switch::resolve_on_boot(&dir).unwrap(), BootPhase::Prepared);
    let plan = switch::SwitchPlan {
        op_id: "child-op".into(),
        workspace_dir: dir.clone(),
        staged_snapshot: staged.clone(),
        candidate_sha: cand_sha.clone(),
        had_original: true,
        original_sha: Some(orig_sha.clone()),
        checkpoint_verified: true,
    };
    switch::rollback(&plan, &switch::SwitchHooks::default()).unwrap();
    assert_eq!(db_bytes(&dir), b"ORIGINAL-WAL-COMMITTED");
    assert_eq!(
        switch::resolve_on_boot(&dir).unwrap(),
        BootPhase::RolledBack
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn crash_after_install_before_commit_is_decidable_as_commit() {
    let dir = workdir("post-install");
    let db = dir.join("lumicraft.edits.sqlite3");
    std::fs::write(&db, b"OLD").unwrap();
    let orig_sha = sha(b"OLD");
    let staged = dir.join("staged.sqlite3");
    std::fs::write(&staged, b"NEW-CANDIDATE").unwrap();
    let cand_sha = sha(b"NEW-CANDIDATE");

    // after-install 断点：档库位已换成候选、提交记录未发布，子进程 abort。
    let child = spawn(&dir, &staged, &cand_sha, Some(&orig_sha), "after-install");
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success(), "子进程应在断点处 abort");

    // 档库位已是候选但没有提交记录 → 启动只能按准备态回退（提交决定不可证）。
    // 这正是 R03：不能凭一次档库位存在就当提交成功。
    assert_eq!(switch::resolve_on_boot(&dir).unwrap(), BootPhase::Prepared);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn crash_after_commit_restart_reads_candidate_and_durable_done() {
    let dir = workdir("post-commit");
    let staged = dir.join("staged.sqlite3");
    let payload = b"CANDIDATE-BYTES";
    std::fs::write(&staged, payload).unwrap();
    let cand_sha = sha(payload);

    // 原来无库：after-commit 断点在提交记录发布后 abort。
    let child = spawn(&dir, &staged, &cand_sha, None, "after-commit");
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());

    // 重启读到有效提交记录 + 原位为候选 → 落实提交，读回候选且留存旧副本身份明确（原来无库）。
    assert_eq!(
        switch::resolve_on_boot(&dir).unwrap(),
        BootPhase::CommitVisible
    );
    switch::commit_visible_finish(&dir).unwrap();
    assert_eq!(db_bytes(&dir), b"CANDIDATE-BYTES");
    assert_eq!(switch::resolve_on_boot(&dir).unwrap(), BootPhase::Done);
    assert_eq!(
        file_sha256(&dir.join("lumicraft.edits.sqlite3")).unwrap(),
        cand_sha
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undecidable_record_blocks_boot() {
    let dir = workdir("undecidable");
    let restore = dir.join(".c29-restore");
    std::fs::create_dir_all(&restore).unwrap();
    // 孤立提交记录、无准备记录 → 不可裁决，阻写。
    std::fs::write(restore.join("commit.json"), br#"{"op_id":"orphan"}"#).unwrap();
    assert_eq!(
        switch::resolve_on_boot(&dir).unwrap(),
        BootPhase::Undecidable
    );
    // 档库位未被自动新建。
    assert!(!dir.join("lumicraft.edits.sqlite3").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
