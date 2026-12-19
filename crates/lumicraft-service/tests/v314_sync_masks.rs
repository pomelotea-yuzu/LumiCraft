//! V3-14/4.2/4.3 · 同步时在目标上按参考意图重新识别并建蒙版。
//! 源有自动蒙版，目标无同类；注入合成 provider，跑同步后在目标档库读到自动蒙版。
//! 验证不传轮廓/笔迹：目标覆盖来自 provider 在目标显影输入上的新识别。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{AutoRegionKind, AutoSelectKind, CoverageRect};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{EditorService, ServiceError, SyncOutcome, SyncRequest};

fn dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v314-syncmask-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &Path, base: u8) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([base + x as u8, 50 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticAuto;

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        "synthetic-sync-auto-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let (w, h) = ((proxy.width / 2).max(2), (proxy.height / 2).max(2));
        Ok(RawAuto {
            kind,
            width: w,
            height: h,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: w,
                y1: h,
            },
            fraction: 0.9,
            samples: vec![0.9; (w * h) as usize],
        })
    }
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

/// 目标无同类蒙版 → 同步时按参考意图在目标上重新识别并建 auto 蒙版。
#[test]
fn sync_recognizes_new_mask_on_target() {
    let root = dir("recognize");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);

    // 源 A：请求主体候选 → 确认成 auto 范围对象 → 挂到命名蒙版。
    service.activate_photo(&a).unwrap();
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let confirmed = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    let wire = lumicraft_core::ComponentGeometry::Automatic {
        object_id: confirmed.object_id.clone(),
        develop_prefix: confirmed.develop_prefix.clone(),
        selection: AutoSelectKind::Subject,
        person_id: String::new(),
        rule: String::new(),
        rule_version: 1,
    };
    let mask = lumicraft_core::ManualMask {
        id: 1,
        name: "压暗天空".to_string(),
        enabled: true,
        components: vec![lumicraft_core::MaskComponent {
            id: 1,
            enabled: true,
            blend: lumicraft_core::BlendOp::Add,
            inverted: false,
            geometry: wire,
        }],
        edge: lumicraft_core::EdgeAdjust {
            inset: 0,
            smooth: 0,
            feather: 0,
        },
        refine: Vec::new(),
        inverted: false,
        params: lumicraft_core::ParamSet::new(),
        boundary: None,
        protection: None,
    };
    let seg = lumicraft_core::ManualMaskSegment {
        version: lumicraft_core::MANUAL_MASK_SEGMENT_VERSION,
        masks: vec![mask],
    };
    service.set_manual_masks(Some(seg)).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    // 目标 B：无档。同步只选蒙版 1。
    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            target_ids: vec![b.clone()],
        })
        .unwrap();
    let row = &pre.rows[0];
    let target_sha = row.binding_sha256.clone().unwrap();
    service.activate_photo(&a).unwrap();
    let req = SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        source_photo_id: a.clone(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![b.clone()],
        keys: Vec::new(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: Some(SyncSourceConfirmation {
            source_photo_id: a.clone(),
            binding_sha256: service.current_binding().unwrap().sha256,
            activation_id: service.activation_id(),
            edit_context: service.edit_context().unwrap(),
            no_record: service.variant_info().is_none(),
            variant_id: service.variant_info().map(|v| v.variant_id),
            revision: Some(service.revision().unwrap()),
            revision_token: service.variant_info().map(|v| v.revision_token),
        }),
        target_variants: vec![SyncTargetChoice {
            photo_id: b.clone(),
            variant_id: None,
            expected_revision: None,
            expectation: Some(SyncTargetExpectation::NoRecord),
            binding_sha256: Some(target_sha),
        }],
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: vec![1],
    };
    let job = service.sync_begin(req).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }),
        "{:?}",
        batch.items[0].outcome
    );

    // 目标档库应有自动蒙版（在目标显影输入上重新识别的范围）。
    service.activate_photo(&b).unwrap();
    let doc = service.document().unwrap();
    let has_auto = doc.manual_masks.as_ref().is_some_and(|seg| {
        seg.masks.iter().any(|m| {
            m.components.iter().any(|c| {
                matches!(
                    c.geometry,
                    lumicraft_core::ComponentGeometry::Automatic { .. }
                )
            })
        })
    });
    assert!(has_auto, "目标应生成自动蒙版（重新识别），不是空或仅套参数");
    std::fs::remove_dir_all(root).ok();
}
