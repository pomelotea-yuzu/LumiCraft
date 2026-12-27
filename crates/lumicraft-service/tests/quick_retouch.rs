//! V4-17/8 · 快速精修：一次手势采用、0% 固定/祛瑕、停用组、幂等与撤销。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, GradientEnd};
use lumicraft_service::blemish_repair::BlemishRepairRequest;
use lumicraft_service::quick_retouch::QuickRetouchRequest;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-quick-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn spotted_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        let dx = x as i32 - 32;
        let dy = y as i32 - 32;
        if dx * dx + dy * dy <= 25 {
            image::Rgba([95, 82, 78, 255])
        } else if (x as i32 - 46).pow(2) + (y as i32 - 40).pow(2) <= 9 {
            image::Rgba([90, 78, 74, 255])
        } else {
            image::Rgba([180, 160, 150, 255])
        }
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn full_stroke() -> BrushStroke {
    BrushStroke {
        erase: false,
        radius: 1024.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: 32.0, y: 32.0 }]],
    }
}

fn fixture_service(root: &Path) -> (EditorService, String) {
    let source = root.join("sample.png");
    fs::write(&source, spotted_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let person = service
        .paint_portrait_cover(&[full_stroke()], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[full_stroke()], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    (service, entry_id)
}

fn export(service: &EditorService) -> Vec<u8> {
    service.export_preview(false).unwrap().rgba
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(!service.has_unsaved_edits());
}

fn blemish(x: f32, y: f32) -> BlemishRepairRequest {
    BlemishRepairRequest {
        x,
        y,
        radius: 4,
        source_anchor: Some([48.5, 32.5]),
        strength: None,
    }
}

#[test]
fn quick_retouch_commits_once_with_blemish_and_undo_restores_everything() {
    let root = dir("apply");
    let (service, entry_id) = fixture_service(&root);
    let baseline = export(&service);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let req = QuickRetouchRequest {
        request_id: "quick-1".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.25,
        reduce_red: 0.15,
        under_eye: 0.20,
        shine: 0.15,
        blemishes: vec![blemish(32.5, 32.5)],
    };
    let undo_before = service.undo_depth();
    let wire = service.apply_quick_retouch(&req).unwrap();
    assert!(wire.changed);
    assert_eq!(wire.repair_ids, vec![1]);
    assert_eq!(wire.donor_cover_ids.len(), 1);
    assert_eq!(
        service.undo_depth(),
        undo_before + 1,
        "一次手势只记一步历史"
    );
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.texture.smooth, 0.25);
    assert_eq!(entry.tone.reduce_red, 0.15);
    assert_eq!(entry.light.under_eye, 0.20);
    assert_eq!(entry.light.shine, 0.15);
    assert_eq!(entry.blemish_repair_ids, vec![1]);
    let sampled = doc.sampled_repairs.as_ref().unwrap();
    assert_eq!(sampled.items.len(), 1);
    assert_eq!(sampled.items[0].id(), 1);
    let after = export(&service);
    assert_ne!(after, baseline, "采用后成片应发生变化");

    // 同一请求幂等：丢回执重试不重复确认、不写第二次历史。
    let retry = service.apply_quick_retouch(&req).unwrap();
    assert_eq!(retry, wire);
    assert_eq!(service.revision().unwrap(), wire.revision);
    assert_eq!(service.undo_depth(), undo_before + 1);
    assert_eq!(
        service.query_quick_retouch("quick-1", Some(activation)),
        Some(wire.clone())
    );
    // 换激活后查不到旧结算。
    assert!(
        service
            .query_quick_retouch("quick-1", Some(activation + 99))
            .is_none()
    );

    // 整次撤销恢复参数、祛瑕与归属；重做恢复。
    service.undo().unwrap();
    let undone = service.document().unwrap();
    let entry = undone.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.texture.smooth, 0.0);
    assert_eq!(entry.tone.reduce_red, 0.0);
    assert_eq!(entry.light.under_eye, 0.0);
    assert_eq!(entry.light.shine, 0.0);
    assert!(entry.blemish_repair_ids.is_empty());
    assert!(undone.sampled_repairs.is_none());
    assert_eq!(export(&service), baseline);
    service.redo().unwrap();
    assert_eq!(export(&service), after);

    // 采用后可按正常控件独立微调。
    let mut next = service.document().unwrap().portrait.unwrap();
    next.find_mut(&entry_id).unwrap().texture.smooth = 0.6;
    service.apply_portrait(Some(next)).unwrap();
    assert_eq!(
        service
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .unwrap()
            .find(&entry_id)
            .unwrap()
            .texture
            .smooth,
        0.6
    );
}

#[test]
fn zero_strength_still_adopts_fixed_and_blemish_and_skips_disabled_or_empty() {
    let root = dir("zero");
    let (service, entry_id) = fixture_service(&root);
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    // 0%：跟随项回原值（零），勾选的第二处祛瑕仍采用。
    let zero = QuickRetouchRequest {
        request_id: "quick-zero".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.0,
        reduce_red: 0.0,
        under_eye: 0.0,
        shine: 0.0,
        blemishes: vec![BlemishRepairRequest {
            x: 46.5,
            y: 40.5,
            radius: 3,
            source_anchor: Some([55.5, 45.5]),
            strength: None,
        }],
    };
    let wire = service.apply_quick_retouch(&zero).unwrap();
    assert!(wire.changed, "0% 时勾选祛瑕仍产生有效变更");
    assert_eq!(wire.repair_ids.len(), 1);
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.texture.smooth, 0.0);
    assert_eq!(entry.tone.reduce_red, 0.0);
    assert_eq!(entry.light.under_eye, 0.0);
    assert_eq!(entry.light.shine, 0.0);
    assert_eq!(entry.blemish_repair_ids.len(), 1);

    // 无有效变更：不记历史。
    let revision = service.revision().unwrap();
    let undo_before = service.undo_depth();
    let noop = QuickRetouchRequest {
        request_id: "quick-noop".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.0,
        reduce_red: 0.0,
        under_eye: 0.0,
        shine: 0.0,
        blemishes: Vec::new(),
    };
    let wire = service.apply_quick_retouch(&noop).unwrap();
    assert!(!wire.changed, "无有效变更应标记未变更");
    assert_eq!(service.revision().unwrap(), revision);
    assert_eq!(service.undo_depth(), undo_before, "无有效变更不记历史");

    // 停用组：即使请求带值也保持原值（不写入停用组）。
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().tone_enabled = false;
    service.apply_portrait(Some(segment)).unwrap();
    let revision = service.revision().unwrap();
    let disabled = QuickRetouchRequest {
        request_id: "quick-disabled".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.0,
        reduce_red: 0.8,
        under_eye: 0.0,
        shine: 0.0,
        blemishes: Vec::new(),
    };
    let wire = service.apply_quick_retouch(&disabled).unwrap();
    assert!(!wire.changed, "停用组不写入值，无其他变更则无历史");
    let entry = service
        .document()
        .unwrap()
        .portrait
        .as_ref()
        .unwrap()
        .find(&entry_id)
        .unwrap()
        .clone();
    assert!(!entry.tone_enabled);
    assert_eq!(entry.tone.reduce_red, 0.0, "停用组保持原值");

    // 缺有效范围：拒绝。
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().skin_object_id = None;
    service.apply_portrait(Some(segment)).unwrap();
    let revision = service.revision().unwrap();
    let missing = QuickRetouchRequest {
        request_id: "quick-missing".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.25,
        reduce_red: 0.0,
        under_eye: 0.0,
        shine: 0.0,
        blemishes: Vec::new(),
    };
    let error = service.apply_quick_retouch(&missing).unwrap_err();
    assert!(
        matches!(error, ServiceError::Fault(code) if code.contains("range_missing")),
        "缺有效范围应拒绝: {error}"
    );
}

#[test]
fn quick_retouch_isolates_people_and_rejects_stale_or_invalid_footprint() {
    let root = dir("isolate");
    let source = root.join("sample.png");
    fs::write(&source, spotted_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let left = BrushStroke {
        erase: false,
        radius: 22.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: 20.0, y: 32.0 }]],
    };
    let person = service
        .paint_portrait_cover(std::slice::from_ref(&left), false)
        .unwrap();
    let skin = service.paint_portrait_cover(&[left], false).unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    // 第二个人：右上覆盖。
    let person_b = service
        .paint_portrait_cover(
            &[BrushStroke {
                erase: false,
                radius: 14.0,
                feather: 0.0,
                paths: vec![vec![GradientEnd { x: 56.0, y: 12.0 }]],
            }],
            false,
        )
        .unwrap();
    let skin_b = service
        .paint_portrait_cover(
            &[BrushStroke {
                erase: false,
                radius: 14.0,
                feather: 0.0,
                paths: vec![vec![GradientEnd { x: 56.0, y: 12.0 }]],
            }],
            false,
        )
        .unwrap();
    let (entry_b, _) = service
        .bind_portrait_range("", &person_b.object_id, &skin_b.object_id, false)
        .unwrap();
    let activation = service.activation_id();
    let revision = service.revision().unwrap();

    // 无效供体（来源越界）：拒绝且不写任何变更。
    let before = service.document().unwrap();
    let undo_before = service.undo_depth();
    let bad = QuickRetouchRequest {
        request_id: "quick-bad".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.25,
        reduce_red: 0.0,
        under_eye: 0.0,
        shine: 0.0,
        blemishes: vec![BlemishRepairRequest {
            x: 32.5,
            y: 32.5,
            radius: 4,
            source_anchor: Some([-10.5, -10.5]),
            strength: None,
        }],
    };
    let error = service.apply_quick_retouch(&bad).unwrap_err();
    assert!(
        matches!(error, ServiceError::Fault(code) if code.contains("donor_outside")),
        "越界供体应整批拒绝: {error}"
    );
    assert_eq!(service.document().unwrap(), before);
    assert_eq!(service.undo_depth(), undo_before);

    // 只改第一个人：第二个人参数与像素保持。
    let baseline = export(&service);
    let ok = QuickRetouchRequest {
        request_id: "quick-ok".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.25,
        reduce_red: 0.15,
        under_eye: 0.20,
        shine: 0.15,
        blemishes: vec![BlemishRepairRequest {
            x: 32.5,
            y: 32.5,
            radius: 4,
            source_anchor: Some([26.5, 26.5]),
            strength: None,
        }],
    };
    let wire = service.apply_quick_retouch(&ok).unwrap();
    assert!(wire.changed);
    let doc = service.document().unwrap();
    let b = doc.portrait.as_ref().unwrap().find(&entry_b).unwrap();
    assert_eq!(b.texture.smooth, 0.0);
    assert_eq!(b.tone.reduce_red, 0.0);
    assert_eq!(b.light.under_eye, 0.0);
    assert!(b.blemish_repair_ids.is_empty());
    let after = export(&service);
    let at = ((20 * 64 + 52) * 4) as usize;
    assert_eq!(
        &after[at..at + 3],
        &baseline[at..at + 3],
        "第二个人未编辑区域像素不变"
    );

    // 旧修订：拒绝。
    let stale = QuickRetouchRequest {
        request_id: "quick-stale".to_string(),
        activation,
        revision,
        entry_id: entry_id.clone(),
        smooth: 0.1,
        reduce_red: 0.0,
        under_eye: 0.0,
        shine: 0.0,
        blemishes: Vec::new(),
    };
    assert!(matches!(
        service.apply_quick_retouch(&stale),
        Err(ServiceError::Stale(_))
    ));
    // 错激活：拒绝。
    let wrong_activation = QuickRetouchRequest {
        activation: activation + 1,
        ..stale.clone()
    };
    assert!(matches!(
        service.apply_quick_retouch(&wrong_activation),
        Err(ServiceError::Stale(_))
    ));

    // 重开保留采用结果与归属。
    settle_saves(&service);
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[root.join("sample.png")]).unwrap();
    let doc = reopened.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(entry.blemish_repair_ids, vec![1]);
    assert_eq!(entry.texture.smooth, 0.25);
    reopened.close_archive().unwrap();
}
