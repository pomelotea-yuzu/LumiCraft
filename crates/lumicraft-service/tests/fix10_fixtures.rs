//! FIX10 · 任务 1：验证隔离数据根、保存闸门、写失败、排版与文件发布故障夹具本身可靠。
//! 全部经正式服务入口（存档、保存线程、导出、排版冻结/运行）驱动。

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use lumicraft_io::Faults;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue, RowState, SaveState,
};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, batch_request, seed_layout, wait_until};

#[test]
fn save_gate_fixes_in_flight_and_pending_order_before_release() {
    let root = Fix10Root::new("save-gate");
    let service = root.service();
    let photo = root.write_png("gate.png", 4, 32, 24);
    root.open_group(&service, &[photo]);

    service.save_gate().hold_next(1);
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    assert!(
        service.save_gate().wait_paused(Duration::from_secs(5)),
        "保存线程必须停在写库前"
    );
    assert_eq!(service.save_state(), SaveState::Saving { revision: 1 });

    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let view = service.save_view();
    assert_eq!(view.state, SaveState::Unsaved { revision: 2 });
    assert!(!view.in_flight, "在途列表按当前确认修订投影");
    assert!(view.pending, "r2 必须等待");

    service.save_gate().release(1);
    root.flush_saved(&service, 2);
    service.close_archive().unwrap();
}

#[test]
fn archive_write_failure_fixture_drives_failed_then_exact_retry() {
    let root = Fix10Root::new("archive-failure");
    let service = root.service();
    let photo = root.write_png("failure.png", 5, 32, 24);
    root.open_group(&service, &[photo]);
    service
        .set_param("exposure.ev", ParamValue::F32(0.25))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let archive = service.archive().unwrap();
    archive.inject_write_failure(true).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.75))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(10)),
        SaveState::Failed { revision: 2, .. }
    ));
    let retry = service.save_retry_projection().expect("失败凭据");
    archive.inject_write_failure(false).unwrap();
    service
        .retry_save_exact(retry.token, retry.activation_id)
        .unwrap();
    root.flush_saved(&service, 2);
    drop(archive);
    service.close_archive().unwrap();
}

#[test]
fn layout_fixture_freezes_and_publishes_through_formal_entries() {
    let root = Fix10Root::new("layout");
    let service = root.service();
    let seeded = seed_layout(&root, &service, "夹具");
    let ticket = service
        .layout_export_freeze(&seeded.asset_id, &seeded.out_dir, 160, "png", "夹具")
        .unwrap();
    assert_eq!(ticket.rows.len(), 1);
    let done = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(done.rows[0].state, RowState::Published);
    assert!(
        seeded.out_dir.join(&done.rows[0].file_name).is_file(),
        "排版成片应实际发布"
    );
    service.close_archive().unwrap();
}

#[test]
fn publish_fault_fixture_fails_without_partial_output_and_twins_share_bytes() {
    let root = Fix10Root::new("publish-fault");
    let (a, b) = root.write_twins("twin-a.png", "twin-b.png");
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    let service =
        root.service_with_faults(FaultInjector::none().with_file_fault(Faults::DuringWrite));
    root.open_group(&service, &[a]);
    let snapshot = service.commit().unwrap();
    let target = root.out().join("fault.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("导出槽不应忙"),
    };
    assert!(service.run_export(task.id).is_err());
    assert!(!target.exists(), "故障不得留下成片名");
    let leftovers: Vec<_> = std::fs::read_dir(root.out())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lumicraft-")
        })
        .collect();
    assert!(leftovers.is_empty(), "故障不得留下临时文件");
    assert!(!service.export_busy());
    service.close_archive().unwrap();
}

#[test]
fn batch_export_fixture_accepts_and_publishes_by_formal_manifest() {
    let root = Fix10Root::new("batch");
    let service = root.service();
    let photo = root.write_png("batch.png", 8, 32, 24);
    root.open_group(&service, &[photo]);
    let request = batch_request(
        &service,
        root.out(),
        lumicraft_service::batch_export::ExportScope::All,
    );
    let batch = match service.export_begin(&request).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(batch) => batch,
        lumicraft_service::batch_export::BatchStart::Busy => panic!("导出槽不应忙"),
    };
    let result = service.export_drive(batch.id).unwrap();
    assert!(result.done);
    assert!(result.items.iter().all(|item| matches!(
        item.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
    assert!(wait_until(Duration::from_secs(1), || {
        std::fs::read_dir(root.out())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "png"))
    }));
    service.close_archive().unwrap();
}

#[test]
fn service_constructor_is_clean_between_isolated_roots() {
    let first = Fix10Root::new("isolated-a");
    let second = Fix10Root::new("isolated-b");
    assert_ne!(first.workspace(), second.workspace());
    let a = first.service();
    let photo = first.write_png("only-a.png", 2, 20, 16);
    first.open_group(&a, &[photo]);
    a.set_param("exposure.ev", ParamValue::F32(0.3)).unwrap();
    a.commit().unwrap();
    first.flush_saved(&a, 1);
    a.close_archive().unwrap();

    let b = second.service();
    assert_eq!(b.revision(), None, "第二个数据根不得看到第一个根的状态");
    b.close_archive().unwrap();
    let _ = EditorService::new();
}
