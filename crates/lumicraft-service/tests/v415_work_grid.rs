//! V4-15/13 · 景深/拖影交互工作格与 Work 预租：
//! 视口工作格减少模糊算子前的像素量，按启用项先租后算，预算不足缩格/明确失败，
//! 取消与失败释放租约，下一请求可接续且读取最新末值。
#![allow(
    clippy::unwrap_used,
    clippy::field_reassign_with_default,
    clippy::cast_possible_truncation
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::photo_blur::{MotionBlurItem, PhotoBlurSegment};
use lumicraft_service::budget::{BudgetConfig, BudgetKind};
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditorService, Observation, PreviewDecision, PreviewFrame, PreviewTask, RenderTarget,
    ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v415-grid-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn write_png(path: &PathBuf, width: u32, height: u32) {
    let img = RgbaImage::from_fn(width, height, |x, y| {
        let block = if (x / 17 + y / 13) % 2 == 0 { 60 } else { 0 };
        let v = x
            .wrapping_mul(3)
            .wrapping_add(y.wrapping_mul(5))
            .wrapping_add(block);
        image::Rgba([(v % 251) as u8, ((v * 2) % 251) as u8, 90, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn setup(tag: &str, width: u32, height: u32, config: BudgetConfig) -> (EditorService, PathBuf) {
    let d = dir(tag);
    let src = d.join("source.png");
    write_png(&src, width, height);
    let service = EditorService::with_config(config, FaultInjector::none());
    service.attach_archive(&d.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    (service, d)
}

fn viewport(width: u32, height: u32) -> ViewportSignature {
    ViewportSignature {
        width,
        height,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn ask(service: &EditorService, seq: u64, width: u32, height: u32) -> PreviewTask {
    let published = service
        .publish_viewport(seq, viewport(width, height))
        .unwrap();
    match service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Fit { width, height },
            Observation::After,
        )
        .unwrap()
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

fn motion_segment(length: u16) -> PhotoBlurSegment {
    let mut motion = MotionBlurItem::initial();
    motion.enabled = true;
    motion.mode = lumicraft_core::MotionMode::Directional;
    motion.angle_degrees = 0.0;
    motion.length = length;
    PhotoBlurSegment {
        version: lumicraft_core::PHOTO_BLUR_V2_SEGMENT_VERSION,
        depth: None,
        motion: Some(motion),
    }
}

fn changed_pixels(a: &PreviewFrame, b: &PreviewFrame, thr: u8) -> usize {
    a.pixels
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.pixels.rgba.as_chunks::<4>().0.iter())
        .filter(|(p, q)| {
            p[0].abs_diff(q[0]) > thr || p[1].abs_diff(q[1]) > thr || p[2].abs_diff(q[2]) > thr
        })
        .count()
}

#[test]
fn work_grid_preview_leases_work_and_releases_after_delivery() {
    let (service, d) = setup("lease", 400, 300, BudgetConfig::default());
    // 先直接以 200×150 适窗预热：工作图驻留 + 该视口工作格（1_680_000 B）进入峰值。
    service.set_photo_blur(Some(motion_segment(300))).unwrap();
    let warm_task = ask(&service, 1, 200, 150);
    let warm = service.execute_preview(&warm_task).unwrap();
    drop(warm_task);
    let base = service.budget_snapshot();
    let base_work = base.work;

    // 同引擎版本下改拖影长度：命中同一工作图，必须只新增本次工作格租约。
    service.set_photo_blur(Some(motion_segment(850))).unwrap();
    let task = ask(&service, 2, 200, 150);
    let frame = service.execute_preview(&task).unwrap();
    assert_eq!((frame.pixels.width, frame.pixels.height), (200, 150));
    assert!(
        changed_pixels(&warm, &frame, 2) > 0,
        "工作格预览应呈现新的拖影末值"
    );
    assert_eq!(
        service.budget_snapshot().work,
        base_work,
        "交付后工作格租约必须归还"
    );

    // 增大视口工作格（240×180 → 2_419_200 B）：峰值必须再抬高，证明按启用项真实预租。
    let larger_task = ask(&service, 3, 240, 180);
    let larger = service.execute_preview(&larger_task).unwrap();
    assert_eq!((larger.pixels.width, larger.pixels.height), (240, 180));
    let after = service.budget_snapshot();
    assert!(
        after.peak_work > base.peak_work,
        "更大的视口工作格必须抬高 Work 峰值: base={base:?} after={after:?}"
    );
    assert_eq!(after.work, base_work, "交付后租约归还");
    drop(frame);
    drop(larger);
    drop(warm);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn tight_work_budget_shrinks_grid_to_fit_instead_of_failing() {
    // 400×300 工作图驻留 1_920_000 B；上限 3_000_000 B 扣掉驻留仅余约 1.08 MB，
    // 装不下 240×180 视口工作格的 2_419_200 B 估算，必须等比缩格到能装下的尺寸。
    let config = BudgetConfig {
        max_work_bytes: 3_000_000,
        ..BudgetConfig::default()
    };
    let (service, d) = setup("shrink", 400, 300, config);
    service.set_photo_blur(Some(motion_segment(500))).unwrap();
    let warm_task = ask(&service, 1, 40, 30);
    let warm = service.execute_preview(&warm_task).unwrap();
    drop(warm_task);
    let base = service.budget_snapshot();
    assert!(base.work <= 3_000_000);

    let task = ask(&service, 2, 240, 180);
    let frame = service.execute_preview(&task).unwrap();
    assert_eq!((frame.pixels.width, frame.pixels.height), (240, 180));
    let after = service.budget_snapshot();
    assert!(after.peak_work > base.work, "缩格仍应真实持有工作格租约");
    assert!(
        after.peak_work <= 3_000_000,
        "缩格后峰值不得超过可用上限: peak={} cap=3000000",
        after.peak_work
    );
    assert_eq!(after.work, base.work, "交付后租约归还");
    assert!(changed_pixels(&warm, &frame, 0) > 0, "输出应为实际成像结果");
    drop(frame);
    drop(warm);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn squeezed_work_budget_fails_cleanly_then_next_request_recovers() {
    let (service, d) = setup("squeeze", 400, 300, BudgetConfig::default());
    service.set_photo_blur(Some(motion_segment(600))).unwrap();
    let warm_task = ask(&service, 1, 40, 30);
    let warm = service.execute_preview(&warm_task).unwrap();
    drop(warm_task);
    let base = service.budget_snapshot();
    let limit = service.budget().config().max_work_bytes;
    let available = limit - base.work;
    // 额外占住几乎全部剩余额度，仅留 1 KiB：最小工作格也装不下。
    let blocker = service
        .budget()
        .try_acquire(BudgetKind::Work, available - 1024)
        .unwrap();

    let task = ask(&service, 2, 240, 180);
    let error = service.execute_preview(&task).unwrap_err();
    assert_eq!(
        error,
        ServiceError::Budget("work"),
        "暂时挤占应为可重试预算错误"
    );
    let during = service.budget_snapshot();
    assert_eq!(
        during.work,
        base.work + blocker.bytes(),
        "预算拒绝不得留下工作格占用"
    );

    drop(blocker);
    let retry = ask(&service, 3, 240, 180);
    let frame = service.execute_preview(&retry).unwrap();
    assert_eq!((frame.pixels.width, frame.pixels.height), (240, 180));
    assert!(
        changed_pixels(&warm, &frame, 0) > 0,
        "释放额度后下一请求应接续并出当前末值"
    );
    let after = service.budget_snapshot();
    assert_eq!(after.work, base.work, "接续完成后不得遗留租约");
    drop(frame);
    drop(warm);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn cancelled_work_grid_releases_lease_and_next_request_uses_latest_value() {
    let (service, d) = setup("cancel", 400, 300, BudgetConfig::default());
    service.set_photo_blur(Some(motion_segment(300))).unwrap();
    let warm_task = ask(&service, 1, 40, 30);
    let warm = service.execute_preview(&warm_task).unwrap();
    drop(warm_task);
    let base = service.budget_snapshot();

    let stale = ask(&service, 2, 100, 75);
    let next = ask(&service, 3, 100, 75);
    assert_eq!(
        service.execute_preview(&stale).unwrap_err(),
        ServiceError::Cancelled("exec"),
        "已被后续请求取代的旧任务应取消"
    );
    assert_eq!(
        service.budget_snapshot().work,
        base.work,
        "取消后必须释放工作格租约"
    );
    let first = service.execute_preview(&next).unwrap();
    assert_eq!((first.pixels.width, first.pixels.height), (100, 75));

    // 再次修改拖影长度：下一张画面必须取新末值，不能停在取消前状态。
    service.set_photo_blur(Some(motion_segment(850))).unwrap();
    let latest_task = ask(&service, 4, 100, 75);
    let latest = service.execute_preview(&latest_task).unwrap();
    assert!(changed_pixels(&first, &latest, 2) > 0, "换末值后预览应更新");
    assert_eq!(service.budget_snapshot().work, base.work);
    drop(latest);
    drop(first);
    drop(warm);
    std::fs::remove_dir_all(&d).ok();
}
