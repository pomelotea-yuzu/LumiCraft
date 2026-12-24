//! 字节重取与身份核对（任务 2.3、V03）。
//!
//! 用类型把契约钉住：**解码入口只接受 [`VerifiedBytes`]**，而它只能由"已比对过内容身份"
//! 的路径构造出来。于是"校验过路径之后再按路径开一次"这种写法在类型上就走不通。

use std::path::Path;

use crate::error::{IoError, IoErrorCode, Stage};
use crate::input::{ContentIdentity, ReadOnlyInput};

/// 已与既定身份核对过的只读字节。
pub struct VerifiedBytes {
    input: ReadOnlyInput,
    identity: ContentIdentity,
}

impl VerifiedBytes {
    /// 包装一个刚读入的缓冲，并当场核对身份。
    ///
    /// # Errors
    ///
    /// 身份不符返回 [`IoErrorCode::SourceChanged`]（阶段 [`Stage::Identity`]）；
    /// 读不了则沿用 [`crate::error::classify_open_error`] 的分类。
    pub fn new(input: ReadOnlyInput, expected: ContentIdentity) -> Result<Self, IoError> {
        if input.identity() != expected {
            return Err(IoError::with_note(
                Stage::Identity,
                IoErrorCode::SourceChanged,
                "重读内容与既定身份不一致",
            ));
        }
        Ok(Self {
            identity: expected,
            input,
        })
    }

    /// 供会话首次建立身份时使用：不比对，直接采纳本次读入为基准。
    #[must_use]
    pub fn establish(input: ReadOnlyInput) -> Self {
        let identity = input.identity();
        Self { input, identity }
    }

    #[must_use]
    pub fn identity(&self) -> ContentIdentity {
        self.identity
    }

    /// 只有核对过的字节才可交给解码器。
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.input.bytes()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.input.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.input.is_empty()
    }
}

impl core::fmt::Debug for VerifiedBytes {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "VerifiedBytes {{ {} bytes, {} }}",
            self.input.len(),
            self.identity.short_label()
        )
    }
}

/// 重新打开并核对：导出执行前必须走这里（设计稿 §2）。
///
/// `size`/`mtime` 未参与判定：同尺寸原地改写也要能被拒。
///
/// # Errors
///
/// 文件被删、权限变化、内容变化分别返回 `not_found` / `permission` / `source_changed`。
pub fn reopen_and_verify(
    path: &Path,
    expected: ContentIdentity,
    max_bytes: u64,
) -> Result<VerifiedBytes, IoError> {
    let input = ReadOnlyInput::open(path, max_bytes)?;
    VerifiedBytes::new(input, expected)
}

/// 会话内继续复用已核对的输入（预览不逐帧重读磁盘）。
///
/// # Errors
///
/// 缓冲身份与会话基准不符时报 `source_changed`。
pub fn reuse_session(
    input: &ReadOnlyInput,
    session_identity: ContentIdentity,
) -> Result<VerifiedBytes, IoError> {
    VerifiedBytes::new(input.clone(), session_identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("lumicraft-verify-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn same_size_same_prefix_replacement_is_rejected() {
        // V03 的核心用例：同尺寸、同为 PNG 魔数开头的原地替换
        let dir = tmpdir("swap");
        let f = dir.join("a.png");
        std::fs::write(&f, [PNG, b"AAAA"].concat()).unwrap();
        let session = ReadOnlyInput::open(&f, 1 << 20).unwrap();
        let id = session.identity();
        std::fs::write(&f, [PNG, b"BBBB"].concat()).unwrap();
        let err = reopen_and_verify(&f, id, 1 << 20).unwrap_err();
        assert_eq!(err.stage(), Stage::Identity);
        assert_eq!(err.code(), IoErrorCode::SourceChanged);
        assert_eq!(
            session.len(),
            usize::try_from(f.metadata().unwrap().len()).unwrap_or(usize::MAX),
            "尺寸确实没变"
        );
    }

    #[test]
    fn deleted_and_unreadable_keep_their_own_codes() {
        let dir = tmpdir("gone");
        let f = dir.join("b.png");
        std::fs::write(&f, [PNG, b"x"].concat()).unwrap();
        let id = ReadOnlyInput::open(&f, 1 << 20).unwrap().identity();
        std::fs::remove_file(&f).unwrap();
        let e = reopen_and_verify(&f, id, 1 << 20).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::NotFound, "删除要报 not_found: {e}");
    }

    #[test]
    fn verified_bytes_are_the_only_way_to_reach_the_decoder() {
        let dir = tmpdir("typed");
        let f = dir.join("c.png");
        std::fs::write(&f, [PNG, b"data"].concat()).unwrap();
        let session = ReadOnlyInput::open(&f, 1 << 20).unwrap();
        let verified = VerifiedBytes::establish(session.clone());
        assert_eq!(verified.bytes(), [PNG, b"data"].concat().as_slice());
        // 路径换了但内容相同：身份仍成立，可这是"同一份字节"而不是"同一个路径"
        let f2 = dir.join("moved.png");
        std::fs::copy(&f, &f2).unwrap();
        let again = reopen_and_verify(&f2, verified.identity(), 1 << 20).unwrap();
        assert_eq!(again.identity(), verified.identity());
    }

    #[test]
    fn reuse_session_shares_verified_buffer_and_rejects_other_identity() {
        let dir = tmpdir("reuse");
        let f = dir.join("f.png");
        std::fs::write(&f, [PNG, b"data"].concat()).unwrap();
        let session = ReadOnlyInput::open(&f, 1 << 20).unwrap();
        let reused = reuse_session(&session, session.identity()).unwrap();
        assert_eq!(reused.bytes().as_ptr(), session.bytes().as_ptr());
        assert_eq!(reused.bytes(), session.bytes());
        let other = ReadOnlyInput::from_bytes([PNG, b"evil"].concat());
        assert!(reuse_session(&session, other.identity()).is_err());
    }

    #[test]
    fn from_digest_reuses_buffer_and_rejects_changed_bytes() {
        // V3-13/2.2：已核验字节直接构造输入，摘要一致才通过，避免按路径重开。
        let session = ReadOnlyInput::open(
            &{
                let dir = tmpdir("digest");
                let f = dir.join("e.png");
                std::fs::write(&f, [PNG, b"data"].concat()).unwrap();
                f
            },
            1 << 20,
        )
        .unwrap();
        let expected = session.identity().as_hex();
        let again = ReadOnlyInput::from_digest([PNG, b"data"].concat(), &expected).unwrap();
        assert_eq!(again.identity(), session.identity());
        assert_eq!(again.bytes(), [PNG, b"data"].concat());
        // 摘要不符拒绝；空字节拒绝。
        assert!(ReadOnlyInput::from_digest([PNG, b"evil"].concat(), &expected).is_err());
        assert!(ReadOnlyInput::from_digest(Vec::new(), &expected).is_err());
    }

    #[test]
    fn path_swap_after_verification_cannot_be_reread() {
        // 校验之后再换路径内容：后续消费只能用已核对的字节
        let dir = tmpdir("late");
        let f = dir.join("d.png");
        std::fs::write(&f, [PNG, b"GOOD"].concat()).unwrap();
        let verified = reopen_and_verify(
            &f,
            ReadOnlyInput::open(&f, 1 << 20).unwrap().identity(),
            1 << 20,
        )
        .expect("首次核对通过");
        std::fs::write(&f, [PNG, b"EVIL"].concat()).unwrap();
        // 已核对缓冲不受影响：它持有的就是当初那份字节
        assert_eq!(verified.bytes(), [PNG, b"GOOD"].concat().as_slice());
        // 而任何"再读一次"都必须重新过身份这道门
        assert!(reopen_and_verify(&f, verified.identity(), 1 << 20).is_err());
    }
}
