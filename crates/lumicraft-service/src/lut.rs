//! C13 · 本机 LUT 库：候选文件 → 私有规范对象 → 带租约的已核验绑定。
//!
//! 用户来源只在导入／重绑时读取一次；应用只保存有版本标签的规范二进制与索引，
//! 原字节、标题、来源路径都不入库。绑定按摘要与解释核对，强度变化复用同一持有者。

use std::fmt::Write as FmtWrite;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest as _, Sha256};

use lumicraft_core::{
    InputLease, LOCAL_LUT_CANONICAL_TAG, LOCAL_LUT_CANONICAL_VERSION, LOCAL_LUT_INTERPRETATION,
    LocalLutRef, LutCube, LutError, LutStackEntry, VerifiedLut,
};
use lumicraft_io::{CubeError, CubeLimits, CubeReader, cube_sample_bytes, cube_sample_count};

use crate::archive::{Archive, ArchiveError, LutAsset, LutIssue, LutQuery};
use crate::budget::{BudgetKind, ResourceBudget};
use crate::error::ServiceError;
use crate::{EditorService, lock};

static ASSET_SEQ: AtomicU64 = AtomicU64::new(0);

fn new_asset_id() -> String {
    let seq = ASSET_SEQ.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("lut-{nanos:016x}-{seq:08x}")
}

/// 导入结果：索引记录与短内容标识（同名异表在界面上靠它区分）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutImport {
    pub asset: LutAsset,
    pub short_digest: String,
    /// V4-13：按规范表摘要命中已有条目（同内容复用，不新建对象）。
    pub duplicate: bool,
}

/// 一次已准备的 LUT 绑定：表与租约的共享持有者，可克隆进票与计划。
pub type PreparedLut = VerifiedLut;

#[derive(Debug)]
struct PreparedEntry {
    reference: LocalLutRef,
    lut: PreparedLut,
}

/// 把摘要按小写十六进制写出；与 C11 清单同一写法，避免 `GenericArray` 的格式化差异。
fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        let _ = FmtWrite::write_fmt(&mut out, format_args!("{byte:02x}"));
    }
    out
}

/// LUT 库：应用数据根 + 索引 + 预算；只由服务持有。
#[derive(Debug)]
pub struct LutLibrary {
    data_dir: PathBuf,
    archive: Arc<Archive>,
    budget: Arc<ResourceBudget>,
    prepared: Mutex<Option<PreparedEntry>>,
}

impl LutLibrary {
    /// 在已接入存档的服务里建立 LUT 库；索引表随档库 v4 一起存在。
    #[must_use]
    pub fn new(data_dir: &Path, archive: Arc<Archive>, budget: Arc<ResourceBudget>) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            archive,
            budget,
            prepared: Mutex::new(None),
        }
    }

    /// 已接入的档库工作区目录（`resource_catalog` 用它定位应用数据根）。
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// 从用户选择的单个文件导入。来源只读，不写进索引；内容身份只认规范字节。
    ///
    /// # Errors
    ///
    /// 文件不可读、格式不受支持、额度不足或索引失败。
    pub fn import(&self, path: &Path, name: impl AsRef<str>) -> Result<LutImport, ServiceError> {
        let name =
            normalize_name(name.as_ref()).ok_or(ArchiveError::Lut(LutIssue::InvalidAsset))?;
        let file =
            File::open(path).map_err(|_| ServiceError::External("candidate_unreadable".into()))?;
        let raw_len = file
            .metadata()
            .map_err(|_| ServiceError::External("candidate_unreadable".into()))?
            .len();
        let mut reader = CubeReader::new(BufReader::new(file), CubeLimits::default());
        let header = reader.read_header()?;
        let table_bytes = cube_sample_bytes(header.size).ok_or(CubeError::InvalidSize)?;
        // 原文本与规范表同时计账；先租后分配，准备完临时额度即归还。
        let _raw_lease = self.budget.try_acquire(BudgetKind::External, raw_len)?;
        let _table_lease = self.budget.try_acquire(BudgetKind::External, table_bytes)?;
        let mut samples =
            Vec::with_capacity(cube_sample_count(header.size).ok_or(CubeError::InvalidSize)?);
        reader.read_samples(&header, &mut samples)?;
        let cube = LutCube::new(header.size, Arc::from(samples))
            .map_err(|_| ServiceError::Lut(LutError::InvalidCanonicalSize))?;

        let asset_id = new_asset_id();
        let canonical_len = u64::try_from(cube.canonical_len()).unwrap_or(u64::MAX);
        let digest = self.publish_object(&asset_id, &cube, canonical_len, 1)?;
        // V4-13：规范表摘要命中已有条目时按重复返回；若旧对象已失联或损坏，
        // 把刚发布的新对象接回原条目（重连按内容核验恢复原引用、解释、强度、顺序与范围）。
        if let Some(existing) = self
            .archive
            .lut_asset_by_content(&digest, LOCAL_LUT_INTERPRETATION)?
        {
            if self.diagnose_asset(&existing).is_ok() {
                self.remove_object_dir(&asset_id);
                return Ok(LutImport {
                    asset: existing,
                    short_digest: short_digest(&digest),
                    duplicate: true,
                });
            }
            let location = format!("{}/{asset_id}/v1.lut", crate::archive::LUT_ASSET_DIR);
            if let Err(error) = self.archive.rebind_lut_asset(
                &existing.asset_id,
                &existing.content_sha256,
                &location,
                canonical_len,
            ) {
                self.remove_object_dir(&asset_id);
                return Err(error.into());
            }
            self.invalidate_prepared(&existing.content_sha256);
            let updated = self
                .archive
                .lut_asset(&existing.asset_id)?
                .ok_or(ArchiveError::Rejected)?;
            return Ok(LutImport {
                asset: updated,
                short_digest: short_digest(&digest),
                duplicate: true,
            });
        }
        let location = format!("{}/{asset_id}/v1.lut", crate::archive::LUT_ASSET_DIR);
        let asset = LutAsset::new(asset_id, name, digest.clone(), canonical_len, location)
            .map_err(ArchiveError::Lut)?;
        match self.archive.insert_lut_asset(&asset) {
            Ok(()) => {}
            Err(ArchiveError::Lut(LutIssue::DuplicateContent)) => {
                let existing = self
                    .archive
                    .lut_asset_by_content(&digest, LOCAL_LUT_INTERPRETATION)?
                    .ok_or(ArchiveError::Lut(LutIssue::DuplicateContent))?;
                self.remove_object_dir(&asset.asset_id);
                return Ok(LutImport {
                    asset: existing,
                    short_digest: short_digest(&digest),
                    duplicate: true,
                });
            }
            Err(error) => {
                self.remove_object_dir(&asset.asset_id);
                return Err(error.into());
            }
        }
        Ok(LutImport {
            asset,
            short_digest: short_digest(&digest),
            duplicate: false,
        })
    }

    /// V4-21/任务7 · 导入分享包携带的规范化对象（不经 cube 解析；摘要与身份由
    /// 调用方按清单核对）。同内容条目按既有口径复用；失败只清本次创建的对象。
    ///
    /// # Errors
    ///
    /// 名称非法、字节数非法或索引失败。
    pub fn import_canonical_bytes(
        &self,
        canonical: &[u8],
        name: impl AsRef<str>,
    ) -> Result<LutImport, ServiceError> {
        let name =
            normalize_name(name.as_ref()).ok_or(ArchiveError::Lut(LutIssue::InvalidAsset))?;
        if canonical.is_empty() {
            return Err(ServiceError::Lut(LutError::InvalidCanonicalLength));
        }
        let canonical_len = u64::try_from(canonical.len()).unwrap_or(u64::MAX);
        let asset_id = new_asset_id();
        let digest = self.publish_canonical_bytes(&asset_id, canonical)?;
        if let Some(existing) = self
            .archive
            .lut_asset_by_content(&digest, LOCAL_LUT_INTERPRETATION)?
        {
            if self.diagnose_asset(&existing).is_ok() {
                self.remove_object_dir(&asset_id);
                return Ok(LutImport {
                    asset: existing,
                    short_digest: short_digest(&digest),
                    duplicate: true,
                });
            }
            let location = format!("{}/{asset_id}/v1.lut", crate::archive::LUT_ASSET_DIR);
            if let Err(error) = self.archive.rebind_lut_asset(
                &existing.asset_id,
                &existing.content_sha256,
                &location,
                canonical_len,
            ) {
                self.remove_object_dir(&asset_id);
                return Err(error.into());
            }
            self.invalidate_prepared(&existing.content_sha256);
            let updated = self
                .archive
                .lut_asset(&existing.asset_id)?
                .ok_or(ArchiveError::Rejected)?;
            return Ok(LutImport {
                asset: updated,
                short_digest: short_digest(&digest),
                duplicate: true,
            });
        }
        let location = format!("{}/{asset_id}/v1.lut", crate::archive::LUT_ASSET_DIR);
        let asset = LutAsset::new(asset_id, name, digest.clone(), canonical_len, location)
            .map_err(ArchiveError::Lut)?;
        match self.archive.insert_lut_asset(&asset) {
            Ok(()) => Ok(LutImport {
                asset,
                short_digest: short_digest(&digest),
                duplicate: false,
            }),
            Err(error) => {
                self.remove_object_dir(&asset.asset_id);
                Err(error.into())
            }
        }
    }

    /// 写规范化字节到全新对象路径（临时文件 + 原子发布），返回摘要。
    fn publish_canonical_bytes(
        &self,
        asset_id: &str,
        bytes: &[u8],
    ) -> Result<String, ServiceError> {
        let dir = self
            .data_dir
            .join(crate::archive::LUT_ASSET_DIR)
            .join(asset_id);
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::Archive(ArchiveError::Unavailable("lut_dir")))?;
        let final_path = dir.join("v1.lut");
        let temp_path = dir.join(format!(".tmp-v1-{}", new_asset_id()));
        {
            let mut file = File::create(&temp_path)
                .map_err(|_| ServiceError::Archive(ArchiveError::Unavailable("lut_temp")))?;
            file.write_all(bytes)
                .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_object")))?;
            file.flush()
                .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_flush")))?;
            file.sync_all()
                .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_sync")))?;
        }
        std::fs::rename(&temp_path, &final_path)
            .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_publish")))?;
        Ok(hex_digest(Sha256::digest(bytes)))
    }

    /// 把规范对象写到私有数据根的临时文件，复核后原子发布。
    fn publish_object(
        &self,
        asset_id: &str,
        cube: &LutCube,
        expected_bytes: u64,
        revision: u32,
    ) -> Result<String, ServiceError> {
        let dir = self
            .data_dir
            .join(crate::archive::LUT_ASSET_DIR)
            .join(asset_id);
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::Archive(ArchiveError::Unavailable("lut_dir")))?;
        let final_path = dir.join(format!("v{revision}.lut"));
        let temp_path = dir.join(format!(".tmp-v{revision}-{}", new_asset_id()));
        let mut hasher = Sha256::new();
        let mut written = 0u64;
        {
            let mut file = File::create(&temp_path)
                .map_err(|_| ServiceError::Archive(ArchiveError::Unavailable("lut_temp")))?;
            let mut write_failure: Option<ServiceError> = None;
            let mut emit = |chunk: &[u8]| {
                hasher.update(chunk);
                if let Err(error) = file.write_all(chunk) {
                    write_failure = Some(ServiceError::Archive(ArchiveError::Write("lut_object")));
                    drop(error);
                    return;
                }
                written += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
            };
            cube.write_canonical(&mut emit);
            if let Some(error) = write_failure {
                let _ = std::fs::remove_file(&temp_path);
                return Err(error);
            }
            file.flush()
                .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_flush")))?;
            file.sync_all()
                .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_sync")))?;
        }
        if written != expected_bytes
            || cube.canonical_len() != usize::try_from(expected_bytes).unwrap_or(usize::MAX)
        {
            let _ = std::fs::remove_file(&temp_path);
            return Err(ServiceError::Lut(LutError::InvalidCanonicalLength));
        }
        std::fs::rename(&temp_path, &final_path)
            .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_publish")))?;
        Ok(hex_digest(hasher.finalize()))
    }

    /// C29/R07：重绑专用发布——先验规范内容，再向**全新无覆盖路径**发布，返回相对位置与摘要。
    /// 路径带随机后缀，绝不落在既有 `v*.lut` 上；调用方据此做条件索引切换。
    ///
    /// # Errors
    ///
    /// 目录不可写、占位冲突、写出失败或长度不符。
    pub(crate) fn publish_rebind_object(
        &self,
        asset_id: &str,
        cube: &LutCube,
        expected_bytes: u64,
    ) -> Result<(String, String), ServiceError> {
        let dir = self
            .data_dir
            .join(crate::archive::LUT_ASSET_DIR)
            .join(asset_id);
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::Archive(ArchiveError::Unavailable("lut_rebind_dir")))?;
        // 新唯一相对位置；create_new 保证不覆盖任何既有版本。
        let relative = format!(
            "{}/{asset_id}/rebind-{}.lut",
            crate::archive::LUT_ASSET_DIR,
            new_asset_id()
        );
        let final_path = self.data_dir.join(&relative);
        let mut hasher = Sha256::new();
        let mut written = 0_u64;
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&final_path)
                .map_err(|_| {
                    ServiceError::Archive(ArchiveError::Unavailable("lut_rebind_create"))
                })?;
            let mut write_failure: Option<ServiceError> = None;
            let mut emit = |chunk: &[u8]| {
                hasher.update(chunk);
                if let Err(error) = file.write_all(chunk) {
                    write_failure = Some(ServiceError::Archive(ArchiveError::Write(
                        "lut_rebind_write",
                    )));
                    drop(error);
                    return;
                }
                written += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
            };
            cube.write_canonical(&mut emit);
            if let Some(error) = write_failure {
                let _ = std::fs::remove_file(&final_path);
                return Err(error);
            }
            file.sync_all()
                .map_err(|_| ServiceError::Archive(ArchiveError::Write("lut_rebind_sync")))?;
        }
        if written != expected_bytes {
            let _ = std::fs::remove_file(&final_path);
            return Err(ServiceError::Lut(LutError::InvalidCanonicalLength));
        }
        Ok((relative, hex_digest(hasher.finalize())))
    }

    fn remove_object_dir(&self, asset_id: &str) {
        let _ = std::fs::remove_dir_all(
            self.data_dir
                .join(crate::archive::LUT_ASSET_DIR)
                .join(asset_id),
        );
    }

    /// 分页目录：只查元数据；每条按当前文件现状标可用。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn list(
        &self,
        query: &LutQuery,
    ) -> Result<Vec<crate::archive::LutListEntry>, ServiceError> {
        let assets = self.archive.list_lut_assets(query)?;
        Ok(assets
            .into_iter()
            .map(|asset| {
                let available = self.diagnose_asset(&asset).is_ok();
                let short = short_digest(&asset.content_sha256);
                crate::archive::LutListEntry {
                    asset_id: asset.asset_id,
                    name: asset.name,
                    digest: asset.content_sha256,
                    interpretation: asset.interpretation,
                    short_digest: short,
                    size_bytes: asset.size_bytes,
                    available,
                }
            })
            .collect())
    }

    /// 按引用强制核验磁盘上的规范对象：不看准备缓存，供补丁与重绑等边界使用。
    /// 只在资源不存在或内容不符时拒绝；不展开表、不重算内容身份之外的东西。
    ///
    /// # Errors
    ///
    /// 资源失联、被篡改或解释不符。
    pub fn verify(&self, reference: &LocalLutRef) -> Result<(), LutIssue> {
        reference.validate().map_err(|_| LutIssue::InvalidAsset)?;
        if !reference.is_effective() {
            return Ok(());
        }
        // 规范对象按内容摘要在档库只存一份（存储标签固定）；输入解释是成像解释，
        // 同一表可在不同条目以不同解释取用。
        let asset = self
            .archive
            .lut_asset_by_content(&reference.content_sha256, LOCAL_LUT_INTERPRETATION)
            .map_err(|_| LutIssue::MissingObject)?
            .ok_or(LutIssue::MissingObject)?;
        self.diagnose_asset(&asset)
    }

    /// 诊断一条索引的对象是否仍存在且内容未变。
    fn diagnose_asset(&self, asset: &LutAsset) -> Result<(), LutIssue> {
        asset.validate().map_err(|_| LutIssue::InvalidAsset)?;
        let path = asset.absolute_location(&self.data_dir);
        let file = File::open(path).map_err(|_| LutIssue::MissingObject)?;
        let mut reader = BufReader::new(file);
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let got = reader
                .read(&mut buffer)
                .map_err(|_| LutIssue::MissingObject)?;
            if got == 0 {
                break;
            }
            hasher.update(&buffer[..got]);
        }
        if hex_digest(hasher.finalize()) != asset.content_sha256 {
            return Err(LutIssue::TamperedObject);
        }
        Ok(())
    }

    /// 按文档引用准备绑定，但先强制核验磁盘对象。用于新激活、预设取用、出片接纳
    /// 与终态重试；搬移／篡改必须在这里检出，不能拿缓存冒充仍可出片。
    ///
    /// # Errors
    ///
    /// 资源失联、被篡改、解释不符或额度不足。
    pub fn prepare_verified(&self, reference: &LocalLutRef) -> Result<PreparedLut, ServiceError> {
        reference.validate().map_err(|_| LutError::InvalidDigest)?;
        if !reference.is_effective() {
            return Err(ServiceError::Lut(LutError::InvalidStrength));
        }
        self.verify(reference).map_err(ArchiveError::Lut)?;
        self.prepare(reference)
    }

    /// 按文档引用准备一份已核验绑定。同一内容的强度手势复用持有者，不重读文件。
    /// 摘要核验流式进行，表只在首次展开一次。
    ///
    /// # Errors
    ///
    /// 引用不合法、缺对象、内容不符或额度不足。
    pub fn prepare(&self, reference: &LocalLutRef) -> Result<PreparedLut, ServiceError> {
        reference.validate().map_err(|_| LutError::InvalidDigest)?;
        if !reference.is_effective() {
            return Err(ServiceError::Lut(LutError::InvalidStrength));
        }
        if let Some(cached) = self
            .prepared
            .lock()
            .map_err(|_| ServiceError::Fault("lut.lock"))?
            .as_ref()
            .filter(|cached| {
                cached.reference.content_sha256 == reference.content_sha256
                    && cached.reference.interpretation == reference.interpretation
            })
        {
            return Ok(cached.lut.clone());
        }
        let asset = self
            .archive
            .lut_asset_by_content(&reference.content_sha256, LOCAL_LUT_INTERPRETATION)?
            .ok_or(ArchiveError::Lut(LutIssue::MissingObject))?;
        let path = asset.absolute_location(&self.data_dir);
        let file = File::open(path.clone())
            .map_err(|_| ServiceError::Archive(ArchiveError::Lut(LutIssue::MissingObject)))?;
        let len = file
            .metadata()
            .map_err(|_| ServiceError::External("candidate_unreadable".into()))?
            .len();
        if len != asset.size_bytes {
            return Err(ArchiveError::Lut(LutIssue::TamperedObject).into());
        }
        let lease = self.budget.try_acquire(BudgetKind::External, len)?;
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(usize::MAX));
        let mut reader = BufReader::new(file);
        reader
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::External("candidate_read_failed".into()))?;
        let digest = hex_digest(Sha256::digest(&bytes));
        if digest != reference.content_sha256 {
            return Err(ArchiveError::Lut(LutIssue::TamperedObject).into());
        }
        if bytes.len() < LOCAL_LUT_CANONICAL_TAG.len() + 8
            || &bytes[..LOCAL_LUT_CANONICAL_TAG.len()] != LOCAL_LUT_CANONICAL_TAG.as_bytes()
        {
            return Err(ServiceError::Lut(LutError::InvalidCanonicalHeader));
        }
        let version_at = LOCAL_LUT_CANONICAL_TAG.len();
        let version = u32::from_le_bytes([
            bytes[version_at],
            bytes[version_at + 1],
            bytes[version_at + 2],
            bytes[version_at + 3],
        ]);
        if version != LOCAL_LUT_CANONICAL_VERSION {
            return Err(ServiceError::Lut(LutError::InvalidCanonicalHeader));
        }
        let cube = LutCube::from_canonical_bytes(&bytes)?;
        drop(bytes);
        let shared = Arc::new(InputLease::new(move || drop(lease)));
        let lut = VerifiedLut::new(
            Arc::new(cube),
            digest,
            reference.interpretation.clone(),
            Some(shared),
        )?;
        *self
            .prepared
            .lock()
            .map_err(|_| ServiceError::Fault("lut.lock"))? = Some(PreparedEntry {
            reference: reference.clone(),
            lut: lut.clone(),
        });
        Ok(lut)
    }

    /// 显式重绑：新候选必须与原条目规范内容和解释逐字节等价；成功才在索引事务内切指针。
    /// 失败保留旧指针与不可用状态；成功后旧准备失效。
    ///
    /// # Errors
    ///
    /// 条目不存在、候选不相等价、索引失败。
    pub fn rebind(&self, asset_id: &str, path: &Path) -> Result<LutImport, ServiceError> {
        let asset = self
            .archive
            .lut_asset(asset_id)?
            .ok_or(ArchiveError::Rejected)?;
        let file =
            File::open(path).map_err(|_| ServiceError::External("candidate_unreadable".into()))?;
        let raw_len = file
            .metadata()
            .map_err(|_| ServiceError::External("candidate_unreadable".into()))?
            .len();
        let mut reader = CubeReader::new(BufReader::new(file), CubeLimits::default());
        let header = reader.read_header()?;
        let table_bytes = cube_sample_bytes(header.size).ok_or(CubeError::InvalidSize)?;
        let _raw_lease = self.budget.try_acquire(BudgetKind::External, raw_len)?;
        let _table_lease = self.budget.try_acquire(BudgetKind::External, table_bytes)?;
        let mut samples =
            Vec::with_capacity(cube_sample_count(header.size).ok_or(CubeError::InvalidSize)?);
        reader.read_samples(&header, &mut samples)?;
        let cube = LutCube::new(header.size, Arc::from(samples))
            .map_err(|_| ServiceError::Lut(LutError::InvalidCanonicalSize))?;
        let canonical_len = u64::try_from(cube.canonical_len()).unwrap_or(u64::MAX);
        // C29/R07：先验规范内容，再发布到全新无覆盖路径；绝不覆写后来的 v2.lut 或回退副本引用的对象。
        let (location, digest) = self.publish_rebind_object(asset_id, &cube, canonical_len)?;
        if digest != asset.content_sha256 {
            let _ = std::fs::remove_file(self.data_dir.join(&location));
            return Err(ArchiveError::Lut(LutIssue::TamperedObject).into());
        }
        if let Err(error) =
            self.archive
                .rebind_lut_asset(asset_id, &asset.content_sha256, &location, canonical_len)
        {
            // 条件写在同一事务内：失败即回滚，索引仍指旧位置；只清本次创建且未被引用文件。
            let _ = std::fs::remove_file(self.data_dir.join(&location));
            return Err(error.into());
        }
        self.invalidate_prepared(&asset.content_sha256);
        Ok(LutImport {
            asset: self
                .archive
                .lut_asset(asset_id)?
                .ok_or(ArchiveError::Rejected)?,
            short_digest: short_digest(&digest),
            duplicate: false,
        })
    }

    fn invalidate_prepared(&self, digest: &str) {
        let matches = self.prepared.lock().is_ok_and(|slot| {
            slot.as_ref()
                .is_some_and(|entry| entry.reference.content_sha256 == digest)
        });
        if matches && let Ok(mut slot) = self.prepared.lock() {
            *slot = None;
        }
    }

    /// 离开试用、切图或关闭比较后不再保留界面持有的绑定。
    pub fn release_prepared(&self) {
        if let Ok(mut slot) = self.prepared.lock() {
            *slot = None;
        }
    }
}

/// 文档当前生效的 LUT 依赖（按确认顺序）：启停、强度与有效范围蒙版统一判定。
fn lut_dependencies(snapshot: &lumicraft_core::ImagingSnapshot) -> Vec<LocalLutRef> {
    let masks = snapshot.manual_masks.as_ref();
    let mask_active = |mask_id: Option<lumicraft_core::manual_mask::MaskId>| -> bool {
        match mask_id {
            None => true,
            Some(id) => masks.is_some_and(|segment| {
                segment
                    .masks
                    .iter()
                    .any(|mask| mask.id == id && mask.enabled && mask.has_source())
            }),
        }
    };
    if let Some(stack) = snapshot.lut_stack.as_ref() {
        stack
            .entries
            .iter()
            .filter(|entry| entry.is_effective())
            .map(LutStackEntry::reference)
            .filter(|reference| mask_active(reference.mask_id))
            .collect()
    } else {
        snapshot
            .local_lut
            .as_ref()
            .filter(|reference| reference.is_effective() && mask_active(reference.mask_id))
            .cloned()
            .into_iter()
            .collect()
    }
}

fn normalize_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.to_string())
}

/// 同名异表在界面上用 8 位内容前缀区分，不暴露完整摘要。
#[must_use]
pub fn short_digest(digest: &str) -> String {
    digest.chars().take(8).collect()
}

impl EditorService {
    /// 按项补丁的资源门禁：只有显式选中的非零 LUT 需要验证；未选、Reset 与
    /// 零强度保留引用都不验资源，不能因目标已有的失联槽阻断基础项。
    ///
    /// # Errors
    ///
    /// 补丁结构非法或所选资源不可用。
    pub fn verify_patch_resources(
        &self,
        patch: &crate::patch::AdjustmentPatch,
    ) -> Result<(), ServiceError> {
        crate::patch::validate(patch)?;
        match patch.local_lut.as_ref() {
            None | Some(crate::patch::LutPatch::Reset | crate::patch::LutPatch::Skip) => Ok(()),
            Some(crate::patch::LutPatch::Set(reference)) => {
                if !reference.is_effective() {
                    return Ok(());
                }
                let Some(library) = self.lut_library() else {
                    return Err(ServiceError::External("lut_library_unavailable".into()));
                };
                library.verify(reference).map_err(ArchiveError::Lut)?;
                Ok(())
            }
            Some(crate::patch::LutPatch::Sequence(sequence)) => {
                let effective: Vec<lumicraft_core::LocalLutRef> = sequence
                    .items
                    .iter()
                    .filter(|item| item.enabled && item.strength_percent > 0)
                    .filter_map(|item| {
                        lumicraft_core::LocalLutRef::new(
                            item.content_sha256.clone(),
                            item.interpretation.clone(),
                            item.strength_percent,
                        )
                        .ok()
                    })
                    .collect();
                if effective.is_empty() {
                    return Ok(());
                }
                let Some(library) = self.lut_library() else {
                    return Err(ServiceError::External("lut_library_unavailable".into()));
                };
                for reference in effective {
                    library.verify(&reference).map_err(ArchiveError::Lut)?;
                }
                Ok(())
            }
        }
    }

    /// 直接把本地 LUT 槽作为一次确认写入：同一账本边界，产生撤销项与自动保存。
    /// 非零强度先核验资源；零强度保留引用但不绑定。
    ///
    /// # Errors
    ///
    /// 没有会话、资源失联、草稿未收束或确认失败。
    pub fn apply_lut_patch(
        &self,
        reference: &LocalLutRef,
    ) -> Result<crate::gesture::CommitOutcome, ServiceError> {
        reference
            .validate()
            .map_err(|_| ServiceError::Lut(LutError::InvalidDigest))?;
        if reference.is_effective() && self.prepare_local_lut_ref_verified(reference)?.is_none() {
            return Err(ServiceError::Lut(LutError::MissingBinding));
        }
        let (outcome, ticket) = {
            let mut state = lock(&self.state)?;
            let binding = state.binding.clone().ok_or(ServiceError::NoSession)?;
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() || ledger.draft().is_some() {
                return Err(ServiceError::Fault("lut.draft_pending"));
            }
            let _ = ledger
                .apply_implicit(&[crate::gesture::EditPatch::LocalLut(Some(reference.clone()))])?;
            let outcome = ledger.commit_current()?;
            let revision = ledger.revision();
            let document = ledger.confirmed().clone();
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &document,
                revision,
            );
            snapshot.validate_params()?;
            state.committed = Some(snapshot.clone());
            state.draft = document.global.clone();
            state.revision = revision;
            (
                outcome,
                (
                    binding,
                    variant_id,
                    revision,
                    document,
                    snapshot.versions.clone(),
                ),
            )
        };
        self.sync_preview_generations();
        if matches!(outcome, crate::gesture::CommitOutcome::Committed { .. }) {
            let (binding, variant_id, revision, document, versions) = ticket;
            self.enqueue_save_ticket(&binding, &variant_id, revision, &document, &versions);
        }
        Ok(outcome)
    }

    /// 从当前已确认文档提取 LUT 补丁项：未选不写分支，明确选取时连引用与强度一起带出。
    /// 只从确认值投影，不读任何试用候选。
    ///
    /// # Errors
    ///
    /// 没有确认会话。
    pub fn confirmed_lut_patch(&self) -> Result<Option<crate::patch::LutPatch>, ServiceError> {
        let state = lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        Ok(ledger
            .confirmed()
            .local_lut
            .clone()
            .map(crate::patch::LutPatch::Set))
    }

    /// 已接入存档时返回 LUT 库；诊断路径没有本机索引。
    #[must_use]
    pub fn lut_library(&self) -> Option<Arc<LutLibrary>> {
        self.lut.lock().ok().and_then(|slot| slot.clone())
    }

    /// 按引用准备一份 LUT 绑定；零强度不要求资源。
    ///
    /// # Errors
    ///
    /// 引用非法、资源失联或额度不足。
    pub fn prepare_local_lut_ref(
        &self,
        reference: &LocalLutRef,
    ) -> Result<Option<PreparedLut>, ServiceError> {
        if !reference.is_effective() {
            return Ok(None);
        }
        let Some(library) = self.lut_library() else {
            return Err(ServiceError::External("lut_library_unavailable".into()));
        };
        Ok(Some(library.prepare(reference)?))
    }

    /// 接纳边界按引用准备：强制核验磁盘对象，不能复用旧缓存冒充仍可出片。
    ///
    /// # Errors
    ///
    /// 引用非法、资源失联或额度不足。
    pub fn prepare_local_lut_ref_verified(
        &self,
        reference: &LocalLutRef,
    ) -> Result<Option<PreparedLut>, ServiceError> {
        if !reference.is_effective() {
            return Ok(None);
        }
        let Some(library) = self.lut_library() else {
            return Err(ServiceError::External("lut_library_unavailable".into()));
        };
        Ok(Some(library.prepare_verified(reference)?))
    }

    /// 按一份快照的准备值取 LUT 绑定：合并旧单槽与有序栈，按启停、强度与有效范围
    /// 统一判定依赖；停用、零强度、空或停用蒙版不要求资源。按确认顺序返回全部生效表。
    ///
    /// # Errors
    ///
    /// 引用非法、资源失联或额度不足。
    pub fn prepare_local_lut(
        &self,
        snapshot: &lumicraft_core::ImagingSnapshot,
    ) -> Result<Vec<PreparedLut>, ServiceError> {
        let dependencies = lut_dependencies(snapshot);
        if dependencies.is_empty() {
            return Ok(Vec::new());
        }
        let Some(library) = self.lut_library() else {
            return Err(ServiceError::External("lut_library_unavailable".into()));
        };
        let mut out = Vec::with_capacity(dependencies.len());
        let mut verified: Vec<(String, String)> = Vec::new();
        for reference in dependencies {
            let key = (
                reference.content_sha256.clone(),
                reference.interpretation.clone(),
            );
            let lut = if verified.contains(&key) {
                library.prepare(&reference)?
            } else {
                verified.push(key);
                library.prepare_verified(&reference)?
            };
            out.push(lut);
        }
        Ok(out)
    }

    /// V3-09：为**预览**准备 LUT；资源失联时旁路受影响条目并报告恢复态。
    /// 预算不足等其它错误照常返回（可重试）。正式出片不走这里，仍核验原引用。
    ///
    /// 返回 `(预览快照, 绑定, 是否恢复)`；调用方把恢复态标注给用户，且不写档不进导出。
    pub(crate) fn prepare_lut_for_view(
        &self,
        snapshot: &lumicraft_core::ImagingSnapshot,
    ) -> Result<(lumicraft_core::ImagingSnapshot, Vec<PreparedLut>, bool), ServiceError> {
        match self.prepare_local_lut(snapshot) {
            Ok(luts) => Ok((snapshot.clone(), luts, false)),
            Err(error) => {
                let Some(library) = self.lut_library() else {
                    return Err(error);
                };
                let missing: Vec<LocalLutRef> = lut_dependencies(snapshot)
                    .into_iter()
                    .filter(|reference| library.verify(reference).is_err())
                    .collect();
                if missing.is_empty() {
                    return Err(error);
                }
                let mut fallback = snapshot.clone();
                if let Some(stack) = fallback.lut_stack.as_mut() {
                    stack.entries.retain(|entry| {
                        !missing.iter().any(|reference| {
                            reference.content_sha256 == entry.content_sha256
                                && reference.interpretation == entry.interpretation
                        })
                    });
                    if stack.entries.is_empty() {
                        fallback.lut_stack = None;
                    }
                }
                if fallback.local_lut.as_ref().is_some_and(|reference| {
                    missing.iter().any(|missing| {
                        missing.content_sha256 == reference.content_sha256
                            && missing.interpretation == reference.interpretation
                    })
                }) {
                    fallback.local_lut = None;
                }
                let luts = self.prepare_local_lut(&fallback)?;
                Ok((fallback, luts, true))
            }
        }
    }

    /// V3-09：按当前确认文档的 LUT 引用摘要重连表内容（索引缺失也可重建）。
    ///
    /// 读用户选择的文件算规范摘要，与文档引用摘要核对；匹配后走既有导入（按摘要判重、
    /// 缺索引则建回），成功后清恢复态。不匹配不改原引用与索引。
    ///
    /// # Errors
    ///
    /// 无会话、文档无有效 LUT 槽、文件读取/解析失败或额度不足。
    pub fn reconnect_lut_from_path(
        &self,
        path: &std::path::Path,
    ) -> Result<LutImport, ServiceError> {
        let references: Vec<LocalLutRef> = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let document = ledger.confirmed();
            if let Some(stack) = document.lut_stack.as_ref() {
                stack
                    .entries
                    .iter()
                    .map(LutStackEntry::reference)
                    .filter(LocalLutRef::is_effective)
                    .collect()
            } else {
                document.local_lut.clone().into_iter().collect()
            }
        };
        if references.is_empty() {
            return Err(ServiceError::Fault("lut.reconnect_no_slot"));
        }
        let library = self
            .lut_library()
            .ok_or(ServiceError::Fault("lut.unavailable"))?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("lut")
            .trim_end_matches(".cube")
            .to_string();
        let imported = library.import(path, &name)?;
        if !references.iter().any(|reference| {
            imported
                .asset
                .content_sha256
                .eq_ignore_ascii_case(&reference.content_sha256)
        }) {
            // 误选其它表：不接回、不改引用与索引，也不清恢复态。
            return Err(ServiceError::External(
                "lut.reconnect_digest_mismatch".into(),
            ));
        }
        self.clear_lut_recovery();
        Ok(imported)
    }

    /// V4-13：文档任一「实际生效」LUT 依赖缺件或内容不符时返回 true；
    /// 停用、零强度、空或停用蒙版条目不要求资源。
    #[must_use]
    pub fn document_has_missing_lut(&self, document: &lumicraft_core::EditDocument) -> bool {
        let Some(library) = self.lut_library() else {
            return false;
        };
        let (stack, _) = crate::lut_stack::working_stack(document);
        let masks = document.manual_masks.as_ref();
        for entry in &stack.entries {
            if !entry.enabled || entry.strength_percent == 0 {
                continue;
            }
            if let Some(mask_id) = entry.mask_id {
                let active = masks.is_some_and(|segment| {
                    segment
                        .masks
                        .iter()
                        .any(|mask| mask.id == mask_id && mask.enabled && mask.has_source())
                });
                if !active {
                    continue;
                }
            }
            if library.verify(&entry.reference()).is_err() {
                return true;
            }
        }
        false
    }

    /// V3-09：本次激活是否以"无 LUT 临时配方"打开（原引用失联）。
    #[must_use]
    pub fn is_lut_recovery(&self) -> bool {
        self.state.lock().is_ok_and(|state| state.lut_recovery)
    }

    /// V3-09：重连成功后清除恢复标注；原确认文档与引用不变，下次预览按原解释恢复出片。
    pub fn clear_lut_recovery(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.lut_recovery = false;
        }
    }
}
