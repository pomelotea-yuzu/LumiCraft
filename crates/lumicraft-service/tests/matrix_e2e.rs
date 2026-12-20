//! C03-V14–V20 的服务层复跑证据（任务 7.3）。
//!
//! 这些用例只走生产服务，不调用原型；每条都用真文件与稳定码，结果由
//! `cargo test -p lumicraft-service --test matrix_e2e -- --nocapture --test-threads=1` 复跑。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lumicraft_core::{LocalRegion, ParamValue, PixelRegion, RenderTarget};
use lumicraft_io::{Faults, IoError};
use lumicraft_service::budget::{BudgetConfig, BudgetKind};
use lumicraft_service::faults::{FaultInjector, FaultPoint};
use lumicraft_service::preview::PreviewTask;
use lumicraft_service::{
    CancelOutcome, CropRect, EditPatch, EditorService, ExportSpec, ExportStart, GradientEnd,
    OutputFormat, PreviewDecision, PreviewEvent, ServiceError, ViewportSignature,
};

static DIR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = DIR_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lumicraft-matrix-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("临时目录");
    p
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(2, 2, |_, _| image::Rgba([r, g, b, 255]));
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .expect("PNG 编码");
    bytes
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 4,
        height: 4,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn request(service: &EditorService, seq: u64, target: RenderTarget) -> PreviewTask {
    match service
        .request_preview(seq, viewport(), target)
        .expect("请求应被接受")
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

fn export(service: &EditorService, target: PathBuf) -> u64 {
    let snapshot = service.committed().expect("已提交快照");
    match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target,
            encode: None,
        })
        .expect("导出入场")
    {
        ExportStart::Accepted(task) => task.id,
        ExportStart::Busy => panic!("首个任务不该忙"),
    }
}

fn is_target_exists(error: &ServiceError) -> bool {
    error.stable_code()
        == IoError::new(
            lumicraft_io::Stage::Publish,
            lumicraft_io::IoErrorCode::TargetExists,
        )
        .stable_code()
}

#[test]
fn v14_export_survives_draft_and_source_switch_during_run() {
    let d = dir("v14");
    let a = d.join("a.png");
    let b = d.join("b.png");
    std::fs::write(&a, png(40, 60, 80)).unwrap();
    std::fs::write(&b, png(200, 10, 20)).unwrap();

    let baseline = EditorService::new();
    baseline.open(&a).unwrap();
    baseline.commit().unwrap();
    let reference = d.join("reference.png");
    let ref_id = export(&baseline, reference.clone());
    baseline.run_export(ref_id).unwrap();
    let expected = std::fs::read(&reference).unwrap();

    let delayed = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::from_millis(300)),
    ));
    delayed.open(&a).unwrap();
    let snapshot_a = delayed.commit().unwrap();
    let out = d.join("during.png");
    let task = export(&delayed, out.clone());
    let worker = {
        let service = Arc::clone(&delayed);
        std::thread::spawn(move || service.run_export(task))
    };
    std::thread::sleep(Duration::from_millis(60));
    delayed
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    delayed.commit().unwrap();
    delayed.open(&b).unwrap();
    let result = worker.join().unwrap().expect("在途导出不该失败");
    assert_eq!(
        std::fs::read(&out).unwrap(),
        expected,
        "导出被草稿／切图污染"
    );
    assert_eq!(
        result.plan_id,
        lumicraft_core::RenderPlan::compile(&snapshot_a, RenderTarget::Full)
            .unwrap()
            .plan_id
    );
    println!(
        "V14 task={} plan={} 切图后成片仍等于 A 基准",
        task, result.plan_id
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v15_late_frames_and_errors_are_rejected_then_recovered() {
    let d = dir("v15");
    let source = d.join("s.png");
    std::fs::write(&source, png(70, 80, 90)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    service.commit().unwrap();

    let a = request(
        &service,
        1,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    let queued = request(
        &service,
        2,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    service.bump_view_generation();
    let stale = service.execute_preview(&a).unwrap();
    let done = service.complete_preview(a.token, Ok(stale));
    println!(
        "V15 旧帧事件={:?}",
        done.events
            .iter()
            .map(|e| format!("{e:?}"))
            .collect::<Vec<_>>()
    );
    assert!(done.events.iter().any(|e| matches!(
        e,
        PreviewEvent::Discarded {
            reason: lumicraft_service::preview::RejectReason::StaleView,
            ..
        }
    )));
    // 被提升的待处理票也要交还，否则下一个请求只会排队
    let _ = service.complete_preview(queued.token, Err(ServiceError::Fault("injected")));

    let last = request(
        &service,
        3,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    let failed = service.complete_preview(last.token, Err(ServiceError::Budget("preview_frame")));
    assert!(
        failed
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Failed { .. }))
    );

    let recovered = request(
        &service,
        4,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    let frame = service.execute_preview(&recovered).unwrap();
    let done = service.complete_preview(recovered.token, Ok(frame));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );
    println!("V15 最后请求 seq=4 得到自己的帧，恢复无需重启");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v16_cache_keys_cover_source_edit_and_target() {
    let d = dir("v16");
    let source = d.join("s.png");
    std::fs::write(&source, png(11, 22, 33)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    let snapshot = service.commit().unwrap();

    let a = request(
        &service,
        1,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    let first = service.execute_preview(&a).unwrap().pixels;
    let _ = service.complete_preview(a.token, Ok(service.execute_preview(&a).unwrap()));
    let b = request(
        &service,
        2,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    let second = service.execute_preview(&b).unwrap().pixels;
    let _ = service.complete_preview(b.token, Ok(service.execute_preview(&b).unwrap()));
    assert_eq!(first, second);
    assert!(service.cache_stats().hits >= 1);

    // 换目标：成像身份不变、计划身份变
    let region = request(
        &service,
        3,
        RenderTarget::Region(PixelRegion {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        }),
    );
    assert_eq!(region.identity.edit_generation, snapshot.revision);
    assert_ne!(region.plan_id, a.plan_id);

    // 驱逐后重算像素等价。C04 起缓存的是**显影工作图**，键只含实际影响它的上游项
    // （源、版本、全局参数）；裁剪与局部渐变不进这个键，见 composition_pixels 的对照。
    assert!(service.evict_work_cache(&snapshot.develop_key()));
    let c = request(
        &service,
        4,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    let third = service.execute_preview(&c).unwrap().pixels;
    assert_eq!(first, third);

    // 同路径换内容：身份变化，旧缓存不可复用
    std::fs::write(&source, png(200, 100, 50)).unwrap();
    let reopened = service.open(&source).unwrap();
    let new_snapshot = service.commit().unwrap();
    assert_ne!(snapshot.imaging_id(), new_snapshot.imaging_id());
    assert_eq!(reopened.identity, service.open_info().unwrap().identity);
    println!(
        "V16 hits={} misses={} evictions={} 身份从 {} 换到 {}",
        service.cache_stats().hits,
        service.cache_stats().misses,
        service.cache_stats().evictions,
        snapshot.imaging_id(),
        new_snapshot.imaging_id()
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v17_budget_and_busy_reject_then_resources_return() {
    let d = dir("v17");
    let source = d.join("s.png");
    std::fs::write(&source, png(5, 5, 5)).unwrap();
    let tight = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 1,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    tight.open(&source).unwrap();
    tight.commit().unwrap();
    let task = request(
        &tight,
        1,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    assert_eq!(
        tight.execute_preview(&task).unwrap_err(),
        // 帧峰值 256 B > 上限 1 B：C25 D4 的硬超限分类
        ServiceError::BudgetOverLimit("preview_frame")
    );
    assert_eq!(tight.budget_snapshot().preview_frame, 0);
    assert!(tight.budget_snapshot().rejects > 0);
    assert!(
        tight
            .budget()
            .try_acquire(BudgetKind::ExportSlot, 1)
            .is_ok()
    );

    let normal = EditorService::new();
    normal.open(&source).unwrap();
    normal.commit().unwrap();
    let first = export(&normal, d.join("one.png"));
    assert_eq!(
        normal
            .submit_export(ExportSpec {
                snapshot: normal.committed().unwrap(),
                format: OutputFormat::Png,
                target: d.join("two.png"),
                encode: None,
            })
            .unwrap(),
        ExportStart::Busy
    );
    normal.run_export(first).unwrap();
    assert!(!normal.export_busy(), "失败／成功后忙状态都要释放");
    println!(
        "V17 rejects={} busy=ok 归还后 previewFrame={}",
        normal.budget_snapshot().rejects,
        normal.budget_snapshot().preview_frame
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v18_existing_target_and_alias_are_never_overwritten() {
    let d = dir("v18");
    let source = d.join("source.png");
    std::fs::write(&source, png(20, 30, 40)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    service.commit().unwrap();

    let occupied = d.join("occupied.png");
    std::fs::write(&occupied, b"SENTINEL-COMPLETED-FILE").unwrap();
    let task = export(&service, occupied.clone());
    let error = service.run_export(task).unwrap_err();
    assert!(is_target_exists(&error), "实际 {error}");
    assert_eq!(
        std::fs::read(&occupied).unwrap(),
        b"SENTINEL-COMPLETED-FILE"
    );
    assert_eq!(
        std::fs::read(&source).unwrap(),
        png(20, 30, 40),
        "原片被改动"
    );

    // C04 2.3 起，指回原片的别名在接纳点就被拒（见 v18b），不再等到发布阶段才发现
    let alias = d.join("alias.png");
    std::os::unix::fs::symlink(&source, &alias).unwrap();
    let accepted = service.submit_export(ExportSpec {
        snapshot: service.committed().expect("已提交快照"),
        format: OutputFormat::Png,
        target: alias,
        encode: None,
    });
    assert!(
        matches!(accepted, Err(ServiceError::Fault("target_is_source"))),
        "软链别名应在接纳点被拒: {accepted:?}"
    );
    assert_eq!(std::fs::read(&source).unwrap(), png(20, 30, 40));
    println!("V18 同名目标在发布阶段拦住，原片别名在接纳点拦住，已有成片与原片字节不变");
    std::fs::remove_dir_all(&d).ok();
}

/// C04 2.3：另存为指回原片时，要在接纳点就拒掉，而不是渲染完再撞发布失败。
#[test]
fn v18b_source_alias_is_refused_at_acceptance() {
    let d = dir("v18b");
    let source = d.join("source.png");
    std::fs::write(&source, png(20, 30, 40)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    service.commit().unwrap();
    let snapshot = service.committed().expect("已提交快照");
    let submit = |target: PathBuf| {
        service.submit_export(ExportSpec {
            snapshot: snapshot.clone(),
            format: OutputFormat::Png,
            target,
            encode: None,
        })
    };

    let link = d.join("alias.png");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    let err = submit(link).expect_err("原片软链别名必须在接纳点被拒");
    assert_eq!(
        err.stable_code(),
        "service.fault.target_is_source",
        "实际 {err}"
    );

    let hard = d.join("hard.png");
    std::fs::hard_link(&source, &hard).unwrap();
    assert_eq!(
        submit(hard).expect_err("硬链接别名同样要拒").stable_code(),
        "service.fault.target_is_source",
        "规范路径不同但同一个 inode，也要拒"
    );

    assert!(!service.export_busy(), "被拒的接纳不得占用导出槽位");
    assert_eq!(
        std::fs::read(&source).unwrap(),
        png(20, 30, 40),
        "拒绝路径上原片一个字节都不该动"
    );

    let ok = d.join("out.png");
    let task = export(&service, ok.clone());
    service.run_export(task).expect("正常目标仍应导出成功");
    assert!(ok.exists());
    println!("V18b 接纳点拒绝软链/硬链两种别名，槽位未占用");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v19_injected_failures_leave_no_output_and_next_task_succeeds() {
    for fault in [
        Faults::BeforeWrite,
        Faults::DuringWrite,
        Faults::OnSync,
        Faults::BeforeLink,
    ] {
        let d = dir("v19");
        let source = d.join("s.png");
        std::fs::write(&source, png(20, 40, 60)).unwrap();
        let service = EditorService::with_config(
            BudgetConfig::default(),
            FaultInjector::none().with_file_fault(fault),
        );
        service.open(&source).unwrap();
        service.commit().unwrap();
        let target = d.join("out.png");
        let task = export(&service, target.clone());
        let error = service.run_export(task).unwrap_err();
        assert!(!target.exists(), "{fault:?} 留下了成片名");
        assert!(!service.export_busy());
        let leftovers: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".lumicraft-"))
            .collect();
        assert!(leftovers.is_empty(), "{fault:?} 留下临时文件");
        println!("V19 {fault:?} → {}", error.stable_code());

        let healthy = EditorService::new();
        healthy.open(&source).unwrap();
        healthy.commit().unwrap();
        let next = export(&healthy, d.join("next.png"));
        healthy.run_export(next).unwrap();
        std::fs::remove_dir_all(&d).ok();
    }
}

#[test]
fn v20_late_cancel_keeps_published_bytes() {
    let d = dir("v20");
    let source = d.join("s.png");
    std::fs::write(&source, png(60, 70, 80)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    service.commit().unwrap();
    let target = d.join("out.png");
    let task = export(&service, target.clone());
    let result = service.run_export(task).unwrap();
    let before = std::fs::read(&target).unwrap();
    assert_eq!(service.cancel_export(task), CancelOutcome::TooLate);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert_eq!(result.terminal, lumicraft_io::TerminalState::Published);
    println!("V20 发布后取消=too-late，成片 hash 保持不变");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v14_cancel_before_deadline_removes_temporary() {
    let d = dir("v14-cancel");
    let source = d.join("s.png");
    std::fs::write(&source, png(10, 20, 30)).unwrap();
    let service = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::from_millis(250)),
    ));
    service.open(&source).unwrap();
    service.commit().unwrap();
    let target = d.join("cancelled.png");
    let task = export(&service, target.clone());
    let worker = {
        let s = Arc::clone(&service);
        std::thread::spawn(move || s.run_export(task))
    };
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(service.cancel_export(task), CancelOutcome::Pending);
    assert_eq!(
        worker.join().unwrap().unwrap_err(),
        ServiceError::Cancelled("export")
    );
    assert!(!target.exists());
    let leftovers: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".lumicraft-"))
        .collect();
    assert!(leftovers.is_empty());
    println!("V19 发布前取消：无成片、无临时文件");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v18_publish_race_has_exactly_one_winner() {
    // 复用 io 的硬隔离竞态探针结论：这里只确认服务公开了同样的稳定码口径。
    let error = ServiceError::Io(IoError::new(
        lumicraft_io::Stage::Publish,
        lumicraft_io::IoErrorCode::TargetExists,
    ));
    assert_eq!(error.stable_code(), "io.publish.target_exists");
    println!(
        "V18 稳定码=io.publish.target_exists（并发胜者由 crates/lumicraft-io 的 publish 测试钉住）"
    );
}

#[test]
fn v02_failed_open_does_not_block_next_open() {
    let d = dir("v02");
    let missing = d.join("missing.png");
    let good = d.join("good.png");
    std::fs::write(&good, png(12, 34, 56)).unwrap();
    let service = EditorService::new();
    let error = service.open(&missing).unwrap_err();
    assert_eq!(error.stable_code(), "io.open.not_found");
    assert!(service.open_info().is_none(), "失败打开不得建立会话");
    let info = service.open(&good).unwrap();
    assert_eq!(info.source_kind, lumicraft_core::SourceKind::Ordinary);
    println!("V02 首次失败={}，随后打开成功", error.stable_code());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
#[ignore = "需要本机许可 NEF；由 V16 的 RAW 换轴键验证执行"]
fn v16_raw_axis_changes_cache_key() {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../datasets/raw-samples/_DSC3505.NEF");
    let service = EditorService::new();
    service.open(&root).unwrap();
    service
        .set_param("color.temperature", ParamValue::F32(0.5))
        .unwrap();
    let warm = service.commit().unwrap();
    let warm_frame = request(
        &service,
        1,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    service.execute_preview(&warm_frame).unwrap();
    let _ = service.complete_preview(
        warm_frame.token,
        Ok(service.execute_preview(&warm_frame).unwrap()),
    );

    service
        .set_param("color.temperature", ParamValue::F32(-0.5))
        .unwrap();
    let cool = service.commit().unwrap();
    assert_ne!(
        warm.imaging_id(),
        cool.imaging_id(),
        "RAW 白平衡换轴必须换缓存键"
    );
    let cool_frame = request(
        &service,
        2,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    service.execute_preview(&cool_frame).unwrap();
    assert!(service.cache_stats().misses >= 2, "换轴后不得命中旧工作图");
    println!(
        "V16 RAW 色温 +0.5={} / -0.5={}，两次 miss",
        warm.imaging_id(),
        cool.imaging_id()
    );
}

/// 回归：生产壳每次预览前用前端代次覆盖服务计数。切视图再换图时，
/// 若只靠 `open()` 内部自增，前端与后端计数失步会让每一帧 `accepted=false`、
/// 画布停在旧图。`set_view_generation` 必须让 identity 与请求代次一致。
#[test]
fn frontend_view_generation_is_authoritative_after_view_switch_and_source_change() {
    let d = dir("viewgen");
    let a = d.join("a.png");
    let b = d.join("b.png");
    std::fs::write(&a, png(60, 70, 80)).unwrap();
    std::fs::write(&b, png(10, 20, 30)).unwrap();

    let service = EditorService::new();
    service.open(&a).unwrap();
    let _ = service.commit().unwrap();

    // 前端切到视图代次 7 并请求首帧。
    service.set_view_generation(7);
    let first = request(
        &service,
        1,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    assert_eq!(
        first.identity.view_generation, 7,
        "identity 必须采纳前端代次"
    );
    let first_frame = service.execute_preview(&first).unwrap();
    let done = service.complete_preview(first.token, Ok(first_frame));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );

    // 换图：open() 内部会把计数 +1，前端继续推进到 8。
    service.open(&b).unwrap();
    let _ = service.commit().unwrap();
    service.set_view_generation(8);
    let second = request(
        &service,
        1,
        RenderTarget::Fit {
            width: 4,
            height: 4,
        },
    );
    assert_eq!(second.identity.view_generation, 8, "换图后仍须采纳前端代次");
    let second_frame = service.execute_preview(&second).unwrap();
    let done = service.complete_preview(second.token, Ok(second_frame));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_))),
        "切视图+换图后帧必须被接纳，否则画布停在旧图"
    );
    assert!(
        !done
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Discarded { .. })),
        "不得有失步丢弃"
    );
    println!("视图代次权威：切视图→换图帧仍被接纳");
    std::fs::remove_dir_all(&d).ok();
}

/// C04 任务 2.1：显影缓存键与成像身份的分界。
///
/// 与 V16 的分工：V16 管"缓存覆盖源与上游编辑"，本条管"裁剪／局部渐变会换成像身份，
/// 但不该换显影缓存键"。否则每拖一次裁剪框都要重跑一次 RAW 显影（设计 §3）。
#[test]
fn v16b_crop_and_local_change_identity_not_the_develop_cache() {
    let d = dir("v16b");
    let source = d.join("s.png");
    std::fs::write(&source, png(30, 60, 90)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    let baseline = service.commit().unwrap();
    let fit = RenderTarget::Fit {
        width: 4,
        height: 4,
    };
    let warm = request(&service, 1, fit);
    service.execute_preview(&warm).unwrap();
    assert!(service.cache_stats().misses >= 1, "首轮必须建过一次显影");
    let misses_after_develop = service.cache_stats().misses;

    let crop_gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            crop_gesture,
            &[EditPatch::Crop(Some(CropRect {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
            }))],
        )
        .unwrap();
    service.draft_commit(crop_gesture).unwrap();
    let cropped = service.committed().unwrap();
    assert_eq!(
        cropped.develop_key(),
        baseline.develop_key(),
        "裁剪不得触发重新显影"
    );
    assert_eq!(
        cropped.canonical_develop(),
        baseline.canonical_develop(),
        "显影部分的规范文本必须逐字相同"
    );
    assert_ne!(
        cropped.imaging_id(),
        baseline.imaging_id(),
        "裁剪必须换成像身份"
    );
    let after_crop = request(&service, 2, fit);
    service.execute_preview(&after_crop).unwrap();
    assert_eq!(
        service.cache_stats().misses,
        misses_after_develop,
        "裁后画面必须命中同一份显影缓存"
    );

    // 局部渐变同理：换身份、不换显影键
    let local = service.begin_gesture().unwrap();
    service
        .draft_apply(
            local,
            &[EditPatch::LocalRegion(LocalRegion::linear(
                1,
                GradientEnd { x: 0.0, y: 0.0 },
                GradientEnd { x: 2.0, y: 2.0 },
                1.0,
            ))],
        )
        .unwrap();
    service.draft_commit(local).unwrap();
    let with_local = service.committed().unwrap();
    assert_eq!(with_local.develop_key(), baseline.develop_key());
    assert_ne!(with_local.imaging_id(), cropped.imaging_id());
    let local_frame = request(&service, 3, fit);
    service.execute_preview(&local_frame).unwrap();
    assert_eq!(
        service.cache_stats().misses,
        misses_after_develop,
        "局部渐变也不该重跑显影"
    );

    // 但改全局曝光必须作废显影缓存
    let global = service.begin_gesture().unwrap();
    service
        .draft_apply(
            global,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(2.0),
            }],
        )
        .unwrap();
    service.draft_commit(global).unwrap();
    let redeveloped = service.committed().unwrap();
    assert_ne!(redeveloped.develop_key(), baseline.develop_key());
    let again = request(&service, 4, fit);
    service.execute_preview(&again).unwrap();
    assert!(
        service.cache_stats().misses > misses_after_develop,
        "上游参数变了必须重显影"
    );
    std::fs::remove_dir_all(&d).ok();
}
