//! V3-11 · 固定颜色／亮度范围：从显影底图生成候选、确认入档、重开续用。
//!
//! 锁定审阅 R2：已确认范围覆盖按源身份／尺寸／几何／版本／内容校验，不含显影键，
//! 改全局光色后重开仍沿用原范围；确认回执挂到蒙版组件后进入成像身份与存档往返。
//! 用合成 PNG 夹具，无需真机。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::assert_is_empty,
    clippy::implicit_clone,
    clippy::semicolon_if_nothing_returned,
    reason = "服务集成测试，panic 即取证失败；合成夹具坐标乘积已落在 u8 范围内"
)]

use std::path::PathBuf;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::manual_mask_range::RangeRuleWire;
use lumicraft_service::{EditorService, ParamValue, ServiceError};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v311-range-{tag}-{nanos}"));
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

fn range_segment(object_id: &str, develop_prefix: &str) -> ManualMaskSegment {
    let component = MaskComponent {
        id: 2,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::ColorRange {
            object_id: object_id.to_string(),
            develop_prefix: develop_prefix.to_string(),
        },
    };
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "取样天空".to_string(),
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
fn fixed_range_generate_confirm_and_reopen_survives_develop_change() {
    let dir = temp_dir("roundtrip");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    let (stored_object_id, imaging_with_range) = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let before = service.commit().unwrap();

        // 生成候选：按显影底图取样一个蓝色样本。
        let candidate = service
            .request_range_candidate(RangeRuleWire::Color {
                sample_rgb: [0.1, 0.2, 0.9],
                hue_width: 30.0,
                softness: 10.0,
                chroma_gate: true,
            })
            .unwrap();
        assert!(!candidate.content_id.is_empty());

        // 确认候选：对象入档，拿到引用身份。
        let confirm = service.confirm_range_candidate().unwrap();
        assert!(confirm.object_id.starts_with("range-"));
        assert_eq!(confirm.content_id, candidate.content_id);

        // 调用方把引用挂到蒙版组件，走正常提交。
        service
            .set_manual_masks(Some(range_segment(
                &confirm.object_id,
                &confirm.develop_prefix,
            )))
            .unwrap();
        let snap = service.commit().unwrap();
        assert_ne!(snap.imaging_id(), before.imaging_id(), "范围应进入成像身份");
        let result = (confirm.object_id, snap.imaging_id().to_string());
        service.close_archive().unwrap();
        result
    };

    // 重开：改全局曝光（显影前缀变化），范围引用与成像身份仍应保持（R2）。
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        let doc = service.document().unwrap();
        let geometry = &doc.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
        match geometry {
            ComponentGeometry::ColorRange { object_id, .. } => {
                assert_eq!(object_id, &stored_object_id, "重开后范围引用应保持")
            }
            _ => panic!("范围组件类型应保持颜色范围"),
        }
        // 改曝光后成像身份应变化（显影键变化），但蒙版段与范围对象引用仍在。
        service
            .set_param("exposure.ev", ParamValue::F32(0.5))
            .unwrap();
        let snap = service.commit().unwrap();
        assert_ne!(
            snap.imaging_id(),
            imaging_with_range,
            "改显影应改变成像身份"
        );
        let doc2 = service.document().unwrap();
        let geometry2 = &doc2.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
        match geometry2 {
            ComponentGeometry::ColorRange { object_id, .. } => {
                assert_eq!(object_id, &stored_object_id, "改显影后范围引用仍在")
            }
            _ => panic!("范围组件类型应保持颜色范围"),
        }
        service.close_archive().unwrap();
    }
}

#[test]
fn confirm_without_candidate_is_stale() {
    let dir = temp_dir("no-candidate");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    let result = service.confirm_range_candidate();
    assert!(
        matches!(result, Err(ServiceError::Stale(_))),
        "无候选时确认应受阻: {result:?}"
    );
}

/// 候选覆盖预览：生成候选后可读回 RGBA 网格，确认消费后清空；无候选返回 None。
#[test]
fn candidate_preview_readable_then_cleared() {
    let dir = temp_dir("preview");
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();

    assert!(
        service.range_candidate_preview().is_none(),
        "无候选时无预览"
    );
    let _ = service
        .request_range_candidate(RangeRuleWire::Color {
            sample_rgb: [0.1, 0.2, 0.9],
            hue_width: 30.0,
            softness: 10.0,
            chroma_gate: true,
        })
        .unwrap();
    let preview = service.range_candidate_preview().expect("候选应有预览");
    assert!(preview.width > 0 && preview.height > 0);
    assert_eq!(
        preview.rgba.len(),
        (preview.width * preview.height) as usize * 4
    );
    assert!(preview.rect_x1 > preview.rect_x0 && preview.rect_y1 > preview.rect_y0);

    let _ = service.confirm_range_candidate().unwrap();
    assert!(
        service.range_candidate_preview().is_none(),
        "确认后候选槽清空，预览也应清空"
    );
}
