//! V3-27 定向验证：完整备份跨位置恢复（原片发布、重绑定、整库切换）与迁移队列的
//! 持久暂停、逐行核对、目标确认与续跑。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, GenericImageView, ImageFormat, RgbImage};
use lumicraft_core::{
    FrameTransform, LayoutNode, LayoutNodeKind, LinearRgb, ParamValue, TextAlign, TextContent,
};
use lumicraft_service::backup::bundle::queue_migration::MigrationClass;
use lumicraft_service::{
    EditorService, FrozenScene, GlyphAssembleRequest, LayoutTicket, LayoutTicketRow, OpenSource,
    RowState, SaveState, SourceBinding, layout_identity,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v327-bundle-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([
            seed.wrapping_mul(u8::try_from(x).unwrap_or(u8::MAX)),
            seed.wrapping_mul(u8::try_from(y).unwrap_or(u8::MAX)),
            seed,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(bytes);
    let mut out = String::new();
    for byte in hash.finalize() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn file_sha(path: &Path) -> String {
    sha256_hex(&std::fs::read(path).unwrap())
}

fn find_lut(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_lut(&path) {
                return Some(found);
            }
        } else if path.extension().is_some_and(|e| e == "lut") {
            return Some(path);
        }
    }
    None
}

fn fake_glyphs(dir: &Path) -> PathBuf {
    let path = dir.join("fake-glyphs.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn minimal_cube(dir: &Path) -> PathBuf {
    let path = dir.join("sample.cube");
    std::fs::write(
        &path,
        "TITLE \"migrate\"\nLUT_3D_SIZE 2\n0.0 0.0 0.0\n1.0 0.0 0.0\n0.0 1.0 0.0\n1.0 1.0 0.0\n0.0 0.0 1.0\n1.0 0.0 1.0\n0.0 1.0 1.0\n1.0 1.0 1.0\n",
    )
    .unwrap();
    path
}

fn encode_rgba_png(image: &image::RgbaImage) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn mask_png_base64(width: u32, height: u32, rect: (u32, u32, u32, u32)) -> String {
    use base64::Engine as _;
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        let inside = x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3;
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    base64::engine::general_purpose::STANDARD.encode(encode_rgba_png(&image))
}

fn erase_input(width: u32, height: u32) -> lumicraft_service::generative::GenerativeDraftInput {
    lumicraft_service::generative::GenerativeDraftInput {
        operation: lumicraft_service::generative::GenerativeOperation::Erase,
        description: "remove mark".to_string(),
        mask_png_base64: Some(mask_png_base64(width, height, (16, 16, 24, 24))),
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: Some(4),
        expand: None,
        inner_seam: None,
        subject_node_id: None,
        mask_object_id: None,
    }
}

#[derive(Debug)]
struct CountingTransport {
    calls: AtomicU64,
    width: u32,
    height: u32,
}

impl CountingTransport {
    fn new(width: u32, height: u32) -> Self {
        Self {
            calls: AtomicU64::new(0),
            width,
            height,
        }
    }

    fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }
}

impl lumicraft_service::generative::GenerativeTransport for CountingTransport {
    fn submit(
        &self,
        _request: &lumicraft_service::generative::GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> lumicraft_service::generative::GenerativeSubmitOutcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let image =
            image::RgbaImage::from_pixel(self.width, self.height, image::Rgba([255, 0, 0, 255]));
        lumicraft_service::generative::GenerativeSubmitOutcome::Ready(
            lumicraft_service::generative::GenerativeReply {
                image_bytes: encode_rgba_png(&image),
                request_id: "req-count".to_string(),
            },
        )
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, lumicraft_service::ServiceError> {
        Err(lumicraft_service::ServiceError::Generative(
            "download_failed".to_string(),
        ))
    }
}

fn wait_generative_candidate(
    service: &EditorService,
    draft_id: u64,
) -> lumicraft_service::generative::GenerativeDraftView {
    for _ in 0..400 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("候选未到达");
}

fn assert_pixel_reddish(rgba: &[u8], width: u32, px: u32, py: u32) {
    let index = ((py * width + px) * 4) as usize;
    let (red, green, blue) = (rgba[index], rgba[index + 1], rgba[index + 2]);
    assert!(
        red > 180
            && u16::from(red) > u16::from(green) + 60
            && u16::from(red) > u16::from(blue) + 60,
        "({px},{py}) 应为生成补片的红色：({red},{green},{blue})"
    );
}

fn export_current_png(service: &EditorService, dir: &Path) -> u64 {
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
    };
    let ws = service.workspace_snapshot().unwrap();
    let variant = service.variant_info();
    let req = BatchExportRequest {
        workspace_id: ws.id.clone(),
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: lumicraft_service::OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: dir.to_path_buf(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => {
            let done = service.export_drive(batch.id).unwrap();
            assert!(done.done);
            assert!(
                done.items
                    .iter()
                    .all(|item| matches!(item.state, BatchItemState::Published { .. })),
                "离线出片应发布成功"
            );
            batch.id
        }
        BatchStart::Busy => panic!("首个批次不该忙"),
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn bundle_contains_secret(dir: &Path, needle: &[u8]) -> bool {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if bundle_contains_secret(&path, needle) {
                return true;
            }
        } else if let Ok(bytes) = std::fs::read(&path)
            && bytes.windows(needle.len()).any(|window| window == needle)
        {
            return true;
        }
    }
    false
}

fn pause_photo_queue(service: &EditorService, target: &Path) -> String {
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
    };
    std::fs::create_dir_all(target).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let variant = service.variant_info();
    let req = BatchExportRequest {
        workspace_id: ws.id.clone(),
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: lumicraft_service::OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: target.to_path_buf(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("首批不应忙"),
    };
    assert!(service.export_stop(batch.id));
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.done);
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::NotRun)),
        "停止后应留下未执行行：{:?}",
        done.items
            .iter()
            .map(|i| format!("{:?}", i.state))
            .collect::<Vec<_>>()
    );
    service
        .export_unfinished()
        .unwrap()
        .into_iter()
        .find(|record| record.target_dir == target)
        .expect("未完成照片队列应保留")
        .batch_id
}

fn snapshot_dir(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(base, &path, out);
                } else if path.is_file() {
                    let rel = path
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .to_string();
                    out.insert(rel, file_sha(&path));
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn pause_photo_queue_selected(service: &EditorService, target: &Path) -> String {
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
    };
    use lumicraft_service::export_manifest::ExportManifestRequest;
    std::fs::create_dir_all(target).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let selected: Vec<String> = ws
        .entries
        .iter()
        .filter(|entry| entry.path.to_string_lossy().contains("sample"))
        .map(|entry| entry.photo_id.clone())
        .collect();
    assert!(selected.len() >= 2, "需要两张样例来源：{selected:?}");
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::Selected {
                selected_ids: selected.clone(),
            },
            intent: 17,
        })
        .unwrap();
    let req = BatchExportRequest {
        workspace_id: ws.id.clone(),
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: manifest.base_revision,
        variant_id: manifest.variant_id.clone(),
        base_revision_token: manifest.revision_token.clone(),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Selected {
            selected_ids: selected,
        },
        format: lumicraft_service::OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: target.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("首批不应忙"),
    };
    assert!(service.export_stop(batch.id));
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.done);
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::NotRun))
    );
    service
        .export_unfinished()
        .unwrap()
        .into_iter()
        .find(|record| record.target_dir == target)
        .expect("未完成照片队列应保留")
        .batch_id
}

struct Seeded {
    root: PathBuf,
    data_a: PathBuf,
    service_a: EditorService,
    group: PathBuf,
    source_a: PathBuf,
    source_b: PathBuf,
    sha_a: String,
    asset_id: String,
    doc_rev: u64,
    old_out: PathBuf,
    unsettled_bytes: Vec<u8>,
    lut_digest: String,
}

fn seed_source(tag: &str) -> Seeded {
    let root = temp_dir(tag);
    let group = root.join("originals");
    std::fs::create_dir_all(&group).unwrap();
    let source_a = group.join("A-sample.png");
    let source_b = group.join("B-sample.png");
    let bytes_a = png(3);
    let bytes_b = png(9);
    std::fs::write(&source_a, &bytes_a).unwrap();
    std::fs::write(&source_b, &bytes_b).unwrap();
    let sha_a = sha256_hex(&bytes_a);
    let data_a = root.join("data-a");
    let ws_a = data_a.join("workspace");
    std::fs::create_dir_all(&ws_a).unwrap();

    let service_a = EditorService::new();
    service_a.attach_archive(&ws_a).unwrap();
    service_a
        .open_group_with_source(&[source_a.clone(), source_b.clone()], OpenSource::Files)
        .unwrap();
    service_a
        .set_param("exposure.ev", ParamValue::F32(0.45))
        .unwrap();
    service_a.commit().unwrap();
    let saved = service_a.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(saved, SaveState::Saved { .. }),
        "保存未落定: {saved:?}"
    );
    service_a.set_coretext_binary(Some(fake_glyphs(&root)));

    // 一件含真实画框与文字的排版作品。
    let created = service_a.layout_create_blank(320, 240, "迁移作品").unwrap();
    let binding = service_a.layout_freeze_current_source().unwrap();
    let (revision, frame_id) = service_a
        .layout_add_frame(&created.asset_id, 1, binding, "迁移作品")
        .unwrap();
    let mut document = service_a.layout_open(&created.asset_id).unwrap().document;
    let frame = document
        .root
        .children
        .iter_mut()
        .find(|node| matches!(node.kind, LayoutNodeKind::Frame { .. }))
        .unwrap();
    frame.transform = FrameTransform {
        x: 16,
        y: 16,
        width: 288,
        height: 170,
        ..FrameTransform::default()
    };
    document.root.children.push(LayoutNode {
        node_id: frame_id + 1,
        name: "标题".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["迁移标题".to_string()],
            font_family: "system".to_string(),
            font_size: 24,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            align: TextAlign::Left,
            ..TextContent::default()
        }),
        transform: FrameTransform {
            x: 24,
            y: 200,
            width: 260,
            height: 32,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let doc_rev = service_a
        .layout_commit_step(&created.asset_id, revision, "迁移作品", &document, "")
        .unwrap();

    // 导入一份受管 LUT 素材，验证其随包归集与恢复落地。
    let imported = service_a
        .lut_library()
        .unwrap()
        .import(&minimal_cube(&root), "迁移LUT")
        .unwrap();
    assert_ne!(imported.asset.asset_id, "");
    let lut_digest = imported.asset.content_sha256.clone();

    // 混合排版出片票：已完成 / 已发布未结算 / 待核对 / 未开始。
    let old_out = root.join("old-out");
    std::fs::create_dir_all(&old_out).unwrap();
    let unsettled_bytes = b"previously published bytes".to_vec();
    std::fs::write(old_out.join("unsettled.png"), &unsettled_bytes).unwrap();
    let unsettled_sha = sha256_hex(&unsettled_bytes);
    let text_node = document
        .root
        .children
        .iter()
        .find_map(|node| match &node.kind {
            LayoutNodeKind::Text(text) => Some((node.node_id, text, &node.transform)),
            _ => None,
        })
        .unwrap();
    let glyph_request = GlyphAssembleRequest::from_text(text_node.1, text_node.2.width.max(1));
    let glyph_ref = format!("glyph:{}:{}", text_node.0, layout_identity(&glyph_request));
    let row = |row_id: &str,
               ordinal: u32,
               state: RowState,
               attempt: u64,
               file_name: &str,
               sha256: Option<String>,
               reason: Option<&str>| LayoutTicketRow {
        row_id: row_id.to_string(),
        index: ordinal - 1,
        ordinal,
        x: 0,
        y: 0,
        width: 320,
        height: 240,
        file_name: file_name.to_string(),
        format: "png".to_string(),
        state,
        bytes: None,
        reason: reason.map(str::to_string),
        attempt,
        sha256,
        scene_index: 0,
        draft_row_id: String::new(),

        publish_intent: None,
    };
    let ticket = LayoutTicket {
        batch_id: "mix-batch".to_string(),
        target_dir: old_out.to_string_lossy().to_string(),
        scene: FrozenScene {
            document_key: "mix-doc".to_string(),
            engine: lumicraft_core::LAYOUT_ENGINE_VERSION.to_string(),
            source_refs: Vec::new(),
            object_refs: vec![glyph_ref],
            document_json: serde_json::to_string(&document).unwrap(),
            caption_texts: Vec::new(),
            caption_glyphs: Vec::new(),
            text_glyphs: Vec::new(),

            text_glyphs_frozen: false,
        },
        rows: vec![
            row(
                "mix:r1",
                1,
                RowState::Published,
                1,
                "已完成.png",
                None,
                None,
            ),
            row(
                "mix:r2",
                2,
                RowState::Running,
                1,
                "unsettled.png",
                Some(unsettled_sha),
                None,
            ),
            row(
                "mix:r3",
                3,
                RowState::Failed,
                2,
                "待核对.png",
                Some("b".repeat(64)),
                Some("io"),
            ),
            row("mix:r4", 4, RowState::Pending, 0, "续跑.png", None, None),
        ],
        stopped: false,
        frozen_revision: doc_rev,
        mode: "whole".to_string(),
        scene_width: 0,
        scene_height: 0,
        scenes: Vec::new(),
        draft_id: String::new(),

        directory_key: String::new(),
    };
    service_a
        .archive()
        .unwrap()
        .put_layout_ticket(&ticket, "running")
        .unwrap();

    Seeded {
        root,
        data_a,
        service_a,
        group,
        source_a,
        source_b,
        sha_a,
        asset_id: created.asset_id,
        doc_rev,
        old_out,
        unsettled_bytes,
        lut_digest,
    }
}

#[test]
fn bundle_restore_publishes_rebinds_and_migrates_mixed_queue() {
    let seeded = seed_source("full");
    let mut prefs = BTreeMap::new();
    prefs.insert("theme".to_string(), "dark".to_string());

    // 发布完整备份（携带原片与受管素材）。
    let bundle_dir = seeded.root.join("backup.bundle");
    let published = seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &prefs)
        .unwrap();
    let payload_paths: Vec<&str> = published
        .manifest
        .payload
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert!(
        payload_paths
            .iter()
            .any(|p| p.starts_with("payload/original-")),
        "应携带原片：{payload_paths:?}"
    );
    assert!(
        payload_paths.iter().any(|p| p.starts_with("payload/lut-")),
        "应携带受管 LUT：{payload_paths:?}"
    );
    assert_eq!(published.manifest.missing.len(), 0, "源素材应全部核验");

    // 目标机：全新的数据根，尚未接库。
    let data_b = seeded.root.join("data-b");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let ticket_id = summary.ticket.clone();
    let digest = summary.snapshot_digest.clone();
    assert!(
        summary.checks.iter().any(|(_, check)| matches!(
            check,
            lumicraft_service::backup::bundle::restore::PayloadCheck::Verified { .. }
        )),
        "预检应核验携带载荷"
    );

    // 断开旧原片位置与备份包：确认阶段不得再读来源包或旧路径。
    std::fs::rename(&seeded.group, seeded.root.join("originals-offline")).unwrap();
    std::fs::remove_dir_all(&bundle_dir).unwrap();
    assert!(!seeded.source_a.exists());
    assert!(!seeded.source_b.exists());
    assert!(!bundle_dir.exists());

    let originals_target = seeded.root.join("restored-originals");
    let outcome = service_b
        .bundle_confirm_at(&ticket_id, &digest, Some(&originals_target))
        .unwrap();
    assert_eq!(outcome.migration_batches, 1);
    assert!(outcome.rebound_rows >= 2, "原片绑定应重绑定");
    assert!(
        outcome.published_files >= 2,
        "原片与 LUT 应已发布：{}",
        outcome.published_files
    );

    // V4-02：切库准备记录与归属登记在安装后保留到启动裁决；首次恢复记录经核实的无旧库。
    let prepare_text = std::fs::read_to_string(ws_b.join(".c29-restore/prepare.json")).unwrap();
    assert!(
        prepare_text.contains("\"had_original\":false"),
        "首次恢复应记录经核实的无旧库状态：{prepare_text}"
    );
    let provenance = lumicraft_service::backup::bundle::provenance::read(&ws_b)
        .unwrap()
        .expect("恢复归属记录应保留到启动裁决");
    assert!(provenance.committed);
    assert_eq!(provenance.had_original, Some(false));
    let installed_sha =
        lumicraft_service::backup::file_sha256(&ws_b.join("lumicraft.edits.sqlite3")).unwrap();
    assert_eq!(provenance.candidate_sha, installed_sha);
    assert!(
        provenance.files.iter().any(|file| file.attribution
            == lumicraft_service::backup::bundle::provenance::FileAttribution::CreatedByUs),
        "已发布载荷应补记实际创建归属"
    );

    // 恢复后的原片位于目标目录且摘要一致；旧路径未被写回。
    let restored: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(!restored.is_empty(), "应至少落一份原片：{restored:?}");
    let restored_digests: Vec<String> = restored.iter().map(|p| file_sha(p)).collect();
    assert!(
        restored_digests.contains(&seeded.sha_a),
        "已保存修法的原片应随包恢复到新目录：{restored_digests:?}"
    );
    assert!(!seeded.source_a.exists() && !seeded.source_b.exists());

    // 受管 LUT 素材已落回目标数据根的受管目录。
    let restored_lut = find_lut(&data_b).expect("LUT 应恢复到目标数据根");
    assert!(
        restored_lut.starts_with(&ws_b) || restored_lut.starts_with(&data_b),
        "LUT 应位于目标数据根内"
    );
    assert_eq!(
        file_sha(&restored_lut),
        seeded.lut_digest,
        "恢复的 LUT 规范字节应与内容身份一致"
    );

    // 迁移暂停记录随切换落盘，由新进程（重开）读取核对。
    let service_c = EditorService::new();
    service_c.set_data_root(data_b.clone());
    service_c.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let status = service_c
        .bundle_migration_status()
        .unwrap()
        .expect("恢复后应有迁移暂停记录");
    let batch = status
        .batch("layout", "mix-batch")
        .expect("混合批次应被收集");
    assert!(batch.paused, "迁移队列先暂停");
    let class_of = |id: &str| {
        batch
            .rows
            .iter()
            .find(|row| row.row_id == id)
            .unwrap()
            .class
    };
    assert_eq!(class_of("mix:r1"), MigrationClass::SourceCompleted);
    assert_eq!(class_of("mix:r2"), MigrationClass::VerifiedPublished);
    assert_eq!(class_of("mix:r3"), MigrationClass::NeedsReconcile);
    assert_eq!(class_of("mix:r4"), MigrationClass::Resumable);
    let fresh_row = batch
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r4")
        .unwrap();
    assert!(fresh_row.new_attempt);
    assert!(fresh_row.attempt_id.contains("pub-mig-layout"));

    // 重开后接库：恢复的原片可直接进修图，保存的修法随库恢复。
    service_c.attach_archive(&ws_b).unwrap();
    let restored_a = restored
        .iter()
        .find(|path| file_sha(path) == seeded.sha_a)
        .unwrap()
        .clone();
    service_c
        .open_group_with_source(std::slice::from_ref(&restored_a), OpenSource::Files)
        .unwrap();
    let exposure = service_c
        .document()
        .unwrap()
        .global
        .f32(&lumicraft_core::spec_for_str("exposure.ev").unwrap().key);
    assert!(
        (exposure - 0.45).abs() < 1e-6,
        "修法应随恢复保留：{exposure}"
    );
    let restored_layout = service_c.layout_open(&seeded.asset_id).unwrap();
    let frame_binding = restored_layout
        .document
        .root
        .children
        .iter()
        .find_map(|node| match &node.kind {
            LayoutNodeKind::Frame {
                binding: Some(binding),
                ..
            } => Some(binding.content_id.clone()),
            _ => None,
        })
        .expect("恢复的排版应保留画框来源绑定");
    assert_eq!(frame_binding, seeded.sha_a);
    assert_eq!(restored_layout.revision, seeded.doc_rev);
    assert!(
        restored_layout
            .document
            .root
            .children
            .iter()
            .any(|node| matches!(
                node.kind,
                LayoutNodeKind::Frame {
                    binding: Some(_),
                    ..
                }
            ))
    );

    // 预览/出片在恢复后的原片位置仍可用：先导出一次整幅确认来源断开的原目录不影响。
    let new_out = seeded.root.join("new-out");
    std::fs::create_dir_all(&new_out).unwrap();
    // 新目标已有同名文件：保护既有成片，可续行改用无冲突文件名。
    std::fs::write(new_out.join("续跑.png"), b"existing user file").unwrap();
    let outcome = service_c
        .bundle_migration_confirm("layout", "mix-batch", &new_out)
        .unwrap();
    let mut settled = outcome.settled.clone();
    settled.sort();
    assert_eq!(settled, vec!["mix:r1".to_string(), "mix:r2".to_string()]);
    assert_eq!(outcome.attention, vec!["mix:r3".to_string()]);
    assert!(outcome.failed.is_empty(), "续跑失败: {:?}", outcome.failed);
    assert_eq!(outcome.continued, vec!["mix:r4".to_string()]);
    assert_eq!(
        std::fs::read(new_out.join("续跑.png")).unwrap(),
        b"existing user file",
        "既有同名文件不得被覆盖"
    );
    let new_file = new_out.join("续跑-1.png");
    assert!(new_file.exists(), "可续行应在确认目标后实际写出新文件");
    let image = image::load_from_memory(&std::fs::read(&new_file).unwrap()).unwrap();
    assert_eq!(image.dimensions(), (320, 240));
    assert_eq!(
        std::fs::read(seeded.old_out.join("unsettled.png")).unwrap(),
        seeded.unsettled_bytes,
        "已发布未结算行的原成片保留"
    );

    let ticket = service_c
        .archive()
        .unwrap()
        .load_layout_ticket("mix-batch")
        .unwrap()
        .unwrap();
    let state_of = |id: &str| {
        ticket
            .rows
            .iter()
            .find(|row| row.row_id == id)
            .unwrap()
            .state
    };
    assert_eq!(state_of("mix:r1"), RowState::Published);
    assert_eq!(state_of("mix:r2"), RowState::Published);
    assert_eq!(state_of("mix:r3"), RowState::NeedsReconcile);
    assert_eq!(state_of("mix:r4"), RowState::Published);
    let settled_row = ticket
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r2")
        .unwrap();
    assert_eq!(
        settled_row.bytes,
        Some(seeded.unsettled_bytes.len() as u64),
        "核实发布行补结算为已完成"
    );

    // 确认后状态不再暂停；再次确认被拒。
    let after = service_c.bundle_migration_status().unwrap().unwrap();
    let batch = after.batch("layout", "mix-batch").unwrap();
    assert!(!batch.paused);
    let new_out_canonical = std::fs::canonicalize(&new_out)
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert_eq!(
        batch.target_dir.as_deref(),
        Some(new_out_canonical.as_str())
    );
    assert!(
        service_c
            .bundle_migration_confirm("layout", "mix-batch", &new_out)
            .is_err()
    );
    let _ = (&seeded.source_a, &seeded.source_b, &seeded.asset_id);
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_precheck_binds_saved_position_and_requires_recheck_after_save() {
    use lumicraft_service::backup::bundle::restore::CurrentLibraryState;

    let root = temp_dir("impact");
    let group = root.join("originals");
    std::fs::create_dir_all(&group).unwrap();
    let source = group.join("A-impact.png");
    std::fs::write(&source, png(5)).unwrap();
    let data_a = root.join("data-a");
    let ws_a = data_a.join("workspace");
    std::fs::create_dir_all(&ws_a).unwrap();
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    service_a.attach_archive(&ws_a).unwrap();
    service_a
        .open_group_with_source(std::slice::from_ref(&source), OpenSource::Files)
        .unwrap();
    service_a
        .set_param("exposure.ev", ParamValue::F32(0.2))
        .unwrap();
    service_a.commit().unwrap();
    assert!(matches!(
        service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));

    let bundle_dir = root.join("backup.bundle");
    service_a
        .bundle_publish(&bundle_dir, false, &BTreeMap::new())
        .unwrap();

    // 预检：当前库可读、绑定已保存位置；两边同内容同版本且修订一致。
    let before = service_a.bundle_precheck(&bundle_dir).unwrap();
    assert!(matches!(
        before.current_state,
        CurrentLibraryState::Present(_)
    ));
    assert_eq!(before.impact.changed.len(), 0);
    assert_eq!(before.impact.current_only.len(), 0);
    assert_eq!(before.impact.backup_only.len(), 0);
    assert_eq!(before.impact.same_count, 1);

    // 预检后又保存新修订：确认必须拒绝并要求重新核对。
    service_a
        .set_param("exposure.ev", ParamValue::F32(0.7))
        .unwrap();
    service_a.commit().unwrap();
    assert!(matches!(
        service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let error = service_a
        .bundle_confirm_at(&before.ticket, &before.snapshot_digest, None)
        .err()
        .unwrap();
    assert_eq!(error.stable_code(), "service.backup.stale");

    // 重新预检能看到修订差异，再确认可完成切换。
    let after = service_a.bundle_precheck(&bundle_dir).unwrap();
    assert_eq!(after.impact.changed.len(), 1);
    assert_eq!(after.impact.changed[0].backup.revision, 1);
    assert_eq!(after.impact.changed[0].current.revision, 2);
    assert_eq!(after.impact.current_only.len(), 0);
    let outcome = service_a
        .bundle_confirm_at(&after.ticket, &after.snapshot_digest, None)
        .unwrap();
    assert_eq!(outcome.migration_batches, 0);

    // 确认票过期由恢复票本身拒绝（同一 TTL 检查）。
    let expired = lumicraft_service::backup::bundle::restore::BundleTicket {
        id: "t".into(),
        created_at: 0,
        snapshot_digest: "d".into(),
        staged_snapshot: root.join("none.sqlite3"),
        staged_payload: Vec::new(),
        staged_preferences: None,
        issued_at_ms: 0,
        manifest: lumicraft_service::backup::bundle::package::BundleManifest {
            format: 1,
            created_at: 0,
            snapshot_digest: "d".into(),
            snapshot_bytes: 1,
            db_version: 15,
            payload: Vec::new(),
            external: Vec::new(),
            missing: Vec::new(),
            has_preferences: false,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        },
        current_state: CurrentLibraryState::Absent,
        source_path: root.join("none"),
    };
    assert_eq!(
        lumicraft_service::backup::bundle::restore::consume(Some(&expired), "t", "d")
            .unwrap_err()
            .stage(),
        "ticket_expired"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn bundle_boot_adjudicates_committed_and_refuses_second_process() {
    use lumicraft_service::backup::bundle::restore::CurrentLibraryState;

    let seeded = seed_source("boot-committed");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    assert!(matches!(summary.current_state, CurrentLibraryState::Absent));
    let originals_target = seeded.root.join("boot-restored-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    drop(service_b);

    // 启动裁决在同一把锁内落实提交、清理归属并归档，随后接库。
    let boot = EditorService::new();
    let report = boot.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);
    assert!(report.archive_attached);
    assert!(!ws_b.join(".c29-restore").exists());
    assert!(
        lumicraft_service::backup::bundle::provenance::read(&ws_b)
            .unwrap()
            .is_none()
    );
    assert!(
        std::fs::read_dir(&ws_b)
            .unwrap()
            .flatten()
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with(".c29-restore-settled-")),
        "已落定切库目录应归档"
    );

    // 另一进程在持锁期间被明确拒绝，且不改动档库字节。
    let db = ws_b.join("lumicraft.edits.sqlite3");
    let before = std::fs::read(&db).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args(["boot", data_b.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success(), "第二进程不应拿到可写档库");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("blocked service.archive.busy"), "{text}");
    assert_eq!(std::fs::read(&db).unwrap(), before, "被拒进程不得改动档库");

    boot.close_archive().unwrap();
    drop(boot);
    // 持锁方释放后，另一进程可正常裁决并接库。
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args(["boot", data_b.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("attached"));
    let _ = seeded.service_a;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_confirm_aborts_before_install_and_restores_service() {
    use lumicraft_service::backup::bundle::restore::{RestoreBreakpoint, RestoreHooks};

    let seeded = seed_source("abort");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let originals_target = seeded.root.join("abort-originals");
    let ws_a = seeded.data_a.join("workspace");
    let cases = [
        (
            RestoreBreakpoint::AfterPrepare,
            "service.fault.restore.after_prepare",
        ),
        (
            RestoreBreakpoint::AfterProvenance,
            "service.fault.restore.after_provenance",
        ),
        (
            RestoreBreakpoint::AfterPublishBeforeAttribution,
            "service.fault.restore.after_publish",
        ),
    ];
    for (index, (point, code)) in cases.iter().enumerate() {
        seeded.service_a.set_restore_hooks_for_test(RestoreHooks {
            break_at: None,
            fail_at: Some(*point),
        });
        let summary = seeded.service_a.bundle_precheck(&bundle_dir).unwrap();
        let error = seeded
            .service_a
            .bundle_confirm_at(
                &summary.ticket,
                &summary.snapshot_digest,
                Some(&originals_target),
            )
            .err()
            .unwrap();
        assert_eq!(error.stable_code(), *code);
        // 失败中止：活动切库记录与归属记录撤走，已发布载荷回收，旧服务仍可保存。
        assert!(
            !ws_a.join(".c29-restore").exists(),
            "中止后活动切库记录应撤走"
        );
        assert!(!ws_a.join(".v326-restore-provenance.json").exists());
        let leftovers: Vec<PathBuf> = std::fs::read_dir(&originals_target)
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "失败载荷应已回收：{leftovers:?}");
        let step = f32::from(u8::try_from(index).unwrap_or(0));
        seeded
            .service_a
            .set_param("exposure.ev", ParamValue::F32(0.2 + step * 0.1))
            .unwrap();
        seeded.service_a.commit().unwrap();
        assert!(
            matches!(
                seeded.service_a.flush_saves(Duration::from_secs(5)),
                SaveState::Saved { .. }
            ),
            "中止后旧服务应继续可写"
        );
    }
    // 撤掉故障注入后重新预检并确认成功。
    seeded
        .service_a
        .set_restore_hooks_for_test(RestoreHooks::default());
    let summary = seeded.service_a.bundle_precheck(&bundle_dir).unwrap();
    let outcome = seeded
        .service_a
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    assert!(outcome.published_files >= 1);
    assert!(
        std::fs::read_dir(&originals_target)
            .unwrap()
            .flatten()
            .count()
            >= 1
    );
    // 旧库身份取自排空与 checkpoint 之后：已验回退件包含最后一次保存（rev 4）。
    let restore_dir = ws_a.join(".c29-restore");
    let original = restore_dir.join("original.sqlite3");
    let conn = rusqlite::Connection::open(&original).unwrap();
    let max_rev: i64 = conn
        .query_row("SELECT MAX(revision) FROM photo_edit", [], |row| row.get(0))
        .unwrap();
    assert_eq!(max_rev, 4, "排空后的最后一版应进入已验回退件");
    let original_sha = lumicraft_service::backup::file_sha256(&original).unwrap();
    let prepare_text = std::fs::read_to_string(restore_dir.join("prepare.json")).unwrap();
    assert!(
        prepare_text.contains(&original_sha),
        "准备记录应绑定排空后的旧库身份：{prepare_text}"
    );
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_confirm_pending_after_install_is_adjudicated_on_boot() {
    use lumicraft_service::backup::bundle::restore::{
        CurrentLibraryState, RestoreBreakpoint, RestoreHooks,
    };

    for (tag, point, code) in [
        (
            "after-install",
            RestoreBreakpoint::AfterInstall,
            "service.fault.restore.after_install",
        ),
        (
            "after-commit",
            RestoreBreakpoint::AfterCommit,
            "service.fault.restore.after_commit",
        ),
    ] {
        let seeded = seed_source(tag);
        let bundle_dir = seeded.root.join("backup.bundle");
        seeded
            .service_a
            .bundle_publish(&bundle_dir, true, &BTreeMap::new())
            .unwrap();
        // 发布后本地又保存一版：候选仍是快照值 0.45。
        seeded
            .service_a
            .set_param("exposure.ev", ParamValue::F32(0.9))
            .unwrap();
        seeded.service_a.commit().unwrap();
        assert!(matches!(
            seeded.service_a.flush_saves(Duration::from_secs(5)),
            SaveState::Saved { .. }
        ));
        let originals_target = seeded.root.join(format!("{tag}-originals"));
        seeded.service_a.set_restore_hooks_for_test(RestoreHooks {
            break_at: None,
            fail_at: Some(point),
        });
        let summary = seeded.service_a.bundle_precheck(&bundle_dir).unwrap();
        assert!(matches!(
            summary.current_state,
            CurrentLibraryState::Present(_)
        ));
        assert_eq!(summary.impact.changed.len(), 1);
        let error = seeded
            .service_a
            .bundle_confirm_at(
                &summary.ticket,
                &summary.snapshot_digest,
                Some(&originals_target),
            )
            .err()
            .unwrap();
        assert_eq!(error.stable_code(), code);
        assert!(
            !seeded.service_a.archive_attached(),
            "安装后未决时不再接旧库"
        );
        // 门槛保持：写操作被拒直到裁决完成。
        assert!(
            seeded
                .service_a
                .set_param("exposure.ev", ParamValue::F32(0.2))
                .and_then(|()| seeded.service_a.commit())
                .is_err(),
            "未决期间应继续阻写"
        );
        let ws_a = seeded.data_a.join("workspace");
        assert!(ws_a.join(".c29-restore").exists(), "切库记录保留供裁决");

        // 同进程重试（重新检查）：按已提交结果接续已验候选并完成归档。
        let report = seeded.service_a.boot_and_attach(&seeded.data_a).unwrap();
        assert!(report.recovered);
        assert!(report.archive_attached);
        assert!(!ws_a.join(".c29-restore").exists());
        assert!(
            lumicraft_service::backup::bundle::provenance::read(&ws_a)
                .unwrap()
                .is_none()
        );
        let restored: Vec<PathBuf> = std::fs::read_dir(&originals_target)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        let restored_a = restored
            .iter()
            .find(|path| file_sha(path) == seeded.sha_a)
            .expect("原片应已恢复")
            .clone();
        seeded
            .service_a
            .open_group_with_source(std::slice::from_ref(&restored_a), OpenSource::Files)
            .unwrap();
        let key = lumicraft_core::spec_for_str("exposure.ev")
            .unwrap()
            .key
            .clone();
        let exposure = seeded.service_a.document().unwrap().global.f32(&key);
        assert!(
            (exposure - 0.45).abs() < 1e-6,
            "应接续已验候选（快照值 0.45），实际 {exposure}"
        );
        seeded.service_a.close_archive().unwrap();
        let _ = &seeded.asset_id;
        std::fs::remove_dir_all(&seeded.root).ok();
    }
}

#[test]
fn bundle_child_crash_after_provenance_keeps_old_library_without_payload() {
    use lumicraft_service::backup::bundle::provenance::FileAttribution;

    let seeded = seed_source("crash-prov");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    // 发布后再保存一版，供裁决后辨认旧库。
    seeded
        .service_a
        .set_param("exposure.ev", ParamValue::F32(0.9))
        .unwrap();
    seeded.service_a.commit().unwrap();
    assert!(matches!(
        seeded.service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    // 关闭旧服务释放工作区锁，交给子进程执行恢复并在归属登记后强杀。
    seeded.service_a.close_archive().unwrap();
    let originals_target = seeded.root.join("crash-originals");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args([
            "restore",
            seeded.data_a.to_str().unwrap(),
            bundle_dir.to_str().unwrap(),
            originals_target.to_str().unwrap(),
            "after-provenance",
        ])
        .status()
        .unwrap();
    assert!(!status.success(), "子进程应在归属登记后中断退出");
    let ws_a = seeded.data_a.join("workspace");
    // 切库准备记录与归属登记先于任何载荷发布。
    assert!(ws_a.join(".c29-restore/prepare.json").exists());
    let provenance = lumicraft_service::backup::bundle::provenance::read(&ws_a)
        .unwrap()
        .expect("归属记录应先于发布");
    assert!(!provenance.committed);
    assert!(provenance.files.iter().all(|file| {
        matches!(
            file.attribution,
            FileAttribution::Planned | FileAttribution::Reused
        )
    }));
    let published: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    assert!(
        published.is_empty(),
        "归属登记后、发布前中断不应出现载荷：{published:?}"
    );

    // 启动裁决：未提交且旧库可核实 → 继续旧库，计划项保留原样并清理记录与切库目录。
    let boot = EditorService::new();
    let report = boot.boot_and_attach(&seeded.data_a).unwrap();
    assert!(report.recovered);
    assert!(report.archive_attached);
    assert!(!ws_a.join(".c29-restore").exists());
    assert!(!ws_a.join(".v326-restore-provenance.json").exists());
    assert_eq!(published.len(), 0);
    boot.open_group_with_source(std::slice::from_ref(&seeded.source_a), OpenSource::Files)
        .unwrap();
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let exposure = boot.document().unwrap().global.f32(&key);
    assert!(
        (exposure - 0.9).abs() < 1e-6,
        "应继续旧库（本地保存的 0.9），实际 {exposure}"
    );
    drop(boot);
    let _ = (&seeded.source_b, &seeded.asset_id);
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_child_crash_after_publish_keeps_unattributed_files_on_rollback() {
    use lumicraft_service::backup::bundle::provenance::{FileAttribution, read};

    let seeded = seed_source("crash-publish");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    seeded
        .service_a
        .set_param("exposure.ev", ParamValue::F32(0.9))
        .unwrap();
    seeded.service_a.commit().unwrap();
    assert!(matches!(
        seeded.service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    seeded.service_a.close_archive().unwrap();
    let originals_target = seeded.root.join("crash-publish-originals");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args([
            "restore",
            seeded.data_a.to_str().unwrap(),
            bundle_dir.to_str().unwrap(),
            originals_target.to_str().unwrap(),
            "after-publish",
        ])
        .status()
        .unwrap();
    assert!(!status.success(), "子进程应在发布后、归属落盘前中断");
    let ws_a = seeded.data_a.join("workspace");
    let provenance = read(&ws_a).unwrap().expect("归属记录应保留");
    assert!(!provenance.committed);
    assert!(
        provenance.files.iter().any(|file| {
            file.attribution == FileAttribution::Planned
                && seeded.sha_a.eq_ignore_ascii_case(&file.sha256)
        }),
        "已发布但未落盘归属的文件仍应记为计划项"
    );
    let published: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert!(
        published.iter().any(|path| file_sha(path) == seeded.sha_a),
        "载荷应已可见"
    );

    // 回退裁决：计划项无法证明由本次创建 → 保留文件，旧库继续。
    let boot = EditorService::new();
    let report = boot.boot_and_attach(&seeded.data_a).unwrap();
    assert!(report.recovered);
    assert!(report.archive_attached);
    assert!(!ws_a.join(".v326-restore-provenance.json").exists());
    let after: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert!(
        after.iter().any(|path| file_sha(path) == seeded.sha_a),
        "归属未落盘的计划项文件回退时保留原样"
    );
    boot.open_group_with_source(std::slice::from_ref(&seeded.source_a), OpenSource::Files)
        .unwrap();
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let exposure = boot.document().unwrap().global.f32(&key);
    assert!((exposure - 0.9).abs() < 1e-6, "应继续旧库：{exposure}");
    boot.close_archive().unwrap();
    let _ = &seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_child_crash_after_install_and_commit_adjudicate_committed() {
    for (tag, point, expect_commit_record) in [
        ("crash-install", "after-install", true),
        ("crash-commit", "after-commit", false),
    ] {
        let seeded = seed_source(tag);
        let bundle_dir = seeded.root.join("backup.bundle");
        seeded
            .service_a
            .bundle_publish(&bundle_dir, true, &BTreeMap::new())
            .unwrap();
        seeded
            .service_a
            .set_param("exposure.ev", ParamValue::F32(0.9))
            .unwrap();
        seeded.service_a.commit().unwrap();
        assert!(matches!(
            seeded.service_a.flush_saves(Duration::from_secs(5)),
            SaveState::Saved { .. }
        ));
        seeded.service_a.close_archive().unwrap();
        let originals_target = seeded.root.join(format!("{tag}-originals"));
        let status = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
            .args([
                "restore",
                seeded.data_a.to_str().unwrap(),
                bundle_dir.to_str().unwrap(),
                originals_target.to_str().unwrap(),
                point,
            ])
            .status()
            .unwrap();
        assert!(!status.success(), "{point} 子进程应中断退出");
        let ws_a = seeded.data_a.join("workspace");
        assert!(ws_a.join(".c29-restore").exists(), "切库记录应保留");
        if expect_commit_record {
            // 安装后、提交收尾前：提交决定可见但完成记录未写。
            assert!(ws_a.join(".c29-restore/commit.json").exists());
            assert!(!ws_a.join(".c29-restore/done.json").exists());
        } else {
            assert!(ws_a.join(".c29-restore/done.json").exists());
        }

        // 启动裁决落实已提交候选：保留发布载荷、清除归属并归档。
        let boot = EditorService::new();
        let report = boot.boot_and_attach(&seeded.data_a).unwrap();
        assert!(report.recovered, "{point} 应落实提交");
        assert!(report.archive_attached);
        assert!(!ws_a.join(".c29-restore").exists());
        assert!(
            lumicraft_service::backup::bundle::provenance::read(&ws_a)
                .unwrap()
                .is_none()
        );
        let restored: Vec<PathBuf> = std::fs::read_dir(&originals_target)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        let restored_a = restored
            .iter()
            .find(|path| file_sha(path) == seeded.sha_a)
            .expect("已发布载荷应保留")
            .clone();
        boot.open_group_with_source(std::slice::from_ref(&restored_a), OpenSource::Files)
            .unwrap();
        let key = lumicraft_core::spec_for_str("exposure.ev")
            .unwrap()
            .key
            .clone();
        let exposure = boot.document().unwrap().global.f32(&key);
        assert!(
            (exposure - 0.45).abs() < 1e-6,
            "{point} 应接续已验候选（快照值 0.45），实际 {exposure}"
        );
        boot.close_archive().unwrap();
        let _ = &seeded.asset_id;
        std::fs::remove_dir_all(&seeded.root).ok();
    }
}

#[test]
fn bundle_rollback_offline_volume_blocks_and_recheck_resolves() {
    let seeded = seed_source("offline-volume");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    seeded
        .service_a
        .set_param("exposure.ev", ParamValue::F32(0.9))
        .unwrap();
    seeded.service_a.commit().unwrap();
    assert!(matches!(
        seeded.service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    seeded.service_a.close_archive().unwrap();
    let volume = seeded.root.join("volume");
    std::fs::create_dir_all(&volume).unwrap();
    let originals_target = volume.join("originals");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args([
            "restore",
            seeded.data_a.to_str().unwrap(),
            bundle_dir.to_str().unwrap(),
            originals_target.to_str().unwrap(),
            "after-provenance",
        ])
        .status()
        .unwrap();
    assert!(!status.success());
    let ws_a = seeded.data_a.join("workspace");
    let db = ws_a.join("lumicraft.edits.sqlite3");
    let db_before = std::fs::read(&db).unwrap();
    let provenance_path = ws_a.join(".v326-restore-provenance.json");
    let provenance_before = std::fs::read(&provenance_path).unwrap();

    // 卷离线（挂载目录移走）：保留双方与活动记录，不接库、不清理。
    let offline = volume.join("originals-offline");
    std::fs::rename(&originals_target, &offline).unwrap();
    let boot = EditorService::new();
    let error = boot.boot_and_attach(&seeded.data_a).unwrap_err();
    assert_eq!(error.stable_code(), "service.backup.undecidable");
    assert!(!boot.archive_attached());
    let block = boot.boot_block().expect("应记录受阻详情");
    assert_eq!(block.code, "volume_unavailable");
    assert!(
        block
            .locations
            .iter()
            .any(|location| location.contains("originals")),
        "受阻位置应包含离线目标：{:?}",
        block.locations
    );
    assert!(ws_a.join(".c29-restore").exists());
    assert_eq!(std::fs::read(&db).unwrap(), db_before, "受阻时不改档库");
    assert_eq!(
        std::fs::read(&provenance_path).unwrap(),
        provenance_before,
        "受阻时保留归属记录"
    );
    assert!(offline.exists(), "已发布文件保持原样");
    assert_eq!(
        std::fs::read_dir(&offline).unwrap().flatten().count(),
        0,
        "发布前中断没有产生载荷"
    );

    // 卷恢复后「重新检查」走同一裁决：回退旧库并归档清理。
    std::fs::rename(&offline, &originals_target).unwrap();
    let report = boot.boot_and_attach(&seeded.data_a).unwrap();
    assert!(report.recovered);
    assert!(report.archive_attached);
    assert!(boot.boot_block().is_none());
    assert!(!ws_a.join(".c29-restore").exists());
    assert!(!provenance_path.exists());
    boot.open_group_with_source(std::slice::from_ref(&seeded.source_a), OpenSource::Files)
        .unwrap();
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let exposure = boot.document().unwrap().global.f32(&key);
    assert!((exposure - 0.9).abs() < 1e-6, "应继续旧库：{exposure}");
    boot.close_archive().unwrap();
    let _ = &seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_rollback_cleanup_failure_keeps_pending_record_and_rechecks() {
    use std::os::unix::fs::PermissionsExt as _;

    use lumicraft_service::backup::bundle::provenance::{
        FileAttribution, read, write as write_provenance,
    };

    let seeded = seed_source("cleanup-pending");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    seeded
        .service_a
        .set_param("exposure.ev", ParamValue::F32(0.9))
        .unwrap();
    seeded.service_a.commit().unwrap();
    assert!(matches!(
        seeded.service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    seeded.service_a.close_archive().unwrap();
    let originals_target = seeded.root.join("cleanup-originals");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args([
            "restore",
            seeded.data_a.to_str().unwrap(),
            bundle_dir.to_str().unwrap(),
            originals_target.to_str().unwrap(),
            "after-publish",
        ])
        .status()
        .unwrap();
    assert!(!status.success());
    let ws_a = seeded.data_a.join("workspace");
    let provenance_path = ws_a.join(".v326-restore-provenance.json");
    let published: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let created = published
        .iter()
        .find(|path| file_sha(path) == seeded.sha_a)
        .expect("应已发布原片")
        .clone();
    // 模拟发布成功并已补记创建归属（归属记录标 CreatedByUs）。
    let mut record = read(&ws_a).unwrap().unwrap();
    let created_text = std::fs::canonicalize(&created)
        .unwrap()
        .to_string_lossy()
        .to_string();
    for file in &mut record.files {
        if file.path == created_text {
            file.attribution = FileAttribution::CreatedByUs;
        }
    }
    write_provenance(&ws_a, &record).unwrap();

    // 清理暂时失败（目录只读）：回退旧库成功，但待办与证据保留供复查。
    std::fs::set_permissions(&originals_target, std::fs::Permissions::from_mode(0o555)).unwrap();
    let boot = EditorService::new();
    let report = boot.boot_and_attach(&seeded.data_a).unwrap();
    assert!(report.recovered);
    assert!(report.archive_attached, "回退已验证成功可接回旧库");
    let pending = read(&ws_a).unwrap().expect("清理待办记录应保留");
    assert!(pending.cleanup_pending);
    assert!(
        pending.files.iter().any(|file| file.path == created_text),
        "剩余待办应保留证据"
    );
    assert!(
        ws_a.join(".c29-restore").exists(),
        "切库记录待清理完成后归档"
    );
    assert!(created.exists(), "清理失败的文件保持原样");
    boot.close_archive().unwrap();

    // 恢复目录权限后重新检查：清掉待办、归档并由旧库接回。
    std::fs::set_permissions(&originals_target, std::fs::Permissions::from_mode(0o755)).unwrap();
    let boot2 = EditorService::new();
    let report = boot2.boot_and_attach(&seeded.data_a).unwrap();
    assert!(report.recovered);
    assert!(report.archive_attached);
    assert!(!ws_a.join(".c29-restore").exists());
    assert!(!provenance_path.exists());
    assert!(!created.exists(), "待办清理应回收本次创建且未改动的文件");
    boot2
        .open_group_with_source(std::slice::from_ref(&seeded.source_a), OpenSource::Files)
        .unwrap();
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let exposure = boot2.document().unwrap().global.f32(&key);
    assert!((exposure - 0.9).abs() < 1e-6, "应继续旧库：{exposure}");
    boot2.close_archive().unwrap();
    let _ = &seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_adjudicate_blocked_blocks_new_precheck_and_keeps_records() {
    use lumicraft_service::backup::bundle::provenance::{read, write as write_provenance};

    let seeded = seed_source("blocked-reselect");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    seeded.service_a.close_archive().unwrap();
    let originals_target = seeded.root.join("blocked-originals");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_bundle_child"))
        .args([
            "restore",
            seeded.data_a.to_str().unwrap(),
            bundle_dir.to_str().unwrap(),
            originals_target.to_str().unwrap(),
            "after-provenance",
        ])
        .status()
        .unwrap();
    assert!(!status.success());
    let ws_a = seeded.data_a.join("workspace");
    let db = ws_a.join("lumicraft.edits.sqlite3");
    let db_before = std::fs::read(&db).unwrap();
    // 制造记录冲突：归属记录的候选身份无法与准备记录对应。
    let mut record = read(&ws_a).unwrap().unwrap();
    record.candidate_sha = "deadbeef".repeat(8);
    write_provenance(&ws_a, &record).unwrap();
    let provenance_before = std::fs::read(ws_a.join(".v326-restore-provenance.json")).unwrap();

    // 归属未明时重新选择备份：先走同一裁决，受阻则不覆盖活动记录。
    let retry = EditorService::new();
    retry.set_data_root(seeded.data_a.clone());
    let error = retry.bundle_precheck(&bundle_dir).unwrap_err();
    assert_eq!(error.stable_code(), "service.backup.undecidable");
    let block = retry.boot_block().expect("应记录受阻详情");
    assert_eq!(block.code, "record_conflict");
    assert!(ws_a.join(".c29-restore").exists(), "切库记录保留");
    assert_eq!(
        std::fs::read(ws_a.join(".v326-restore-provenance.json")).unwrap(),
        provenance_before,
        "活动归属记录保留"
    );
    assert_eq!(std::fs::read(&db).unwrap(), db_before, "档库字节不变");

    // 冲突消除后同进程重新选择备份：先裁决回退并归档，再正常预检。
    let mut fixed = read(&ws_a).unwrap().unwrap();
    fixed.candidate_sha.clone_from(&record.candidate_sha);
    // 原记录的真实候选身份来自准备记录。
    let plan = lumicraft_service::backup::switch::plan_from_prepare(&ws_a).unwrap();
    fixed.candidate_sha = plan.candidate_sha.clone();
    write_provenance(&ws_a, &fixed).unwrap();
    let summary = retry.bundle_precheck(&bundle_dir).unwrap();
    assert!(retry.boot_block().is_none());
    assert!(
        !ws_a.join(".c29-restore").exists(),
        "核对成功后才归档切库记录"
    );
    assert!(!ws_a.join(".v326-restore-provenance.json").exists());
    assert_eq!(std::fs::read(&db).unwrap(), db_before, "回退后旧库保持原样");
    assert_eq!(summary.impact.same_count, 1);
    let _ = &seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "打包、恢复、旧包兼容、离线续修与主动启用串联一条外部服务状态用例"
)]
fn bundle_publish_and_restore_strip_external_service_state() {
    use lumicraft_service::generative::{CredentialStore as _, MemoryCredentialStore};

    let root = temp_dir("service-state");
    let group = root.join("originals");
    std::fs::create_dir_all(&group).unwrap();
    let src = group.join("gen-source.png");
    let photo = image::RgbaImage::from_fn(64, 64, |_, _| image::Rgba([60, 90, 120, 255]));
    std::fs::write(&src, encode_rgba_png(&photo)).unwrap();
    let source_sha = file_sha(&src);

    // 源机：启用外部服务、保存凭据并采用一个生成补片。
    let data_a = root.join("data-a");
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    let store_a = std::sync::Arc::new(MemoryCredentialStore::new());
    service_a.set_generative_credential_store(store_a.clone());
    let transport_a = std::sync::Arc::new(CountingTransport::new(1024, 1024));
    service_a.set_generative_transport(transport_a.clone());
    service_a.attach_archive(&data_a.join("workspace")).unwrap();
    service_a.open_group(std::slice::from_ref(&src)).unwrap();
    service_a.generative_set_enabled(true).unwrap();
    let secret_a = format!("sk-proj-{}", "a".repeat(32));
    service_a.generative_set_credential(&secret_a).unwrap();
    let view = service_a
        .generative_draft_prepare(erase_input(64, 64))
        .unwrap();
    service_a
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_generative_candidate(&service_a, view.draft_id);
    service_a
        .generative_adopt_patch_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap();
    service_a.commit().unwrap();
    assert!(matches!(
        service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    assert_eq!(transport_a.calls(), 1);
    assert_eq!(
        service_a
            .document()
            .unwrap()
            .generative
            .as_ref()
            .map_or(0, |segment| segment.patches.len()),
        1
    );

    // 发布完整备份：清单与摘要生成前清理私有快照；偏好白名单丢弃服务键与密钥。
    let bundle_dir = root.join("backup.bundle");
    let mut prefs = BTreeMap::new();
    prefs.insert("serviceEnabled".to_string(), "true".to_string());
    prefs.insert("apiKey".to_string(), secret_a.clone());
    prefs.insert("theme".to_string(), "dark".to_string());
    service_a.bundle_publish(&bundle_dir, true, &prefs).unwrap();
    {
        let snapshot = rusqlite::Connection::open_with_flags(
            bundle_dir.join("snapshot.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let enabled: i64 = snapshot
            .query_row(
                "SELECT enabled FROM generative_config WHERE service = 'openai'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(enabled, 0, "新包快照不得携带原机服务启用状态");
    }
    let source_cfg = service_a
        .archive()
        .unwrap()
        .generative_config("openai")
        .unwrap()
        .unwrap();
    assert!(source_cfg.enabled, "源活动库的配置应原样保留");
    assert!(
        !bundle_contains_secret(&bundle_dir, secret_a.as_bytes()),
        "密钥不得进入完整备份"
    );
    let prefs_text = std::fs::read_to_string(bundle_dir.join("preferences.json")).unwrap();
    assert!(
        !prefs_text.contains("apiKey") && !prefs_text.contains("serviceEnabled"),
        "服务键与密钥不得进入偏好：{prefs_text}"
    );
    assert!(prefs_text.contains("dark"));

    // 目标机：已有本机钥匙串凭据与计数传输；恢复后默认停用、凭据保留。
    let data_b = root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let store_b = std::sync::Arc::new(MemoryCredentialStore::new());
    let secret_b = format!("sk-proj-{}", "b".repeat(32));
    store_b.save(&secret_b).unwrap();
    service_b.set_generative_credential_store(store_b.clone());
    let transport_b = std::sync::Arc::new(CountingTransport::new(1024, 1024));
    service_b.set_generative_transport(transport_b.clone());
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = root.join("restored-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    let report = service_b.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);
    let prefs_view = service_b.generative_preferences().unwrap();
    assert!(!prefs_view.enabled, "恢复后外部服务默认停用");
    assert!(prefs_view.configured, "目标机钥匙串凭据保留");
    assert_eq!(store_b.secret().as_deref(), Some(secret_b.as_str()));
    assert!(
        prefs_view
            .operations
            .iter()
            .all(|op| !op.available && op.reason == Some("disabled")),
        "停用后各操作不可用"
    );
    assert_eq!(
        service_b.generative_confirmation_epoch().unwrap(),
        0,
        "恢复后使用新的确认代次"
    );
    assert_eq!(transport_b.calls(), 0, "启动与停用状态不发起请求");

    // 停用状态下准备发送被拒，且不触碰凭据与传输。
    let calls_before_draft = store_b.calls();
    let denied = service_b
        .generative_draft_prepare(erase_input(64, 64))
        .err()
        .unwrap();
    assert_eq!(denied.stable_code(), "service.generative.disabled");
    assert_eq!(store_b.calls(), calls_before_draft);
    assert_eq!(transport_b.calls(), 0);

    // 打开恢复的原片：已采用对象可离线续修与出片（无需外部服务）。
    let restored_src = std::fs::read_dir(&originals_target)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| file_sha(path) == source_sha)
        .expect("原片应已恢复");
    service_b
        .open_group(std::slice::from_ref(&restored_src))
        .unwrap();
    assert_eq!(
        service_b
            .document()
            .unwrap()
            .generative
            .as_ref()
            .map_or(0, |segment| segment.patches.len()),
        1,
        "已采用补片应随库恢复"
    );
    let preview = service_b.export_preview(true).unwrap();
    assert_pixel_reddish(&preview.rgba, preview.width, 30, 30);
    let export_dir = root.join("export-offline");
    std::fs::create_dir_all(&export_dir).unwrap();
    let _batch = export_current_png(&service_b, &export_dir);
    let exported: Vec<PathBuf> = std::fs::read_dir(&export_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
        .collect();
    assert_eq!(exported.len(), 1, "离线应能完成出片");
    let decoded = image::load_from_memory(&std::fs::read(&exported[0]).unwrap())
        .unwrap()
        .to_rgba8();
    assert_pixel_reddish(decoded.as_raw(), decoded.width(), 30, 30);
    assert_eq!(transport_b.calls(), 0, "离线续修与出片不调用外部服务");

    // 用户主动启用后，实际发送仍逐次确认并调用传输。
    let enabled_view = service_b.generative_set_enabled(true).unwrap();
    assert!(enabled_view.enabled);
    assert!(
        enabled_view.operations.iter().all(|op| op.available),
        "主动启用且本机凭据存在后操作可用"
    );
    let view = service_b
        .generative_draft_prepare(erase_input(64, 64))
        .unwrap();
    service_b
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while transport_b.calls() == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(transport_b.calls(), 1, "主动启用后确认发送才调用外部传输");
    service_b.close_archive().unwrap();
    service_a.close_archive().unwrap();

    // 旧包兼容：快照仍带启用设置时，恢复候选同样清理后接通。
    let old_bundle = root.join("old.bundle");
    copy_dir_all(&bundle_dir, &old_bundle).unwrap();
    let old_snapshot = old_bundle.join("snapshot.sqlite3");
    {
        let conn = rusqlite::Connection::open(&old_snapshot).unwrap();
        conn.execute("UPDATE generative_config SET enabled = 1", [])
            .unwrap();
    }
    let digest = file_sha(&old_snapshot);
    let bytes = std::fs::metadata(&old_snapshot).unwrap().len();
    let manifest_path = old_bundle.join("manifest.json");
    let mut manifest = lumicraft_service::backup::bundle::package::BundleManifest::from_json(
        &std::fs::read_to_string(&manifest_path).unwrap(),
    )
    .unwrap();
    manifest.snapshot_digest = digest.clone();
    manifest.snapshot_bytes = bytes;
    std::fs::write(&manifest_path, manifest.to_json().unwrap()).unwrap();
    let data_c = root.join("data-c");
    let service_c = EditorService::new();
    service_c.set_data_root(data_c.clone());
    service_c.set_generative_credential_store(std::sync::Arc::new(MemoryCredentialStore::new()));
    let old_summary = service_c.bundle_precheck(&old_bundle).unwrap();
    let old_originals = root.join("old-originals");
    service_c
        .bundle_confirm_at(
            &old_summary.ticket,
            &old_summary.snapshot_digest,
            Some(&old_originals),
        )
        .unwrap();
    service_c.boot_and_attach(&data_c).unwrap();
    let old_prefs = service_c.generative_preferences().unwrap();
    assert!(!old_prefs.enabled, "带启用设置的旧包恢复后也必须停用");
    service_c.close_archive().unwrap();

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn restore_accepts_v15_old_package_and_upgrades_candidate() {
    let seeded = seed_source("old-pkg");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let old_bundle = seeded.root.join("old.bundle");
    copy_dir_all(&bundle_dir, &old_bundle).unwrap();
    let old_snapshot = old_bundle.join("snapshot.sqlite3");
    {
        let conn = rusqlite::Connection::open(&old_snapshot).unwrap();
        conn.execute_batch(
            "DROP TABLE queue_migration_row;
             DROP TABLE queue_migration_batch;
             DROP TABLE queue_migration_import;
             DROP TABLE restore_identity;
             DROP TABLE resource_hidden;
             DROP TABLE watermark_resource;
             DROP TABLE photo_set;
             DROP TABLE photo_set_member;
             DROP TABLE archive_instance;
             DROP TABLE selective_restore_receipt;
             CREATE TABLE photo_set (set_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1, per_page INTEGER NOT NULL DEFAULT 9, aspect_mode TEXT NOT NULL DEFAULT 'original', target_ratio TEXT NOT NULL DEFAULT '1:1', last_member_id TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE photo_set_member (set_id TEXT NOT NULL, member_id TEXT NOT NULL, ordinal INTEGER NOT NULL, path_bytes BLOB NOT NULL, expected_sha256 TEXT, display_name TEXT NOT NULL, variant_id TEXT NOT NULL DEFAULT '', rel_path BLOB, PRIMARY KEY (set_id, member_id));
             CREATE INDEX photo_set_member_order ON photo_set_member (set_id, ordinal);
             CREATE INDEX photo_set_member_path ON photo_set_member (path_bytes);
             CREATE INDEX photo_set_member_variant ON photo_set_member (set_id, variant_id);
             INSERT INTO photo_set
                 (set_id, display_name, revision, per_page, aspect_mode, target_ratio,
                  last_member_id, created_at, updated_at)
             VALUES ('set-old-pkg', '旧包组图', 2, 9, 'original', '1:1', 'm-old', 100, 100);
             INSERT INTO photo_set_member
                 (set_id, member_id, ordinal, path_bytes, expected_sha256, display_name,
                  variant_id, rel_path)
             VALUES ('set-old-pkg', 'm-old', 0, CAST('/tmp/old-pkg.png' AS BLOB),
                     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                     'old-pkg.png', '', NULL);
             PRAGMA user_version = 15;",
        )
        .unwrap();
    }
    let digest = file_sha(&old_snapshot);
    let bytes = std::fs::metadata(&old_snapshot).unwrap().len();
    let manifest_path = old_bundle.join("manifest.json");
    let mut manifest = lumicraft_service::backup::bundle::package::BundleManifest::from_json(
        &std::fs::read_to_string(&manifest_path).unwrap(),
    )
    .unwrap();
    manifest.snapshot_digest = digest.clone();
    manifest.snapshot_bytes = bytes;
    manifest.db_version = 15;
    std::fs::write(&manifest_path, manifest.to_json().unwrap()).unwrap();

    // v15 旧包仍可只读预检（只读视图里看到该版本能核实的覆盖范围）。
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let summary = service_b.bundle_precheck(&old_bundle).unwrap();
    assert_eq!(summary.db_version, 15);
    assert_eq!(summary.impact.same_count, 0);
    assert!(summary.source_count >= 1);

    // 私有候选升级到当前结构后接通：迁移状态与数据同时可用。
    let originals_target = seeded.root.join("old-pkg-originals");
    let outcome = service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    assert_eq!(outcome.migration_batches, 1);
    let report = service_b.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);
    let state = service_b.archive().unwrap().migration_state().unwrap();
    assert_eq!(state.restore_op_id.as_deref(), Some(outcome.op_id.as_str()));
    let batch = state
        .batch("layout", "mix-batch")
        .expect("旧包队列应重建暂停");
    assert!(batch.paused);
    assert_eq!(batch.target_dir, None);
    let restored: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let restored_a = restored
        .iter()
        .find(|path| file_sha(path) == seeded.sha_a)
        .expect("旧包原片应已恢复")
        .clone();
    service_b
        .open_group_with_source(std::slice::from_ref(&restored_a), OpenSource::Files)
        .unwrap();
    let key = lumicraft_core::spec_for_str("exposure.ev")
        .unwrap()
        .key
        .clone();
    let exposure = service_b.document().unwrap().global.f32(&key);
    assert!(
        (exposure - 0.45).abs() < 1e-6,
        "旧包编辑应随恢复保留：{exposure}"
    );
    let conn =
        rusqlite::Connection::open(data_b.join("workspace/lumicraft.edits.sqlite3")).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(
        version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION,
        "恢复后档库为当前结构"
    );
    let restored_set = service_b
        .archive()
        .unwrap()
        .load_photo_set("set-old-pkg")
        .unwrap()
        .expect("旧包组图应保留");
    assert_eq!(restored_set.display_name, "旧包组图");
    assert_eq!(restored_set.revision, 2);
    assert_eq!(
        restored_set.layout.preview_mode, "pages",
        "旧包组图缺省既有分页"
    );
    assert!(
        restored_set.members[0].preview_center.is_none(),
        "旧包取景缺省居中"
    );
    assert_eq!(restored_set.members[0].display_name, "old-pkg.png");
    service_b.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn bundle_roundtrip_preserves_set_preview_mode_and_member_center() {
    let seeded = seed_source("set-preview-roundtrip");
    let set_id = "set-v409-roundtrip".to_string();
    {
        let archive = seeded.service_a.archive().unwrap();
        archive
            .create_photo_set(
                &set_id,
                "小屏组",
                &lumicraft_service::archive::PhotoSetLayout {
                    per_page: 9,
                    aspect_mode: "original".into(),
                    target_ratio: "1:1".into(),
                    preview_mode: "small_square".into(),
                },
                &[lumicraft_service::archive::NewPhotoSetMember {
                    member_id: "m1".into(),
                    path: seeded.source_a.canonicalize().unwrap(),
                    expected_sha256: Some(seeded.sha_a.clone()),
                    display_name: "A-sample.png".into(),
                    variant_id: String::new(),
                    rel_path: None,
                    preview_center: Some((0.3, 0.5)),
                }],
            )
            .unwrap();
    }
    let bundle_dir = seeded.root.join("backup-preview.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-preview");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals = seeded.root.join("roundtrip-originals");
    service_b
        .bundle_confirm_at(&summary.ticket, &summary.snapshot_digest, Some(&originals))
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    let restored = service_b
        .archive()
        .unwrap()
        .load_photo_set(&set_id)
        .unwrap()
        .expect("当前包回读组图");
    assert_eq!(restored.layout.preview_mode, "small_square");
    assert_eq!(restored.members[0].preview_center, Some((0.3, 0.5)));
    service_b.close_archive().unwrap();
    seeded.service_a.close_archive().unwrap();
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn restore_failure_keeps_old_queue_state_and_retry_writes_identity() {
    use lumicraft_service::backup::bundle::restore::{RestoreBreakpoint, RestoreHooks};

    let seeded = seed_source("fail-state");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let originals_target = seeded.root.join("fail-state-originals");
    seeded.service_a.set_restore_hooks_for_test(RestoreHooks {
        break_at: None,
        fail_at: Some(RestoreBreakpoint::AfterProvenance),
    });
    let summary = seeded.service_a.bundle_precheck(&bundle_dir).unwrap();
    let error = seeded
        .service_a
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .err()
        .unwrap();
    assert_eq!(
        error.stable_code(),
        "service.fault.restore.after_provenance"
    );
    // 失败回退：旧库的队列与迁移表保持原样（未写入恢复身份或批次）。
    let old_ws = seeded.data_a.join("workspace");
    {
        let archive = seeded.service_a.archive().unwrap();
        let state = archive.migration_state().unwrap();
        assert!(state.is_empty(), "失败恢复不改变旧库迁移状态");
        let ticket = archive.load_layout_ticket("mix-batch").unwrap().unwrap();
        assert_eq!(ticket.rows.len(), 4);
    }
    // 撤掉故障后重试成功：恢复身份与暂停批次写入候选并随切库接通。
    seeded
        .service_a
        .set_restore_hooks_for_test(RestoreHooks::default());
    let summary = seeded.service_a.bundle_precheck(&bundle_dir).unwrap();
    let outcome = seeded
        .service_a
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    assert_eq!(outcome.migration_batches, 1);
    assert!(
        std::fs::read_to_string(old_ws.join(".c29-restore/prepare.json"))
            .unwrap()
            .contains("\"had_original\":true"),
        "有旧库时应记录可信旧库身份"
    );
    let boot = EditorService::new();
    let report = boot.boot_and_attach(&seeded.data_a).unwrap();
    assert!(report.recovered);
    let state = boot.archive().unwrap().migration_state().unwrap();
    assert_eq!(state.restore_op_id.as_deref(), Some(outcome.op_id.as_str()));
    let batch = state.batch("layout", "mix-batch").unwrap();
    assert!(batch.paused);
    assert_eq!(batch.target_dir, None);
    boot.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn restore_without_queues_records_identity_only() {
    use lumicraft_service::backup::bundle::restore::CurrentLibraryState;

    let root = temp_dir("no-queues");
    let group = root.join("originals");
    std::fs::create_dir_all(&group).unwrap();
    let src = group.join("single.png");
    std::fs::write(&src, png(7)).unwrap();
    let data_a = root.join("data-a");
    let ws_a = data_a.join("workspace");
    std::fs::create_dir_all(&ws_a).unwrap();
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    service_a.attach_archive(&ws_a).unwrap();
    service_a.open_group(std::slice::from_ref(&src)).unwrap();
    service_a
        .set_param("exposure.ev", ParamValue::F32(0.4))
        .unwrap();
    service_a.commit().unwrap();
    assert!(matches!(
        service_a.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let bundle_dir = root.join("backup.bundle");
    service_a
        .bundle_publish(&bundle_dir, false, &BTreeMap::new())
        .unwrap();
    let data_b = root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_generative_credential_store(std::sync::Arc::new(
        lumicraft_service::generative::MemoryCredentialStore::new(),
    ));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    assert!(matches!(summary.current_state, CurrentLibraryState::Absent));
    let outcome = service_b
        .bundle_confirm_at(&summary.ticket, &summary.snapshot_digest, None)
        .unwrap();
    assert_eq!(outcome.migration_batches, 0);
    let report = service_b.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);
    let state = service_b.archive().unwrap().migration_state().unwrap();
    assert_eq!(state.restore_op_id.as_deref(), Some(outcome.op_id.as_str()));
    assert!(state.batches.is_empty(), "无待续队列只记录恢复身份");
    let status = service_b
        .bundle_migration_status()
        .unwrap()
        .expect("无队列也保留本次恢复身份");
    assert_eq!(status.op_id, outcome.op_id);
    assert_eq!(status.batches.len(), 0);
    service_b.close_archive().unwrap();
    service_a.close_archive().unwrap();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn re_restore_rebuilds_pause_and_invalidates_old_target_authorization() {
    let seeded = seed_source("re-restore");
    let bundle1 = seeded.root.join("backup1.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle1, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle1).unwrap();
    let originals1 = seeded.root.join("originals1");
    let first = service_b
        .bundle_confirm_at(&summary.ticket, &summary.snapshot_digest, Some(&originals1))
        .unwrap();
    let report = service_b.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);
    // 确认一次新目标，形成旧授权（目标目录与批次的确认状态）。
    let new_out = seeded.root.join("first-restored-out");
    std::fs::create_dir_all(&new_out).unwrap();
    service_b
        .bundle_migration_confirm("layout", "mix-batch", &new_out)
        .unwrap();
    let confirmed = service_b.archive().unwrap().migration_state().unwrap();
    let batch = confirmed.batch("layout", "mix-batch").unwrap();
    assert!(!batch.paused);
    let new_out_canonical = std::fs::canonicalize(&new_out)
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert_eq!(
        batch.target_dir.as_deref(),
        Some(new_out_canonical.as_str())
    );
    assert_eq!(batch.rows.iter().filter(|row| row.confirmed).count(), 1);
    // 用恢复后的库再发布一份完整备份（快照自带旧目标授权）。
    let bundle2 = seeded.root.join("backup2.bundle");
    service_b
        .bundle_publish(&bundle2, true, &BTreeMap::new())
        .unwrap();
    let snapshot_conn = rusqlite::Connection::open_with_flags(
        bundle2.join("snapshot.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let target: Option<String> = snapshot_conn
        .query_row(
            "SELECT target_dir FROM queue_migration_batch WHERE queue_kind = 'layout' AND batch_id = 'mix-batch'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target.as_deref(), Some(new_out_canonical.as_str()));
    drop(snapshot_conn);
    service_b.close_archive().unwrap();

    // 再次完整恢复到新位置：旧目标授权失效，按来源快照的发布事实重建暂停。
    let data_c = seeded.root.join("data-c");
    let service_c = EditorService::new();
    service_c.set_data_root(data_c.clone());
    let summary2 = service_c.bundle_precheck(&bundle2).unwrap();
    let originals2 = seeded.root.join("originals2");
    let second = service_c
        .bundle_confirm_at(
            &summary2.ticket,
            &summary2.snapshot_digest,
            Some(&originals2),
        )
        .unwrap();
    assert_ne!(second.op_id, first.op_id);
    let report = service_c.boot_and_attach(&data_c).unwrap();
    assert!(report.recovered);
    let state = service_c.archive().unwrap().migration_state().unwrap();
    assert_eq!(state.restore_op_id.as_deref(), Some(second.op_id.as_str()));
    let batch = state
        .batch("layout", "mix-batch")
        .expect("应有重建的暂停批次");
    assert!(batch.paused, "再次恢复后重新暂停");
    assert_eq!(batch.target_dir, None, "旧目标授权不得沿用");
    assert!(
        batch
            .rows
            .iter()
            .all(|row| !row.confirmed && row.planned_target.is_none()),
        "旧计划与确认不得迁移"
    );
    let restored_row = batch
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r4")
        .unwrap();
    assert_eq!(
        restored_row.class, "sourceCompleted",
        "第二次恢复按第一次恢复后的快照发布事实重建分类"
    );
    service_c.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "覆盖暂停迁移批次的所有入口拒写、旧票拒绝与确认后只写新目标"
)]
fn restored_paused_queues_reject_all_entry_points_without_old_writes() {
    let seeded = seed_source("guard-paused");
    let photo_batch = pause_photo_queue(&seeded.service_a, &seeded.old_out);
    let old_before = snapshot_dir(&seeded.old_out);
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("guard-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    let report = service_b.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);
    let status = service_b.bundle_migration_status().unwrap().unwrap();
    assert!(
        status
            .batches
            .iter()
            .any(|batch| batch.queue_kind == "photo"
                && batch.batch_id == photo_batch
                && batch.paused),
        "恢复后照片与排版队列都应暂停：{:?}",
        status
            .batches
            .iter()
            .map(|b| (b.queue_kind.clone(), b.batch_id.clone(), b.paused))
            .collect::<Vec<_>>()
    );

    // 暂停态：照片普通续跑被拒且旧目录不变。
    let err = service_b.export_continue(&photo_batch).err().unwrap();
    assert_eq!(err.stable_code(), "service.fault.migration.paused");
    // 暂停态：排版继续、行推进被拒；只读核对不改票；整票重提交被拒。
    let err = service_b.layout_export_run("mix-batch").err().unwrap();
    assert_eq!(err.stable_code(), "service.fault.migration.paused");
    let err = service_b
        .layout_advance_ticket("mix-batch", "resume", None, 0, "")
        .err()
        .unwrap();
    assert_eq!(err.stable_code(), "service.fault.migration.paused");
    let err = service_b
        .layout_advance_ticket("mix-batch", "start", Some("mix:r4"), 0, "")
        .err()
        .unwrap();
    assert_eq!(err.stable_code(), "service.fault.migration.paused");
    let ticket_before = service_b
        .archive()
        .unwrap()
        .load_layout_ticket("mix-batch")
        .unwrap()
        .unwrap();
    let reconciled = service_b.layout_export_reconcile("mix-batch").unwrap();
    assert_eq!(reconciled.batch_id, "mix-batch");
    let ticket_after = service_b
        .archive()
        .unwrap()
        .load_layout_ticket("mix-batch")
        .unwrap()
        .unwrap();
    assert_eq!(ticket_before, ticket_after, "暂停态的只读核对不得写回票");
    let mut old_ticket = ticket_before.clone();
    old_ticket.target_dir = seeded.root.join("resent").to_string_lossy().to_string();
    let mut available = old_ticket.scene.source_refs.clone();
    available.extend(old_ticket.scene.object_refs.clone());
    let err = service_b
        .layout_accept_ticket(&old_ticket, &available)
        .err()
        .unwrap();
    assert_eq!(err.stable_code(), "service.fault.layout_ticket.migrated");
    let still = service_b
        .archive()
        .unwrap()
        .load_layout_ticket("mix-batch")
        .unwrap()
        .unwrap();
    assert_eq!(
        still.target_dir, ticket_before.target_dir,
        "旧票重提交不得覆盖迁移批次"
    );
    assert_eq!(
        snapshot_dir(&seeded.old_out),
        old_before,
        "暂停态入口不得写旧目录"
    );

    // 确认新目标后：排版只写新目录，旧目录保持原样。
    let new_layout_out = seeded.root.join("new-layout-out");
    std::fs::create_dir_all(&new_layout_out).unwrap();
    let confirmed_layout = service_b
        .bundle_migration_confirm("layout", "mix-batch", &new_layout_out)
        .unwrap();
    assert!(
        confirmed_layout.failed.is_empty(),
        "排版续跑不应失败：{:?}",
        confirmed_layout.failed
    );
    assert_eq!(
        std::fs::read_dir(&new_layout_out)
            .unwrap()
            .flatten()
            .count(),
        1,
        "可续排版行应写入确认的新目录"
    );
    assert_eq!(
        snapshot_dir(&seeded.old_out),
        old_before,
        "旧排版目录保持只读"
    );

    // 确认新目标后：照片只写新目录；结算后再请求不重复出片。
    let new_photo_out = seeded.root.join("new-photo-out");
    std::fs::create_dir_all(&new_photo_out).unwrap();
    let confirmed_photo = service_b
        .bundle_migration_confirm("photo", &photo_batch, &new_photo_out)
        .unwrap();
    let batch_id: u64 = confirmed_photo
        .continued_batch
        .as_deref()
        .expect("确认后应续跑照片队列")
        .parse()
        .unwrap();
    let done = service_b.export_drive(batch_id).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "授权行应发布成功"
    );
    let after_photo = snapshot_dir(&new_photo_out);
    assert_eq!(after_photo.len(), 1, "新照片目录应出一张");
    assert_eq!(
        snapshot_dir(&seeded.old_out),
        old_before,
        "旧照片目录不得新增或改写"
    );
    // 结算后重复请求：队列已结束或无非授权项，不产生新文件。
    assert!(service_b.export_continue(&photo_batch).is_err());
    assert_eq!(
        snapshot_dir(&new_photo_out),
        after_photo,
        "重复请求不得重复出片"
    );
    assert_eq!(snapshot_dir(&seeded.old_out), old_before);
    service_b.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "覆盖延迟任务领取、重试受限与晚到排版核对不覆盖确认"
)]
fn restored_revoked_tasks_and_late_reconcile_are_rejected() {
    // 排版：确认后晚到的核对（代次已变）不能覆盖后续确认。
    let seeded = seed_source("guard-late-layout");
    let bundle_dir = seeded.root.join("backup-layout.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-layout");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("late-layout-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    let new_layout_out = seeded.root.join("late-layout-out");
    std::fs::create_dir_all(&new_layout_out).unwrap();
    service_b
        .bundle_migration_confirm("layout", "mix-batch", &new_layout_out)
        .unwrap();
    let archive = service_b.archive().unwrap();
    let before_ticket = archive.load_layout_ticket("mix-batch").unwrap().unwrap();
    let hook_archive = std::sync::Arc::clone(&archive);
    service_b.set_layout_reconcile_hook_for_test(Some(std::sync::Arc::new(move || {
        if let Ok(Some(mut batch)) = hook_archive.migration_batch("layout", "mix-batch") {
            batch.generation += 1;
            let _ = hook_archive.put_migration_batch(&batch);
        }
    })));
    let err = service_b
        .layout_export_reconcile("mix-batch")
        .expect_err("晚到的核对应被代次拒绝");
    assert_eq!(err.stable_code(), "service.fault.migration.generation");
    service_b.set_layout_reconcile_hook_for_test(None);
    let after_ticket = archive.load_layout_ticket("mix-batch").unwrap().unwrap();
    assert_eq!(before_ticket, after_ticket, "晚到核对不得覆盖已确认票");
    drop(archive);
    service_b.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();

    // 照片：延迟领取遇暂停/换代次不写目标；退役重试共用迁移判断。
    let seeded = seed_source("guard-delayed-photo");
    let photo_batch = pause_photo_queue(&seeded.service_a, &seeded.old_out);
    let old_before = snapshot_dir(&seeded.old_out);
    let bundle_dir = seeded.root.join("backup-photo.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_c = seeded.root.join("data-photo");
    let service_c = EditorService::new();
    service_c.set_data_root(data_c.clone());
    let summary = service_c.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("delayed-originals");
    service_c
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_c.boot_and_attach(&data_c).unwrap();
    let new_photo_out = seeded.root.join("delayed-out");
    std::fs::create_dir_all(&new_photo_out).unwrap();
    let confirmed = service_c
        .bundle_migration_confirm("photo", &photo_batch, &new_photo_out)
        .unwrap();
    let batch_id: u64 = confirmed
        .continued_batch
        .as_deref()
        .expect("确认后应得续跑批次")
        .parse()
        .unwrap();
    let archive = service_c.archive().unwrap();
    // 模拟确认后授权代次推进并被暂停：已领取/延迟任务不得再写盘。
    let mut stored = archive
        .migration_batch("photo", &photo_batch)
        .unwrap()
        .unwrap();
    stored.generation += 1;
    stored.paused = true;
    stored.state = "paused".to_string();
    archive.put_migration_batch(&stored).unwrap();
    assert!(
        !lumicraft_service::backup::bundle::migration::settlement_allowed(
            &archive,
            &photo_batch,
            Some(1)
        )
        .unwrap(),
        "旧代次结算不得写回"
    );
    let done = service_c.export_drive(batch_id).unwrap();
    assert!(done.done);
    assert!(
        !done.items.iter().any(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "暂停/换代次后延迟任务不得发布"
    );
    assert_eq!(
        snapshot_dir(&new_photo_out).len(),
        0,
        "延迟任务不得写入目标目录"
    );
    assert_eq!(snapshot_dir(&seeded.old_out), old_before);
    // 退役重试在暂停态同样被拒，且不写任何目录。
    let identity = done.items[0].identity().to_string();
    let retry_error = service_c
        .export_retry(batch_id, &identity, None, Some(1))
        .err();
    assert_ne!(retry_error, None, "暂停态重试必须失败");
    assert_eq!(
        snapshot_dir(&new_photo_out).len(),
        0,
        "暂停态重试不得写入目标目录"
    );
    assert_eq!(snapshot_dir(&seeded.old_out), old_before);
    drop(archive);
    service_c.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "一个恢复批次内构造匹配、不符、无账本、未发布、离线与已完成证据"
)]
fn migration_reconcile_classifies_evidence_and_keeps_old_dirs_read_only() {
    use lumicraft_io::publish_journal::{DigestKind, digest_of_kind};
    use lumicraft_io::{PublishIntent, PublishJournal, PublishSettlement};
    use lumicraft_service::archive::StoredMigrationRow;

    let seeded = seed_source("reconcile");
    let photo_batch = pause_photo_queue(&seeded.service_a, &seeded.old_out);
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let ws_b = data_b.join("workspace");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("reconcile-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();

    // 在恢复后的工作区构造各类旧发布证据（旧目录只读）。
    let journal = PublishJournal::new(&ws_b);
    let review_dir = seeded.root.join("old-review");
    std::fs::create_dir_all(&review_dir).unwrap();
    let write_artifact = |name: &str, content: &[u8]| {
        let path = review_dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    };
    let begin_intent = |key: &str, target: &Path| {
        let digest = digest_of_kind(target, DigestKind::Full).unwrap_or_else(|_| "00".repeat(32));
        let bytes = std::fs::metadata(target).map_or(0, |m| m.len());
        journal
            .begin(&PublishIntent {
                key: key.to_string(),
                target: target.to_path_buf(),
                staging_name: format!("{key}.stage"),
                digest_hex: digest,
                bytes,
                digest_kind: DigestKind::Full,
            })
            .unwrap();
    };
    let matched = write_artifact("match.png", b"published-artifact");
    begin_intent("pub-r-match", &matched);
    let wrong_target_file = write_artifact("elsewhere.png", b"other-artifact");
    begin_intent("pub-r-mismatch", &wrong_target_file);
    let not_published_target = review_dir.join("cancelled.png");
    begin_intent("pub-r-notpub", &not_published_target);
    journal
        .settle(
            "pub-r-notpub",
            &PublishSettlement::NotPublished("cancelled"),
        )
        .unwrap();
    let offline_target = review_dir.join("missing.png");
    begin_intent("pub-r-offline", &offline_target);

    let archive = service_b.archive().unwrap();
    let mut batch = archive
        .migration_batch("photo", &photo_batch)
        .unwrap()
        .unwrap();
    let old_target = seeded.old_out.to_string_lossy().to_string();
    let row = |row_id: &str,
               class: &str,
               key: Option<&str>,
               old_destination: Option<String>,
               file_name: &str| StoredMigrationRow {
        row_id: row_id.to_string(),
        ordinal: 1,
        class: class.to_string(),
        reason: "migration.needs_reconcile".to_string(),
        new_attempt: false,
        attempt_id: String::new(),
        old_target: old_target.clone(),
        old_destination,
        file_name: file_name.to_string(),
        sha256: None,
        old_attempt_key: key.map(str::to_string),
        source_hint: None,
        planned_file_name: None,
        planned_target: None,
        confirmed: false,
        generation: 0,
    };
    batch.rows = vec![
        row(
            "r-match",
            "needsReconcile",
            Some("pub-r-match"),
            Some(matched.to_string_lossy().to_string()),
            "match.png",
        ),
        row(
            "r-mismatch",
            "needsReconcile",
            Some("pub-r-mismatch"),
            Some(review_dir.join("other.png").to_string_lossy().to_string()),
            "other.png",
        ),
        row(
            "r-noledger",
            "needsReconcile",
            Some("pub-r-noledger"),
            Some(review_dir.join("none.png").to_string_lossy().to_string()),
            "none.png",
        ),
        row(
            "r-notpub",
            "needsReconcile",
            Some("pub-r-notpub"),
            Some(not_published_target.to_string_lossy().to_string()),
            "cancelled.png",
        ),
        row(
            "r-offline",
            "needsReconcile",
            Some("pub-r-offline"),
            Some(offline_target.to_string_lossy().to_string()),
            "missing.png",
        ),
        row(
            "r-done",
            "sourceCompleted",
            Some("pub-old"),
            Some(review_dir.join("gone.png").to_string_lossy().to_string()),
            "gone.png",
        ),
    ];
    archive.put_migration_batch(&batch).unwrap();
    let old_out_before = snapshot_dir(&seeded.old_out);
    let review_before = snapshot_dir(&review_dir);

    let state = service_b
        .bundle_migration_reconcile("photo", &photo_batch)
        .unwrap();
    let class_of = |id: &str| {
        state
            .batch("photo", &photo_batch)
            .unwrap()
            .rows
            .iter()
            .find(|row| row.row_id == id)
            .unwrap()
            .clone()
    };
    let matched_row = class_of("r-match");
    assert_eq!(matched_row.class, MigrationClass::VerifiedPublished);
    assert_eq!(
        journal.terminal("pub-r-match"),
        Some(PublishSettlement::Published),
        "证据吻合应补记发布账本终态"
    );
    let mismatch = class_of("r-mismatch");
    assert_eq!(mismatch.class, MigrationClass::NeedsReconcile);
    assert_eq!(mismatch.reason, "migration.target_mismatch");
    let no_ledger = class_of("r-noledger");
    assert_eq!(no_ledger.class, MigrationClass::NeedsReconcile);
    assert_eq!(no_ledger.reason, "migration.ledger_missing");
    let not_published = class_of("r-notpub");
    assert_eq!(not_published.class, MigrationClass::Resumable);
    assert_eq!(not_published.reason, "migration.not_published");
    assert!(not_published.new_attempt);
    assert!(not_published.attempt_id.contains("reconcile"));
    assert_eq!(
        not_published.old_attempt_key.as_deref(),
        Some("pub-r-notpub"),
        "旧尝试事实保留"
    );
    let offline = class_of("r-offline");
    assert_eq!(offline.class, MigrationClass::NeedsReconcile);
    assert_eq!(offline.reason, "migration.needs_reconcile");
    let done = class_of("r-done");
    assert_eq!(
        done.class,
        MigrationClass::SourceCompleted,
        "源档已完成行不因旧盘离线降级"
    );

    // 排版：源档已完成（旧文件缺失）保持完成；预期摘要文件缺失仍待核对。
    let layout_state = service_b
        .bundle_migration_reconcile("layout", "mix-batch")
        .unwrap();
    let layout = layout_state.batch("layout", "mix-batch").unwrap();
    let layout_row = |id: &str| layout.rows.iter().find(|row| row.row_id == id).unwrap();
    assert_eq!(layout_row("mix:r1").class, MigrationClass::SourceCompleted);
    let r3 = layout_row("mix:r3");
    assert_eq!(r3.class, MigrationClass::NeedsReconcile);
    assert_eq!(r3.reason, "migration.file_missing");
    assert_eq!(
        r3.old_attempt_key.as_deref(),
        Some("layout:mix-batch:mix:r3:2")
    );
    // 只读核对不改动旧目录任何文件。
    assert_eq!(snapshot_dir(&seeded.old_out), old_out_before);
    assert_eq!(snapshot_dir(&review_dir), review_before);
    drop(archive);
    service_b.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "另存计划覆盖重叠拒绝、原计划确认、重复确认与只续授权行"
)]
fn migration_save_as_plans_and_confirms_single_reconcile_row() {
    let seeded = seed_source("save-as");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("save-as-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    let old_out_before = snapshot_dir(&seeded.old_out);

    // 与旧目录重叠、非待核对行都会被拒。
    let overlap = service_b
        .bundle_migration_save_as_plan("layout", "mix-batch", "mix:r3", &seeded.old_out)
        .err()
        .unwrap();
    assert_eq!(
        overlap.stable_code(),
        "service.fault.migration.target_overlap"
    );
    let not_reconcilable = service_b
        .bundle_migration_save_as_plan("layout", "mix-batch", "mix:r4", &seeded.root)
        .err()
        .unwrap();
    assert_eq!(
        not_reconcilable.stable_code(),
        "service.fault.migration.row_not_reconcilable"
    );
    let save_as_dir = seeded.root.join("save-as-out");
    std::fs::create_dir_all(&save_as_dir).unwrap();
    let plan = service_b
        .bundle_migration_save_as_plan("layout", "mix-batch", "mix:r3", &save_as_dir)
        .unwrap();
    assert_eq!(plan.file_name, "待核对.png");
    assert!(plan.planned_target.ends_with("待核对.png"));
    assert_eq!(
        plan.old_attempt_key.as_deref(),
        Some("layout:mix-batch:mix:r3:2")
    );
    assert_eq!(plan.plan_digest.len(), 64);

    // 只接纳原计划；重复确认返回已接纳状态且不推进代次。
    let wrong = service_b
        .bundle_migration_save_as_confirm("layout", "mix-batch", "mix:r3", &save_as_dir, "deadbeef")
        .err()
        .unwrap();
    assert_eq!(wrong.stable_code(), "service.stale.migration.plan");
    let confirmed = service_b
        .bundle_migration_save_as_confirm(
            "layout",
            "mix-batch",
            "mix:r3",
            &save_as_dir,
            &plan.plan_digest,
        )
        .unwrap();
    assert!(!confirmed.already_confirmed);
    assert_eq!(confirmed.planned_target, plan.planned_target);
    let archive = service_b.archive().unwrap();
    let generation_after_first = archive
        .migration_batch("layout", "mix-batch")
        .unwrap()
        .unwrap()
        .generation;
    let repeat = service_b
        .bundle_migration_save_as_confirm(
            "layout",
            "mix-batch",
            "mix:r3",
            &save_as_dir,
            &plan.plan_digest,
        )
        .unwrap();
    assert!(repeat.already_confirmed);
    let stored = archive
        .migration_batch("layout", "mix-batch")
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.generation, generation_after_first,
        "重复确认不重复推进"
    );
    let saved_row = stored
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r3")
        .unwrap();
    assert_eq!(saved_row.class, "resumable");
    assert!(saved_row.confirmed);
    assert_eq!(saved_row.planned_file_name.as_deref(), Some("待核对.png"));
    assert_eq!(
        saved_row.planned_target.as_deref(),
        Some(plan.planned_target.as_str())
    );
    assert_eq!(
        saved_row.old_attempt_key.as_deref(),
        Some("layout:mix-batch:mix:r3:2"),
        "保留旧尝试事实"
    );
    assert_eq!(saved_row.sha256.as_deref(), Some("b".repeat(64).as_str()));
    assert!(!stored.paused);
    assert_eq!(stored.state, "confirmed");

    // 授权后只执行另存行；未确认的 r4 保持未执行，旧目录不变。
    let ran = service_b.layout_export_run("mix-batch").unwrap();
    let written = std::fs::read_dir(&save_as_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    assert_eq!(written.len(), 1, "只应写出另存行");
    assert_eq!(
        std::fs::canonicalize(&written[0])
            .unwrap()
            .to_string_lossy(),
        plan.planned_target,
        "应写出确认的新文件"
    );
    let image = image::load_from_memory(&std::fs::read(&written[0]).unwrap()).unwrap();
    assert_eq!(image.dimensions(), (320, 240));
    let r3 = ran.rows.iter().find(|row| row.row_id == "mix:r3").unwrap();
    assert_eq!(r3.state, RowState::Published);
    let r4 = ran.rows.iter().find(|row| row.row_id == "mix:r4").unwrap();
    assert_eq!(r4.state, RowState::Pending, "未授权行不得执行");
    assert_eq!(snapshot_dir(&seeded.old_out), old_out_before);
    drop(archive);
    service_b.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "覆盖离线原片、同名异内容、缺排版来源与字形、重连后重新核对及旧票冻结缺失"
)]
fn migration_verify_inputs_blocks_missing_rows_and_recovers_after_reconnect() {
    let seeded = seed_source("inputs");
    let photo_batch = pause_photo_queue_selected(&seeded.service_a, &seeded.old_out);
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("inputs-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();

    // 初次核对：两张照片与排版行输入齐备。
    let verified = service_b
        .bundle_migration_verify_inputs("photo", &photo_batch)
        .unwrap();
    let photo = verified.batch("photo", &photo_batch).unwrap();
    assert_eq!(photo.rows.len(), 2);
    assert!(
        photo
            .rows
            .iter()
            .all(|row| row.class == MigrationClass::Resumable),
        "输入齐备应保持可续：{:?}",
        photo
            .rows
            .iter()
            .map(|r| (r.row_id.clone(), r.class))
            .collect::<Vec<_>>()
    );
    let first_sample_row_id = photo
        .rows
        .iter()
        .find(|row| row.file_name.contains("A-sample"))
        .expect("应有 A-sample 行")
        .row_id
        .clone();
    let second_sample_row_id = photo
        .rows
        .iter()
        .find(|row| row.file_name.contains("B-sample"))
        .expect("应有 B-sample 行")
        .row_id
        .clone();
    let class_of = |state: &lumicraft_service::backup::bundle::migration::MigrationState,
                    row_id: &str| {
        state
            .batch("photo", &photo_batch)
            .unwrap()
            .rows
            .iter()
            .find(|row| row.row_id == row_id)
            .unwrap()
            .clone()
    };
    let layout_verified = service_b
        .bundle_migration_verify_inputs("layout", "mix-batch")
        .unwrap();
    assert!(
        layout_verified
            .batch("layout", "mix-batch")
            .unwrap()
            .rows
            .iter()
            .all(|row| row.class != MigrationClass::MissingDependency),
        "排版依赖应齐备"
    );

    let restored: Vec<PathBuf> = std::fs::read_dir(&originals_target)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let restored_a = restored
        .iter()
        .find(|path| file_sha(path) == seeded.sha_a)
        .expect("应有恢复的 A 原片")
        .clone();
    let a_bytes = std::fs::read(&restored_a).unwrap();

    // 离线原片：只阻断受影响行，其余行可续。
    let offline_a = seeded.root.join("offline-A.png");
    std::fs::rename(&restored_a, &offline_a).unwrap();
    let checked = service_b
        .bundle_migration_verify_inputs("photo", &photo_batch)
        .unwrap();
    let blocked_a = class_of(&checked, &first_sample_row_id);
    assert_eq!(blocked_a.class, MigrationClass::MissingDependency);
    assert_ne!(blocked_a.reason, "");
    assert!(
        blocked_a
            .source_hint
            .as_deref()
            .is_some_and(|hint| hint.contains("A-sample.png")),
        "应报告已知来源：{:?}",
        blocked_a.source_hint
    );
    let still_b = class_of(&checked, &second_sample_row_id);
    assert_eq!(still_b.class, MigrationClass::Resumable, "其余行可继续");

    // 排版：来源原片离线时共享该来源的行被阻断，已完成行保持完成。
    let layout_blocked = service_b
        .bundle_migration_verify_inputs("layout", "mix-batch")
        .unwrap();
    let layout_batch = layout_blocked.batch("layout", "mix-batch").unwrap();
    let lrow = |id: &str| {
        layout_batch
            .rows
            .iter()
            .find(|row| row.row_id == id)
            .unwrap()
    };
    assert_eq!(lrow("mix:r1").class, MigrationClass::SourceCompleted);
    assert_eq!(lrow("mix:r2").class, MigrationClass::VerifiedPublished);
    assert_eq!(lrow("mix:r3").class, MigrationClass::MissingDependency);
    assert_eq!(lrow("mix:r4").class, MigrationClass::MissingDependency);

    // 重连（原片回到带身份的位置）后重新核对：受影响行恢复可续/待核对。
    std::fs::rename(&offline_a, &restored_a).unwrap();
    let rechecked = service_b
        .bundle_migration_verify_inputs("photo", &photo_batch)
        .unwrap();
    let back_a = class_of(&rechecked, &first_sample_row_id);
    assert_eq!(back_a.class, MigrationClass::Resumable);
    assert_eq!(back_a.reason, "migration.resumable");
    assert!(back_a.attempt_id.contains("recheck"));
    let layout_back = service_b
        .bundle_migration_verify_inputs("layout", "mix-batch")
        .unwrap();
    let layout_batch = layout_back.batch("layout", "mix-batch").unwrap();
    let lrow = |id: &str| {
        layout_batch
            .rows
            .iter()
            .find(|row| row.row_id == id)
            .unwrap()
    };
    assert_eq!(lrow("mix:r3").class, MigrationClass::NeedsReconcile);
    assert_eq!(lrow("mix:r4").class, MigrationClass::Resumable);

    // 同名异内容：同一路径内容被替换不能按身份接回，只阻断该行。
    std::fs::write(&restored_a, b"different-content-same-name").unwrap();
    let mismatched = service_b
        .bundle_migration_verify_inputs("photo", &photo_batch)
        .unwrap();
    let changed_a = class_of(&mismatched, &first_sample_row_id);
    assert_eq!(changed_a.class, MigrationClass::MissingDependency);
    assert_eq!(
        class_of(&mismatched, &second_sample_row_id).class,
        MigrationClass::Resumable
    );
    std::fs::write(&restored_a, &a_bytes).unwrap();
    let restored_ok = service_b
        .bundle_migration_verify_inputs("photo", &photo_batch)
        .unwrap();
    assert_eq!(
        class_of(&restored_ok, &first_sample_row_id).class,
        MigrationClass::Resumable
    );
    service_b.close_archive().unwrap();
    drop(service_b);
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn migration_verify_inputs_detects_missing_glyph_and_old_frozen_record() {
    use lumicraft_service::archive::{StoredMigrationBatch, StoredMigrationRow};

    // 缺字形：清掉冻结场景登记的节点字形引用，排版行被阻断。
    let seeded = seed_source("input-glyph");
    let archive_a = seeded.service_a.archive().unwrap();
    let mut ticket = archive_a.load_layout_ticket("mix-batch").unwrap().unwrap();
    ticket.scene.object_refs.clear();
    archive_a.put_layout_ticket(&ticket, "running").unwrap();
    drop(archive_a);
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("glyph-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    let state = service_b
        .bundle_migration_verify_inputs("layout", "mix-batch")
        .unwrap();
    let batch = state.batch("layout", "mix-batch").unwrap();
    let r4 = batch
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r4")
        .unwrap();
    assert_eq!(r4.class, MigrationClass::MissingDependency);
    assert!(
        r4.reason.contains("glyph_changed"),
        "应报告缺字形原因：{}",
        r4.reason
    );
    assert_eq!(
        batch
            .rows
            .iter()
            .find(|row| row.row_id == "mix:r1")
            .unwrap()
            .class,
        MigrationClass::SourceCompleted,
        "已完成行不受缺字形影响"
    );
    service_b.close_archive().unwrap();
    drop(service_b);
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();

    // 旧票缺冻结记录：保留可检查的行并阻断，绝不借用当前编辑出片。
    let root = temp_dir("input-old-frozen");
    let ws = root.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    {
        let _archive = lumicraft_service::archive::Archive::open(&ws).unwrap();
    }
    let item = serde_json::json!({
        "photoId": "old-photo",
        "rowId": null,
        "bindingSha256": "c".repeat(64),
        "variantId": null,
        "revisionToken": null,
        "fileName": "old.png",
        "format": "png",
        "size": "original",
        "imagingEngine": "0.30.0",
        "dependencyDigest": "d",
        "frozenDocument": null,
        "frozenPrivacy": null,
        "output": null,
        "configuredOutput": false,
        "dimensions": null,
        "journalKey": null,
        "destination": null,
        "sourcePath": "/offline/old-photo.png",
        "reason": null,
        "ordinal": 1,
        "state": "pending",
        "bytes": null
    });
    let payload = serde_json::json!({
        "batchId": "old-batch",
        "targetDir": "/old/out",
        "format": "png",
        "size": "original",
        "items": [item],
        "stopped": false
    })
    .to_string();
    {
        let conn = rusqlite::Connection::open(ws.join("lumicraft.edits.sqlite3")).unwrap();
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload, state, created_at, updated_at) VALUES ('old-batch', ?1, 'stopped', 0, 0)",
            [payload],
        )
        .unwrap();
    }
    let service = EditorService::new();
    service.set_data_root(root.clone());
    service.boot_and_attach(&root).unwrap();
    let archive = service.archive().unwrap();
    archive
        .put_migration_batch(&StoredMigrationBatch {
            queue_kind: "photo".to_string(),
            batch_id: "old-batch".to_string(),
            restore_op_id: "op-old".to_string(),
            paused: true,
            old_target: "/old/out".to_string(),
            target_dir: None,
            state: "paused".to_string(),
            plan_digest: None,
            dir_identity: None,
            confirmed_at: None,
            generation: 0,
            rows: vec![StoredMigrationRow {
                row_id: "old-photo".to_string(),
                ordinal: 1,
                class: "resumable".to_string(),
                reason: "migration.resumable".to_string(),
                new_attempt: true,
                attempt_id: "pub-old-1".to_string(),
                old_target: "/old/out".to_string(),
                old_destination: None,
                file_name: "old.png".to_string(),
                sha256: None,
                old_attempt_key: None,
                source_hint: None,
                planned_file_name: None,
                planned_target: None,
                confirmed: false,
                generation: 0,
            }],
        })
        .unwrap();
    let state = service
        .bundle_migration_verify_inputs("photo", "old-batch")
        .unwrap();
    let row = &state.batch("photo", "old-batch").unwrap().rows[0];
    assert_eq!(row.class, MigrationClass::MissingDependency);
    assert!(
        row.reason.starts_with("io.") || row.reason.contains("queue."),
        "应报告缺件原因而非借用当前编辑出片：{}",
        row.reason
    );
    assert!(
        row.source_hint
            .as_deref()
            .is_some_and(|hint| hint.contains("old-photo.png")),
        "保留可检查的来源提示：{:?}",
        row.source_hint
    );
    drop(archive);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "覆盖计划预览、别名/旧目标拒绝、确认落盘、重开续跑、并发同名与逐行停住"
)]
fn migration_target_plan_confirm_persists_and_stops_conflicting_rows() {
    let seeded = seed_source("plan-confirm");
    let photo_batch = pause_photo_queue_selected(&seeded.service_a, &seeded.old_out);
    let old_out_before = snapshot_dir(&seeded.old_out);
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("plan-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();

    // 排版计划：旧目录/别名重叠拒绝；重名顺延避让；阻断与跳过逐行列出。
    let alias = seeded.root.join("old-out-alias");
    std::os::unix::fs::symlink(&seeded.old_out, &alias).unwrap();
    let err = service_b
        .bundle_migration_plan_target("layout", "mix-batch", &alias)
        .err()
        .unwrap();
    assert_eq!(err.stable_code(), "service.fault.migration.target_overlap");
    let layout_out = seeded.root.join("plan-layout-out");
    std::fs::create_dir_all(&layout_out).unwrap();
    std::fs::write(layout_out.join("续跑.png"), b"user-existing").unwrap();
    let layout_plan = service_b
        .bundle_migration_plan_target("layout", "mix-batch", &layout_out)
        .unwrap();
    let layout_row = |id: &str| {
        layout_plan
            .rows
            .iter()
            .find(|row| row.row_id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(layout_row("mix:r1").action, "skip");
    assert_eq!(layout_row("mix:r2").action, "skip");
    assert_eq!(layout_row("mix:r3").action, "blocked");
    let r4 = layout_row("mix:r4");
    assert_eq!(r4.action, "write");
    assert_eq!(
        r4.file_name.as_deref(),
        Some("续跑-1.png"),
        "重名应顺延避让"
    );
    assert!(
        r4.old_destination
            .as_deref()
            .is_some_and(|p| p.contains("old-out"))
    );

    // 确认只接纳原计划；重复确认返回已接纳状态且不推进代次。
    let err = service_b
        .bundle_migration_confirm_target("layout", "mix-batch", &layout_out, "deadbeef")
        .err()
        .unwrap();
    assert_eq!(err.stable_code(), "service.stale.migration.plan");
    let confirmed = service_b
        .bundle_migration_confirm_target(
            "layout",
            "mix-batch",
            &layout_out,
            &layout_plan.plan_digest,
        )
        .unwrap();
    assert!(!confirmed.already_confirmed);
    assert_eq!(confirmed.authorized, vec!["mix:r4".to_string()]);
    assert_eq!(confirmed.skipped.len(), 2);
    assert_eq!(
        confirmed.blocked,
        vec![(
            "mix:r3".to_string(),
            "migration.needs_reconcile".to_string()
        )]
    );
    let archive = service_b.archive().unwrap();
    let gen_after = archive
        .migration_batch("layout", "mix-batch")
        .unwrap()
        .unwrap()
        .generation;
    let repeat = service_b
        .bundle_migration_confirm_target(
            "layout",
            "mix-batch",
            &layout_out,
            &layout_plan.plan_digest,
        )
        .unwrap();
    assert!(repeat.already_confirmed);
    assert_eq!(
        archive
            .migration_batch("layout", "mix-batch")
            .unwrap()
            .unwrap()
            .generation,
        gen_after,
        "重复确认不重复推进代次"
    );
    drop(archive);
    service_b.close_archive().unwrap();
    drop(service_b);

    // 落盘后重开：有效计划保留，可手动继续并写出确认目标（用户同名文件不覆盖）。
    let service_c = EditorService::new();
    service_c.set_data_root(data_b.clone());
    service_c.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    service_c.boot_and_attach(&data_b).unwrap();
    let ran = service_c.layout_export_run("mix-batch").unwrap();
    let r4_after = ran.rows.iter().find(|row| row.row_id == "mix:r4").unwrap();
    assert_eq!(r4_after.state, RowState::Published);
    assert_eq!(
        r4_after.bytes,
        Some(
            r4.planned_target
                .as_deref()
                .map(|p| std::fs::metadata(p).unwrap().len())
                .unwrap()
        )
    );
    assert_eq!(
        std::fs::read(layout_out.join("续跑.png")).unwrap(),
        b"user-existing",
        "既有同名文件不得被覆盖"
    );
    let planned_layout = PathBuf::from(r4.planned_target.clone().unwrap());
    let image = image::load_from_memory(&std::fs::read(&planned_layout).unwrap()).unwrap();
    assert_eq!(image.dimensions(), (320, 240));

    // 照片计划：两行按序规划，逐行列出实际旧目的地；确认后并发出现同名文件只停住该行。
    let photo_out = seeded.root.join("plan-photo-out");
    std::fs::create_dir_all(&photo_out).unwrap();
    std::fs::write(photo_out.join("A-sample.png"), b"user-photo").unwrap();
    let photo_plan = service_c
        .bundle_migration_plan_target("photo", &photo_batch, &photo_out)
        .unwrap();
    assert_eq!(photo_plan.rows.len(), 2);
    assert!(photo_plan.rows.iter().all(|row| row.action == "write"));
    assert!(
        photo_plan
            .rows
            .iter()
            .all(|row| row.old_destination.is_some()),
        "计划应保留每行实际旧目的地"
    );
    let find_row = |plan: &lumicraft_service::backup::bundle::migration::MigrationTargetPlan,
                    tag: &str| {
        plan.rows
            .iter()
            .find(|row| {
                row.file_name
                    .as_deref()
                    .is_some_and(|name| name.contains(tag))
                    || row
                        .old_destination
                        .as_deref()
                        .is_some_and(|dest| dest.contains(tag))
            })
            .unwrap()
            .clone()
    };
    let plan_a = find_row(&photo_plan, "A-sample");
    let plan_b = find_row(&photo_plan, "B-sample");
    assert_ne!(
        plan_a.file_name.as_deref(),
        Some("A-sample.png"),
        "既有同名应顺延避让"
    );
    let confirmed_photo = service_c
        .bundle_migration_confirm_target("photo", &photo_batch, &photo_out, &photo_plan.plan_digest)
        .unwrap();
    assert!(!confirmed_photo.already_confirmed);
    assert_eq!(confirmed_photo.authorized.len(), 2);
    // 确认后并发出现另一行同名文件：该行停住等待重新核对，其余行按规格出片。
    let late_b = photo_out.join("B-sample.png");
    std::fs::write(&late_b, b"late-same-name").unwrap();
    let photo_active = service_c.export_continue(&photo_batch).unwrap();
    let done = service_c.export_drive(photo_active).unwrap();
    assert!(done.done);
    let published: Vec<_> = done
        .items
        .iter()
        .filter(|item| {
            matches!(
                item.state,
                lumicraft_service::batch_export::BatchItemState::Published { .. }
            )
        })
        .collect();
    assert_eq!(
        published.len(),
        1,
        "仅无冲突行发布：{:?}",
        done.items
            .iter()
            .map(|i| format!("{:?}", i.state))
            .collect::<Vec<_>>()
    );
    assert!(
        done.items.iter().any(|item| matches!(&item.state, lumicraft_service::batch_export::BatchItemState::Failed { reason, .. } if reason.contains("target_exists"))),
        "同名冲突行应停住并报告 target_exists"
    );
    assert_eq!(std::fs::read(&late_b).unwrap(), b"late-same-name");
    assert_eq!(
        std::fs::read(photo_out.join("A-sample.png")).unwrap(),
        b"user-photo"
    );
    let planned_a = PathBuf::from(plan_a.planned_target.unwrap());
    assert!(planned_a.exists(), "授权行应按计划文件名出片");
    let decoded = image::load_from_memory(&std::fs::read(&planned_a).unwrap()).unwrap();
    assert_eq!(decoded.dimensions(), (48, 32));
    let stored = service_c
        .archive()
        .unwrap()
        .migration_batch("photo", &photo_batch)
        .unwrap()
        .unwrap();
    let row_b = stored
        .rows
        .iter()
        .find(|row| row.file_name.contains("B-sample"))
        .unwrap();
    assert!(!row_b.confirmed, "冲突行应取消授权等待重新核对");
    assert_eq!(row_b.reason, "migration.target_exists");
    let _ = plan_b;
    assert_eq!(
        snapshot_dir(&seeded.old_out),
        old_out_before,
        "旧目录保持只读"
    );
    service_c.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn migration_target_dir_replaced_after_confirm_stops_and_replans() {
    let seeded = seed_source("dir-replace");
    let bundle_dir = seeded.root.join("backup.bundle");
    seeded
        .service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("replace-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    let old_out_before = snapshot_dir(&seeded.old_out);
    let target = seeded.root.join("replace-out");
    std::fs::create_dir_all(&target).unwrap();
    let plan = service_b
        .bundle_migration_plan_target("layout", "mix-batch", &target)
        .unwrap();
    service_b
        .bundle_migration_confirm_target("layout", "mix-batch", &target, &plan.plan_digest)
        .unwrap();
    // 确认后目录被替换（同路径新目录、身份不同）：受影响行停住，不写入新目录或旧目录。
    let moved = seeded.root.join("replace-out-old");
    std::fs::rename(&target, &moved).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    let ran = service_b.layout_export_run("mix-batch").unwrap();
    let r4 = ran.rows.iter().find(|row| row.row_id == "mix:r4").unwrap();
    assert_eq!(
        r4.state,
        RowState::NeedsReconcile,
        "r4 reason={:?}",
        r4.reason
    );
    assert_eq!(r4.reason.as_deref(), Some("migration.target_changed"));
    assert_eq!(
        std::fs::read_dir(&target).unwrap().flatten().count(),
        0,
        "被替换目录不得写入"
    );
    assert_eq!(
        std::fs::read_dir(&moved).unwrap().flatten().count(),
        0,
        "旧目录身份不再被写入"
    );
    assert_eq!(snapshot_dir(&seeded.old_out), old_out_before);
    // 受影响行重新规划并确认后按新身份写出。
    let replan = service_b
        .bundle_migration_plan_target("layout", "mix-batch", &target)
        .unwrap();
    assert!(
        replan
            .rows
            .iter()
            .any(|row| row.row_id == "mix:r4" && row.action == "write"),
        "受影响行应可重新规划：{:?}",
        replan
            .rows
            .iter()
            .map(|r| (r.row_id.clone(), r.action.clone(), r.reason.clone()))
            .collect::<Vec<_>>()
    );
    service_b
        .bundle_migration_confirm_target("layout", "mix-batch", &target, &replan.plan_digest)
        .unwrap();
    let rerun = service_b.layout_export_run("mix-batch").unwrap();
    let r4 = rerun
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r4")
        .unwrap();
    assert_eq!(r4.state, RowState::Published);
    assert_eq!(std::fs::read_dir(&target).unwrap().flatten().count(), 1);
    service_b.close_archive().unwrap();
    let _ = seeded.asset_id;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn daily_export_remembers_confirmed_dir_and_restore_still_requires_new_target() {
    let seeded = seed_source("export-dir-pref");
    seeded.service_a.set_data_root(seeded.data_a.clone());
    assert_eq!(seeded.service_a.default_export_directory(), None);

    // 照片日常导出确认目录 A 后成为默认；换到 B 后更新。
    let dir_a = seeded.root.join("daily-a");
    let dir_b = seeded.root.join("daily-b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let _ = export_current_png(&seeded.service_a, &dir_a);
    let first = seeded.service_a.default_export_directory().unwrap();
    assert_eq!(
        first.path,
        std::fs::canonicalize(&dir_a).unwrap().to_string_lossy()
    );
    assert!(first.available);
    let _ = export_current_png(&seeded.service_a, &dir_b);
    let changed = seeded.service_a.default_export_directory().unwrap();
    assert_eq!(
        changed.path,
        std::fs::canonicalize(&dir_b).unwrap().to_string_lossy()
    );
    assert!(changed.available);

    // 重启后仍记住上次确认目录。
    seeded.service_a.close_archive().unwrap();
    let service_r = EditorService::new();
    service_r.set_data_root(seeded.data_a.clone());
    service_r.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    service_r.boot_and_attach(&seeded.data_a).unwrap();
    let reopened = service_r.default_export_directory().unwrap();
    assert_eq!(reopened.path, changed.path);
    assert!(reopened.available);
    service_r
        .open_group(&[seeded.source_a.clone(), seeded.source_b.clone()])
        .unwrap();

    // 目录离线时保留路径并标记不可用，用户改选 C 后恢复为可用默认值。
    let offline = seeded.root.join("daily-b-offline");
    std::fs::rename(&dir_b, &offline).unwrap();
    let missing = service_r.default_export_directory().unwrap();
    assert_eq!(missing.path, changed.path);
    assert!(!missing.available, "离线目录应提示改选");
    let dir_c = seeded.root.join("daily-c");
    std::fs::create_dir_all(&dir_c).unwrap();
    let _ = export_current_png(&service_r, &dir_c);
    let reselected = service_r.default_export_directory().unwrap();
    assert_eq!(
        reselected.path,
        std::fs::canonicalize(&dir_c).unwrap().to_string_lossy()
    );
    assert!(reselected.available);

    // 排版整幅出片确认目录 D 后同样成为默认。
    let dir_d = seeded.root.join("daily-layout-d");
    std::fs::create_dir_all(&dir_d).unwrap();
    service_r
        .layout_export_freeze(&seeded.asset_id, &dir_d, 320, "png", "作品")
        .unwrap();
    let layout_default = service_r.default_export_directory().unwrap();
    assert_eq!(
        layout_default.path,
        std::fs::canonicalize(&dir_d).unwrap().to_string_lossy()
    );
    assert!(layout_default.available);

    // 含未完成照片队列与排版票的完整备份恢复到新数据目录：本机偏好不随包迁移。
    let pause_dir = seeded.root.join("daily-paused");
    let photo_batch = pause_photo_queue(&service_r, &pause_dir);
    let bundle_dir = seeded.root.join("pref-backup.bundle");
    service_r
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let data_b = seeded.root.join("pref-data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    service_b.set_coretext_binary(Some(fake_glyphs(&seeded.root)));
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    let originals_target = seeded.root.join("pref-originals");
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&originals_target),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    assert_eq!(
        service_b.default_export_directory(),
        None,
        "默认目录是本机偏好，不随完整备份迁移"
    );
    let status = service_b.bundle_migration_status().unwrap().unwrap();
    assert!(
        status
            .batches
            .iter()
            .any(|batch| batch.queue_kind == "photo"
                && batch.batch_id == photo_batch
                && batch.paused)
    );
    let err = service_b.export_continue(&photo_batch).err().unwrap();
    assert_eq!(
        err.stable_code(),
        "service.fault.migration.paused",
        "完整恢复的队列仍须先确认新目标"
    );
    // V4-11/14：任务视图复用同一迁移判定：暂停队列逐行说明、不承诺继续且只读核对不写入旧目录。
    let old_entries = std::fs::read_dir(&pause_dir).unwrap().flatten().count();
    let paused_view = service_b.export_task_view(None, Some(&photo_batch));
    assert_eq!(paused_view.state, "durable");
    assert!(paused_view.paused_reason.is_some());
    assert!(!paused_view.can_continue);
    assert!(
        paused_view
            .rows
            .iter()
            .filter(|row| row.status != "published")
            .all(|row| !row.resumable
                && row
                    .note
                    .as_deref()
                    .is_some_and(|note| note.contains("迁移已暂停")))
    );
    assert_eq!(
        std::fs::read_dir(&pause_dir).unwrap().flatten().count(),
        old_entries,
        "暂停迁移的只读任务视图不向旧目录写入"
    );
    let err = service_b.layout_export_run("mix-batch").err().unwrap();
    assert_eq!(err.stable_code(), "service.fault.migration.paused");
    service_b.close_archive().unwrap();
    drop(service_b);
    service_r.close_archive().unwrap();
    drop(service_r);
    let _ = std::fs::remove_dir_all(&seeded.root);
    let _ = std::fs::remove_dir_all(&data_b);
}

#[test]
fn invalid_bundle_keeps_existing_library_usable() {
    let seeded = seed_source("invalid");
    let bad_bundle = seeded.root.join("broken.bundle");
    std::fs::create_dir_all(&bad_bundle).unwrap();
    std::fs::write(bad_bundle.join("manifest.json"), b"{not-json").unwrap();
    let error = seeded.service_a.bundle_precheck(&bad_bundle).err().unwrap();
    assert!(
        error.stable_code().starts_with("service.backup."),
        "{}",
        error.stable_code()
    );
    // 原库仍可用：修法、排版作品与来源保持可读，确认流程未被破坏。
    let doc = seeded.service_a.layout_open(&seeded.asset_id).unwrap();
    assert_eq!(doc.revision, seeded.doc_rev);
    assert!(seeded.old_out.exists());
    let reopened = seeded
        .service_a
        .open_group_with_source(std::slice::from_ref(&seeded.source_a), OpenSource::Files)
        .unwrap();
    assert_ne!(
        reopened["workspace"]["workspaceId"].as_str().unwrap_or(""),
        ""
    );
    let exposure = seeded
        .service_a
        .document()
        .unwrap()
        .global
        .f32(&lumicraft_core::spec_for_str("exposure.ev").unwrap().key);
    assert!((exposure - 0.45).abs() < 1e-6);
    let _ = (
        SourceBinding::new(seeded.source_a.clone(), seeded.sha_a.clone()),
        &seeded.data_a,
    );
    std::fs::remove_dir_all(&seeded.root).ok();
}
