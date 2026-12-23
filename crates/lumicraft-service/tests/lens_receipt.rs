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
    let s = EditorService::with_observe(true);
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
        naming: None,
        privacy: None,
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
    let completion = s.complete_preview(task.token, s.execute_preview(&task));
    assert!(completion.events.iter().any(|event| matches!(
        event,
        lumicraft_service::preview::PreviewEvent::FrameAccepted(_)
    )));
}

fn assert_pair(
    service: &EditorService,
    stage: &str,
    endpoint: &str,
    select: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let events = service.trace_events();
    let (producer, detail) = events
        .iter()
        .filter(|event| event.stage == stage)
        .map(|event| (event, serde_json::from_str(&event.detail).unwrap()))
        .find(|(_, detail)| select(detail))
        .unwrap();
    assert!(producer.task_id.is_some());
    assert!(events.iter().any(|event| event.stage == endpoint
        && event.detail == producer.detail
        && event.task_id == producer.task_id
        && event.seq == producer.seq
        && event.source_id == producer.source_id));
    detail
}

#[test]
fn receipts_follow_completed_core_to_accepted_preview_and_published_attempt() {
    let root = dir("receipts");
    let s = service(&root, true);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = s.export_begin(&frozen_request(&s, &out)).unwrap() else {
        panic!("批项应被接纳");
    };
    let kernel: Arc<dyn LensBlurKernel> = Arc::new(NamedBackend("lens-kernel:test:receipt"));
    let done =
        lumicraft_core::with_lens_kernel(Arc::clone(&kernel), || s.export_drive(batch.id)).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    let export = assert_pair(&s, "lens-exec", "lens-published", |r| {
        r["route"] == "export"
    });
    assert_eq!(export["ticket"]["batchId"], batch.id);
    assert_eq!(export["ticket"]["photoId"], done.items[0].photo_id);
    assert_eq!(export["ticket"]["attempt"], 1);
    assert_eq!(export["target"]["mode"], "fit");
    assert_eq!(export["core"]["width"], 64);
    assert_eq!(export["core"]["completed"], 1);
    assert_eq!(export["core"]["backend"], "lens-kernel:test:receipt");

    lumicraft_core::with_lens_kernel(kernel, || run_fit_preview(&s, 1));
    let preview = assert_pair(&s, "lens-exec", "lens-accepted", |r| {
        r["route"] == "preview"
    });
    assert_eq!(preview["ticket"]["seq"], 1);
    assert_eq!(preview["output"]["width"], 32);
    assert_eq!(
        preview["core"]["width"], 64,
        "核定义在完整 O 网格而非 Fit 交付尺寸"
    );
    assert_ne!(preview["execution"], export["execution"]);

    run_fit_preview(&s, 2);
    let cpu = assert_pair(&s, "lens-exec", "lens-accepted", |r| {
        r["ticket"]["seq"] == 2
    });
    assert_eq!(cpu["core"]["backend"], "lens-kernel:cpu:1");

    // 无镜头附件的照片不产生逐帧回执（C23 T08 复测性能修复：逐帧回执在
    // Release 上有可测开销，只保留给随图实际派工的镜头证据面）。
    let plain = service(&dir("no-lens"), false);
    run_fit_preview(&plain, 1);
    assert!(
        !plain
            .trace_events()
            .iter()
            .any(|event| event.stage.starts_with("lens-")),
        "无镜头附件的预览不得产生 lens-* 事件"
    );

    // 停用/零强度时附件解析返回 None，预览同样不发回执；比较侧的合法旁路
    // 仍由 comparison_pairs_same_intent_on_two_sides_to_their_own_frozen_revisions
    // 按 compare 路由覆盖，不依赖预览逐帧回执。
    let disabled = service(&dir("disabled"), true);
    disabled.set_depth_settings(false, 60).unwrap();
    run_fit_preview(&disabled, 1);
    assert!(
        !disabled
            .trace_events()
            .iter()
            .any(|event| event.stage.starts_with("lens-")),
        "停用镜头后的预览不得产生 lens-* 事件"
    );
}

#[test]
fn comparison_pairs_same_intent_on_two_sides_to_their_own_frozen_revisions() {
    use lumicraft_service::VariantRequest;
    let s = service(&dir("compare-identity"), true);
    let first = s.variant_info().unwrap();
    let workspace = s.workspace_snapshot().unwrap();
    let second = s
        .variant_save_as(VariantRequest {
            workspace_id: workspace.id,
            photo_id: workspace.current.unwrap(),
            activation_id: s.activation_id(),
            variant_id: Some(first.variant_id.clone()),
            name: Some("侧 B".into()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap();
    // A keeps actual lens; B keeps an independent confirmed revision with legal bypass.
    s.set_depth_settings(false, 60).unwrap();
    let _ = s.flush_saves(std::time::Duration::from_secs(2));
    let open = s
        .compare_open(&first.variant_id, &second.variant.variant_id)
        .unwrap();
    let target = RenderTarget::Fit {
        width: 32,
        height: 24,
    };
    for (side, info, stage) in [(0, open.left, "lens-exec"), (1, open.right, "lens-bypass")] {
        let data = s.compare_frame(open.session_id, side, 7, target).unwrap();
        let (wire, _) = lumicraft_service::decode_compare(&data).unwrap();
        let detail = assert_pair(&s, stage, "lens-accepted", |r| r["ticket"]["side"] == side);
        assert_eq!(detail["planId"], wire.plan_id);
        assert_eq!(detail["ticket"]["sessionId"], wire.session_id);
        assert_eq!(detail["ticket"]["intent"], wire.intent);
        assert_eq!(detail["ticket"]["variantId"], info.variant_id);
        assert_eq!(
            detail["ticket"]["revisionToken"].as_str(),
            info.revision_token.as_deref()
        );
        assert_eq!(detail["revision"], info.revision);
        assert!(s.release_frame(&format!("compare:{}:{side}:7", open.session_id)));
    }
}

/// C23 T08 复测 · 逐帧回执只服务散景证据：无镜头附件的预览不产生 lens-* 事件
/// （Release 上每次请求/交付的 JSON 与有界日志写入会抬 EV 确认 p95）；
/// 有镜头附件时仍须有 accepted 与执行／旁路回执。
#[test]
fn lens_free_preview_emits_no_lens_receipts() {
    let root = dir("no-lens-preview");
    let plain = service(&root, false);
    run_fit_preview(&plain, 1);
    assert!(
        !plain
            .trace_events()
            .iter()
            .any(|event| event.stage.starts_with("lens-")),
        "无镜头附件的预览不得产生 lens-* 逐帧回执"
    );

    let lensed_root = dir("lens-preview");
    let lensed = service(&lensed_root, true);
    run_fit_preview(&lensed, 1);
    let events = lensed.trace_events();
    assert!(
        events.iter().any(|event| event.stage == "lens-accepted"),
        "有镜头附件的预览仍须产生 lens-accepted 回执"
    );
    assert!(
        events
            .iter()
            .any(|event| event.stage == "lens-exec" || event.stage == "lens-bypass"),
        "有镜头附件的预览仍须产生执行／旁路回执"
    );
}
