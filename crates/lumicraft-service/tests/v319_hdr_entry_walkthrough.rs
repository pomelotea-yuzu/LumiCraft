//! V3-19 · 正常入口的真机走通：打开 HDR HEIC → 绑定冻结解释 → 高光补丁 → 出 HEIF10 → 回读 PQ。
//!
//! ```text
//! cargo test -p lumicraft-service --test v319_hdr_entry_walkthrough -- --ignored
//! ```
//! 需要本机 HDR 样片 `datasets/heic-samples/IMG_1054.HEIC`（不入库）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lumicraft_core::{HdrBranch, HdrPatchParts, SdrBase};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat, ServiceError,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn sample() -> PathBuf {
    repo_root().join("datasets/heic-samples/IMG_1054.HEIC")
}

fn service() -> EditorService {
    EditorService::with_config(BudgetConfig::default(), FaultInjector::none())
}

#[test]
#[ignore = "需要本机 HDR HEIC 样片（不入库）"]
fn open_hdr_binds_frozen_interpretation_and_patch_changes_highlight() {
    let s = service();
    s.open(&sample()).expect("打开 HDR HEIC");
    let snap = s.committed().expect("确认快照");
    let seg = snap.hdr.as_ref().expect("HDR 段应由首次打开绑定");
    assert_eq!(seg.input.branch, HdrBranch::AppleGainMap);
    assert_eq!(seg.input.sdr_base, SdrBase::Verified);
    assert_eq!(seg.highlight_ev, 0.0);
    let frozen_input = seg.input.clone();
    let base_ev = seg.highlight_ev;

    // 走正常手势：begin → draft_apply(Hdr) → commit，高光 EV 落地且解释不变。
    let token = s.begin_gesture().expect("begin");
    s.draft_apply(
        token,
        &[EditPatch::Hdr(HdrPatchParts {
            highlight_ev: Some(100),
            enabled: None,
        })],
    )
    .expect("draft HDR");
    let committed = s.commit().expect("commit HDR");
    let seg = committed.hdr.as_ref().expect("HDR 段仍在");
    assert!((seg.highlight_ev - 1.0).abs() < 1e-6, "EV 应落地为 1.0");
    assert_eq!(seg.input, frozen_input, "冻结解释不得被高光补丁改动");
    assert!(seg.highlight_ev > base_ev);
}

#[test]
#[ignore = "需要本机 HDR HEIC 样片与 macOS HEIF10 编码器"]
fn hdr_version_exports_pq_heic_and_reads_back() {
    if !lumicraft_io::can_encode_heif10() {
        return;
    }
    let s = service();
    s.open(&sample()).expect("打开 HDR HEIC");
    let token = s.begin_gesture().expect("begin");
    s.draft_apply(
        token,
        &[EditPatch::Hdr(HdrPatchParts {
            highlight_ev: Some(50),
            enabled: None,
        })],
    )
    .expect("draft HDR");
    s.commit().expect("commit HDR");

    let snapshot = s.committed().expect("confirmed");
    assert!(
        snapshot
            .hdr
            .as_ref()
            .is_some_and(lumicraft_core::HdrSegment::is_effective)
    );

    let out_dir =
        std::env::temp_dir().join(format!("lumicraft-v319-walkthrough-{}", std::process::id()));
    std::fs::create_dir_all(&out_dir).expect("tmp dir");
    let target = out_dir.join("hdr.heic");
    let _ = std::fs::remove_file(&target);

    let ExportStart::Accepted(task) = s
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Heif10,
            target: target.clone(),
            encode: None,
        })
        .expect("submit HDR export")
    else {
        panic!("HDR 导出应被接纳");
    };
    s.run_export(task.id).expect("跑 HDR 导出");
    assert!(target.exists(), "成片应落盘");

    // 独立解码：主项声明 PQ，尺寸一致。
    let bytes = std::fs::read(&target).expect("读回成片");
    let limits = lumicraft_io::Limits::default();
    let info = lumicraft_io::AppleHeicReader
        .probe(&bytes, &limits)
        .expect("解码成片");
    assert!(
        info.color_space_name
            .as_deref()
            .is_some_and(|n| n.contains("PQ")),
        "成片应声明 PQ: {:?}",
        info.color_space_name
    );
    assert!(info.native_size.0 > 0 && info.native_size.1 > 0);

    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn sdr_source_rejects_hdr_export() {
    let s = service();
    // 用一张可生成的 SDR 图：无 HDR 段时导出 HDR 目标应被预检拒绝。
    let dir = std::env::temp_dir().join(format!("lumicraft-v319-sdr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp");
    let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([128, 128, 128, 255]));
    let shot = dir.join("sdr.png");
    img.save(&shot).expect("save");
    s.open(&shot).expect("open sdr");
    let snapshot = s.committed().expect("committed");
    assert!(snapshot.hdr.is_none());
    let err = s
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Heif10,
            target: dir.join("out.heic"),
            encode: None,
        })
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Fault(code) if code.contains("hdr")),
        "应给出 HDR 诊断: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn open_hdr_with(injector: FaultInjector) -> EditorService {
    let s = EditorService::with_config(BudgetConfig::default(), injector);
    s.open(&sample()).expect("打开 HDR HEIC");
    let token = s.begin_gesture().expect("begin");
    s.draft_apply(
        token,
        &[EditPatch::Hdr(HdrPatchParts {
            highlight_ev: Some(50),
            enabled: None,
        })],
    )
    .expect("draft HDR");
    s.commit().expect("commit HDR");
    s
}

fn hdr_export_spec(s: &EditorService, dir: &std::path::Path) -> ExportSpec {
    ExportSpec {
        snapshot: s.committed().expect("confirmed"),
        format: OutputFormat::Heif10,
        target: dir.join("hdr.heic"),
        encode: None,
    }
}

#[test]
#[ignore = "需要本机 HDR HEIC 样片与 macOS HEIF10 编码器"]
fn hdr_export_low_budget_rejects_without_artifact() {
    if !lumicraft_io::can_encode_heif10() {
        return;
    }
    let budget = lumicraft_service::budget::BudgetConfig {
        max_encode_bytes: 1024,
        ..Default::default()
    };
    let s = open_hdr_with(FaultInjector::none().with_budget_override(budget));
    let dir = std::env::temp_dir().join(format!("lumicraft-v319-budget-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp");
    let spec = hdr_export_spec(&s, &dir);
    let ExportStart::Accepted(task) = s.submit_export(spec).expect("submit") else {
        panic!("接纳失败")
    };
    let err = s.run_export(task.id).unwrap_err();
    assert!(
        matches!(
            err,
            ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_)
        ),
        "低编码预算应拒绝 HDR 成片: {err}"
    );
    assert!(!dir.join("hdr.heic").exists(), "被拒不应留下成片");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "需要本机 HDR HEIC 样片与 macOS HEIF10 编码器"]
fn hdr_export_write_fault_leaves_no_artifact_and_retry_succeeds() {
    if !lumicraft_io::can_encode_heif10() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumicraft-v319-fault-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp");

    // 写盘故障：成片不得发布。
    let s = open_hdr_with(FaultInjector::none().with_file_fault(lumicraft_io::Faults::BeforeWrite));
    let ExportStart::Accepted(task) = s.submit_export(hdr_export_spec(&s, &dir)).expect("submit")
    else {
        panic!("接纳失败")
    };
    assert!(s.run_export(task.id).is_err(), "写盘故障应失败");
    assert!(!dir.join("hdr.heic").exists(), "故障不应留下成片");

    // 同规格重试（无故障注入）应成功——冻结规格未变。
    let retry = EditorService::with_config(BudgetConfig::default(), FaultInjector::none());
    retry.open(&sample()).expect("reopen");
    let token = retry.begin_gesture().expect("begin");
    retry
        .draft_apply(
            token,
            &[EditPatch::Hdr(HdrPatchParts {
                highlight_ev: Some(50),
                enabled: None,
            })],
        )
        .expect("draft");
    retry.commit().expect("commit");
    let ExportStart::Accepted(task) = retry
        .submit_export(hdr_export_spec(&retry, &dir))
        .expect("retry submit")
    else {
        panic!("重试接纳失败")
    };
    retry.run_export(task.id).expect("重试应成功");
    assert!(dir.join("hdr.heic").exists(), "重试应落盘成片");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "需要本机 HDR HEIC 样片与 macOS HEIF10 编码器"]
fn hdr_export_cancel_releases_leases_and_retry_succeeds() {
    if !lumicraft_io::can_encode_heif10() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumicraft-v319-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp");
    let s = Arc::new(open_hdr_with(FaultInjector::none().with_delay(
        lumicraft_service::faults::FaultPoint::BeforePublish,
        Duration::from_millis(300),
    )));
    let ExportStart::Accepted(task) = s.submit_export(hdr_export_spec(&s, &dir)).expect("submit")
    else {
        panic!("接纳失败")
    };
    let worker = {
        let svc = Arc::clone(&s);
        std::thread::spawn(move || svc.run_export(task.id))
    };
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        s.cancel_export(task.id),
        lumicraft_service::CancelOutcome::Pending
    );
    assert!(
        matches!(worker.join().unwrap(), Err(ServiceError::Cancelled(_))),
        "取消应报 Cancelled"
    );
    assert!(!dir.join("hdr.heic").exists(), "取消不应留下成片");
    let leased = s.budget_snapshot();
    assert_eq!(leased.encode, 0, "编码租约必须归还");
    assert_eq!(leased.export_slot, 0, "导出槽位必须归还");
    assert!(!s.export_busy(), "取消后忙状态释放");
    let _ = std::fs::remove_dir_all(&dir);
}
