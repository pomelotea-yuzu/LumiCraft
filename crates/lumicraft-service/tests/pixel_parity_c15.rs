//! C15-02/05 · 确认皮肤的准确 Region 帧与同修订冻结 PNG 逐通道对照。
//! 口径沿用 FIX06：正式服务 Region 预览 + 独立解码出片 PNG，不用截图／缩图。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{CoverageRect, PixelRegion, RenderTarget};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::skin::{RawSkin, SkinProvider};
use lumicraft_service::{
    EditorService, OutputFormat, PreviewDecision, PreviewEvent, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-c15-parity-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[derive(Debug)]
struct WholePerson;

impl PersonProvider for WholePerson {
    fn version(&self) -> String {
        "fixture-person-parity".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, _max: u32) -> Result<Vec<RawCandidate>, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(vec![RawCandidate {
            instance: 1,
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![1.0; count],
            fraction: 1.0,
        }])
    }
}

/// 有界保护见证：中央一小块硬排除，其余为有效皮肤。
#[derive(Debug)]
struct SkinWithGuard;

impl SkinProvider for SkinWithGuard {
    fn version(&self) -> String {
        "fixture-skin-parity".to_string()
    }

    fn analyze(
        &self,
        proxy: &ProxyImage,
        _person: &lumicraft_core::CoverageMap,
    ) -> Result<RawSkin, ServiceError> {
        let (width, height) = (proxy.width, proxy.height);
        let count = (width * height) as usize;
        let mut exclusion = vec![0u8; count];
        let (gx, gy) = (width / 2, height / 2);
        for y in gy.saturating_sub(4)..=(gy + 4).min(height - 1) {
            for x in gx.saturating_sub(4)..=(gx + 4).min(width - 1) {
                exclusion[(y * width + x) as usize] = 1;
            }
        }
        Ok(RawSkin {
            width,
            height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            samples: vec![1.0; count],
            exclusion,
            fraction: 1.0,
        })
    }
}

fn fixture_png(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    // 略大于两个默认块，让取样矩形跨 x=256 的块缝。
    let image = RgbaImage::from_fn(320, 160, |x, y| {
        let ripple = ((x / 7) % 9) as u8;
        image::Rgba([
            90 + x as u8 / 3,
            110 + y as u8 / 2 + ripple,
            130 + x as u8 / 5,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn setup(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fixture_png(&source);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(WholePerson))
        .unwrap();
    service
        .set_skin_provider_for_test(Arc::new(SkinWithGuard))
        .unwrap();
    (service, source)
}

fn confirm_skin(service: &EditorService, smooth: f32) {
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(
            lumicraft_core::SkinParams {
                smooth,
                cool_warm: 0.35,
                reduce_red: 0.2,
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
}

fn region_capture(
    service: &EditorService,
    seq: u64,
    roi: PixelRegion,
    expect_skin: bool,
) -> Vec<u8> {
    let viewport = ViewportSignature {
        width: roi.width,
        height: roi.height,
        pan_x: roi.x.cast_signed(),
        pan_y: roi.y.cast_signed(),
        dpr_milli: 1000,
    };
    let task = match service
        .request_preview(seq, viewport, RenderTarget::Region(roi))
        .unwrap()
    {
        PreviewDecision::Start(task) => task,
        other @ PreviewDecision::Queue(_) => panic!("unexpected preview decision {other:?}"),
    };
    assert_eq!(
        task.snapshot.imaging_id(),
        service.committed().unwrap().imaging_id()
    );
    assert_eq!(
        task.skin.is_some(),
        expect_skin,
        "准确帧随票的皮肤附件状态不符"
    );
    let frame = service.execute_preview(&task).unwrap();
    let bytes = frame.pixels.rgba.clone();
    assert_eq!(
        (frame.pixels.width, frame.pixels.height),
        (roi.width, roi.height)
    );
    assert!(
        service
            .complete_preview(task.token, Ok(frame))
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
    );
    bytes
}

#[test]
fn skin_region_frame_matches_frozen_png_at_same_revision() {
    let root = dir("parity");
    let (service, source) = setup(&root);
    confirm_skin(&service, 0.8);

    let roi = PixelRegion {
        x: 192,
        y: 48,
        width: 128,
        height: 64,
    };
    let frame = region_capture(&service, 1, roi, true);

    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let target = out.join("skin.png");
    let ws = service.workspace_snapshot().unwrap();
    let current = ws.current.unwrap();
    let variant = service.variant_info();
    let request = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: current.clone(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: Some(target.clone()),
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&request).unwrap() else {
        panic!("不该忙");
    };
    assert!(
        service
            .export_ticket_skin_identity_for_test(&current)
            .is_some(),
        "出片票必须冻结皮肤附件"
    );
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        done.done
            && done.items.len() == 1
            && matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let png = image::open(&target).unwrap().to_rgba8();
    assert_eq!(png.dimensions(), (320, 160));

    let mut max_diff = 0u8;
    for y in 0..roi.height {
        for x in 0..roi.width {
            let at = ((y * roi.width + x) * 4) as usize;
            let expected = png.get_pixel(roi.x + x, roi.y + y).0;
            for (actual, reference) in frame[at..at + 4].iter().zip(expected.iter()) {
                max_diff = max_diff.max(actual.abs_diff(*reference));
            }
        }
    }
    assert_eq!(
        max_diff, 0,
        "同修订准确 Region 帧必须逐通道等于独立解码的冻结 PNG"
    );

    // 停用皮肤后同一区域应出现差异。
    service.disable_skin().unwrap();
    let plain = region_capture(&service, 2, roi, false);
    let mut changed = 0usize;
    for y in 0..roi.height {
        for x in 0..roi.width {
            let at = ((y * roi.width + x) * 4) as usize;
            if frame[at..at + 4] != plain[at..at + 4] {
                changed += 1;
            }
        }
    }
    assert!(changed > 0, "确认皮肤必须改变成片像素");
    let _ = source;
}
