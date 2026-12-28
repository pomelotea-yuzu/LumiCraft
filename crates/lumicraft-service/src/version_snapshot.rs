//! V3-22 · 固定版本快照：把某次已渲染版本的高精度画面作为受管对象存取。
//!
//! 分工：本模块只管「一份扩展线性 RGBA 画面 → 内容寻址受管对象 → 稳定 `SnapshotRef`」
//! 以及按引用核验回读。渲染哪个修订由上层（来源选择）决定；这里拿到的是已经渲染好的
//! `WorkingImage`，不重跑显影、不读原片、不改来源版本。
//!
//! 语义（设计 §3、§7）：
//! - 快照保留透明与超白（f32 线性 RGBA），不套显示映射、缩图、输出锐化、水印或编码；
//! - 内容相同可复用，来源后续改版/删版不自动变化，更新须显式选新修订替换；
//! - 先写临时对象、核对后无覆盖发布；取消只丢临时文件，不留已保存引用；
//! - 回读逐项核对摘要、尺寸、修订，缺件或损坏 fail closed，不拿缩略图顶替。

#![allow(
    clippy::cast_possible_truncation,
    clippy::missing_panics_doc,
    reason = "头部字节换算在像素上限内安全；固定长度切片的 try_into 在长度校验后不会失败"
)]

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{SnapshotRef, VersionSnapshotSource, digest_bytes};
use sha2::{Digest as _, Sha256};

use crate::error::ServiceError;

/// 快照受管对象目录（相对应用数据根）。
const SNAPSHOT_DIR: &str = "version-snapshots";
/// 单幅快照像素上限：8192×8192（覆盖已支持 RAW 的原尺寸并留余量）。
const MAX_SNAPSHOT_PIXELS: u64 = 8192 * 8192;

/// 快照画面解释：扩展线性 RGBA（非预乘）。进入新对象身份与对象头。
pub const SNAPSHOT_PIXEL_INTERPRETATION: u32 = 1;

/// 快照文件头：魔数 + 版本 + 宽 + 高 + 画面解释 + 保留修订，随后是紧凑 f32 RGBA。
const HEADER_MAGIC: &[u8; 11] = b"LC-V322SNAP";
const HEADER_VERSION_V1: u32 = 1;
const HEADER_VERSION_V2: u32 = 2;
const HEADER_BYTES_V1: usize = 11 + 4 + 4 + 4 + 8;
const HEADER_BYTES_V2: usize = 11 + 4 + 4 + 4 + 4 + 8;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 新快照画面身份：包含尺寸、像素解释与线性 RGBA 内容，同像素异宽高/解释不共用对象。
#[must_use]
pub fn version_snapshot_content_id(
    width: u32,
    height: u32,
    interpretation: u32,
    samples: &[f32],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"lumicraft.version_snapshot.rgba.v2");
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(interpretation.to_le_bytes());
    hasher.update(
        u32::try_from(samples.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for value in samples {
        hasher.update(value.to_bits().to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn legacy_snapshot_content_id(samples: &[f32]) -> String {
    digest_bytes(&crate::compositing::canonical_rgba_bytes(samples))
}

/// 把一份已渲染画面存成受管快照对象，返回稳定引用。
///
/// 先算内容摘要、写临时对象、回读核对后无覆盖发布。同内容幂等复用；
/// 来源路径不进引用。取消（不调用本函数）不留下任何已保存对象。
///
/// # Errors
/// 尺寸/像素数越界、写盘失败、回读身份不符或预算不足。
pub fn store_version_snapshot(
    data_dir: &Path,
    width: u32,
    height: u32,
    revision: u64,
    samples: &[f32],
) -> Result<SnapshotRef, ServiceError> {
    store_version_snapshot_with_source(data_dir, width, height, revision, samples, None)
}

/// 带来源身份发布快照：画面对象按内容寻址，来源修订与照片/版本留在引用中。
///
/// 同画面不同修订安全复用同一对象文件，不争用文件、不互相覆盖；
/// 来源身份随 `SnapshotRef` 持久化并进入成像身份。
///
/// # Errors
/// 同 [`store_version_snapshot`]，另拒绝缺照片或版本身份的 `source`。
pub fn store_version_snapshot_with_source(
    data_dir: &Path,
    width: u32,
    height: u32,
    revision: u64,
    samples: &[f32],
    source: Option<VersionSnapshotSource>,
) -> Result<SnapshotRef, ServiceError> {
    if source
        .as_ref()
        .is_some_and(|s| s.photo_id.is_empty() || s.version_id.is_empty())
    {
        return Err(ServiceError::Fault("version_snapshot.source_invalid"));
    }
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || pixels > MAX_SNAPSHOT_PIXELS
        || samples.len() != pixels as usize * 4
        || samples.iter().any(|v| !v.is_finite())
    {
        return Err(ServiceError::Fault("version_snapshot.bad_frame"));
    }
    if revision == 0 {
        return Err(ServiceError::Fault("version_snapshot.revision"));
    }

    let content_id =
        version_snapshot_content_id(width, height, SNAPSHOT_PIXEL_INTERPRETATION, samples);
    let object_id: String = content_id.chars().take(32).collect();
    let dir = data_dir.join(SNAPSHOT_DIR);
    std::fs::create_dir_all(&dir)
        .map_err(|_| ServiceError::Fault("version_snapshot.publish_dir"))?;
    let final_path = dir.join(format!("{object_id}.bin"));
    let mut bytes = Vec::with_capacity(HEADER_BYTES_V2 + samples.len() * 4);
    bytes.extend_from_slice(HEADER_MAGIC);
    bytes.extend_from_slice(&HEADER_VERSION_V2.to_le_bytes());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&SNAPSHOT_PIXEL_INTERPRETATION.to_le_bytes());
    // 对象按画面内容寻址，来源修订属于引用身份，不写进共享对象头。
    bytes.extend_from_slice(&0u64.to_le_bytes());
    for value in samples {
        bytes.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    publish_atomic(&final_path, &bytes)
        .map_err(|()| ServiceError::Fault("version_snapshot.publish"))?;

    // 回读核对：摘要、尺寸、修订逐项一致才算发布成功。
    let stored = load_version_snapshot(
        data_dir,
        &SnapshotRef {
            object_id: object_id.clone(),
            content_id: content_id.clone(),
            revision,
            width,
            height,
            source: source.clone(),
        },
    )?;
    if stored.samples.as_slice() != samples {
        return Err(ServiceError::Fault("version_snapshot.publish_mismatch"));
    }
    Ok(SnapshotRef {
        object_id,
        content_id,
        revision,
        width,
        height,
        source,
    })
}

/// 把字节写到同目录唯一临时文件，完整落盘后原子替换发布。
///
/// 唯一临时名避免并发或中断留下的旧临时文件被复用；同卷 rename 保证读者只看到完整对象，
/// 不留下半截最终文件。写失败或 rename 失败会清理本次临时文件。
fn publish_atomic(final_path: &Path, bytes: &[u8]) -> Result<(), ()> {
    let dir = final_path.parent().ok_or(())?;
    let object = final_path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("snapshot");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let tmp = dir.join(format!(
        ".{object}.{}.{nanos:x}.{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let result = (|| -> Result<(), ()> {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| ())?;
        out.write_all(bytes).map_err(|_| ())?;
        out.flush().map_err(|_| ())?;
        out.sync_all().map_err(|_| ())?;
        drop(out);
        std::fs::rename(&tmp, final_path).map_err(|_| ())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn decode_snapshot_bytes(bytes: &[u8]) -> Result<(u32, u32, Option<u32>, Vec<f32>), ServiceError> {
    if bytes.len() < 15 || &bytes[..11] != HEADER_MAGIC {
        return Err(ServiceError::Fault("version_snapshot.header"));
    }
    let version = u32::from_le_bytes(bytes[11..15].try_into().unwrap());
    let (header_bytes, interpretation) = match version {
        HEADER_VERSION_V1 => {
            if bytes.len() < HEADER_BYTES_V1 {
                return Err(ServiceError::Fault("version_snapshot.header"));
            }
            (HEADER_BYTES_V1, None)
        }
        HEADER_VERSION_V2 => {
            if bytes.len() < HEADER_BYTES_V2 {
                return Err(ServiceError::Fault("version_snapshot.header"));
            }
            let interpretation = u32::from_le_bytes(bytes[23..27].try_into().unwrap());
            if interpretation != SNAPSHOT_PIXEL_INTERPRETATION {
                return Err(ServiceError::Fault("version_snapshot.mismatch"));
            }
            (HEADER_BYTES_V2, Some(interpretation))
        }
        _ => return Err(ServiceError::Fault("version_snapshot.header")),
    };
    let width = u32::from_le_bytes(bytes[15..19].try_into().unwrap());
    let height = u32::from_le_bytes(bytes[19..23].try_into().unwrap());
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_SNAPSHOT_PIXELS || bytes.len() != header_bytes + pixels as usize * 4 * 4 {
        return Err(ServiceError::Fault("version_snapshot.length"));
    }
    let mut samples = Vec::with_capacity(pixels as usize * 4);
    for chunk in bytes[header_bytes..].as_chunks::<4>().0 {
        let bits = u32::from_le_bytes(*chunk);
        let value = f32::from_bits(bits);
        if !value.is_finite() {
            return Err(ServiceError::Fault("version_snapshot.nonfinite"));
        }
        samples.push(value);
    }
    Ok((width, height, interpretation, samples))
}

/// 核对快照对象文件字节是否对应给定画面内容身份（兼容旧 v1 对象）。
#[must_use]
pub fn snapshot_bytes_match_identity(bytes: &[u8], expected_content_id: &str) -> bool {
    let Ok((width, height, interpretation, samples)) = decode_snapshot_bytes(bytes) else {
        return false;
    };
    let content_id = match interpretation {
        Some(interpretation) => {
            version_snapshot_content_id(width, height, interpretation, &samples)
        }
        None => legacy_snapshot_content_id(&samples),
    };
    content_id.eq_ignore_ascii_case(expected_content_id)
}

/// 按引用核验回读固定版本快照，返回紧凑 f32 RGBA 供求值器直接作为 `NodeAsset`。
///
/// 缺件、头部损坏、尺寸/修订不符、内容摘要不一致都 fail closed。
///
/// # Errors
/// 引用字段非法、对象缺件、头部/长度/摘要不符。
pub fn load_version_snapshot(
    data_dir: &Path,
    reference: &SnapshotRef,
) -> Result<lumicraft_core::NodeAsset, ServiceError> {
    if reference.object_id.is_empty()
        || reference.content_id.is_empty()
        || reference.revision == 0
        || reference.width == 0
        || reference.height == 0
    {
        return Err(ServiceError::Fault("version_snapshot.ref_invalid"));
    }
    let path = data_dir
        .join(SNAPSHOT_DIR)
        .join(format!("{}.bin", reference.object_id));
    let mut file =
        std::fs::File::open(&path).map_err(|_| ServiceError::Fault("version_snapshot.missing"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|_| ServiceError::Fault("version_snapshot.read"))?;
    let (width, height, interpretation, samples) = decode_snapshot_bytes(&bytes)?;
    if width != reference.width || height != reference.height {
        return Err(ServiceError::Fault("version_snapshot.mismatch"));
    }
    let content_id = match interpretation {
        Some(interpretation) => {
            version_snapshot_content_id(width, height, interpretation, &samples)
        }
        None => legacy_snapshot_content_id(&samples),
    };
    if !content_id.eq_ignore_ascii_case(&reference.content_id) {
        return Err(ServiceError::Fault("version_snapshot.content_mismatch"));
    }
    Ok(lumicraft_core::NodeAsset {
        node_id: 0, // 由调用方按树节点 ID 设置
        width,
        height,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lc-v322-snap-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn store_and_load_preserve_extended_rgba() {
        let dir = temp_dir("roundtrip");
        // 含超白与半透明：扩展线性值必须逐位保留。
        let samples = vec![1.5, 0.25, 0.0, 0.5, 0.1, 2.0, 0.7, 1.0];
        let reference = store_version_snapshot(&dir, 2, 1, 7, &samples).unwrap();
        assert_eq!(reference.width, 2);
        assert_eq!(reference.height, 1);
        assert_eq!(reference.revision, 7);
        let loaded = load_version_snapshot(&dir, &reference).unwrap();
        assert_eq!(loaded.samples, samples);
    }

    #[test]
    fn same_content_reuses_object() {
        let dir = temp_dir("reuse");
        let samples = vec![0.2, 0.3, 0.4, 1.0];
        let a = store_version_snapshot(&dir, 1, 1, 3, &samples).unwrap();
        let b = store_version_snapshot(&dir, 1, 1, 3, &samples).unwrap();
        assert_eq!(a.object_id, b.object_id, "同内容幂等复用");
        let files = std::fs::read_dir(dir.join(SNAPSHOT_DIR)).unwrap().count();
        assert_eq!(files, 1);
    }

    #[test]
    fn missing_and_mismatched_ref_fail_closed() {
        let dir = temp_dir("fail");
        let samples = vec![0.1, 0.2, 0.3, 1.0];
        let reference = store_version_snapshot(&dir, 1, 1, 5, &samples).unwrap();
        // 改尺寸 → 头部核对失败。
        let mut wrong = reference.clone();
        wrong.width = 2;
        assert!(load_version_snapshot(&dir, &wrong).is_err());
        // 改内容摘要 → 内容核对失败。
        let mut content = reference.clone();
        content.content_id = "forged".into();
        assert!(load_version_snapshot(&dir, &content).is_err());
        // 不存在的对象 → 缺件失败。
        let mut missing = reference;
        missing.object_id = "missing".into();
        assert!(load_version_snapshot(&dir, &missing).is_err());
    }

    #[test]
    fn same_pixels_different_revisions_share_object_and_keep_source() {
        let dir = temp_dir("revisions");
        let samples = vec![0.5, 0.2, 0.1, 1.0];
        let a = store_version_snapshot_with_source(
            &dir,
            1,
            1,
            3,
            &samples,
            Some(VersionSnapshotSource {
                photo_id: "p1".into(),
                version_id: "v1".into(),
                revision_token: "tok-a".into(),
            }),
        )
        .unwrap();
        let b = store_version_snapshot_with_source(
            &dir,
            1,
            1,
            9,
            &samples,
            Some(VersionSnapshotSource {
                photo_id: "p1".into(),
                version_id: "v2".into(),
                revision_token: "tok-b".into(),
            }),
        )
        .unwrap();
        assert_eq!(a.object_id, b.object_id, "同画面不同修订共用画面对象");
        assert_ne!(a.revision, b.revision, "来源修订留在各自引用中");
        assert_ne!(a.source, b.source, "来源照片/版本身份各自独立");
        assert_eq!(load_version_snapshot(&dir, &a).unwrap().samples, samples);
        assert_eq!(load_version_snapshot(&dir, &b).unwrap().samples, samples);
        let json = serde_json::to_string(&b).unwrap();
        let back: SnapshotRef = serde_json::from_str(&json).unwrap();
        assert_eq!(back.source, b.source);
        assert_eq!(back.canonical(), b.canonical());
    }

    #[test]
    fn bad_frame_rejected_before_publish() {
        let dir = temp_dir("badframe");
        assert!(store_version_snapshot(&dir, 0, 1, 1, &[]).is_err());
        let nan = vec![f32::NAN, 0.0, 0.0, 1.0];
        assert!(store_version_snapshot(&dir, 1, 1, 1, &nan).is_err());
        assert!(store_version_snapshot(&dir, 1, 1, 0, &[0.0, 0.0, 0.0, 1.0]).is_err());
    }

    #[test]
    fn same_pixels_with_different_shape_or_interpretation_do_not_collide() {
        let dir = temp_dir("shape");
        // 4 个相同像素排成 1×4 与 2×2：像素序列相同但宽高不同，身份与对象必须分开。
        let samples = vec![
            0.2, 0.4, 0.6, 1.0, 0.2, 0.4, 0.6, 1.0, 0.2, 0.4, 0.6, 1.0, 0.2, 0.4, 0.6, 1.0,
        ];
        let wide = store_version_snapshot(&dir, 4, 1, 1, &samples).unwrap();
        let square = store_version_snapshot(&dir, 2, 2, 1, &samples).unwrap();
        assert_ne!(wide.content_id, square.content_id, "尺寸进入画面身份");
        assert_ne!(wide.object_id, square.object_id, "尺寸不同不争用对象路径");
        assert_eq!(load_version_snapshot(&dir, &wide).unwrap().samples, samples);
        assert_eq!(
            load_version_snapshot(&dir, &square).unwrap().samples,
            samples
        );
        assert_eq!(
            std::fs::read_dir(dir.join(SNAPSHOT_DIR)).unwrap().count(),
            2
        );
        assert_ne!(
            version_snapshot_content_id(2, 2, SNAPSHOT_PIXEL_INTERPRETATION, &samples),
            version_snapshot_content_id(2, 2, SNAPSHOT_PIXEL_INTERPRETATION + 1, &samples),
            "像素解释进入画面身份"
        );
    }

    #[test]
    fn legacy_v1_object_header_and_identity_still_load() {
        let dir = temp_dir("legacy");
        let samples = vec![0.25f32, 0.5, 0.75, 1.0];
        let content_id = legacy_snapshot_content_id(&samples);
        let object_id: String = content_id.chars().take(32).collect();
        let snap_dir = dir.join(SNAPSHOT_DIR);
        std::fs::create_dir_all(&snap_dir).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(HEADER_MAGIC);
        bytes.extend_from_slice(&HEADER_VERSION_V1.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&7u64.to_le_bytes());
        for value in &samples {
            bytes.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        std::fs::write(snap_dir.join(format!("{object_id}.bin")), &bytes).unwrap();
        let reference = SnapshotRef {
            object_id,
            content_id,
            revision: 7,
            width: 1,
            height: 1,
            source: None,
        };
        assert_eq!(
            load_version_snapshot(&dir, &reference).unwrap().samples,
            samples
        );
        let mut wrong = reference;
        wrong.content_id = "forged".into();
        assert!(load_version_snapshot(&dir, &wrong).is_err());
    }

    #[test]
    fn publish_replaces_corrupt_final_and_ignores_stale_temp_files() {
        let dir = temp_dir("replace");
        let samples = vec![0.1f32, 0.2, 0.3, 1.0];
        let content_id = version_snapshot_content_id(1, 1, SNAPSHOT_PIXEL_INTERPRETATION, &samples);
        let object_id: String = content_id.chars().take(32).collect();
        let snap_dir = dir.join(SNAPSHOT_DIR);
        std::fs::create_dir_all(&snap_dir).unwrap();
        // 模拟旧实现写入中断留下的损坏最终文件与临时文件。
        std::fs::write(snap_dir.join(format!("{object_id}.bin")), b"partial").unwrap();
        let stale = snap_dir.join(format!(".{object_id}.stale.tmp"));
        std::fs::write(&stale, b"half").unwrap();
        let reference = store_version_snapshot(&dir, 1, 1, 3, &samples).unwrap();
        assert_eq!(reference.content_id, content_id);
        assert_eq!(
            load_version_snapshot(&dir, &reference).unwrap().samples,
            samples
        );
        let remaining: Vec<String> = std::fs::read_dir(&snap_dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            remaining
                .iter()
                .any(|name| name == &format!("{object_id}.bin"))
        );
        assert_eq!(
            remaining
                .iter()
                .filter(|name| {
                    std::path::Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
                })
                .count(),
            1,
            "本次发布不残留临时文件，旧临时文件不阻塞重试"
        );
    }
}
