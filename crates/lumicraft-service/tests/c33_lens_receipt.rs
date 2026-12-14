//! C33 T08 · 散景派工回执：每次实际执行经 trace 带出后端身份与目标，供门控诊断
//! 核对"已交付散景项由同一执行标识完成"；CPU 参照如实标注，无散景旁路不产生事件。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "夹具用固定小尺寸与显式像素构造"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{LensBlurKernel, LensExecError, RenderTarget};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{
    EditorService, OutputFormat, PreviewDecision, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-c33receipt-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn fixture_png(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(64, 48, |x, _y| {
        let v = if x % 2 == 0 { 230u8 } else { 25u8 };
        image::Rgba([v, v, v, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticDepth;

impl DepthProvider for SyntheticDepth {
    fn version(&self) -> String {
        "synthetic.depth.c33receipt.r1".into()
    }

    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.3f32; count];
        let rect = lumicraft_core::CoverageRect {
            x0: 0,
            y0: 0,
            x1: DEPTH_W,
            y1: DEPTH_H,
        };
        for y in 100..300usize {
            for x in 160..360usize {
                depth[y * DEPTH_W as usize + x] = 0.8;
            }
        }
        Ok(RawDepth {
            depth,
            valid: vec![true; count],
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.3,
            p98: 0.8,
        })
    }
}

fn service(root: &Path, with_lens: bool) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    fixture_png(&img);
    s.open_group(&[img]).unwrap();
    s.set_depth_provider_for_test(Arc::new(SyntheticDepth))
        .unwrap();
    if with_lens {
        let _req = s.request_depth().unwrap();
        s.confirm_depth(0.5, 0.5, 60, false).unwrap();
    }
    s
}

/// 命名后端：身份可进回执，执行委托 CPU 叶算子（等价命中，不引入像素差）。
#[derive(Debug)]
struct NamedBackend(&'static str);

impl LensBlurKernel for NamedBackend {
    fn identity(&self) -> &str {
        self.0
    }

    fn apply(
        &self,
        src: &mut [f32],
        depth: &[f32],
        guide: &[f32],
        width: u32,
        height: u32,
        focus: f32,
        strength: u8,
    ) -> Result<(), LensExecError> {
        lumicraft_core::apply_lens_blur(src, depth, guide, width, height, focus, strength);
        Ok(())
    }
}

fn frozen_request(service: &EditorService, out: &Path) -> BatchExportRequest {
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
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: None,
    }
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 32,
        height: 24,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn run_fit_preview(s: &EditorService, seq: u64) {
    let decision = s
        .request_preview(
            seq,
            viewport(),
            RenderTarget::Fit {
                width: 32,
                height: 24,
            },
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    s.execute_preview(&task).expect("fit preview");
}

/// T08 · 出片与准确预览的实际派工都带后端身份；CPU 参照如实标注；无散景旁路不产生。
#[test]
fn receipts_carry_backend_identity_for_export_and_preview() {
    let root = dir("receipts");
    let s = service(&root, true);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    // 出片：线程级命名后端执行，冻结 Fit2048 走共享生产者并出回执。
    let BatchStart::Accepted(batch) = s.export_begin(&frozen_request(&s, &out)).unwrap() else {
        panic!("批项应被接纳");
    };
    let kernel: Arc<dyn LensBlurKernel> =
        Arc::new(NamedBackend("lens-kernel:metal:receipt:src9:Apple M5 Pro"));
    let done = lumicraft_core::with_lens_kernel(kernel, || s.export_drive(batch.id)).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "冻结票应发布: {:?}",
        done.items[0].state
    );
    let events = s.trace_events();
    let receipts: Vec<_> = events
        .iter()
        .filter(|event| event.stage == "lens-exec")
        .collect();
    assert!(
        receipts.iter().any(|event| {
            event.detail.contains("route=export")
                && event.detail.contains("lens-kernel:metal:receipt:src9")
                && event.detail.contains("target=fit")
                && event.detail.contains("out=")
        }),
        "出片回执须带执行身份与目标: {receipts:?}"
    );
    // 预览：同一命名后端，回执 route=preview。
    let kernel: Arc<dyn LensBlurKernel> =
        Arc::new(NamedBackend("lens-kernel:metal:receipt:src9:Apple M5 Pro"));
    lumicraft_core::with_lens_kernel(kernel, || run_fit_preview(&s, 1));
    let events = s.trace_events();
    assert!(
        events.iter().any(|event| event.stage == "lens-exec"
            && event.detail.contains("route=preview")
            && event.detail.contains("lens-kernel:metal:receipt:src9")),
        "预览回执须带执行身份"
    );
    // CPU 参照：无后端安装时如实标注 backend=cpu。
    run_fit_preview(&s, 2);
    let events = s.trace_events();
    assert!(
        events.iter().any(|event| event.stage == "lens-exec"
            && event.detail.contains("route=preview")
            && event.detail.contains("backend=cpu")),
        "CPU 参照须如实标注"
    );
    // 合法旁路：无生效散景不产生任何执行回执。
    let bypass_root = dir("bypass");
    let plain = service(&bypass_root, false);
    let before = plain
        .trace_events()
        .iter()
        .filter(|event| event.stage == "lens-exec")
        .count();
    run_fit_preview(&plain, 1);
    let after = plain
        .trace_events()
        .iter()
        .filter(|event| event.stage == "lens-exec")
        .count();
    assert_eq!(after, before, "无散景旁路不得产生执行回执");
}
