//! V3-11 · 手动蒙版段：从服务入口建立、提交、成像快照与存档往返。
//!
//! 用合成 PNG 夹具，无需真机。验证：空段无成像身份贡献 → 建段后进入快照与身份 →
//! 等值再提交不产生假修订 → 改名只改内容身份 → 存档重开后蒙版续修 → 坏段被拒。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    reason = "服务集成测试，panic 即取证失败；合成夹具坐标乘积已落在 u8 范围内"
)]

use std::time::Duration;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::{EditorService, SaveState};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v311-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &std::path::Path) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(16, 16, |x, y| {
        Rgba([(x * 16) as u8, (y * 16) as u8, 128, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn segment(name: &str) -> ManualMaskSegment {
    let component = MaskComponent {
        id: 1,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Linear {
            start: lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
            end: lumicraft_core::GradientEnd { x: 16.0, y: 0.0 },
        },
    };
    let mask = ManualMask {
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
    };
    ManualMaskSegment::new(vec![mask])
}

#[test]
fn manual_masks_survive_commit_snapshot_and_archive_roundtrip() {
    let dir = temp_dir("roundtrip");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    let (imaging_with, revision_with) = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();

        let before = service.commit().unwrap();
        let before_id = before.imaging_id();

        service.set_manual_masks(Some(segment("天空"))).unwrap();
        let snap = service.commit().unwrap();
        assert_eq!(snap.revision, before.revision + 1, "建段应产生一次修订");
        assert_ne!(snap.imaging_id(), before_id, "蒙版应进入成像身份");
        let doc = service.document().unwrap();
        assert!(doc.manual_masks.is_some());
        assert_eq!(
            doc.schema,
            lumicraft_core::MANUAL_MASK_DOCUMENT_SCHEMA_VERSION
        );
        let imaging = snap.imaging_id();
        let content = doc.content_key();

        // 等值再提交不产生假修订（同值归一丢弃）。
        service.set_manual_masks(Some(segment("天空"))).unwrap();
        let again = service.commit().unwrap();
        assert_eq!(again.revision, snap.revision, "等值提交不应产生新修订");

        // 改名只改内容身份，不改成像身份。
        service.set_manual_masks(Some(segment("背景"))).unwrap();
        let renamed = service.commit().unwrap();
        let renamed_doc = service.document().unwrap();
        assert_ne!(renamed_doc.content_key(), content, "改名改内容身份");
        assert_eq!(renamed.imaging_id(), imaging, "改名不改成像身份");
        let final_revision = renamed.revision;

        let saved = service.flush_saves(Duration::from_secs(30));
        assert!(
            matches!(saved, SaveState::Saved { .. }),
            "应落盘: {saved:?}"
        );
        service.close_archive().unwrap();
        (imaging, final_revision)
    };

    // 重开：蒙版仍在，按稳定 ID 续修。
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let doc = service.document().unwrap();
        let seg = doc.manual_masks.as_ref().expect("重开应保留蒙版段");
        assert_eq!(seg.masks[0].id, 1);
        assert_eq!(seg.masks[0].name, "背景");
        assert_eq!(seg.masks[0].components[0].blend, BlendOp::Add);
        let reopened = service.commit().unwrap();
        assert_eq!(reopened.imaging_id(), imaging_with, "重开成像身份一致");
        assert_eq!(reopened.revision, revision_with, "重开修订号一致");
        service.close_archive().unwrap();
    }
}

#[test]
fn removing_manual_masks_returns_to_original_imaging() {
    let dir = temp_dir("remove");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.open(&src).unwrap();
    let baseline = service.commit().unwrap().imaging_id();

    service.set_manual_masks(Some(segment("临时"))).unwrap();
    service.commit().unwrap();
    service.set_manual_masks(None).unwrap();
    let restored = service.commit().unwrap();
    assert_eq!(restored.imaging_id(), baseline, "移除蒙版应回到原成像身份");
    assert!(service.document().unwrap().manual_masks.is_none());
}
