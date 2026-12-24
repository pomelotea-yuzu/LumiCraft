//! 限长只读输入与内容身份（任务 2.1）。
//!
//! 关键约束：
//! - **一次读入、多处消费**：身份计算、格式探测、metadata 解析与解码都必须用同一份字节，
//!   不允许"先校验路径、再按路径重新打开"（设计稿 §2）；
//! - **后缀不是判据**：[`crate::probe`] 只看内容；
//! - **大小／时间戳只作预筛**：它们不能证明内容相同，故身份只由内容的 SHA-256 决定；
//! - 路径只用于定位，**不进入错误、日志标识或 hash**。

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::error::{IoError, IoErrorCode, Stage, classify_open_error};

/// 默认源字节上限：远大于本机最大样片（约 30 MB），用于拦住异常输入而不是裁正常图。
pub const DEFAULT_MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;

/// 内容身份：源字节的 SHA-256。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentIdentity([u8; 32]);

impl ContentIdentity {
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// 完整十六进制摘要，交给计划身份使用。日志请用 [`Self::short_label`]。
    #[must_use]
    pub fn as_hex(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(64);
        for b in self.0 {
            let _ = write!(out, "{b:02x}");
        }
        out
    }

    /// 日志标识：短十六进制前缀。**不含路径、不含内容**。
    #[must_use]
    pub fn short_label(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::from("sha256:");
        for b in self.0.iter().take(6) {
            let _ = write!(out, "{b:02x}");
        }
        out
    }
}

impl core::fmt::Debug for ContentIdentity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ContentIdentity({})", self.short_label())
    }
}

/// 已核对的只读字节缓冲。
#[derive(Clone)]
pub struct ReadOnlyInput {
    bytes: Arc<Vec<u8>>,
    identity: ContentIdentity,
}

impl ReadOnlyInput {
    /// 从路径读入受限的只读字节并计算身份。
    ///
    /// `size` 与 `mtime` 只在**读之前**用于预筛；真正的分类来自实际读到的字节数。
    /// C25 D4：读取本身也是限长的——按块读入并在超出 `max_bytes` 时立即拒绝，
    /// 不用无界的 `read_to_end`；读入期间文件增长同样被上限拦住。
    ///
    /// # Errors
    ///
    /// 打不开按 [`IoErrorCode::NotFound`] / [`IoErrorCode::Permission`] /
    /// [`IoErrorCode::ReadFailed`] 分类；超过 `max_bytes` 报
    /// [`IoErrorCode::MemoryBudget`]，空文件报 [`IoErrorCode::Corrupt`]。
    pub fn open(path: &Path, max_bytes: u64) -> Result<Self, IoError> {
        let mut file = File::open(path).map_err(|e| classify_open_error(e.kind()))?;
        // 预筛：能在读之前挡掉的超大文件不占内存
        let declared = file
            .metadata()
            .map(|m| m.len())
            .map_err(|e| classify_open_error(e.kind()))?;
        if declared > max_bytes {
            return Err(IoError::with_note(
                Stage::Open,
                IoErrorCode::MemoryBudget,
                "文件长度超过只读输入上限",
            ));
        }
        // 分配前按声明长度收账；读入期间的增长由上限检查拦截
        let Ok(capacity) = usize::try_from(declared) else {
            return Err(IoError::with_note(
                Stage::Open,
                IoErrorCode::MemoryBudget,
                "文件长度超过只读输入上限",
            ));
        };
        let mut buf = Vec::with_capacity(capacity);
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            let read = file
                .read(&mut chunk)
                .map_err(|e| classify_open_error(e.kind()))?;
            if read == 0 {
                break;
            }
            let total = u64::try_from(buf.len())
                .unwrap_or(u64::MAX)
                .saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            if total > max_bytes {
                return Err(IoError::with_note(
                    Stage::Open,
                    IoErrorCode::MemoryBudget,
                    "实际读入字节数超过上限",
                ));
            }
            buf.extend_from_slice(&chunk[..read]);
        }
        if buf.is_empty() {
            return Err(IoError::new(Stage::Open, IoErrorCode::Corrupt));
        }
        let identity = ContentIdentity(Sha256::digest(&buf).into());
        Ok(Self {
            bytes: Arc::new(buf),
            identity,
        })
    }

    /// 从**已核验字节**构造输入（V3-13/2.2）。
    ///
    /// 核验层已在同一单句柄上读过字节并算出摘要；这里直接用那份字节重算身份并与
    /// `expected_sha_hex` 核对，一致才构造。调用方因此无需"核验后再按路径重开"，
    /// 消除同名替换的 TOCTOU 窗口。空字节返回 `Corrupt`。
    ///
    /// # Errors
    ///
    /// 空字节报 [`IoErrorCode::Corrupt`]；摘要与 `expected_sha_hex` 不符报
    /// [`IoErrorCode::SourceChanged`]（阶段 [`Stage::Identity`]）。
    pub fn from_digest(bytes: Vec<u8>, expected_sha_hex: &str) -> Result<Self, IoError> {
        if bytes.is_empty() {
            return Err(IoError::new(Stage::Open, IoErrorCode::Corrupt));
        }
        let digest = Sha256::digest(&bytes);
        let computed: String = digest.iter().fold(String::with_capacity(64), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        });
        if !computed.eq_ignore_ascii_case(expected_sha_hex) {
            return Err(IoError::with_note(
                Stage::Identity,
                IoErrorCode::SourceChanged,
                "核验字节摘要与预期不一致",
            ));
        }
        Ok(Self {
            identity: ContentIdentity(digest.into()),
            bytes: Arc::new(bytes),
        })
    }

    /// 从**已打开的句柄**读入受限字节（C31/T07）。
    ///
    /// 调用方先在同一个句柄上取得长度上界并**租好额度**，再把句柄交进来；
    /// 这里只在该句柄内按 `bound` 限读，不再另开路径。这样消除"按路径元数据
    /// 预占额度、再按路径另开句柄读取"之间文件被替换／增长而超租的窗口。
    /// `bound` 已是调用方租到的字节数，读入总量绝不超过它。
    ///
    /// # Errors
    ///
    /// 读失败按 [`IoErrorCode::ReadFailed`] 分类；实际读入超过 `bound` 报
    /// [`IoErrorCode::MemoryBudget`]；空文件报 [`IoErrorCode::Corrupt`]。
    pub fn read_from(mut file: File, bound: u64) -> Result<Self, IoError> {
        if bound == 0 {
            return Err(IoError::with_note(
                Stage::Open,
                IoErrorCode::MemoryBudget,
                "已租的输入额度为零",
            ));
        }
        let Ok(capacity) = usize::try_from(bound) else {
            return Err(IoError::with_note(
                Stage::Open,
                IoErrorCode::MemoryBudget,
                "输入额度超过可寻址范围",
            ));
        };
        // 同一句柄的 metadata 只作容量提示：按提示预分配可避免大文件反复扩容后
        // 在分配器里留下多片空区；实际读入仍严格受 `bound` 限制。
        let hint = file.metadata().map_or(0, |m| m.len());
        let initial = usize::try_from(hint.min(bound)).unwrap_or(0).min(capacity);
        let mut buf = Vec::with_capacity(initial.max(capacity.min(256 * 1024)));
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            let read = file
                .read(&mut chunk)
                .map_err(|e| classify_open_error(e.kind()))?;
            if read == 0 {
                break;
            }
            let total = u64::try_from(buf.len())
                .unwrap_or(u64::MAX)
                .saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            if total > bound {
                return Err(IoError::with_note(
                    Stage::Open,
                    IoErrorCode::MemoryBudget,
                    "实际读入字节数超过已租额度",
                ));
            }
            buf.extend_from_slice(&chunk[..read]);
        }
        if buf.is_empty() {
            return Err(IoError::new(Stage::Open, IoErrorCode::Corrupt));
        }
        let identity = ContentIdentity(Sha256::digest(&buf).into());
        Ok(Self {
            bytes: Arc::new(buf),
            identity,
        })
    }

    /// 直接从已有字节建立输入（测试与"同一份缓冲被多处复用"的场景）。
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        let identity = ContentIdentity(Sha256::digest(&bytes).into());
        Self {
            bytes: Arc::new(bytes),
            identity,
        }
    }

    /// 同一身份下换用另一份字节会立刻被发现：这是 2.3 的复用前提。
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.bytes.as_slice()
    }

    #[must_use]
    pub fn identity(&self) -> ContentIdentity {
        self.identity
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl core::fmt::Debug for ReadOnlyInput {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "ReadOnlyInput {{ bytes: {}, {} }}",
            self.bytes.len(),
            self.identity.short_label()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("lumicraft-io-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn identity_is_content_hash_and_stable() {
        let a = ReadOnlyInput::from_bytes(b"hello".to_vec());
        let b = ReadOnlyInput::from_bytes(b"hello".to_vec());
        let c = ReadOnlyInput::from_bytes(b"hellp".to_vec());
        assert_eq!(a.identity(), b.identity());
        assert_ne!(a.identity(), c.identity());
        assert!(a.identity().short_label().starts_with("sha256:"));
    }

    #[test]
    fn missing_and_oversize_are_distinct_from_corrupt() {
        let dir = tmpdir("classify");
        let missing = dir.join("nope.png");
        let e = ReadOnlyInput::open(&missing, DEFAULT_MAX_SOURCE_BYTES).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::NotFound);
        assert_eq!(e.stage(), Stage::Open);

        let empty = dir.join("empty.png");
        std::fs::write(&empty, b"").unwrap();
        let e2 = ReadOnlyInput::open(&empty, DEFAULT_MAX_SOURCE_BYTES).unwrap_err();
        assert_eq!(e2.code(), IoErrorCode::Corrupt);

        let small = dir.join("small.png");
        std::fs::write(&small, b"\x89PNG\r\n\x1a\nrest").unwrap();
        let e3 = ReadOnlyInput::open(&small, 4).unwrap_err();
        assert_eq!(e3.code(), IoErrorCode::MemoryBudget);
        // 预算不足不能和"格式不支持"混为一类
        assert_ne!(e3.code(), IoErrorCode::UnsupportedFormat);
    }

    #[test]
    fn permission_denied_is_not_not_found() {
        let dir = tmpdir("perm");
        let f = dir.join("locked.bin");
        let mut h = File::create(&f).unwrap();
        h.write_all(b"\x89PNG\r\n\x1a\ndata").unwrap();
        drop(h);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
            // root 会绕过权限位；探测不到 uid 时跳过而不是硬断言，避免环境差异造成假失败
            let uid = std::process::Command::new("id")
                .arg("-u")
                .output()
                .ok()
                .map(|o| o.stdout);
            if let Some(uid) = uid
                && uid.as_slice() != b"0\n"
            {
                let e = ReadOnlyInput::open(&f, DEFAULT_MAX_SOURCE_BYTES);
                assert!(
                    matches!(e, Err(ref x) if x.code() == IoErrorCode::Permission),
                    "无权限应报 permission，实际 {e:?}"
                );
            }
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        std::fs::remove_file(&f).ok();
    }

    #[test]
    fn same_size_same_mtime_replacement_changes_identity() {
        // 2.3 的前置：原地改写而 size/mtime 都不变时，身份必须变
        let dir = tmpdir("swap");
        let f = dir.join("src.png");
        std::fs::write(&f, b"\x89PNG\r\n\x1a\nAAAA").unwrap();
        let before = ReadOnlyInput::open(&f, DEFAULT_MAX_SOURCE_BYTES).unwrap();
        // 睡眠让 mtime 有可能不同：即便如此，size/mtime 也不是身份的证明
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&f, b"\x89PNG\r\n\x1a\nBBBB").unwrap();
        let after = ReadOnlyInput::open(&f, DEFAULT_MAX_SOURCE_BYTES).unwrap();
        assert_eq!(
            before.len(),
            after.len(),
            "替换前后字节数必须相同，才叫同尺寸改写"
        );
        assert_ne!(
            before.identity(),
            after.identity(),
            "同尺寸原地改写必须改变内容身份"
        );
    }

    #[test]
    fn debug_label_has_no_path() {
        let dir = tmpdir("nopath");
        let f = dir.join("secret-name.png");
        std::fs::write(&f, b"\x89PNG\r\n\x1a\nx").unwrap();
        let input = ReadOnlyInput::open(&f, DEFAULT_MAX_SOURCE_BYTES).unwrap();
        let text = format!("{input:?}");
        assert!(!text.contains("secret-name"), "Debug 泄露文件名: {text}");
        assert!(!text.contains("lumicraft-io-"), "Debug 泄露目录: {text}");
    }

    #[test]
    fn read_from_uses_single_handle_and_respects_reserved_bound() {
        let dir = tmpdir("read-from-bound");
        let f = dir.join("data.bin");
        let payload = b"0123456789abcdef";
        std::fs::write(&f, payload).unwrap();
        let file = std::fs::File::open(&f).unwrap();
        let input = ReadOnlyInput::read_from(file, payload.len() as u64).unwrap();
        assert_eq!(input.bytes(), payload);
        // 与 open 同内容必须同身份。
        let via_open = ReadOnlyInput::open(&f, DEFAULT_MAX_SOURCE_BYTES).unwrap();
        assert_eq!(input.identity(), via_open.identity());
    }

    #[test]
    fn read_from_rejects_zero_bound_and_short_read_overrun() {
        let dir = tmpdir("read-from-overrun");
        let f = dir.join("data.bin");
        std::fs::write(&f, b"12345").unwrap();
        // 零额度拒绝。
        let file = std::fs::File::open(&f).unwrap();
        assert!(ReadOnlyInput::read_from(file, 0).is_err());
        // 额度小于实际内容：同句柄读入超限即拒绝，不另开路径。
        let file = std::fs::File::open(&f).unwrap();
        assert!(ReadOnlyInput::read_from(file, 3).is_err());
    }
}
