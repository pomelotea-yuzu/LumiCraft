//! C08-04：修补／画质的执行缓冲在分配前记账，租约随执行结束归还，取消不留残件。
//!
//! 判据对应设计 D3：有活跃 C08 算子时，未记账的执行缓冲在分配前申请
//! `BudgetKind::Work`，租约覆盖预览执行或整个导出带循环；预算只够旧路径时新增
//! scratch 被拒；取消后租约回基线、临时文件清干净。
#![allow(
    clippy::cast_precision_loss,
    reason = "夹具里的坐标远小于 2^24，u32→f32 精确"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::document::GradientEnd;
use lumicraft_core::{ParamValue, RenderTarget, RepairSpot};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::{FaultInjector, FaultPoint};
use lumicraft_service::{
    CancelOutcome, EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat,
    PreviewDecision, ServiceError, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c08-budget-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 8,
        height: 6,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

/// 开一张 64×48 的渐变图并提交一版基线。
fn open(dir: &Path, config: BudgetConfig) -> EditorService {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(64, 48, 255)).unwrap();
    let service = EditorService::with_config(config, FaultInjector::none());
    service.open(&shot).unwrap();
    service.commit().unwrap();
    service
}

/// 盖一个修补点（源网格 S，像素中心口径）。
fn add_spot(service: &EditorService, id: u32, x: f32, y: f32) {
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::RepairSpot(RepairSpot {
                id,
                center: GradientEnd { x, y },
                radius: 8,
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
}

/// 打开降噪轴。
fn add_denoise(service: &EditorService, value: f32) {
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: "detail.denoise".into(),
                value: ParamValue::F32(value),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
}

/// 要一张预览票。视图意图号与请求序号都必须单调递增。
fn ask(service: &EditorService, seq: u64) -> lumicraft_service::PreviewTask {
    let published = service.publish_viewport(seq, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Fit {
                width: 8,
                height: 6,
            },
            Observation::After,
        )
        .expect("预览请求应被接纳");
    match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

/// 修补与画质活跃时，执行缓冲必须在分配前申请 `Work` 租约，执行结束后归还。
#[test]
fn the_c08_scratch_is_leased_before_allocation_and_returned_afterwards() {
    let dir = workdir("lease");
    let service = open(&dir, BudgetConfig::default());
    // 先跑一帧基线：工作图缓存会长期持有 `Work`，那是"驻留"额度，不是临时租约。
    let base = ask(&service, 1);
    let _ = service.execute_preview(&base).expect("基线帧应可执行");
    let baseline = service.budget_snapshot();

    add_spot(&service, 1, 12.5, 9.5);
    let task = ask(&service, 2);
    let frame = service.execute_preview(&task).expect("带修补的帧应可执行");
    let after = service.budget_snapshot();
    assert!(
        after.peak_work > baseline.peak_work,
        "修补执行必须申请过 Work 租约: {baseline:?} → {after:?}"
    );
    assert_eq!(after.work, baseline.work, "执行结束必须归还租约: {after:?}");
    drop(frame);
    std::fs::remove_dir_all(&dir).ok();
}

/// 预算只够旧路径时，新增 scratch 在分配前被拒：不留占用，文档不受影响。
#[test]
fn a_work_budget_that_only_fits_the_old_path_rejects_the_new_scratch() {
    let dir = workdir("reject");
    // 工作图很小，但把 Work 上限压到刚好容不下源块缓冲：新增 scratch 必须被拒。
    let service = open(
        &dir,
        BudgetConfig {
            max_work_bytes: 4096,
            ..BudgetConfig::default()
        },
    );
    let before = service.budget_snapshot();
    add_spot(&service, 1, 12.5, 9.5);
    let document = service.document().expect("有文档");
    let revision = service.revision();

    let task = ask(&service, 1);
    let error = service.execute_preview(&task).unwrap_err();
    // C25 D4：单项峰值超过 Work 硬上限 → 不可重试的明确超限（释放别的占用也装不下）
    assert_eq!(
        error,
        ServiceError::BudgetOverLimit("work"),
        "单项超硬上限必须报 over_limit"
    );
    let after = service.budget_snapshot();
    assert_eq!(after.work, before.work, "被拒时不得留下已占额度");
    assert!(after.rejects > before.rejects, "拒绝要留下计数");
    assert_eq!(
        service.document().expect("有文档"),
        document,
        "文档不受影响"
    );
    assert_eq!(service.revision(), revision);
    std::fs::remove_dir_all(&dir).ok();
}

/// 取消后租约回基线：不留成片、不留临时文件，已发布结果不变。
#[test]
fn a_cancelled_export_returns_the_scratch_lease_and_leaves_no_temp_file() {
    let dir = workdir("cancel");
    let source = dir.join("ramp.png");
    std::fs::write(&source, ramp::ramp_png(64, 48, 255)).unwrap();
    let service = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::from_millis(200)),
    ));
    service.open(&source).unwrap();
    add_spot(&service, 1, 12.5, 9.5);
    let snapshot = service.commit().unwrap();
    // 先跑一帧让工作图进缓存：基线里只有"驻留"额度，取消后必须回到这里。
    let warm = ask(&service, 1);
    let _ = service.execute_preview(&warm).expect("基线帧应可执行");
    let baseline = service.budget_snapshot();

    let target = dir.join("cancelled.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .expect("导出入场")
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    let worker = {
        let service = Arc::clone(&service);
        let id = task.id;
        std::thread::spawn(move || service.run_export(id))
    };
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(service.cancel_export(task.id), CancelOutcome::Pending);
    assert_eq!(
        worker.join().unwrap(),
        Err(ServiceError::Cancelled("export"))
    );
    assert!(!target.exists(), "取消不得留下成片");
    let after = service.budget_snapshot();
    assert_eq!(after.work, baseline.work, "取消后租约必须回基线");
    assert_eq!(after.preview_frame, 0, "帧租约必须归还");
    assert_eq!(after.encode, 0, "编码租约必须归还");
    assert_eq!(after.export_slot, 0, "导出槽位必须归还");
    assert!(!service.export_busy(), "取消后忙状态必须释放");
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lumicraft-"),
            "取消不得留下临时文件"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// 降噪轴同样算活跃 C08 算子：它与修补走同一条记账路径。
#[test]
fn the_denoise_axis_alone_also_leases_the_source_scratch() {
    let dir = workdir("denoise");
    let service = open(&dir, BudgetConfig::default());
    let base = ask(&service, 1);
    let _ = service.execute_preview(&base).expect("基线帧应可执行");
    let baseline = service.budget_snapshot();

    add_denoise(&service, 0.4);
    let task = ask(&service, 2);
    let _ = service.execute_preview(&task).expect("带降噪的帧应可执行");
    let after = service.budget_snapshot();
    assert!(
        after.peak_work > baseline.peak_work,
        "降噪执行必须申请过 Work 租约: {baseline:?} → {after:?}"
    );
    assert_eq!(after.work, baseline.work, "执行结束必须归还租约");
    std::fs::remove_dir_all(&dir).ok();
}

/// 最大配置（32 个修补点 ＋ 五个邻域阶段全开）的工作集上界。
#[test]
fn the_worst_case_working_set_is_leased_and_bounded() {
    let dir = workdir("worst");
    let service = open(&dir, BudgetConfig::default());
    let base = ask(&service, 1);
    let _ = service.execute_preview(&base).expect("基线帧应可执行");
    let baseline = service.budget_snapshot();

    // 32 个点铺满源图；五条邻域轴全开（dehaze / clarity / texture 是 C03 的，
    // 降噪与锐化是 C08 的——这里取全开，测的是最坏情况）。
    for id in 1..=32u32 {
        let x = 4.0 + (id % 8) as f32 * 7.0;
        let y = 4.0 + (id / 8) as f32 * 9.0;
        add_spot(&service, id, x, y);
    }
    for (key, value) in [
        ("detail.denoise", 0.5),
        ("detail.sharpen", 0.5),
        ("detail.dehaze", 0.5),
        ("detail.clarity", 0.5),
        ("detail.texture", 0.5),
    ] {
        let token = service.begin_gesture().unwrap();
        service
            .draft_apply(
                token,
                &[EditPatch::Global {
                    key: key.into(),
                    value: ParamValue::F32(value),
                }],
            )
            .unwrap();
        service.draft_commit(token).unwrap();
    }

    let task = ask(&service, 2);
    let _ = service
        .execute_preview(&task)
        .expect("最大配置的帧应可执行");
    let after = service.budget_snapshot();
    let peak = after.peak_work.saturating_sub(baseline.work);
    assert!(peak > 0, "最大配置必须申请过 Work 租约");
    assert!(
        peak <= 8 * 1024 * 1024,
        "最大配置的临时工作集 {peak} B 超出 8 MiB"
    );
    assert_eq!(after.work, baseline.work, "执行结束必须归还租约");
    // 租约额度必须等于 core 侧的上界估算：不多记，也不少记。
    let ops = lumicraft_core::NeighborhoodOps {
        dehaze: 0.5,
        clarity: 0.5,
        texture: 0.5,
        denoise: 0.5,
        sharpen: 0.5,
    };
    let target = RenderTarget::Fit {
        width: 8,
        height: 6,
    };
    let temp = lumicraft_core::target_temp_bytes(&target, (64, 48)).unwrap();
    let expected = lumicraft_core::source_stage_scratch_bytes(ops, 32, temp).unwrap();
    assert_eq!(
        peak, expected,
        "租约额度必须与上界估算一致：实测 {peak}，估算 {expected}"
    );
    println!("worst-case source working set: {peak} B");
    std::fs::remove_dir_all(&dir).ok();
}
