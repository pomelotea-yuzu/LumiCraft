//! V4-22/任务 4 · 选择性恢复依赖解析：只读候选与目标视图、确切修订、排版有效依赖与载荷/对象抽查。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    AutoRegionKind, Caption, CaptionStyle, CompositionAssetRef, CoverageRect, EditDocument,
    ForegroundContent, FrameBorder, FrameFraming, FrameTransform, LOCAL_LUT_INTERPRETATION,
    LayerBlendMode, LayerComposition, LayerKind, LayerNode, LayoutDocument, LayoutMaskRef,
    LayoutNode, LayoutNodeKind, LensBlurSlot, LocalLutRef, LocalRegion, NodeTransform, ParamSet,
    PendingPhoto, PhotoBinding, PhotoSource, RegionGeometry, SnapshotRef, TextContent,
};
use lumicraft_service::backup::selective::{
    DependencyKind, DependencyResolution, DependencySource,
};
use lumicraft_service::{EditorService, ParamValue, SaveState};
use rusqlite::{Connection, params};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-deps-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let img = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn cube_text(size: u32) -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    let _ = size;
    for r in 0..2 {
        for g in 0..2 {
            for b in 0..2 {
                let _ = writeln!(
                    out,
                    "{:.4} {:.4} {:.4}",
                    f32::from(u8::try_from(r).unwrap()) * 0.75 + 0.1,
                    f32::from(u8::try_from(g).unwrap()) * 0.5 + 0.2,
                    f32::from(u8::try_from(b).unwrap()) * 0.25 + 0.3
                );
            }
        }
    }
    out
}

struct Fixture {
    dir: PathBuf,
    service: EditorService,
    workspace: PathBuf,
    other: PathBuf,
    shot_sha: String,
    other_sha: String,
    lut_sha: String,
    badge: CompositionAssetRef,
    snapshot: SnapshotRef,
    old_binding: PhotoBinding,
    caption_binding: PhotoBinding,
    current_binding: PhotoBinding,
    work_revision: u64,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = workdir(tag);
        let data_root = dir.join("data");
        let workspace = data_root.join("workspace");
        let service = EditorService::new();
        service.boot_and_attach(&data_root).unwrap();

        let shot = dir.join("photo.png");
        let shot_bytes = png(24, 16, [40, 60, 80]);
        fs::write(&shot, &shot_bytes).unwrap();
        let shot_sha = lumicraft_service::backup::file_sha256_from_bytes(&shot_bytes);

        service.open(&shot).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(0.5))
            .unwrap();
        service.commit().unwrap();
        let rev1 = flush_saved(&service);
        let old_binding = service.layout_freeze_current_source().unwrap();
        assert_eq!(old_binding.revision, rev1);
        service
            .set_param("exposure.ev", ParamValue::F32(1.5))
            .unwrap();
        service.commit().unwrap();
        let rev2 = flush_saved(&service);
        let caption_binding = service.layout_freeze_current_source().unwrap();
        assert_eq!(caption_binding.revision, rev2);

        let lut_path = dir.join("look.cube");
        fs::write(&lut_path, cube_text(2)).unwrap();
        let imported = service
            .lut_library()
            .unwrap()
            .import(&lut_path, "测试LUT")
            .unwrap();
        let lut_ref = LocalLutRef::new(
            imported.asset.content_sha256.clone(),
            LOCAL_LUT_INTERPRETATION,
            80,
        )
        .unwrap();
        service.apply_lut_patch(&lut_ref).unwrap();
        let rev3 = flush_saved(&service);
        let current_binding = service.layout_freeze_current_source().unwrap();
        assert_eq!(current_binding.revision, rev3);
        let lut_sha = imported.asset.content_sha256.clone();

        let badge_path = dir.join("badge.png");
        fs::write(&badge_path, png(8, 8, [200, 40, 40])).unwrap();
        let badge = service
            .import_composition_asset(&badge_path, "标识")
            .unwrap();

        let snapshot = lumicraft_service::version_snapshot::store_version_snapshot(
            &data_root,
            1,
            1,
            1,
            &[0.2, 0.4, 0.6, 1.0],
        )
        .unwrap();

        // 第二张照片：未被选中时不应出现在解析结果中。
        let other = dir.join("other.png");
        let other_bytes = png(24, 16, [10, 20, 30]);
        fs::write(&other, &other_bytes).unwrap();
        let other_sha = lumicraft_service::backup::file_sha256_from_bytes(&other_bytes);
        service.open(&other).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(-0.7))
            .unwrap();
        service.commit().unwrap();
        flush_saved(&service);

        // 在当前照片修订文档上加入 SQLite 对象引用与固定快照引用（真实文档字段）。
        inject_document(&workspace, &shot_sha, &snapshot, &current_binding).unwrap();

        // 构造包含双框共用旧修订、前景覆盖、隐藏框供题签、待放照片与标识的作品。
        let created = service.layout_create_blank(320, 180, "恢复作品").unwrap();
        let mut doc = LayoutDocument::blank(320, 180);
        let children = vec![
            frame_node(10, "旧修订框一", old_binding.clone(), true),
            frame_node(11, "旧修订框二", old_binding.clone(), true),
            frame_node(12, "题签来源隐藏框", caption_binding.clone(), false),
            node(
                13,
                "题签",
                LayoutNodeKind::Caption(Caption {
                    source_frame_id: 12,
                    fields: Caption::default_fields(),
                    style: CaptionStyle {
                        font_family: "Caption Serif".to_string(),
                        ..CaptionStyle::default()
                    },
                    missing: lumicraft_core::CaptionMissingPolicy::Omit,
                }),
                true,
            ),
            node(
                14,
                "跨格前景",
                LayoutNodeKind::Foreground(ForegroundContent {
                    source_frame_id: 10,
                    binding: Some(current_binding.clone()),
                    mask: LayoutMaskRef {
                        object_id: "auto-subject-1".to_string(),
                        content_id: "fgmask-content-1".to_string(),
                        enabled: true,
                        inset: 0,
                        feather: 0,
                    },
                    framing: FrameFraming::default(),
                    inner_pad_permille: 0,
                    shadow: None,
                }),
                true,
            ),
            node(
                15,
                "文字",
                LayoutNodeKind::Text(TextContent {
                    lines: vec!["标题".to_string()],
                    font_family: "Text Sans".to_string(),
                    ..TextContent::default()
                }),
                true,
            ),
            node(
                16,
                "标识",
                LayoutNodeKind::Badge(lumicraft_core::BadgeContent {
                    asset: badge.clone(),
                }),
                true,
            ),
            frame_node(17, "无关隐藏框", current_binding.clone(), false),
            node(
                18,
                "无关隐藏文字",
                LayoutNodeKind::Text(TextContent {
                    lines: vec!["隐藏".to_string()],
                    font_family: "Hidden Font".to_string(),
                    ..TextContent::default()
                }),
                false,
            ),
        ];
        doc.root.children = children;
        let mut old_pending = PendingPhoto::new(
            "item-old",
            &old_binding.content_id,
            &old_binding.variant_id,
            old_binding.revision,
            "workspace-photo-1",
            "旧修订待放",
        );
        old_pending.revision = 999;
        let baseline_pending =
            PendingPhoto::new("item-base", &old_binding.content_id, "", 0, "", "基线待放");
        doc.pending = vec![old_pending, baseline_pending];
        doc.validate().unwrap();
        let work_revision = service
            .layout_commit_step(&created.asset_id, 1, "恢复作品", &doc, "")
            .unwrap();

        // LUT 导入后在当前文档上加入的对象引用需同步到共享确认文档：抓拍后替换那份文本。
        sync_confirmed_document(&workspace, &shot_sha, &current_binding).unwrap();

        Self {
            dir,
            service,
            workspace,
            other,
            shot_sha,
            other_sha,
            lut_sha,
            badge,
            snapshot,
            old_binding,
            caption_binding,
            current_binding,
            work_revision,
        }
    }

    fn publish_bundle(&self) -> PathBuf {
        let bundle = self.dir.join("exports").join("bundle-deps");
        fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        self.service
            .bundle_publish(&bundle, true, &BTreeMap::new())
            .unwrap();
        bundle
    }

    fn finish(self) {
        self.service.selective_restore_close(None);
        self.service.close_archive().unwrap();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn flush_saved(service: &EditorService) -> u64 {
    match service.flush_saves(Duration::from_secs(15)) {
        SaveState::Saved { revision } => revision,
        other => panic!("保存未落定: {other:?}"),
    }
}

fn node(node_id: u64, name: &str, kind: LayoutNodeKind, visible: bool) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind,
        transform: FrameTransform::default(),
        visible,
        locked: false,
        children: Vec::new(),
    }
}

fn frame_node(id: u64, name: &str, binding: PhotoBinding, visible: bool) -> LayoutNode {
    node(
        id,
        name,
        LayoutNodeKind::Frame {
            framing: FrameFraming::default(),
            border: FrameBorder::default(),
            binding: Some(binding),
            mask: None,
        },
        visible,
    )
}

fn db_path(workspace: &Path) -> PathBuf {
    workspace.join("lumicraft.edits.sqlite3")
}

fn inject_document(
    workspace: &Path,
    shot_sha: &str,
    snapshot: &SnapshotRef,
    binding: &PhotoBinding,
) -> Result<(), rusqlite::Error> {
    let conn = Connection::open(db_path(workspace))?;
    let text: String = conn.query_row(
        "SELECT document FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
        params![shot_sha],
        |row| row.get(0),
    )?;
    let mut document: EditDocument = serde_json::from_str(&text).unwrap();
    let mut slot = LensBlurSlot::initial();
    slot.object_id = "depth-lens-1".to_string();
    slot.enabled = true;
    slot.strength_percent = 50;
    document.lens_blur = Some(slot);
    document.local_regions.push(LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Auto {
            auto_kind: AutoRegionKind::Subject,
            object_id: "auto-subject-1".to_string(),
            inverted: false,
            strokes: Vec::new(),
        },
        params: ParamSet::new(),
    });
    let mut tree = LayerComposition::new();
    tree.root.children = vec![snapshot_node(2, snapshot.clone())];
    document.layer_composition = Some(tree);
    document.schema = document.effective_schema();
    let updated = serde_json::to_string(&document).unwrap();
    let versions_text: String = conn.query_row(
        "SELECT image_versions FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
        params![shot_sha],
        |row| row.get(0),
    )?;
    let mut versions: serde_json::Value = serde_json::from_str(&versions_text).unwrap();
    versions["engine"] =
        serde_json::Value::String(lumicraft_core::LAYER_COMPOSITION_ENGINE_VERSION.to_string());
    let updated_versions = serde_json::to_string(&versions).unwrap();
    conn.execute(
        "UPDATE photo_edit SET document = ?1, document_schema = ?2, image_versions = ?3
          WHERE source_sha256 = ?4 COLLATE NOCASE",
        params![
            updated,
            i64::from(document.schema),
            updated_versions,
            shot_sha
        ],
    )?;
    // 共享确认文档同步到同一最终文档，供前景覆盖核对其自动主体区。
    conn.execute(
        "UPDATE layout_confirmed_document SET document = ?1, document_schema = ?2
          WHERE content_id = ?3 COLLATE NOCASE AND variant_id = ?4 AND revision = ?5",
        params![
            updated,
            i64::from(document.schema),
            binding.content_id,
            binding.variant_id,
            i64::try_from(binding.revision).unwrap()
        ],
    )?;
    // 自动主体覆盖对象（SQLite auto_mask）与镜头深度对象（SQLite depth_object）。
    let rect = serde_json::to_string(&CoverageRect {
        x0: 0,
        y0: 0,
        x1: 2,
        y1: 2,
    })
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO auto_mask
         (object_id, kind, schema, source_hex, develop_key, source_w, source_h, rect,
          width, height, content_id, mapping_version, result_version, provider_version,
          os_version, samples, created_at)
         VALUES ('auto-subject-1', 'subject', 1, ?1, 'dev-1', 2, 2, ?2,
                 2, 2, 'fgmask-content-1', 1, 1, 'prov-1', 'os-1', ?3, 0)",
        params![shot_sha, rect, vec![0_u8; 16]],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO depth_object
         (object_id, version, interpretation, model_signature, source_hex, develop_key,
          source_w, source_h, rect, content_hex, cells, raster, created_at)
         VALUES ('depth-lens-1', 1, 1, 'depth-model-v1', ?1, 'dev-1',
                 2, 2, ?2, ?3, 4, ?4, 0)",
        params![shot_sha, rect, "a".repeat(64), vec![0_u8; 12]],
    )?;
    Ok(())
}

fn sync_confirmed_document(
    workspace: &Path,
    shot_sha: &str,
    binding: &PhotoBinding,
) -> Result<(), rusqlite::Error> {
    let conn = Connection::open(db_path(workspace))?;
    let text: String = conn.query_row(
        "SELECT document FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
        params![shot_sha],
        |row| row.get(0),
    )?;
    let schema: i64 = conn.query_row(
        "SELECT document_schema FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
        params![shot_sha],
        |row| row.get(0),
    )?;
    conn.execute(
        "UPDATE layout_confirmed_document SET document = ?1, document_schema = ?2
          WHERE content_id = ?3 COLLATE NOCASE AND variant_id = ?4 AND revision = ?5",
        params![
            text,
            schema,
            binding.content_id,
            binding.variant_id,
            i64::try_from(binding.revision).unwrap()
        ],
    )?;
    Ok(())
}

fn snapshot_node(id: u64, snapshot: SnapshotRef) -> LayerNode {
    LayerNode {
        id,
        name: "固定画面".to_string(),
        kind: LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn source_bindings(workspace: &Path) -> Vec<String> {
    let conn = Connection::open(db_path(workspace)).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT source_id, hex(source_path), source_sha256, current_variant_id
               FROM photo_source ORDER BY source_id",
        )
        .unwrap();
    stmt.query_map([], |row| {
        Ok(format!(
            "{}|{}|{}|{}",
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?
        ))
    })
    .unwrap()
    .collect::<Result<Vec<_>, _>>()
    .unwrap()
}

fn source_bindings_and_edits(workspace: &Path) -> Vec<String> {
    let conn = Connection::open(db_path(workspace)).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT photo_id, hex(source_path), hex(CAST(document AS BLOB)) FROM photo_edit
              ORDER BY photo_id",
        )
        .unwrap();
    let mut rows = stmt
        .query_map([], |row| {
            Ok(format!(
                "{}|{}|{}",
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows.sort();
    let mut stmt = conn
        .prepare(
            "SELECT photo_id, revision, variant_id, revision_token FROM photo_edit
              ORDER BY photo_id",
        )
        .unwrap();
    let indexes = stmt
        .query_map([], |row| {
            Ok(format!(
                "{}|{}|{}|{}",
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut stmt = conn
        .prepare("SELECT asset_id, revision, revision_token FROM layout_asset ORDER BY asset_id")
        .unwrap();
    let layouts = stmt
        .query_map([], |row| {
            Ok(format!(
                "{}|{}|{}",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows.extend(indexes);
    rows.extend(layouts);
    rows
}

fn photo_ref_components<'a>(
    resolution: &'a DependencyResolution,
    revision: u64,
    variant_id: &str,
) -> Vec<&'a str> {
    resolution
        .photo_inputs
        .iter()
        .filter(|input| input.revision == revision && input.variant_id == variant_id)
        .flat_map(|input| input.referenced_by.iter())
        .map(|reference| reference.component.as_str())
        .collect()
}

#[test]
fn layout_dependencies_map_exact_revisions_dedup_and_include_hidden_caption_source() {
    let fx = Fixture::new("layout");
    let bundle = fx.publish_bundle();
    let view = fx
        .service
        .selective_restore_open(&bundle, "bundle")
        .unwrap();
    let candidate_id = view.candidate_id.clone();
    let page = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 50)
        .unwrap();
    let photo_item = page
        .items
        .iter()
        .find(|item| item.item_kind == "photo" && item.source_name == "photo.png")
        .unwrap()
        .clone();
    let layout_item = page
        .items
        .iter()
        .find(|item| item.item_kind == "layout")
        .unwrap()
        .clone();
    assert_eq!(layout_item.revision, fx.work_revision);

    let before_sources = source_bindings(&fx.workspace);
    let before_state = source_bindings_and_edits(&fx.workspace);
    let resolution = fx
        .service
        .selective_restore_dependencies(
            Some(&candidate_id),
            &[photo_item.item_id.clone(), layout_item.item_id.clone()],
        )
        .unwrap();
    assert_eq!(resolution.candidate_id, candidate_id);
    assert_eq!(resolution.items.len(), 2);
    assert!(resolution.issues.is_empty(), "{:?}", resolution.issues);

    // 双框共用旧修订：一个输入被两个画框引用；隐藏题签来源框的修订只经题签引用；前景绑定当前修订。
    let photo_variant = photo_item.variant_id.as_str();
    let old = photo_ref_components(&resolution, fx.old_binding.revision, photo_variant);
    assert!(old.contains(&"frame:10"));
    assert!(old.contains(&"frame:11"));
    assert!(old.contains(&"pending:item-old"));
    assert!(!old.contains(&"frame:17"));
    let caption = photo_ref_components(&resolution, fx.caption_binding.revision, photo_variant);
    assert!(caption.contains(&"caption:13"));
    assert!(!caption.contains(&"frame:12"));
    let current = photo_ref_components(&resolution, fx.current_binding.revision, photo_variant);
    assert!(current.contains(&"foreground:14"));
    assert!(current.contains(&"photo"));
    assert!(!current.contains(&"frame:17"));
    // 旧档未记录确切修订的待放项按候选快照当前保存修订解释，与同修订输入共用一项。
    assert!(current.contains(&"pending:item-base"));
    // 旧修订与当前修订各自保留，但同一修订共用一项。
    let old_inputs = resolution
        .photo_inputs
        .iter()
        .filter(|input| input.revision == fx.old_binding.revision)
        .count();
    assert_eq!(old_inputs, 1);
    let caption_input = resolution
        .photo_inputs
        .iter()
        .find(|input| input.revision == fx.caption_binding.revision)
        .unwrap();
    assert_eq!(caption_input.document_origin, "confirmed_document");

    // 原片：只收所选照片，不包含未选的其它照片；来源随包且目标档库已有绑定。
    let original = resolution
        .dependencies
        .iter()
        .find(|dep| dep.kind == DependencyKind::Original && dep.identity == fx.shot_sha)
        .unwrap();
    assert_eq!(original.source, DependencySource::Bundle);
    assert!(
        original
            .payload_path
            .as_deref()
            .unwrap()
            .starts_with("payload/original-")
    );
    assert!(original.target_present);
    assert!(
        original
            .target_resource
            .as_deref()
            .unwrap()
            .starts_with("photo_source:")
    );
    assert!(
        original
            .referenced_by
            .iter()
            .any(|r| r.component == "frame:10")
    );
    assert!(
        original
            .referenced_by
            .iter()
            .any(|r| r.component == "caption:13")
    );
    assert!(
        original
            .referenced_by
            .iter()
            .any(|r| r.component == "foreground:14")
    );
    assert!(
        original
            .referenced_by
            .iter()
            .any(|r| r.component == "photo")
    );
    assert!(
        resolution
            .dependencies
            .iter()
            .all(|dep| dep.identity != fx.other_sha)
    );
    assert!(
        resolution
            .dependencies
            .iter()
            .all(|dep| dep.location_hint.as_deref() != Some(fx.other.to_string_lossy().as_ref()))
    );

    // LUT：随包载荷核验；被所选照片与前景共享引用时去重为一项，目标档库已登记可复用。
    let lut = resolution
        .dependencies
        .iter()
        .find(|dep| dep.kind == DependencyKind::Lut)
        .unwrap();
    assert_eq!(lut.identity, fx.lut_sha);
    assert_eq!(
        lut.interpretation.as_deref(),
        Some(LOCAL_LUT_INTERPRETATION)
    );
    assert_eq!(lut.source, DependencySource::Bundle);
    assert!(
        lut.payload_path
            .as_deref()
            .unwrap()
            .starts_with("payload/lut-")
    );
    assert!(lut.target_present);
    assert!(lut.target_resource.as_deref().unwrap().starts_with("lut:"));
    assert!(lut.referenced_by.iter().any(|r| r.component == "photo"));
    assert!(
        lut.referenced_by
            .iter()
            .any(|r| r.component == "foreground:14")
    );

    // 固定版本快照与受管合成标识（随包载荷）。
    let snapshot = resolution
        .dependencies
        .iter()
        .find(|dep| dep.kind == DependencyKind::VersionSnapshot)
        .unwrap();
    assert_eq!(snapshot.identity, fx.snapshot.content_id);
    assert_eq!(
        snapshot.location_hint.as_deref(),
        Some(fx.snapshot.object_id.as_str())
    );
    assert_eq!(snapshot.source, DependencySource::Bundle);
    assert!(
        snapshot
            .payload_path
            .as_deref()
            .unwrap()
            .starts_with("payload/version_snapshot-")
    );
    assert!(snapshot.target_present);
    let badge = resolution
        .dependencies
        .iter()
        .find(|dep| dep.kind == DependencyKind::CompositionAsset)
        .unwrap();
    assert_eq!(badge.identity, fx.badge.content_id);
    assert_eq!(badge.source, DependencySource::Bundle);
    assert!(
        badge
            .payload_path
            .as_deref()
            .unwrap()
            .starts_with("payload/composition_asset-")
    );
    assert_eq!(badge.referenced_by.len(), 1);
    assert_eq!(badge.referenced_by[0].component, "badge:16");
    assert_eq!(badge.referenced_by[0].role, "badge_asset");

    // 字体：文字与题签各一项，来源内建或本机；无关隐藏文字不进入依赖。
    let fonts: Vec<&str> = resolution
        .dependencies
        .iter()
        .filter(|dep| dep.kind == DependencyKind::Font)
        .map(|dep| dep.identity.as_str())
        .collect();
    assert_eq!(fonts, vec!["Caption Serif", "Text Sans"]);
    assert!(resolution.dependencies.iter().all(|dep| {
        dep.kind != DependencyKind::Font || dep.source == DependencySource::BuiltinOrLocal
    }));
    assert!(
        resolution
            .dependencies
            .iter()
            .all(|dep| dep.identity != "Hidden Font")
    );

    // SQLite 内的自动主体覆盖对象与镜头深度对象，以及文档上的模型引用关系。
    let auto_mask = resolution
        .dependencies
        .iter()
        .find(|dep| dep.kind == DependencyKind::AutoMask)
        .unwrap();
    assert_eq!(auto_mask.identity, "auto-subject-1");
    assert_eq!(auto_mask.source, DependencySource::Bundle);
    assert!(
        auto_mask
            .referenced_by
            .iter()
            .any(|r| r.component == "foreground:14" && r.role == "foreground_mask")
    );
    assert!(
        auto_mask
            .referenced_by
            .iter()
            .any(|r| r.component == "photo")
    );
    assert!(auto_mask.referenced_by.iter().any(|r| r.required));
    let depth = resolution
        .dependencies
        .iter()
        .find(|dep| dep.kind == DependencyKind::DepthObject)
        .unwrap();
    assert_eq!(depth.identity, "depth-lens-1");
    assert_eq!(depth.source, DependencySource::Bundle);
    assert!(depth.target_present);
    assert!(
        depth
            .referenced_by
            .iter()
            .any(|r| r.component == "photo" && r.role == "lens_depth")
    );

    // 取消/关闭预检不写目标源绑定与编辑记录。
    assert_eq!(source_bindings(&fx.workspace), before_sources);
    assert_eq!(source_bindings_and_edits(&fx.workspace), before_state);
    fx.service.selective_restore_close(Some(&candidate_id));
    assert_eq!(source_bindings(&fx.workspace), before_sources);
    assert_eq!(source_bindings_and_edits(&fx.workspace), before_state);
    fx.finish();
}

#[test]
fn selected_photo_only_and_invalid_items_scope_dependencies() {
    let fx = Fixture::new("scope");
    let bundle = fx.publish_bundle();
    let view = fx
        .service
        .selective_restore_open(&bundle, "bundle")
        .unwrap();
    let candidate_id = view.candidate_id.clone();
    let page = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 50)
        .unwrap();
    let photo_item = page
        .items
        .iter()
        .find(|item| item.item_kind == "photo" && item.source_name == "photo.png")
        .unwrap()
        .clone();
    let other_item = page
        .items
        .iter()
        .find(|item| item.item_kind == "photo" && item.source_name == "other.png")
        .unwrap()
        .clone();

    // 仅选照片：不带入排版作品的字体、标识或待放项。
    let only_photo = fx
        .service
        .selective_restore_dependencies(
            Some(&candidate_id),
            std::slice::from_ref(&photo_item.item_id),
        )
        .unwrap();
    assert_eq!(only_photo.items.len(), 1);
    assert_eq!(only_photo.items[0].item_kind, "photo");
    assert!(
        only_photo
            .dependencies
            .iter()
            .all(|dep| dep.kind != DependencyKind::Font)
    );
    assert!(
        only_photo
            .dependencies
            .iter()
            .all(|dep| dep.kind != DependencyKind::CompositionAsset)
    );
    assert!(
        only_photo
            .photo_inputs
            .iter()
            .all(|input| input.referenced_by.iter().all(|r| r.component == "photo"))
    );
    assert!(
        only_photo
            .dependencies
            .iter()
            .any(|dep| dep.kind == DependencyKind::AutoMask)
    );
    assert!(
        only_photo
            .dependencies
            .iter()
            .any(|dep| dep.kind == DependencyKind::DepthObject)
    );

    // 仅选另一张照片：只含它自己的原片；共享库不混入未选照片。
    let only_other = fx
        .service
        .selective_restore_dependencies(
            Some(&candidate_id),
            std::slice::from_ref(&other_item.item_id),
        )
        .unwrap();
    assert_eq!(only_other.items.len(), 1);
    assert_eq!(only_other.photo_inputs.len(), 1);
    assert_eq!(only_other.photo_inputs[0].content_id, fx.other_sha);
    assert!(
        only_other
            .dependencies
            .iter()
            .any(|dep| dep.kind == DependencyKind::Original && dep.identity == fx.other_sha)
    );
    assert!(
        only_other
            .dependencies
            .iter()
            .all(|dep| dep.identity != fx.shot_sha && dep.identity != fx.lut_sha)
    );
    assert!(
        !only_other
            .dependencies
            .iter()
            .any(|dep| dep.kind == DependencyKind::Lut)
    );

    // 重复选择与空白项去重；非法/不存在条目返回稳定错误且目录保持可用。
    let duplicated = fx
        .service
        .selective_restore_dependencies(
            Some(&candidate_id),
            &[
                photo_item.item_id.clone(),
                photo_item.item_id.clone(),
                String::new(),
            ],
        )
        .unwrap();
    assert_eq!(duplicated.items.len(), 1);
    let invalid = fx
        .service
        .selective_restore_dependencies(Some(&candidate_id), &["bogus".to_string()])
        .unwrap_err();
    assert_eq!(
        invalid.stable_code(),
        "service.fault.selective.item_invalid"
    );
    let missing = fx
        .service
        .selective_restore_dependencies(Some(&candidate_id), &["photo:999999".to_string()])
        .unwrap_err();
    assert_eq!(
        missing.stable_code(),
        "service.fault.selective.item_missing"
    );
    let stale = fx
        .service
        .selective_restore_dependencies(
            Some("sel-other"),
            std::slice::from_ref(&photo_item.item_id),
        )
        .unwrap_err();
    assert_eq!(
        stale.stable_code(),
        "service.stale.selective.candidate_stale"
    );
    fx.service.selective_restore_close(Some(&candidate_id));
    let none = fx
        .service
        .selective_restore_dependencies(None, std::slice::from_ref(&photo_item.item_id))
        .unwrap_err();
    assert_eq!(none.stable_code(), "service.stale.selective.no_candidate");
    fx.finish();
}
