//! UI04 · 就地重试的严格接纳边界（D2 / UI04-02～04）。
//! 用真实服务、真实 SQLite 与写故障触发器验证：只认当前归属的一次性凭据，
//! 同目标不重复派单，陈旧／跨激活／离页冻结一律不接纳。

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_service::{EditorService, ParamValue, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-ui04-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn zlib(raw: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).unwrap();
    encoder.finish().unwrap()
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut hash = 0xFFFF_FFFFu32;
    for byte in tag.iter().chain(body.iter()) {
        hash ^= u32::from(*byte);
        for _ in 0..8 {
            hash = (hash >> 1) ^ (0xEDB8_8320 & (hash & 1).wrapping_neg());
        }
    }
    !hash
}

fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let row = [vec![0u8], rgba.repeat(width as usize)].concat();
    let raw = row.repeat(height as usize);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &zlib(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let len = u32::try_from(body.len()).unwrap();
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn source(dir: &Path, name: &str, rgba: [u8; 4]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, png(8, 6, rgba)).unwrap();
    path
}

fn data(dir: &Path) -> PathBuf {
    let path = dir.join("app-data");
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn service_with(dir: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&data(dir)).unwrap();
    service
}

fn set_ev(service: &EditorService, ev: f32) {
    service
        .set_param("exposure.ev", ParamValue::F32(ev))
        .unwrap();
    service.commit().unwrap();
}

/// 建一次 r1 已落盘、r2 写失败的会话，返回可用于就地重试的凭据。
fn failed_session(dir: &Path, name: &str) -> (EditorService, u64, u64) {
    let shot = source(dir, name, [33, 44, 55, 255]);
    let service = service_with(dir);
    service.open(&shot).unwrap();
    set_ev(&service, 1.0);
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 }
    );
    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    set_ev(&service, 2.0);
    let state = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(state, SaveState::Failed { revision: 2, .. }),
        "预期 r2 写失败，实际 {state:?}"
    );
    let projection = service.save_retry_projection().expect("失败投影");
    assert!(projection.available);
    assert_eq!(projection.revision, 2);
    (service, projection.token, projection.activation_id)
}

#[test]
fn local_retry_requeues_only_the_visible_failure_snapshot() {
    let dir = workdir("exact");
    let (service, token, activation) = failed_session(&dir, "a.png");
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    let before = service.document();
    let revision = service.revision();
    let history = (service.undo_depth(), service.redo_depth());
    // 切工具和返回调整共用的服务上下文失效，不确认、不动历史，也不使该保存目标失效。
    service.invalidate_edit_context().unwrap();
    assert_eq!(service.document(), before);
    assert_eq!(service.revision(), revision);
    assert_eq!((service.undo_depth(), service.redo_depth()), history);
    assert_eq!(service.retry_save_exact(token, activation), Ok(2));
    // 凭据已消费：重复请求不得再排一条写入。
    assert!(matches!(
        service.retry_save_exact(token, activation),
        Err(ServiceError::Stale(_))
    ));
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 },
        "就地重试必须落原 r2"
    );
    assert_eq!(service.document(), before, "原失败快照不得被改动");
    assert_eq!(service.revision(), revision, "保存不创建确认修订");
    assert_eq!(
        (service.undo_depth(), service.redo_depth()),
        history,
        "重试保存不新增撤销项"
    );
    assert!(service.save_retry_projection().is_none());
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stale_token_cannot_reorder_a_newer_confirmation() {
    let dir = workdir("stale-target");
    let (service, token, activation) = failed_session(&dir, "a.png");
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    set_ev(&service, 3.0);
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 3 }
    );
    assert!(matches!(
        service.retry_save_exact(token, activation),
        Err(ServiceError::Stale(_))
    ));
    assert!(service.save_retry_projection().is_none());
    assert_eq!(service.save_state(), SaveState::Saved { revision: 3 });
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn token_from_a_previous_activation_is_rejected() {
    let dir = workdir("cross-activation");
    let (service, token, _) = failed_session(&dir, "a.png");
    let other = source(&dir, "b.png", [21, 32, 43, 255]);
    service.open(&other).unwrap();
    let activation = service.activation_id();
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    assert!(matches!(
        service.retry_save_exact(token, activation),
        Err(ServiceError::Stale(_))
    ));
    assert!(service.save_retry_projection().is_none());
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn leave_freeze_withholds_the_local_credential() {
    let dir = workdir("frozen");
    let (service, token, activation) = failed_session(&dir, "a.png");
    assert_eq!(
        service.request_leave(),
        lumicraft_service::LeaveStatus::Blocked {
            revision: 2,
            code: "service.archive.write_failed"
        }
    );
    assert!(service.save_retry_projection().is_none());
    assert!(matches!(
        service.retry_save_exact(token, activation),
        Err(ServiceError::Stale(_))
    ));
    service.cancel_leave().unwrap();
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    assert_eq!(service.retry_save_exact(token, activation), Ok(2));
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    );
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn default_variant_alias_is_established_only_after_a_committed_default_save() {
    let dir = workdir("default-alias");
    let shot = source(&dir, "a.png", [61, 72, 83, 255]);
    let service = service_with(&dir);
    service.open(&shot).unwrap();
    // 首存是普通保存回执：它落盘后，存档里才有可解析的默认方案。
    set_ev(&service, 1.0);
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 1 }
    );
    // 在会话尚未回填正式 ID 时先冻结失败任务，确保载荷确实走默认空键。
    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    set_ev(&service, 2.0);
    let failed = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(failed, SaveState::Failed { revision: 2, .. }));
    let before = service.save_retry_projection().expect("空键失败凭据");
    let identity = service.variant_info().expect("首次保存后解析出默认方案");
    assert_ne!(identity.variant_id, "");
    let retry = service.save_retry_projection().expect("回填后仍可就地重试");
    assert_eq!(before, retry, "ID 回填不得替换原失败目标或凭据");
    assert!(retry.available);
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    assert_eq!(
        service.retry_save_exact(retry.token, retry.activation_id),
        Ok(2)
    );
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    );
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_view_keeps_last_success_time_and_archive_path_when_a_later_save_fails() {
    let dir = workdir("save-view");
    let (service, token, activation) = failed_session(&dir, "a.png");
    let view = service.save_view();
    assert_eq!(
        view.state,
        SaveState::Failed {
            revision: 2,
            code: "service.archive.write_failed"
        }
    );
    assert_eq!(view.archive_path.as_deref(), data(&dir).to_str());
    assert!(
        view.last_saved_at.is_some(),
        "编辑保存失败时仍可查到最后成功时间"
    );
    assert!(
        view.failure_reason
            .as_deref()
            .is_some_and(|m| m.contains("重试"))
    );
    assert!(
        view.retry
            .as_ref()
            .is_some_and(|r| r.token == token && r.activation_id == activation)
    );
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    assert_eq!(service.retry_save_exact(token, activation), Ok(2));
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    );
    let after = service.save_view();
    assert!(
        after
            .last_saved_at
            .is_some_and(|t| t >= view.last_saved_at.unwrap())
    );
    assert!(after.failure_reason.is_none());
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_view_reports_last_saved_time_after_reopen() {
    let dir = workdir("save-view-reopen");
    let shot = source(&dir, "a.png", [71, 82, 93, 255]);
    {
        let service = service_with(&dir);
        service.open(&shot).unwrap();
        set_ev(&service, 1.0);
        assert_eq!(
            service.flush_saves(Duration::from_secs(5)),
            SaveState::Saved { revision: 1 }
        );
        service.close_archive().unwrap();
    }
    let reopened = service_with(&dir);
    reopened.open(&shot).unwrap();
    let view = reopened.save_view();
    assert_eq!(view.state, SaveState::Saved { revision: 1 });
    assert!(
        view.last_saved_at.is_some(),
        "重开后最后成功时间来自已提交版本头"
    );
    assert_eq!(view.archive_path.as_deref(), data(&dir).to_str());
    drop(reopened);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn maintenance_gate_waits_for_failed_revision_to_be_retried() {
    let dir = workdir("gate-retry");
    let (service, token, activation) = failed_session(&dir, "a.png");
    assert!(
        matches!(service.bundle_inventory(), Err(ServiceError::Backup(_))),
        "真实保存失败未解决前，维护清单必须退回"
    );
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    assert_eq!(service.retry_save_exact(token, activation), Ok(2));
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    );
    assert!(
        service.bundle_inventory().is_ok(),
        "按原修订重试成功后才解除维护阻塞"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn maintenance_gate_unblocks_after_explicit_abandon() {
    let dir = workdir("gate-abandon");
    let (service, _token, _activation) = failed_session(&dir, "a.png");
    assert!(matches!(
        service.bundle_inventory(),
        Err(ServiceError::Backup(_))
    ));
    service.abandon_saves();
    assert!(
        service.bundle_inventory().is_ok(),
        "明确放弃未落盘编辑后解除对应阻塞"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn old_leave_retry_does_not_duplicate_a_local_dispatch() {
    let dir = workdir("dedupe");
    let (service, token, activation) = failed_session(&dir, "a.png");
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    assert_eq!(service.retry_save_exact(token, activation), Ok(2));
    // 旧离页入口看到同目标已有派单：只等待，不再克隆失败任务。
    let old = service.retry_save();
    // Worker 可能已写完；旧入口此时无需再派单。
    assert!(old.is_ok() || matches!(old, Err(ServiceError::Stale(_))));
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    );
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}
