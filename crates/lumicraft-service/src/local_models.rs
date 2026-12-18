//! V3-13 · 本机模型与离线能力的**纯逻辑核心**（可无网络、无平台单测）。
//!
//! 这里只做：能力目录数据模型、资源清单解析与校验、下载请求安全校验、逐文件摘要核验、
//! 就绪/受限判定与安装/移除决策。真正的 HTTPS 下载、Core ML 编译与生效切换在
//! [`crate::EditorService`] 的编排与平台桥里完成，且只能消费这里核验过的清单与字节。
//!
//! 红线：目录/状态不含路径、照片、EXIF 与分析结果；下载只按清单里的资源 ID 与版本，
//! 界面不提供下载地址与安装路径；任何摘要不符都不得进入"就绪"。

#![allow(clippy::doc_markdown, reason = "能力码与协议字段是稳定串")]
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::culling::rules::{INPUT_VERSION, RULES_VERSION};
use crate::error::ServiceError;

/// 能力来源类别。系统项由操作系统管理，应用不下载/移除同版。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySource {
    Builtin,
    System,
    Bundled,
    Downloadable,
}

/// 一项能力的就绪状态。系统未披露的版本/体积明确标注，不臆造。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Readiness {
    Ready,
    Missing,
    PendingVerify,
    Incompatible,
    UpdateAvailable,
}

/// 能力目录的一项（线上投影）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub id: &'static str,
    pub purpose: &'static str,
    pub source: CapabilitySource,
    pub readiness: Readiness,
    pub version: Option<String>,
    /// 本机占用字节；系统/内置不披露时为 None。
    pub bytes_on_disk: Option<u64>,
    /// 受限原因稳定码；就绪为空。
    pub reason: Option<&'static str>,
}

/// 清单里的一个文件：相对位置 + 字节数 + SHA-256（小写十六进制）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFile {
    pub relative_path: String,
    pub size: u64,
    pub sha256: String,
}

/// 一个可下载资源的固定发布清单。发布后修订与摘要都不得变。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceManifest {
    pub resource_id: String,
    pub version: String,
    /// 审核过的分发目录 ID（不是下载 URL）。
    pub directory_id: String,
    pub license: String,
    pub attribution: String,
    /// 兼容条件（如最低系统版本）；空表示无额外限制。
    pub compatibility: String,
    pub files: Vec<ManifestFile>,
}

impl ResourceManifest {
    /// 清单自洽性：资源/版本/目录/许可非空，文件非空，相对路径为规范相对路径，
    /// 每个摘要是 64 位十六进制且无重复路径。任一项不满足都不得发布。
    ///
    /// # Errors
    /// 返回稳定错误码，界面按码显示"清单不可用"。
    pub fn validate(&self) -> Result<(), ServiceError> {
        if !safe_segment(&self.resource_id)
            || !safe_segment(&self.version)
            || self.directory_id.is_empty()
            || self.license.is_empty()
        {
            return Err(ServiceError::Fault("model.manifest.header"));
        }
        if self.files.is_empty() {
            return Err(ServiceError::Fault("model.manifest.files_empty"));
        }
        let mut paths = BTreeSet::new();
        for f in &self.files {
            let p = &f.relative_path;
            if p.is_empty()
                || p.starts_with('/')
                || p.split('/').any(|seg| !safe_segment(seg))
                || f.size == 0
            {
                return Err(ServiceError::Fault("model.manifest.path"));
            }
            if !is_sha256_hex(&f.sha256) {
                return Err(ServiceError::Fault("model.manifest.digest"));
            }
            if !paths.insert(p.as_str()) {
                return Err(ServiceError::Fault("model.manifest.duplicate_path"));
            }
        }
        Ok(())
    }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 下载前的安全校验：只接受 HTTPS 源；清单已通过自洽校验；请求只带资源 ID 与版本，
/// 不含照片、路径或 EXIF。返回解析后的 HTTPS URL 供下载器使用。
///
/// # Errors
/// 非 HTTPS、未知主机形态、清单非法或协议字段缺失时返回稳定错误码。
pub fn validate_download_source(
    manifest: &ResourceManifest,
    https_base: &str,
) -> Result<String, ServiceError> {
    manifest.validate()?;
    // 只允许 https，且必须是绝对 URL；禁止 file://、data:、相对路径等。
    let lower = https_base.to_ascii_lowercase();
    if !lower.starts_with("https://") || https_base.contains(char::is_whitespace) {
        return Err(ServiceError::Fault("model.download.scheme"));
    }
    let rest = &https_base["https://".len()..];
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || host.starts_with('@') || host.contains('@') {
        return Err(ServiceError::Fault("model.download.host"));
    }
    // 资源 ID 与版本只允许安全字符，拼进 URL 不引入路径穿越或查询注入。
    if !safe_segment(&manifest.resource_id) || !safe_segment(&manifest.version) {
        return Err(ServiceError::Fault("model.download.segment"));
    }
    Ok(format!(
        "{}/{}/{}",
        https_base.trim_end_matches('/'),
        manifest.resource_id,
        manifest.version
    ))
}

pub(crate) fn safe_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        && s != "."
        && !s.contains("..")
}

/// 逐文件核验已下载的字节：长度与摘要必须与清单一致。返回实际总字节数。
///
/// `files` 的键是清单里的相对路径；缺失、多余、长度不符或摘要不符都拒绝整批，
/// 不允许"部分安装"。
///
/// # Errors
/// 任一文件不符返回稳定错误码，不透露路径内容。
pub fn verify_downloaded_files(
    manifest: &ResourceManifest,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<u64, ServiceError> {
    manifest.validate()?;
    if files.len() != manifest.files.len() {
        return Err(ServiceError::Fault("model.install.file_count"));
    }
    let mut total = 0u64;
    for spec in &manifest.files {
        let bytes = files
            .get(&spec.relative_path)
            .ok_or(ServiceError::Fault("model.install.missing_file"))?;
        if bytes.len() as u64 != spec.size {
            return Err(ServiceError::Fault("model.install.size"));
        }
        if !digest_matches(bytes, &spec.sha256) {
            return Err(ServiceError::Fault("model.install.digest"));
        }
        total = total.saturating_add(spec.size);
    }
    Ok(total)
}

fn digest_matches(bytes: &[u8], expected_hex: &str) -> bool {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in &digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out.eq_ignore_ascii_case(expected_hex)
}

/// 审核过的可下载资源清单目录。界面只按资源 ID 与版本取，不接受下载地址或安装路径。
/// 首个条目来自已核实 MIT 授权的 `twistlabs/fotometis-sky` 固定修订。
#[must_use]
pub fn catalog_manifest(resource_id: &str) -> Option<(ResourceManifest, &'static str)> {
    match resource_id {
        "sky-seg-small" => Some((
            ResourceManifest {
                resource_id: "sky-seg-small".into(),
                version: "2026-12-18".into(),
                directory_id: "app-catalog".into(),
                license: "MIT".into(),
                attribution: "U2-Net sky seg (MIT) + Core ML conversion (MIT)".into(),
                compatibility: "macOS 13+".into(),
                files: vec![
                    ManifestFile {
                        relative_path: "SkySegSmall.mlpackage/Manifest.json".into(),
                        size: 617,
                        sha256: "2ef47fc3ea776f1f11b8870284fe15974e6d8be96515d071851df0d407791677"
                            .into(),
                    },
                    ManifestFile {
                        relative_path: "SkySegSmall.mlpackage/Data/com.apple.CoreML/model.mlmodel"
                            .into(),
                        size: 256_359,
                        sha256: "f12a39fe104d0a5d2285820d322d9697de5a5011ee355132cbc01822e9d1a06f"
                            .into(),
                    },
                    ManifestFile {
                        relative_path:
                            "SkySegSmall.mlpackage/Data/com.apple.CoreML/weights/weight.bin".into(),
                        size: 2_268_608,
                        sha256: "5df3feebcc15a77480fabb9896b96036e5acc38dc043af414f09dc5b1d296efb"
                            .into(),
                    },
                ],
            },
            "https://huggingface.co/twistlabs/fotometis-sky/resolve/97dfe50bf3fe4dc02badea287512afaf4ce857c2",
        )),
        _ => None,
    }
}

/// 内置/系统能力目录。随程序提供或由系统管理，不单独安装/移除同版。
#[must_use]
pub fn builtin_catalog(vision_available: bool, bundled_sky: bool) -> Vec<Capability> {
    vec![
        Capability {
            id: "culling.similarity",
            purpose: "选片 · 相似与连拍提示",
            source: CapabilitySource::Builtin,
            readiness: Readiness::Ready,
            version: Some(RULES_VERSION.to_string()),
            bytes_on_disk: Some(0),
            reason: None,
        },
        Capability {
            id: "culling.clarity",
            purpose: "选片 · 清晰度检查",
            source: CapabilitySource::Builtin,
            readiness: Readiness::Ready,
            version: Some(RULES_VERSION.to_string()),
            bytes_on_disk: Some(0),
            reason: None,
        },
        Capability {
            id: "culling.overexposure",
            purpose: "选片 · 过曝提醒",
            source: CapabilitySource::Builtin,
            readiness: Readiness::Ready,
            version: Some(RULES_VERSION.to_string()),
            bytes_on_disk: Some(0),
            reason: None,
        },
        Capability {
            id: "culling.eye",
            purpose: "选片 · 闭眼提示（系统 Vision）",
            source: CapabilitySource::System,
            readiness: if vision_available {
                Readiness::Ready
            } else {
                Readiness::Incompatible
            },
            version: None,
            bytes_on_disk: None,
            reason: if vision_available {
                None
            } else {
                Some("model.vision.unsupported")
            },
        },
        Capability {
            id: "mask.sky",
            purpose: "选择天空",
            source: CapabilitySource::Bundled,
            readiness: if bundled_sky {
                Readiness::Ready
            } else {
                Readiness::Missing
            },
            version: Some(INPUT_VERSION.to_string()),
            bytes_on_disk: None,
            reason: if bundled_sky {
                None
            } else {
                Some("model.sky.bundled_missing")
            },
        },
    ]
}

/// 过滤能力目录：按用途文本与就绪状态筛选，供模型页查找。
#[must_use]
pub fn filter_capabilities(
    items: &[Capability],
    query: &str,
    only: Option<Readiness>,
) -> Vec<Capability> {
    let q = query.trim().to_ascii_lowercase();
    items
        .iter()
        .filter(|c| only.is_none_or(|r| c.readiness == r))
        .filter(|c| {
            q.is_empty() || c.purpose.to_ascii_lowercase().contains(&q) || c.id.contains(&q)
        })
        .cloned()
        .collect()
}

/// 移除下载副本的决策：只在确认且有可用回退版本时才允许，取消确认不改任何内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveDecision {
    pub allowed: bool,
    pub fallback: Option<String>,
    pub reason: Option<&'static str>,
}

/// 判定能否移除某下载副本。仍被任务占用（in_use）时拒绝；有随包回退则给出回退版本。
#[must_use]
pub fn remove_decision(in_use: bool, bundled_version: Option<&str>) -> RemoveDecision {
    if in_use {
        return RemoveDecision {
            allowed: false,
            fallback: bundled_version.map(str::to_string),
            reason: Some("model.remove.in_use"),
        };
    }
    RemoveDecision {
        allowed: true,
        fallback: bundled_version.map(str::to_string),
        reason: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> ResourceManifest {
        use sha2::Digest as _;
        let bytes = b"weight-bytes";
        let mut h = sha2::Sha256::new();
        sha2::Digest::update(&mut h, bytes);
        let digest = h.finalize();
        let hex: String = digest.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        });
        ResourceManifest {
            resource_id: "sky-seg-small".into(),
            version: "2026-12-18".into(),
            directory_id: "app-catalog".into(),
            license: "MIT".into(),
            attribution: "upstream + derived".into(),
            compatibility: "macOS 13+".into(),
            files: vec![ManifestFile {
                relative_path: "SkySegSmall.mlmodelc/weight.bin".into(),
                size: bytes.len() as u64,
                sha256: hex,
            }],
        }
    }

    #[test]
    fn manifest_validate_rejects_unsafe_paths_and_bad_digests() {
        assert!(manifest().validate().is_ok());
        let mut m = manifest();
        m.files[0].relative_path = "../escape".into();
        assert_eq!(
            m.validate(),
            Err(ServiceError::Fault("model.manifest.path"))
        );
        let mut m2 = manifest();
        m2.files[0].sha256 = "deadbeef".into();
        assert_eq!(
            m2.validate(),
            Err(ServiceError::Fault("model.manifest.digest"))
        );
        let mut m3 = manifest();
        m3.files.clear();
        assert_eq!(
            m3.validate(),
            Err(ServiceError::Fault("model.manifest.files_empty"))
        );
    }

    #[test]
    fn download_source_is_https_only_and_injects_no_paths() {
        let m = manifest();
        let url = validate_download_source(&m, "https://catalog.example.com/models/").unwrap();
        assert!(url.contains("sky-seg-small/2026-12-18"));
        assert!(validate_download_source(&m, "http://catalog.example.com").is_err());
        assert!(validate_download_source(&m, "file:///etc/passwd").is_err());
        let mut evil = manifest();
        evil.resource_id = "../etc".into();
        assert!(validate_download_source(&evil, "https://catalog.example.com").is_err());
    }

    #[test]
    fn downloaded_files_must_match_length_and_digest_exactly() {
        let m = manifest();
        let good = BTreeMap::from([(m.files[0].relative_path.clone(), b"weight-bytes".to_vec())]);
        assert_eq!(verify_downloaded_files(&m, &good).unwrap(), 12);
        let bad = BTreeMap::from([(m.files[0].relative_path.clone(), b"tampered!!".to_vec())]);
        assert!(verify_downloaded_files(&m, &bad).is_err());
        let missing = BTreeMap::new();
        assert!(verify_downloaded_files(&m, &missing).is_err());
    }

    #[test]
    fn catalog_and_filters_report_system_and_bundled_status() {
        let items = builtin_catalog(true, false);
        assert_eq!(items.len(), 5);
        let sky = items.iter().find(|c| c.id == "mask.sky").unwrap();
        assert_eq!(sky.readiness, Readiness::Missing);
        let eye = items.iter().find(|c| c.id == "culling.eye").unwrap();
        assert_eq!(eye.readiness, Readiness::Ready);
        assert_eq!(eye.bytes_on_disk, None, "系统项不披露体积");

        let missing = filter_capabilities(&items, "天空", None);
        assert_eq!(missing.len(), 1);
        let ready = filter_capabilities(&items, "", Some(Readiness::Ready));
        assert_eq!(ready.len(), 4);
    }

    #[test]
    fn remove_decision_respects_in_use_and_fallback() {
        let busy = remove_decision(true, Some("bundled-v1"));
        assert!(!busy.allowed);
        assert_eq!(busy.reason, Some("model.remove.in_use"));
        let ok = remove_decision(false, Some("bundled-v1"));
        assert!(ok.allowed);
        assert_eq!(ok.fallback.as_deref(), Some("bundled-v1"));
    }
}
