//! V3-16/1.1、1.4、3.1 · 手绘人物首部位建档、部位范围绑定/覆盖、依赖诊断与离线重开。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BrushStroke, EffectGroup, EyeParams, FEATURES_DOCUMENT_SCHEMA_VERSION, FeatureItem, GradientEnd,
};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v316-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([120 + x as u8, 90 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn fixture_service(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    (service, source)
}

fn stroke(x: f32, y: f32, radius: f32) -> BrushStroke {
    BrushStroke {
        erase: false,
        radius,
        feather: 0.2,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

#[test]
fn hand_drawn_first_part_creates_persistable_entry() {
    let root = dir("first-part");
    let (service, source) = fixture_service(&root);

    // 没有人物候选：手绘一块范围，直接建一个只含"头发"首部位的条目。
    let covered = service
        .paint_portrait_cover(&[stroke(4.0, 4.0, 3.0)], false)
        .unwrap();
    let wire = service
        .bind_feature_range("", "p-alone", "hair", &covered.object_id, false)
        .unwrap();
    assert!(wire.entry_id.starts_with("portrait-"));

    let doc = service.document().unwrap();
    assert_eq!(doc.schema, FEATURES_DOCUMENT_SCHEMA_VERSION);
    let entry = doc.portrait.as_ref().unwrap().find(&wire.entry_id).unwrap();
    assert_eq!(entry.person_object_id, "p-alone");
    let features = entry.features.as_ref().unwrap();
    let hair = features.hair.hair.as_ref().unwrap();
    assert_eq!(
        hair.range_object_id.as_deref(),
        Some(covered.object_id.as_str())
    );
    // 首部位中性参数、启用；无皮肤范围也能建档。
    assert!(hair.enabled);
    assert!(hair.params.is_neutral());
    assert!(entry.skin_object_id.is_none());

    // 离线重开后仍可编辑同一个人。
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[source]).unwrap();
    let persisted = reopened.document().unwrap();
    let entry = persisted
        .portrait
        .as_ref()
        .unwrap()
        .find(&wire.entry_id)
        .unwrap();
    assert_eq!(entry.person_object_id, "p-alone");
    assert!(entry.features.as_ref().unwrap().hair.hair.is_some());
}

#[test]
fn bind_protection_and_overlay_match_position() {
    let root = dir("protect");
    let (service, _) = fixture_service(&root);
    let covered = service
        .paint_portrait_cover(&[stroke(8.0, 8.0, 3.0)], false)
        .unwrap();
    let wire = service
        .bind_feature_range("", "p-alice", "left_eye", &covered.object_id, false)
        .unwrap();

    // 覆盖预览：笔刷落点有权重，远处为零。
    let overlay = service
        .feature_overlay(&wire.entry_id, "left_eye", "gray")
        .unwrap();
    assert!(overlay.width > 0 && overlay.height > 0);
    let bx = (8.0 / 16.0 * overlay.width as f32) as usize;
    let by = (8.0 / 16.0 * overlay.height as f32) as usize;
    let at = (by * overlay.width as usize + bx) * 4;
    assert!(overlay.rgba[at] > 0, "笔刷落点应有覆盖权重");

    // 保护对象绑定到同一部位。
    let protect = service
        .paint_portrait_cover(&[stroke(12.0, 12.0, 2.0)], true)
        .unwrap();
    service
        .bind_feature_range(
            &wire.entry_id,
            "p-alice",
            "left_eye",
            &protect.object_id,
            true,
        )
        .unwrap();
    let entry = service
        .document()
        .unwrap()
        .portrait
        .as_ref()
        .unwrap()
        .find(&wire.entry_id)
        .unwrap()
        .clone();
    let eye = entry
        .features
        .as_ref()
        .unwrap()
        .facial
        .left_eye
        .as_ref()
        .unwrap();
    assert_eq!(
        eye.protection_object_id.as_deref(),
        Some(protect.object_id.as_str())
    );
}

#[test]
fn diagnostics_distinguish_pending_ok_and_missing() {
    let root = dir("diagnose");
    let (service, _) = fixture_service(&root);

    // 先建一条带唇妆生效参数的条目（范围绑定后再改参数）。
    let covered = service
        .paint_portrait_cover(&[stroke(4.0, 4.0, 3.0)], false)
        .unwrap();
    let wire = service
        .bind_feature_range("", "p-alice", "lipstick", &covered.object_id, false)
        .unwrap();

    // 参数中性 → 未生效 → 无诊断项。
    assert_eq!(service.feature_diagnostics().unwrap().len(), 0);

    // 写入生效的唇妆参数（整段提交，走 V3-15 事务链路）。
    let doc = service.document().unwrap();
    let mut segment = doc.portrait.clone().unwrap();
    let entry = segment.find_mut(&wire.entry_id).unwrap();
    let lip = entry
        .features
        .as_mut()
        .unwrap()
        .cosmetic
        .lipstick
        .as_mut()
        .unwrap();
    lip.params.opacity = 0.6;
    lip.params.color = [1.4, 0.6, 0.7];
    service.apply_portrait(Some(segment)).unwrap();

    let diagnostics = service.feature_diagnostics().unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].label, "lipstick");
    assert_eq!(diagnostics[0].status, "ok");

    // 复位中性后诊断项消失，范围保留。
    let doc = service.document().unwrap();
    let mut segment = doc.portrait.clone().unwrap();
    segment
        .find_mut(&wire.entry_id)
        .unwrap()
        .features
        .as_mut()
        .unwrap()
        .reset("lipstick");
    service.apply_portrait(Some(segment)).unwrap();
    assert_eq!(service.feature_diagnostics().unwrap().len(), 0);
}

#[test]
fn pending_item_without_range_is_not_blocking() {
    let root = dir("pending");
    let (service, _) = fixture_service(&root);
    // 直接提交一条带生效眼部参数但无范围引用的条目（待设置）。
    let mut entry =
        lumicraft_core::PortraitEntry::new("e-pending".to_string(), "p-bob".to_string());
    let mut features = lumicraft_core::PortraitFeatures::default();
    let eye: FeatureItem<EyeParams> = FeatureItem {
        item_id: "e-pending-left_eye".to_string(),
        enabled: true,
        range_object_id: None,
        protection_object_id: None,
        params: EyeParams {
            whiten: 0.5,
            ..EyeParams::identity()
        },
    };
    features.facial.left_eye = Some(eye);
    entry.features = Some(features);
    service
        .apply_portrait(Some(lumicraft_core::PortraitSegment {
            version: 1,
            entries: vec![entry],
        }))
        .unwrap();

    let diagnostics = service.feature_diagnostics().unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].status, "pending");
    // 待设置不阻碍普通出片：文档仍可正常提交、复位组不影响其他项。
    let doc = service.document().unwrap();
    let mut segment = doc.portrait.clone().unwrap();
    segment
        .find_mut("e-pending")
        .unwrap()
        .reset(EffectGroup::Texture);
    service.apply_portrait(Some(segment)).unwrap();
}

#[test]
fn cross_photo_patch_leaves_target_features_untouched() {
    use lumicraft_core::PortraitPatch;

    // 参考条目带生效 features，只抽取肤质强度做补丁。
    let mut reference =
        lumicraft_core::PortraitEntry::new("src".to_string(), "src-person".to_string());
    let mut f = lumicraft_core::PortraitFeatures::default();
    let eye: FeatureItem<EyeParams> = FeatureItem {
        item_id: "src-left_eye".to_string(),
        enabled: true,
        range_object_id: Some("src-range".to_string()),
        protection_object_id: Some("src-protect".to_string()),
        params: EyeParams {
            whiten: 0.9,
            ..EyeParams::identity()
        },
    };
    f.facial.left_eye = Some(eye);
    reference.features = Some(f);
    let patch = PortraitPatch::capture(&reference, false, true, false);
    let json =
        lumicraft_service::patch::to_json(&lumicraft_service::AdjustmentPatch::v5(patch.clone()))
            .unwrap();
    assert!(!json.contains("src-range"), "补丁不得携带部位范围");
    assert!(!json.contains("src-protect"), "补丁不得携带保护对象");
    assert!(
        !json.contains("0.9") || !json.contains("whiten"),
        "补丁不得携带五官参数"
    );

    // 目标条目有自己的 features，应用补丁后必须原样保留。
    let mut target =
        lumicraft_core::PortraitEntry::new("dst".to_string(), "dst-person".to_string());
    let mut tf = lumicraft_core::PortraitFeatures::default();
    let eye: FeatureItem<EyeParams> = FeatureItem {
        item_id: "dst-left_eye".to_string(),
        enabled: true,
        range_object_id: Some("dst-range".to_string()),
        protection_object_id: None,
        params: EyeParams {
            whiten: 0.3,
            ..EyeParams::identity()
        },
    };
    tf.facial.left_eye = Some(eye);
    target.features = Some(tf);
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![target],
    };
    let service = fixture_service(&dir("patch-iso")).0;
    let applied = service
        .apply_portrait_patch_to(&segment, "dst", &patch)
        .unwrap();
    let dst = applied.find("dst").unwrap();
    let eye = dst
        .features
        .as_ref()
        .unwrap()
        .facial
        .left_eye
        .as_ref()
        .unwrap();
    assert_eq!(eye.params.whiten, 0.3, "目标的五官参数不被跨图补丁覆盖");
    assert_eq!(eye.range_object_id.as_deref(), Some("dst-range"));
    assert_eq!(dst.tone.reduce_red, 0.0);
}
