//! C33 T11 · 受控生命周期回归：取消／作废与完成错开、可见失败与原票重试、
//! 交付前拒交不留待 ACK 租约。只在本机进程内用测试探针与可控内核，不改产品路径。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "夹具用固定小尺寸与显式像素构造"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lumicraft_core::{LensBlurKernel, LensExecError, RenderTarget};

use crate::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use crate::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use crate::export_probe::{ExportProbe, ExportProbePoint};
use crate::person::ProxyImage;
use crate::{EditorService, OutputFormat, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-c33life-{tag}-{}-{n}",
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
        "synthetic.depth.c33life.r1".into()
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

/// 生效散景的服务：确认当前照片的深度。
fn lens_service(root: &Path, names: &[&str]) -> Arc<EditorService> {
    let mut paths = Vec::new();
    for name in names {
        let path = root.join(name);
        fixture_png(&path);
        paths.push(path);
    }
    let service = EditorService::with_observe(true);
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&paths).unwrap();
    service
        .set_depth_provider_for_test(Arc::new(SyntheticDepth))
        .unwrap();
    let _req = service.request_depth().unwrap();
    service.confirm_depth(0.5, 0.5, 60, false).unwrap();
    Arc::new(service)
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

fn png_files(out: &Path) -> usize {
    std::fs::read_dir(out).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "png"))
            .count()
    })
}

/// C33 真机混合串暴露：编码期曾同时占有两个 A 整图 Work 租约，挤掉 TIFF 显影。
/// 不依赖尺寸/机器内存：禁用夹具工作图驻留，停在共享帧第一次读取之前核对归还。
#[test]
fn frozen_lens_encoder_only_holds_the_result_frame() {
    let root = dir("lens-before-encode");
    let service = lens_service(&root, &["shot.png"]);
    *service.cache.lock().unwrap() = crate::cache::WorkCache::new(service.budget(), 0);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut request = frozen_request(&service, &out);
    request.size = OutputSize::Original;
    let BatchStart::Accepted(batch) = service.export_begin(&request).unwrap() else {
        panic!("批项应被接纳");
    };
    let point = ExportProbePoint::LensBeforeEncode;
    let probe = Arc::new(ExportProbe::new([point]));
    service
        .install_export_probe_for_test(Arc::clone(&probe))
        .unwrap();
    let runner = {
        let service = Arc::clone(&service);
        thread::spawn(move || service.export_drive(batch.id))
    };
    let reached = probe.await_arrival(point);
    let work_at_encode = service.budget_snapshot().work;
    let published_at_encode = out.join("shot.png").exists();
    probe.release(point);
    let done = runner.join().unwrap().unwrap();
    assert!(reached, "必须到达共享成片编码相位");
    assert_eq!(
        work_at_encode,
        64 * 48 * 16 + 64 * (48 * 20 + 4),
        "只保留一份已完成的 RGBAf32 成片和有限编码行窗"
    );
    assert!(!published_at_encode, "不得提前发布");
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert_eq!(png_files(&out), 1);
    assert_eq!(service.budget_snapshot().work, 0, "编码结束后归还成片租约");
}

/// Another consumer takes every remaining byte after the producer starts.
/// The first ticket must still deliver its already-reserved output.
#[test]
fn competing_work_cannot_steal_a_prebooked_lens_result() {
    use crate::budget::BudgetKind;
    let root = dir("lens-prebook");
    let service = lens_service(&root, &["shot.png"]);
    *service.cache.lock().unwrap() = crate::cache::WorkCache::new(service.budget(), 0);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut request = frozen_request(&service, &out);
    request.size = OutputSize::Original;
    let BatchStart::Accepted(batch) = service.export_begin(&request).unwrap() else {
        panic!("expected admitted batch");
    };
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let kernel = Arc::new(SlowKernel {
        gate: Arc::clone(&gate),
    });
    let runner = {
        let service = Arc::clone(&service);
        thread::spawn(move || {
            lumicraft_core::with_lens_kernel(kernel, || service.export_drive(batch.id))
        })
    };
    let (lock, cv) = &*gate;
    let state = lock.lock().unwrap();
    let (mut state, _) = cv
        .wait_timeout_while(state, Duration::from_secs(8), |s| !s.0)
        .unwrap();
    assert!(state.0, "must reach actual kernel");
    let used = service.budget_snapshot().work;
    assert!(
        used >= 64 * 48 * (16 + 16 + 8),
        "source, formed image and fields are in the grant"
    );
    let remaining = service.budget().available(BudgetKind::Work);
    let competitor = service
        .budget()
        .try_acquire(BudgetKind::Work, remaining)
        .unwrap();
    assert_eq!(service.budget().available(BudgetKind::Work), 0);
    state.1 = true;
    cv.notify_all();
    drop(state);
    let done = runner.join().unwrap().unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert_eq!(service.budget_snapshot().work, competitor.bytes());
    drop(competitor);
    assert_eq!(service.budget_snapshot().work, 0);
}

/// C33 T11 · 散景帧已生产、编码完成后才到达的取消：不得发布、租约归零、
/// 批位归还，且同一服务能再次接纳并完成出片。
#[test]
fn frozen_lens_cancel_after_completion_never_publishes_and_recovers() {
    let root = dir("frozen-cancel");
    let service = lens_service(&root, &["shot.png"]);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&frozen_request(&service, &out))
        .unwrap()
    else {
        panic!("批项应被接纳");
    };
    let probe = Arc::new(ExportProbe::new([
        ExportProbePoint::FrozenBeforeFinalCancel,
    ]));
    service
        .install_export_probe_for_test(Arc::clone(&probe))
        .unwrap();
    let runner = {
        let service = Arc::clone(&service);
        thread::spawn(move || service.export_drive(batch.id))
    };
    assert!(
        probe.await_arrival(ExportProbePoint::FrozenBeforeFinalCancel),
        "必须停在末次取消检查前"
    );
    assert!(service.export_stop(batch.id), "停止请求应被接受");
    probe.release(ExportProbePoint::FrozenBeforeFinalCancel);
    let done = runner.join().expect("thread").expect("drive");
    assert!(
        matches!(done.items[0].state, BatchItemState::Cancelled { .. }),
        "完成后迟到的取消必须记为取消: {:?}",
        done.items[0].state
    );
    assert_eq!(png_files(&out), 0, "不得发布成片");
    let evidence = service.trace_events();
    assert!(evidence.iter().any(|row| row.stage == "lens-exec"));
    assert!(!evidence.iter().any(|row| row.stage == "lens-published"));
    assert!(!service.batch_busy(), "终态后批位归还");
    let canceled_work = service.budget_snapshot().work;
    // 恢复：同一服务再次接纳并完成出片。
    let BatchStart::Accepted(again) = service
        .export_begin(&frozen_request(&service, &out))
        .unwrap()
    else {
        panic!("恢复后应再次接纳");
    };
    let done = service.export_drive(again.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "恢复后应成功发布: {:?}",
        done.items[0].state
    );
    assert_eq!(png_files(&out), 1);
    // 取消后的常驻（Q-009 显影缓存）不得超过正常完成后的常驻：不遗留共享帧/暂存租约。
    let published_work = service.budget_snapshot().work;
    assert!(
        canceled_work <= published_work,
        "取消不得比正常完成多留租约: canceled={canceled_work} published={published_work}"
    );
}

/// 首次散景执行返回暂态命令失败的测试内核；后续调用委托 CPU 叶算子。
#[derive(Debug)]
struct FailOnceKernel {
    failed: AtomicBool,
}

impl LensBlurKernel for FailOnceKernel {
    fn identity(&self) -> &'static str {
        "lens-kernel:test:fail-once"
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
        if !self.failed.swap(true, Ordering::SeqCst) {
            return Err(LensExecError::Backend);
        }
        lumicraft_core::apply_lens_blur(src, depth, guide, width, height, focus, strength);
        Ok(())
    }
}

/// C33 T11 · 命令失败可见且可重试：前项已发布成片保持不变，失败项无残留，
/// 原票重试后完整成功。
#[test]
fn backend_failure_is_visible_retryable_and_prior_published_item_kept() {
    let root = dir("backend-fail");
    let service = lens_service(&root, &["shot.png"]);
    let first = root.join("first");
    let second = root.join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    // 前项：正常发布。
    let BatchStart::Accepted(batch1) = service
        .export_begin(&frozen_request(&service, &first))
        .unwrap()
    else {
        panic!("前项应被接纳");
    };
    let done1 = service.export_drive(batch1.id).unwrap();
    assert!(matches!(
        done1.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert_eq!(png_files(&first), 1);
    let resident = service.budget_snapshot().work;
    let photo = done1.items[0].photo_id.clone();
    // 后项：散景执行首次派工失败（暂态命令错误）。
    let BatchStart::Accepted(batch2) = service
        .export_begin(&frozen_request(&service, &second))
        .unwrap()
    else {
        panic!("后项应被接纳");
    };
    let kernel = Arc::new(FailOnceKernel {
        failed: AtomicBool::new(false),
    });
    let done2 =
        lumicraft_core::with_lens_kernel(kernel, || service.export_drive(batch2.id)).unwrap();
    let BatchItemState::Failed {
        reason, retryable, ..
    } = &done2.items[0].state
    else {
        panic!("后项应失败: {:?}", done2.items[0].state);
    };
    assert!(retryable, "暂态命令失败必须可重试: {reason}");
    assert!(
        reason.contains("lens_backend_retryable"),
        "失败须带稳定可见码: {reason}"
    );
    assert_eq!(png_files(&second), 0, "失败项不得留下暂存或半成品");
    assert_eq!(png_files(&first), 1, "已发布前项保持不变");
    // 失败不得比已发布前项多留常驻（Q-009 显影缓存之外的共享帧/暂存租约）。
    assert!(
        service.budget_snapshot().work <= resident,
        "失败后不得遗留额外租约: now={} resident={resident}",
        service.budget_snapshot().work
    );
    // 原票重试：内核已恢复（委托 CPU），完整重取后发布成功。
    service
        .export_retry_with_worker(batch2.id, &photo, None, None)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let published = loop {
        if let Some(status) = service.export_status(batch2.id)
            && status.done
        {
            break matches!(status.items[0].state, BatchItemState::Published { .. });
        }
        assert!(Instant::now() < deadline, "重试驱动超时");
        thread::sleep(Duration::from_millis(20));
    };
    assert!(published, "原票重试应完整成功");
    assert_eq!(png_files(&second), 1);
    assert_eq!(png_files(&first), 1);
    let executions: Vec<serde_json::Value> = service
        .trace_events()
        .iter()
        .filter(|row| row.stage == "lens-published")
        .map(|row| serde_json::from_str(&row.detail).unwrap())
        .collect();
    assert_eq!(executions.len(), 2);
    assert_eq!(executions[1]["ticket"]["batchId"], batch2.id);
    assert_eq!(executions[1]["ticket"]["attempt"], 2);
    assert_ne!(executions[0]["execution"], executions[1]["execution"]);
}

/// 慢内核：进入后通知控制线程，等放行再委托 CPU 叶算子。
#[derive(Debug)]
struct SlowKernel {
    gate: Arc<(Mutex<(bool, bool)>, Condvar)>,
}

impl LensBlurKernel for SlowKernel {
    fn identity(&self) -> &'static str {
        "lens-kernel:test:slow"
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
        let (lock, cv) = &*self.gate;
        let mut state = lock.lock().unwrap();
        state.0 = true;
        cv.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.1 && Instant::now() < deadline {
            let (next, _) = cv.wait_timeout(state, Duration::from_millis(50)).unwrap();
            state = next;
        }
        drop(state);
        lumicraft_core::apply_lens_blur(src, depth, guide, width, height, focus, strength);
        Ok(())
    }
}

/// C33 T11（D3）· 比较帧在渲染中会话被作废：交付前拒交，不得遗留待 ACK 租约。
#[test]
fn compare_void_during_render_leaves_no_pending_ack() {
    let root = dir("compare-void");
    let service = lens_service(&root, &["a.png", "b.png"]);
    let ws = service.workspace_snapshot().unwrap();
    let photo = |index: usize| -> String {
        ws.wire()["entries"][index]["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (a, b) = (photo(0), photo(1));
    let opened = service.compare_open_photos(&ws.id, &a, &b).unwrap();
    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let kernel = Arc::new(SlowKernel {
        gate: Arc::clone(&gate),
    });
    let worker = {
        let service = Arc::clone(&service);
        thread::spawn(move || {
            lumicraft_core::with_lens_kernel(kernel, || {
                service.compare_frame(
                    opened.session_id,
                    0,
                    1,
                    RenderTarget::Fit {
                        width: 32,
                        height: 24,
                    },
                )
            })
        })
    };
    // 等内核确认渲染已进入散景执行，先作废会话，再放行使渲染走到交付检查。
    {
        let (lock, cv) = &*gate;
        let mut state = lock.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.0 {
            assert!(Instant::now() < deadline, "渲染未进入散景执行");
            let (next, _) = cv.wait_timeout(state, Duration::from_millis(50)).unwrap();
            state = next;
        }
        drop(state);
        service.compare_close(opened.session_id);
        let mut state = lock.lock().unwrap();
        state.1 = true;
        cv.notify_all();
    }
    let result = worker.join().expect("thread");
    assert!(
        matches!(&result, Err(ServiceError::Stale("compare_session"))),
        "会话作废后迟到的帧必须拒交: {result:?}"
    );
    assert_eq!(service.frame_pending(), 0, "拒交不得遗留待 ACK 登记");
    assert_eq!(service.frame_lease_outstanding(), 0, "拒交不得遗留帧租约");
    let evidence = service.trace_events();
    assert!(
        !evidence.iter().any(|row| row.stage == "lens-exec"),
        "obsolete attempt no longer delivers a producer result"
    );
    assert!(!evidence.iter().any(|row| row.stage == "lens-accepted"));
}

#[test]
fn v318_stop_full_frame_encoder_preserves_edit_and_cleans_staging() {
    let root = dir("v318-stop");
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    let photo = root.join("source.png");
    fixture_png(&photo);
    let service = Arc::new(EditorService::new());
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[photo]).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Tiff,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&req).unwrap() else {
        panic!("TIFF batch must be accepted");
    };
    let probe = Arc::new(ExportProbe::new([ExportProbePoint::OutputBeforeFullEncode]));
    service
        .install_export_probe_for_test(Arc::clone(&probe))
        .unwrap();
    let id = batch.id;
    let worker = {
        let service = Arc::clone(&service);
        thread::spawn(move || service.export_drive(id).unwrap())
    };
    assert!(probe.await_arrival(ExportProbePoint::OutputBeforeFullEncode));
    service
        .set_param("tone.contrast", crate::ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    assert!(service.export_stop(id));
    probe.release(ExportProbePoint::OutputBeforeFullEncode);
    let done = worker.join().unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Cancelled { .. }
    ));
    assert_eq!(std::fs::read_dir(out).unwrap().count(), 0);
    assert_eq!(service.export_unfinished().unwrap().len(), 1);
    assert_eq!(service.revision().unwrap(), req.base_revision + 1);
}
