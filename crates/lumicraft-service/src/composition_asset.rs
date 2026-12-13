//! C29/R10 · 私有合成图层的正式本机文件 provider。
//!
//! 从**确切方案素材引用里的 `locator`** 定位（相对应用数据根解析，拒绝逃出根与绝对路径），
//! 在独占暂存下有界读取、解码为规范线性 RGBA；身份 `content_id` 由装配层按样点重算核对，
//! provider 不自证身份。只读身份不采信候选自报；零权重／停用层仍走既有旁路。

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use lumicraft_core::digest_bytes;
use sha2::{Digest as _, Sha256};

use crate::budget::{BudgetKind, ResourceBudget};
use crate::compositing::{CompositionAssetProvider, RawLayerAsset};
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
        let file = std::fs::File::open(&path)
            .map_err(|_| ServiceError::External("composition.asset_missing".into()))?;
        let len = file
            .metadata()
            .map_err(|_| ServiceError::External("composition.asset_unreadable".into()))?
            .len();
        if len == 0 || len > MAX_ASSET_BYTES {
            return Err(ServiceError::External("composition.asset_too_large".into()));
        }
        let _lease = self.budget.try_acquire(BudgetKind::External, len)?;
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(usize::MAX));
        let mut reader = file;
        reader
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::External("composition.asset_read".into()))?;
        if bytes.len() as u64 != len {
            return Err(ServiceError::External("composition.asset_short".into()));
        }
        let image = image::load_from_memory(&bytes)
            .map_err(|_| ServiceError::External("composition.asset_decode".into()))?;
        let (w, h) = (image.width(), image.height());
        if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|n| n > MAX_ASSET_PIXELS) {
            return Err(ServiceError::External("composition.asset_too_large".into()));
        }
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
        })
    }
}

/// 标准 sRGB 8-bit → 线性（IEC 61966-2-1 EOTF），与 C19 规范线性 RGBA 同口径。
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
