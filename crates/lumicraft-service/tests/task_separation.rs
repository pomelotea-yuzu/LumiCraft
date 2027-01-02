//! V4-24/2.3 · 已接纳任务与活动草稿分开结算：切图／切版／继续编辑与迟到成功或失败交错时，
//! 原任务仍能按来源定位并取回候选，新照片的画布、候选状态与历史不受影响。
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
use lumicraft_service::{EditorService, ParamValue, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-task-{tag}-{}-{n}",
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

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

#[derive(Debug)]
struct GatedTransport {
    outcome: Mutex<Option<GenerativeSubmitOutcome>>,
    gate: Arc<(Mutex<bool>, Condvar)>,
    started: AtomicU64,
}

impl GatedTransport {
    fn new(outcome: GenerativeSubmitOutcome) -> Arc<Self> {
        Arc::new(Self {
            outcome: Mutex::new(Some(outcome)),
            gate: Arc::new((Mutex::new(false), Condvar::new())),
            started: AtomicU64::new(0),
        })
    }

    fn release(&self) {
        let (lock, condvar) = &*self.gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }

    fn started_count(&self) -> u64 {
        self.started.load(Ordering::SeqCst)
    }
}

impl GenerativeTransport for GatedTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.started.fetch_add(1, Ordering::SeqCst);
        let (lock, condvar) = &*self.gate;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = condvar.wait(released).unwrap();
        }
        self.outcome
            .lock()
            .unwrap()
            .take()
            .unwrap_or(GenerativeSubmitOutcome::Rejected {
                code: "unexpected_submit".to_string(),
            })
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        GenerativeQueryOutcome::Unsupported
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn setup(
    tag: &str,
    outcome: GenerativeSubmitOutcome,
) -> (EditorService, Arc<GatedTransport>, PathBuf) {
    let root = dir(tag);
    let first = make_photo(&root, "first.png", 40);
    let second = make_photo(&root, "second.png", 120);
    let transport = GatedTransport::new(outcome);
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
    (service, transport, root)
}

fn prepare_and_confirm(service: &EditorService, transport: &GatedTransport) -> u64 {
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
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    for _ in 0..400 {
        if transport.started_count() > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(transport.started_count() > 0, "后台提交应已开始");
    view.draft_id
}

fn wait_phase(
    service: &EditorService,
    expected: &str,
) -> lumicraft_service::generative::GenerativeTaskView {
    for _ in 0..600 {
        if let Some(task) = service.generative_task_view().unwrap()
            && task.phase == expected
        {
            return task;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("task phase did not reach {expected}");
}

#[test]
fn late_success_after_switching_photo_stays_on_original_task_and_leaves_new_photo_untouched() {
    let (service, transport, _root) = setup(
        "late-success",
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: vec![7, 7, 7],
            request_id: "req-late".to_string(),
        }),
    );
    let draft_id = prepare_and_confirm(&service, &transport);
    let pending = service.generative_task_view().unwrap().unwrap();
    assert_eq!(pending.phase, "submitting");
    assert!(pending.source_matches, "等待中任务应仍对应当前来源");
    assert!(pending.can_cancel);
    assert_eq!(
        pending.prompt,
        "Remove the content in the transparent mask area and reconstruct the surrounding image naturally. Preserve all content outside the transparent mask exactly. Additional instruction: remove the sign"
    );

    // 切到另一张照片继续操作：任务保留来源并可定位，不随草稿丢弃。
    let second = photo_id(&service, 1);
    service.activate_photo(&second).unwrap();
    let new_revision = service.revision().unwrap();
    let new_document = serde_json::to_value(service.document().unwrap()).unwrap();
    let waiting = service.generative_task_view().unwrap().unwrap();
    assert_eq!(waiting.task_id, pending.task_id);
    assert_eq!(waiting.phase, "submitting");
    assert!(!waiting.source_matches, "原任务来源已不是当前照片");

    // 迟到成功按任务结算；新照片的画布、候选与历史不受影响。
    transport.release();
    let task = wait_phase(&service, "candidate");
    assert!(!task.source_matches);
    assert!(task.candidate_ready);
    assert_eq!(task.task_id, pending.task_id);
    assert_eq!(task.request_id, "req-late");
    assert_eq!(task.operation, GenerativeOperation::Erase);
    assert_eq!(
        service
            .generative_task_candidate_image(task.task_id)
            .unwrap(),
        vec![7, 7, 7]
    );
    assert_eq!(
        service.revision().unwrap(),
        new_revision,
        "新照片历史不得增加"
    );
    assert_eq!(
        serde_json::to_value(service.document().unwrap()).unwrap(),
        new_document,
        "新照片文档不得被原任务改写"
    );
    assert!(
        service.generative_draft_view(draft_id).is_err(),
        "旧草稿已随切图失效"
    );

    // 放弃任务后状态清空，候选字节不可再读。
    service.generative_task_discard(task.task_id).unwrap();
    assert!(service.generative_task_view().unwrap().is_none());
    assert!(
        service
            .generative_task_candidate_image(task.task_id)
            .is_err()
    );
}

#[test]
fn late_failure_after_edit_keeps_task_status_and_current_edit_history_unchanged() {
    let (service, transport, _root) = setup(
        "late-failure",
        GenerativeSubmitOutcome::Rejected {
            code: "provider_rejected".to_string(),
        },
    );
    let draft_id = prepare_and_confirm(&service, &transport);
    // 等待期间在当前照片上继续编辑并提交：来源修订已变化。
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    let edited_revision = service.revision().unwrap();
    let edited_document = serde_json::to_value(service.document().unwrap()).unwrap();
    let after_edit = service.generative_task_view().unwrap().unwrap();
    assert_eq!(after_edit.phase, "submitting");
    assert!(
        !after_edit.source_matches,
        "当前修订已推进，任务来源不再匹配"
    );

    transport.release();
    let task = wait_phase(&service, "failed");
    assert_eq!(task.error_code.as_deref(), Some("provider_rejected"));
    assert!(!task.candidate_ready);
    assert!(!task.source_matches);
    assert!(
        service
            .generative_task_candidate_image(task.task_id)
            .is_err()
    );
    assert_eq!(
        service.revision().unwrap(),
        edited_revision,
        "迟到失败不得改写当前历史"
    );
    assert_eq!(
        serde_json::to_value(service.document().unwrap()).unwrap(),
        edited_document
    );
    assert!(service.generative_draft_view(draft_id).is_err());
}
