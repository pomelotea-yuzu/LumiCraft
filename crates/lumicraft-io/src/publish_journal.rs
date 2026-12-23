//! C32 D4 · 跨重启可核对的本机发布记录。
//!
//! 只记录事实，不恢复任务：发布前持久写 [`意图`](PublishIntent)，链接成功后写
//! [`已发布`](PublishSettlement::Published)、明确失败/取消写 [`未发布`](PublishSettlement::NotPublished)。
//! 进程在链接前后退出时，意图没有终态即"待核对"；没有终态且已无在途发布者才开放核对。
//!
//! 记录写在**应用数据根**下的私有目录，不进诊断日志，不写私人内容到回执之外。
//! 目标只读核对用同一文件的限长摘要与长度；不跟随符号链接、不修改目标、不删无关文件。
//! 不承诺断电恢复，也不提供跨重启队列续跑。

#![allow(
    clippy::manual_let_else,
    reason = "只读解析失败即跳过该项，let-else 反而拉长错误分支"
)]

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::error::{IoError, IoErrorCode, Stage};

const DIR_NAME: &str = "publish-journal";
const INTENT_SUFFIX: &str = ".intent";
const SETTLE_SUFFIX: &str = ".settled";
/// 摘要最多读取这么多元数据之后的字节，避免把整个私有成片读进内存。
const VERIFY_LIMIT: u64 = 1024 * 1024;

/// 摘要口径。旧记录只有限长摘要；V3-10 队列用全文件摘要，能识别只在尾部变化的同大小成片。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestKind {
    Limited,
    Full,
}

impl DigestKind {
    fn as_code(self) -> &'static str {
        match self {
            Self::Limited => "limited",
            Self::Full => "full",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "limited" => Some(Self::Limited),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

fn io_error(code: IoErrorCode) -> IoError {
    IoError::new(Stage::Publish, code)
}

/// 发布目标的最小描述。路径只写入本机私有记录，不进诊断或回执文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishIntent {
    /// 跨进程重启不复用的唯一尝试键（调用方用单调序号 + 随机/时间源生成）。
    pub key: String,
    /// 目标绝对路径（本机记录）。
    pub target: PathBuf,
    /// 应用独占暂存对象的文件名（不含目录）。
    pub staging_name: String,
    /// 内容摘要（hex），核对时与目标限长摘要比对。
    pub digest_hex: String,
    /// 成片字节数。
    pub bytes: u64,
    /// 摘要口径：旧记录为 `Limited`，V3-10 导出队列为 `Full`。
    pub digest_kind: DigestKind,
}

/// 发布终态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishSettlement {
    /// 链接已成功，成片不可撤销。
    Published,
    /// 明确未发布（取消、链接失败、写失败），可安全重试。
    NotPublished(&'static str),
}

/// 一项未闭环的发布：只有意图、没有终态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsettledPublish {
    pub intent: PublishIntent,
    /// 是否已有在途发布者登记（有则只显示"正在落定"，不开放核对）。
    pub in_flight: bool,
}

/// V4-03：一次发布账本只读扫描。区分真正空账本、部分坏记录与整体读取失败。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalScan {
    pub unsettled: Vec<UnsettledPublish>,
    /// 单条损坏的意图或终态文件名；不吞掉健康项。
    pub damaged: Vec<String>,
    /// 整个账本目录不可读时的稳定原因；空账本为 `None`。
    pub read_error: Option<String>,
}

/// 本机发布记录。同一数据根的所有发布共用一份，按唯一键分文件。
#[derive(Debug, Clone)]
pub struct PublishJournal {
    dir: PathBuf,
}

impl PublishJournal {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join(DIR_NAME),
        }
    }

    fn ensure_dir(&self) -> Result<(), IoError> {
        fs::create_dir_all(&self.dir).map_err(|_| io_error(IoErrorCode::DiskWriteFailed))
    }

    fn intent_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}{INTENT_SUFFIX}"))
    }

    fn settle_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}{SETTLE_SUFFIX}"))
    }

    /// 持久写发布意图。用 `create_new` 保证同一尝试键不被复用；先写临时再原子改名，
    /// 并 sync 数据，使意图一定先于链接落盘。
    ///
    /// # Errors
    ///
    /// 目录不可写、键已存在、序列化或同步失败。
    pub fn begin(&self, intent: &PublishIntent) -> Result<(), IoError> {
        Self::validate_key(&intent.key)?;
        self.ensure_dir()?;
        let final_path = self.intent_path(&intent.key);
        if final_path.exists() {
            return Err(io_error(IoErrorCode::TargetExists));
        }
        let text = encode_intent(intent)?;
        let tmp = self
            .dir
            .join(format!(".{}{}.tmp", intent.key, INTENT_SUFFIX));
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
            file.write_all(text.as_bytes())
                .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
            file.sync_all()
                .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        }
        fs::rename(&tmp, &final_path).map_err(|_| io_error(IoErrorCode::DiskWriteFailed))
    }

    /// 写一个尝试的在途登记。用独立的 in-flight 标记文件；发布者退出时移除。
    ///
    /// # Errors
    ///
    /// 目录不可写或写入失败。
    pub fn mark_in_flight(&self, key: &str) -> Result<(), IoError> {
        Self::validate_key(key)?;
        self.ensure_dir()?;
        let path = self.dir.join(format!("{key}.inflight"));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        // 记录发布者 PID：进程异常退出（abort/强杀）后来不及清标记，核对时据 PID
        // 判定发布者是否仍在，避免把已死发布者的尝试永久停在「正在落定」。
        let pid = std::process::id();
        file.write_all(pid.to_string().as_bytes())
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        file.sync_all()
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))
    }

    /// 在途标记对应的发布者是否仍存活。标记不存在视为无在途；PID 无法解析或已退出
    /// 也视为无在途（可核对）。跨平台：Unix 用 `kill -0`，其它平台保守视为已退出。
    fn publisher_alive(&self, key: &str) -> bool {
        let path = self.dir.join(format!("{key}.inflight"));
        let Ok(text) = fs::read_to_string(path) else {
            return false;
        };
        let Ok(pid) = text.trim().parse::<i32>() else {
            return false;
        };
        if pid <= 0 {
            return false;
        }
        #[cfg(unix)]
        {
            // `kill -0` 只探测存在性、不发信号；成功即发布者仍在。
            std::process::Command::new("kill")
                .arg("-0")
                .arg(pid.to_string())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        }
        #[cfg(not(unix))]
        {
            let _ = pid;
            false
        }
    }

    /// 发布者真实退出：移除在途标记。之后再核对才允许补写终态。
    pub fn clear_in_flight(&self, key: &str) {
        let path = self.dir.join(format!("{key}.inflight"));
        let _ = fs::remove_file(path);
    }

    /// 持久写终态。`create_new` 保证幂等：晚到或重复的结案不能改写已有终态。
    ///
    /// # Errors
    ///
    /// 终态已存在（幂等冲突由调用方忽略）、写入或同步失败。
    pub fn settle(&self, key: &str, settlement: &PublishSettlement) -> Result<(), IoError> {
        Self::validate_key(key)?;
        self.ensure_dir()?;
        let path = self.settle_path(key);
        if path.exists() {
            // 已有持久终态：不改。调用方据 AlreadyExists 视作幂等成功。
            return Err(io_error(IoErrorCode::TargetExists));
        }
        let text = match settlement {
            // V4-03：记录已确认发布时间；旧版无时间戳的 `published\n` 仍按兼容口径读回。
            PublishSettlement::Published => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                format!("published\t{now}\n")
            }
            PublishSettlement::NotPublished(code) => format!("not_published\t{code}\n"),
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        file.write_all(text.as_bytes())
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        file.sync_all()
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))
    }

    /// Read the intent by the attempt key stored on a durable export row.
    ///
    /// # Errors
    ///
    /// The intent exists but cannot be read or decoded.
    pub fn intent(&self, key: &str) -> Result<Option<PublishIntent>, IoError> {
        Self::validate_key(key)?;
        match fs::read_to_string(self.intent_path(key)) {
            Ok(text) => decode_intent(&text).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(io_error(IoErrorCode::InvalidValue)),
        }
    }

    /// 读一个尝试的持久终态；无终态返回 `None`。
    #[must_use]
    pub fn terminal(&self, key: &str) -> Option<PublishSettlement> {
        let text = fs::read_to_string(self.settle_path(key)).ok()?;
        parse_settlement(&text)
    }

    /// 已确认发布的成功时间（Unix 秒）；旧记录没有时间时返回 `None`。
    #[must_use]
    pub fn settled_at(&self, key: &str) -> Option<i64> {
        let text = fs::read_to_string(self.settle_path(key)).ok()?;
        let line = text.trim_end_matches('\n');
        line.strip_prefix("published\t")?.parse::<i64>().ok()
    }

    /// V4-03：只读扫描账本，区分空账本、部分坏记录与整体读取失败。
    #[must_use]
    pub fn scan(&self) -> JournalScan {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return JournalScan::default();
            }
            Err(_) => {
                return JournalScan {
                    unsettled: Vec::new(),
                    damaged: Vec::new(),
                    read_error: Some("publish_journal.read_failed".to_string()),
                };
            }
        };
        let mut out = JournalScan::default();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some(key) = name.strip_suffix(INTENT_SUFFIX) else {
                continue;
            };
            if key.starts_with('.') {
                continue;
            }
            if let Ok(text) = fs::read_to_string(self.settle_path(key))
                && parse_settlement(&text).is_none()
            {
                out.damaged.push(key.to_string());
                continue;
            }
            if self.terminal(key).is_some() {
                continue;
            }
            let Ok(text) = fs::read_to_string(self.intent_path(key)) else {
                out.damaged.push(key.to_string());
                continue;
            };
            let Ok(intent) = decode_intent(&text) else {
                out.damaged.push(key.to_string());
                continue;
            };
            // 只有发布者确实存活才算「正在落定」；进程崩溃后标记残留但 PID 已死，
            // 视为无在途、开放核对（D4：无在途发布者且未结案才待核对）。
            let in_flight = self.publisher_alive(key);
            out.unsettled.push(UnsettledPublish { intent, in_flight });
        }
        out.unsettled
            .sort_by(|a, b| a.intent.key.cmp(&b.intent.key));
        out.damaged.sort();
        out
    }

    /// 重启后只读列出未闭环的尝试。没有终态即有意图的项；带在途标记时只报告落定中。
    #[must_use]
    pub fn unsettled(&self) -> Vec<UnsettledPublish> {
        self.scan().unsettled
    }

    /// 只读核对目标：锚定父目录、不跟随末级符号链接，按同一普通文件的长度与限长摘要
    /// 比对意图。只有能证明目标源于该次尝试且内容完整时才返回 `Some(true)`。
    ///
    /// 不修改目标、不清理任何文件；任何不确定都返回 `false` 而不是猜测。
    #[must_use]
    pub fn verify_target(&self, intent: &PublishIntent) -> bool {
        let target = &intent.target;
        let Some(parent) = target.parent() else {
            return false;
        };
        let Some(name) = target.file_name() else {
            return false;
        };
        // 符号链接不算成片：不跟随末级链接。
        let meta = match fs::symlink_metadata(target) {
            Ok(meta) => meta,
            Err(_) => return false,
        };
        if !meta.is_file() {
            return false;
        }
        // 目录项仍在原父目录下（锚定父目录，防目标被换成别名）。
        let listed = match fs::read_dir(parent) {
            Ok(entries) => entries,
            Err(_) => return false,
        };
        if !listed
            .flatten()
            .any(|e| e.file_name() == name && e.path() == *target)
        {
            return false;
        }
        if meta.len() != intent.bytes {
            return false;
        }
        let digest = match intent.digest_kind {
            DigestKind::Limited => limited_digest(target),
            DigestKind::Full => full_digest(target),
        };
        let Ok(digest) = digest else {
            return false;
        };
        digest == intent.digest_hex
    }

    /// 对成片文件做与核对同一口径的限长摘要，供构造发布意图。
    ///
    /// # Errors
    ///
    /// 文件不可读或读取失败。
    pub fn digest_of(path: &Path) -> Result<String, IoError> {
        limited_digest(path)
    }

    fn validate_key(key: &str) -> Result<(), IoError> {
        // 键只用于本机文件名：限定字符集，挡路径穿越与分隔符。
        if key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(io_error(IoErrorCode::InvalidValue));
        }
        Ok(())
    }
}

/// 对目标做限长 SHA-256 摘要。这里只取前 `VERIFY_LIMIT` 字节；大文件由调用方在意图里
/// 记录同样的限长口径，核对一致即可，不承诺全文件摘要。
fn limited_digest(path: &Path) -> Result<String, IoError> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path).map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut hash = Sha256::new();
    let mut remaining = VERIFY_LIMIT;
    while remaining > 0 {
        let want = buf
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let read = file
            .read(&mut buf[..want])
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        if read == 0 {
            break;
        }
        hash.update(&buf[..read]);
        remaining -= read as u64;
    }
    Ok(hex_encode(&hash.finalize()))
}

/// V3-10：流式全文件 SHA-256。只按固定缓冲读，不把整张成片驻留内存；
/// 能识别同大小但尾部字节不同的文件。
///
/// # Errors
///
/// 文件不可读或读取失败。
fn full_digest(path: &Path) -> Result<String, IoError> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path).map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut hash = Sha256::new();
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|_| io_error(IoErrorCode::DiskWriteFailed))?;
        if read == 0 {
            break;
        }
        hash.update(&buf[..read]);
    }
    Ok(hex_encode(&hash.finalize()))
}

/// 按指定口径对成片做摘要，供构造发布意图。
///
/// # Errors
///
/// 文件不可读或读取失败。
pub fn digest_of_kind(path: &Path, kind: DigestKind) -> Result<String, IoError> {
    match kind {
        DigestKind::Limited => limited_digest(path),
        DigestKind::Full => full_digest(path),
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

fn encode_intent(intent: &PublishIntent) -> Result<String, IoError> {
    // 简单制表符分隔，字段均为调用方生成的安全值；路径也不含制表符/换行。
    let target = intent.target.to_string_lossy();
    if target.contains('\t') || target.contains('\n') || intent.staging_name.contains('\t') {
        return Err(io_error(IoErrorCode::InvalidValue));
    }
    Ok(format!(
        "{}\t{}\t{}\t{}\t{}\t{}\n",
        intent.key,
        target,
        intent.staging_name,
        intent.digest_hex,
        intent.bytes,
        intent.digest_kind.as_code()
    ))
}

fn decode_intent(text: &str) -> Result<PublishIntent, IoError> {
    let line = text.trim_end_matches('\n');
    let parts: Vec<&str> = line.split('\t').collect();
    // 5 段是旧格式（限长摘要）；6 段是 V3-10 全摘要格式。两者都读得出。
    if parts.len() != 5 && parts.len() != 6 {
        return Err(io_error(IoErrorCode::InvalidValue));
    }
    let bytes = parts[4]
        .parse::<u64>()
        .map_err(|_| io_error(IoErrorCode::InvalidValue))?;
    let digest_kind = if parts.len() == 6 {
        DigestKind::parse(parts[5]).ok_or_else(|| io_error(IoErrorCode::InvalidValue))?
    } else {
        DigestKind::Limited
    };
    Ok(PublishIntent {
        key: parts[0].to_string(),
        target: PathBuf::from(parts[1]),
        staging_name: parts[2].to_string(),
        digest_hex: parts[3].to_string(),
        bytes,
        digest_kind,
    })
}

fn parse_settlement(text: &str) -> Option<PublishSettlement> {
    let line = text.trim_end_matches('\n');
    if line == "published" || line.strip_prefix("published\t").is_some() {
        Some(PublishSettlement::Published)
    } else {
        line.strip_prefix("not_published\t")
            .map(|_| PublishSettlement::NotPublished("recorded"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn digest(data: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex_encode(&Sha256::digest(data))
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "c32-pubjournal-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn intent(_root: &Path, key: &str, target: &Path, bytes: &[u8]) -> PublishIntent {
        PublishIntent {
            key: key.to_string(),
            target: target.to_path_buf(),
            staging_name: format!("{key}.png"),
            digest_hex: digest(bytes),
            bytes: bytes.len() as u64,
            digest_kind: DigestKind::Full,
        }
    }

    #[test]
    fn intent_is_durable_and_key_cannot_be_reused() {
        let root = temp_root("durable");
        let journal = PublishJournal::new(&root);
        let target = root.join("a.png");
        let it = intent(&root, "attempt1", &target, b"hello");
        journal.begin(&it).unwrap();
        assert!(journal.begin(&it).is_err(), "同一尝试键不可复用");
        assert!(journal.terminal("attempt1").is_none());
        assert_eq!(journal.unsettled().len(), 1);
    }

    #[test]
    fn settlement_closes_intent_and_is_idempotent() {
        let root = temp_root("settle");
        let journal = PublishJournal::new(&root);
        let target = root.join("a.png");
        fs::write(&target, b"hello").unwrap();
        let it = intent(&root, "attempt2", &target, b"hello");
        journal.begin(&it).unwrap();
        journal
            .settle("attempt2", &PublishSettlement::Published)
            .unwrap();
        assert_eq!(
            journal.terminal("attempt2"),
            Some(PublishSettlement::Published)
        );
        assert_eq!(journal.unsettled().len(), 0);
        // 晚到/重复的结案不改写已持久终态。
        assert!(
            journal
                .settle("attempt2", &PublishSettlement::NotPublished("late"))
                .is_err()
        );
    }

    #[test]
    fn in_flight_blocks_settlement_until_publisher_exits() {
        let root = temp_root("inflight");
        let journal = PublishJournal::new(&root);
        let target = root.join("a.png");
        let it = intent(&root, "attempt3", &target, b"hello");
        journal.begin(&it).unwrap();
        journal.mark_in_flight("attempt3").unwrap();
        let unsettled = journal.unsettled();
        assert_eq!(unsettled.len(), 1);
        assert!(unsettled[0].in_flight, "在途发布者未退出，只显示正在落定");
        journal.clear_in_flight("attempt3");
        assert!(!journal.unsettled()[0].in_flight, "发布者退出后才可核对");
    }

    #[test]
    fn verify_target_requires_matching_content_and_regular_file() {
        let root = temp_root("verify");
        let journal = PublishJournal::new(&root);
        let target = root.join("a.png");
        fs::write(&target, b"hello").unwrap();
        let good = intent(&root, "attempt4", &target, b"hello");
        let bad = intent(&root, "attempt5", &target, b"different");
        assert!(journal.verify_target(&good), "同内容普通文件可证");
        assert!(!journal.verify_target(&bad), "内容不符不可证");
        let missing = intent(&root, "attempt6", &root.join("none.png"), b"hello");
        assert!(!journal.verify_target(&missing), "目标缺失不可证");
    }

    #[test]
    fn malformed_key_is_rejected() {
        let root = temp_root("key");
        let journal = PublishJournal::new(&root);
        let target = root.join("a.png");
        let mut it = intent(&root, "../escape", &target, b"hello");
        assert!(journal.begin(&it).is_err(), "路径穿越键被拒");
        it.key.clear();
        assert!(journal.begin(&it).is_err(), "空键被拒");
    }
}
