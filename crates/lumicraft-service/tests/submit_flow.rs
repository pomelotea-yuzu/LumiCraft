//! V3-25/1.4 · 后台提交、状态反馈、取消、查询与重试；迟到回执与过期确认隔离。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::collections::VecDeque;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeDraftView, GenerativeOperation, GenerativeQueryOutcome,
    GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    MemoryCredentialStore,
};
use lumicraft_service::{EditorService, ParamValue, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-submit-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn write_png(image: &RgbaImage, path: &std::path::Path) {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, cursor.into_inner()).unwrap();
}

fn make_photo(root: &std::path::Path, name: &str, tint: u8) -> PathBuf {
    let path = root.join(name);
    let image = RgbaImage::from_fn(240, 160, |x, y| {
        image::Rgba([tint, (x * 2) as u8, (y * 2) as u8, 255])
    });
    write_png(&image, &path);
    path
}

fn mask_png_base64(width: u32, height: u32, rect: (u32, u32, u32, u32)) -> String {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let inside = x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3;
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(cursor.into_inner())
}

type SubmitFn =
    Box<dyn FnOnce(&GenerativeRequest, &dyn Fn() -> bool) -> GenerativeSubmitOutcome + Send>;

struct ScriptTransport {
    submits: Mutex<Vec<(String, bool, bool, String)>>,
    script: Mutex<VecDeque<SubmitFn>>,
    query_outcomes: Mutex<VecDeque<GenerativeQueryOutcome>>,
    query_ids: Mutex<Vec<String>>,
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl std::fmt::Debug for ScriptTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScriptTransport")
    }
}

impl ScriptTransport {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            submits: Mutex::new(Vec::new()),
            script: Mutex::new(VecDeque::new()),
            query_outcomes: Mutex::new(VecDeque::new()),
            query_ids: Mutex::new(Vec::new()),
            gate: Arc::new((Mutex::new(false), Condvar::new())),
        })
    }

    fn push_immediate(&self, outcome: GenerativeSubmitOutcome) {
        self.script
            .lock()
            .unwrap()
            .push_back(Box::new(move |_, _| outcome));
    }

    fn push_hold(&self, outcome: GenerativeSubmitOutcome) {
        let gate = Arc::clone(&self.gate);
        self.script
            .lock()
            .unwrap()
            .push_back(Box::new(move |_, cancel| {
                let (lock, condvar) = &*gate;
                let mut released = lock.lock().unwrap();
                loop {
                    if *released {
                        break;
                    }
                    if cancel() {
                        return GenerativeSubmitOutcome::Cancelled {
                            remote_cancelled: false,
                        };
                    }
                    let (next, _) = condvar
                        .wait_timeout(released, Duration::from_millis(10))
                        .unwrap();
                    released = next;
                }
                drop(released);
                outcome
            }));
    }

    fn release(&self) {
        let (lock, condvar) = &*self.gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }

    fn submit_count(&self) -> usize {
        self.submits.lock().unwrap().len()
    }

    fn submits(&self) -> Vec<(String, bool, bool, String)> {
        self.submits.lock().unwrap().clone()
    }

    fn push_query(&self, outcome: GenerativeQueryOutcome) {
        self.query_outcomes.lock().unwrap().push_back(outcome);
    }

    fn query_ids(&self) -> Vec<String> {
        self.query_ids.lock().unwrap().clone()
    }
}

impl GenerativeTransport for ScriptTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.submits.lock().unwrap().push((
            request.prompt.clone(),
            request.image_png.is_some(),
            request.mask_png.is_some(),
            request.api_key.clone(),
        ));
        let step = self.script.lock().unwrap().pop_front();
        match step {
            Some(step) => step(request, cancel),
            None => GenerativeSubmitOutcome::Rejected {
                code: "unexpected_submit".to_string(),
            },
        }
    }

    fn query(&self, request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        self.query_ids.lock().unwrap().push(request_id.to_string());
        self.query_outcomes
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(GenerativeQueryOutcome::Unsupported)
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup_with(tag: &str, photos: &[PathBuf]) -> (EditorService, Arc<ScriptTransport>, PathBuf) {
    let root = dir(tag);
    let transport = ScriptTransport::new();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(photos).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, transport, root)
}

fn setup(tag: &str) -> (EditorService, Arc<ScriptTransport>, PathBuf) {
    let root = dir(tag);
    let photo = make_photo(&root, "photo.png", 40);
    setup_with(tag, &[photo])
}

fn prepare_erase(service: &EditorService) -> GenerativeDraftView {
    service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: Some(mask_png_base64(240, 160, (80, 60, 40, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(6),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap()
}

fn wait_phase(service: &EditorService, draft_id: u64, phases: &[&str]) -> GenerativeDraftView {
    for _ in 0..400 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && phases.contains(&view.status.phase)
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("draft phase did not reach {phases:?}");
}

fn wait_submits(transport: &ScriptTransport, count: usize) {
    for _ in 0..400 {
        if transport.submit_count() >= count {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("background submit did not start");
}

fn wait_completed(service: &EditorService, attempt: u64) {
    for _ in 0..600 {
        if service.generative_last_completed_attempt().unwrap() >= attempt {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "background submit did not settle (last={})",
        service.generative_last_completed_attempt().unwrap_or(0)
    );
}

#[test]
fn confirm_submits_in_background_and_returns_candidate_without_editing_document() {
    let (service, transport, _root) = setup("candidate");
    let revision = service.revision().unwrap();
    let document = serde_json::to_value(service.document().unwrap()).unwrap();
    let view = prepare_erase(&service);
    assert_eq!(view.status.phase, "prepared");
    assert!(view.status.can_confirm);
    transport.push_immediate(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![9, 8, 7],
        request_id: "req-ready".to_string(),
    }));
    let receipt = service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    assert!(receipt.confirmed && receipt.submitted);
    assert_eq!(receipt.request_id, "");
    let view = wait_phase(&service, view.draft_id, &["candidate"]);
    assert_eq!(view.status.phase, "candidate");
    assert!(view.status.candidate_ready);
    assert!(!view.status.can_confirm);
    assert!(!view.status.can_cancel);
    assert!(!view.status.can_query);
    assert_eq!(view.status.request_id, "req-ready");
    assert!(view.confirmation_token.is_none());
    assert_eq!(transport.submit_count(), 1);
    let submitted = &transport.submits()[0];
    assert!(submitted.0.contains("remove the sign"));
    assert!(submitted.1 && submitted.2);
    assert_eq!(submitted.3, format!("sk-proj-{}", "k".repeat(32)));
    // 候选取回不改已保存编辑与修订；再次确认与重新确认均被拒。
    assert_eq!(service.revision().unwrap(), revision);
    assert_eq!(
        serde_json::to_value(service.document().unwrap()).unwrap(),
        document
    );
    let error = service
        .generative_send_confirm(view.draft_id, 1)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
    let error = service
        .generative_draft_rearm_confirmation(view.draft_id)
        .unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.confirmation_not_rearmable"
    );
    assert_eq!(transport.submit_count(), 1);
}

#[test]
fn unknown_acceptance_queries_same_request_without_resubmitting() {
    let (service, transport, _root) = setup("query");
    let revision = service.revision().unwrap();
    let view = prepare_erase(&service);
    transport.push_immediate(GenerativeSubmitOutcome::Unknown {
        code: "provider_timeout".to_string(),
        request_id: "req-42".to_string(),
    });
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    wait_completed(&service, 1);
    let view = wait_phase(&service, view.draft_id, &["unknown"]);
    assert_eq!(view.status.phase, "unknown");
    assert_eq!(view.status.error_code.as_deref(), Some("provider_timeout"));
    assert_eq!(view.status.request_id, "req-42");
    assert!(view.status.can_query && view.status.can_cancel && view.status.can_retry);
    assert!(view.status.note.contains("可能已受理"));
    assert_eq!(transport.submit_count(), 1);

    // 旧确认不能直接重发；必须重新确认。
    let error = service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap_or(1))
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
    assert_eq!(transport.submit_count(), 1);

    transport.push_query(GenerativeQueryOutcome::Pending);
    let waiting = service.generative_request_query(view.draft_id).unwrap();
    assert_eq!(waiting.status.phase, "waiting");
    assert!(waiting.status.can_query && waiting.status.can_cancel);
    assert_eq!(transport.query_ids(), vec!["req-42".to_string()]);
    assert_eq!(transport.submit_count(), 1);

    transport.push_query(GenerativeQueryOutcome::Ready(GenerativeReply {
        image_bytes: vec![5, 6, 7, 8],
        request_id: "req-42".to_string(),
    }));
    let ready = service.generative_request_query(view.draft_id).unwrap();
    assert_eq!(ready.status.phase, "candidate");
    assert!(ready.status.candidate_ready);
    assert_eq!(ready.status.request_id, "req-42");
    assert_eq!(transport.submit_count(), 1, "查询同一请求不得重新提交生成");
    assert_eq!(transport.query_ids().len(), 2);
    let error = service.generative_request_query(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.query_unavailable");
    assert_eq!(service.revision().unwrap(), revision);
}

#[test]
fn cancel_stops_local_wait_discards_late_receipt_and_requires_new_confirmation() {
    let (service, transport, _root) = setup("cancel");
    let view = prepare_erase(&service);
    transport.push_hold(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![1, 1, 1],
        request_id: "req-late".to_string(),
    }));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    wait_submits(&transport, 1);
    let submitting = wait_phase(&service, view.draft_id, &["submitting"]);
    assert!(submitting.status.can_cancel);
    let cancelled = service.generative_request_cancel(view.draft_id).unwrap();
    assert_eq!(cancelled.status.phase, "cancelled");
    assert!(!cancelled.status.candidate_ready);
    assert!(cancelled.status.note.contains("可能已受理"));
    assert!(cancelled.status.can_retry);
    assert!(!cancelled.status.can_cancel);
    assert_eq!(transport.submit_count(), 1);

    // 后台线程放行并回执；迟到结果不得进入候选。
    transport.release();
    wait_completed(&service, 1);
    let after = service.generative_draft_view(view.draft_id).unwrap();
    assert_eq!(after.status.phase, "cancelled");
    assert!(!after.status.candidate_ready);
    assert_eq!(transport.submit_count(), 1);

    // 未重新确认前不能再次提交；重新确认后才会发出第二次请求。
    let error = service
        .generative_send_confirm(view.draft_id, 1)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
    assert_eq!(transport.submit_count(), 1);
    let rearmed = service
        .generative_draft_rearm_confirmation(view.draft_id)
        .unwrap();
    let token = rearmed.confirmation_token.unwrap();
    assert!(rearmed.status.can_confirm);
    transport.push_immediate(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![2, 2, 2],
        request_id: "req-retry".to_string(),
    }));
    service
        .generative_send_confirm(view.draft_id, token)
        .unwrap();
    let ready = wait_phase(&service, view.draft_id, &["candidate"]);
    assert!(ready.status.candidate_ready);
    assert_eq!(ready.status.request_id, "req-retry");
    assert_eq!(transport.submit_count(), 2);
    assert_eq!(transport.submits()[0].0, transport.submits()[1].0);
    let error = service
        .generative_request_cancel(view.draft_id)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.nothing_to_cancel");
}

#[test]
fn late_receipts_after_edit_change_or_photo_switch_are_discarded() {
    let root = dir("late-switch");
    let photo_a = make_photo(&root, "a.png", 10);
    let photo_b = make_photo(&root, "b.png", 90);
    let (service, transport, _root) = setup_with("late-switch", &[photo_a, photo_b]);
    let entries = service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    let photos: Vec<String> = entries["workspace"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["photoId"].as_str().unwrap().to_string())
        .collect();
    let current = entries["workspace"]["currentPhotoId"]
        .as_str()
        .unwrap()
        .to_string();
    let other = photos.iter().find(|id| **id != current).unwrap().clone();

    // 1) 提交后修改已确认编辑：迟到的候选不得落进草稿或文档。
    let view = prepare_erase(&service);
    transport.push_hold(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![3, 3, 3],
        request_id: "req-edit".to_string(),
    }));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    wait_submits(&transport, 1);
    wait_phase(&service, view.draft_id, &["submitting"]);
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    transport.release();
    wait_completed(&service, 1);
    let error = service.generative_draft_view(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");

    // 2) 提交后切到另一张照片：迟到回执丢弃，不恢复旧草稿。
    let view = prepare_erase(&service);
    transport.push_immediate(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![4, 4, 4],
        request_id: "req-switch".to_string(),
    }));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    service.activate_photo(&other).unwrap();
    wait_completed(&service, 2);
    let error = service.generative_draft_view(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");
    // 新激活上不能误用旧候选：重新准备得到全新草稿，且没有候选。
    let next = prepare_erase(&service);
    assert!(next.draft_id > view.draft_id);
    assert_eq!(next.status.phase, "prepared");
    assert!(!next.status.candidate_ready);
}

#[test]
fn expired_confirmation_and_unknown_without_query_support() {
    let (service, transport, _root) = setup("expired");
    let first = prepare_erase(&service);
    let first_token = first.confirmation_token.unwrap();
    let second = prepare_erase(&service);
    assert!(second.draft_id > first.draft_id);
    assert_ne!(second.confirmation_token, Some(first_token));
    let error = service
        .generative_send_confirm(second.draft_id, first_token)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
    assert_eq!(transport.submit_count(), 0);

    // 接单未知但服务不支持查询：查询退回复原状态并标记不可再查。
    transport.push_immediate(GenerativeSubmitOutcome::Unknown {
        code: "provider_unknown".to_string(),
        request_id: String::new(),
    });
    service
        .generative_send_confirm(second.draft_id, second.confirmation_token.unwrap())
        .unwrap();
    wait_completed(&service, 1);
    let view = wait_phase(&service, second.draft_id, &["unknown"]);
    assert!(!view.status.can_query);
    assert_eq!(view.status.request_id, "");
    let error = service
        .generative_request_query(second.draft_id)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.query_unavailable");

    // 明确拒绝：失败阶段可重新确认后重试；确认旧令牌被拒。
    let rearmed = service
        .generative_draft_rearm_confirmation(second.draft_id)
        .unwrap();
    let retry_token = rearmed.confirmation_token.unwrap();
    let error = service
        .generative_send_confirm(second.draft_id, retry_token - 1)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
    transport.push_immediate(GenerativeSubmitOutcome::Rejected {
        code: "provider_rejected".to_string(),
    });
    service
        .generative_send_confirm(second.draft_id, retry_token)
        .unwrap();
    wait_completed(&service, 2);
    let failed = wait_phase(&service, second.draft_id, &["failed"]);
    assert_eq!(
        failed.status.error_code.as_deref(),
        Some("provider_rejected")
    );
    assert!(failed.status.can_retry);
    assert!(!failed.status.can_confirm);
}
