//! V4-13 T9/T11/T13：全图 LUT 序列补丁、旧单条确认规则、栈持久化与重连恢复。
#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::field_reassign_with_default
)]

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    COLOR_LUT_KEY, ColorGrade, CreativeStyleSegment, DOCUMENT_SCHEMA_VERSION, EditDocument,
    Framing, GradientMap, LOCAL_LUT_INTERPRETATION, LocalLutRef, LutStackEntry, LutStackSegment,
    StyleComponent, StyleRange, StyleStop,
};
use lumicraft_service::patch::{
    self, FilmPatchSelection, LutPatch, LutPatchSelection, LutSequenceItem, LutSequencePatch,
    PATCH_FORMAT_VERSION_V7,
};
use lumicraft_service::{EditorService, StyleThumbRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-seq-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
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
                    (g as f32 * (1.0 - boost * 0.3)).max(0.0),
                    (b as f32 * 0.8 + 0.1 * r as f32).min(1.0)
                );
            }
        }
    }
    out
}

fn source(name: &str) -> PathBuf {
    let root = dir("source");
    let path = root.join(name);
    let mut bytes = Vec::new();
    {
        use image::{DynamicImage, ImageFormat, RgbaImage};
        let image = RgbaImage::from_fn(10, 8, |x, y| {
            image::Rgba([40 + x as u8 * 12, 50 + y as u8 * 14, 60 + x as u8 * 4, 255])
        });
        DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

fn entry(id: u32, digest_char: char, strength: u8, enabled: bool) -> LutStackEntry {
    let mut entry = LutStackEntry::new(
        id,
        std::iter::repeat_n(digest_char, 64).collect::<String>(),
        LOCAL_LUT_INTERPRETATION,
        strength,
    )
    .unwrap();
    entry.enabled = enabled;
    entry
}

fn stack(entries: Vec<LutStackEntry>) -> LutStackSegment {
    LutStackSegment {
        version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
        entries,
    }
}

fn creative_with_lut_last() -> CreativeStyleSegment {
    let mut style = CreativeStyleSegment::default();
    style.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: StyleComponent {
                enabled: true,
                strength_percent: 80,
            },
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [0, 0, 0],
                },
                StyleStop {
                    position: lumicraft_core::STYLE_TICKS,
                    color: [255, 255, 255],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    style.color_order = vec![
        COLOR_LUT_KEY.to_string(),
        lumicraft_core::COLOR_MATCH_KEY.to_string(),
        lumicraft_core::COLOR_GRADIENT_KEY.to_string(),
        lumicraft_core::COLOR_DUOTONE_KEY.to_string(),
        lumicraft_core::COLOR_SELECTIVE_KEY.to_string(),
        lumicraft_core::COLOR_SPLIT_TONE_KEY.to_string(),
        lumicraft_core::COLOR_FILM_TONE_KEY.to_string(),
    ];
    // 把 LUT 键挪到末尾以模拟旧文档里曾移动过键。
    let lut_key = style.color_order.remove(0);
    style.color_order.push(lut_key);
    style
}

#[test]
fn capture_sequence_keeps_order_flags_and_skips_masked_entries() {
    let mut masked = entry(3, 'c', 100, true);
    masked.mask_id = Some(7);
    let source = EditDocument::baseline().with_lut_stack(Some(stack(vec![
        entry(1, 'a', 80, true),
        entry(2, 'b', 50, false),
        masked,
    ])));
    let captured = patch::capture_lut(&source, LutPatchSelection::FromSource).unwrap();
    let LutPatch::Sequence(sequence) = captured else {
        panic!("expected sequence");
    };
    assert_eq!(sequence.skipped_masked, 1);
    assert_eq!(sequence.items.len(), 2);
    assert_eq!(sequence.items[0].content_sha256, "a".repeat(64));
    assert!(sequence.items[0].enabled);
    assert_eq!(sequence.items[0].strength_percent, 80);
    assert_eq!(sequence.items[1].content_sha256, "b".repeat(64));
    assert!(!sequence.items[1].enabled);
    assert_eq!(sequence.items[1].strength_percent, 50);

    // 全部为蒙版条目：保留目标、不写序列。
    let mut only = entry(1, 'a', 100, true);
    only.mask_id = Some(3);
    let masked_source = EditDocument::baseline().with_lut_stack(Some(stack(vec![only])));
    assert_eq!(
        patch::capture_lut(&masked_source, LutPatchSelection::FromSource),
        Some(LutPatch::Skip)
    );
    // 未选与明确清空是独立意图。
    assert_eq!(
        patch::capture_lut(&source, LutPatchSelection::Unselected),
        None
    );
    assert_eq!(
        patch::capture_lut(&source, LutPatchSelection::Reset),
        Some(LutPatch::Reset)
    );
    // 旧单槽语义保留。
    let legacy_ref = LocalLutRef::new("a".repeat(64), LOCAL_LUT_INTERPRETATION, 70).unwrap();
    let legacy = EditDocument::baseline().with_local_lut(Some(legacy_ref.clone()));
    assert_eq!(
        patch::capture_lut(&legacy, LutPatchSelection::FromSource),
        Some(LutPatch::Set(legacy_ref))
    );
}

#[test]
fn sequence_patch_replaces_stack_resets_first_anchor_and_keeps_existing_order() {
    let sequence = LutSequencePatch {
        items: vec![
            LutSequenceItem {
                content_sha256: "a".repeat(64),
                interpretation: LOCAL_LUT_INTERPRETATION.to_string(),
                strength_percent: 80,
                enabled: true,
            },
            LutSequenceItem {
                content_sha256: "b".repeat(64),
                interpretation: "style.lut.srgb_linear.v1".to_string(),
                strength_percent: 0,
                enabled: false,
            },
        ],
        skipped_masked: 1,
    };
    let mut patch_doc = patch::AdjustmentPatch {
        format_version: PATCH_FORMAT_VERSION_V7,
        entries: std::collections::BTreeMap::new(),
        local_lut: Some(LutPatch::Sequence(sequence.clone())),
        film: None,
        light_color: None,
        portrait: None,
        creative_style: None,
    };
    patch::validate(&patch_doc).unwrap();
    assert!(patch::is_supported_preset_version(i64::from(
        PATCH_FORMAT_VERSION_V7
    )));

    // 首次写栈：旧文档创意键在末尾也要恢复到旧执行锚点（创意调色之前）。
    let target = EditDocument::baseline().with_creative_style(Some(creative_with_lut_last()));
    assert_ne!(
        target
            .creative_style
            .as_ref()
            .unwrap()
            .color_order
            .first()
            .map(String::as_str),
        Some(COLOR_LUT_KEY)
    );
    let outcome = patch::apply(
        &target,
        &patch_doc,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
    )
    .unwrap();
    let applied = outcome.document;
    assert!(applied.local_lut.is_none());
    let applied_stack = applied.lut_stack.as_ref().unwrap();
    assert_eq!(applied_stack.entries.len(), 2);
    assert_eq!(applied_stack.entries[0].id, 1);
    assert_eq!(applied_stack.entries[0].content_sha256, "a".repeat(64));
    assert_eq!(applied_stack.entries[0].strength_percent, 80);
    assert_eq!(
        applied_stack.entries[1].interpretation,
        "style.lut.srgb_linear.v1"
    );
    assert!(!applied_stack.entries[1].enabled);
    assert_eq!(
        applied.schema,
        lumicraft_core::LUT_STACK_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(
        applied
            .creative_style
            .as_ref()
            .unwrap()
            .color_order
            .first()
            .map(String::as_str),
        Some(COLOR_LUT_KEY)
    );

    // 已有栈与自定义组位置：替换整组但保留目标现有创意顺序（组锚点）。
    let mut existing = EditDocument::baseline().with_creative_style(Some(creative_with_lut_last()));
    existing = existing.with_lut_stack(Some(stack(vec![entry(9, 'd', 40, true)])));
    let outcome = patch::apply(
        &existing,
        &patch_doc,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
    )
    .unwrap();
    let kept = outcome.document;
    assert_eq!(
        kept.creative_style.as_ref().unwrap().color_order,
        existing.creative_style.as_ref().unwrap().color_order
    );
    assert_eq!(kept.lut_stack.as_ref().unwrap().entries.len(), 2);

    // 空序列 = 明确清空。
    let clear = patch::AdjustmentPatch {
        format_version: PATCH_FORMAT_VERSION_V7,
        entries: std::collections::BTreeMap::new(),
        local_lut: Some(LutPatch::Sequence(LutSequencePatch {
            items: Vec::new(),
            skipped_masked: 0,
        })),
        film: None,
        light_color: None,
        portrait: None,
        creative_style: None,
    };
    let cleared = patch::apply(&kept, &clear, lumicraft_core::SourceKind::Ordinary, (8, 8))
        .unwrap()
        .document;
    assert!(cleared.lut_stack.is_none());
    assert!(cleared.local_lut.is_none());

    // 版本与分支必须严格配对。
    patch_doc.format_version = 6;
    assert!(patch::validate(&patch_doc).is_err());
}

#[test]
fn legacy_single_patch_requires_confirm_on_multi_lut_target() {
    let reference = LocalLutRef::new("a".repeat(64), LOCAL_LUT_INTERPRETATION, 60).unwrap();
    let legacy_patch = patch::AdjustmentPatch::v2(
        std::collections::BTreeMap::new(),
        Some(LutPatch::Set(reference.clone())),
    );
    let multi = EditDocument::baseline().with_lut_stack(Some(stack(vec![
        entry(1, 'a', 100, true),
        entry(2, 'b', 100, true),
    ])));
    let error = patch::apply(
        &multi,
        &legacy_patch,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
    )
    .unwrap_err();
    assert_eq!(error, patch::PatchError::LutGroupConfirmRequired);
    assert_eq!(error.stable_code(), "service.patch.lut_confirm");
    // 未确认不得改动目标栈。
    let refused = multi.clone();
    assert_eq!(refused.lut_stack.as_ref().unwrap().entries.len(), 2);

    // 明确确认后：替换为单条新栈并保留目标组锚点。
    let confirmed = patch::apply_with_lut_confirm(
        &multi,
        &legacy_patch,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
        true,
    )
    .unwrap()
    .document;
    let entries = &confirmed.lut_stack.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].content_sha256, "a".repeat(64));
    assert_eq!(entries[0].strength_percent, 60);

    // 明确清空在多条目标同样要求确认。
    let reset =
        patch::AdjustmentPatch::v2(std::collections::BTreeMap::new(), Some(LutPatch::Reset));
    assert_eq!(
        patch::apply(&multi, &reset, lumicraft_core::SourceKind::Ordinary, (8, 8)).unwrap_err(),
        patch::PatchError::LutGroupConfirmRequired
    );
    let cleared = patch::apply_with_lut_confirm(
        &multi,
        &reset,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
        true,
    )
    .unwrap()
    .document;
    assert!(cleared.lut_stack.is_none());

    // 零 / 单条目标沿用旧语义：无栈目标仍写旧单槽（schema v5）。
    let zero = EditDocument::baseline();
    let applied = patch::apply(
        &zero,
        &legacy_patch,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
    )
    .unwrap()
    .document;
    assert_eq!(applied.local_lut.as_ref().unwrap().strength_percent, 60);
    assert_eq!(applied.schema, lumicraft_core::LUT_DOCUMENT_SCHEMA_VERSION);
    let single =
        EditDocument::baseline().with_lut_stack(Some(stack(vec![entry(4, 'b', 90, true)])));
    let replaced = patch::apply(
        &single,
        &legacy_patch,
        lumicraft_core::SourceKind::Ordinary,
        (8, 8),
    )
    .unwrap()
    .document;
    assert_eq!(replaced.lut_stack.as_ref().unwrap().entries.len(), 1);
    assert_eq!(
        replaced.lut_stack.as_ref().unwrap().entries[0].content_sha256,
        "a".repeat(64)
    );
    let _ = DOCUMENT_SCHEMA_VERSION;
    let _ = Framing::NEUTRAL;
}

#[test]
fn stack_persists_reopens_and_reconnects_missing_object_by_content() {
    let root = dir("service");
    let data = root.join("data");
    let photo = source("photo.png");
    let cube_a = root.join("a.cube");
    let cube_b = root.join("b.cube");
    fs::write(&cube_a, cube_text(0.5)).unwrap();
    fs::write(&cube_b, cube_text(0.9)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    service.open(&photo).unwrap();
    let lib = service.lut_library().unwrap();
    let asset_a = lib.import(&cube_a, "look-a").unwrap().asset;
    let asset_b = lib.import(&cube_b, "look-b").unwrap().asset;
    let segment = stack(vec![
        LutStackEntry::new(
            1,
            asset_a.content_sha256.clone(),
            LOCAL_LUT_INTERPRETATION,
            80,
        )
        .unwrap(),
        {
            let mut entry = LutStackEntry::new(
                2,
                asset_b.content_sha256.clone(),
                LOCAL_LUT_INTERPRETATION,
                60,
            )
            .unwrap();
            entry.enabled = false;
            entry
        },
    ]);
    service.set_lut_stack(Some(segment)).unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, lumicraft_service::SaveState::Saved { .. }));

    // 另存个人预设：全图序列以 v7 保存并可从档库读回。
    let record = service
        .save_preset_typed(
            "序列预设",
            &[patch::LUT_PATCH_KEY.to_string()],
            LutPatchSelection::FromSource,
            &FilmPatchSelection::default(),
            None,
            None,
        )
        .unwrap();
    let LutPatch::Sequence(sequence) = record.patch.local_lut.clone().unwrap() else {
        panic!("预设应保存全图 LUT 序列");
    };
    assert_eq!(sequence.items.len(), 2);
    assert!(!sequence.items[1].enabled);
    assert_eq!(record.patch.format_version, PATCH_FORMAT_VERSION_V7);

    // 重开档库：条目仍按原顺序、强度与启停恢复。
    drop(lib);
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&data).unwrap();
    reopened.open(&photo).unwrap();
    let document = reopened.document().unwrap();
    let restored = document.lut_stack.as_ref().unwrap();
    assert_eq!(restored.entries.len(), 2);
    assert_eq!(restored.entries[0].content_sha256, asset_a.content_sha256);
    assert_eq!(restored.entries[0].strength_percent, 80);
    assert!(!restored.entries[1].enabled);
    let loaded = reopened
        .load_preset(&record.id)
        .unwrap()
        .patch
        .local_lut
        .clone()
        .unwrap();
    assert!(matches!(loaded, LutPatch::Sequence(_)));

    // 失联管理对象：视图可辨；停用后即使缺表仍可正常生成小图。
    let object_a = data.join(
        reopened
            .archive()
            .unwrap()
            .lut_asset(&asset_a.asset_id)
            .unwrap()
            .unwrap()
            .location,
    );
    let backup = root.join("object-a.bak");
    fs::rename(&object_a, &backup).unwrap();
    let view = reopened.lut_stack_view().unwrap();
    assert_eq!(view.entries[0].available, Some(false));
    assert!(reopened.document_has_missing_lut(&reopened.document().unwrap()));
    // 失联且启用时更新为停用：生效依赖为空，允许通过。
    let mut disabled = restored.clone();
    disabled.entries[0].enabled = false;
    disabled.entries[1].enabled = false;
    reopened.set_lut_stack(Some(disabled.clone())).unwrap();
    let thumb = reopened
        .style_thumbnail(&StyleThumbRequest {
            item_id: "builtin:soft-warm.v1".to_string(),
            size: Some(64),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert!(thumb.bytes > 0);
    let _ = reopened.release_style_thumbnail(thumb.token);

    // 按内容核验重连：同内容文件恢复原对象指针，不改文档与条目设置。
    let retry_a = root.join("retry-a.cube");
    fs::write(&retry_a, cube_text(0.5)).unwrap();
    let imported = reopened.reconnect_lut_from_path(&retry_a).unwrap();
    assert!(imported.duplicate, "同内容重连复用原条目");
    let repaired = reopened
        .archive()
        .unwrap()
        .lut_asset(&asset_a.asset_id)
        .unwrap()
        .unwrap();
    assert!(data.join(&repaired.location).exists());
    assert!(
        std::fs::metadata(data.join(&repaired.location))
            .unwrap()
            .len()
            > 0
    );
    // 误选不同内容的同名表被拒绝，原引用不变。
    let wrong = root.join("wrong.cube");
    fs::write(&wrong, cube_text(0.77)).unwrap();
    assert!(reopened.reconnect_lut_from_path(&wrong).is_err());
    // 重新启用后视图报告可用。
    reopened.set_lut_stack(Some(restored.clone())).unwrap();
    let view = reopened.lut_stack_view().unwrap();
    assert_eq!(view.entries[0].available, Some(true));
}

#[test]
fn saved_sequence_preset_applies_to_another_photo_and_old_single_patch_requires_confirm() {
    let root = dir("preset-seq");
    let data = root.join("data");
    let first = source("first.png");
    let second = source("second.png");
    let cube_a = root.join("a.cube");
    let cube_b = root.join("b.cube");
    fs::write(&cube_a, cube_text(0.5)).unwrap();
    fs::write(&cube_b, cube_text(0.9)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    service.open(&first).unwrap();
    let (asset_a, asset_b) = {
        let lib = service.lut_library().unwrap();
        (
            lib.import(&cube_a, "look-a").unwrap().asset,
            lib.import(&cube_b, "look-b").unwrap().asset,
        )
    };
    let segment = stack(vec![
        LutStackEntry::new(
            1,
            asset_a.content_sha256.clone(),
            LOCAL_LUT_INTERPRETATION,
            80,
        )
        .unwrap(),
        {
            let mut entry = LutStackEntry::new(
                2,
                asset_b.content_sha256.clone(),
                LOCAL_LUT_INTERPRETATION,
                40,
            )
            .unwrap();
            entry.enabled = false;
            entry
        },
    ]);
    service.set_lut_stack(Some(segment)).unwrap();
    // 保存含全图序列的预设（含停用条目）。
    let record = service
        .save_preset_typed(
            "全图序列预设",
            &[patch::LUT_PATCH_KEY.to_string()],
            LutPatchSelection::FromSource,
            &FilmPatchSelection::default(),
            None,
            None,
        )
        .unwrap();
    // 新照片上有两条 LUT：采用序列预设替换整组并保留顺序/启停/强度。
    service.open(&second).unwrap();
    service
        .set_lut_stack(Some(stack(vec![
            entry(5, 'd', 100, false),
            entry(6, 'c', 100, false),
        ])))
        .unwrap();
    let ack = service
        .trial_begin_selected(
            1,
            &record.id,
            &[patch::LUT_PATCH_KEY.to_string()],
            false,
            None,
            None,
            None,
        )
        .unwrap();
    service.trial_apply(1, ack.token, None, None, None).unwrap();
    let applied = service.document().unwrap();
    let entries = &applied.lut_stack.as_ref().unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].content_sha256, asset_a.content_sha256);
    assert_eq!(entries[0].strength_percent, 80);
    assert_eq!(entries[1].content_sha256, asset_b.content_sha256);
    assert!(!entries[1].enabled, "停用状态随序列保存");
    assert_eq!(
        applied.schema,
        lumicraft_core::LUT_STACK_DOCUMENT_SCHEMA_VERSION
    );

    // 旧单条 LUT 预设遇到多条目标：保留目标栈并返回需确认原因。
    let old_patch = patch::AdjustmentPatch::v2(
        std::collections::BTreeMap::new(),
        Some(LutPatch::Set(
            LocalLutRef::new(asset_a.content_sha256.clone(), LOCAL_LUT_INTERPRETATION, 55).unwrap(),
        )),
    );
    let old_record = service
        .archive()
        .unwrap()
        .create_preset("旧单条", &old_patch)
        .unwrap();
    let error = service
        .trial_begin_selected(
            2,
            &old_record.id,
            &[patch::LUT_PATCH_KEY.to_string()],
            false,
            None,
            None,
            None,
        )
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.patch.lut_confirm");
    let unchanged = service.document().unwrap();
    assert_eq!(unchanged.lut_stack.as_ref().unwrap().entries.len(), 2);
    assert_eq!(
        unchanged.lut_stack.as_ref().unwrap().entries[0].strength_percent,
        80
    );
}
