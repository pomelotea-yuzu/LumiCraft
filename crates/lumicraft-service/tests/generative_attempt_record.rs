//! V4-24/2.4 · 持久化最小尝试记录与任务级取消／查询／重确认：
//! 传输拒绝、未知接单（可查询与不可查询）、停用、晚回执与应用重启后按记录重建，
//! 记录不含提示词等外发内容，且不随备份恢复带到目标库。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeOperation, GenerativeQueryOutcome, GenerativeReply,
    GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-attempt-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn make_photo(root: &std::path::Path, name: &str, tint: u8) -> PathBuf {
    let path = root.join(name);
    let image = RgbaImage::from_fn(240, 160, |x, y| {
        image::Rgba([tint, (x * 2) as u8, (y * 2) as u8, 255])
    });
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(&path, cursor.into_inner()).unwrap();
    path
}

fn solid_png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let image = RgbaImage::from_pixel(
        width,
        height,
        image::Rgba([color[0], color[1], color[2], 255]),
    );
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

/// 可编程传输：提交返回预设结果；查询返回预设分类并计数。
#[derive(Debug, Default)]
struct ScriptedTransport {
    submit_outcome: Mutex<Option<GenerativeSubmitOutcome>>,
    query_outcome: Mutex<Option<GenerativeQueryOutcome>>,
    submits: AtomicU64,
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl ScriptedTransport {
    fn new(outcome: GenerativeSubmitOutcome) -> Arc<Self> {
        // 立即放行：提交直接返回预设结果。
        Arc::new(Self {
            submit_outcome: Mutex::new(Some(outcome)),
            query_outcome: Mutex::new(None),
            submits: AtomicU64::new(0),
            gate: Arc::new((Mutex::new(true), Condvar::new())),
        })
    }

    fn gated() -> Arc<Self> {
        // 挂起直到 release：等待期间响应取消标记。
        Arc::new(Self {
            submit_outcome: Mutex::new(Some(GenerativeSubmitOutcome::Ready(GenerativeReply {
                image_bytes: vec![5, 5, 5],
                request_id: "req-gated".to_string(),
            }))),
            query_outcome: Mutex::new(None),
            submits: AtomicU64::new(0),
            gate: Arc::new((Mutex::new(false), Condvar::new())),
        })
    }

    fn release(&self) {
        let (lock, condvar) = &*self.gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }

    fn set_query(&self, outcome: GenerativeQueryOutcome) {
        *self.query_outcome.lock().unwrap() = Some(outcome);
    }

    fn submit_count(&self) -> u64 {
        self.submits.load(Ordering::SeqCst)
    }
}

impl GenerativeTransport for ScriptedTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.submits.fetch_add(1, Ordering::SeqCst);
        let (lock, condvar) = &*self.gate;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = condvar
                .wait_timeout(released, Duration::from_millis(20))
                .unwrap()
                .0;
        }
        // 闸门释放后仍见取消标记：按远端确认取消收口（否则按预设结果返回）。
        if cancel() {
            return GenerativeSubmitOutcome::Cancelled {
                remote_cancelled: true,
            };
        }
        self.submit_outcome
            .lock()
            .unwrap()
            .take()
            .unwrap_or(GenerativeSubmitOutcome::Rejected {
                code: "unexpected_submit".to_string(),
            })
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        self.query_outcome
            .lock()
            .unwrap()
            .take()
            .unwrap_or(GenerativeQueryOutcome::Pending)
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn setup(
    tag: &str,
    outcome: GenerativeSubmitOutcome,
) -> (EditorService, Arc<ScriptedTransport>, PathBuf, PathBuf) {
    let root = dir(tag);
    let photo = make_photo(&root, "photo.png", 60);
    let transport = ScriptedTransport::new(outcome);
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&photo)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, transport, root, photo)
}

fn prepare_erase(service: &EditorService) -> (u64, u64) {
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: Some(lumicraft_core::RepairShape::Circle {
                center: lumicraft_core::GradientEnd { x: 120.0, y: 80.0 },
                radius: 18.0,
                feather: 0.2,
            }),
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(4),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    (view.draft_id, view.confirmation_token.unwrap())
}

fn wait_completed(service: &EditorService, target: u64) {
    for _ in 0..600 {
        if service.generative_last_completed_attempt().unwrap() >= target {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("background submit did not settle");
}

fn wait_task_phase(service: &EditorService, expected: &str) {
    for _ in 0..600 {
        if let Some(task) = service.generative_task_view().unwrap()
            && task.phase == expected
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("task phase did not reach {expected}");
}

/// 模拟应用重启：全新服务接同一档库，装回传输、凭据并重新启用（状态读自档库配置）。
fn restart(root: &std::path::Path, transport: &Arc<ScriptedTransport>) -> EditorService {
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    service
}

#[test]
fn unknown_outcome_persists_queryable_record_and_query_ready_after_restart() {
    let (service, transport, root, photo) = setup(
        "unknown-query",
        GenerativeSubmitOutcome::Unknown {
            code: "provider_unavailable".to_string(),
            request_id: "req-42".to_string(),
        },
    );
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&service, 1);
    wait_task_phase(&service, "unknown");
    let view = service.generative_task_view().unwrap().unwrap();
    assert_eq!(view.request_id, "req-42");
    assert!(view.can_query, "有已知请求编号且传输支持查询时可查询");
    assert_eq!(view.error_code.as_deref(), Some("provider_unavailable"));
    assert_eq!(transport.submit_count(), 1, "未知接单后不得自动重发");

    // 记录不含提示词等外发内容：中断重建后 prompt 为空，但任务可定位。
    service.close_archive().unwrap();
    drop(service);
    let reopened = restart(&root, &transport);
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert!(task.interrupted, "重开后任务应标注中断来源");
    assert_eq!(task.phase, "unknown");
    assert_eq!(task.request_id, "req-42");
    assert!(task.can_query);
    assert!(task.prompt.is_empty(), "尝试记录不落提示词");

    // 回到同一来源：按档库、方案身份与修订核对（激活代次不跨会话比较）。
    reopened.open_group(std::slice::from_ref(&photo)).unwrap();
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert!(task.source_matches, "同一来源重开后应可按记录核对");

    // 同请求查询取回候选：不重新提交；记录状态随之更新。
    transport.set_query(GenerativeQueryOutcome::Ready(GenerativeReply {
        image_bytes: vec![3, 2, 1],
        request_id: "req-42".to_string(),
    }));
    let queried = reopened.generative_task_query(task.task_id).unwrap();
    assert_eq!(queried.phase, "candidate");
    assert!(queried.candidate_ready);
    assert_eq!(
        reopened
            .generative_task_candidate_image(task.task_id)
            .unwrap(),
        vec![3, 2, 1]
    );
    assert_eq!(transport.submit_count(), 1, "查询不得增加提交次数");

    // 查询得到的候选重开后需重新生成：候选字节不持久化。
    drop(reopened);
    let again = restart(&root, &transport);
    let task = again.generative_task_view().unwrap().unwrap();
    assert_eq!(task.phase, "candidate");
    assert!(!task.candidate_ready, "未采用候选不跨会话保留");
    assert!(
        again.generative_task_candidate_image(task.task_id).is_err(),
        "候选字节重开后不可读"
    );
    again.close_archive().unwrap();
}

#[test]
fn unknown_without_request_id_cannot_query_and_reopen_stays_not_queryable() {
    let (service, transport, root, _photo) = setup(
        "unknown-blank",
        GenerativeSubmitOutcome::Unknown {
            code: "provider_wait".to_string(),
            request_id: String::new(),
        },
    );
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&service, 1);
    wait_task_phase(&service, "unknown");
    let view = service.generative_task_view().unwrap().unwrap();
    assert!(!view.can_query, "无请求编号时不可查询");
    let err = service.generative_task_query(view.task_id).unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.query_unavailable");
    assert_eq!(transport.submit_count(), 1);

    service.close_archive().unwrap();
    drop(service);
    let reopened = restart(&root, &transport);
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert!(task.interrupted);
    assert_eq!(task.phase, "unknown");
    assert!(!task.can_query, "不可查询状态跨重启保持");
    let err = reopened.generative_task_query(task.task_id).unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.query_unavailable");
    reopened.close_archive().unwrap();
}

#[test]
fn rejected_outcome_survives_restart_as_definite_failure_and_allows_reconfirm() {
    let (service, transport, root, photo) = setup(
        "rejected",
        GenerativeSubmitOutcome::Rejected {
            code: "provider_rejected".to_string(),
        },
    );
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&service, 1);
    wait_task_phase(&service, "failed");
    let view = service.generative_task_view().unwrap().unwrap();
    assert_eq!(view.error_code.as_deref(), Some("provider_rejected"));
    assert!(!view.can_cancel);

    // 重启：明确失败有记录依据，不冒充中断未知。
    drop(service);
    let reopened = restart(&root, &transport);
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert!(task.interrupted);
    assert_eq!(task.phase, "failed");
    assert_eq!(task.error_code.as_deref(), Some("provider_rejected"));

    // 失败后重新准备并确认：旧任务槽不阻塞（状态已终结），提交次数随之增加。
    reopened.open_group(std::slice::from_ref(&photo)).unwrap();
    let (draft_id, token) = prepare_erase(&reopened);
    reopened.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&reopened, 1);
    wait_task_phase(&reopened, "failed");
    assert_eq!(transport.submit_count(), 2, "重新确认恰好新增一次提交");
    reopened.close_archive().unwrap();
}

#[test]
fn task_cancel_drops_late_candidate_and_persists_cancelled() {
    let (service, _transport, root, _photo) = setup(
        "cancel-late",
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: vec![9, 9, 9],
            request_id: "req-late".to_string(),
        }),
    );
    // 换成闸门传输：提交挂起直到 release。
    let transport = ScriptedTransport::gated();
    service.set_generative_transport(transport.clone());
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_task_phase(&service, "submitting");

    let task = service.generative_task_view().unwrap().unwrap();
    assert!(task.can_cancel);
    let cancelled = service.generative_task_cancel(task.task_id).unwrap();
    assert_eq!(cancelled.phase, "cancelled");
    assert!(!cancelled.can_cancel, "已取消的任务不再提供取消入口");

    // 释放挂起的提交：迟到的候选按已放弃的尝试释放，不改写取消状态。
    transport.release();
    wait_completed(&service, 1);
    std::thread::sleep(Duration::from_millis(60));
    let task = service.generative_task_view().unwrap().unwrap();
    assert_eq!(task.phase, "cancelled", "迟到候选不得复活已取消任务");
    assert!(
        service
            .generative_task_candidate_image(task.task_id)
            .is_err()
    );
    assert_eq!(transport.submit_count(), 1);

    // 记录落 cancelled；重启后按中断重建（不发起新请求）。
    drop(service);
    let reopened = restart(&root, &transport);
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert!(task.interrupted);
    assert_eq!(task.phase, "cancelled");
    assert_eq!(transport.submit_count(), 1, "重启不重发请求");
    reopened.close_archive().unwrap();
}

#[test]
fn remote_confirmed_cancel_upgrades_note_and_record() {
    let (service, _transport, _root, _photo) = setup(
        "remote-cancel",
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: vec![1, 1, 1],
            request_id: "req-x".to_string(),
        }),
    );
    let transport = ScriptedTransport::gated();
    service.set_generative_transport(transport.clone());
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_task_phase(&service, "submitting");
    // 草稿侧取消；传输随后按取消标记返回远端确认取消。
    let cancelled = service.generative_request_cancel(draft_id).unwrap();
    assert_eq!(cancelled.status.phase, "cancelled");
    assert!(
        !cancelled.status.note.contains("远端确认"),
        "本机取消时不得声称远端已确认"
    );
    transport.release();
    wait_completed(&service, 1);
    let view = service.generative_draft_view(draft_id).unwrap();
    assert!(
        view.status.note.contains("远端确认已取消"),
        "传输确认取消后应升级说明：{}",
        view.status.note
    );
}

#[test]
fn disable_service_stops_in_flight_wait_and_keeps_task_note() {
    let (service, _transport, root, _photo) = setup(
        "disable",
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: vec![7, 7, 7],
            request_id: "req-d".to_string(),
        }),
    );
    let transport = ScriptedTransport::gated();
    service.set_generative_transport(transport.clone());
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_task_phase(&service, "submitting");
    // 停用先发生：停止本机等待；任务保留必要状态提示。
    service.generative_set_enabled(false).unwrap();
    let task = service.generative_task_view().unwrap().unwrap();
    assert_eq!(task.phase, "cancelled", "停用应停止在途等待");
    transport.release();
    wait_completed(&service, 1);
    std::thread::sleep(Duration::from_millis(60));
    let task = service.generative_task_view().unwrap().unwrap();
    assert_eq!(task.phase, "cancelled", "停用后迟到候选不得复活任务");
    assert_eq!(transport.submit_count(), 1);

    // 重启后任务按取消记录重建；重新启用不自动重发。
    drop(service);
    let reopened = restart(&root, &transport);
    reopened.generative_set_enabled(true).unwrap();
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert_eq!(task.phase, "cancelled");
    assert_eq!(transport.submit_count(), 1);
    reopened.close_archive().unwrap();
}

#[test]
fn cross_source_confirm_is_blocked_and_same_source_supersedes() {
    let root = dir("slot");
    let first = make_photo(&root, "first.png", 60);
    let second = make_photo(&root, "second.png", 130);
    let transport = ScriptedTransport::gated();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(&[first, second]).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();

    let photo_id = |service: &EditorService, index: usize| {
        service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // 在第一张照片上确认（闸门挂起）。
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_task_phase(&service, "submitting");

    // 切到第二张照片继续确认：跨来源覆盖被拒且不提交。
    service.activate_photo(&photo_id(&service, 1)).unwrap();
    let (other_draft, other_token) = prepare_erase(&service);
    let err = service
        .generative_send_confirm(other_draft, other_token)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.task_active");
    assert_eq!(transport.submit_count(), 1, "跨来源确认被拒不得提交");

    // 回到第一张照片同一来源重新生成：按设计取代旧候选（新提交、新记录）。
    service.activate_photo(&photo_id(&service, 0)).unwrap();
    let (same_draft, same_token) = prepare_erase(&service);
    service
        .generative_send_confirm(same_draft, same_token)
        .unwrap();
    for _ in 0..600 {
        if transport.submit_count() >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(transport.submit_count(), 2, "同源重新生成恰好新增一次提交");
    let task = service.generative_task_view().unwrap().unwrap();
    assert_eq!(task.phase, "submitting");

    // 重启：在途提交按记录重建为中断未知（无请求编号不可查询）。
    drop(service);
    let reopened = restart(&root, &transport);
    let task = reopened.generative_task_view().unwrap().unwrap();
    assert!(task.interrupted, "在途提交重开后应为中断未知");
    assert_eq!(task.phase, "unknown");
    assert!(!task.can_query, "未收到服务请求编号时不可查询");
    assert!(task.task_id >= 2, "任务号应从持久记录继续推进");
    reopened.close_archive().unwrap();
}

#[test]
fn returning_to_source_rebinds_draft_and_repaints_candidate() {
    let root = dir("rebind");
    let first = make_photo(&root, "first.png", 60);
    let second = make_photo(&root, "second.png", 130);
    let placeholder = ScriptedTransport::new(GenerativeSubmitOutcome::Rejected {
        code: "placeholder".to_string(),
    });
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(placeholder);
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(&[first, second]).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    let photo_id = |service: &EditorService, index: usize| {
        service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };

    let (draft_id, token) = prepare_erase(&service);
    let view = service.generative_draft_view(draft_id).unwrap();
    let candidate_png = solid_png(view.send.image_width, view.send.image_height, [8, 8, 8]);
    let transport = ScriptedTransport::new(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: candidate_png.clone(),
        request_id: "req-rebind".to_string(),
    }));
    service.set_generative_transport(transport.clone());
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&service, 1);
    wait_task_phase(&service, "candidate");
    // 修边推进候选代次：重绑后必须保留该代次（恢复上次修边）。
    let trimmed = service
        .generative_draft_trim(
            draft_id,
            lumicraft_service::generative::GenerativeTrimInput {
                blend_radius: Some(6),
                edge_feather: None,
                inner_seam: None,
            },
        )
        .unwrap();
    let revision = trimmed.status.candidate_revision;
    assert!(revision > 0);

    // 切走再回到同一来源：草稿按任务来源重绑，候选与修边代次保留。
    service.activate_photo(&photo_id(&service, 1)).unwrap();
    assert!(service.generative_draft_view(draft_id).is_err());
    service.activate_photo(&photo_id(&service, 0)).unwrap();
    let rebound = service.generative_draft_view(draft_id).unwrap();
    assert_eq!(rebound.status.phase, "candidate");
    assert_eq!(rebound.status.candidate_revision, revision);
    assert_eq!(
        service.generative_candidate_image(draft_id).unwrap(),
        candidate_png
    );

    // 重画候选：呈现文档按同一融合口径装配，返回新的呈现代次。
    let ack = service.generative_candidate_present(draft_id).unwrap();
    assert_eq!(ack.candidate_revision, revision);
    assert_eq!(ack.operation, GenerativeOperation::Erase);
    assert!(ack.generation > 0);

    // 按保留的修边代次采用：一步历史成功。
    let adopted = service
        .generative_adopt_patch_checked(draft_id, revision)
        .unwrap();
    assert_eq!(adopted.revision, service.revision().unwrap());
    assert!(service.generative_task_view().unwrap().is_none());
    service.close_archive().unwrap();
}

#[test]
fn attempt_records_do_not_travel_with_backup_restore() {
    let (service, _transport, source_root, _photo) = setup(
        "backup",
        GenerativeSubmitOutcome::Unknown {
            code: "provider_unavailable".to_string(),
            request_id: "req-backup".to_string(),
        },
    );
    let (draft_id, token) = prepare_erase(&service);
    service.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&service, 1);
    wait_task_phase(&service, "unknown");

    let root = dir("backup-dest");
    let dest = root.join("snapshot.lcbackup");
    service.backup_create(&dest).unwrap();
    service.close_archive().unwrap();
    drop(service);

    // 恢复到同一档库（正式恢复入口）：预检 → 票 → 确认。
    let workspace = source_root.join("data").join("workspace");
    let fresh = EditorService::new();
    let cand = fresh.backup_precheck(&dest, &workspace).unwrap();
    fresh
        .backup_restore(&cand.ticket, &cand.digest, &workspace)
        .unwrap();
    drop(fresh);

    // 模拟重启：恢复后的库没有尝试记录，任务视图为空。
    let booted = EditorService::new();
    booted.attach_archive(&workspace).unwrap();
    let task = booted.generative_task_view().unwrap();
    assert!(task.is_none(), "尝试记录不得随备份恢复进入目标库");
    booted.close_archive().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}
