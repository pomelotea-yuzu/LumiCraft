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
        "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\n[ -n \"$raster\" ] || exit 3\nprintf 'LCGLYPH1 8 4\\n' > \"$raster\"\nhead -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\n",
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
    assert_eq!(
        batch.target_dir.as_deref(),
        Some(new_out.to_string_lossy().as_ref())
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
