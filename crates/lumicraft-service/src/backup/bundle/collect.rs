//! V3-26/1.2 · 库外素材与原片的归集、核验与复制。
//!
//! 输入是 1.1 的类型化清单与一份已提交快照，输出是"待写入目录包的载荷清单"：每条依赖
//! 解析为源文件、按字节身份核验、分配到包内无冲突落点。这里只做**只读核验与落点规划**，
//! 真正的文件复制在 2.1 的目录包发布中统一执行；本节提供可单测的解析与规划内核。
//!
//! 三条口径：
//! 1. 原片可选：默认只保留引用，勾选后才复制；RAW/JPEG 按各自绑定分列，不合并。
//! 2. 同名与重复内容：包内落点由类别 + 字节摘要前缀决定，同字节只复制一次但保留每条绑定。
//! 3. 库外受管素材：LUT 与合成素材按已知数据根布局解析，缺失或摘要不符记为缺件，不影响其他项。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::BundleError;
use super::manifest::{Dependency, DependencyKind, DependencyManifest};

/// 载荷项的处置状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadStatus {
    /// 文件存在且逻辑身份与载荷字节均已核验，可以复制。
    /// `payload_digest` 是包内载荷文件的真实字节摘要，与逻辑 `identity` 分开记录。
    Verified {
        source: PathBuf,
        bytes: u64,
        payload_digest: String,
    },
    /// 声明为外部引用（原片默认不携带），不复制。
    ExternalReference,
    /// 源文件缺失或不可读。
    Missing,
    /// 源文件存在但摘要不符（内容已变）。
    Changed,
}

/// 一条待写入载荷：依赖 + 包内落点 + 状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadItem {
    pub kind: DependencyKind,
    pub identity: String,
    /// 包内相对落点（普通文件，已避开同名/大小写冲突）。
    pub package_path: String,
    pub status: PayloadStatus,
}

/// 归集结果：逐项载荷 + 按摘要去重的复制计划。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionPlan {
    pub items: Vec<PayloadItem>,
    /// 每个不同 (源路径, 摘要) 只复制一次；值为包内落点。
    pub copies: Vec<(PathBuf, String)>,
}

/// 归集选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollectOptions {
    /// 是否携带已关联原片。默认 false（只保留引用）。
    pub include_originals: bool,
}

/// 受管素材在数据根下的相对布局解析器。
///
/// 只认两类已落地对象：`local-luts/<asset_id>/vN.lut`、`composition-assets/<name>.png`。
/// 其他类别（字体、模型、生成对象）没有可复制的库外文件，单独返回 `None`。
fn managed_asset_path(data_root: &Path, dep: &Dependency) -> Option<PathBuf> {
    match dep.kind {
        DependencyKind::Lut => {
            let rel = dep.location_hint.as_ref()?;
            let rel = std::ffi::OsStr::from_bytes(rel);
            let rel = Path::new(rel);
            // 只接受包内相对布局，拒绝绝对路径与越界。
            if rel.is_absolute() || rel.components().any(|c| c.as_os_str() == "..") {
                return None;
            }
            // 本机 LUT 对象存放在工作区（`<应用数据>/workspace/local-luts/...`）；
            // 兼容直接以工作区为根的调用（测试与旧布局）。
            let primary = data_root.join(rel);
            if primary.exists() {
                return Some(primary);
            }
            let under_workspace = data_root.join("workspace").join(rel);
            if under_workspace.exists() {
                return Some(under_workspace);
            }
            Some(primary)
        }
        DependencyKind::CompositionAsset => {
            // 合成素材以 content_id 前缀命名，位置提示可能为空；按已知目录解析。
            let name = format!("{}.png", dep.identity.chars().take(24).collect::<String>());
            Some(data_root.join("composition-assets").join(name))
        }
        DependencyKind::VersionSnapshot => {
            let object = dep.location_hint.as_ref()?;
            let object = std::ffi::OsStr::from_bytes(object).to_string_lossy();
            if object.is_empty() || object.contains('/') || object.contains("..") {
                return None;
            }
            Some(
                data_root
                    .join("version-snapshots")
                    .join(format!("{object}.bin")),
            )
        }
        _ => None,
    }
}

use std::os::unix::ffi::OsStrExt;

/// 生成包内落点：类别目录 + 摘要前缀 + 短序号，避开同名、大小写与内容重复冲突。
///
/// 同一字节摘要只产生一个落点（调用方用 `copies` 去重）；不同摘要即使同名也分目录。
fn package_path(kind: DependencyKind, identity: &str, ordinal: usize) -> String {
    let prefix: String = identity
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(24)
        .collect();
    let prefix = if prefix.is_empty() {
        "empty".to_string()
    } else {
        prefix.to_ascii_lowercase()
    };
    format!("payload/{}-{}-{ordinal:04}", kind.as_str(), prefix)
}

/// 解析并规划归集载荷。
///
/// `data_root` 是应用数据根（受管素材所在），`manifest` 来自 1.1。逐项核验源文件字节；
/// 缺件与内容变更单独标注，不阻断其他项。规划可在后台执行，调用方在复制开始前已释放门位。
/// 空间估算、打包与界面展示共用这一份去重后的复制计划；每条作品引用仍各自保留在 `items`。
///
/// # Errors
///
/// 清单格式不受支持时返回错误（当前版本不接受未知 schema）。
pub fn plan(
    manifest: &DependencyManifest,
    data_root: &Path,
    options: CollectOptions,
) -> Result<CollectionPlan, BundleError> {
    if manifest.schema != super::manifest::MANIFEST_SCHEMA {
        return Err(BundleError::Scan("manifest_schema"));
    }
    let mut items = Vec::with_capacity(manifest.dependencies.len());
    let mut copies: Vec<(PathBuf, String)> = Vec::new();
    let mut seen: BTreeMap<(DependencyKind, String), String> = BTreeMap::new();
    let mut ordinal = 0usize;

    for dep in &manifest.dependencies {
        let status = resolve_status(dep, data_root, options);
        let path = if let PayloadStatus::Verified {
            ref source,
            ref payload_digest,
            ..
        } = status
        {
            let key = (dep.kind, payload_digest.clone());
            if let Some(existing) = seen.get(&key) {
                existing.clone()
            } else {
                let path = package_path(dep.kind, payload_digest, ordinal);
                ordinal += 1;
                seen.insert(key, path.clone());
                copies.push((source.clone(), path.clone()));
                path
            }
        } else {
            let path = package_path(dep.kind, &dep.identity, ordinal);
            ordinal += 1;
            path
        };
        items.push(PayloadItem {
            kind: dep.kind,
            identity: dep.identity.clone(),
            package_path: path,
            status,
        });
    }

    Ok(CollectionPlan { items, copies })
}

fn resolve_status(dep: &Dependency, data_root: &Path, options: CollectOptions) -> PayloadStatus {
    if dep.kind == DependencyKind::Original {
        if !options.include_originals {
            return PayloadStatus::ExternalReference;
        }
        // 携带原片：按记录的位置提示定位文件，并按内容身份核对实际字节。
        let Some(hint) = dep.location_hint.as_ref() else {
            return PayloadStatus::Missing;
        };
        let hinted = PathBuf::from(std::ffi::OsStr::from_bytes(hint));
        let source = if hinted.is_absolute() {
            hinted
        } else {
            data_root.join(hinted)
        };
        let Ok(bytes) = std::fs::metadata(&source).map(|m| m.len()) else {
            return PayloadStatus::Missing;
        };
        if bytes == 0 {
            return PayloadStatus::Missing;
        }
        return match super::super::file_sha256(&source) {
            Ok(digest) if digest.eq_ignore_ascii_case(&dep.identity) => PayloadStatus::Verified {
                source,
                bytes,
                payload_digest: digest,
            },
            Ok(_) => PayloadStatus::Changed,
            Err(_) => PayloadStatus::Missing,
        };
    }
    if dep.kind == DependencyKind::Font
        || dep.kind == DependencyKind::Model
        || dep.kind == DependencyKind::GenerativeObject
    {
        // 字体与模型是本机环境依赖，生成对象本体在档库内随快照走；都没有可复制的库外文件。
        return PayloadStatus::ExternalReference;
    }
    let Some(source) = managed_asset_path(data_root, dep) else {
        return PayloadStatus::Missing;
    };
    let Ok(bytes) = std::fs::metadata(&source).map(|m| m.len()) else {
        return PayloadStatus::Missing;
    };
    if bytes == 0 {
        return PayloadStatus::Missing;
    }
    let Ok(payload_digest) = super::super::file_sha256(&source) else {
        return PayloadStatus::Missing;
    };
    match dep.kind {
        // LUT 的 identity 就是规范文件字节摘要。
        DependencyKind::Lut => {
            if !payload_digest.eq_ignore_ascii_case(&dep.identity) {
                return PayloadStatus::Changed;
            }
        }
        // 合成素材的 identity 是解码样点 content_id；同时核验逻辑身份与包内载荷字节摘要。
        DependencyKind::CompositionAsset => {
            let Ok(raw) = std::fs::read(&source) else {
                return PayloadStatus::Missing;
            };
            let legacy = crate::composition_asset::decode_content_id(&raw);
            let complete = crate::composition_asset::decode_managed_content_id(&raw);
            let matches = legacy
                .iter()
                .chain(complete.iter())
                .any(|id| id.eq_ignore_ascii_case(&dep.identity));
            if !matches {
                return PayloadStatus::Changed;
            }
        }
        DependencyKind::VersionSnapshot => {
            // 快照以内容寻址；用正式回读核对头部、尺寸、有限值与像素内容摘要。
            let Ok(raw) = std::fs::read(&source) else {
                return PayloadStatus::Missing;
            };
            if raw.len() < 31 || &raw[..11] != b"LC-V322SNAP" {
                return PayloadStatus::Changed;
            }
            let width = u32::from_le_bytes(raw[15..19].try_into().unwrap_or([0; 4]));
            let height = u32::from_le_bytes(raw[19..23].try_into().unwrap_or([0; 4]));
            let object_id = dep
                .location_hint
                .as_deref()
                .map(|v| std::ffi::OsStr::from_bytes(v).to_string_lossy().to_string())
                .unwrap_or_default();
            let reference = lumicraft_core::SnapshotRef {
                object_id,
                content_id: dep.identity.clone(),
                revision: 1,
                width,
                height,
                source: None,
            };
            if crate::version_snapshot::load_version_snapshot(data_root, &reference).is_err() {
                return PayloadStatus::Changed;
            }
        }
        _ => {}
    }
    PayloadStatus::Verified {
        source,
        bytes,
        payload_digest,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-collect-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dep(kind: DependencyKind, identity: &str, location: Option<&[u8]>) -> Dependency {
        Dependency {
            kind,
            identity: identity.to_string(),
            location_hint: location.map(<[u8]>::to_vec),
            referenced_by: vec![],
        }
    }

    #[test]
    fn originals_default_to_external_reference() {
        let root = temp("orig");
        let manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![dep(DependencyKind::Original, "sha", Some(b"/photo.jpg"))],
        };
        let plan = plan(
            &manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert_eq!(plan.items[0].status, PayloadStatus::ExternalReference);
        assert_eq!(plan.copies.len(), 0);
    }

    #[test]
    fn verified_lut_is_planned_once_for_duplicate_content() {
        let root = temp("lut");
        let dir = root.join("local-luts/l1");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("v1.lut");
        std::fs::write(&file, b"canonical-lut-bytes").unwrap();
        let digest = super::super::super::file_sha256(&file).unwrap();
        let location = b"local-luts/l1/v1.lut";

        let manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![
                dep(DependencyKind::Lut, &digest, Some(location)),
                dep(DependencyKind::Lut, &digest, Some(location)),
            ],
        };
        let plan = plan(
            &manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert_eq!(plan.copies.len(), 1, "同字节只复制一次");
        assert!(
            plan.items
                .iter()
                .all(|i| matches!(i.status, PayloadStatus::Verified { .. }))
        );
    }

    #[test]
    fn missing_and_changed_assets_are_reported_without_blocking() {
        let root = temp("missing");
        let dir = root.join("composition-assets");
        std::fs::create_dir_all(&dir).unwrap();
        // V4-03：合成素材按解码样点 identity 定位，并按真实文件字节摘要记包内载荷。
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([10, 20, 30, 255]),
        ))
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
        let image_bytes = buf.into_inner();
        let good_identity = crate::composition_asset::decode_content_id(&image_bytes).unwrap();
        let good = dir.join(format!(
            "{}.png",
            &good_identity[..good_identity.len().min(24)]
        ));
        std::fs::write(&good, &image_bytes).unwrap();
        let payload_digest = super::super::super::file_sha256(&good).unwrap();
        assert_ne!(payload_digest, good_identity, "逻辑身份与文件摘要必须分开");

        let manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![
                dep(DependencyKind::CompositionAsset, &good_identity, None),
                dep(DependencyKind::CompositionAsset, &good_identity, None),
                dep(
                    DependencyKind::Lut,
                    "absent",
                    Some(b"local-luts/none/v1.lut"),
                ),
            ],
        };
        let plan = plan(
            &manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert_eq!(
            plan.items[0].status,
            PayloadStatus::Verified {
                source: good.clone(),
                bytes: u64::try_from(image_bytes.len()).unwrap(),
                payload_digest: payload_digest.clone(),
            }
        );
        assert_eq!(
            plan.items[1].package_path, plan.items[0].package_path,
            "重复引用共享同一落点"
        );
        assert_eq!(plan.copies.len(), 1, "去重复制计划只复制一份载荷");
        assert_eq!(plan.items[2].status, PayloadStatus::Missing);
    }

    #[test]
    fn changed_lut_is_reported_when_digest_differs() {
        let root = temp("changed");
        let dir = root.join("local-luts/l1");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("v1.lut");
        std::fs::write(&file, b"actual-bytes").unwrap();
        let manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![dep(
                DependencyKind::Lut,
                "expected-digest",
                Some(b"local-luts/l1/v1.lut"),
            )],
        };
        let plan = plan(
            &manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert_eq!(plan.items[0].status, PayloadStatus::Changed);
    }

    #[test]
    fn rejects_absolute_and_traversal_locations() {
        let root = temp("path");
        for loc in [b"/etc/passwd".as_slice(), b"../outside".as_slice()] {
            let d = dep(DependencyKind::Lut, "x", Some(loc));
            assert_eq!(managed_asset_path(&root, &d), None);
        }
    }

    #[test]
    fn version_snapshot_is_verified_and_changes_fail_closed() {
        let root = temp("snapshot");
        let samples = [0.3f32, 0.2, 0.1, 1.0];
        let reference =
            crate::version_snapshot::store_version_snapshot(&root, 1, 1, 4, &samples).unwrap();
        let d = dep(
            DependencyKind::VersionSnapshot,
            &reference.content_id,
            Some(reference.object_id.as_bytes()),
        );
        let manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![d.clone()],
        };
        let collection = plan(
            &manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert!(matches!(
            collection.items[0].status,
            PayloadStatus::Verified { .. }
        ));
        assert_eq!(collection.copies.len(), 1);

        let wrong = dep(
            DependencyKind::VersionSnapshot,
            "forged",
            Some(reference.object_id.as_bytes()),
        );
        let bad_manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![wrong],
        };
        let bad = plan(
            &bad_manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert_eq!(bad.items[0].status, PayloadStatus::Changed);

        let missing = dep(
            DependencyKind::VersionSnapshot,
            &reference.content_id,
            Some(b"missing-object"),
        );
        let missing_manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![missing],
        };
        let no = plan(
            &missing_manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert_eq!(no.items[0].status, PayloadStatus::Missing);
    }

    #[test]
    fn legacy_v1_snapshot_and_corrupt_object_are_classified() {
        let root = temp("legacy");
        let dir = root.join("version-snapshots");
        std::fs::create_dir_all(&dir).unwrap();
        let samples = [0.4f32, 0.2, 0.1, 1.0];
        let content_id =
            lumicraft_core::digest_bytes(&crate::compositing::canonical_rgba_bytes(&samples));
        let object_id: String = content_id.chars().take(32).collect();
        // 旧 v1 对象头：魔数 + 版本 1 + 宽 + 高 + 修订，随后紧凑 f32 RGBA。
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"LC-V322SNAP");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&7u64.to_le_bytes());
        for value in samples {
            bytes.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        std::fs::write(dir.join(format!("{object_id}.bin")), &bytes).unwrap();
        // 头部损坏/非快照字节：归类为不可核验，不冒充可恢复。
        std::fs::write(dir.join("broken-object.bin"), b"not-a-snapshot").unwrap();

        let manifest = DependencyManifest {
            schema: super::super::manifest::MANIFEST_SCHEMA,
            dependencies: vec![
                dep(
                    DependencyKind::VersionSnapshot,
                    &content_id,
                    Some(object_id.as_bytes()),
                ),
                dep(
                    DependencyKind::VersionSnapshot,
                    &content_id,
                    Some(b"broken-object"),
                ),
            ],
        };
        let plan = plan(
            &manifest,
            &root,
            CollectOptions {
                include_originals: false,
            },
        )
        .unwrap();
        assert!(
            matches!(plan.items[0].status, PayloadStatus::Verified { .. }),
            "旧 v1 快照应按兼容身份核验: {:?}",
            plan.items[0].status
        );
        assert_eq!(plan.items[1].status, PayloadStatus::Changed);
    }
}
