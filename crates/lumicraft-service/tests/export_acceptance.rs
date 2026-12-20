//! C05 T30 · 导出接纳与执行冻结。
//!
//! 判据（tasks.md T30 / 矩阵 B08）：旧对话框按会话拒绝；已接纳 A 不读草稿和新值，
//! 目标／源错误按自身票据报告，原片与旧目标摘要不变。
//!
//! 「堵住执行」的实现方式：接纳后**不调用** `run_export`，让任务以「已接纳、未执行」
//! 的形态经历确认、撤销、切图与同内容重开，再放行——任务票在接纳点冻结了快照、
//! 源结论与目标，服务此后怎么变都不该影响它（`submit_export` / `run_export` 契约）。
//! 壳层对话框面（会话令牌守卫）在 `apps/desktop` 的 `export_session_guard` 单测覆盖。

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{CropRect, ImagingSnapshot, ParamValue};
use lumicraft_service::export::ExportTask;
use lumicraft_service::{
    CancelOutcome, CommitOutcome, EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat,
};
use sha2::{Digest as _, Sha256};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t30-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn digest(path: &Path) -> String {
    let mut h = Sha256::new();
    h.update(fs::read(path).unwrap());
    let mut hex = String::new();
    for byte in h.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// 目录里不得残留 `.lumicraft-` 临时文件（失败／取消都要收干净）。
fn assert_no_temp(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lumicraft-"),
            "不得残留临时文件: {}",
            entry.file_name().to_string_lossy()
        );
    }
}

fn accept(service: &EditorService, snapshot: &ImagingSnapshot, target: &Path) -> ExportTask {
    match service
        .submit_export(ExportSpec {
            snapshot: snapshot.clone(),
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .expect("接纳应成功")
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("导出槽不应忙"),
    }
}

/// 有活跃草稿时接纳 A 的确认快照，堵住执行期间依次：确认草稿 → 撤销 →
/// 切 B → 重开同内容；放行后成片必须仍是接纳时的确认值。
#[test]
fn accepted_a_survives_confirm_undo_switch_and_same_content_reopen() {
    let dir = workdir("freeze");
    let a = dir.join("a.png");
    fs::write(&a, ramp::ramp_png(40, 20, 255)).unwrap();
    let b = dir.join("b.png");
    fs::write(&b, ramp::ramp_png(24, 12, 255)).unwrap();
    let service = EditorService::new();
    service.open(&a).unwrap();
    let snapshot_a = service.committed().expect("打开即有确认基线");
    let source_digest = digest(&a);

    // 活跃草稿期间接纳 A 的确认快照；执行先堵住（不 run）
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[EditPatch::Crop(Some(CropRect {
                x: 2,
                y: 1,
                width: 20,
                height: 10,
            }))],
        )
        .unwrap();
    let out_a = dir.join("out-a.png");
    let task = accept(&service, &snapshot_a, &out_a);
    assert!(service.export_busy(), "已接纳未执行也要占住任务槽");
    assert_eq!(
        service.submit_export(ExportSpec {
            snapshot: snapshot_a.clone(),
            format: OutputFormat::Png,
            target: dir.join("second.png"),
            encode: None,
        }),
        Ok(ExportStart::Busy),
        "堵住期间第二项明确忙，不排无界队列"
    );

    // 堵住期间：① 确认草稿 ② 撤销 ③ 切 B ④ 重开同内容
    assert!(matches!(
        service.draft_commit(gesture).unwrap(),
        CommitOutcome::Committed { .. }
    ));
    service.undo().unwrap();
    service.open(&b).unwrap();
    service.open(&a).unwrap();

    // 放行：任务票消费的是接纳时冻结的快照、源结论与目标
    service.run_export(task.id).unwrap();
    assert!(out_a.exists(), "A 的成片必须按确认快照发布");
    assert!(!service.export_busy(), "执行后槽位要归还");
    assert_eq!(digest(&a), source_digest, "原片摘要不得被导出改写");

    // 重开同内容后的确认状态 == 接纳时的快照：同快照再导一次，逐字节一致
    let reopen_snapshot = service.committed().expect("重开后有确认基线");
    assert_eq!(
        reopen_snapshot, snapshot_a,
        "重开恢复的确认值必须与接纳时一致"
    );
    let out_ref = dir.join("out-ref.png");
    let task_ref = accept(&service, &reopen_snapshot, &out_ref);
    service.run_export(task_ref.id).unwrap();
    assert_eq!(
        fs::read(&out_a).unwrap(),
        fs::read(&out_ref).unwrap(),
        "已接纳 A 不得读草稿或新值"
    );

    // 反证：+2 EV 的确认导出与 A 不同——成片内容确实跟着确认值走
    service
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    let snapshot_ev = service.commit().unwrap();
    let out_ev = dir.join("out-ev.png");
    let task_ev = accept(&service, &snapshot_ev, &out_ev);
    service.run_export(task_ev.id).unwrap();
    assert_ne!(
        fs::read(&out_a).unwrap(),
        fs::read(&out_ev).unwrap(),
        "+2 EV 的确认导出必须与 A 可区分"
    );
    fs::remove_dir_all(&dir).ok();
}

/// 旧对话框按会话拒绝：带着 A 的快照／原片别名回来，都在接纳点被拒；
/// 会话自身不被这些拒绝改写。
#[test]
fn stale_dialogs_and_source_aliases_are_rejected_at_acceptance() {
    let dir = workdir("stale-dialog");
    let a = dir.join("a.png");
    fs::write(&a, ramp::ramp_png(40, 20, 255)).unwrap();
    let b = dir.join("b.png");
    fs::write(&b, ramp::ramp_png(24, 12, 255)).unwrap();
    let service = EditorService::new();
    service.open(&a).unwrap();
    let snapshot_a = service.committed().unwrap();
    service.open(&b).unwrap();
    let snapshot_b = service.committed().unwrap();
    let doc_revision = service.revision();
    let doc = service.document().unwrap();

    // 旧对话框带着 A 的快照回来 ⇒ 按会话拒绝（壳层令牌守卫之外的服务面复核）
    let err = service
        .submit_export(ExportSpec {
            snapshot: snapshot_a,
            format: OutputFormat::Png,
            target: dir.join("out.png"),
            encode: None,
        })
        .unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.stale.export_snapshot",
        "实际 {err}"
    );
    assert!(!service.export_busy(), "拒绝不占槽");

    // 目标指回当前会话的原片（原片别名面）⇒ 接纳点即拒
    let err = service
        .submit_export(ExportSpec {
            snapshot: snapshot_b.clone(),
            format: OutputFormat::Png,
            target: b.clone(),
            encode: None,
        })
        .unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.fault.target_is_source",
        "实际 {err}"
    );

    // 拒绝不得改写当前照片状态；合法路径不受影响
    assert_eq!(service.revision(), doc_revision);
    assert_eq!(service.document().unwrap(), doc);
    let out = dir.join("out.png");
    let task = accept(&service, &snapshot_b, &out);
    service.run_export(task.id).unwrap();
    assert!(out.exists());
    fs::remove_dir_all(&dir).ok();
}

/// 源替换与同名目标按各自票据报告；失败不覆盖旧目标、不留临时文件。
#[test]
fn source_and_target_errors_report_on_their_own_tickets() {
    let dir = workdir("tickets");
    let source = dir.join("a.png");
    let original = ramp::ramp_png(40, 20, 255);
    fs::write(&source, &original).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    let snapshot = service.committed().unwrap();
    let source_digest = digest(&source);

    // ① 源替换：接纳后改写源字节 ⇒ 错误按任务票报告，目标从未出现
    let out = dir.join("out.png");
    let task = accept(&service, &snapshot, &out);
    fs::write(&source, ramp::ramp_png(24, 12, 255)).unwrap();
    let err = service.run_export(task.id).unwrap_err();
    assert_eq!(
        err.stable_code(),
        "io.identity.source_changed",
        "实际 {err}"
    );
    assert!(!out.exists(), "源变了不得发布成片");
    assert_no_temp(&dir);
    assert!(!service.export_busy(), "失败后忙状态必须释放");

    // ② 同名：源字节恢复后，向已存在的目标发布必须拒，旧目标摘要不变
    fs::write(&source, &original).unwrap();
    fs::write(&out, b"old-target-bytes").unwrap();
    let old_target_digest = digest(&out);
    let task2 = accept(&service, &snapshot, &out);
    let err = service.run_export(task2.id).unwrap_err();
    assert_eq!(err.stable_code(), "io.publish.target_exists", "实际 {err}");
    assert_eq!(digest(&out), old_target_digest, "同名拒绝不得覆盖旧目标");
    assert_no_temp(&dir);

    // ③ 原片别名：硬链接指向原片 ⇒ 接纳点按同一 inode 判据拒绝
    let alias = dir.join("alias.png");
    fs::hard_link(&source, &alias).unwrap();
    let err = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: alias,
            encode: None,
        })
        .unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.fault.target_is_source",
        "实际 {err}"
    );
    assert_eq!(digest(&source), source_digest, "原片摘要不变");
    fs::remove_dir_all(&dir).ok();
}

/// 取消交错：截止点之前取消清临时不落目标；下一个任务照常；发布后迟到取消太晚。
#[test]
fn cancel_interleaving_never_touches_target_or_source() {
    let dir = workdir("cancel");
    let source = dir.join("a.png");
    fs::write(&source, ramp::ramp_png(40, 20, 255)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    let snapshot = service.committed().unwrap();
    let source_digest = digest(&source);
    let out = dir.join("out.png");

    // ① 截止点之前取消：任务清干净，目标从未被写
    let task = accept(&service, &snapshot, &out);
    assert_eq!(
        service.cancel_export(task.id),
        CancelOutcome::Pending,
        "截止点前取消应为 pending"
    );
    let err = service.run_export(task.id).unwrap_err();
    assert_eq!(err.stable_code(), "service.cancelled.export");
    assert!(!out.exists());
    assert_no_temp(&dir);
    assert!(!service.export_busy(), "取消后槽位归还");

    // ② 取消不是粘性的：下一个任务照常接纳并完成
    let task2 = accept(&service, &snapshot, &out);
    service.run_export(task2.id).unwrap();
    assert!(out.exists(), "取消后的下一个导出必须能发布");

    // ③ 发布后迟到的取消：识别为太晚，成片与原片摘要都保持
    assert_eq!(
        service.cancel_export(task2.id),
        CancelOutcome::TooLate,
        "发布后取消不能回滚成片"
    );
    assert_eq!(
        service.cancel_export(999),
        CancelOutcome::Unknown,
        "未知任务票的取消要有终态"
    );
    assert_eq!(digest(&source), source_digest, "原片摘要不变");
    fs::remove_dir_all(&dir).ok();
}
