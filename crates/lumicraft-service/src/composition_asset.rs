//! C29/R10 · 私有合成图层的正式本机文件 provider。
//!
//! 从**确切方案素材引用里的 `locator`** 定位（相对应用数据根解析，拒绝逃出根与绝对路径），
//! 一次有界读到独占暂存、解码为规范线性 RGBA；身份 `content_id` 由装配层按样点重算核对，
//! provider 不自证身份。只读身份不采信候选自报；零权重／停用层仍走既有旁路。
//!
//! FIX08/R13：候选字节一次读定（读中增长即拒），压缩／解码／转换／样点在**分配前**
//! 按峰值一并计费，逐项返回实解码身份供装配层核同（R12）。

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    COMPOSITION_INPUT_INTERPRETATION, COMPOSITION_OPERATOR_VERSION, CompositionAssetRef,
    digest_bytes,
};
use sha2::{Digest as _, Sha256};

use crate::budget::{BudgetKind, ResourceBudget};
use crate::compositing::{COMPOSITION_SOURCE_FILE, CompositionAssetProvider, RawLayerAsset};
use crate::error::ServiceError;

/// 有界读上限：单张图层素材原始字节（128 MiB，覆盖产品图层尺寸并留余量）。
const MAX_ASSET_BYTES: u64 = 128 * 1024 * 1024;
/// 解码样点上限：4096×4096（每像素 4×f32）。
const MAX_ASSET_PIXELS: u32 = 4096 * 4096;
/// 解码工作区峰值：解码器最坏 RGBA16（8 B/px）+ 转 RGBA8 副本（4 B/px）。
const DECODE_WORK_BYTES_PER_PIXEL: u64 = 12;

/// 只读容器头取得尺寸：在取得预算与解码像素前先核对像素上下界。
pub(crate) fn probe_asset_dimensions(bytes: &[u8]) -> Result<(u32, u32), ServiceError> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
    reader
        .into_dimensions()
        .map_err(|_| ServiceError::External("composition.asset_decode".into()))
}

/// 校验尺寸（非零且不超过 [`MAX_ASSET_PIXELS`]），给出解码工作区与线性样点预算字节数。
fn asset_budget_bytes(w: u32, h: u32) -> Result<(u64, u64), ServiceError> {
    let pixels = u64::from(w)
        .checked_mul(u64::from(h))
        .filter(|n| *n > 0 && *n <= u64::from(MAX_ASSET_PIXELS))
        .ok_or_else(|| ServiceError::External("composition.asset_too_large".into()))?;
    let work = pixels
        .checked_mul(DECODE_WORK_BYTES_PER_PIXEL)
        .ok_or(ServiceError::Budget("composition_overflow"))?;
    let linear = pixels
        .checked_mul(4 * std::mem::size_of::<f32>() as u64)
        .ok_or(ServiceError::Budget("composition_overflow"))?;
    Ok((work, linear))
}

static ASSET_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 受管素材的完整内容身份：宽高、输入解释、算子版本、来源类型与线性 RGBA 样点共同决定。
/// 新导入对象使用该身份；旧对象仍按旧摘要兼容读取。
#[must_use]
pub fn managed_asset_content_id(
    width: u32,
    height: u32,
    interpretation: u32,
    operator_version: u32,
    source_kind: &str,
    samples: &[f32],
) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"lumicraft.composition.asset.v2");
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(interpretation.to_le_bytes());
    hasher.update(operator_version.to_le_bytes());
    hasher.update(
        u32::try_from(source_kind.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    hasher.update(source_kind.as_bytes());
    hasher.update(
        u32::try_from(samples.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for value in samples {
        hasher.update(value.to_bits().to_le_bytes());
    }
    hex_digest(hasher.finalize())
}

/// 把字节写到同目录唯一临时文件，完整落盘后原子替换发布。
fn publish_asset_atomic(dir: &Path, final_path: &Path, bytes: &[u8]) -> Result<(), ServiceError> {
    let object = final_path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("asset");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let tmp = dir.join(format!(
        ".{object}.{}.{nanos:x}.{}.tmp",
        std::process::id(),
        ASSET_TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let result = (|| -> Result<(), ServiceError> {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| ServiceError::External("composition.publish_create".into()))?;
        out.write_all(bytes)
            .map_err(|_| ServiceError::External("composition.publish_write".into()))?;
        out.flush()
            .map_err(|_| ServiceError::External("composition.publish_flush".into()))?;
        out.sync_all()
            .map_err(|_| ServiceError::External("composition.publish_flush".into()))?;
        drop(out);
        std::fs::rename(&tmp, final_path)
            .map_err(|_| ServiceError::External("composition.publish_write".into()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// 本机文件 provider：定位被约束在应用数据根内，读取走共享预算，内容身份由调用方重算。
#[derive(Debug)]
pub struct LocalFileCompositionProvider {
    data_dir: PathBuf,
    budget: Arc<ResourceBudget>,
}

impl LocalFileCompositionProvider {
    #[must_use]
    pub fn new(data_dir: &Path, budget: Arc<ResourceBudget>) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            budget,
        }
    }

    /// 把 locator 解析成受管绝对路径：相对路径按数据根解析；绝对路径也须落在数据根内。
    fn resolve(&self, locator: &str) -> Result<PathBuf, ServiceError> {
        if locator.is_empty() || locator.chars().count() > 1024 {
            return Err(ServiceError::External("composition.locator_invalid".into()));
        }
        let raw = Path::new(locator);
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.data_dir.join(raw)
        };
        // 词法规范化：拒绝父目录穿越与根路径成分。
        let mut clean = PathBuf::new();
        for component in joined.components() {
            match component {
                Component::ParentDir => {
                    return Err(ServiceError::External("composition.locator_escape".into()));
                }
                Component::CurDir => {}
                other => clean.push(other.as_os_str()),
            }
        }
        // 真实路径也必须落在数据根内，防符号链接逃逸。
        let canonical_root = self
            .data_dir
            .canonicalize()
            .map_err(|_| ServiceError::External("composition.root_unavailable".into()))?;
        let canonical = clean
            .canonicalize()
            .map_err(|_| ServiceError::External("composition.asset_missing".into()))?;
        if !canonical.starts_with(&canonical_root) {
            return Err(ServiceError::External("composition.locator_escape".into()));
        }
        Ok(canonical)
    }

    /// FIX08/D2：从用户选择的外部文件导入为受管规范素材，返回新引用。
    ///
    /// 一次有界读到独占暂存，验真／算身份／无覆盖发布共用同一份字节；不重开外部路径，
    /// 不覆盖旧对象。若同字节对象已存在则幂等复用其 locator。来源路径不留进引用。
    ///
    /// # Errors
    /// 源文件不可读／超预算／解码失败／无法解释，或受管对象发布失败。
    pub fn import_asset(
        &self,
        source: &Path,
        display_name: &str,
    ) -> Result<CompositionAssetRef, ServiceError> {
        if display_name.chars().count() > 128 || display_name.chars().any(char::is_control) {
            return Err(ServiceError::External("composition.name_invalid".into()));
        }
        let mut file = std::fs::File::open(source)
            .map_err(|_| ServiceError::External("composition.source_unreadable".into()))?;
        let len = file
            .metadata()
            .map_err(|_| ServiceError::External("composition.source_unreadable".into()))?
            .len();
        if len == 0 || len > MAX_ASSET_BYTES {
            return Err(ServiceError::External("composition.asset_too_large".into()));
        }
        let read_cap = len.saturating_add(1);
        let _read_lease = self.budget.try_acquire(BudgetKind::External, read_cap)?;
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(usize::MAX));
        (&mut file)
            .take(read_cap)
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::External("composition.source_read".into()))?;
        if bytes.len() as u64 != len {
            return Err(ServiceError::External("composition.asset_changed".into()));
        }
        let (w, h, content_id) = {
            // FIX10：先探测尺寸并校验上下界，取得解码工作区与样点持有租约后再解码。
            let (w, h) = probe_asset_dimensions(&bytes)?;
            let (work_bytes, linear_bytes) = asset_budget_bytes(w, h)?;
            let decode_lease = self.budget.try_acquire(BudgetKind::External, work_bytes)?;
            let hold_lease = self
                .budget
                .try_acquire(BudgetKind::External, linear_bytes)?;
            let image = image::load_from_memory(&bytes)
                .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
            if image.width() != w || image.height() != h {
                return Err(ServiceError::External("composition.asset_decode".into()));
            }
            let rgba8 = image.to_rgba8().into_raw();
            drop(image);
            let mut samples = Vec::with_capacity(rgba8.len());
            for px in rgba8.as_chunks::<4>().0 {
                samples.push(srgb_to_linear(px[0]));
                samples.push(srgb_to_linear(px[1]));
                samples.push(srgb_to_linear(px[2]));
                samples.push(f32::from(px[3]) / 255.0);
            }
            drop(rgba8);
            drop(decode_lease);
            let content_id = managed_asset_content_id(
                w,
                h,
                COMPOSITION_INPUT_INTERPRETATION,
                COMPOSITION_OPERATOR_VERSION,
                COMPOSITION_SOURCE_FILE,
                &samples,
            );
            // 样点只用于计算身份；发布与回读核对前先归还持有租约。
            drop(samples);
            drop(hold_lease);
            (w, h, content_id)
        };
        let byte_sha256 = hex_digest(Sha256::digest(&bytes));

        // 受管对象目录：相对数据根，名字由完整内容摘要前缀保证同内容幂等、异内容隔离。
        let dir = self.data_dir.join("composition-assets");
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::External("composition.publish_dir".into()))?;
        let object_name = format!("{}.png", content_id.chars().take(24).collect::<String>());
        let relative = format!("composition-assets/{object_name}");
        let final_path = dir.join(&object_name);
        // 唯一临时文件完整写入后同卷原子发布；并发导入或损坏旧对象都只留下完整对象。
        publish_asset_atomic(&dir, &final_path, &bytes)?;
        // 发布后按新 locator 回读并逐项核对，确保引用指向已验的同一份内容。
        let expected = CompositionAssetRef {
            content_id: content_id.clone(),
            width: w,
            height: h,
            interpretation: COMPOSITION_INPUT_INTERPRETATION,
            operator_version: COMPOSITION_OPERATOR_VERSION,
            byte_sha256: byte_sha256.clone(),
            locator: relative.clone(),
            builtin: String::new(),
        };
        let checked = self.load(0, &content_id, "", &relative)?;
        if !checked.matches_ref(&expected) {
            return Err(ServiceError::External(
                "composition.publish_mismatch".into(),
            ));
        }
        Ok(expected)
    }

    /// V4-21/任务3 · 同身份补回：候选字节先解码验身份，与期望身份（受管对象名前缀，
    /// 24 位十六进制）一致才把字节发布回受管位置（同名错件不落盘，返回失配让界面
    /// 提示显式替换）。
    ///
    /// 已有对象存在且字节一致时幂等跳过；旧对象损坏则原子替换回正确内容。
    ///
    /// # Errors
    /// 源不可读／超预算／解码失败，或受管对象发布失败。
    pub fn reconnect_asset(
        &self,
        expected_content_prefix: &str,
        source: &Path,
    ) -> Result<AssetReconnectOutcome, ServiceError> {
        let mut file = std::fs::File::open(source)
            .map_err(|_| ServiceError::External("composition.source_unreadable".into()))?;
        let len = file
            .metadata()
            .map_err(|_| ServiceError::External("composition.source_unreadable".into()))?
            .len();
        if len == 0 || len > MAX_ASSET_BYTES {
            return Ok(AssetReconnectOutcome::unreadable());
        }
        let read_cap = len.saturating_add(1);
        let _read_lease = self.budget.try_acquire(BudgetKind::External, read_cap)?;
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(usize::MAX));
        (&mut file)
            .take(read_cap)
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::External("composition.source_read".into()))?;
        if bytes.len() as u64 != len {
            return Ok(AssetReconnectOutcome::unreadable());
        }
        let Ok((w, h, content_id, byte_sha256)) = decode_asset_identity(&self.budget, &bytes)
        else {
            return Ok(AssetReconnectOutcome::unreadable());
        };
        if content_id.get(..expected_content_prefix.len()) != Some(expected_content_prefix) {
            return Ok(AssetReconnectOutcome {
                status: AssetReconnectStatus::Mismatch,
                content_id,
                byte_sha256,
                width: w,
                height: h,
            });
        }
        let dir = self.data_dir.join("composition-assets");
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::External("composition.publish_dir".into()))?;
        let object_name = format!("{}.png", content_id.chars().take(24).collect::<String>());
        let final_path = dir.join(&object_name);
        if final_path.is_file() {
            // 已有对象：核对字节一致（同内容幂等），损坏才原子替换回正确内容。
            let existing = std::fs::read(&final_path)
                .map_err(|_| ServiceError::External("composition.asset_unreadable".into()))?;
            if hex_digest(Sha256::digest(&existing)) != byte_sha256 {
                publish_asset_atomic(&dir, &final_path, &bytes)?;
            }
        } else {
            publish_asset_atomic(&dir, &final_path, &bytes)?;
        }
        Ok(AssetReconnectOutcome {
            status: AssetReconnectStatus::Reconnected,
            content_id,
            byte_sha256,
            width: w,
            height: h,
        })
    }
}

/// V4-21 · 素材重连结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetReconnectOutcome {
    pub status: AssetReconnectStatus,
    /// 候选实际内容身份（失配时供界面说明差异）。
    pub content_id: String,
    pub byte_sha256: String,
    pub width: u32,
    pub height: u32,
}

/// 素材重连状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetReconnectStatus {
    /// 同身份补回成功。
    Reconnected,
    /// 同名异内容：保留原引用，界面提示显式替换。
    Mismatch,
    /// 候选不可读或解码失败。
    Unreadable,
}

impl AssetReconnectOutcome {
    fn unreadable() -> Self {
        Self {
            status: AssetReconnectStatus::Unreadable,
            content_id: String::new(),
            byte_sha256: String::new(),
            width: 0,
            height: 0,
        }
    }
}

/// 有界解码并计算受管素材身份（导入与目录核验/重连共用同一口径）。
/// 身份与字节摘要都按导入同一计费口径先租后算。
///
/// # Errors
/// 尺寸越界、解码失败或预算不足时返回稳定错误。
pub fn decode_asset_identity(
    budget: &ResourceBudget,
    bytes: &[u8],
) -> Result<(u32, u32, String, String), ServiceError> {
    let (w, h) = probe_asset_dimensions(bytes)?;
    let (work_bytes, linear_bytes) = asset_budget_bytes(w, h)?;
    let decode_lease = budget.try_acquire(BudgetKind::External, work_bytes)?;
    let hold_lease = budget.try_acquire(BudgetKind::External, linear_bytes)?;
    let image = image::load_from_memory(bytes)
        .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
    if image.width() != w || image.height() != h {
        return Err(ServiceError::External("composition.asset_decode".into()));
    }
    let rgba8 = image.to_rgba8().into_raw();
    drop(image);
    let mut samples = Vec::with_capacity(rgba8.len());
    for px in rgba8.as_chunks::<4>().0 {
        samples.push(srgb_to_linear(px[0]));
        samples.push(srgb_to_linear(px[1]));
        samples.push(srgb_to_linear(px[2]));
        samples.push(f32::from(px[3]) / 255.0);
    }
    drop(rgba8);
    drop(decode_lease);
    let content_id = managed_asset_content_id(
        w,
        h,
        COMPOSITION_INPUT_INTERPRETATION,
        COMPOSITION_OPERATOR_VERSION,
        COMPOSITION_SOURCE_FILE,
        &samples,
    );
    drop(samples);
    drop(hold_lease);
    let byte_sha256 = hex_digest(Sha256::digest(bytes));
    Ok((w, h, content_id, byte_sha256))
}

impl CompositionAssetProvider for LocalFileCompositionProvider {
    fn load(
        &self,
        _layer_id: u32,
        expected_content_id: &str,
        builtin: &str,
        locator: &str,
    ) -> Result<RawLayerAsset, ServiceError> {
        // 内建角标由装配层直接生成，不走文件 provider。
        if builtin == lumicraft_core::BUILTIN_BADGE_ID {
            return Err(ServiceError::External(
                "composition.builtin_via_provider".into(),
            ));
        }
        let path = self.resolve(locator)?;
        let mut file = std::fs::File::open(&path)
            .map_err(|_| ServiceError::External("composition.asset_missing".into()))?;
        let len = file
            .metadata()
            .map_err(|_| ServiceError::External("composition.asset_unreadable".into()))?
            .len();
        if len == 0 || len > MAX_ASSET_BYTES {
            return Err(ServiceError::External("composition.asset_too_large".into()));
        }
        // R13：一次有界读取到本调用独占的暂存（`take(len+1)` 同时探测读中增长）。
        // 压缩字节在分配暂存前先租；读取期间字节数不超过 len+1，租约据此固定。
        let read_cap = len.saturating_add(1);
        let _read_lease = self.budget.try_acquire(BudgetKind::External, read_cap)?;
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(usize::MAX));
        (&mut file)
            .take(read_cap)
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::External("composition.asset_read".into()))?;
        // 读中增长（文件被换成更长的同名内容）与缩短都拒，绝不验一份、发布另一份。
        if bytes.len() as u64 != len {
            return Err(ServiceError::External("composition.asset_changed".into()));
        }
        // FIX10：同一份已验字节先探测尺寸并校验上下界，解码前租下工作区与样点持有租约；
        // 工作区租约随转换完成归还，样点持有租约随 `RawLayerAsset` 移交到最后持有者。
        let (w, h) = probe_asset_dimensions(&bytes)?;
        let (work_bytes, linear_bytes) = asset_budget_bytes(w, h)?;
        let decode_lease = self.budget.try_acquire(BudgetKind::External, work_bytes)?;
        let hold_lease = Arc::new(
            self.budget
                .try_acquire(BudgetKind::External, linear_bytes)?,
        );
        let image = image::load_from_memory(&bytes)
            .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
        if image.width() != w || image.height() != h {
            return Err(ServiceError::External("composition.asset_decode".into()));
        }
        let rgba8 = image.to_rgba8().into_raw();
        drop(image);
        // sRGB 8-bit → 线性 f32；alpha 保持 0..1，不作预乘。
        let mut samples = Vec::with_capacity(rgba8.len());
        for px in rgba8.as_chunks::<4>().0 {
            samples.push(srgb_to_linear(px[0]));
            samples.push(srgb_to_linear(px[1]));
            samples.push(srgb_to_linear(px[2]));
            samples.push(f32::from(px[3]) / 255.0);
        }
        drop(rgba8);
        drop(decode_lease);
        // 身份只信解码样点：候选内容不符即当场拒绝，不被 provider 自报或 locator 蒙混。
        // expected 为空只用于"先解码求身份"的诊断入口；正式装配的引用身份必非空。
        if !expected_content_id.is_empty() {
            let complete = managed_asset_content_id(
                w,
                h,
                COMPOSITION_INPUT_INTERPRETATION,
                COMPOSITION_OPERATOR_VERSION,
                COMPOSITION_SOURCE_FILE,
                &samples,
            );
            let legacy = digest_bytes(&crate::compositing::canonical_rgba_bytes(&samples));
            if !expected_content_id.eq_ignore_ascii_case(&complete)
                && !expected_content_id.eq_ignore_ascii_case(&legacy)
            {
                return Err(ServiceError::External(
                    "composition.content_mismatch".into(),
                ));
            }
        }
        let byte_sha256 = hex_digest(Sha256::digest(&bytes));
        Ok(RawLayerAsset {
            width: w,
            height: h,
            rgba: Arc::from(samples.into_boxed_slice()),
            byte_sha256,
            interpretation: COMPOSITION_INPUT_INTERPRETATION,
            operator_version: COMPOSITION_OPERATOR_VERSION,
            source_kind: COMPOSITION_SOURCE_FILE.to_string(),
            hold: Some(hold_lease),
        })
    }

    fn import_asset(
        &self,
        source: &Path,
        display_name: &str,
    ) -> Result<CompositionAssetRef, ServiceError> {
        LocalFileCompositionProvider::import_asset(self, source, display_name)
    }

    fn budget(&self) -> Option<&ResourceBudget> {
        Some(self.budget.as_ref())
    }
}

fn decode_asset_samples(bytes: &[u8]) -> Option<(u32, u32, Vec<f32>)> {
    if bytes.len() as u64 > MAX_ASSET_BYTES {
        return None;
    }
    // 先探测尺寸并校验上下界，超限图不进入像素解码。
    let (w, h) = probe_asset_dimensions(bytes).ok()?;
    asset_budget_bytes(w, h).ok()?;
    let image = image::load_from_memory(bytes).ok()?;
    if image.width() != w || image.height() != h {
        return None;
    }
    let rgba8 = image.to_rgba8().into_raw();
    let mut samples = Vec::with_capacity(rgba8.len());
    for px in rgba8.as_chunks::<4>().0 {
        samples.push(srgb_to_linear(px[0]));
        samples.push(srgb_to_linear(px[1]));
        samples.push(srgb_to_linear(px[2]));
        samples.push(f32::from(px[3]) / 255.0);
    }
    Some((w, h, samples))
}

/// 标准 sRGB 8-bit → 线性（IEC 61966-2-1 EOTF），与 C19 规范线性 RGBA 同口径。
/// 兼容旧对象与旧备份包：只按像素样点重算旧 `content_id`；与文件字节摘要分开记录。
#[must_use]
pub fn decode_content_id(bytes: &[u8]) -> Option<String> {
    let (_, _, samples) = decode_asset_samples(bytes)?;
    Some(digest_bytes(&crate::compositing::canonical_rgba_bytes(
        &samples,
    )))
}

/// 按完整身份重算新受管素材 `content_id`（尺寸、解释、算子版本、来源与样点）。
#[must_use]
pub fn decode_managed_content_id(bytes: &[u8]) -> Option<String> {
    let (w, h, samples) = decode_asset_samples(bytes)?;
    Some(managed_asset_content_id(
        w,
        h,
        COMPOSITION_INPUT_INTERPRETATION,
        COMPOSITION_OPERATOR_VERSION,
        COMPOSITION_SOURCE_FILE,
        &samples,
    ))
}

fn srgb_to_linear(code: u8) -> f32 {
    let c = f32::from(code) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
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

    #[test]
    fn srgb_transfer_is_monotonic_and_clamped() {
        assert_eq!(srgb_to_linear(0), 0.0);
        assert!((srgb_to_linear(255) - 1.0).abs() < 1e-6);
        assert!(srgb_to_linear(128) > srgb_to_linear(64));
        assert!(srgb_to_linear(128) < srgb_to_linear(192));
    }

    #[test]
    fn asset_budget_bounds_accept_limit_and_reject_outside() {
        let (work, linear) = asset_budget_bytes(4096, 4096).unwrap();
        assert_eq!(work, u64::from(MAX_ASSET_PIXELS) * 12);
        assert_eq!(linear, u64::from(MAX_ASSET_PIXELS) * 16);
        for (w, h) in [
            (4097, 4096),
            (4096, 4097),
            (0, 4),
            (4, 0),
            (u32::MAX, u32::MAX),
        ] {
            let err = asset_budget_bytes(w, h).unwrap_err();
            assert_eq!(
                err.stable_code(),
                "service.external.composition.asset_too_large",
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn locator_rejects_escape_and_missing() {
        let dir = std::env::temp_dir().join(format!(
            "lc-c29-composition-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let provider = LocalFileCompositionProvider::new(
            &dir,
            Arc::new(ResourceBudget::new(crate::budget::BudgetConfig::default())),
        );
        assert!(provider.resolve("../../etc/passwd").is_err());
        assert!(provider.resolve("/tmp/outside.png").is_err());
        assert!(provider.resolve("missing.png").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
