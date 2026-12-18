//! C27 · 有界、可取消、单句柄的原片身份核验。
//!
//! 与 `export_manifest::digest_bounded` 不同：这里**先开一个只读句柄**，从同一句柄取
//! 元数据、判定普通文件、逐块限读并累计上限；换意图（取消）立刻停。目录候选还要求
//! 解析结果落在所选根内，拒绝逃出根的路径。核验不解码、不查档、不写库。
//!
//! 结果必须**显式区分**：可用（含可信绑定）、缺路径、内容不符、未核验占位、可重试
//! 错误。后几类绝不降为"普通路径"去走首次建档或无档退路。

use std::io::Read;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::archive::SourceBinding;
use crate::error::ServiceError;

/// 一次核验的结论。五种状态不可互相代替。
#[derive(Debug, Clone, PartialEq)]
pub enum Verification {
    /// 解析成功。带本次读取同一份字节的绑定；若给出了预期，则摘要已核对一致。
    Verified(SourceBinding),
    /// 路径不存在、不可打开或不是普通文件。
    Missing,
    /// 路径可打开，但内容与预期摘要不同（同名替换／被改）。
    Mismatch,
    /// 没有可信预期摘要；只能作为"身份未核验"占位，不认领旧星标或编辑。
    Unverified(SourceBinding),
    /// 预算不足或读取失败，可重试；不改变任何分类。
    Retryable(ServiceError),
}

impl Verification {
    #[must_use]
    pub const fn is_usable(&self) -> bool {
        matches!(self, Self::Verified(_) | Self::Unverified(_))
    }

    /// 供 UI 与定向验证的稳定原因码。
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::Verified(_) => "ok",
            Self::Missing => "source.missing",
            Self::Mismatch => "source.mismatch",
            Self::Unverified(_) => "source.unverified",
            Self::Retryable(_) => "source.retryable",
        }
    }
}

/// 路径必须落在根内：只按词法规范化与真实路径双重核对，不接受逃出所选根的结果。
fn resolve_within(path: &Path, root: Option<&Path>) -> Result<PathBuf, Verification> {
    let canonical = path.canonicalize().map_err(|_| Verification::Missing)?;
    if let Some(root) = root {
        let root = root.canonicalize().map_err(|_| Verification::Missing)?;
        if !canonical.starts_with(&root) {
            return Err(Verification::Missing);
        }
    }
    Ok(canonical)
}

/// 核验一个候选路径。
///
/// `expected` 为旧身份（规范路径 + 可信摘要）。给了就必须在读取字节上核对摘要一致；
/// 没给则只建立新绑定并标为 [`Verification::Unverified`]。`still_current` 每次读块前
/// 调用，返回 false 立即以可重试的过期错误停。`max_bytes` 是累计读取硬上限。
#[must_use]
pub fn verify_source(
    path: &Path,
    root: Option<&Path>,
    expected: Option<&SourceBinding>,
    max_bytes: u64,
    still_current: &impl Fn() -> bool,
) -> Verification {
    verify_core(path, root, expected, max_bytes, still_current, false).0
}

/// V3-13/2.2：核验并**返回同一份已核验字节**，供调用方直接解码。
///
/// 与 [`verify_source`] 共用同一单句柄、限长、取消接缝，区别只在把读到的字节缓冲一并带回。
/// 消费者因此不必"核对后再按路径重开"，从类型上消除同名替换的 TOCTOU 窗口。
/// 只有 `Verified`／`Unverified` 才带字节；其余分类字节为空。
#[must_use]
pub fn verify_source_with_bytes(
    path: &Path,
    root: Option<&Path>,
    expected: Option<&SourceBinding>,
    max_bytes: u64,
    still_current: &impl Fn() -> bool,
) -> (Verification, Vec<u8>) {
    verify_core(path, root, expected, max_bytes, still_current, true)
}

#[allow(clippy::type_complexity, reason = "核验结论与字节是同一操作的两个产物")]
fn verify_core(
    path: &Path,
    root: Option<&Path>,
    expected: Option<&SourceBinding>,
    max_bytes: u64,
    still_current: &impl Fn() -> bool,
    keep_bytes: bool,
) -> (Verification, Vec<u8>) {
    if !still_current() {
        return (
            Verification::Retryable(ServiceError::Stale("verify.intent")),
            Vec::new(),
        );
    }
    let canonical = match resolve_within(path, root) {
        Ok(p) => p,
        Err(reason) => return (reason, Vec::new()),
    };
    // 单句柄：元数据与逐块读都来自同一个打开对象，不让路径在两者之间被替换。
    let Ok(file) = std::fs::File::open(&canonical) else {
        return (Verification::Missing, Vec::new());
    };
    let Ok(meta) = file.metadata() else {
        return (Verification::Missing, Vec::new());
    };
    let file_type = meta.file_type();
    if !file_type.is_file() || file_type.is_socket() || file_type.is_fifo() || file_type.is_dir() {
        return (Verification::Missing, Vec::new());
    }
    let declared = meta.len();
    if declared > max_bytes {
        return (
            Verification::Retryable(ServiceError::Budget("verify.source.limit")),
            Vec::new(),
        );
    }

    let mut reader = file;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_u64;
    let mut bytes = Vec::new();
    loop {
        if !still_current() {
            return (
                Verification::Retryable(ServiceError::Stale("verify.intent")),
                Vec::new(),
            );
        }
        let Ok(read) = reader.read(&mut buffer) else {
            return (
                Verification::Retryable(ServiceError::Fault("verify.read")),
                Vec::new(),
            );
        };
        if read == 0 {
            break;
        }
        total = match total.checked_add(read as u64) {
            Some(t) if t <= max_bytes => t,
            _ => {
                return (
                    Verification::Retryable(ServiceError::Budget("verify.source.limit")),
                    Vec::new(),
                );
            }
        };
        hasher.update(&buffer[..read]);
        if keep_bytes {
            bytes.extend_from_slice(&buffer[..read]);
        }
    }
    // 读取期间文件被追长：以实际读到的字节为准，但超过累计上限已在上一步拒绝。
    let _ = declared;
    if total == 0 && declared != 0 {
        return (
            Verification::Retryable(ServiceError::Fault("verify.short_read")),
            Vec::new(),
        );
    }
    let digest = hasher.finalize();
    let mut sha = String::with_capacity(64);
    for byte in &digest {
        let _ = std::fmt::Write::write_fmt(&mut sha, format_args!("{byte:02x}"));
    }
    let binding = SourceBinding::new(canonical, sha);
    let verdict = match expected {
        Some(want) if want.sha256.eq_ignore_ascii_case(&binding.sha256) => {
            Verification::Verified(binding)
        }
        Some(_) => Verification::Mismatch,
        None => Verification::Unverified(binding),
    };
    let bytes = if verdict.is_usable() {
        bytes
    } else {
        Vec::new()
    };
    (verdict, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lumicraft-c27-verify-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha_of(bytes: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(bytes);
        let d = h.finalize();
        let mut out = String::with_capacity(64);
        for b in &d {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
        }
        out
    }

    #[test]
    fn verify_matches_expected_and_detects_replacement() {
        let dir = temp_dir("match");
        let path = dir.join("a.png");
        fs::write(&path, b"photo-a").unwrap();
        let canonical = path.canonicalize().unwrap();
        let expect = SourceBinding::new(canonical, sha_of(b"photo-a"));
        let yes = AtomicBool::new(true);
        let got = verify_source(&path, None, Some(&expect), 1 << 20, &|| {
            yes.load(Ordering::SeqCst)
        });
        assert_eq!(got, Verification::Verified(expect.clone()));

        fs::write(&path, b"photo-B").unwrap();
        let got = verify_source(&path, None, Some(&expect), 1 << 20, &|| {
            yes.load(Ordering::SeqCst)
        });
        assert_eq!(got, Verification::Mismatch);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn with_bytes_reuses_exact_verified_buffer() {
        // V3-13/2.2：核验成功后带回的字节必须就是本轮读到的内容；未验/不符不带字节。
        let dir = temp_dir("bytes");
        let path = dir.join("a.png");
        fs::write(&path, b"photo-a").unwrap();
        let canonical = path.canonicalize().unwrap();
        let expect = SourceBinding::new(canonical, sha_of(b"photo-a"));
        let yes = AtomicBool::new(true);
        let (v, bytes) = verify_source_with_bytes(&path, None, Some(&expect), 1 << 20, &|| {
            yes.load(Ordering::SeqCst)
        });
        assert_eq!(v, Verification::Verified(expect.clone()));
        assert_eq!(bytes, b"photo-a");

        // 同名替换：核验不符，且不返回可能被误用的字节。
        fs::write(&path, b"photo-B").unwrap();
        let (v2, bytes2) = verify_source_with_bytes(&path, None, Some(&expect), 1 << 20, &|| {
            yes.load(Ordering::SeqCst)
        });
        assert_eq!(v2, Verification::Mismatch);
        assert_eq!(bytes2, Vec::<u8>::new());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_and_unverified_are_distinct() {
        let dir = temp_dir("missing");
        let path = dir.join("gone.png");
        let yes = AtomicBool::new(true);
        assert_eq!(
            verify_source(&path, None, None, 1 << 20, &|| yes.load(Ordering::SeqCst)),
            Verification::Missing
        );
        let present = dir.join("new.png");
        fs::write(&present, b"x").unwrap();
        let got = verify_source(&present, None, None, 1 << 20, &|| {
            yes.load(Ordering::SeqCst)
        });
        assert!(matches!(got, Verification::Unverified(_)));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn outside_root_and_cancel_are_rejected() {
        let dir = temp_dir("root");
        let root = dir.join("root");
        let other = dir.join("other");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&other).unwrap();
        let outside = other.join("x.png");
        fs::write(&outside, b"x").unwrap();
        let yes = AtomicBool::new(true);
        assert_eq!(
            verify_source(&outside, Some(&root), None, 1 << 20, &|| yes
                .load(Ordering::SeqCst)),
            Verification::Missing
        );
        let no = AtomicBool::new(false);
        let inside = root.join("y.png");
        fs::write(&inside, b"y").unwrap();
        assert!(matches!(
            verify_source(&inside, Some(&root), None, 1 << 20, &|| no
                .load(Ordering::SeqCst)),
            Verification::Retryable(_)
        ));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cumulative_limit_rejects_oversize() {
        let dir = temp_dir("limit");
        let path = dir.join("big.png");
        fs::write(&path, vec![0_u8; 4096]).unwrap();
        let yes = AtomicBool::new(true);
        assert!(matches!(
            verify_source(&path, None, None, 1024, &|| yes.load(Ordering::SeqCst)),
            Verification::Retryable(_)
        ));
        fs::remove_dir_all(dir).unwrap();
    }
}
