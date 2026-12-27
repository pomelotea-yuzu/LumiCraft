#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BrushStroke, GradientEnd, LightParams, PortraitEntry, PortraitSegment, TextureParams,
    ToneParams,
};
use lumicraft_service::{EditorService, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-shared-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 48, |x, y| {
        // 三个不重叠的人物皮肤区各有不同色调与细纹理。
        let (mut r, mut g, mut b) = if x < 23 {
            (200.0_f32, 140.0, 120.0)
        } else if x < 41 {
            (160.0, 170.0, 150.0)
        } else {
            (150.0, 130.0, 190.0)
        };
        let checker = if (x + y) % 2 == 0 { 16.0 } else { -16.0 };
        r += checker;
        g += checker;
        b += checker;
        image::Rgba([
            r.clamp(0.0, 255.0) as u8,
            g.clamp(0.0, 255.0) as u8,
            b.clamp(0.0, 255.0) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn dab(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * 64 + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

fn export(service: &EditorService) -> Vec<u8> {
    service.export_preview(false).unwrap().rgba
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(!service.has_unsaved_edits());
}

fn make_entry(
    id: &str,
    person: &str,
    skin: &str,
    smooth: f32,
    even: f32,
    cool_warm: f32,
    shine: f32,
) -> PortraitEntry {
    let mut entry = PortraitEntry::new(id.to_string(), person.to_string());
    entry.skin_object_id = Some(skin.to_string());
    entry.texture = TextureParams { smooth };
    entry.tone = ToneParams {
        even,
        reduce_red: 0.0,
        cool_warm,
        neck: 0.0,
    };
    entry.light = LightParams {
        under_eye: 0.0,
        shine,
        fine_light: 0.0,
    };
    entry
}

struct Fixture {
    service: EditorService,
    source: PathBuf,
    skin_ids: [String; 3],
    baseline: Vec<u8>,
}

fn fixture(root: &Path) -> Fixture {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let skin1 = service
        .paint_portrait_cover(&[dab(14.0, 24.0, 8.0)], false)
        .unwrap();
    let skin2 = service
        .paint_portrait_cover(&[dab(32.0, 24.0, 8.0)], false)
        .unwrap();
    let skin3 = service
        .paint_portrait_cover(&[dab(50.0, 24.0, 8.0)], false)
        .unwrap();
    let entries = vec![
        make_entry("e1", "p1", &skin1.object_id, 0.2, 0.1, 0.4, 0.3),
        make_entry("e2", "p2", &skin2.object_id, 0.6, 0.5, -0.2, 0.7),
        make_entry("e3", "p3", &skin3.object_id, 0.4, 0.2, 0.0, 0.1),
    ];
    service
        .apply_portrait(Some(PortraitSegment {
            version: 1,
            entries,
        }))
        .unwrap();
    settle_saves(&service);
    let baseline = export(&service);
    Fixture {
        service,
        source,
        skin_ids: [skin1.object_id, skin2.object_id, skin3.object_id],
        baseline,
    }
}

#[test]
fn shared_scalar_writes_same_value_to_selected_and_undoes_in_one_step_and_reopens() {
    let root = dir("same");
    let fixture = fixture(&root);
    let service = &fixture.service;
    let before_revision = service.revision().unwrap();
    let undo_before = service.undo_depth();
    let wire = service
        .adjust_shared_portrait_scalar(
            before_revision,
            &["e1".to_string(), "e2".to_string()],
            "texture",
            "smooth",
            0.45,
        )
        .unwrap();
    assert!(wire.ok, "共同调整应成功: {wire:?}");
    assert!(wire.changed);
    assert_eq!(wire.revision, before_revision + 1);
    assert_eq!(wire.targets.len(), 2);
    assert!((wire.targets[0].value - 0.2).abs() < 1e-6);
    assert!((wire.targets[1].value - 0.6).abs() < 1e-6);
    assert!(wire.targets.iter().all(|target| target.eligible));
    let doc = service.document().unwrap();
    let entries = &doc.portrait.as_ref().unwrap().entries;
    assert_eq!(entries[0].texture.smooth, 0.45);
    assert_eq!(entries[1].texture.smooth, 0.45);
    assert_eq!(entries[2].texture.smooth, 0.4, "未选择的第三人保持原值");
    // 其余字段各自保留。
    assert_eq!(entries[0].tone.cool_warm, 0.4);
    assert_eq!(entries[1].tone.cool_warm, -0.2);
    assert_eq!(entries[0].light.shine, 0.3);
    assert_eq!(entries[1].light.shine, 0.7);
    assert_eq!(
        service.undo_depth(),
        undo_before + 1,
        "整次共同调整只记一步"
    );

    // 一步撤销恢复两人各自原值；重做恢复共同值。
    service.undo().unwrap();
    let undone = service.document().unwrap();
    let entries = &undone.portrait.as_ref().unwrap().entries;
    assert_eq!(entries[0].texture.smooth, 0.2);
    assert_eq!(entries[1].texture.smooth, 0.6);
    assert_eq!(entries[2].texture.smooth, 0.4);
    service.redo().unwrap();

    // 冷重开：共同调整后的值随档恢复，预览与关闭前一致。
    let preview_before = export(service);
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    service.close_archive().unwrap();
    drop(fixture);
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[fixture_source(&root)]).unwrap();
    let restored = reopened.document().unwrap().portrait.unwrap();
    assert_eq!(restored.find("e1").unwrap().texture.smooth, 0.45);
    assert_eq!(restored.find("e2").unwrap().texture.smooth, 0.45);
    assert_eq!(restored.find("e3").unwrap().texture.smooth, 0.4);
    assert_eq!(reopened.export_preview(false).unwrap().rgba, preview_before);
}

fn fixture_source(root: &Path) -> PathBuf {
    root.join("sample.png")
}

#[test]
fn explicit_absolute_value_keeps_other_fields_and_unselected_third_pixels() {
    let root = dir("absolute");
    let fixture = fixture(&root);
    let service = &fixture.service;
    let revision = service.revision().unwrap();
    let wire = service
        .adjust_shared_portrait_scalar(
            revision,
            &["e1".to_string(), "e2".to_string()],
            "tone",
            "cool_warm",
            0.7,
        )
        .unwrap();
    assert!(wire.ok);
    let doc = service.document().unwrap();
    let entries = &doc.portrait.as_ref().unwrap().entries;
    assert_eq!(entries[0].tone.cool_warm, 0.7);
    assert_eq!(entries[1].tone.cool_warm, 0.7);
    assert_eq!(entries[2].tone.cool_warm, 0.0, "第三人保持原值");
    // 其余肤色/光影字段各自保留。
    assert_eq!(entries[0].tone.even, 0.1);
    assert_eq!(entries[1].tone.even, 0.5);
    assert_eq!(entries[0].light.shine, 0.3);
    assert_eq!(entries[1].light.shine, 0.7);
    // 成片：选中两人区域变化，未选择第三人区域逐字节不变。
    let after = export(service);
    assert_ne!(pixel(&after, 14, 24), pixel(&fixture.baseline, 14, 24));
    assert_ne!(pixel(&after, 32, 24), pixel(&fixture.baseline, 32, 24));
    assert_eq!(
        pixel(&after, 50, 24),
        pixel(&fixture.baseline, 50, 24),
        "未选择的第三人成片不变"
    );

    // 三人原值不同，显式写同一绝对值：全部变为该值，其余字段保留，可一步撤销回各自原值。
    let revision = service.revision().unwrap();
    let before = service.document().unwrap();
    let evens_before: Vec<f32> = before
        .portrait
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|entry| entry.tone.even)
        .collect();
    let wire = service
        .adjust_shared_portrait_scalar(
            revision,
            &["e1".to_string(), "e2".to_string(), "e3".to_string()],
            "tone",
            "even",
            0.33,
        )
        .unwrap();
    assert!(wire.ok);
    let entries = &service.document().unwrap().portrait.unwrap().entries;
    for entry in entries {
        assert_eq!(entry.tone.even, 0.33);
    }
    assert_eq!(entries[0].tone.cool_warm, 0.7);
    assert_eq!(entries[2].light.shine, 0.1);
    service.undo().unwrap();
    let restored = service.document().unwrap().portrait.unwrap();
    let evens_after: Vec<f32> = restored
        .entries
        .iter()
        .map(|entry| entry.tone.even)
        .collect();
    assert_eq!(evens_after, evens_before);
}

#[test]
fn ineligible_targets_list_reasons_without_partial_write_and_retry_after_fix() {
    let root = dir("eligible");
    let fixture = fixture(&root);
    let service = &fixture.service;
    let mut segment = service.document().unwrap().portrait.unwrap();
    // e2 停用肤色组；e3 清除皮肤范围。
    if let Some(entry) = segment.find_mut("e2") {
        entry.tone_enabled = false;
    }
    if let Some(entry) = segment.find_mut("e3") {
        entry.skin_object_id = None;
    }
    service.apply_portrait(Some(segment)).unwrap();
    settle_saves(service);
    let revision = service.revision().unwrap();
    let before = service.document().unwrap();
    let undo_before = service.undo_depth();
    let wire = service
        .adjust_shared_portrait_scalar(
            revision,
            &["e1".to_string(), "e2".to_string(), "e3".to_string()],
            "tone",
            "even",
            0.8,
        )
        .unwrap();
    assert!(!wire.ok, "含停用组或缺范围目标时整批不写");
    assert_eq!(wire.reason, "ineligible");
    assert_eq!(wire.revision, revision);
    assert!(!wire.changed);
    let by_id = |id: &str| {
        wire.targets
            .iter()
            .find(|target| target.entry_id == id)
            .unwrap()
    };
    assert!(by_id("e1").eligible);
    assert_eq!(by_id("e2").reason, "group_disabled");
    assert_eq!(by_id("e3").reason, "missing_range");
    assert_eq!(service.document().unwrap(), before, "失败不产生部分写入");
    assert_eq!(service.revision().unwrap(), revision);
    assert_eq!(service.undo_depth(), undo_before);

    // 缺失条目与停用条目同样逐人给出原因。
    let missing = service
        .adjust_shared_portrait_scalar(
            revision,
            &["e1".to_string(), "gone".to_string()],
            "tone",
            "even",
            0.8,
        )
        .unwrap();
    assert!(!missing.ok);
    assert_eq!(missing.targets[1].reason, "missing_entry");
    let mut segment = service.document().unwrap().portrait.unwrap();
    if let Some(entry) = segment.find_mut("e1") {
        entry.enabled = false;
    }
    service.apply_portrait(Some(segment)).unwrap();
    let revision = service.revision().unwrap();
    let disabled = service
        .adjust_shared_portrait_scalar(revision, &["e1".to_string()], "tone", "even", 0.8)
        .unwrap();
    assert!(!disabled.ok);
    assert_eq!(disabled.targets[0].reason, "entry_disabled");

    // 补齐条件（启用条目与组、绑定皮肤范围）后以新基线重试成功。
    let mut segment = service.document().unwrap().portrait.unwrap();
    if let Some(entry) = segment.find_mut("e1") {
        entry.enabled = true;
    }
    if let Some(entry) = segment.find_mut("e2") {
        entry.tone_enabled = true;
    }
    if let Some(entry) = segment.find_mut("e3") {
        entry.skin_object_id = Some(fixture.skin_ids[2].clone());
    }
    service.apply_portrait(Some(segment)).unwrap();
    settle_saves(service);
    let revision = service.revision().unwrap();
    let retried = service
        .adjust_shared_portrait_scalar(
            revision,
            &["e1".to_string(), "e2".to_string(), "e3".to_string()],
            "tone",
            "even",
            0.8,
        )
        .unwrap();
    assert!(retried.ok, "补齐条件后应可重试成功: {retried:?}");
    let entries = &service.document().unwrap().portrait.unwrap().entries;
    assert!(
        entries
            .iter()
            .all(|entry| (entry.tone.even - 0.8).abs() < 1e-6)
    );

    // 非法字段/值/目标集合明确拒绝。
    let revision = service.revision().unwrap();
    assert!(matches!(
        service.adjust_shared_portrait_scalar(revision, &["e1".into()], "tone", "unknown", 0.5),
        Err(ServiceError::Fault("portrait.shared_field"))
    ));
    assert!(matches!(
        service.adjust_shared_portrait_scalar(revision, &["e1".into()], "tone", "cool_warm", 1.5),
        Err(ServiceError::Fault("portrait.shared_value"))
    ));
    assert!(matches!(
        service.adjust_shared_portrait_scalar(revision, &[], "texture", "smooth", 0.5),
        Err(ServiceError::Fault("portrait.shared_targets"))
    ));
    assert!(matches!(
        service.adjust_shared_portrait_scalar(
            revision,
            &["e1".into(), "e1".into()],
            "texture",
            "smooth",
            0.5
        ),
        Err(ServiceError::Fault("portrait.shared_targets"))
    ));
}

#[test]
fn stale_shared_baseline_rejects_without_write_and_retries_on_current_revision() {
    let root = dir("stale");
    let fixture = fixture(&root);
    let service = &fixture.service;
    let stale_revision = service.revision().unwrap();
    // 另一次编辑推进修订：共同调整仍带旧基线。
    let mut segment = service.document().unwrap().portrait.unwrap();
    if let Some(entry) = segment.find_mut("e1") {
        entry.light.shine = 0.9;
    }
    service.apply_portrait(Some(segment)).unwrap();
    settle_saves(service);
    let current_revision = service.revision().unwrap();
    let before = service.document().unwrap();
    let undo_before = service.undo_depth();
    let stale = service.adjust_shared_portrait_scalar(
        stale_revision,
        &["e1".to_string(), "e2".to_string()],
        "light",
        "shine",
        0.25,
    );
    assert!(
        matches!(stale, Err(ServiceError::Stale("portrait.shared_revision"))),
        "旧共同基线应拒绝: {stale:?}"
    );
    assert_eq!(service.document().unwrap(), before);
    assert_eq!(service.revision().unwrap(), current_revision);
    assert_eq!(service.undo_depth(), undo_before);

    // 以当前修订重试：整批写入一步。
    let retried = service
        .adjust_shared_portrait_scalar(
            current_revision,
            &["e1".to_string(), "e2".to_string()],
            "light",
            "shine",
            0.25,
        )
        .unwrap();
    assert!(retried.ok, "当前基线重试应成功: {retried:?}");
    assert_eq!(retried.revision, current_revision + 1);
    let entries = &service.document().unwrap().portrait.unwrap().entries;
    assert_eq!(entries[0].light.shine, 0.25);
    assert_eq!(entries[1].light.shine, 0.25);
    assert_eq!(entries[2].light.shine, 0.1, "未选第三人保持原值");
    let _ = &fixture.source;
}
