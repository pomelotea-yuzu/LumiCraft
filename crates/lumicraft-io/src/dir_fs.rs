//! V4-02 · 目录句柄上的相对文件操作：迁移出片的暂存、原子无覆盖发布与清理。
//!
//! 仅封装 libc 的 `openat`/`fstatat`/`linkat`/`unlinkat` 目录句柄原语；其余逻辑保持安全。
#![allow(unsafe_code, reason = "目录句柄相对操作需要直接调用 POSIX *at 原语")]
//!
//! 所有实际操作都相对同一个已核对身份的目录句柄执行，目标路径被替换或出现同名文件
//! 时停住，不会把旧目录或别的目录当成授权目标。

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

/// 目录身份：规范路径 + 设备号 + inode。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirIdentity {
    pub canonical: String,
    pub device: u64,
    pub inode: u64,
}

impl DirIdentity {
    /// 稳定字符串（`canonical:device:inode`），用于持久授权与领取时复核。
    #[must_use]
    pub fn as_string(&self) -> String {
        format!("{}:{}:{}", self.canonical, self.device, self.inode)
    }

    /// 解析稳定字符串；格式不符返回 `None`。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (rest, inode) = text.rsplit_once(':')?;
        let (canonical, device) = rest.rsplit_once(':')?;
        Some(Self {
            canonical: canonical.to_string(),
            device: device.parse().ok()?,
            inode: inode.parse().ok()?,
        })
    }
}

/// 打开的目录句柄（持有 fd，所有操作用 `*at` 相对它执行）。
#[derive(Debug)]
pub struct DirHandle {
    file: File,
    path: PathBuf,
    identity: DirIdentity,
}

impl DirHandle {
    /// 打开目录并记录身份（规范路径、设备号、inode）。
    ///
    /// # Errors
    ///
    /// 目录不存在、不可打开或无法规范化。
    pub fn open(dir: &Path) -> io::Result<Self> {
        let canonical = std::fs::canonicalize(dir)?;
        let c = CString::new(canonical.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "dir path"))?;
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let meta = file.metadata()?;
        let identity = DirIdentity {
            canonical: canonical.to_string_lossy().to_string(),
            device: meta.dev(),
            inode: meta.ino(),
        };
        Ok(Self {
            file,
            path: canonical,
            identity,
        })
    }

    #[must_use]
    pub fn identity(&self) -> &DirIdentity {
        &self.identity
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 目录路径当前是否仍解析到同一身份（目录被替换或挂载变化时返回 false）。
    #[must_use]
    pub fn still_resolves(&self) -> bool {
        std::fs::canonicalize(&self.path).is_ok_and(|canon| canon == self.path)
            && std::fs::metadata(&self.path).is_ok_and(|meta| {
                meta.dev() == self.identity.device && meta.ino() == self.identity.inode
            })
    }

    fn c_name(name: &str) -> io::Result<CString> {
        CString::new(name.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "file name"))
    }

    /// 相对句柄判断条目是否存在（不跟随末级符号链接）。
    ///
    /// # Errors
    ///
    /// 名称非法或 `fstatat` 失败（非 `NotFound`）。
    pub fn exists(&self, name: &str) -> io::Result<bool> {
        let c = Self::c_name(name)?;
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                c.as_ptr(),
                &raw mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            Ok(false)
        } else {
            Err(error)
        }
    }

    /// 独占新建文件（存在即失败），相对句柄。
    ///
    /// # Errors
    ///
    /// 已存在、无权限或 IO 失败。
    pub fn create_new(&self, name: &str) -> io::Result<File> {
        let c = Self::c_name(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o644,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// 只读打开既有文件（不跟随末级符号链接）。
    ///
    /// # Errors
    ///
    /// 不存在、是链接或 IO 失败。
    pub fn open_read(&self, name: &str) -> io::Result<File> {
        let c = Self::c_name(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                c.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// 以写方式重开既有暂存文件（不跟随链接）。
    ///
    /// # Errors
    ///
    /// 不存在、是链接或 IO 失败。
    pub fn open_write(&self, name: &str) -> io::Result<File> {
        let c = Self::c_name(name)?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                c.as_ptr(),
                libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// 原子无覆盖发布：把句柄内暂存名硬链接为目标名（目标存在即失败）。
    ///
    /// # Errors
    ///
    /// 目标已存在、跨卷或 IO 失败。
    pub fn link_exclusive(&self, from: &str, to: &str) -> io::Result<()> {
        let source = Self::c_name(from)?;
        let target = Self::c_name(to)?;
        let rc = unsafe {
            libc::linkat(
                self.file.as_raw_fd(),
                source.as_ptr(),
                self.file.as_raw_fd(),
                target.as_ptr(),
                0,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// 删除句柄内已知名称的条目（只用于本次尝试自有文件）。
    ///
    /// # Errors
    ///
    /// 名称非法或删除失败。
    pub fn unlink(&self, name: &str) -> io::Result<()> {
        let c = Self::c_name(name)?;
        let rc = unsafe { libc::unlinkat(self.file.as_raw_fd(), c.as_ptr(), 0) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// 同步目录条目。
    ///
    /// # Errors
    ///
    /// `fsync` 失败。
    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }
}
