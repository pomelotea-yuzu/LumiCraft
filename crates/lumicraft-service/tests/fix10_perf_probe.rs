//! FIX10 · 任务23：真实 JPEG/RAW 图层负载的服务级替代测量（非 GUI；默认忽略）。
//!
//! 门禁不运行本探针；本机用
//! `cargo test -p lumicraft-service --test fix10_perf_probe -- --ignored --nocapture`
//! 记录适窗/100%/自定/低预算/并行出片的延迟、整幅求值次数与预算峰值。
//! 真实上屏帧率和像素级刷新受 macOS TCC 限制时，以服务请求→帧接纳与求值指标替代。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "性能探针用可读的直接断言与打印记录场景"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lumicraft_core::{
    LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    PixelRegion, RenderTarget, ShadowParams, SolidColor, StrokeParams,
};
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, PreviewDecision, PreviewEvent,
    ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lc-fix10-perf-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 1280,
        height: 768,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn node(id: u64, name: &str, kind: LayerKind) -> LayerNode {
    LayerNode {
        id,
        name: name.to_string(),
        kind,
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn stress_tree() -> LayerComposition {
    let mut tree = LayerComposition::new();
    let mut primary = node(
        2,
        "主图",
        LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
    );
    primary.opacity = 100;
    tree.root.children.push(primary);

    let mut solid = node(
        3,
        "带描边投影的纯色",
        LayerKind::Solid(SolidColor {
            color: [0.12, 0.2, 0.3],
            interpretation: 1,
        }),
    );
    solid.opacity = 65;
    solid.transform.center_x_permille = 700;
    solid.transform.scale_percent = 60;
    solid.stroke = Some(StrokeParams {
        enabled: true,
        color: [1.0, 1.0, 1.0],
        width_permille: 20,
        opacity_percent: 100,
    });
    solid.shadow = Some(ShadowParams {
        enabled: true,
        offset_x_permille: 30,
        offset_y_permille: 20,
        blur_permille: 40,
        color: [0.0, 0.0, 0.0],
        density_percent: 50,
    });
    tree.root.children.push(solid);

    // 未活动节点带同样的重效果：应不分配缓冲、不参与求值预算。
    let mut hidden = node(
        4,
        "隐藏重效果层",
        LayerKind::Solid(SolidColor {
            color: [0.8, 0.1, 0.1],
            interpretation: 1,
        }),
    );
    hidden.visible = false;
    hidden.stroke = Some(StrokeParams {
        enabled: true,
        color: [1.0, 0.0, 0.0],
        width_permille: 20,
        opacity_percent: 100,
    });
    hidden.shadow = Some(ShadowParams {
        enabled: true,
        offset_x_permille: 40,
        offset_y_permille: 30,
        blur_permille: 60,
        color: [0.0, 0.0, 0.0],
        density_percent: 80,
    });
    tree.root.children.push(hidden);
    tree
}

fn capture(service: &EditorService, target: RenderTarget) -> (Result<Duration, String>, usize) {
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let start = Instant::now();
    let result = (|| -> Result<usize, String> {
        let decision = service
            .request_preview(seq, viewport(), target)
            .map_err(|error| error.stable_code())?;
        let task = match decision {
            PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
        };
        let frame = service
            .execute_preview(&task)
            .map_err(|error| error.stable_code())?;
        let bytes = frame.pixels.rgba.len();
        let completion = service.complete_preview(task.token, Ok(frame));
        if !completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
        {
            return Err("frame_rejected".to_string());
        }
        Ok(bytes)
    })();
    match result {
        Ok(bytes) => (Ok(start.elapsed()), bytes),
        Err(code) => (Err(code), 0),
    }
}

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if samples.is_empty() {
        0.0
    } else {
        samples[samples.len() / 2]
    }
}

fn measure_sample(tag: &str, path: &Path, out_dir: &Path) {
    if !path.exists() {
        println!("PERF sample={tag} skipped=missing path={}", path.display());
        return;
    }
    let service = Arc::new(EditorService::new());
    let workspace = out_dir.join(format!("ws-{tag}"));
    let out = out_dir.join(format!("out-{tag}"));
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    service.attach_archive(&workspace).unwrap();
    let open_start = Instant::now();
    service.open(path).expect("打开样片");
    println!(
        "PERF sample={tag} open_ms={:.1}",
        open_start.elapsed().as_secs_f64() * 1000.0
    );

    service
        .set_layer_composition(Some(stress_tree()))
        .expect("设置图层树");
    service.commit().expect("提交图层树");
    let _ = service.flush_saves(Duration::from_secs(10));

    let dims = {
        let info = service.open_info().unwrap();
        format!("{}x{}", info.effective_size.0, info.effective_size.1)
    };
    let fit = RenderTarget::Fit {
        width: 1280,
        height: 768,
    };
    let roi = RenderTarget::Region(PixelRegion {
        x: 100,
        y: 100,
        width: 800,
        height: 600,
    });
    let scaled = RenderTarget::Scaled {
        region: PixelRegion {
            x: 100,
            y: 100,
            width: 800,
            height: 600,
        },
        width: 1200,
        height: 900,
    };
    for (name, target) in [("fit", fit), ("region100", roi), ("scaled150", scaled)] {
        // 预热一次再取三轮；记录服务请求→帧接纳耗时、整幅求值次数与预算峰值。
        lumicraft_core::lens_metrics_reset();
        lumicraft_core::lens_metrics_enable();
        let (warm, _) = capture(&service, target);
        let mut samples = Vec::new();
        let mut error = None;
        for _ in 0..3 {
            match capture(&service, target) {
                (Ok(elapsed), _) => samples.push(elapsed.as_secs_f64() * 1000.0),
                (Err(code), _) => {
                    error = Some(code);
                    break;
                }
            }
        }
        let mode_metrics = lumicraft_core::lens_metrics_snapshot();
        lumicraft_core::lens_metrics_disable();
        let snapshot = service.budget_snapshot();
        match error {
            Some(code) => println!(
                "PERF sample={tag} mode={name} dims={dims} error={code} warm={warm:?} tree_compose={} tree_recompute={} tree_band_reuse={} peak_work={}",
                mode_metrics.tree_compose,
                mode_metrics.tree_full_recompute,
                mode_metrics.tree_band_from_frame,
                snapshot.peak_work
            ),
            None => println!(
                "PERF sample={tag} mode={name} dims={dims} median_ms={:.1} warm={:?} tree_compose={} tree_recompute={} tree_band_reuse={} peak_work={} peak_external={}",
                median(samples),
                warm.map(|d| d.as_secs_f64() * 1000.0),
                mode_metrics.tree_compose,
                mode_metrics.tree_full_recompute,
                mode_metrics.tree_band_from_frame,
                snapshot.peak_work,
                snapshot.peak_external
            ),
        }
    }

    // 整幅出片：记录一轮完整求值次数与带宽峰值。
    lumicraft_core::lens_metrics_reset();
    lumicraft_core::lens_metrics_enable();
    let export_start = Instant::now();
    let snapshot = service.committed().unwrap();
    let target = out.join(format!("{tag}-full.png"));
    let started = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .expect("接纳单张导出");
    let export_ms = match started {
        ExportStart::Accepted(task) => {
            let result = service.run_export(task.id);
            let ms = export_start.elapsed().as_secs_f64() * 1000.0;
            match result {
                Ok(_) => ms,
                Err(error) => {
                    println!(
                        "PERF sample={tag} export=error code={}",
                        error.stable_code()
                    );
                    ms
                }
            }
        }
        ExportStart::Busy => {
            println!("PERF sample={tag} export=busy");
            0.0
        }
    };
    let metrics = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    let snap = service.budget_snapshot();
    println!(
        "PERF sample={tag} export={:.1}ms bytes={} tree_compose={} tree_recompute={} tree_band_reuse={} peak_work={} peak_external={}",
        export_ms,
        std::fs::metadata(&target).map_or(0, |m| m.len()),
        metrics.tree_compose,
        metrics.tree_full_recompute,
        metrics.tree_band_from_frame,
        snap.peak_work,
        snap.peak_external
    );

    // 并行出片：后台完整导出期间继续请求预览，比较预览延迟是否出现积压。
    let second_target = out.join(format!("{tag}-parallel.png"));
    let export_service = Arc::clone(&service);
    let export_thread = std::thread::spawn(move || {
        let snapshot = export_service.committed().unwrap();
        let started = export_service
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: second_target.clone(),
                encode: None,
            })
            .unwrap();
        match started {
            ExportStart::Accepted(task) => export_service.run_export(task.id).map(|_| ()),
            ExportStart::Busy => Ok(()),
        }
    });
    let mut parallel_samples = Vec::new();
    for _ in 0..2 {
        if let (Ok(elapsed), _) = capture(&service, fit) {
            parallel_samples.push(elapsed.as_secs_f64() * 1000.0);
        }
    }
    let _ = export_thread.join();
    println!(
        "PERF sample={tag} parallel_export_preview_median_ms={:.1} samples={parallel_samples:?}",
        median(parallel_samples.clone())
    );

    // 低预算：同一图层负载在 160 MiB Work 上限下的表现。
    let low_workspace = out_dir.join(format!("ws-{tag}-low"));
    std::fs::create_dir_all(&low_workspace).unwrap();
    let config = lumicraft_service::budget::BudgetConfig {
        max_work_bytes: 160 * 1024 * 1024,
        ..lumicraft_service::budget::BudgetConfig::default()
    };
    let low = EditorService::with_config(config, lumicraft_service::faults::FaultInjector::none());
    low.attach_archive(&low_workspace).unwrap();
    low.open(path).expect("低预算打开");
    low.set_layer_composition(Some(stress_tree())).unwrap();
    low.commit().unwrap();
    let (low_fit, _) = capture(&low, fit);
    let low_snap = low.budget_snapshot();
    match low_fit {
        Ok(elapsed) => println!(
            "PERF sample={tag} low_budget mode=fit ms={:.1} peak_work={} work_limit={}",
            elapsed.as_secs_f64() * 1000.0,
            low_snap.peak_work,
            low.budget().config().max_work_bytes
        ),
        Err(code) => println!(
            "PERF sample={tag} low_budget mode=fit error={code} peak_work={} work_limit={}",
            low_snap.peak_work,
            low.budget().config().max_work_bytes
        ),
    }
    let _ = low.flush_saves(Duration::from_secs(1));
    let _ = low.close_archive();
    let _ = service.flush_saves(Duration::from_secs(1));
    let _ = service.close_archive();
}

#[test]
#[ignore = "本机真实样片性能替代测量；默认门禁不运行"]
fn real_jpeg_and_raw_layer_load_probe() {
    let root = repo_root();
    let out = temp_dir("probe");
    let jpeg = root.join("datasets/person-samples/1CR59352.jpg");
    let raw = root.join("datasets/person-samples/1CR55467.CR3");
    measure_sample("jpeg", &jpeg, &out);
    measure_sample("raw", &raw, &out);
    let _ = std::fs::remove_dir_all(&out);
}
