//! 独占临时文件、同步、原子不覆盖发布与按任务清理（任务 4.5）。
//!
//! 原语来自 [1.5 的探针](../../../../scripts/probes/atomic_publish.rs)，本机 22 条断言全过：
//!
//! ```text
//! create_new → write → sync_all → hard_link → remove_file
//! ```
//!
//! **发布是不可分割的最后一步**：任何先 `exists()` 再写的写法都被禁用——探针里那条对照组
//! 证明"`!exists()` + rename"会让迟到出现的竞争文件被静默覆盖。`renamex_np(RENAME_EXCL)`
//! 在本机退化成普通 rename，同样禁用。
//!
//! 取消截止点 = `hard_link` 成功。之后任何取消都不允许动成片。
//!
//! 保证范围按设计写死：**进程强杀安全，不承诺断电恢复**。std 没有目录同步 API，
//! `link` 落盘的强度不以掉电为前提。

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::error::{IoError, IoErrorCode, Stage};

/// 临时文件名的任务令牌前缀。清理时只认自己令牌开头的文件。
const TEMP_PREFIX: &str = ".lumicraft-";

/// 注入点：模拟编码／写入／同步／发布各环节失败。一次只注入一处，
/// 否则失败原因会被后一处盖掉，终态也就对不上号。
///
/// 只用于测试与诊断构建；产品正常路径传 [`Faults::None`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Faults {
    /// 不注入。
    #[default]
    None,
    /// 数据还没交给文件系统就失败（模拟编码失败）。
    BeforeWrite,
    /// 写入中途失败（模拟写满）。
    DuringWrite,
    /// `sync_all` 失败。
    OnSync,
    /// `hard_link` 之前放弃（模拟发布前崩溃）。
    BeforeLink,
}

/// 一次发布的终态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalState {
    /// 成片已就位。
    Published,
    /// 失败于某一阶段，目标位置没有被写过。
    Failed(&'static str),
    /// 在截止点之前被取消。
    Cancelled,
}

/// 终态记录器：**一次发布只能落一个终态**。
///
/// 重复记录是并发/重试里最难查的 bug（同一任务既报成功又报失败），所以这里不是约定
/// 而是类型：第二次写入返回错误，测试直接断言这一点。
#[derive(Debug, Default)]
pub struct OutcomeJournal {
    recorded: Option<TerminalState>,
}

impl OutcomeJournal {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// # Errors
    ///
    /// 已有终态时返回 `publish/commit_failed`，不改写既成事实。
    pub fn record(&mut self, state: TerminalState) -> Result<(), IoError> {
        if self.recorded.is_some() {
            return Err(IoError::with_note(
                Stage::Publish,
                IoErrorCode::CommitFailed,
                "终态已记录，不得改写",
            ));
        }
        self.recorded = Some(state);
        Ok(())
    }

    #[must_use]
    pub fn terminal(&self) -> Option<&TerminalState> {
        self.recorded.as_ref()
    }
}

/// 已暂存但未发布的成片。未走到 [`Self::publish`] 就丢弃时，临时文件被清掉。
/// 流式写入的计数与故障注入点：只写首块的一半就失败，模拟写满。
struct StreamSink<W: Write> {
    inner: W,
    written: u64,
    inject_failure: bool,
    failed_once: bool,
}

impl<W: Write> Write for StreamSink<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.inject_failure && !self.failed_once {
            self.failed_once = true;
            let half = data.len() / 2;
            self.inner.write_all(&data[..half])?;
            self.written += half as u64;
            return Err(std::io::Error::other("注入：写入中断"));
        }
        self.inner.write_all(data)?;
        self.written += data.len() as u64;
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[derive(Debug)]
struct DirStage {
    handle: std::sync::Arc<crate::dir_fs::DirHandle>,
    temp_name: String,
    target_name: String,
}

#[derive(Debug)]
pub struct Staged {
    tmp: PathBuf,
    target: PathBuf,
    /// 临时文件是否仍在（发布成功或已清理后为 false）。
    temp_present: bool,
    bytes: u64,
    /// V4-02：迁移出片的目录句柄模式（所有操作相对同一句柄）。
    dir_stage: Option<DirStage>,
}

impl Staged {
    /// 在目标**同一目录**里独占建临时文件。
    ///
    /// # Errors
    ///
    /// 目录不可写、同名冲突 → `publish/disk_write_failed`；目标与临时目录不同父目录
    /// → `publish/unsupported_volume`（`link` 不能跨卷）。
    pub fn stage(target: &Path, token: &str) -> Result<Self, IoError> {
        let dir = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = target
            .file_name()
            .ok_or_else(|| publish_error(IoErrorCode::DiskWriteFailed, "目标没有文件名"))?
            .to_string_lossy()
            .to_string();
        let tmp = dir.join(format!("{TEMP_PREFIX}{token}-{file_name}"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        let mut file = opts
            .open(&tmp)
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        file.flush()
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        Ok(Self {
            tmp,
            target: target.to_path_buf(),
            temp_present: true,
            bytes: 0,
            dir_stage: None,
        })
    }

    /// V4-02：在已核对的目录句柄里独占暂存。后续写入、原子无覆盖发布与清理全部相对
    /// 同一句柄执行，目标路径被替换也不会写到别的目录。
    ///
    /// # Errors
    ///
    /// 暂存文件已存在、句柄不可写或 IO 失败。
    pub fn stage_in_handle(
        handle: std::sync::Arc<crate::dir_fs::DirHandle>,
        file_name: &str,
        token: &str,
    ) -> Result<Self, IoError> {
        let token: String = token
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let temp_name = format!("{TEMP_PREFIX}{token}-{file_name}");
        let mut file = handle
            .create_new(&temp_name)
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        file.flush()
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        Ok(Self {
            tmp: handle.path().join(&temp_name),
            target: handle.path().join(file_name),
            temp_present: true,
            bytes: 0,
            dir_stage: Some(DirStage {
                handle,
                temp_name,
                target_name: file_name.to_string(),
            }),
        })
    }

    /// 当前暂存文件名（发布记录用）。
    #[must_use]
    pub fn staging_name(&self) -> String {
        match &self.dir_stage {
            Some(stage) => stage.temp_name.clone(),
            None => self
                .tmp
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default(),
        }
    }

    /// 暂存内容的全文件摘要与字节数（目录句柄模式下经句柄读取）。
    ///
    /// # Errors
    ///
    /// 暂存文件不可读或 IO 失败。
    pub fn digest_and_bytes(&self) -> Result<(String, u64), IoError> {
        use sha2::{Digest, Sha256};
        let mut file = match &self.dir_stage {
            Some(stage) => stage
                .handle
                .open_read(&stage.temp_name)
                .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?,
            None => std::fs::File::open(&self.tmp)
                .map_err(|_| publish_error(IoErrorCode::DiskWriteFailed, "暂存不可读"))?,
        };
        let mut buf = vec![0_u8; 64 * 1024];
        let mut hash = Sha256::new();
        let mut total = 0_u64;
        loop {
            let read = std::io::Read::read(&mut file, &mut buf)
                .map_err(|_| publish_error(IoErrorCode::DiskWriteFailed, "暂存读取失败"))?;
            if read == 0 {
                break;
            }
            hash.update(&buf[..read]);
            total += read as u64;
        }
        let mut hex = String::with_capacity(64);
        for byte in hash.finalize() {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
        }
        Ok((hex, total))
    }

    /// 写入并同步数据。同步失败按写盘失败处理，不进入发布。
    ///
    /// # Errors
    ///
    /// 注入的写失败 / 同步失败 / 实际 IO 错误。
    pub fn write(&mut self, data: &[u8], faults: &Faults) -> Result<(), IoError> {
        if matches!(faults, Faults::BeforeWrite) {
            return Err(publish_error(
                IoErrorCode::DiskWriteFailed,
                "注入：编码未完成",
            ));
        }
        let mut file = match &self.dir_stage {
            Some(stage) => stage
                .handle
                .open_write(&stage.temp_name)
                .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?,
            None => std::fs::OpenOptions::new()
                .write(true)
                .open(&self.tmp)
                .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?,
        };
        let half = data.len() / 2;
        if matches!(faults, Faults::DuringWrite) {
            // 只写一半就失败：留下的必须是临时文件里的半截数据，绝不能出现在目标名上
            file.write_all(&data[..half])
                .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
            return Err(publish_error(
                IoErrorCode::DiskWriteFailed,
                "注入：写入中断",
            ));
        }
        file.write_all(data)
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        file.flush()
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        if matches!(faults, Faults::OnSync) {
            return Err(publish_error(
                IoErrorCode::DiskWriteFailed,
                "注入：同步失败",
            ));
        }
        file.sync_all()
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        self.bytes = data.len() as u64;
        Ok(())
    }

    #[must_use]
    pub fn temp_path(&self) -> &Path {
        &self.tmp
    }

    #[must_use]
    pub fn target_path(&self) -> &Path {
        &self.target
    }

    /// 流式写入：`produce` 直接写临时文件，适合逐带编码的大图。
    ///
    /// 注入语义与 [`Self::write`] 相同：`BeforeWrite` 在产生任何字节前失败，
    /// `DuringWrite` 写入首个数据块的一半后失败，`OnSync` 在完整写入后失败；
    /// 失败一律只留下临时文件，由取消／清理路径回收。
    ///
    /// # Errors
    ///
    /// 注入的写失败／同步失败或实际 IO 错误。
    pub fn write_with<F>(&mut self, faults: &Faults, produce: F) -> Result<u64, IoError>
    where
        F: FnOnce(&mut dyn Write) -> Result<(), IoError>,
    {
        if matches!(faults, Faults::BeforeWrite) {
            return Err(publish_error(
                IoErrorCode::DiskWriteFailed,
                "注入：编码未完成",
            ));
        }
        let file = match &self.dir_stage {
            Some(stage) => stage
                .handle
                .open_write(&stage.temp_name)
                .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?,
            None => std::fs::OpenOptions::new()
                .write(true)
                .open(&self.tmp)
                .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?,
        };
        let mut sink = StreamSink {
            inner: BufWriter::new(file),
            written: 0,
            inject_failure: matches!(faults, Faults::DuringWrite),
            failed_once: false,
        };
        if let Err(error) = produce(&mut sink) {
            if sink.failed_once {
                return Err(publish_error(
                    IoErrorCode::DiskWriteFailed,
                    "注入：写入中断",
                ));
            }
            return Err(error);
        }
        sink.flush()
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        if matches!(faults, Faults::OnSync) {
            return Err(publish_error(
                IoErrorCode::DiskWriteFailed,
                "注入：同步失败",
            ));
        }
        sink.inner
            .get_ref()
            .sync_all()
            .map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
        self.bytes = sink.written;
        Ok(self.bytes)
    }

    /// 原子发布：`hard_link(临时 → 目标)` 然后删临时。目标已存在即失败且**不覆盖**。
    ///
    /// # Errors
    ///
    /// 目标已存在（含软链／硬链／大小写别名）→ `publish/target_exists`；
    /// 跨卷／网络卷 → `publish/unsupported_volume`；其它 → `publish/commit_failed`。
    pub fn publish(
        mut self,
        faults: &Faults,
        journal: &mut OutcomeJournal,
    ) -> Result<u64, IoError> {
        if matches!(faults, Faults::BeforeLink) {
            let e = publish_error(IoErrorCode::CommitFailed, "注入：发布前放弃");
            let _ = journal.record(TerminalState::Failed("before_link"));
            self.cleanup_temp();
            return Err(e);
        }
        let link_result = match &self.dir_stage {
            Some(stage) => stage
                .handle
                .link_exclusive(&stage.temp_name, &stage.target_name),
            None => std::fs::hard_link(&self.tmp, &self.target),
        };
        if let Err(e) = link_result {
            let code = link_error_code(&e);
            let err = classify(&e, code);
            let _ = journal.record(TerminalState::Failed(err.stage_code()));
            // 失败方不得删别人的文件，但自己的临时文件要收掉
            self.cleanup_temp();
            return Err(err);
        }
        // link 成功 = 截止点：此后取消不得删除成片，只清自己的临时名
        self.temp_present = false;
        match &self.dir_stage {
            Some(stage) => {
                let _ = stage.handle.unlink(&stage.temp_name);
                let _ = stage.handle.sync();
            }
            None => {
                let _ = std::fs::remove_file(&self.tmp);
            }
        }
        let bytes = self.bytes;
        journal.record(TerminalState::Published)?;
        Ok(bytes)
    }

    /// 截止点之前的取消：清临时文件，目标位置从未被写过。
    ///
    /// # Errors
    ///
    /// 终态已被记录时返回 `publish/commit_failed`。
    pub fn cancel(mut self, journal: &mut OutcomeJournal) -> Result<(), IoError> {
        self.cleanup_temp();
        journal.record(TerminalState::Cancelled)
    }

    /// 截止点之后的取消请求：成片必须留下，且终态不被改写。
    ///
    /// 返回已记录的终态，供调用方判断"太晚了"。
    #[must_use]
    pub fn cancel_after_publish(journal: &OutcomeJournal) -> Option<&TerminalState> {
        journal.terminal()
    }

    fn cleanup_temp(&mut self) {
        if self.temp_present {
            match &self.dir_stage {
                Some(stage) => {
                    let _ = stage.handle.unlink(&stage.temp_name);
                }
                None => {
                    let _ = std::fs::remove_file(&self.tmp);
                }
            }
            self.temp_present = false;
        }
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // 任何没走到 publish/cancel 的路径都不留临时文件
        self.cleanup_temp();
    }
}

/// 按任务令牌清理残留临时文件。**只删自己令牌前缀的文件**，不碰任何别的任务或用户文件。
///
/// 进程被强杀时可能留下带令牌的临时名而没有成片，这里就是那一步的补偿。
///
/// # Errors
///
/// 目录不可读时返回 `publish` 阶段的稳定码。
pub fn cleanup_task_temps(dir: &Path, token: &str) -> Result<usize, IoError> {
    let pattern = format!("{TEMP_PREFIX}{token}-");
    let entries = std::fs::read_dir(dir).map_err(|e| classify(&e, IoErrorCode::DiskWriteFailed))?;
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&pattern)
            && entry.path().is_file()
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

/// 与 `std::io::ErrorKind` 无关的原始错误码映射（macOS）。
/// macOS 的跨卷错误码。`link` 跨卷必然报它。
const EXDEV: i32 = 18;
/// 网络卷上常见的操作不允许。
const EPERM: i32 = 1;

impl IoError {
    /// 给终态记录用的短标识（不含路径）。
    #[must_use]
    fn stage_code(&self) -> &'static str {
        self.code().as_str()
    }
}

/// `link` 失败的分类。与 `classify` 分开是有意的：
/// 同一个 `EPERM` 在 `open()` 上是"目录不可写"，在 `link()` 上则是卷不支持该操作
/// （网络卷与跨卷符号链接的常见返回值），不能共用一套判据。
fn link_error_code(err: &std::io::Error) -> IoErrorCode {
    if matches!(err.kind(), std::io::ErrorKind::AlreadyExists) {
        return IoErrorCode::TargetExists;
    }
    if matches!(err.raw_os_error(), Some(EXDEV | EPERM)) {
        return IoErrorCode::UnsupportedVolume;
    }
    IoErrorCode::CommitFailed
}

fn publish_error(code: IoErrorCode, note: &'static str) -> IoError {
    IoError::with_note(Stage::Publish, code, note)
}

pub(crate) fn classify(err: &std::io::Error, fallback: IoErrorCode) -> IoError {
    match err.kind() {
        std::io::ErrorKind::NotFound => publish_error(IoErrorCode::NotFound, "目标目录不存在"),
        std::io::ErrorKind::PermissionDenied => {
            publish_error(IoErrorCode::Permission, "目录不可写")
        }
        std::io::ErrorKind::AlreadyExists => {
            publish_error(IoErrorCode::TargetExists, "目标名已被占用")
        }
        _ if matches!(err.raw_os_error(), Some(EXDEV | EPERM)) => {
            publish_error(IoErrorCode::UnsupportedVolume, "跨卷或不受支持的卷")
        }
        _ => publish_error(fallback, "写盘失败"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    use std::os::unix::fs::PermissionsExt;

    fn dir(tag: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("lumicraft-publish-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    const DATA: &[u8] = b"complete-file-bytes-not-a-prefix";

    #[test]
    fn publishes_and_leaves_no_temporary() {
        let d = dir("ok");
        let target = d.join("out.png");
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&target, "t1").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        assert!(staged.temp_path().exists(), "发布前临时文件应在");
        let written = staged.publish(&Faults::None, &mut journal).unwrap();
        assert_eq!(written, DATA.len() as u64);
        assert_eq!(std::fs::read(&target).unwrap(), DATA);
        assert_eq!(journal.terminal(), Some(&TerminalState::Published));
        assert!(
            std::fs::read_dir(&d).unwrap().count() == 1,
            "不应留下临时文件"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn streaming_write_publishes_and_injects_failures_before_the_target_name() {
        let d = dir("stream");
        let target = d.join("out.png");
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&target, "s1").unwrap();
        let written = staged
            .write_with(&Faults::None, |writer| {
                writer.write_all(b"abc").map_err(|_| {
                    crate::error::IoError::new(Stage::Encode, IoErrorCode::EncodeFailed)
                })?;
                writer.write_all(b"def").map_err(|_| {
                    crate::error::IoError::new(Stage::Encode, IoErrorCode::EncodeFailed)
                })
            })
            .unwrap();
        assert_eq!(written, 6);
        staged.publish(&Faults::None, &mut journal).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"abcdef");

        for faults in [Faults::BeforeWrite, Faults::DuringWrite, Faults::OnSync] {
            let target = d.join(format!("fail-{faults:?}.png"));
            let mut staged = Staged::stage(&target, "s2").unwrap();
            let e = staged
                .write_with(&faults, |writer| {
                    writer.write_all(&[7u8; 64]).map_err(|_| {
                        crate::error::IoError::new(Stage::Encode, IoErrorCode::EncodeFailed)
                    })
                })
                .unwrap_err();
            assert_eq!(e.stage(), Stage::Publish, "{faults:?} 应报写盘失败: {e}");
            let mut journal = OutcomeJournal::new();
            staged.cancel(&mut journal).unwrap();
            assert!(!target.exists(), "{faults:?} 不得留下目标名");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn existing_target_is_never_overwritten() {
        let d = dir("exists");
        let target = d.join("out.png");
        std::fs::write(&target, b"OLD-COMPLETED-FILE").unwrap();
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&target, "t2").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        let e = staged.publish(&Faults::None, &mut journal).unwrap_err();
        assert_eq!(e.stage(), Stage::Publish);
        assert_eq!(e.code(), IoErrorCode::TargetExists, "实际 {e}");
        assert_eq!(std::fs::read(&target).unwrap(), b"OLD-COMPLETED-FILE");
        assert!(matches!(journal.terminal(), Some(TerminalState::Failed(_))));
        assert_eq!(
            std::fs::read_dir(&d).unwrap().count(),
            1,
            "失败方不得留临时文件"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn late_arriving_target_survives_the_publish() {
        // 探针里那条"检查之后出现竞争者"的场景：这里在暂存与发布之间建目标名
        let d = dir("late");
        let target = d.join("out.png");
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&target, "t3").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        std::fs::write(&target, b"DELAY-COMPETITOR").unwrap();
        assert!(staged.publish(&Faults::None, &mut journal).is_err());
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"DELAY-COMPETITOR",
            "迟到目标被覆盖了"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn concurrent_publish_has_exactly_one_winner() {
        // 双写屏障：两线程抢同一目标名，必须恰好一个成功
        let d = dir("race");
        let target = d.join("out.png");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let results: std::sync::Arc<std::sync::Mutex<Vec<bool>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        for (i, payload) in [
            (0u8, b"AAAA-winners-payload".to_vec()),
            (1, b"BBBB-losers-payload".to_vec()),
        ] {
            let target = target.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            let results = std::sync::Arc::clone(&results);
            std::thread::spawn(move || {
                let mut journal = OutcomeJournal::new();
                let mut staged = Staged::stage(&target, &format!("race{i}")).unwrap();
                staged.write(&payload, &Faults::None).unwrap();
                barrier.wait();
                let ok = staged.publish(&Faults::None, &mut journal).is_ok();
                results.lock().unwrap().push(ok);
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        let wins = results.lock().unwrap();
        assert_eq!(
            wins.iter().filter(|w| **w).count(),
            1,
            "两个写入方都成功了：{wins:?}"
        );
        assert_eq!(wins.len(), 2);
        let final_bytes = std::fs::read(&target).unwrap();
        assert!(
            final_bytes == b"AAAA-winners-payload".as_slice()
                || final_bytes == b"BBBB-losers-payload".as_slice(),
            "成片是混合内容：{final_bytes:?}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn injected_failures_leave_no_partial_or_old_file() {
        // 编码失败／写满／同步失败／发布前放弃：目标位置一次都不该出现
        for faults in [
            Faults::BeforeWrite,
            Faults::DuringWrite,
            Faults::OnSync,
            Faults::BeforeLink,
        ] {
            let d = dir("fault");
            let target = d.join("out.png");
            let original = d.join("original.NEF");
            std::fs::write(&original, b"ORIGINAL-RAW-BYTES").unwrap();
            let mut journal = OutcomeJournal::new();
            let mut staged = Staged::stage(&target, "t4").unwrap();
            let wrote = staged.write(DATA, &faults);
            if wrote.is_ok() {
                let e = staged.publish(&faults, &mut journal);
                assert!(e.is_err(), "注入的发布失败没生效");
            } else {
                drop(staged);
                journal.record(TerminalState::Failed("write")).unwrap();
            }
            assert!(!target.exists(), "失败路径上出现了成片：{faults:?}");
            assert_eq!(std::fs::read(&original).unwrap(), b"ORIGINAL-RAW-BYTES");
            assert_eq!(
                std::fs::read_dir(&d).unwrap().count(),
                1,
                "失败后仍留着临时文件：{faults:?}"
            );
            assert!(journal.terminal().is_some(), "失败必须落一个终态");
            std::fs::remove_dir_all(&d).ok();
        }
    }

    #[test]
    fn terminal_state_is_recorded_exactly_once() {
        let mut journal = OutcomeJournal::new();
        journal.record(TerminalState::Published).unwrap();
        let e = journal
            .record(TerminalState::Cancelled)
            .expect_err("终态不得被改写第二次");
        assert_eq!(e.code(), IoErrorCode::CommitFailed);
        assert_eq!(journal.terminal(), Some(&TerminalState::Published));
    }

    #[test]
    fn cancel_before_deadline_removes_temp_and_keeps_target_absent() {
        let d = dir("cancel");
        let target = d.join("out.png");
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&target, "t5").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        staged.cancel(&mut journal).unwrap();
        assert!(!target.exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        assert_eq!(journal.terminal(), Some(&TerminalState::Cancelled));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn cancel_after_deadline_cannot_remove_the_completed_file() {
        // 发布是取消截止点：链路走到 publish 之后再喊取消，成片必须留下
        let d = dir("deadline");
        let target = d.join("out.png");
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&target, "t6").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        staged.publish(&Faults::None, &mut journal).unwrap();
        let late = OutcomeJournal::default();
        assert_eq!(
            Staged::cancel_after_publish(&journal),
            Some(&TerminalState::Published)
        );
        assert!(target.exists(), "截止点之后的取消把成片删了");
        assert!(late.terminal().is_none());
        assert_eq!(journal.terminal(), Some(&TerminalState::Published));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn symlinked_and_hardlinked_target_names_are_refused() {
        // 目标名指向原片（软链或硬链）时不得发布：原片字节必须一字不动
        let d = dir("alias");
        let original = d.join("original.NEF");
        std::fs::write(&original, b"PRECIOUS-ORIGINAL").unwrap();
        let link = d.join("out.png");
        std::os::unix::fs::symlink(&original, &link).unwrap();
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&link, "t7").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        assert!(staged.publish(&Faults::None, &mut journal).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"PRECIOUS-ORIGINAL");
        std::fs::remove_dir_all(&d).ok();

        let d = dir("hardlink");
        let original = d.join("original.NEF");
        std::fs::write(&original, b"PRECIOUS-ORIGINAL").unwrap();
        let hard = d.join("out.png");
        std::fs::hard_link(&original, &hard).unwrap();
        let mut journal = OutcomeJournal::new();
        let mut staged = Staged::stage(&hard, "t8").unwrap();
        staged.write(DATA, &Faults::None).unwrap();
        assert!(staged.publish(&Faults::None, &mut journal).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"PRECIOUS-ORIGINAL");
        std::fs::remove_dir_all(&d).ok();
    }

    /// 同一个目录里两个只差大小写的名字是否指向同一个文件（APFS 默认折叠，ext4 不折叠）。
    #[cfg(unix)]
    fn folds_case(lower: &Path, other: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(lower), std::fs::metadata(other)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }

    /// 以 root 运行时权限位挡不住写入（CI 容器就是 root），据此放宽为"能否真的写进去"。
    fn effective_uid_is_root() -> bool {
        std::process::Command::new("id")
            .arg("-u")
            .output()
            .is_ok_and(|o| o.stdout == b"0\n")
    }

    #[test]
    fn case_alias_never_overwrites_existing_bytes() {
        // APFS 等折叠大小写的文件系统上，out.png 已存在时发布 Out.PNG 必须被拒；
        // 区分大小写的文件系统（Linux ext4）上它们本就是两个文件，此时要保证的不变量是
        // "这次发布不许改动既有文件的字节"。两种情形都做真断言，不靠跳过蒙过去。
        let d = dir("case");
        let existing = d.join("out.png");
        std::fs::write(&existing, b"LOWER-CASE-ORIGINAL").unwrap();
        let alias = d.join("Out.PNG");
        let folded = folds_case(&existing, &alias);
        let mut journal = OutcomeJournal::new();
        // 有些文件系统会直接拒绝同名创建，同样是正确结果
        let Ok(mut staged) = Staged::stage(&alias, "t9") else {
            std::fs::remove_dir_all(&d).ok();
            return;
        };
        staged.write(DATA, &Faults::None).unwrap();
        let published = staged.publish(&Faults::None, &mut journal);
        if folded {
            assert!(published.is_err(), "大小写别名被当成新文件覆盖了");
        } else {
            assert!(
                published.is_ok(),
                "不折叠大小写的文件系统上 Out.PNG 是新目标，不该报错: {published:?}"
            );
        }
        assert_eq!(std::fs::read(&existing).unwrap(), b"LOWER-CASE-ORIGINAL");
        std::fs::remove_dir_all(&d).ok();
    }

    /// 入场失败的另一种"写不出临时文件"：目标的父路径不是目录。
    /// 与权限位无关，因此 root 也一样成立——`unwritable_directory_fails_at_staging`
    /// 在容器里退化成这一种判据，先由本用例在任意权限下钉住错误阶段与错误码。
    #[test]
    fn non_directory_parent_fails_at_staging() {
        let d = dir("notdir");
        let blocker = d.join("not-a-dir");
        std::fs::write(&blocker, b"x").unwrap();
        let e =
            Staged::stage(&blocker.join("out.png"), "t10b").expect_err("父路径不是目录必须报错");
        assert_eq!(e.stage(), Stage::Publish);
        assert!(
            matches!(
                e.code(),
                IoErrorCode::DiskWriteFailed | IoErrorCode::Permission | IoErrorCode::NotFound
            ),
            "实际错误 {e:?}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn unwritable_directory_fails_at_staging() {
        let d = dir("ro");
        let ro = d.join("locked");
        std::fs::create_dir(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
        if effective_uid_is_root() {
            // root 绕过权限位：换成对 root 同样成立的"这一处写不出临时文件"——
            // 目标的父路径不是目录。不变量不变：必须在入场（stage）阶段就失败，
            // 不得留下临时文件，更不得进入发布。
            let blocker = ro.join("not-a-dir");
            std::fs::write(&blocker, b"x").unwrap();
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
            let e = Staged::stage(&blocker.join("out.png"), "t10")
                .expect_err("父路径不是目录时必须在入场就失败");
            assert_eq!(e.stage(), Stage::Publish);
            assert!(
                matches!(
                    e.code(),
                    IoErrorCode::DiskWriteFailed | IoErrorCode::Permission | IoErrorCode::NotFound
                ),
                "实际错误 {e:?}"
            );
            std::fs::remove_dir_all(&d).ok();
            return;
        }
        let e = Staged::stage(&ro.join("out.png"), "t10").expect_err("不可写目录必须报错");
        assert_eq!(e.stage(), Stage::Publish);
        assert!(matches!(
            e.code(),
            IoErrorCode::DiskWriteFailed | IoErrorCode::Permission
        ));
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn cleanup_only_touches_this_tasks_temps() {
        let d = dir("clean");
        let mine = d.join(format!("{TEMP_PREFIX}mine-out.png"));
        let theirs = d.join(format!("{TEMP_PREFIX}theirs-out.png"));
        let done = d.join("out.png");
        for f in [&mine, &theirs, &done] {
            std::fs::write(f, b"x").unwrap();
        }
        let removed = cleanup_task_temps(&d, "mine").unwrap();
        assert_eq!(removed, 1);
        assert!(!mine.exists());
        assert!(theirs.exists(), "不得清理别人的临时文件");
        assert!(done.exists(), "不得清理成片");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn temp_name_always_lives_next_to_the_target() {
        // 结构性事实：临时名建在目标的父目录里，所以 link 永远在同卷同目录。
        // 跨卷不是靠运行期判断拦的，而是压根构造不出跨卷的 link
        let d = dir("same");
        let sub = d.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        for target in [d.join("out.png"), sub.join("nested.png")] {
            let staged = Staged::stage(&target, "t11").unwrap();
            assert_eq!(
                staged.target_path().parent(),
                staged.temp_path().parent(),
                "临时文件必须与目标同目录"
            );
            assert!(staged.temp_path().exists(), "暂存应已独占建出临时文件");
            let temp = staged.temp_path().to_path_buf();
            drop(staged);
            assert!(!temp.exists(), "丢弃后不得留下临时文件");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn link_failures_are_classified_by_what_they_actually_mean() {
        // link 与 open 的错误必须分开判：同一个 EPERM，在 open() 上是"目录不可写"，
        // 在 link() 上是"这个卷不支持"（网络卷与跨卷符号链接的常见返回值）
        for raw in [EXDEV, EPERM] {
            let err = std::io::Error::from_raw_os_error(raw);
            assert_eq!(
                link_error_code(&err),
                IoErrorCode::UnsupportedVolume,
                "errno {raw} 应判成不受支持的卷"
            );
            // 而 open 路径上同样的 EPERM 仍按权限报，不冒充卷问题
            let via_open = classify(&err, IoErrorCode::DiskWriteFailed);
            if raw == EPERM {
                assert_eq!(via_open.code(), IoErrorCode::Permission);
            } else {
                assert_eq!(via_open.code(), IoErrorCode::UnsupportedVolume);
            }
        }
        assert_eq!(
            link_error_code(&std::io::Error::from(std::io::ErrorKind::AlreadyExists)),
            IoErrorCode::TargetExists
        );
        assert_eq!(
            link_error_code(&std::io::Error::from_raw_os_error(28)),
            IoErrorCode::CommitFailed,
            "写满一类的其它错误应落 commit_failed 而不是被吞掉"
        );
    }

    #[test]
    fn staging_errors_keep_their_own_classification() {
        let perm = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            classify(&perm, IoErrorCode::CommitFailed).code(),
            IoErrorCode::Permission
        );
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(
            classify(&gone, IoErrorCode::CommitFailed).code(),
            IoErrorCode::NotFound
        );
        let exists = std::io::Error::from(std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            classify(&exists, IoErrorCode::CommitFailed).code(),
            IoErrorCode::TargetExists
        );
        let other = std::io::Error::from_raw_os_error(28);
        assert_eq!(
            classify(&other, IoErrorCode::DiskWriteFailed).code(),
            IoErrorCode::DiskWriteFailed
        );
    }
}
