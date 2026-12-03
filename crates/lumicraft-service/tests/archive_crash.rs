//! 存档的崩溃窗口与双进程取证（任务 1.3，对应 W03）。
//!
//! 全部用**真实进程**：子进程通过 `archive-child` 在事务里写完数据后停在未提交点，
//! 父进程观察到信号文件才 `kill -9`。这样"崩溃在哪一步"是被观察到的事实，而不是
//! 靠 sleep 猜时序。三个结论各自独立取证：
//! 1. 已写未提交被强杀 ⇒ 恢复上一版完整记录；
//! 2. 提交之后被强杀 ⇒ 恢复这一版完整记录（`synchronous = FULL` 的职责）；
//! 3. 第二个进程 ⇒ 拒绝打开可写工作区，且完全不改动数据库。

use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lumicraft_service::archive::{Archive, Lookup, SourceBinding, TxBarrier};
use lumicraft_service::{Domain, EditDocument, ImageVersions, ParamKey, ParamValue, SourceKind};

const CHILD: &str = env!("CARGO_BIN_EXE_archive_child");

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("lumicraft-crash-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn versions() -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: Some("1".into()),
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.to_string(),
    }
}

fn document(ev: f32) -> EditDocument {
    let mut doc = EditDocument::baseline();
    doc.global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(ev),
            SourceKind::Raw,
        )
        .unwrap();
    doc
}

fn hex_path(path: &Path) -> String {
    let mut out = String::with_capacity(path.as_os_str().as_bytes().len() * 2);
    for byte in path.as_os_str().as_bytes() {
        write!(out, "{byte:02x}").unwrap();
    }
    out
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

/// 启动子进程去写一版；`release` 表示父进程随后放行提交。
fn spawn_writer(
    dir: &Path,
    source: &Path,
    sha: &str,
    revision: u64,
    ev: f32,
    release: bool,
) -> std::process::Child {
    let mut cmd = Command::new(CHILD);
    cmd.arg("write")
        .arg(dir)
        .arg(hex_path(source))
        .arg(sha)
        .arg(revision.to_string())
        .arg(ev.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if release {
        cmd.arg("release");
    }
    cmd.spawn().expect("子进程启动")
}

#[test]
fn killed_inside_transaction_restores_the_previous_revision() {
    let dir = workdir("uncommitted");
    let source = dir.join("photo.NEF");
    std::fs::write(&source, b"raw-bytes").unwrap();
    let binding = SourceBinding::new(source.canonicalize().unwrap(), "a".repeat(64));

    // A：先完整落一版
    {
        let archive = Archive::open(&dir).unwrap();
        archive
            .save(&binding, 1, &document(1.0), &versions())
            .unwrap();
    }

    // B：子进程写完但没提交就被强杀
    let barrier = TxBarrier::at(&dir);
    let mut child = spawn_writer(
        &dir,
        &binding.canonical_path,
        &binding.sha256,
        2,
        4.0,
        false,
    );
    assert!(
        wait_until(|| barrier.is_inside_transaction(), Duration::from_secs(10)),
        "必须进入已写未提交窗口"
    );
    let _ = child.kill();
    let _ = child.wait();

    let archive = Archive::open(&dir).unwrap();
    let stored = archive.stored_revision(&binding).unwrap();
    assert_eq!(stored, Some(1), "未提交的那版不得留下");
    let record = match archive
        .lookup(&binding, SourceKind::Raw, (100, 100))
        .unwrap()
    {
        Lookup::Matched(record) => record,
        other => panic!("必须读回完整 A: {other:?}"),
    };
    assert_eq!(record.revision, 1);
    assert_eq!(
        record
            .document
            .global
            .f32(&ParamKey::new(Domain::Exposure, "ev")),
        1.0,
        "恢复的必须是 A 的内容而不是 B"
    );
    assert_eq!(archive.record_count().unwrap(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn killed_after_commit_recovers_the_committed_revision() {
    let dir = workdir("committed");
    let source = dir.join("photo.NEF");
    std::fs::write(&source, b"raw-bytes").unwrap();
    let binding = SourceBinding::new(source.canonicalize().unwrap(), "b".repeat(64));
    {
        let archive = Archive::open(&dir).unwrap();
        archive
            .save(&binding, 1, &document(1.0), &versions())
            .unwrap();
    }
    let barrier = TxBarrier::at(&dir);
    let mut child = spawn_writer(&dir, &binding.canonical_path, &binding.sha256, 2, 4.0, true);
    assert!(wait_until(
        || barrier.is_inside_transaction(),
        Duration::from_secs(10)
    ));
    barrier.release().unwrap();
    assert!(
        wait_until(|| barrier.is_committed(), Duration::from_secs(10)),
        "提交必须完成（synchronous=FULL 后才落信号）"
    );
    let _ = child.kill();
    let _ = child.wait();

    let archive = Archive::open(&dir).unwrap();
    assert_eq!(archive.stored_revision(&binding).unwrap(), Some(2));
    let record = match archive
        .lookup(&binding, SourceKind::Raw, (100, 100))
        .unwrap()
    {
        Lookup::Matched(record) => record,
        other => panic!("提交后强杀必须恢复完整 B: {other:?}"),
    };
    assert_eq!(
        record
            .document
            .global
            .f32(&ParamKey::new(Domain::Exposure, "ev")),
        4.0
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn second_process_is_refused_without_touching_the_database() {
    let dir = workdir("twoproc");
    let source = dir.join("photo.NEF");
    std::fs::write(&source, b"raw-bytes").unwrap();
    let binding = SourceBinding::new(source.canonicalize().unwrap(), "c".repeat(64));
    let holder = Archive::open(&dir).unwrap();
    holder
        .save(&binding, 3, &document(2.0), &versions())
        .unwrap();
    let db = holder.db_path().to_path_buf();
    let before = std::fs::read(&db).unwrap();

    let out = Command::new(CHILD)
        .arg("probe")
        .arg(&dir)
        .output()
        .expect("第二个进程启动");
    assert!(
        out.status.success(),
        "第二进程必须明确拒绝而不是崩在库里: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"busy\n", "拒绝原因必须是锁被占用");
    // 拒绝方完全不写库：数据库文件字节不变
    assert_eq!(std::fs::read(&db).unwrap(), before);

    // 持锁方释放后，同一个目录可以重新被打开（模拟强杀后重开）
    drop(holder);
    let reopened = Archive::open(&dir).unwrap();
    assert_eq!(reopened.stored_revision(&binding).unwrap(), Some(3));
    drop(reopened);
    let again = Archive::open(&dir).unwrap();
    assert_eq!(again.record_count().unwrap(), 1);
    std::fs::remove_dir_all(&dir).ok();
}
