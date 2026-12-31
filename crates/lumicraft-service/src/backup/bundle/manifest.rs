//! V3-26 · 完整备份目录包的类型化依赖清单。
//!
//! 从一份**已提交档库的只读快照**扫描出"恢复到另一台机还需要的全部外部依赖"，按类别
//! 归集：原片（含 RAW/JPEG 配对）、库外受管素材（LUT／合成素材／字形／水印）、字体与模型
//! 引用、生成对象及冻结队列。这里只做**声明与归集**，不复制文件、不解析文档正文几何：
//! 每条依赖保留字节身份与定位提示，真正的文件核验／复制在 1.2／2.1 完成。
//!
//! 扫描范围刻意覆盖当前版本之外的可达记录：非当前方案、历史步骤、保存点、选片配对／
//! 组图、排版及模板各修订、可续跑冻结行。仅被旧保存点或待续行引用的素材同样计入，
//! 避免"当前画面不再用就被漏掉"。清单只记录档库内声明的依赖，不读取任何原片字节。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use lumicraft_core::{
    CompositionAssetRef, EditDocument, LayerKind, LayerNode, LayoutDocument, LayoutNode,
    LayoutNodeKind, PhotoSource,
};
use rusqlite::{Connection, OpenFlags};

use super::BundleError;
use crate::archive::{ExportQueueRecord, SyncUndoRecord, UndoAction};
use crate::layout_ticket::LayoutTicket;

/// 清单格式版本。语义变化（字段增删、类别增减）时递增，恢复按版本分派。
pub const MANIFEST_SCHEMA: u32 = 1;

/// 依赖类别。字节身份与成像身份分别保留：同一字节被两条原片绑定引用时也分列。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    /// 原片（选片／组图／普通文件标记）。
    Original,
    /// 库外受管素材：本地 LUT 规范对象。
    Lut,
    /// 库外受管素材：合成图层素材。
    CompositionAsset,
    /// 字形栅格（排版文字已保存的字形）。
    Glyph,
    /// 字体标识（本机引用，仅列标识与所需样式）。
    Font,
    /// 模型标识（本机引用，仅列标识与已知版本）。
    Model,
    /// 已采用的生成对象（本体在档库内，随快照走；此处列身份用于离线核验）。
    GenerativeObject,
    /// 固定版本快照对象（`version-snapshots/<object_id>.bin`）。
    VersionSnapshot,
}

impl DependencyKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Lut => "lut",
            Self::CompositionAsset => "composition_asset",
            Self::Glyph => "glyph",
            Self::Font => "font",
            Self::Model => "model",
            Self::GenerativeObject => "generative_object",
            Self::VersionSnapshot => "version_snapshot",
        }
    }
}

/// 一条依赖的身份与来源。
///
/// `identity` 是**字节身份**（内容摘要 / `content_id`）或外部标识（字体名、模型 ID）；
/// `location_hint` 是旧绝对路径的字节形式，仅用于恢复时向用户提示定位，不参与身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub kind: DependencyKind,
    pub identity: String,
    pub location_hint: Option<Vec<u8>>,
    /// 引用它的记录（表 + 行标识），用于缺件时指出受影响的作品。
    pub referenced_by: Vec<Reference>,
}

/// 一条引用来源。`table` 是档库表名，`row` 是稳定行标识，`role` 说明用途。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    pub table: &'static str,
    pub row: String,
    pub role: &'static str,
}

/// 归集结果。稳定排序：`kind` → `identity` → `location_hint`，便于摘要与逐行比对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyManifest {
    pub schema: u32,
    pub dependencies: Vec<Dependency>,
}

/// 一次已提交快照的归集结果：清单 + 快照身份，供后续复制／核验绑定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleInventory {
    /// 一致快照的绝对路径（位于私有暂存目录）。
    pub snapshot: std::path::PathBuf,
    /// 快照的 SHA-256（小写十六进制）。
    pub snapshot_digest: String,
    /// 快照文件字节数。
    pub snapshot_bytes: u64,
    /// 快照的 `user_version`。
    pub db_version: u32,
    pub manifest: DependencyManifest,
}

/// V4-03：清单预览只交付摘要，不向界面暴露私有暂存路径。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleInventorySummary {
    pub snapshot_digest: String,
    pub snapshot_bytes: u64,
    pub db_version: u32,
    pub dependency_count: usize,
    pub by_kind: BTreeMap<String, usize>,
    pub schema: u32,
}

impl From<&BundleInventory> for BundleInventorySummary {
    fn from(value: &BundleInventory) -> Self {
        let mut by_kind = BTreeMap::new();
        for dep in &value.manifest.dependencies {
            *by_kind
                .entry(dep.kind.as_str().to_string())
                .or_insert(0usize) += 1;
        }
        Self {
            snapshot_digest: value.snapshot_digest.clone(),
            snapshot_bytes: value.snapshot_bytes,
            db_version: value.db_version,
            dependency_count: value.manifest.dependencies.len(),
            by_kind,
            schema: value.manifest.schema,
        }
    }
}

impl DependencyManifest {
    /// 按类别计数，供界面展示"将带走哪些依赖"。
    #[must_use]
    pub fn count_by_kind(&self) -> BTreeMap<DependencyKind, usize> {
        let mut out = BTreeMap::new();
        for dep in &self.dependencies {
            *out.entry(dep.kind).or_insert(0) += 1;
        }
        out
    }

    /// 稳定序列化：字段顺序由结构体固定，依赖列表已排序，摘要可复现。
    ///
    /// # Errors
    ///
    /// 序列化失败（当前定义下不会发生）。
    pub fn to_json(&self) -> Result<String, BundleError> {
        let lines: Vec<String> = self
            .dependencies
            .iter()
            .map(|d| {
                let hint = d.location_hint.as_ref().map_or_else(
                    || "null".to_string(),
                    |bytes| {
                        let mut s = String::from("[");
                        for (i, b) in bytes.iter().enumerate() {
                            if i > 0 {
                                s.push(',');
                            }
                            let _ = write!(s, "{b}");
                        }
                        s.push(']');
                        s
                    },
                );
                let refs: Vec<String> = d
                    .referenced_by
                    .iter()
                    .map(|r| {
                        format!(
                            "{{\"table\":\"{}\",\"row\":\"{}\",\"role\":\"{}\"}}",
                            escape_json(r.table),
                            escape_json(&r.row),
                            escape_json(r.role)
                        )
                    })
                    .collect();
                format!(
                    "{{\"kind\":\"{}\",\"identity\":\"{}\",\"locationHint\":{},\"referencedBy\":[{}]}}",
                    d.kind.as_str(),
                    escape_json(&d.identity),
                    hint,
                    refs.join(",")
                )
            })
            .collect();
        Ok(format!(
            "{{\"schema\":{},\"dependencies\":[{}]}}",
            self.schema,
            lines.join(",")
        ))
    }
}

fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// 归集器内部的可变状态：按 (类别, 身份) 聚合，位置提示不同也分列（保留各自绑定）。
/// 归集键：类别 + 字节身份 + 位置提示。位置提示参与键，保留各绑定的独立身份。
type CollectorKey = (DependencyKind, String, Option<Vec<u8>>);

#[derive(Default)]
struct Collector {
    entries: BTreeMap<CollectorKey, Vec<Reference>>,
}

impl Collector {
    fn add(
        &mut self,
        kind: DependencyKind,
        identity: String,
        location: Option<Vec<u8>>,
        reference: Reference,
    ) {
        if identity.is_empty() {
            return;
        }
        // 本地 LUT 以内容寻址：文档只有内容摘要时并入 `local_lut` 已登记的位置条目，
        // 不因缺位置提示把同一对象重复记成缺件。
        // 原片同样按内容寻址：排版确认文档只带内容身份，不改写 photo_source 已登记的位置；
        // 缺位置提示的引用并入同内容的已定位条目，不重复记成缺件。
        let location = match (kind, &location) {
            (DependencyKind::Lut | DependencyKind::Original, None) => self
                .entries
                .keys()
                .find(|(entry_kind, id, loc)| {
                    *entry_kind == kind && *id == identity && loc.is_some()
                })
                .and_then(|(_, _, loc)| loc.clone())
                .or(location),
            _ => location,
        };
        let refs = self.entries.entry((kind, identity, location)).or_default();
        if !refs.contains(&reference) {
            refs.push(reference);
        }
    }

    fn finish(self) -> DependencyManifest {
        let dependencies = self
            .entries
            .into_iter()
            .map(|((kind, identity, location_hint), mut referenced_by)| {
                referenced_by.sort();
                referenced_by.dedup();
                Dependency {
                    kind,
                    identity,
                    location_hint,
                    referenced_by,
                }
            })
            .collect();
        DependencyManifest {
            schema: MANIFEST_SCHEMA,
            dependencies,
        }
    }
}

/// 从只读档库快照扫描依赖清单。
///
/// `snapshot` 必须是通过 `consistent_snapshot_into` 取得的一致快照；只读打开，不执行其中
/// 任何 DDL，也不读取原片字节。空摘要／空标识的引用跳过（迁移前的合法过渡值）。
///
/// # Errors
///
/// 快照不可读或表结构缺失时返回 [`BundleError`]。
pub fn collect(snapshot: &Path) -> Result<DependencyManifest, BundleError> {
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BundleError::Scan("open"))?;
    let mut collector = Collector::default();

    // 先收受管 LUT 登记（内容身份 + 位置），文档引用随后并入同一条目。
    collect_sources(&conn, &mut collector)?;
    collect_luts(&conn, &mut collector)?;
    collect_edits(&conn, &mut collector)?;
    collect_history(&conn, &mut collector)?;
    collect_sync_undo(&conn, &mut collector)?;
    collect_pairing(&conn, &mut collector)?;
    collect_curation(&conn, &mut collector)?;
    collect_layout(&conn, &mut collector)?;
    collect_generative(&conn, &mut collector)?;
    collect_frozen_queues(&conn, &mut collector)?;

    Ok(collector.finish())
}

/// 旧快照或旧档可能没有后加的表：缺表按该类记录不存在处理，不阻断整份归集。
fn has_table(conn: &Connection, name: &str) -> Result<bool, BundleError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )
    .map_err(|_| BundleError::Scan("table_probe"))
}

/// `photo_source`：每张原片的字节身份与路径提示。
fn collect_sources(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT source_id, source_path, source_sha256 FROM photo_source")
        .map_err(|_| BundleError::Scan("source_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("source_rows"))?;
    for (id, path, sha) in found {
        c.add(
            DependencyKind::Original,
            sha.unwrap_or_default(),
            path,
            Reference {
                table: "photo_source",
                row: id.to_string(),
                role: "current",
            },
        );
    }
    Ok(())
}

/// `photo_edit`：当前与各非当前方案的原片绑定与确认文档引用。同一摘要不同路径分列，保留各自身份。
fn collect_edits(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT photo_id, source_path, source_sha256, document FROM photo_edit")
        .map_err(|_| BundleError::Scan("edit_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("edit_rows"))?;
    for (id, path, sha, document) in found {
        let reference = Reference {
            table: "photo_edit",
            row: id.to_string(),
            role: "variant",
        };
        c.add(
            DependencyKind::Original,
            sha.unwrap_or_default(),
            path,
            reference.clone(),
        );
        if let Some(text) = document {
            collect_edit_text(&text, &reference, c);
        }
    }
    Ok(())
}

/// 历史步骤：可达撤销栈与保存点引用的步骤都在此表，文档中的 LUT／字体／素材引用需归集。
fn collect_history(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT step_id, variant_id, document FROM edit_step")
        .map_err(|_| BundleError::Scan("history_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("history_rows"))?;
    for (step, variant, document) in found {
        if let Some(text) = document {
            collect_edit_text(
                &text,
                &Reference {
                    table: "edit_step",
                    row: format!("{}:{step}", variant.unwrap_or_default()),
                    role: "history",
                },
                c,
            );
        }
    }

    // 保存点本身不内联文档，但它锁定的步骤必须在归集范围：按 (variant_id, step_id)
    // 复合键连接，同号步骤跨版本只归集保存点所属版本的那份文档。
    let mut sp = conn
        .prepare(
            "SELECT sp.point_id, es.document
               FROM save_point sp
               JOIN edit_step es
                 ON es.variant_id = sp.variant_id AND es.step_id = sp.step_id",
        )
        .map_err(|_| BundleError::Scan("save_point_probe"))?;
    let points = sp
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("save_point_rows"))?;
    for (point, document) in points {
        if let Some(text) = document {
            collect_edit_text(
                &text,
                &Reference {
                    table: "save_point",
                    row: point,
                    role: "save_point",
                },
                c,
            );
        }
    }
    Ok(())
}

/// 同步撤回前态：批量同步的写前文档与照片绑定只存在于凭据里，同样需归集。
fn collect_sync_undo(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    if !has_table(conn, "sync_undo")? {
        return Ok(());
    }
    let mut stmt = conn
        .prepare("SELECT batch_id, payload FROM sync_undo")
        .map_err(|_| BundleError::Scan("sync_undo_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("sync_undo_rows"))?;
    for (batch, payload) in found {
        let Some(text) = payload else {
            continue;
        };
        match serde_json::from_str::<SyncUndoRecord>(&text) {
            Ok(record) => {
                let reference = Reference {
                    table: "sync_undo",
                    row: record.batch_id.clone(),
                    role: "sync_undo",
                };
                c.add(
                    DependencyKind::Original,
                    record.source_sha256.clone(),
                    None,
                    reference.clone(),
                );
                for entry in &record.entries {
                    c.add(
                        DependencyKind::Original,
                        entry.binding_sha256.clone(),
                        None,
                        reference.clone(),
                    );
                    if let UndoAction::Replaced {
                        before_document, ..
                    } = &entry.action
                    {
                        collect_edit_text(
                            before_document,
                            &Reference {
                                table: "sync_undo",
                                row: record.batch_id.clone(),
                                role: "sync_undo_before",
                            },
                            c,
                        );
                    }
                }
            }
            // 损坏或旧格式凭据：不阻断其他记录，退回通用 JSON 扫描尽力归集。
            Err(_) => collect_document_refs(
                &text,
                &Reference {
                    table: "sync_undo",
                    row: batch,
                    role: "sync_undo",
                },
                c,
            ),
        }
    }
    Ok(())
}

/// 配对关系：RAW 与 JPEG 各自保留路径与摘要，组图/配对身份不被合并。
fn collect_pairing(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256 FROM pair_group")
        .map_err(|_| BundleError::Scan("pair_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<Vec<u8>>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("pair_rows"))?;
    for (id, raw_path, raw_sha, jpeg_path, jpeg_sha) in found {
        let reference = Reference {
            table: "pair_group",
            row: id.clone(),
            role: "raw",
        };
        c.add(
            DependencyKind::Original,
            raw_sha.unwrap_or_default(),
            raw_path,
            reference,
        );
        let reference = Reference {
            table: "pair_group",
            row: id,
            role: "jpeg",
        };
        c.add(
            DependencyKind::Original,
            jpeg_sha.unwrap_or_default(),
            jpeg_path,
            reference,
        );
    }
    Ok(())
}

/// 选片组图与项目成员：以预期摘要为身份，相对路径单独保留。
fn collect_curation(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    for (table, sql) in [
        (
            "photo_set_member",
            "SELECT set_id || '/' || member_id, path_bytes, expected_sha256 FROM photo_set_member",
        ),
        (
            "project_member",
            "SELECT project_id || '/' || member_id, path_bytes, expected_sha256 FROM project_member",
        ),
    ] {
        let mut stmt = conn
            .prepare(sql)
            .map_err(|_| BundleError::Scan("curation_probe"))?;
        let found = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| BundleError::Scan("curation_rows"))?;
        for (row, path, sha) in found {
            c.add(
                DependencyKind::Original,
                sha.unwrap_or_default(),
                path,
                Reference {
                    table,
                    row,
                    role: "group_member",
                },
            );
        }
    }
    Ok(())
}

/// 排版作品／模板各修订与共享确认文档：文档中的原片绑定与字体引用。
fn collect_layout(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    for (table, sql) in [
        (
            "layout_asset",
            "SELECT asset_id, asset_id, document FROM layout_asset",
        ),
        (
            "layout_step",
            "SELECT step_id, COALESCE(asset_id, '') || '/' || step_id, document FROM layout_step",
        ),
    ] {
        let mut stmt = conn
            .prepare(sql)
            .map_err(|_| BundleError::Scan("layout_probe"))?;
        let found = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| BundleError::Scan("layout_rows"))?;
        for (_id, row, document) in found {
            if let Some(text) = document {
                collect_layout_text(
                    &text,
                    &Reference {
                        table,
                        row,
                        role: "layout",
                    },
                    c,
                );
            }
        }
    }
    // 排版入版时保存的共享确认文档：可能只被它引用到的受管依赖同样归集。
    if has_table(conn, "layout_confirmed_document")? {
        let mut stmt = conn
            .prepare(
                "SELECT content_id, variant_id, revision, document
                   FROM layout_confirmed_document",
            )
            .map_err(|_| BundleError::Scan("layout_confirmed_probe"))?;
        let found = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| BundleError::Scan("layout_confirmed_rows"))?;
        for (content_id, variant_id, revision, document) in found {
            let reference = Reference {
                table: "layout_confirmed_document",
                row: format!("{content_id}:{variant_id}:{revision}"),
                role: "layout_confirmed",
            };
            c.add(
                DependencyKind::Original,
                content_id,
                None,
                reference.clone(),
            );
            if let Some(text) = document {
                collect_edit_text(&text, &reference, c);
            }
        }
    }
    Ok(())
}

/// 本地 LUT：规范对象的内容身份与相对位置。
fn collect_luts(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT asset_id, content_sha256, location FROM local_lut")
        .map_err(|_| BundleError::Scan("lut_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("lut_rows"))?;
    for (id, sha, location) in found {
        c.add(
            DependencyKind::Lut,
            sha.unwrap_or_default(),
            location.map(String::into_bytes),
            Reference {
                table: "local_lut",
                row: id,
                role: "managed_asset",
            },
        );
    }
    Ok(())
}

/// 生成对象：本体在档库内的分块表，随快照走；此处列身份供离线核验，模型标识作为环境依赖。
fn collect_generative(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT object_id, content_id, model, provider FROM generative_object")
        .map_err(|_| BundleError::Scan("generative_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("generative_rows"))?;
    for (id, content_id, model, provider) in found {
        c.add(
            DependencyKind::GenerativeObject,
            content_id.unwrap_or_default(),
            None,
            Reference {
                table: "generative_object",
                row: id.clone(),
                role: "adopted",
            },
        );
        if let Some(model) = model {
            let provider = provider.unwrap_or_default();
            let identity = if provider.is_empty() {
                model
            } else {
                format!("{provider}:{model}")
            };
            c.add(
                DependencyKind::Model,
                identity,
                None,
                Reference {
                    table: "generative_object",
                    row: id,
                    role: "model",
                },
            );
        }
    }
    Ok(())
}

/// 冻结队列：照片与排版票据按真实序列化类型解析冻结输入，待续行同样要归集。
#[allow(clippy::too_many_lines)]
fn collect_frozen_queues(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    // 照片队列：记录内的冻结文档是内嵌 JSON 字符串，需按正式队列类型解析。
    let mut stmt = conn
        .prepare("SELECT batch_id, payload FROM export_queue")
        .map_err(|_| BundleError::Scan("queue_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("queue_rows"))?;
    for (batch, payload) in found {
        let Some(text) = payload else {
            continue;
        };
        match serde_json::from_str::<ExportQueueRecord>(&text) {
            Ok(record) => {
                let reference = Reference {
                    table: "export_queue",
                    row: record.batch_id.clone(),
                    role: "photo_queue",
                };
                for item in &record.items {
                    c.add(
                        DependencyKind::Original,
                        item.binding_sha256.clone(),
                        item.source_path
                            .as_ref()
                            .map(|path| path.as_os_str().as_bytes().to_vec()),
                        reference.clone(),
                    );
                    if let Some(document) = item.frozen_document.as_deref() {
                        collect_edit_text(document, &reference, c);
                    }
                }
            }
            Err(_) => collect_document_refs(
                &text,
                &Reference {
                    table: "export_queue",
                    row: batch,
                    role: "photo_queue",
                },
                c,
            ),
        }
    }
    // 排版票据：冻结场景文档为内嵌 JSON 字符串，来源引用为 source:<内容身份>:<版本>:<修订>。
    let mut stmt = conn
        .prepare("SELECT batch_id, payload FROM layout_ticket")
        .map_err(|_| BundleError::Scan("queue_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("queue_rows"))?;
    for (batch, payload) in found {
        let Some(text) = payload else {
            continue;
        };
        match serde_json::from_str::<LayoutTicket>(&text) {
            Ok(ticket) => {
                let reference = Reference {
                    table: "layout_ticket",
                    row: ticket.batch_id.clone(),
                    role: "layout_queue",
                };
                collect_layout_text(&ticket.scene.document_json, &reference, c);
                for scene in std::iter::once(&ticket.scene).chain(ticket.scenes.iter()) {
                    for source_ref in &scene.source_refs {
                        if let Some(content_id) = source_ref
                            .strip_prefix("source:")
                            .and_then(|rest| rest.split(':').next())
                        {
                            c.add(
                                DependencyKind::Original,
                                content_id.to_string(),
                                None,
                                reference.clone(),
                            );
                        }
                    }
                    for object_ref in &scene.object_refs {
                        if let Some(content_id) = object_ref.strip_prefix("mask:") {
                            c.add(
                                DependencyKind::Original,
                                content_id.to_string(),
                                None,
                                reference.clone(),
                            );
                        }
                    }
                }
                for scene in &ticket.scenes {
                    collect_layout_text(&scene.document_json, &reference, c);
                }
            }
            Err(_) => collect_document_refs(
                &text,
                &Reference {
                    table: "layout_ticket",
                    row: batch,
                    role: "layout_queue",
                },
                c,
            ),
        }
    }
    // V4-20：待续套版草稿的模板快照与逐行绑定依赖随完整副本归集。
    let mut stmt = conn
        .prepare("SELECT draft_id, payload FROM layout_batch_draft")
        .map_err(|_| BundleError::Scan("batch_draft_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("batch_draft_rows"))?;
    for (draft_id, payload) in found {
        let Some(text) = payload else {
            continue;
        };
        let reference = Reference {
            table: "layout_batch_draft",
            row: draft_id,
            role: "layout_batch_draft",
        };
        if let Ok(draft) = serde_json::from_str::<lumicraft_core::LayoutBatchDraft>(&text) {
            if let Some(snapshot) = &draft.template_snapshot {
                collect_layout_document(snapshot, &reference, c);
            }
            for row in &draft.rows {
                if let Some(binding) = &row.binding {
                    c.add(
                        DependencyKind::Original,
                        binding.content_id.clone(),
                        None,
                        reference.clone(),
                    );
                }
            }
        } else {
            collect_document_refs(&text, &reference, c);
        }
    }
    Ok(())
}

/// 真实编辑文档的对外依赖遍历；旧档或损坏文档退回通用 JSON 扫描，不阻断整份归集。
fn collect_edit_text(text: &str, reference: &Reference, c: &mut Collector) {
    if let Ok(document) = EditDocument::from_json(text) {
        collect_edit_document(&document, reference, c);
    } else {
        collect_document_refs(text, reference, c);
    }
}

/// 按编辑文档的真实字段收集外部依赖：LUT 槽/栈、合成素材、固定快照、生成对象与模型签名。
fn collect_edit_document(document: &EditDocument, reference: &Reference, c: &mut Collector) {
    if let Some(slot) = document.local_lut.as_ref() {
        c.add(
            DependencyKind::Lut,
            slot.content_sha256.clone(),
            None,
            reference.clone(),
        );
    }
    if let Some(stack) = document.lut_stack.as_ref() {
        for entry in &stack.entries {
            c.add(
                DependencyKind::Lut,
                entry.content_sha256.clone(),
                None,
                reference.clone(),
            );
        }
    }
    if let Some(stack) = document.composition.as_ref() {
        for layer in &stack.layers {
            if let lumicraft_core::LayerContent::Image { asset } = &layer.content {
                collect_asset_ref(asset, reference, c);
            }
        }
    }
    if let Some(tree) = document.layer_composition.as_ref() {
        collect_layer_node(&tree.root, reference, c);
    }
    if let Some(generative) = document.generative.as_ref() {
        for patch in &generative.patches {
            c.add(
                DependencyKind::GenerativeObject,
                patch.content_id.clone(),
                None,
                reference.clone(),
            );
        }
        if let Some(expansion) = generative.expansion.as_ref() {
            c.add(
                DependencyKind::GenerativeObject,
                expansion.content_id.clone(),
                None,
                reference.clone(),
            );
        }
    }
    if let Some(blur) = document.photo_blur.as_ref()
        && let Some(depth_ref) = blur
            .depth
            .as_ref()
            .and_then(|depth| depth.depth_ref.as_ref())
    {
        c.add(
            DependencyKind::Model,
            depth_ref.model_signature.clone(),
            None,
            reference.clone(),
        );
    }
}

fn collect_asset_ref(asset: &CompositionAssetRef, reference: &Reference, c: &mut Collector) {
    // 内建角标随包内建，不带走库外文件。
    if !asset.builtin.is_empty() || asset.content_id.is_empty() {
        return;
    }
    c.add(
        DependencyKind::CompositionAsset,
        asset.content_id.clone(),
        (!asset.locator.is_empty()).then(|| asset.locator.as_bytes().to_vec()),
        reference.clone(),
    );
}

fn collect_layer_node(node: &LayerNode, reference: &Reference, c: &mut Collector) {
    match &node.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            collect_asset_ref(asset, reference, c);
        }
        LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }) => {
            c.add(
                DependencyKind::VersionSnapshot,
                snapshot.content_id.clone(),
                Some(snapshot.object_id.as_bytes().to_vec()),
                reference.clone(),
            );
        }
        _ => {}
    }
    for child in &node.children {
        collect_layer_node(child, reference, c);
    }
}

/// 真实排版文档的对外依赖遍历；旧档或损坏文档退回通用 JSON 扫描。
fn collect_layout_text(text: &str, reference: &Reference, c: &mut Collector) {
    if let Ok(document) = serde_json::from_str::<LayoutDocument>(text) {
        collect_layout_document(&document, reference, c);
    } else {
        collect_document_refs(text, reference, c);
    }
}

/// 排版文档：画框/前景的照片绑定是原片内容身份，文字节点带字体引用，待放照片保留来源身份。
fn collect_layout_document(document: &LayoutDocument, reference: &Reference, c: &mut Collector) {
    fn walk(node: &LayoutNode, reference: &Reference, c: &mut Collector) {
        match &node.kind {
            LayoutNodeKind::Frame {
                binding: Some(binding),
                ..
            } => {
                c.add(
                    DependencyKind::Original,
                    binding.content_id.clone(),
                    None,
                    reference.clone(),
                );
            }
            LayoutNodeKind::Foreground(content) => {
                if let Some(binding) = content.binding.as_ref() {
                    c.add(
                        DependencyKind::Original,
                        binding.content_id.clone(),
                        None,
                        reference.clone(),
                    );
                }
            }
            LayoutNodeKind::Text(text) => {
                c.add(
                    DependencyKind::Font,
                    text.font_family.clone(),
                    None,
                    reference.clone(),
                );
            }
            LayoutNodeKind::Badge(badge) => {
                collect_asset_ref(&badge.asset, reference, c);
            }
            _ => {}
        }
        for child in &node.children {
            walk(child, reference, c);
        }
    }
    walk(&document.root, reference, c);
    for pending in &document.pending {
        c.add(
            DependencyKind::Original,
            pending.content_id.clone(),
            None,
            reference.clone(),
        );
    }
}

/// 从一段 JSON 文档里按固定键收集引用。不解释几何，只认已知的身份键：
/// `source_sha256`（原片）、`content_id`（素材/生成对象）、`content_sha256`（LUT）、
/// `font_family`（字体）、`model_signature` / `model`（模型）。
fn collect_document_refs(text: &str, reference: &Reference, c: &mut Collector) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    walk_json(&value, reference, c);
}

#[allow(
    clippy::too_many_lines,
    reason = "集中遍历文档 JSON 的已知依赖身份键，保持归集口径单点可审计"
)]
fn walk_json(value: &serde_json::Value, reference: &Reference, c: &mut Collector) {
    match value {
        serde_json::Value::Object(map) => {
            // 固定版本快照引用：按内容身份与对象名归集，随本机完整备份复制与恢复。
            if let (Some(object_id), Some(content_id)) = (
                map.get("object_id").and_then(|v| v.as_str()),
                map.get("content_id").and_then(|v| v.as_str()),
            ) && map.contains_key("revision")
                && map.contains_key("width")
                && map.contains_key("height")
                && !object_id.is_empty()
                && !content_id.is_empty()
            {
                c.add(
                    DependencyKind::VersionSnapshot,
                    content_id.to_string(),
                    Some(object_id.as_bytes().to_vec()),
                    reference.clone(),
                );
            }
            // 受管合成素材（普通文件型）：完整身份与受管定位进入完整备份归集。
            if let (
                Some(content_id),
                Some(locator),
                Some(width),
                Some(height),
                Some(interpretation),
                Some(operator_version),
            ) = (
                map.get("content_id").and_then(|v| v.as_str()),
                map.get("locator").and_then(|v| v.as_str()),
                map.get("width").and_then(serde_json::Value::as_u64),
                map.get("height").and_then(serde_json::Value::as_u64),
                map.get("interpretation")
                    .and_then(serde_json::Value::as_u64),
                map.get("operator_version")
                    .and_then(serde_json::Value::as_u64),
            ) && !content_id.is_empty()
                && !locator.is_empty()
                && width > 0
                && height > 0
                && interpretation > 0
                && operator_version > 0
                && map
                    .get("builtin")
                    .and_then(|v| v.as_str())
                    .is_none_or(str::is_empty)
            {
                c.add(
                    DependencyKind::CompositionAsset,
                    content_id.to_string(),
                    Some(locator.as_bytes().to_vec()),
                    reference.clone(),
                );
            }
            for (key, child) in map {
                match key.as_str() {
                    "source_sha256" | "expected_sha256" => {
                        if let Some(s) = child.as_str() {
                            c.add(
                                DependencyKind::Original,
                                s.to_string(),
                                None,
                                reference.clone(),
                            );
                        }
                    }
                    "content_sha256" => {
                        if let Some(s) = child.as_str() {
                            c.add(DependencyKind::Lut, s.to_string(), None, reference.clone());
                        }
                    }
                    "font_family" => {
                        if let Some(s) = child.as_str() {
                            c.add(DependencyKind::Font, s.to_string(), None, reference.clone());
                        }
                    }
                    "model_signature" | "model" => {
                        if let Some(s) = child.as_str() {
                            c.add(
                                DependencyKind::Model,
                                s.to_string(),
                                None,
                                reference.clone(),
                            );
                        }
                    }
                    "content_id" => {
                        if let Some(s) = child.as_str() {
                            // 文档里的 content_id 可能是排版照片、蒙版或生成对象身份；
                            // 统一按生成对象类别登记身份，避免把成像身份当外部路径。
                            c.add(
                                DependencyKind::GenerativeObject,
                                s.to_string(),
                                None,
                                reference.clone(),
                            );
                        }
                    }
                    _ => {}
                }
                walk_json(child, reference, c);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                walk_json(item, reference, c);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db(tag: &str, schema: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-bundle-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("snap.sqlite3");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(schema).unwrap();
        drop(conn);
        db
    }

    fn schema() -> &'static str {
        "CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY, source_path BLOB, source_sha256 TEXT, current_variant_id TEXT DEFAULT '');
         CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY, source_id INTEGER, source_path BLOB, source_sha256 TEXT, variant_id TEXT, variant_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, image_versions TEXT, document TEXT, updated_at INTEGER);
         CREATE TABLE edit_step (step_id TEXT, variant_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, image_versions TEXT, document TEXT, content_key TEXT, created_at INTEGER);
         CREATE TABLE save_point (point_id TEXT, variant_id TEXT, name TEXT, step_id TEXT, created_at INTEGER);
         CREATE TABLE sync_undo (batch_id TEXT PRIMARY KEY, payload TEXT NOT NULL, created_at INTEGER NOT NULL);
         CREATE TABLE pair_group (pair_id TEXT, raw_path BLOB, raw_sha256 TEXT, jpeg_path BLOB, jpeg_sha256 TEXT, shared_flag INTEGER, edit_source TEXT, revision INTEGER, created_at INTEGER);
         CREATE TABLE photo_set_member (set_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, variant_id TEXT, rel_path BLOB);
         CREATE TABLE project_member (project_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, rel_path BLOB, starred INTEGER);
         CREATE TABLE layout_asset (asset_id TEXT, kind TEXT, display_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, view_state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_step (step_id TEXT, asset_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, created_at INTEGER);
         CREATE TABLE layout_confirmed_document (content_id TEXT, variant_id TEXT, revision INTEGER, document_schema INTEGER, document TEXT, created_at INTEGER);
         CREATE TABLE local_lut (asset_id TEXT, name TEXT, content_sha256 TEXT, interpretation TEXT, size_bytes INTEGER, location TEXT, created_at INTEGER);
         CREATE TABLE generative_object (object_id TEXT, kind TEXT, width INTEGER, height INTEGER, chunk_size INTEGER, chunks_x INTEGER, chunks_y INTEGER, pixel_format TEXT, content_id TEXT, provider TEXT, model TEXT, request_id TEXT, provenance TEXT, created_at INTEGER);
         CREATE TABLE export_queue (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_ticket (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_batch_draft (draft_id TEXT, template_id TEXT, template_revision INTEGER, revision INTEGER, payload TEXT, created_at INTEGER, updated_at INTEGER);"
    }

    fn lut(content_sha: &str) -> lumicraft_core::LocalLutRef {
        lumicraft_core::LocalLutRef {
            content_sha256: content_sha.to_string(),
            interpretation: "srgb".to_string(),
            strength_percent: 50,
            mask_id: None,
        }
    }

    fn asset(content_id: &str, locator: &str) -> CompositionAssetRef {
        CompositionAssetRef {
            content_id: content_id.to_string(),
            width: 4,
            height: 4,
            interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
            operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
            byte_sha256: "bytes".to_string(),
            locator: locator.to_string(),
            builtin: String::new(),
        }
    }

    fn layer_node(id: u64, kind: LayerKind) -> LayerNode {
        LayerNode {
            id,
            name: format!("节点-{id}"),
            kind,
            visible: true,
            locked: false,
            opacity: 100,
            blend: lumicraft_core::LayerBlendMode::Normal,
            transform: lumicraft_core::NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        }
    }

    fn snapshot_ref(object_id: &str, content_id: &str) -> lumicraft_core::SnapshotRef {
        lumicraft_core::SnapshotRef {
            object_id: object_id.to_string(),
            content_id: content_id.to_string(),
            revision: 2,
            width: 4,
            height: 4,
            source: None,
        }
    }

    fn edit_doc_json(configure: impl FnOnce(&mut EditDocument)) -> String {
        let mut doc = EditDocument::default();
        configure(&mut doc);
        // 与真实保存一致：schema 必须与生效槽配对，才能通过正式解析。
        doc.schema = doc.effective_schema();
        doc.to_json().unwrap()
    }

    fn layout_json(photo_sha: &str, font: &str, pending_sha: &str) -> String {
        let mut layout = LayoutDocument::blank(100, 100);
        layout.root.children.push(LayoutNode {
            node_id: 2,
            name: "画框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: lumicraft_core::FrameFraming::default(),
                border: lumicraft_core::FrameBorder {
                    outer_pad_permille: 0,
                    inner_pad_permille: 0,
                    radius_permille: 0,
                    stroke_permille: 0,
                    stroke_color: lumicraft_core::LinearRgb {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                    },
                    shadow: None,
                },
                binding: Some(lumicraft_core::PhotoBinding {
                    content_id: photo_sha.to_string(),
                    variant_id: "va".to_string(),
                    revision: 2,
                    crop_width: 10,
                    crop_height: 10,
                    input_interpretation: String::new(),
                    imaging_deps: String::new(),
                }),
                mask: None,
            },
            transform: lumicraft_core::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let text = lumicraft_core::TextContent {
            font_family: font.to_string(),
            ..Default::default()
        };
        layout.root.children.push(LayoutNode {
            node_id: 3,
            name: "文字".to_string(),
            kind: LayoutNodeKind::Text(text),
            transform: lumicraft_core::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        layout.pending.push(lumicraft_core::PendingPhoto {
            content_id: pending_sha.to_string(),
            variant_id: "va".to_string(),
            revision: 1,
            display_name: "待放".to_string(),
            item_id: "item-1".to_string(),
            source_photo_id: String::new(),
            source_revision: 0,
            verified: true,
            unavailable_reason: String::new(),
        });
        serde_json::to_string(&layout).unwrap()
    }

    fn find_dep<'a>(
        manifest: &'a DependencyManifest,
        kind: DependencyKind,
        identity: &str,
    ) -> &'a Dependency {
        manifest
            .dependencies
            .iter()
            .find(|d| d.kind == kind && d.identity == identity)
            .unwrap_or_else(|| panic!("缺少依赖 {kind:?} {identity}"))
    }

    fn assert_ref(dep: &Dependency, table: &str, role: &str) {
        assert!(
            dep.referenced_by
                .iter()
                .any(|r| r.table == table && r.role == role),
            "{:?} {} 应记录 {table}/{role} 引用: {:?}",
            dep.kind,
            dep.identity,
            dep.referenced_by
        );
    }

    #[test]
    fn collects_current_and_noncurrent_sources() {
        let db = temp_db("sources", schema());
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO photo_source VALUES (1, X'2f7068', 'sha-a', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_edit VALUES (1, 1, X'2f7068', 'sha-a', 'v1', 'n', 1, 'r', 1, '', '', 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_edit VALUES (2, 1, X'2f6f6c64', 'sha-b', 'v2', 'n', 1, 'r', 1, '', '', 0)",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        let originals: Vec<_> = manifest
            .dependencies
            .iter()
            .filter(|d| d.kind == DependencyKind::Original)
            .collect();
        assert_eq!(originals.len(), 2);
        assert!(originals.iter().any(|d| d.identity == "sha-a"));
        assert!(originals.iter().any(|d| d.identity == "sha-b"));
    }

    #[test]
    fn save_point_joins_own_variant_composite_key() {
        let db = temp_db("savepoint", schema());
        let conn = Connection::open(&db).unwrap();
        // 两个版本都用同号步骤 s1：保存点只锁定 va 的那份文档，不得串到 vb。
        let first_doc = edit_doc_json(|doc| doc.local_lut = Some(lut("lut-va")));
        let second_doc = edit_doc_json(|doc| doc.local_lut = Some(lut("lut-vb")));
        conn.execute(
            "INSERT INTO edit_step (step_id, variant_id, document) VALUES ('s1', 'va', ?1)",
            [&first_doc],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO edit_step (step_id, variant_id, document) VALUES ('s1', 'vb', ?1)",
            [&second_doc],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO save_point (point_id, variant_id, name, step_id, created_at) VALUES ('p1', 'va', 'old', 's1', 0)",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        let first_lut = find_dep(&manifest, DependencyKind::Lut, "lut-va");
        assert_ref(first_lut, "edit_step", "history");
        assert_ref(first_lut, "save_point", "save_point");
        let second_lut = find_dep(&manifest, DependencyKind::Lut, "lut-vb");
        assert_ref(second_lut, "edit_step", "history");
        assert!(
            !second_lut
                .referenced_by
                .iter()
                .any(|r| r.table == "save_point"),
            "同号步骤的保存点不得串到另一版本: {:?}",
            second_lut.referenced_by
        );
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "单场景遍历版本、历史、保存点、排版、撤回前态与冻结票六类入口"
    )]
    fn collects_typed_dependencies_from_real_documents_across_entries() {
        let db = temp_db("typed", schema());
        let conn = Connection::open(&db).unwrap();

        // 版本（photo_edit）：只有版本行可达的 LUT 与旧平铺合成素材。
        let variant_doc = edit_doc_json(|doc| {
            doc.local_lut = Some(lut("lut-variant"));
            let mut stack = lumicraft_core::CompositionStack::new();
            stack.layers.push(lumicraft_core::CompositionLayer {
                id: 1,
                content: lumicraft_core::LayerContent::Image {
                    asset: asset("asset-variant", "composition-assets/variant.png"),
                },
                visible: true,
                opacity: 100,
                transform: lumicraft_core::LayerTransform::default(),
                background: false,
            });
            doc.composition = Some(stack);
        });
        conn.execute(
            "INSERT INTO photo_edit (photo_id, source_path, source_sha256, document) VALUES (1, X'2f70', 'sha-v1', ?1)",
            [&variant_doc],
        )
        .unwrap();

        // 历史（edit_step）：图层树的受管素材与固定快照、模型签名、保存点归属；
        // 蒙版 content_id 是档内对象，不得被标成外部生成对象。
        let history_doc = edit_doc_json(|doc| {
            doc.local_lut = Some(lut("lut-history"));
            let mut tree = lumicraft_core::LayerComposition::new();
            let mut masked = layer_node(
                4,
                LayerKind::Photo(PhotoSource::CurrentPhoto {
                    instance: false,
                    subject_cutout: false,
                }),
            );
            masked.mask = Some(lumicraft_core::LayerMaskRef {
                object_id: "mask-obj".to_string(),
                content_id: "mask-content".to_string(),
                enabled: true,
                inset: 0,
                smooth: 0,
                feather: 0,
                defringe: false,
                detached_transform: None,
                relative_transform: None,
            });
            tree.root.children = vec![
                layer_node(
                    2,
                    LayerKind::Photo(PhotoSource::ManagedImage {
                        asset: asset("asset-history", "composition-assets/history.png"),
                    }),
                ),
                layer_node(
                    3,
                    LayerKind::Photo(PhotoSource::VersionSnapshot {
                        snapshot: snapshot_ref("obj-history", "snap-history"),
                    }),
                ),
                masked,
            ];
            doc.layer_composition = Some(tree);
            let mut depth = lumicraft_core::DepthOfFieldItem::manual_initial();
            depth.depth_ref = Some(lumicraft_core::DepthObjectRefV2 {
                object_id: "depth-obj".to_string(),
                version: lumicraft_core::DEPTH_OBJECT_VERSION_V2,
                interpretation: lumicraft_core::DEPTH_INTERPRETATION_V2,
                model_signature: "depth-model-x".to_string(),
                source_hex: "src".to_string(),
                develop_key: "dk".to_string(),
                source_width: 4,
                source_height: 4,
                rect: lumicraft_core::CoverageRect {
                    x0: 0,
                    y0: 0,
                    x1: 4,
                    y1: 4,
                },
                content_hex: "content".to_string(),
            });
            doc.photo_blur = Some(lumicraft_core::PhotoBlurSegment {
                version: lumicraft_core::PHOTO_BLUR_SEGMENT_VERSION,
                depth: Some(depth),
                motion: None,
            });
        });
        conn.execute(
            "INSERT INTO edit_step (step_id, variant_id, document) VALUES ('s1', 'va', ?1)",
            [&history_doc],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO save_point (point_id, variant_id, name, step_id, created_at) VALUES ('p1', 'va', '锁定', 's1', 0)",
            [],
        )
        .unwrap();

        // 排版文档：真实 LayoutDocument 的画框绑定=原片身份、文字=字体、待放=原片身份。
        let layout_doc = layout_json("sha-layout-photo", "Serif", "sha-layout-pending");
        conn.execute(
            "INSERT INTO layout_asset (asset_id, document) VALUES ('la1', ?1)",
            [&layout_doc],
        )
        .unwrap();
        // 排版共享确认文档：只在此处可达的固定快照。
        let confirmed_doc = edit_doc_json(|doc| {
            let mut tree = lumicraft_core::LayerComposition::new();
            tree.root.children = vec![layer_node(
                2,
                LayerKind::Photo(PhotoSource::VersionSnapshot {
                    snapshot: snapshot_ref("obj-confirmed", "snap-confirmed"),
                }),
            )];
            doc.layer_composition = Some(tree);
        });
        conn.execute(
            "INSERT INTO layout_confirmed_document (content_id, variant_id, revision, document) VALUES ('sha-confirmed-photo', 'vb', 2, ?1)",
            [&confirmed_doc],
        )
        .unwrap();

        // 同步撤回前态：只在凭据里的 LUT 与合成素材。
        let undo_doc = edit_doc_json(|doc| {
            doc.local_lut = Some(lut("lut-undo"));
            let mut tree = lumicraft_core::LayerComposition::new();
            tree.root.children = vec![layer_node(
                2,
                LayerKind::Photo(PhotoSource::ManagedImage {
                    asset: asset("asset-undo", "composition-assets/undo.png"),
                }),
            )];
            doc.layer_composition = Some(tree);
        });
        let undo = SyncUndoRecord {
            batch_id: "sync-1".to_string(),
            seq: 1,
            source_sha256: "sha-sync-ref".to_string(),
            workspace_id: "w1".to_string(),
            entries: vec![crate::archive::UndoEntry {
                photo_id: "w1-p1".to_string(),
                row_id: None,
                binding_sha256: "sha-undo-entry".to_string(),
                action: UndoAction::Replaced {
                    variant_id: "v1".to_string(),
                    before_revision: 1,
                    before_token: "t-before".to_string(),
                    after_revision: 2,
                    after_token: "t-after".to_string(),
                    before_document: undo_doc,
                    document_schema: 1,
                    image_versions: "{}".to_string(),
                },
            }],
        };
        conn.execute(
            "INSERT INTO sync_undo (batch_id, payload, created_at) VALUES ('sync-1', ?1, 0)",
            [serde_json::to_string(&undo).unwrap()],
        )
        .unwrap();

        // 序列化冻结票：只在冻结文档里的固定快照，原片摘要在 bindingSha256。
        let frozen_doc = edit_doc_json(|doc| {
            let mut tree = lumicraft_core::LayerComposition::new();
            tree.root.children = vec![layer_node(
                2,
                LayerKind::Photo(PhotoSource::VersionSnapshot {
                    snapshot: snapshot_ref("obj-frozen", "snap-frozen"),
                }),
            )];
            doc.layer_composition = Some(tree);
        });
        let record = ExportQueueRecord {
            batch_id: "queue-1".to_string(),
            target_dir: PathBuf::from("/out"),
            format: "png".to_string(),
            size: "original".to_string(),
            items: vec![crate::archive::QueueItem {
                photo_id: "w1-p1".to_string(),
                row_id: None,
                binding_sha256: "sha-frozen".to_string(),
                source_id: Some(1),
                variant_id: Some("v1".to_string()),
                revision_token: Some("t1".to_string()),
                frozen_revision: Some(2),
                file_name: "frozen.png".to_string(),
                format: "png".to_string(),
                size: "original".to_string(),
                imaging_engine: "0.35.0".to_string(),
                dependency_digest: "d".repeat(64),
                frozen_document: Some(frozen_doc),
                frozen_privacy: None,
                output: None,
                configured_output: false,
                dimensions: Some((4, 4)),
                journal_key: None,
                destination: None,
                source_path: Some(PathBuf::from("/photos/frozen.png")),
                reason: None,
                ordinal: 0,
                state: crate::archive::QueueItemState::Pending,
                bytes: None,
            }],
            stopped: false,
            target_dir_identity: None,
        };
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload) VALUES ('queue-1', ?1)",
            [serde_json::to_string(&record).unwrap()],
        )
        .unwrap();

        // 排版冻结票：真实 LayoutTicket 的内嵌场景文档与 source 引用。
        let ticket_doc = layout_json("sha-ticket-photo", "Mono", "sha-ticket-pending");
        let ticket = LayoutTicket {
            batch_id: "layout-1".to_string(),
            target_dir: "/out".to_string(),
            scene: crate::layout_ticket::FrozenScene {
                document_key: "doc".to_string(),
                engine: "0.30.0".to_string(),
                source_refs: vec!["source:sha-ticket-source:va:4".to_string()],
                object_refs: vec!["glyph:1:abc".to_string()],
                document_json: ticket_doc,
                caption_texts: Vec::new(),
                caption_glyphs: Vec::new(),
                text_glyphs: Vec::new(),

                text_glyphs_frozen: false,
            },
            rows: Vec::new(),
            stopped: false,
            frozen_revision: 4,
            mode: "whole".to_string(),
            scene_width: 0,
            scene_height: 0,
            scenes: Vec::new(),
            draft_id: String::new(),

            directory_key: String::new(),
        };
        conn.execute(
            "INSERT INTO layout_ticket (batch_id, payload) VALUES ('layout-1', ?1)",
            [serde_json::to_string(&ticket).unwrap()],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();

        let variant_lut = find_dep(&manifest, DependencyKind::Lut, "lut-variant");
        assert_ref(variant_lut, "photo_edit", "variant");
        let variant_asset = find_dep(&manifest, DependencyKind::CompositionAsset, "asset-variant");
        assert_ref(variant_asset, "photo_edit", "variant");
        assert_eq!(
            variant_asset.location_hint.as_deref(),
            Some(b"composition-assets/variant.png".as_slice())
        );

        let history_lut = find_dep(&manifest, DependencyKind::Lut, "lut-history");
        assert_ref(history_lut, "edit_step", "history");
        assert_ref(history_lut, "save_point", "save_point");
        let history_asset = find_dep(&manifest, DependencyKind::CompositionAsset, "asset-history");
        assert_ref(history_asset, "edit_step", "history");
        let history_snap = find_dep(&manifest, DependencyKind::VersionSnapshot, "snap-history");
        assert_ref(history_snap, "edit_step", "history");
        assert_eq!(
            history_snap.location_hint.as_deref(),
            Some(b"obj-history".as_slice())
        );
        let model = find_dep(&manifest, DependencyKind::Model, "depth-model-x");
        assert_ref(model, "edit_step", "history");

        let layout_photo = find_dep(&manifest, DependencyKind::Original, "sha-layout-photo");
        assert_ref(layout_photo, "layout_asset", "layout");
        let layout_pending = find_dep(&manifest, DependencyKind::Original, "sha-layout-pending");
        assert_ref(layout_pending, "layout_asset", "layout");
        let serif = find_dep(&manifest, DependencyKind::Font, "Serif");
        assert_ref(serif, "layout_asset", "layout");

        let confirmed_photo = find_dep(&manifest, DependencyKind::Original, "sha-confirmed-photo");
        assert_ref(
            confirmed_photo,
            "layout_confirmed_document",
            "layout_confirmed",
        );
        let confirmed_snap = find_dep(&manifest, DependencyKind::VersionSnapshot, "snap-confirmed");
        assert_ref(
            confirmed_snap,
            "layout_confirmed_document",
            "layout_confirmed",
        );

        let undo_lut = find_dep(&manifest, DependencyKind::Lut, "lut-undo");
        assert_ref(undo_lut, "sync_undo", "sync_undo_before");
        let undo_asset = find_dep(&manifest, DependencyKind::CompositionAsset, "asset-undo");
        assert_ref(undo_asset, "sync_undo", "sync_undo_before");
        let undo_ref = find_dep(&manifest, DependencyKind::Original, "sha-sync-ref");
        assert_ref(undo_ref, "sync_undo", "sync_undo");
        let undo_entry = find_dep(&manifest, DependencyKind::Original, "sha-undo-entry");
        assert_ref(undo_entry, "sync_undo", "sync_undo");

        let frozen_original = find_dep(&manifest, DependencyKind::Original, "sha-frozen");
        assert_ref(frozen_original, "export_queue", "photo_queue");
        assert_eq!(
            frozen_original.location_hint.as_deref(),
            Some(b"/photos/frozen.png".as_slice())
        );
        let frozen_snap = find_dep(&manifest, DependencyKind::VersionSnapshot, "snap-frozen");
        assert_ref(frozen_snap, "export_queue", "photo_queue");

        let ticket_photo = find_dep(&manifest, DependencyKind::Original, "sha-ticket-photo");
        assert_ref(ticket_photo, "layout_ticket", "layout_queue");
        let ticket_pending = find_dep(&manifest, DependencyKind::Original, "sha-ticket-pending");
        assert_ref(ticket_pending, "layout_ticket", "layout_queue");
        let ticket_source = find_dep(&manifest, DependencyKind::Original, "sha-ticket-source");
        assert_ref(ticket_source, "layout_ticket", "layout_queue");
        let mono = find_dep(&manifest, DependencyKind::Font, "Mono");
        assert_ref(mono, "layout_ticket", "layout_queue");

        // 只有真实生成对象才归为 GenerativeObject：蒙版/素材/快照身份不得混入。
        for identity in [
            "mask-content",
            "asset-history",
            "snap-history",
            "sha-layout-photo",
            "asset-undo",
        ] {
            assert!(
                !manifest
                    .dependencies
                    .iter()
                    .any(|d| d.kind == DependencyKind::GenerativeObject && d.identity == identity),
                "{identity} 不应被标为生成对象"
            );
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "同一库内同时构造三类单一入口可达受管依赖并核对核验与缺件"
    )]
    fn single_entry_managed_dependencies_resolve_to_verified_payloads() {
        let db = temp_db("managed", schema());
        let root = db.parent().unwrap().join("data-root");
        for dir in [
            root.join("composition-assets"),
            root.join("local-luts/l1"),
            root.join("version-snapshots"),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
        }
        // 受管合成素材：按解码内容身份命名。
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([10, 20, 30, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let png_bytes = png.into_inner();
        let asset_id = crate::composition_asset::decode_content_id(&png_bytes).unwrap();
        let asset_name = format!("{}.png", &asset_id[..asset_id.len().min(24)]);
        std::fs::write(
            root.join("composition-assets").join(&asset_name),
            &png_bytes,
        )
        .unwrap();

        // 固定版本快照：真实发布器写入受管对象。
        let samples = [0.4f32, 0.2, 0.1, 1.0];
        let snapshot =
            crate::version_snapshot::store_version_snapshot(&root, 1, 1, 3, &samples).unwrap();

        // 本地 LUT：按文件摘要做逻辑身份。
        let lut_path = root.join("local-luts/l1/v1.lut");
        std::fs::write(&lut_path, b"canonical-lut-bytes").unwrap();
        let lut_digest = super::super::super::file_sha256(&lut_path).unwrap();

        let conn = Connection::open(&db).unwrap();
        // 受管 LUT 登记：内容身份 + 位置，文档引用只带内容摘要。
        conn.execute(
            "INSERT INTO local_lut (asset_id, content_sha256, location) VALUES ('l1', ?1, 'local-luts/l1/v1.lut')",
            [&lut_digest],
        )
        .unwrap();
        // 三类素材分别只由一个入口可达：版本行、共享确认文档、冻结票。
        let variant_doc = edit_doc_json(|doc| {
            let mut tree = lumicraft_core::LayerComposition::new();
            tree.root.children = vec![layer_node(
                2,
                LayerKind::Photo(PhotoSource::ManagedImage {
                    asset: asset(&asset_id, &format!("composition-assets/{asset_name}")),
                }),
            )];
            doc.layer_composition = Some(tree);
        });
        conn.execute(
            "INSERT INTO photo_edit (photo_id, source_path, source_sha256, document) VALUES (1, X'2f70', 'sha-main', ?1)",
            [&variant_doc],
        )
        .unwrap();
        let confirmed_doc = edit_doc_json(|doc| {
            let mut tree = lumicraft_core::LayerComposition::new();
            tree.root.children = vec![layer_node(
                2,
                LayerKind::Photo(PhotoSource::VersionSnapshot {
                    snapshot: snapshot.clone(),
                }),
            )];
            doc.layer_composition = Some(tree);
        });
        conn.execute(
            "INSERT INTO layout_confirmed_document (content_id, variant_id, revision, document) VALUES ('sha-main', 'va', 1, ?1)",
            [&confirmed_doc],
        )
        .unwrap();
        let frozen_doc = edit_doc_json(|doc| doc.local_lut = Some(lut(&lut_digest)));
        let record = ExportQueueRecord {
            batch_id: "q-managed".to_string(),
            target_dir: PathBuf::from("/out"),
            format: "png".to_string(),
            size: "original".to_string(),
            items: vec![crate::archive::QueueItem {
                photo_id: "w1-p1".to_string(),
                row_id: None,
                binding_sha256: "sha-main".to_string(),
                source_id: Some(1),
                variant_id: Some("va".to_string()),
                revision_token: Some("t1".to_string()),
                frozen_revision: Some(1),
                file_name: "q.png".to_string(),
                format: "png".to_string(),
                size: "original".to_string(),
                imaging_engine: "0.35.0".to_string(),
                dependency_digest: "d".repeat(64),
                frozen_document: Some(frozen_doc),
                frozen_privacy: None,
                output: None,
                configured_output: false,
                dimensions: Some((4, 4)),
                journal_key: None,
                destination: None,
                source_path: None,
                reason: None,
                ordinal: 0,
                state: crate::archive::QueueItemState::Pending,
                bytes: None,
            }],
            stopped: false,
            target_dir_identity: None,
        };
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload) VALUES ('q-managed', ?1)",
            [serde_json::to_string(&record).unwrap()],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        let options = super::super::collect::CollectOptions {
            include_originals: false,
        };
        let planned = super::super::collect::plan(&manifest, &root, options).unwrap();
        for (kind, identity) in [
            (DependencyKind::CompositionAsset, asset_id.as_str()),
            (
                DependencyKind::VersionSnapshot,
                snapshot.content_id.as_str(),
            ),
            (DependencyKind::Lut, lut_digest.as_str()),
        ] {
            let item = planned
                .items
                .iter()
                .find(|item| item.kind == kind && item.identity == identity)
                .unwrap_or_else(|| panic!("清单缺少 {kind:?} {identity}"));
            assert!(
                matches!(
                    item.status,
                    super::super::collect::PayloadStatus::Verified { .. }
                ),
                "{kind:?} 应核验为可携带载荷: {:?}",
                item.status
            );
        }
        assert_eq!(planned.copies.len(), 3, "三份受管载荷各自复制一次");

        // 缺件：删除 LUT 受影响项标 Missing，其余项不受影响。
        std::fs::remove_file(&lut_path).unwrap();
        let after = super::super::collect::plan(&manifest, &root, options).unwrap();
        let lut_item = after
            .items
            .iter()
            .find(|item| item.kind == DependencyKind::Lut && item.identity == lut_digest)
            .unwrap();
        assert_eq!(
            lut_item.status,
            super::super::collect::PayloadStatus::Missing
        );
        assert!(
            after
                .items
                .iter()
                .filter(|item| item.kind == DependencyKind::CompositionAsset)
                .all(|item| matches!(
                    item.status,
                    super::super::collect::PayloadStatus::Verified { .. }
                ))
        );
    }

    #[test]
    fn corrupt_and_legacy_records_do_not_block_collection() {
        let db = temp_db("robust", schema());
        let conn = Connection::open(&db).unwrap();
        // 损坏文档：跳过但不阻断其他记录。
        conn.execute(
            "INSERT INTO photo_edit (photo_id, source_path, source_sha256, document) VALUES (1, X'2f70', 'sha-corrupt', '{broken')",
            [],
        )
        .unwrap();
        // 旧格式文档（非当前 EditDocument 结构）由通用扫描兜底找到 LUT。
        conn.execute(
            "INSERT INTO edit_step (step_id, variant_id, document) VALUES ('s1', 'va', '{\"local_lut\":{\"content_sha256\":\"lut-legacy\"},\"future_field\":1}')",
            [],
        )
        .unwrap();
        // 损坏队列/撤回/排版票载荷不阻断。
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload) VALUES ('q-bad', '{bad')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sync_undo (batch_id, payload, created_at) VALUES ('s-bad', 'not-json', 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO layout_ticket (batch_id, payload) VALUES ('l-bad', '[]')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO layout_asset (asset_id, document) VALUES ('a-bad', '{bad')",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        assert_ref(
            find_dep(&manifest, DependencyKind::Original, "sha-corrupt"),
            "photo_edit",
            "variant",
        );
        assert_ref(
            find_dep(&manifest, DependencyKind::Lut, "lut-legacy"),
            "edit_step",
            "history",
        );
    }

    #[test]
    fn legacy_snapshot_without_newer_tables_still_collects() {
        let db = temp_db("old-snapshot", schema());
        {
            let conn = Connection::open(&db).unwrap();
            // 旧快照没有 sync_undo 与 layout_confirmed_document 表。
            conn.execute_batch("DROP TABLE sync_undo; DROP TABLE layout_confirmed_document;")
                .unwrap();
            conn.execute(
                "INSERT INTO photo_source VALUES (1, X'2f70', 'sha-old', '')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO photo_edit VALUES (1, 1, X'2f70', 'sha-old', 'v1', 'n', 1, 'r', 1, '', '', 0)",
                [],
            )
            .unwrap();
        }
        let manifest = collect(&db).unwrap();
        assert_ref(
            find_dep(&manifest, DependencyKind::Original, "sha-old"),
            "photo_source",
            "current",
        );
    }

    #[test]
    fn collects_raw_and_jpeg_separately() {
        let db = temp_db("pair", schema());
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO pair_group (pair_id, raw_path, raw_sha256, jpeg_path, jpeg_sha256) VALUES ('pr', X'726177', 'raw-sha', X'6a7067', 'jpg-sha')",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        let roles: Vec<_> = manifest
            .dependencies
            .iter()
            .flat_map(|d| d.referenced_by.iter().map(|r| r.role))
            .collect();
        assert!(roles.contains(&"raw"));
        assert!(roles.contains(&"jpeg"));
    }

    #[test]
    fn collects_fonts_and_lut_from_layout_revisions() {
        let db = temp_db("layout", schema());
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO layout_asset (asset_id, document) VALUES ('a1', '{\"root\":{\"kind\":{\"Text\":{\"text\":{\"font_family\":\"Serif\"}}}},\"local_lut\":{\"content_sha256\":\"lut-t\"}}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO layout_step (step_id, document) VALUES ('s9', '{\"font_family\":\"Mono\"}')",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        let fonts: Vec<_> = manifest
            .dependencies
            .iter()
            .filter(|d| d.kind == DependencyKind::Font)
            .map(|d| d.identity.as_str())
            .collect();
        assert!(fonts.contains(&"Serif"), "排版资产字体：{fonts:?}");
        assert!(fonts.contains(&"Mono"), "排版步骤字体：{fonts:?}");
        assert!(
            manifest
                .dependencies
                .iter()
                .any(|d| d.kind == DependencyKind::Lut && d.identity == "lut-t")
        );
    }

    #[test]
    fn collects_frozen_queue_rows() {
        let db = temp_db("queue", schema());
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload) VALUES ('b1', '{\"items\":[{\"frozenDocument\":{\"source_sha256\":\"frozen-src\"}}]}')",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        assert!(manifest.dependencies.iter().any(|d| {
            d.identity == "frozen-src" && d.referenced_by.iter().any(|r| r.role == "photo_queue")
        }));
    }

    #[test]
    fn manifest_json_is_stable_and_escaped() {
        let db = temp_db("json", schema());
        conn_insert_lut(&db);
        let manifest = collect(&db).unwrap();
        let first = manifest.to_json().unwrap();
        let second = collect(&db).unwrap().to_json().unwrap();
        assert_eq!(first, second);
        assert!(first.contains("\"schema\":1"));
        assert!(first.contains("\"kind\":\"lut\""));
    }

    fn conn_insert_lut(db: &std::path::Path) {
        let conn = Connection::open(db).unwrap();
        conn.execute(
            "INSERT INTO local_lut (asset_id, content_sha256, location) VALUES ('l1', 'lut-json', 'local-luts/l1/v1.lut')",
            [],
        )
        .unwrap();
    }
}
