//! FIX10 · 任务 4：保存队列与备份/维护的受控时序、失败证据和权威确认头。
//! 夹具经正式服务入口（保存线程闸门、写失败注入、完整备份发布）驱动。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "集成测试按受控时序顺序展开断言"
)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use lumicraft_service::{EditorService, ParamValue, SaveState};
use rusqlite::Connection;

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for, wait_until};

fn snapshot_head(path: &std::path::Path) -> (String, i64, String) {
    let snapshot = path.join("snapshot.sqlite3");
    let conn = Connection::open(snapshot).unwrap();
    conn.query_row(
        "SELECT variant_id, revision, revision_token
           FROM photo_edit
          ORDER BY (revision_token != '') DESC, revision DESC, updated_at DESC
          LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .unwrap()
}

#[test]
fn backup_waits_for_in_flight_latest_revision_and_rejects_writes_while_sealed() {
    let root = Fix10Root::new("save-backup-slice");
    let service = Arc::new(root.service());
    let photo = root.write_png("photo.png", 21, 32, 24);
    root.open_group(&service, &[photo]);
    service
        .set_param("exposure.ev", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);

    // r2 入队后在保存线程写库前暂停，备份必须等它落定并拿到 r2 切片。
    service.save_gate().hold_next(1);
    service
        .set_param("exposure.ev", ParamValue::F32(1.1))
        .unwrap();
    service.commit().unwrap();
    assert!(service.save_gate().wait_paused(Duration::from_secs(5)));
    assert_eq!(service.save_state(), SaveState::Saving { revision: 2 });

    let dest = root.root().join("full-backup");
    let backup = {
        let service = Arc::clone(&service);
        let dest = dest.clone();
        std::thread::spawn(move || service.bundle_publish(&dest, false, &BTreeMap::new()))
    };
    assert!(
        wait_until(Duration::from_secs(5), || service.maintenance_sealed()),
        "备份排空必须先封写入门"
    );
    // 封门后新的确认写被拒，且不推进确认头。
    let refused = service
        .confirm_layer_tree(None, &context_for(&service, Some(2), Some(900)))
        .unwrap_err();
    assert_eq!(refused.stable_code(), "service.backup.unsettled");
    assert_eq!(service.revision(), Some(2));

    service.save_gate().release(1);
    let published = backup.join().unwrap().unwrap();
    assert_eq!(published.path, dest);
    root.flush_saved(&service, 2);
    assert!(!service.maintenance_sealed(), "备份结束后应解封");
    let identity = service.variant_info().expect("保存后应有版本身份");
    let (variant_id, revision, token) = snapshot_head(&dest);
    assert_eq!(revision, 2, "备份快照必须覆盖最新确认修订");
    assert_eq!(variant_id, identity.variant_id, "备份切片方案身份应一致");
    assert_eq!(
        token, identity.revision_token,
        "备份切片令牌应为 r2 权威令牌"
    );
    service.close_archive().unwrap();
}

#[test]
fn failed_save_keeps_evidence_and_blocks_backup_until_exact_retry_succeeds() {
    let root = Fix10Root::new("save-failure-backup");
    let service = root.service();
    let photo = root.write_png("photo.png", 22, 32, 24);
    root.open_group(&service, &[photo]);
    service
        .set_param("exposure.ev", ParamValue::F32(0.2))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);

    let archive = service.archive().unwrap();
    archive.inject_write_failure(true).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.9))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(10)),
        SaveState::Failed { revision: 2, .. }
    ));
    let retry = service.save_retry_projection().expect("失败凭据");
    // 旧基线确认被拒且不得清掉失败证据。
    let stale = service
        .confirm_layer_tree(None, &context_for(&service, Some(1), Some(901)))
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.revision");
    let still = service
        .save_retry_projection()
        .expect("旧请求不得清除失败凭据");
    assert_eq!(still.token, retry.token);
    assert_eq!(still.revision, 2);

    // 未解决失败统一阻断备份，不生成切片。
    let blocked = service.bundle_create_preflight(&root.root().join("blocked"), false);
    assert_eq!(
        blocked.unwrap_err().stable_code(),
        "service.backup.unsettled"
    );
    assert!(!service.maintenance_sealed(), "拒绝后必须解封");

    archive.inject_write_failure(false).unwrap();
    service
        .retry_save_exact(retry.token, retry.activation_id)
        .unwrap();
    root.flush_saved(&service, 2);
    assert!(service.save_retry_projection().is_none());
    let summary = service
        .bundle_inventory()
        .expect("重试成功后应可取得一致快照");
    assert!(summary.dependency_count >= 1);
    drop(archive);
    service.close_archive().unwrap();
}

#[test]
fn close_and_reopen_drains_pending_write_and_restores_latest_confirmed_head() {
    let root = Fix10Root::new("save-reopen");
    let ws = root.workspace();
    let photo = root.write_png("photo.png", 23, 32, 24);
    {
        let service = root.service();
        root.open_group(&service, std::slice::from_ref(&photo));
        service.save_gate().hold_next(1);
        service
            .set_param("exposure.ev", ParamValue::F32(0.7))
            .unwrap();
        service.commit().unwrap();
        assert!(service.save_gate().wait_paused(Duration::from_secs(5)));
        // 写入线程停在写库前时关闭：join 必须先放行并排空，不能丢失已确认头。
        service.close_archive().unwrap();
    }
    let reopened = EditorService::new();
    reopened.attach_archive(&ws).unwrap();
    reopened.open(&photo).unwrap();
    assert_eq!(reopened.revision(), Some(1));
    assert_eq!(
        reopened
            .document()
            .unwrap()
            .global
            .f32(&lumicraft_service::ParamKey::new(
                lumicraft_core::Domain::Exposure,
                "ev"
            )),
        0.7
    );
    reopened.close_archive().unwrap();
}
