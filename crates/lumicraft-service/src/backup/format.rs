//! C29 · `.lcbackup` v1 单文件封装：32 字节头 + SQLite 一致快照 + 32 字节 SHA-256。
//!
//! 格式只承载字节与校验，不含路径清单、压缩、可执行内容或外部文件。摘要防误损坏，
//! 不是加密或来源认证。所有长度用检查加法核对整文件，不以头声明作为分配大小；
//! 读写都是固定缓冲的流式处理，不把整份快照读进内存。

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// 封装固定头长：`LCBACKUP`(8) + 版本(u32) + UTC 秒(i64) + 库版本(u32) + 负载长(u64)。
pub const HEADER_LEN: usize = 32;
/// 尾部摘要长：SHA-256 覆盖头与负载。
pub const TRAILER_LEN: usize = 32;
/// 封装版本。裸 SQLite 与旧迁移快照都不等于这个版本。
pub const ENVELOPE_VERSION: u32 = 1;
/// 文件扩展名（仅用于原生保存对话框的默认名，不作校验依据）。
pub const BACKUP_EXTENSION: &str = "lcbackup";

const MAGIC: [u8; 8] = *b"LCBACKUP";
const COPY_BUF: usize = 64 * 1024;
/// 负载上限：8 GiB。超过直接拒，防止用头声明诱导超大分配或磁盘耗尽。
const MAX_PAYLOAD: u64 = 8 * 1024 * 1024 * 1024;

/// 封装头。`created_at` 为 UTC Unix 秒；`db_version` 是快照的 `user_version`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupHeader {
    pub version: u32,
    pub created_at: i64,
    pub db_version: u32,
    pub payload_len: u64,
}

impl BackupHeader {
    fn to_bytes(self) -> [u8; HEADER_LEN] {
        let mut out = [0_u8; HEADER_LEN];
        out[0..8].copy_from_slice(&MAGIC);
        out[8..12].copy_from_slice(&self.version.to_le_bytes());
        out[12..20].copy_from_slice(&self.created_at.to_le_bytes());
        out[20..24].copy_from_slice(&self.db_version.to_le_bytes());
        out[24..32].copy_from_slice(&self.payload_len.to_le_bytes());
        out
    }

    fn from_bytes(raw: &[u8; HEADER_LEN]) -> Option<Self> {
        if raw[0..8] != MAGIC {
            return None;
        }
        Some(Self {
            version: u32::from_le_bytes(raw[8..12].try_into().ok()?),
            created_at: i64::from_le_bytes(raw[12..20].try_into().ok()?),
            db_version: u32::from_le_bytes(raw[20..24].try_into().ok()?),
            payload_len: u64::from_le_bytes(raw[24..32].try_into().ok()?),
        })
    }
}

/// 文件层的精确分类。稳定码由上层 `backup::BackupError` 统一映射，这里只保留阶段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// 不是一份本格式文件（magic／版本不符、截断、尾随内容）。
    Malformed(&'static str),
    /// 负载长度非法（超过上限或检查加法溢出）。
    Length,
    /// 摘要不符：文件在生成后被改动或损坏。
    Digest,
    /// 目标路径被占、落在应用数据内部或不可写。
    Target(&'static str),
    /// 读写出错（磁盘、权限、空间）。
    Io(&'static str),
}

/// 已解封的候选元数据：头、负载摘要、以及校验后落在私有暂存的快照路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedBackup {
    pub header: BackupHeader,
    /// 负载（SQLite 快照）的 SHA-256，小写十六进制；票与切换身份都认它。
    pub digest: String,
    /// 整文件（头 + 负载）SHA-256，用于与尾部摘要比对。
    pub envelope_digest: String,
    /// 校验通过的私有暂存快照路径；确认阶段只读它，不重读用户选择路径。
    pub staged_snapshot: PathBuf,
}

/// 从文件前若干字节只读解析封装头，供列表展示；不校验摘要（那在恢复预检里做）。
/// 字节不足或 magic／版本不符返回 `None`。
#[must_use]
pub fn peek_header_bytes(bytes: &[u8]) -> Option<BackupHeader> {
    let raw: [u8; HEADER_LEN] = bytes.get(..HEADER_LEN)?.try_into().ok()?;
    let header = BackupHeader::from_bytes(&raw)?;
    (header.version == ENVELOPE_VERSION).then_some(header)
}

/// V4-03：只读封装头的小段字节，不把整份副本读入内存。
#[must_use]
pub fn peek_header(path: &Path) -> Option<BackupHeader> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path).ok()?;
    let mut raw = [0_u8; HEADER_LEN];
    file.read_exact(&mut raw).ok()?;
    let header = BackupHeader::from_bytes(&raw)?;
    (header.version == ENVELOPE_VERSION).then_some(header)
}
/// 先 `sync_all` 文件再无覆盖原子发布（rename 不覆盖已存在目标），最后同步父目录。
///
/// `snapshot` 必须是已经一致的 SQLite 快照文件；`dest` 是用户选择的目标路径。
/// 目标已存在、落在 `forbidden_root` 内部、空间不足或写出失败都不产生可用备份。
///
/// # Errors
///
/// 见 [`FormatError`]。
pub fn create(
    snapshot: &Path,
    dest: &Path,
    created_at: i64,
    db_version: u32,
    forbidden_root: Option<&Path>,
    stage_name: &str,
) -> Result<String, FormatError> {
    validate_target(dest, forbidden_root)?;
    let mut source = File::open(snapshot).map_err(|_| FormatError::Io("open_snapshot"))?;
    let len = source
        .metadata()
        .map_err(|_| FormatError::Io("snapshot_metadata"))?
        .len();
    if len > MAX_PAYLOAD {
        return Err(FormatError::Length);
    }
    let header = BackupHeader {
        version: ENVELOPE_VERSION,
        created_at,
        db_version,
        payload_len: len,
    };
    let parent = dest.parent().ok_or(FormatError::Target("no_parent"))?;
    let staging = parent.join(stage_name);
    if staging.exists() {
        return Err(FormatError::Target("stage_exists"));
    }
    let digest = {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging)
            .map_err(|_| FormatError::Target("stage_create"))?;
        let digest = write_stream(&mut source, &mut out, header)?;
        out.sync_all().map_err(|_| FormatError::Io("stage_sync"))?;
        digest
    };
    let expected = (HEADER_LEN as u64)
        .checked_add(header.payload_len)
        .and_then(|n| n.checked_add(TRAILER_LEN as u64))
        .ok_or(FormatError::Length)?;
    let written = std::fs::metadata(&staging)
        .map_err(|_| FormatError::Io("stage_meta"))?
        .len();
    if written != expected {
        let _ = std::fs::remove_file(&staging);
        return Err(FormatError::Io("short_write"));
    }
    // 无覆盖发布：rename 在 POSIX 会替换同名文件，先确认目标不存在并只用 create_new
    // 占位；占位成功后再原子替换，占位本身保证并发下不会覆盖既有备份。
    match OpenOptions::new().write(true).create_new(true).open(dest) {
        Ok(marker) => drop(marker),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&staging);
            return Err(FormatError::Target("exists"));
        }
        Err(_) => {
            let _ = std::fs::remove_file(&staging);
            return Err(FormatError::Target("create"));
        }
    }
    if std::fs::rename(&staging, dest).is_err() {
        let _ = std::fs::remove_file(&staging);
        let _ = std::fs::remove_file(dest);
        return Err(FormatError::Io("publish"));
    }
    sync_dir(parent)?;
    Ok(hex_digest(digest))
}

/// 校验并解封候选：从同一普通文件句柄读头、核长度、流式拷入私有暂存并同时累计摘要，
/// 读尾比对；确认后返回暂存快照路径。取消由调用方在外面通过替换/过期票处理。
///
/// # Errors
///
/// 见 [`FormatError`]。
pub fn open_into_staging(
    candidate: &Path,
    staging_dir: &Path,
    stage_name: &str,
) -> Result<OpenedBackup, FormatError> {
    let mut input = File::open(candidate).map_err(|_| FormatError::Target("unreadable"))?;
    let meta = input
        .metadata()
        .map_err(|_| FormatError::Target("unreadable"))?;
    if !meta.is_file() {
        return Err(FormatError::Target("not_regular"));
    }
    let total = meta.len();
    let min = (HEADER_LEN + TRAILER_LEN) as u64;
    if total < min {
        return Err(FormatError::Malformed("truncated"));
    }
    std::fs::create_dir_all(staging_dir).map_err(|_| FormatError::Io("staging_dir"))?;
    let staged = staging_dir.join(stage_name);
    if staged.exists() {
        return Err(FormatError::Target("stage_exists"));
    }

    let mut header_raw = [0_u8; HEADER_LEN];
    input
        .read_exact(&mut header_raw)
        .map_err(|_| FormatError::Malformed("header"))?;
    let header = BackupHeader::from_bytes(&header_raw).ok_or(FormatError::Malformed("magic"))?;
    if header.version != ENVELOPE_VERSION {
        return Err(FormatError::Malformed("version"));
    }
    if header.payload_len > MAX_PAYLOAD {
        return Err(FormatError::Length);
    }
    let declared = (HEADER_LEN as u64)
        .checked_add(header.payload_len)
        .and_then(|n| n.checked_add(TRAILER_LEN as u64))
        .ok_or(FormatError::Length)?;
    if declared != total {
        return Err(FormatError::Malformed("length"));
    }

    let mut envelope_hasher = Sha256::new();
    envelope_hasher.update(header_raw);
    let mut payload_hasher = Sha256::new();
    let (envelope_digest, payload_digest, staged_len) = {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .map_err(|_| FormatError::Target("stage_create"))?;
        let mut buf = vec![0_u8; COPY_BUF];
        let mut left = header.payload_len;
        let mut written = 0_u64;
        while left > 0 {
            let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let read = input
                .read(&mut buf[..want])
                .map_err(|_| FormatError::Io("read_payload"))?;
            if read == 0 {
                drop(out);
                let _ = std::fs::remove_file(&staged);
                return Err(FormatError::Malformed("truncated"));
            }
            envelope_hasher.update(&buf[..read]);
            payload_hasher.update(&buf[..read]);
            out.write_all(&buf[..read])
                .map_err(|_| FormatError::Io("write_payload"))?;
            // 逐块检查加法，不以头声明预分配。
            written = written
                .checked_add(read as u64)
                .ok_or(FormatError::Length)?;
            left = left.checked_sub(read as u64).ok_or(FormatError::Length)?;
        }
        out.sync_all().map_err(|_| FormatError::Io("stage_sync"))?;
        (
            envelope_hasher.finalize(),
            payload_hasher.finalize(),
            written,
        )
    };
    if staged_len != header.payload_len {
        let _ = std::fs::remove_file(&staged);
        return Err(FormatError::Malformed("truncated"));
    }

    let mut trailer = [0_u8; TRAILER_LEN];
    input
        .read_exact(&mut trailer)
        .map_err(|_| FormatError::Malformed("trailer"))?;
    if trailer[..] != envelope_digest[..] {
        let _ = std::fs::remove_file(&staged);
        return Err(FormatError::Digest);
    }
    // 尾随内容拒绝：整文件长度已与声明一致，这里再确认没有额外字节。
    let mut extra = [0_u8; 1];
    if input
        .read(&mut extra)
        .map_err(|_| FormatError::Io("trailing_probe"))?
        != 0
    {
        let _ = std::fs::remove_file(&staged);
        return Err(FormatError::Malformed("trailing"));
    }
    Ok(OpenedBackup {
        header,
        digest: hex_digest(payload_digest),
        envelope_digest: hex_digest(envelope_digest),
        staged_snapshot: staged,
    })
}

/// 写头 + 负载 + 尾摘要，并返回整个封装文件的字节数（用于校验写完）。
fn write_stream(
    source: &mut File,
    out: &mut File,
    header: BackupHeader,
) -> Result<sha2::digest::Output<Sha256>, FormatError> {
    let header_bytes = header.to_bytes();
    out.write_all(&header_bytes)
        .map_err(|_| FormatError::Io("write_header"))?;
    let mut hasher = Sha256::new();
    hasher.update(header_bytes);
    let mut buf = vec![0_u8; COPY_BUF];
    let mut left = header.payload_len;
    while left > 0 {
        let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let read = source
            .read(&mut buf[..want])
            .map_err(|_| FormatError::Io("read_snapshot"))?;
        if read == 0 {
            return Err(FormatError::Io("short_source"));
        }
        hasher.update(&buf[..read]);
        out.write_all(&buf[..read])
            .map_err(|_| FormatError::Io("write_payload"))?;
        left = left.checked_sub(read as u64).ok_or(FormatError::Length)?;
    }
    let digest = hasher.finalize();
    out.write_all(&digest)
        .map_err(|_| FormatError::Io("write_digest"))?;
    Ok(digest)
}

fn validate_target(dest: &Path, forbidden_root: Option<&Path>) -> Result<(), FormatError> {
    if let Some(root) = forbidden_root
        && dest.starts_with(root)
    {
        return Err(FormatError::Target("inside_app_data"));
    }
    if dest.file_name().is_none() {
        return Err(FormatError::Target("no_name"));
    }
    Ok(())
}

fn sync_dir(dir: &Path) -> Result<(), FormatError> {
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| FormatError::Io("sync_dir"))
}

#[must_use]
pub fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for b in bytes.as_ref() {
        let _ = write!(out, "{b:02x}");
    }
    out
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
        let dir = std::env::temp_dir().join(format!("lc-c29-format-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn snapshot(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("snap.sqlite3");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn roundtrip_preserves_payload_and_reports_header() {
        let dir = temp("round");
        let payload = b"a fake but consistent sqlite snapshot".repeat(5000);
        let snap = snapshot(&dir, &payload);
        let dest = dir.join("backup.lcbackup");
        let created = create(&snap, &dest, 1_700_000_000, 10, None, "stage.tmp").unwrap();
        assert_eq!(
            usize::try_from(std::fs::metadata(&dest).unwrap().len()).unwrap(),
            HEADER_LEN + payload.len() + TRAILER_LEN
        );

        let staging = dir.join("stage-dir");
        let opened = open_into_staging(&dest, &staging, "verify.tmp").unwrap();
        assert_eq!(opened.header.version, ENVELOPE_VERSION);
        assert_eq!(opened.header.created_at, 1_700_000_000);
        assert_eq!(opened.header.db_version, 10);
        assert_eq!(opened.header.payload_len, payload.len() as u64);
        assert_eq!(std::fs::read(&opened.staged_snapshot).unwrap(), payload);
        assert_eq!(created.len(), 64);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_truncated_tampered_and_trailing() {
        let dir = temp("bad");
        let snap = snapshot(&dir, b"hello world");
        let good = dir.join("good.lcbackup");
        create(&snap, &good, 1, 10, None, "s1.tmp").unwrap();
        let bytes = std::fs::read(&good).unwrap();

        let trunc = dir.join("trunc.lcbackup");
        std::fs::write(&trunc, &bytes[..bytes.len() - 1]).unwrap();
        assert!(matches!(
            open_into_staging(&trunc, &dir.join("st"), "t1.tmp"),
            Err(FormatError::Malformed(_))
        ));

        let mut tampered = bytes.clone();
        let mid = HEADER_LEN + 2;
        tampered[mid] ^= 0xFF;
        let bad = dir.join("bad.lcbackup");
        std::fs::write(&bad, &tampered).unwrap();
        assert_eq!(
            open_into_staging(&bad, &dir.join("st"), "t2.tmp").unwrap_err(),
            FormatError::Digest
        );

        let mut trailing = bytes.clone();
        trailing.push(0);
        let extra = dir.join("extra.lcbackup");
        std::fs::write(&extra, &trailing).unwrap();
        assert!(matches!(
            open_into_staging(&extra, &dir.join("st"), "t3.tmp"),
            Err(FormatError::Malformed("length"))
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_bare_sqlite_and_wrong_version() {
        let dir = temp("bare");
        let bare = dir.join("bare.lcbackup");
        let bare_bytes = b"SQLite format 3\x00".repeat(20);
        std::fs::write(&bare, &bare_bytes).unwrap();
        assert!(matches!(
            open_into_staging(&bare, &dir.join("st"), "b1.tmp"),
            Err(FormatError::Malformed("magic"))
        ));

        let snap = snapshot(&dir, b"payload");
        let dest = dir.join("v.lcbackup");
        create(&snap, &dest, 1, 10, None, "s.tmp").unwrap();
        let mut bytes = std::fs::read(&dest).unwrap();
        bytes[8..12].copy_from_slice(&99_u32.to_le_bytes());
        std::fs::write(&dest, &bytes).unwrap();
        assert_eq!(
            open_into_staging(&dest, &dir.join("st"), "b2.tmp").unwrap_err(),
            FormatError::Malformed("version")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn never_overwrites_existing_target_or_app_data() {
        let dir = temp("target");
        let snap = snapshot(&dir, b"payload");
        let dest = dir.join("dest.lcbackup");
        create(&snap, &dest, 1, 10, None, "s1.tmp").unwrap();
        assert_eq!(
            create(&snap, &dest, 2, 10, None, "s2.tmp").unwrap_err(),
            FormatError::Target("exists")
        );
        assert_eq!(
            create(&snap, &dest, 3, 10, Some(&dir), "s3.tmp").unwrap_err(),
            FormatError::Target("inside_app_data")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
