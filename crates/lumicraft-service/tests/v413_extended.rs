//! V4-13 补充服务路径：栈手势与蒙版解绑、小图失效与预算、序列同步/副本、冻结导出票。
#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]

use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, GradientEnd, LOCAL_LUT_INTERPRETATION, LocalLutRef,
    LutStackEntry, LutStackSegment, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
    ParamValue,
};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::faults::FaultPoint;
use lumicraft_service::preview::RejectReason;
use lumicraft_service::sync::{SyncRowChoice, SyncRowConflictAction};
use lumicraft_service::{
    EditPatch, EditorService, LutPatch, LutPatchSelection, Observation, OutputFormat,
    PreviewDecision, PreviewEvent, StyleThumbRequest, SyncOutcome, SyncRequest, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v413-ext-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write_png(path: &Path, width: u32, height: u32) {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            (24 + x * 10).min(255) as u8,
            (30 + y * 10).min(255) as u8,
            (40 + (x + y) * 4).min(255) as u8,
            255,
        ])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes.into_inner()).unwrap();
}

fn write_jpeg(path: &Path, width: u32, height: u32) {
    let image = RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            (24 + x * 10).min(255) as u8,
            (30 + y * 10).min(255) as u8,
            (40 + (x + y) * 4).min(255) as u8,
        ])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut bytes, ImageFormat::Jpeg)
        .unwrap();
    fs::write(path, bytes.into_inner()).unwrap();
}

fn cube_text(boost: f32) -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                let _ = writeln!(
                    out,
                    "{:.6} {:.6} {:.6}",
                    (r as f32 * boost).min(1.0),
                    (g as f32 * (1.0 - boost * 0.25)).max(0.0),
                    (b as f32 * 0.8 + 0.1 * (1 - r) as f32).min(1.0)
                );
            }
        }
    }
    out
}

fn import_lut(service: &EditorService, root: &Path, name: &str, boost: f32) -> (String, String) {
    let path = root.join(format!("{name}.cube"));
    fs::write(&path, cube_text(boost)).unwrap();
    let out = service.lut_library().unwrap().import(&path, name).unwrap();
    (out.asset.asset_id, out.asset.content_sha256)
}

fn entry(id: u32, digest: &str, strength: u8, enabled: bool) -> LutStackEntry {
    let mut entry =
        LutStackEntry::new(id, digest.to_string(), LOCAL_LUT_INTERPRETATION, strength).unwrap();
    entry.enabled = enabled;
    entry
}

fn stack(entries: Vec<LutStackEntry>) -> LutStackSegment {
    LutStackSegment {
        version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
        entries,
    }
}

fn mask_segment(name: &str) -> ManualMaskSegment {
    let component = MaskComponent {
        id: 1,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Linear {
            start: GradientEnd { x: 0.0, y: 0.0 },
            end: GradientEnd { x: 24.0, y: 0.0 },
        },
    };
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: name.to_string(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
}

#[test]
fn stack_gesture_commit_cancel_undo_and_mask_delete_restores_both() {
    let root = dir("gesture");
    let photo = root.join("photo.png");
    write_png(&photo, 24, 20);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&photo).unwrap();
    let (_a_id, digest_a) = import_lut(&service, &root, "a", 0.45);
    let (_b_id, digest_b) = import_lut(&service, &root, "b", 0.85);

    service
        .set_lut_stack(Some(stack(vec![entry(1, &digest_a, 100, true)])))
        .unwrap();
    let revision = service.revision().unwrap();

    // 拖动中多次草稿只落一次确认修订，末值生效。
    let token = service.begin_lut_stack_gesture().unwrap();
    let mut draft = service.document().unwrap().lut_stack.unwrap();
    draft.entries[0].strength_percent = 40;
    service.draft_lut_stack(token, Some(draft.clone())).unwrap();
    draft.entries[0].strength_percent = 70;
    service.draft_lut_stack(token, Some(draft)).unwrap();
    let outcome = service.commit_lut_stack_gesture(token).unwrap();
    assert!(outcome.changed());
    assert_eq!(service.revision().unwrap(), revision + 1);
    assert_eq!(
        service.document().unwrap().lut_stack.unwrap().entries[0].strength_percent,
        70
    );

    // 取消手势恢复已确认值，不推进修订。
    let token = service.begin_lut_stack_gesture().unwrap();
    let mut cancelled = service.document().unwrap().lut_stack.unwrap();
    cancelled.entries[0].strength_percent = 15;
    service.draft_lut_stack(token, Some(cancelled)).unwrap();
    service.cancel_lut_stack_gesture(token).unwrap();
    assert_eq!(service.revision().unwrap(), revision + 1);
    assert_eq!(
        service.document().unwrap().lut_stack.unwrap().entries[0].strength_percent,
        70
    );

    // 零强度停用后再次启用、撤销与重做。
    let mut zero = service.document().unwrap().lut_stack.unwrap();
    zero.entries[0].strength_percent = 0;
    service.set_lut_stack(Some(zero)).unwrap();
    assert!(!service.lut_stack_view().unwrap().entries[0].effective);
    let mut enabled = service.document().unwrap().lut_stack.unwrap();
    enabled.entries[0].strength_percent = 55;
    service.set_lut_stack(Some(enabled)).unwrap();
    assert!(service.lut_stack_view().unwrap().entries[0].effective);
    service.undo().unwrap();
    assert_eq!(
        service.document().unwrap().lut_stack.unwrap().entries[0].strength_percent,
        0
    );
    service.redo().unwrap();
    assert_eq!(
        service.document().unwrap().lut_stack.unwrap().entries[0].strength_percent,
        55
    );

    // 蒙版删除：受引用条目与蒙版在同一批更新，一步撤销一起恢复。
    service
        .set_manual_masks(Some(mask_segment("天空")))
        .unwrap();
    service.commit().unwrap();
    let mut masked = entry(7, &digest_b, 60, true);
    masked.mask_id = Some(1);
    service
        .set_lut_stack(Some(stack(vec![entry(1, &digest_a, 55, true), masked])))
        .unwrap();
    service.set_manual_masks_and_unbind_luts(None, 1).unwrap();
    service.commit().unwrap();
    let removed = service.document().unwrap();
    assert!(removed.manual_masks.is_none());
    assert_eq!(removed.lut_stack.as_ref().unwrap().entries.len(), 1);
    service.undo().unwrap();
    let restored = service.document().unwrap();
    assert!(restored.manual_masks.is_some());
    let entries = &restored.lut_stack.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].mask_id, Some(1));
}

fn thumb_key(service: &EditorService, item: &str, action: &str, entry_id: Option<u32>) -> String {
    let out = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: item.to_string(),
            lut_action: Some(action.to_string()),
            lut_entry_id: entry_id,
            size: Some(64),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert!(out.bytes > 0);
    assert!(service.release_style_thumbnail(out.token));
    out.key
}

#[test]
fn thumbnails_invalidate_on_edits_and_table_changes_and_respect_ipc_budget() {
    let root = dir("thumb");
    let photo = root.join("photo.jpg");
    write_jpeg(&photo, 32, 24);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&photo).unwrap();
    let (a_id, digest_a) = import_lut(&service, &root, "a", 0.5);
    let (b_id, digest_b) = import_lut(&service, &root, "b", 0.9);
    let item_a = format!("lut:{a_id}");
    let item_b = format!("lut:{b_id}");

    // 同键复用缓存；修订或底图内容变化后必须换键。
    let first = thumb_key(&service, &item_a, "append", None);
    assert_eq!(first, thumb_key(&service, &item_a, "append", None));
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let after_light = thumb_key(&service, &item_a, "append", None);
    assert_ne!(first, after_light, "修订变化后小图键应失效");
    service
        .set_param("tone.contrast", ParamValue::F32(0.2))
        .unwrap();
    service.commit().unwrap();
    let after_light2 = thumb_key(&service, &item_a, "append", None);
    assert_ne!(after_light, after_light2, "基础光色变化应改变小图");

    // 加入与换表：栈底内容或目标表变化都会改变键。
    service
        .set_lut_stack(Some(stack(vec![entry(1, &digest_a, 100, true)])))
        .unwrap();
    let entry_id = service.document().unwrap().lut_stack.unwrap().entries[0].id;
    let appended = thumb_key(&service, &item_b, "append", None);
    let replaced = thumb_key(&service, &item_a, "replace", Some(entry_id));
    assert_ne!(appended, replaced);
    let mut weaker = service.document().unwrap().lut_stack.unwrap();
    weaker.entries[0].strength_percent = 35;
    service.set_lut_stack(Some(weaker)).unwrap();
    let after_strength = thumb_key(&service, &item_b, "append", None);
    assert_ne!(appended, after_strength);
    assert!(
        service.archive().unwrap().all_lut_assets().unwrap().len() >= 2,
        "两张表已导入"
    );
    let _ = digest_b;

    // 低 IPC 预算：小图生成返回明确超限原因且不留下未归还租约。
    let tiny = EditorService::with_config(
        BudgetConfig {
            max_ipc_bytes: 64,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    tiny.attach_archive(&root.join("tiny-data")).unwrap();
    tiny.open(&photo).unwrap();
    let error = tiny
        .style_thumbnail(&StyleThumbRequest {
            item_id: "builtin:soft-warm.v1".to_string(),
            size: Some(64),
            ..StyleThumbRequest::default()
        })
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.budget.over_limit.ipc_copy");
    assert_eq!(tiny.style_thumbnail_outstanding(), 0);
    let ok = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: "builtin:soft-warm.v1".to_string(),
            size: Some(64),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert!(service.release_style_thumbnail(ok.token));
    assert!(!service.release_style_thumbnail(ok.token));
    assert_eq!(service.style_thumbnail_outstanding(), 0);
}

fn sync_request(service: &EditorService, target: String) -> SyncRequest {
    let ws = service.workspace_snapshot().unwrap();
    SyncRequest {
        workspace_id: ws.id.clone(),
        source_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![target],
        keys: Vec::new(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut: LutPatchSelection::FromSource,
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

#[test]
fn sync_and_edit_copy_carry_full_lut_sequence() {
    let root = dir("sync");
    let first = root.join("a.png");
    let second = root.join("b.png");
    write_png(&first, 20, 16);
    write_png(&second, 20, 16);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open_group(&[first, second]).unwrap();
    let (_a_id, digest_a) = import_lut(&service, &root, "a", 0.4);
    let (_b_id, digest_b) = import_lut(&service, &root, "b", 0.9);
    let target = service.workspace_snapshot().unwrap().wire()["entries"][1]["photoId"]
        .as_str()
        .unwrap()
        .to_string();
    // 目标先有旧单槽，确认同步序列应替换整组并清除旧槽。
    service.activate_photo(&target).unwrap();
    let legacy = LocalLutRef::new(digest_a.clone(), LOCAL_LUT_INTERPRETATION, 30).unwrap();
    service.apply_lut_patch(&legacy).unwrap();
    let source = service.workspace_snapshot().unwrap().wire()["entries"][0]["photoId"]
        .as_str()
        .unwrap()
        .to_string();
    service.activate_photo(&source).unwrap();

    let source_stack = stack(vec![
        entry(1, &digest_a, 85, true),
        entry(2, &digest_b, 40, true),
    ]);
    service.set_lut_stack(Some(source_stack)).unwrap();
    let job = service
        .sync_begin(sync_request(&service, target.clone()))
        .unwrap();
    let LutPatch::Sequence(sequence) = job.patch.local_lut.clone().unwrap() else {
        panic!("同步应携带全图 LUT 序列补丁");
    };
    assert_eq!(sequence.items.len(), 2);
    assert_eq!(sequence.items[0].content_sha256, digest_a);
    assert_eq!(sequence.items[0].strength_percent, 85);
    assert_eq!(sequence.items[1].content_sha256, digest_b);
    // 目标已有旧单槽：默认按普通冲突跳过，目标保持原样。
    let skipped = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        skipped.items[0].outcome,
        SyncOutcome::Skipped { reason } if reason == "sync.ordinary_conflict"
    ));

    // 明确替换整行后重试同一序列：目标旧单槽被清除并写入有序栈。
    let mut replace = sync_request(&service, target.clone());
    replace.row_actions = vec![SyncRowChoice {
        photo_id: target.clone(),
        variant_id: None,
        action: SyncRowConflictAction::Replace,
    }];
    let job = service.sync_begin(replace).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }),
        "明确替换应保存目标: {:?}",
        batch.items[0].outcome
    );

    service.activate_photo(&target).unwrap();
    let synced = service.document().unwrap();
    assert!(synced.local_lut.is_none(), "同步序列替换旧单槽");
    let entries = &synced.lut_stack.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].content_sha256, digest_a);
    assert_eq!(entries[0].strength_percent, 85);
    assert_eq!(entries[1].content_sha256, digest_b);

    // 编辑副本携带同一序列，只读预读可见完整条目。
    let copy_path = root.join("carry.lcedit");
    service.edit_copy_save(&copy_path).unwrap();
    let summary = service.edit_copy_inspect(&copy_path).unwrap();
    assert_eq!(summary.source_file_name, "b.png");
    let (_copy, document) = lumicraft_service::backup::edit_copy::read_copy(&copy_path).unwrap();
    let copied = document.lut_stack.as_ref().unwrap();
    assert_eq!(copied.entries.len(), 2);
    assert_eq!(copied.entries[0].content_sha256, digest_a);
    assert_eq!(copied.entries[0].strength_percent, 85);
    assert_eq!(copied.entries[1].content_sha256, digest_b);
    assert_eq!(copied.entries[1].strength_percent, 40);
    let _ = service.flush_saves(Duration::from_secs(10));
}

fn export_request(service: &EditorService, out: &Path) -> BatchExportRequest {
    let ws = service.workspace_snapshot().unwrap();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    }
}

fn export_pixels(service: &EditorService, out: &Path) -> Vec<u8> {
    fs::create_dir_all(out).unwrap();
    let batch = match service.export_begin(&export_request(service, out)).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("导出不应忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "导出应发布成片: {:?}",
        done.items[0].state
    );
    let image = image::open(out.join("a.png")).unwrap().to_rgba8();
    image.into_raw()
}

#[test]
fn frozen_export_ticket_keeps_stack_after_edit_and_ignores_disabled_bad_entry() {
    let root = dir("export");
    let photo = root.join("a.png");
    write_png(&photo, 24, 18);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open_group(&[photo]).unwrap();
    let (_a_id, digest_a) = import_lut(&service, &root, "a", 0.35);
    let (_b_id, digest_b) = import_lut(&service, &root, "b", 0.9);
    let original = stack(vec![
        entry(1, &digest_a, 80, true),
        entry(2, &digest_b, 50, true),
    ]);
    service.set_lut_stack(Some(original.clone())).unwrap();
    let photo_id = service.workspace_snapshot().unwrap().current.unwrap();

    // 入队后改序与强度：票面计划身份冻结，成片仍按原序列。
    let out1 = root.join("out1");
    fs::create_dir_all(&out1).unwrap();
    let batch = match service
        .export_begin(&export_request(&service, &out1))
        .unwrap()
    {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("导出不应忙"),
    };
    let frozen = service.export_ticket_frozen_for_test(&photo_id).unwrap();
    let swapped = stack(vec![
        entry(1, &digest_b, 100, true),
        entry(2, &digest_a, 20, true),
    ]);
    service.set_lut_stack(Some(swapped.clone())).unwrap();
    assert_eq!(
        service.export_ticket_frozen_for_test(&photo_id).unwrap(),
        frozen,
        "编辑不得改变已冻结票的计划身份"
    );
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "冻结票应成功出片"
    );
    let frozen_pixels = image::open(out1.join("a.png"))
        .unwrap()
        .to_rgba8()
        .into_raw();

    service.set_lut_stack(Some(original)).unwrap();
    let original_pixels = export_pixels(&service, &root.join("out2"));
    assert_eq!(frozen_pixels, original_pixels, "成片应按入队时原序列");

    service.set_lut_stack(Some(swapped)).unwrap();
    let swapped_pixels = export_pixels(&service, &root.join("out3"));
    assert_ne!(original_pixels, swapped_pixels, "换序后成片应变化");

    // 无贡献的停用坏表：整批继续出片且像素等于仅剩生效项。
    let mut bad_disabled = entry(9, &"f".repeat(64), 100, true);
    bad_disabled.enabled = false;
    service
        .set_lut_stack(Some(stack(vec![
            entry(1, &digest_a, 80, true),
            bad_disabled,
        ])))
        .unwrap();
    let with_bad = export_pixels(&service, &root.join("out4"));
    service
        .set_lut_stack(Some(stack(vec![entry(1, &digest_a, 80, true)])))
        .unwrap();
    let only_good = export_pixels(&service, &root.join("out5"));
    assert_eq!(with_bad, only_good);
}

#[test]
fn concurrent_background_thumbnails_do_not_evict_each_other_or_block_session() {
    let root = dir("thumb-concurrent");
    let photo = root.join("photo.png");
    write_png(&photo, 1400, 1000);
    let service = std::sync::Arc::new(EditorService::new());
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&photo).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
    let mut handles = Vec::new();
    for (index, item) in [
        "builtin:soft-warm.v1",
        "builtin:cool-clear.v1",
        "builtin:mono-contrast.v1",
    ]
    .into_iter()
    .enumerate()
    {
        let service = std::sync::Arc::clone(&service);
        let barrier = std::sync::Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let out = service
                .style_thumbnail(&StyleThumbRequest {
                    item_id: item.to_string(),
                    size: Some(96),
                    ..StyleThumbRequest::default()
                })
                .map_err(|error| (index, error.stable_code().clone()))?;
            let released = service.release_style_thumbnail(out.token);
            Ok::<_, (usize, String)>((out.bytes, released))
        }));
    }
    barrier.wait();
    for handle in handles {
        let (bytes, released) = handle.join().unwrap().expect("并发小图应全部成功");
        assert!(bytes > 0);
        assert!(released);
    }
    assert_eq!(service.style_thumbnail_outstanding(), 0);
}

#[test]
fn ordinary_fit_gesture_preview_with_lut_stack() {
    let root = dir("fit-gesture");
    let photo = root.join("photo.jpg");
    write_jpeg(&photo, 32, 24);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&photo).unwrap();
    let (_asset_id, digest) = import_lut(&service, &root, "a", 0.5);
    service
        .set_lut_stack(Some(stack(vec![entry(1, &digest, 100, true)])))
        .unwrap();
    let viewport = ViewportSignature {
        width: 400,
        height: 300,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    };
    let published = service.publish_viewport(1, viewport).unwrap();
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(
            token,
            1,
            1,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.3),
            }],
        )
        .unwrap();
    let decision = service
        .request_preview_published_scoped(
            1,
            published,
            lumicraft_core::RenderTarget::Fit {
                width: 400,
                height: 300,
            },
            Observation::After,
            Some(1),
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    assert_eq!(task.local_lut.len(), 1);
    let frame = service
        .execute_preview(&task)
        .expect("普通图适窗手势候选应包含 LUT");
    assert!(frame.pixels.width > 0);
    service.draft_cancel_intent(1).unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
}

#[test]
fn delayed_lut_stack_gesture_cancel_discards_late_frame_and_confirm_applies() {
    let root = dir("slow-gesture");
    let photo = root.join("photo.png");
    write_png(&photo, 64, 48);
    let faults =
        FaultInjector::none().with_delay(FaultPoint::BeforeExecute, Duration::from_millis(180));
    let service = EditorService::with_config(BudgetConfig::default(), faults);
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&photo).unwrap();
    let (_a, digest_a) = import_lut(&service, &root, "a", 0.45);
    let (_b, digest_b) = import_lut(&service, &root, "b", 0.85);
    let initial = stack(vec![entry(1, &digest_a, 100, true)]);
    service.set_lut_stack(Some(initial)).unwrap();
    let revision = service.revision().unwrap();
    let viewport = ViewportSignature {
        width: 96,
        height: 72,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let published = service.publish_viewport(1, viewport).unwrap();

    // 慢执行在途时取消：迟到候选丢弃，不产生修订。
    let token = service.begin_gesture_intent(1).unwrap();
    let cancelled = stack(vec![entry(1, &digest_a, 40, true)]);
    service
        .draft_apply_intent(token, 1, 1, &[EditPatch::LutStack(Some(cancelled))])
        .unwrap();
    let decision = service
        .request_preview_published_scoped(
            1,
            published,
            lumicraft_core::RenderTarget::Fit {
                width: 96,
                height: 72,
            },
            Observation::After,
            Some(1),
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    assert!(task.identity.gesture.is_some());
    std::thread::scope(|scope| {
        let running = scope.spawn(|| service.execute_preview(&task));
        std::thread::sleep(Duration::from_millis(30));
        service.draft_cancel_intent(1).unwrap();
        let outcome = running.join().unwrap();
        assert!(outcome.is_ok(), "执行本身完成，随后被接纳边界判旧");
        let events = service.complete_preview(task.token, outcome).events;
        assert!(
            matches!(
                events.as_slice(),
                [PreviewEvent::Discarded {
                    reason: RejectReason::StaleEdit,
                    ..
                }]
            ),
            "取消后的迟到候选必须丢弃: {events:?}"
        );
    });
    assert_eq!(service.revision().unwrap(), revision);

    // 新意图确认双 LUT 末值：候选接纳、确认落盘且与帧效果一致。
    let token2 = service.begin_gesture_intent(2).unwrap();
    let confirmed_stack = stack(vec![
        entry(1, &digest_a, 60, true),
        entry(2, &digest_b, 80, true),
    ]);
    service
        .draft_apply_intent(
            token2,
            2,
            1,
            &[EditPatch::LutStack(Some(confirmed_stack.clone()))],
        )
        .unwrap();
    let decision = service
        .request_preview_published_scoped(
            2,
            published,
            lumicraft_core::RenderTarget::Fit {
                width: 96,
                height: 72,
            },
            Observation::After,
            Some(2),
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let outcome = service.execute_preview(&task);
    let events = service.complete_preview(task.token, outcome).events;
    let accepted = events
        .iter()
        .any(|event| matches!(event, PreviewEvent::FrameAccepted(frame) if frame.identity.gesture.is_some()));
    assert!(accepted, "新意图候选应带手势身份被接纳: {events:?}");
    drop(events);
    assert_eq!(service.budget_snapshot().preview_frame, 0);
    let settled = service.draft_commit_intent(token2, 2).unwrap();
    assert_eq!(settled.status, "confirmed");
    assert_eq!(service.revision().unwrap(), revision + 1);
    assert_eq!(service.document().unwrap().lut_stack, Some(confirmed_stack));
}

#[test]
fn empty_mask_lut_with_missing_table_skips_preview() {
    let root = dir("empty-mask");
    let photo = root.join("photo.png");
    write_png(&photo, 64, 48);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&photo).unwrap();
    let mut mask = mask_segment("空范围");
    mask.masks[0].components.clear();
    service.set_manual_masks(Some(mask)).unwrap();
    service.commit().unwrap();
    // 蒙版无来源：该条没有查表贡献，表对象缺失也不阻断预览。
    let mut scoped = entry(1, &"f".repeat(64), 80, true);
    scoped.mask_id = Some(1);
    service.set_lut_stack(Some(stack(vec![scoped]))).unwrap();
    let viewport = ViewportSignature {
        width: 96,
        height: 72,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let published = service.publish_viewport(1, viewport).unwrap();
    let decision = service
        .request_preview_published_scoped(
            1,
            published,
            lumicraft_core::RenderTarget::Fit {
                width: 96,
                height: 72,
            },
            Observation::After,
            None,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    assert_eq!(task.local_lut.len(), 0);
    service
        .execute_preview(&task)
        .expect("空范围 LUT 应在不读取缺失表的情况下预览");
    drop(task);
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
}
