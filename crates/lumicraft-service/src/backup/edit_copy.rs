//! V3-02 · `.lcedit` 单版本编辑副本。
//!
//! 磁盘满时把当前确认的一套修法写到用户另选的可写卷：独立文件标识 `LCEDIT01`，
//! 只用流式长度 + SHA-256 校验；负载是自包含的 JSON（原片身份 + 完整文档 + 成像版本），
//! 不含历史、原片本体或库内对象实体。旧版整库读取器 magic 不符直接拒绝，
//! 改扩展名也不会被误当成整库恢复。导入时只作为新版本写入，不替换任何记录。

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::BackupError;
use crate::archive::SourceBinding;
use lumicraft_core::{EditDocument, ImageVersions};

/// 文件标识：8 字节，与整库 `LCBACKUP` 区分。
const MAGIC: &[u8; 8] = b"LCEDIT01";
/// 固定头：magic(8) + 负载长度(u64) + 创建时间(u64)。
const HEADER_LEN: usize = 24;
/// 尾部摘要长。
const TRAILER_LEN: usize = 32;
/// 负载上限 64 MiB：只含文档 JSON，远小于整库。
const MAX_PAYLOAD: u64 = 64 * 1024 * 1024;
const COPY_BUF: usize = 64 * 1024;

/// 副本内容：自包含的一套修法。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditCopyPayload {
    /// 原片规范路径（仅用于导入时定位提示，不校验存在）。
    pub source_path: String,
    pub source_sha256: String,
    pub document_json: String,
    pub image_versions: ImageVersions,
}

/// 副本摘要（展示用）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditCopySummary {
    pub created_at: i64,
    pub source_file_name: String,
    pub digest: String,
    pub contains_notice: &'static str,
}

pub const CONTAINS_NOTICE: &str =
    "副本仅含当前确认的一套修法，不含历史、原片本体与外部素材；导入只作为新版本，不替换已有记录。";

/// 把一套修法写成 `.lcedit`。目标必须尚不存在；同卷私有暂存写好后无覆盖发布。
///
/// # Errors
///
/// 目标被占、负载超限或写出失败时返回 [`BackupError`]。
pub fn save_copy(
    dest: &Path,
    binding: &SourceBinding,
    document: &EditDocument,
    versions: &ImageVersions,
    created_at: i64,
) -> Result<EditCopySummary, BackupError> {
    let payload = EditCopyPayload {
        source_path: binding.canonical_path.to_string_lossy().to_string(),
        source_sha256: binding.sha256.clone(),
        document_json: document
            .to_json()
            .map_err(|_| BackupError::Io("edit_copy_encode"))?,
        image_versions: versions.clone(),
    };
    let json = serde_json::to_vec(&payload).map_err(|_| BackupError::Io("edit_copy_serialize"))?;
    let len = u64::try_from(json.len()).map_err(|_| BackupError::Budget("edit_copy_len"))?;
    if len > MAX_PAYLOAD {
        return Err(BackupError::Budget("edit_copy_too_large"));
    }
    let parent = dest.parent().ok_or(BackupError::Target("no_parent"))?;
    std::fs::create_dir_all(parent).map_err(|_| BackupError::Io("edit_copy_dir"))?;
    if dest.exists() {
        return Err(BackupError::Target("exists"));
    }
    let stage = parent.join(format!(
        ".{}.stage",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("copy")
    ));
    if stage.exists() {
        return Err(BackupError::Target("stage_exists"));
    }
    let digest = {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)
            .map_err(|_| BackupError::Target("stage_create"))?;
        let mut header = Vec::with_capacity(HEADER_LEN);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&len.to_le_bytes());
        header.extend_from_slice(&created_at.to_le_bytes());
        out.write_all(&header)
            .map_err(|_| BackupError::Io("edit_copy_header"))?;
        let mut hasher = Sha256::new();
        hasher.update(&header);
        out.write_all(&json)
            .map_err(|_| BackupError::Io("edit_copy_write"))?;
        hasher.update(&json);
        let digest = hasher.finalize();
        out.write_all(&digest)
            .map_err(|_| BackupError::Io("edit_copy_trailer"))?;
        out.sync_all()
            .map_err(|_| BackupError::Io("edit_copy_sync"))?;
        digest
    };
    // 无覆盖发布。
    match OpenOptions::new().write(true).create_new(true).open(dest) {
        Ok(marker) => drop(marker),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&stage);
            return Err(BackupError::Target("exists"));
        }
        Err(_) => {
            let _ = std::fs::remove_file(&stage);
            return Err(BackupError::Target("create"));
        }
    }
    if std::fs::rename(&stage, dest).is_err() {
        let _ = std::fs::remove_file(&stage);
        let _ = std::fs::remove_file(dest);
        return Err(BackupError::Io("edit_copy_publish"));
    }
    Ok(EditCopySummary {
        created_at,
        source_file_name: binding
            .canonical_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        digest: super::format::hex_digest(digest),
        contains_notice: CONTAINS_NOTICE,
    })
}

/// 读回并校验一份 `.lcedit`，返回其中的修法。magic、长度与摘要任一不符即拒绝。
///
/// # Errors
///
/// 文件损坏、摘要不符、内容超限或文档无法解释时返回 [`BackupError`]。
pub fn read_copy(path: &Path) -> Result<(EditCopyPayload, EditDocument), BackupError> {
    let mut file = File::open(path).map_err(|_| BackupError::Target("unreadable"))?;
    let total = file
        .metadata()
        .map_err(|_| BackupError::Target("stat"))?
        .len();
    let header_len = HEADER_LEN;
    if total < (header_len + TRAILER_LEN) as u64 {
        return Err(BackupError::Rejected("edit_copy_truncated"));
    }
    let mut header = vec![0_u8; header_len];
    file.read_exact(&mut header)
        .map_err(|_| BackupError::Rejected("edit_copy_header"))?;
    if &header[..8] != MAGIC {
        return Err(BackupError::Rejected("not_edit_copy"));
    }
    let len = u64::from_le_bytes(header[8..16].try_into().unwrap_or([0; 8]));
    if len > MAX_PAYLOAD {
        return Err(BackupError::Budget("edit_copy_too_large"));
    }
    let declared = (header_len as u64)
        .checked_add(len)
        .and_then(|n| n.checked_add(TRAILER_LEN as u64))
        .ok_or(BackupError::Budget("edit_copy_overflow"))?;
    if declared != total {
        return Err(BackupError::Rejected("edit_copy_length"));
    }
    let mut hasher = Sha256::new();
    hasher.update(&header);
    let mut payload = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    let mut buf = vec![0_u8; COPY_BUF];
    let mut left = len;
    while left > 0 {
        let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = file
            .read(&mut buf[..want])
            .map_err(|_| BackupError::Io("edit_copy_read"))?;
        if n == 0 {
            return Err(BackupError::Rejected("edit_copy_short"));
        }
        hasher.update(&buf[..n]);
        payload.extend_from_slice(&buf[..n]);
        left -= n as u64;
    }
    let mut trailer = [0_u8; TRAILER_LEN];
    file.read_exact(&mut trailer)
        .map_err(|_| BackupError::Rejected("edit_copy_trailer"))?;
    if trailer[..] != hasher.finalize()[..] {
        return Err(BackupError::Rejected("edit_copy_digest"));
    }
    let copy: EditCopyPayload =
        serde_json::from_slice(&payload).map_err(|_| BackupError::Rejected("edit_copy_json"))?;
    let document = EditDocument::from_json(&copy.document_json)
        .map_err(|_| BackupError::Rejected("edit_copy_document"))?;
    // 成像版本必须与文档兼容。
    if !copy.image_versions.accepts_document_schema(document.schema) {
        return Err(BackupError::Rejected("edit_copy_schema"));
    }
    Ok((copy, document))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_core::ENGINE_VERSION;

    fn versions() -> ImageVersions {
        ImageVersions {
            engine: ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        }
    }

    fn doc() -> EditDocument {
        EditDocument::baseline().normalized((64, 48))
    }

    #[test]
    fn save_then_read_round_trip() {
        let dir = std::env::temp_dir().join(format!("lcedit-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("edit.lcedit");
        let b = SourceBinding::new(dir.join("photo.png"), "a".repeat(64));
        let summary = save_copy(&dest, &b, &doc(), &versions(), 1000).unwrap();
        assert_eq!(summary.source_file_name, "photo.png");
        let (copy, document) = read_copy(&dest).unwrap();
        assert_eq!(copy.source_sha256, "a".repeat(64));
        assert_eq!(document, doc());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_whole_archive_magic_and_corruption() {
        let dir = std::env::temp_dir().join(format!("lcedit-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("edit.lcedit");
        let b = SourceBinding::new(dir.join("photo.png"), "a".repeat(64));
        save_copy(&dest, &b, &doc(), &versions(), 1000).unwrap();
        let mut bytes = std::fs::read(&dest).unwrap();
        bytes[0] = b'X';
        std::fs::write(&dest, bytes).unwrap();
        assert_eq!(
            read_copy(&dest),
            Err(BackupError::Rejected("not_edit_copy"))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn never_overwrites_existing() {
        let dir = std::env::temp_dir().join(format!("lcedit-exists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("edit.lcedit");
        std::fs::write(&dest, b"keep").unwrap();
        let b = SourceBinding::new(dir.join("photo.png"), "a".repeat(64));
        assert!(matches!(
            save_copy(&dest, &b, &doc(), &versions(), 1000),
            Err(BackupError::Target("exists"))
        ));
        assert_eq!(std::fs::read(&dest).unwrap(), b"keep");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
