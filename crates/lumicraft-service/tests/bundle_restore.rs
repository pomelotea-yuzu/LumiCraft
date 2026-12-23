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
