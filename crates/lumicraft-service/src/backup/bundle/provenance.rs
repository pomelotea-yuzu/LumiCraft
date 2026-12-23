//! V3-26/2.4 · 恢复归属记录与跨卷发布裁决。
//!
//! 任一素材或原片对外可见**之前**，先持久化本次操作与各卷暂存/最终目录、预期文件身份及
//! 已有复用项。这样若在原片目录发布、候选库切换或提交回执之间退出，重启能确定可见文件来自
//! 哪次操作，且不会凭目标路径删除用户改过的文件。
//!
//! V4-02：归属区分计划发布、实际创建与复用已有；记录目标所在卷的锚点身份（最近已存在
//! 祖先目录的规范路径、设备号与 inode），卷离线或目录被替换时保留待确认记录并阻写。
//! 旧版（schema 1）记录仍可解析：`publishedByUs` 映射为实际创建／复用，缺少的旧库身份由
//! 同一操作的可信切库准备记录补证。
//!
//! 裁决口径：库未提交一律用最后可用旧库，即使已有新文件在外部卷可见；无法确定提交归属时
//! 保留双方并停写，提供重试或回退；取消/回退只清理确属本次、仍可核验且未被用户改动的对象；
//! 卷离线或身份存疑时保留待确认记录。

use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use super::BundleError;

/// 归属记录格式版本。
pub const PROVENANCE_SCHEMA: u32 = 2;
const LEGACY_PROVENANCE_SCHEMA: u32 = 1;
/// 归属记录文件名（位于档库所在工作区）。
pub const PROVENANCE_FILE: &str = ".v326-restore-provenance.json";

/// 单个已登记文件的归属状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAttribution {
    /// 计划发布：登记了目标与摘要，实际创建尚未落盘确认；回退清理不得删除。
    Planned,
    /// 本次操作实际创建（发布成功并已补记归属）。
    CreatedByUs,
    /// 复用了目标位置已有的同内容文件，不属于本次创建。
    Reused,
}

impl FileAttribution {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::CreatedByUs => "created",
            Self::Reused => "reused",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "planned" => Some(Self::Planned),
            "created" => Some(Self::CreatedByUs),
            "reused" => Some(Self::Reused),
            _ => None,
        }
    }
}

/// 目标所在卷的身份锚点：最近已存在祖先目录的规范路径、设备号与 inode。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeAnchor {
    pub anchor: String,
    pub device: u64,
    pub inode: u64,
}

impl VolumeAnchor {
    /// 卷身份是否仍匹配：锚点目录仍存在、仍是同一设备与 inode、规范路径未变。
    #[must_use]
    pub fn still_matches(&self) -> bool {
        let path = Path::new(&self.anchor);
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return false;
        };
        if !meta.is_dir() || meta.dev() != self.device || meta.ino() != self.inode {
            return false;
        }
        std::fs::canonicalize(path)
            .is_ok_and(|canon| canon.to_string_lossy().as_ref() == self.anchor)
    }
}

/// 计算目标文件所在卷的锚点：沿父目录向上找最近的已存在目录，取规范路径、设备号与 inode。
#[must_use]
pub fn anchor_for(target: &Path) -> Option<VolumeAnchor> {
    let mut current = target.parent()?.to_path_buf();
    loop {
        if let Ok(canon) = std::fs::canonicalize(&current)
            && let Ok(meta) = std::fs::symlink_metadata(&canon)
            && meta.is_dir()
        {
            return Some(VolumeAnchor {
                anchor: canon.to_string_lossy().to_string(),
                device: meta.dev(),
                inode: meta.ino(),
            });
        }
        if !current.pop() {
            return None;
        }
    }
}

/// 一次跨卷发布登记的文件：最终位置、预期身份、归属与卷锚点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedFile {
    /// 最终绝对路径（跨卷，路径字符串）。
    pub path: String,
    /// 预期字节摘要。
    pub sha256: String,
    /// 归属状态：计划发布 / 实际创建 / 复用已有。
    pub attribution: FileAttribution,
    /// 写入时记录的卷锚点；旧记录可能没有。
    pub volume: Option<VolumeAnchor>,
}

/// 恢复归属记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreProvenance {
    pub schema: u32,
    /// 本次操作 ID，与切换记录共用同一身份。
    pub op_id: String,
    /// 候选快照摘要。
    pub candidate_sha: String,
    /// 档库是否已提交切换。
    pub committed: bool,
    /// 操作前旧库是否存在（`false` 为经核实的无旧库，首次恢复）；旧记录缺失为 `None`。
    pub had_original: Option<bool>,
    /// 操作前旧库摘要（有旧库时）。
    pub original_sha: Option<String>,
    /// 跨卷发布的文件清单。
    pub files: Vec<PublishedFile>,
    /// 旧版字段：写入时恒为真；新裁决按文件卷锚点判断可用性。
    pub volumes_online: bool,
    /// 回退已成功但仍有文件未核对清理时的待办标记。
    pub cleanup_pending: bool,
}

/// 启动裁决阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenancePhase {
    /// 没有归属记录，正常启动。
    None,
    /// 已登记但库未提交：保留旧库，等待确认或回退。
    PendingUncommitted,
    /// 已提交：接已验候选，核对外部文件。
    Committed,
    /// 卷离线或身份存疑：保留双方、停写。
    Undecidable,
}

impl RestoreProvenance {
    /// 稳定序列化。
    ///
    /// # Errors
    ///
    /// 序列化失败（当前定义下不会发生）。
    pub fn to_json(&self) -> Result<String, BundleError> {
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"schema\":{},\"opId\":\"{}\",\"candidateSha\":\"{}\",\"committed\":{},\"hadOriginal\":{},\"originalSha\":{},\"cleanupPending\":{},\"volumesOnline\":{},\"files\":[",
            self.schema,
            escape_json(&self.op_id),
            escape_json(&self.candidate_sha),
            self.committed,
            self.had_original
                .map_or_else(|| "null".to_string(), |had| had.to_string()),
            self.original_sha.as_ref().map_or_else(
                || "null".to_string(),
                |sha| format!("\"{}\"", escape_json(sha))
            ),
            self.cleanup_pending,
            self.volumes_online
        );
        let mut files = self.files.clone();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        for (i, f) in files.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let volume = f.volume.as_ref().map_or_else(
                || "null".to_string(),
                |volume| {
                    format!(
                        "{{\"anchor\":\"{}\",\"device\":{},\"inode\":{}}}",
                        escape_json(&volume.anchor),
                        volume.device,
                        volume.inode
                    )
                },
            );
            let _ = write!(
                out,
                "{{\"path\":\"{}\",\"sha256\":\"{}\",\"attribution\":\"{}\",\"volume\":{}}}",
                escape_json(&f.path),
                escape_json(&f.sha256),
                f.attribution.as_str(),
                volume
            );
        }
        out.push_str("]}");
        Ok(out)
    }

    /// 从 JSON 解析；支持当前版本与旧版（schema 1）。版本不符或字段非法拒绝。
    ///
    /// # Errors
    ///
    /// JSON 非法、版本不受支持或字段类型错误。
    #[allow(clippy::too_many_lines, reason = "兼容两版归属记录逐字段解析")]
    pub fn from_json(text: &str) -> Result<Self, BundleError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| BundleError::Scan("provenance_json"))?;
        let schema = value
            .get("schema")
            .and_then(serde_json::Value::as_u64)
            .ok_or(BundleError::Scan("provenance_schema"))?;
        let legacy = schema == u64::from(LEGACY_PROVENANCE_SCHEMA);
        if !legacy && schema != u64::from(PROVENANCE_SCHEMA) {
            return Err(BundleError::Scan("provenance_version"));
        }
        let string = |key: &str| -> Result<String, BundleError> {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .ok_or(BundleError::Scan("provenance_string"))
        };
        let optional_string = |key: &str| -> Option<String> {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let mut files = Vec::new();
        if let Some(arr) = value.get("files").and_then(serde_json::Value::as_array) {
            for item in arr {
                let path = item
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(BundleError::Scan("provenance_file_path"))?
                    .to_string();
                let sha256 = item
                    .get("sha256")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(BundleError::Scan("provenance_file_sha"))?
                    .to_string();
                let attribution = if legacy {
                    let published = item
                        .get("publishedByUs")
                        .and_then(serde_json::Value::as_bool)
                        .ok_or(BundleError::Scan("provenance_file_flag"))?;
                    if published {
                        FileAttribution::CreatedByUs
                    } else {
                        FileAttribution::Reused
                    }
                } else {
                    let name = item
                        .get("attribution")
                        .and_then(serde_json::Value::as_str)
                        .ok_or(BundleError::Scan("provenance_file_attribution"))?;
                    FileAttribution::parse(name)
                        .ok_or(BundleError::Scan("provenance_file_attribution"))?
                };
                let volume = item
                    .get("volume")
                    .and_then(serde_json::Value::as_object)
                    .map(|object| -> Result<VolumeAnchor, BundleError> {
                        Ok(VolumeAnchor {
                            anchor: object
                                .get("anchor")
                                .and_then(serde_json::Value::as_str)
                                .ok_or(BundleError::Scan("provenance_volume_anchor"))?
                                .to_string(),
                            device: object
                                .get("device")
                                .and_then(serde_json::Value::as_u64)
                                .ok_or(BundleError::Scan("provenance_volume_device"))?,
                            inode: object
                                .get("inode")
                                .and_then(serde_json::Value::as_u64)
                                .ok_or(BundleError::Scan("provenance_volume_inode"))?,
                        })
                    })
                    .transpose()?;
                files.push(PublishedFile {
                    path,
                    sha256,
                    attribution,
                    volume,
                });
            }
        }
        Ok(Self {
            schema: PROVENANCE_SCHEMA,
            op_id: string("opId")?,
            candidate_sha: string("candidateSha")?,
            committed: value
                .get("committed")
                .and_then(serde_json::Value::as_bool)
                .ok_or(BundleError::Scan("provenance_bool"))?,
            had_original: if legacy {
                None
            } else {
                value
                    .get("hadOriginal")
                    .and_then(serde_json::Value::as_bool)
            },
            original_sha: if legacy {
                None
            } else {
                optional_string("originalSha")
            },
            files,
            volumes_online: value
                .get("volumesOnline")
                .and_then(serde_json::Value::as_bool)
                .ok_or(BundleError::Scan("provenance_bool"))?,
            cleanup_pending: if legacy {
                false
            } else {
                value
                    .get("cleanupPending")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            },
        })
    }

    /// 启动裁决：只依据记录与档库位摘要，不执行任何文件操作。
    ///
    /// `db_sha` 是档库位当前摘要（不存在为 `None`）；`original_sha` 是切换前旧库摘要。
    #[must_use]
    pub fn decide(&self, db_sha: Option<&str>, original_sha: Option<&str>) -> ProvenancePhase {
        if !self.volumes_online {
            return ProvenancePhase::Undecidable;
        }
        if self.committed {
            // 提交可见：档库位必须确为候选，否则无法裁决。
            if db_sha.is_some_and(|s| s.eq_ignore_ascii_case(&self.candidate_sha)) {
                return ProvenancePhase::Committed;
            }
            return ProvenancePhase::Undecidable;
        }
        // 库未提交：档库位仍是旧库（或旧库已不在但候选尚未提交）→ 保留旧库。
        let db_is_original =
            original_sha.is_some_and(|o| db_sha.is_some_and(|d| d.eq_ignore_ascii_case(o)));
        if db_is_original || db_sha.is_none() {
            return ProvenancePhase::PendingUncommitted;
        }
        ProvenancePhase::Undecidable
    }

    /// 卷锚点失配的文件（卷离线、目录被替换或身份不符）。
    #[must_use]
    pub fn volume_mismatches(&self) -> Vec<&PublishedFile> {
        self.files
            .iter()
            .filter(|file| {
                file.volume
                    .as_ref()
                    .is_some_and(|volume| !volume.still_matches())
            })
            .collect()
    }

    /// 列出可安全回收的文件：仅本次实际创建、未被用户改动（摘要仍吻合）、卷锚点匹配。
    ///
    /// `digest_of` 由调用方提供实时摘要；计划发布、复用项与摘要变化的用户文件都保留。
    #[must_use]
    pub fn reclaimable<F>(&self, digest_of: F) -> Vec<&PublishedFile>
    where
        F: Fn(&str) -> Option<String>,
    {
        if !self.volumes_online {
            return Vec::new();
        }
        self.files
            .iter()
            .filter(|f| {
                f.attribution == FileAttribution::CreatedByUs
                    && f.volume.as_ref().is_none_or(VolumeAnchor::still_matches)
                    && digest_of(&f.path).is_some_and(|d| d.eq_ignore_ascii_case(&f.sha256))
            })
            .collect()
    }
}

/// 写入归属记录：原子换名，先写同卷临时文件再 rename。
///
/// 必须在任何跨卷文件正式可见前调用。
///
/// # Errors
///
/// 工作区不可写或写出失败。
pub fn write(workspace_dir: &Path, record: &RestoreProvenance) -> Result<(), BundleError> {
    let text = record.to_json()?;
    let final_path = workspace_dir.join(PROVENANCE_FILE);
    let temp = workspace_dir.join(format!(".{PROVENANCE_FILE}.tmp-{}", record.op_id));
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|_| BundleError::Scan("provenance_temp"))?;
        file.write_all(text.as_bytes())
            .map_err(|_| BundleError::Scan("provenance_write"))?;
        file.sync_all()
            .map_err(|_| BundleError::Scan("provenance_sync"))?;
    }
    std::fs::rename(&temp, &final_path).map_err(|_| BundleError::Scan("provenance_publish"))?;
    sync_dir(workspace_dir)?;
    Ok(())
}

/// 读取归属记录；不存在返回 `None`。
///
/// # Errors
///
/// 记录存在但损坏或版本不符时返回错误（不可判定，不能忽略）。
pub fn read(workspace_dir: &Path) -> Result<Option<RestoreProvenance>, BundleError> {
    let path = workspace_dir.join(PROVENANCE_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path).map_err(|_| BundleError::Scan("provenance_read"))?;
    Ok(Some(RestoreProvenance::from_json(&text)?))
}

/// 标记提交：把记录的 `committed` 置真并重写出。
///
/// # Errors
///
/// 记录缺失或写出失败。
pub fn mark_committed(workspace_dir: &Path) -> Result<(), BundleError> {
    let mut record = read(workspace_dir)?.ok_or(BundleError::Scan("provenance_missing"))?;
    record.committed = true;
    write(workspace_dir, &record)
}

/// 清除归属记录（完成或回退后）。
pub fn clear(workspace_dir: &Path) {
    let _ = std::fs::remove_file(workspace_dir.join(PROVENANCE_FILE));
}

fn sync_dir(dir: &Path) -> Result<(), BundleError> {
    std::fs::File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| BundleError::Scan("provenance_sync_dir"))
}

fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-prov-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(path: &str, sha: &str, attribution: FileAttribution) -> PublishedFile {
        PublishedFile {
            path: path.to_string(),
            sha256: sha.to_string(),
            attribution,
            volume: None,
        }
    }

    fn record(committed: bool, online: bool) -> RestoreProvenance {
        RestoreProvenance {
            schema: PROVENANCE_SCHEMA,
            op_id: "op-1".to_string(),
            candidate_sha: "candidate-sha".to_string(),
            committed,
            had_original: Some(true),
            original_sha: Some("old-sha".to_string()),
            files: vec![
                file("/vol/new/a.jpg", "sha-a", FileAttribution::CreatedByUs),
                file("/vol/new/b.jpg", "sha-b", FileAttribution::Reused),
                file("/vol/new/c.jpg", "sha-c", FileAttribution::Planned),
            ],
            volumes_online: online,
            cleanup_pending: false,
        }
    }

    #[test]
    fn provenance_roundtrip_is_stable() {
        let r = record(false, true);
        let json = r.to_json().unwrap();
        assert_eq!(RestoreProvenance::from_json(&json).unwrap(), r);
    }

    #[test]
    fn legacy_v1_record_maps_published_flag_and_missing_identity() {
        let legacy = "{\"schema\":1,\"opId\":\"op-old\",\"candidateSha\":\"cand\",\"committed\":false,\"volumesOnline\":true,\"files\":[{\"path\":\"/a\",\"sha256\":\"s1\",\"publishedByUs\":true},{\"path\":\"/b\",\"sha256\":\"s2\",\"publishedByUs\":false}]}";
        let parsed = RestoreProvenance::from_json(legacy).unwrap();
        assert_eq!(parsed.op_id, "op-old");
        assert_eq!(
            parsed.had_original, None,
            "旧记录缺旧库身份，交由同一操作补证"
        );
        assert_eq!(parsed.original_sha, None);
        assert_eq!(parsed.files[0].attribution, FileAttribution::CreatedByUs);
        assert_eq!(parsed.files[1].attribution, FileAttribution::Reused);
        // 兼容写回当前版本。
        let back = RestoreProvenance::from_json(&parsed.to_json().unwrap()).unwrap();
        assert_eq!(back, parsed);
    }

    #[test]
    fn decide_uncommitted_keeps_old_library() {
        let r = record(false, true);
        assert_eq!(
            r.decide(Some("old-sha"), Some("old-sha")),
            ProvenancePhase::PendingUncommitted
        );
        // 档库位已是候选但记录未提交 → 不可判定，不接库。
        assert_eq!(
            r.decide(Some("candidate-sha"), Some("old-sha")),
            ProvenancePhase::Undecidable
        );
    }

    #[test]
    fn decide_committed_requires_candidate_identity() {
        let r = record(true, true);
        assert_eq!(
            r.decide(Some("candidate-sha"), Some("old-sha")),
            ProvenancePhase::Committed
        );
        assert_eq!(
            r.decide(Some("old-sha"), Some("old-sha")),
            ProvenancePhase::Undecidable
        );
    }

    #[test]
    fn offline_volume_is_undecidable_and_reclaims_nothing() {
        let r = record(false, false);
        assert_eq!(r.decide(None, None), ProvenancePhase::Undecidable);
        assert_eq!(r.reclaimable(|_| Some("sha-a".to_string())).len(), 0);
    }

    #[test]
    fn reclaim_only_matches_own_unmodified_files() {
        let r = record(false, true);
        let reclaimable = r.reclaimable(|path| {
            if path.ends_with("a.jpg") {
                Some("sha-a".to_string())
            } else if path.ends_with("b.jpg") {
                Some("sha-b".to_string())
            } else {
                Some("sha-c".to_string())
            }
        });
        // 只有本次创建的 a.jpg 且摘要吻合可回收；复用项与计划项保留。
        assert_eq!(reclaimable.len(), 1);
        assert!(reclaimable[0].path.ends_with("a.jpg"));
        // 用户改动过的 a.jpg 摘要不再吻合 → 保留。
        assert_eq!(r.reclaimable(|_| Some("changed".to_string())).len(), 0);
    }

    #[test]
    fn anchor_detects_directory_replacement_and_missing_volume() {
        let dir = temp("anchor");
        let target = dir.join("out").join("photo.png");
        std::fs::create_dir_all(dir.join("out")).unwrap();
        let anchor = anchor_for(&target).unwrap();
        assert!(anchor.still_matches());
        std::fs::rename(dir.join("out"), dir.join("out-old")).unwrap();
        assert!(!anchor.still_matches(), "目录移走后卷锚点不再匹配");
        std::fs::create_dir_all(dir.join("out")).unwrap();
        // 路径重建：设备相同但 inode 变化 → 卷身份不再匹配。
        assert!(!anchor.still_matches());
        let record = RestoreProvenance {
            files: vec![PublishedFile {
                path: target.to_string_lossy().to_string(),
                sha256: "sha".to_string(),
                attribution: FileAttribution::CreatedByUs,
                volume: Some(anchor),
            }],
            ..record(false, true)
        };
        assert_eq!(record.volume_mismatches().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn write_read_mark_and_clear() {
        let dir = temp("io");
        assert!(read(&dir).unwrap().is_none());
        let r = record(false, true);
        write(&dir, &r).unwrap();
        assert_eq!(read(&dir).unwrap(), Some(r));
        mark_committed(&dir).unwrap();
        assert!(read(&dir).unwrap().unwrap().committed);
        clear(&dir);
        assert!(read(&dir).unwrap().is_none());
    }
}
