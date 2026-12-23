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
        let image = image::load_from_memory(&bytes)
            .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
        let (w, h) = (image.width(), image.height());
        if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|n| n > MAX_ASSET_PIXELS) {
            return Err(ServiceError::External("composition.asset_too_large".into()));
        }
        let pixels = u64::from(w) * u64::from(h);
        let peak = pixels
            .checked_mul(4)
            .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64 * 2))
            .ok_or(ServiceError::Budget("composition_overflow"))?;
        let _decode_lease = self.budget.try_acquire(BudgetKind::External, peak)?;
        let rgba8 = image.to_rgba8().into_raw();
        let mut samples = Vec::with_capacity(rgba8.len());
        for px in rgba8.as_chunks::<4>().0 {
            samples.push(srgb_to_linear(px[0]));
            samples.push(srgb_to_linear(px[1]));
            samples.push(srgb_to_linear(px[2]));
            samples.push(f32::from(px[3]) / 255.0);
        }
        let content_id = digest_bytes(&crate::compositing::canonical_rgba_bytes(&samples));
        let byte_sha256 = hex_digest(Sha256::digest(&bytes));

        // 受管对象目录：相对数据根，名字由内容摘要前缀保证同字节幂等、异内容隔离。
        let dir = self.data_dir.join("composition-assets");
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::External("composition.publish_dir".into()))?;
        let object_name = format!("{}.png", content_id.chars().take(24).collect::<String>());
        let relative = format!("composition-assets/{object_name}");
        let final_path = dir.join(&object_name);
        if !final_path.exists() {
            // create_new 无覆盖发布；并发下同字节被别的调用先发布也算成功。
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&final_path)
            {
                Ok(mut out) => {
                    out.write_all(&bytes)
                        .map_err(|_| ServiceError::External("composition.publish_write".into()))?;
                    out.flush()
                        .map_err(|_| ServiceError::External("composition.publish_flush".into()))?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(ServiceError::External("composition.publish_create".into())),
            }
        }
        // 发布后按新 locator 回读并逐项核对，确保引用指向已验的同一份字节。
        let checked = self.load(0, &content_id, "", &relative)?;
        if !checked.matches_ref(&CompositionAssetRef {
            content_id: content_id.clone(),
            width: w,
            height: h,
            interpretation: COMPOSITION_INPUT_INTERPRETATION,
            operator_version: COMPOSITION_OPERATOR_VERSION,
            byte_sha256: byte_sha256.clone(),
            locator: relative.clone(),
            builtin: String::new(),
        }) {
            return Err(ServiceError::External(
                "composition.publish_mismatch".into(),
            ));
        }
        Ok(CompositionAssetRef {
            content_id,
            width: w,
            height: h,
            interpretation: COMPOSITION_INPUT_INTERPRETATION,
            operator_version: COMPOSITION_OPERATOR_VERSION,
            byte_sha256,
            locator: relative,
            builtin: String::new(),
        })
    }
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
        let image = image::load_from_memory(&bytes)
            .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
        let (w, h) = (image.width(), image.height());
        if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|n| n > MAX_ASSET_PIXELS) {
            return Err(ServiceError::External("composition.asset_too_large".into()));
        }
        // R13：解码／转换工作区与线性样点在**分配前**按峰值一并计费，与上面的压缩
        // 暂存租约重叠计入同一 ResourceBudget；租约随本函数返回移交到最终持有者。
        let pixels = u64::from(w) * u64::from(h);
        let rgba8_bytes = pixels * 4;
        let linear_bytes = pixels * 4 * std::mem::size_of::<f32>() as u64;
        let peak = rgba8_bytes
            .checked_add(linear_bytes)
            .ok_or(ServiceError::Budget("composition_overflow"))?;
        let _decode_lease = self.budget.try_acquire(BudgetKind::External, peak)?;
        let rgba8 = image.to_rgba8().into_raw();
        // sRGB 8-bit → 线性 f32；alpha 保持 0..1，不作预乘。
        let mut samples = Vec::with_capacity(rgba8.len());
        for px in rgba8.as_chunks::<4>().0 {
            samples.push(srgb_to_linear(px[0]));
            samples.push(srgb_to_linear(px[1]));
            samples.push(srgb_to_linear(px[2]));
            samples.push(f32::from(px[3]) / 255.0);
        }
        // 身份只信解码样点：候选内容不符即当场拒绝，不被 provider 自报或 locator 蒙混。
        // expected 为空只用于"先解码求身份"的诊断入口；正式装配的引用身份必非空。
        if !expected_content_id.is_empty() {
            let content_id = digest_bytes(&crate::compositing::canonical_rgba_bytes(&samples));
            if !content_id.eq_ignore_ascii_case(expected_content_id) {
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
        })
    }

    fn import_asset(
        &self,
        source: &Path,
        display_name: &str,
    ) -> Result<CompositionAssetRef, ServiceError> {
        LocalFileCompositionProvider::import_asset(self, source, display_name)
    }
}

/// 标准 sRGB 8-bit → 线性（IEC 61966-2-1 EOTF），与 C19 规范线性 RGBA 同口径。
/// V4-03：按受管合成素材相同的解码样点口径重算 `content_id`，
/// 供备份归集核对逻辑身份；与文件字节摘要分开记录。
#[must_use]
pub fn decode_content_id(bytes: &[u8]) -> Option<String> {
    if bytes.len() as u64 > MAX_ASSET_BYTES {
        return None;
    }
    let image = image::load_from_memory(bytes).ok()?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|n| n > MAX_ASSET_PIXELS) {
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
    Some(digest_bytes(&crate::compositing::canonical_rgba_bytes(
        &samples,
    )))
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
