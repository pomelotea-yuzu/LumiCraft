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
use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::BundleError;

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

    collect_sources(&conn, &mut collector)?;
    collect_edits(&conn, &mut collector)?;
    collect_history(&conn, &mut collector)?;
    collect_pairing(&conn, &mut collector)?;
    collect_curation(&conn, &mut collector)?;
    collect_layout(&conn, &mut collector)?;
    collect_luts(&conn, &mut collector)?;
    collect_generative(&conn, &mut collector)?;
    collect_frozen_queues(&conn, &mut collector)?;

    Ok(collector.finish())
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

/// `photo_edit`：当前与各非当前方案的原片绑定。同一摘要不同路径分列，保留各自身份。
fn collect_edits(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT photo_id, source_path, source_sha256 FROM photo_edit")
        .map_err(|_| BundleError::Scan("edit_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("edit_rows"))?;
    for (id, path, sha) in found {
        c.add(
            DependencyKind::Original,
            sha.unwrap_or_default(),
            path,
            Reference {
                table: "photo_edit",
                row: id.to_string(),
                role: "variant",
            },
        );
    }
    Ok(())
}

/// 历史步骤：可达撤销栈与保存点引用的步骤都在此表，文档中的 LUT／字体／素材引用需归集。
fn collect_history(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    let mut stmt = conn
        .prepare("SELECT step_id, document FROM edit_step")
        .map_err(|_| BundleError::Scan("history_probe"))?;
    let found = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(|_| BundleError::Scan("history_rows"))?;
    for (step, document) in found {
        if let Some(text) = document {
            collect_document_refs(
                &text,
                &Reference {
                    table: "edit_step",
                    row: step,
                    role: "history",
                },
                c,
            );
        }
    }

    // 保存点本身不内联文档，但它锁定的步骤必须在归集范围：补一条 save_point 引用，
    // 指向同一 (类别, 身份, 路径) 条目。做法是把保存点步骤的文档再读一遍并标注来源。
    let mut sp = conn
        .prepare(
            "SELECT sp.point_id, es.document
               FROM save_point sp
               JOIN edit_step es ON es.step_id = sp.step_id",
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
            collect_document_refs(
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

/// 排版作品／模板各修订：文档中的原片内容身份与字体引用。
fn collect_layout(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    for (table, sql) in [
        (
            "layout_asset",
            "SELECT asset_id, document FROM layout_asset",
        ),
        ("layout_step", "SELECT step_id, document FROM layout_step"),
    ] {
        let mut stmt = conn
            .prepare(sql)
            .map_err(|_| BundleError::Scan("layout_probe"))?;
        let found = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| BundleError::Scan("layout_rows"))?;
        for (row, document) in found {
            if let Some(text) = document {
                collect_document_refs(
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

/// 冻结队列：照片与排版票据的冻结输入指向原片与素材，待续行同样要归集。
fn collect_frozen_queues(conn: &Connection, c: &mut Collector) -> Result<(), BundleError> {
    for (table, role) in [
        ("export_queue", "photo_queue"),
        ("layout_ticket", "layout_queue"),
    ] {
        let mut stmt = conn
            .prepare(&format!("SELECT batch_id, payload FROM {table}"))
            .map_err(|_| BundleError::Scan("queue_probe"))?;
        let found = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| BundleError::Scan("queue_rows"))?;
        for (batch, payload) in found {
            if let Some(text) = payload {
                collect_document_refs(
                    &text,
                    &Reference {
                        table,
                        row: batch,
                        role,
                    },
                    c,
                );
            }
        }
    }
    Ok(())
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
         CREATE TABLE pair_group (pair_id TEXT, raw_path BLOB, raw_sha256 TEXT, jpeg_path BLOB, jpeg_sha256 TEXT, shared_flag INTEGER, edit_source TEXT, revision INTEGER, created_at INTEGER);
         CREATE TABLE photo_set_member (set_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, variant_id TEXT, rel_path BLOB);
         CREATE TABLE project_member (project_id TEXT, member_id TEXT, ordinal INTEGER, path_bytes BLOB, expected_sha256 TEXT, display_name TEXT, rel_path BLOB, starred INTEGER);
         CREATE TABLE layout_asset (asset_id TEXT, kind TEXT, display_name TEXT, revision INTEGER, revision_token TEXT, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, view_state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_step (step_id TEXT, asset_id TEXT, ordinal INTEGER, revision INTEGER, document_schema INTEGER, engine TEXT, document TEXT, content_key TEXT, created_at INTEGER);
         CREATE TABLE local_lut (asset_id TEXT, name TEXT, content_sha256 TEXT, interpretation TEXT, size_bytes INTEGER, location TEXT, created_at INTEGER);
         CREATE TABLE generative_object (object_id TEXT, kind TEXT, width INTEGER, height INTEGER, chunk_size INTEGER, chunks_x INTEGER, chunks_y INTEGER, pixel_format TEXT, content_id TEXT, provider TEXT, model TEXT, request_id TEXT, provenance TEXT, created_at INTEGER);
         CREATE TABLE export_queue (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE layout_ticket (batch_id TEXT, payload TEXT, state TEXT, created_at INTEGER, updated_at INTEGER);"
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
    fn collects_asset_used_only_by_save_point() {
        let db = temp_db("savepoint", schema());
        let conn = Connection::open(&db).unwrap();
        // 当前方案文档不带 LUT；旧步骤带一个 LUT，且被保存点锁定。
        conn.execute(
            "INSERT INTO edit_step (step_id, document) VALUES ('s1', '{\"local_lut\":{\"content_sha256\":\"lut-old\"}}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO save_point (point_id, variant_id, name, step_id, created_at) VALUES ('p1', 'v', 'old', 's1', 0)",
            [],
        )
        .unwrap();
        drop(conn);

        let manifest = collect(&db).unwrap();
        let lut = manifest
            .dependencies
            .iter()
            .find(|d| d.kind == DependencyKind::Lut && d.identity == "lut-old")
            .expect("只被保存点引用的 LUT 必须归集");
        assert!(lut.referenced_by.iter().any(|r| r.table == "edit_step"));
        assert!(lut.referenced_by.iter().any(|r| r.table == "save_point"));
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
