//! V4-24/3.4 · 已采用生成项的本机入口、空间依据冲突一次确认与离线实际出片。
//! 覆盖停用/启用/移除及撤销、冲突取消/同一步停用、断网清缓存重开后覆盖冻结结果与单行缺件受阻。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{CropRect, Framing};
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::archive::DB_FILE_NAME;
use lumicraft_service::batch_export::{BatchItemState, BatchStart, ExportScope};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::generative::{
    GenerativeAdoptPresent, GenerativeDraftInput, GenerativeDraftView, GenerativeOperation,
    GenerativeReply, GenerativeRequest, GenerativeSpatialChange, GenerativeSpatialCommit,
    GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    RenderTarget, ServiceError, ViewportSignature,
};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::batch_request;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-adopted-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(path.join("out")).unwrap();
    path
}

fn encode_png(image: &RgbaImage) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn solid_png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    encode_png(&RgbaImage::from_pixel(
        width,
        height,
        image::Rgba([color[0], color[1], color[2], 255]),
    ))
}

fn mask_png_base64(width: u32, height: u32, rects: &[(u32, u32, u32, u32)]) -> String {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let inside = rects
            .iter()
            .any(|(rx, ry, rw, rh)| x >= *rx && x < rx + rw && y >= *ry && y < ry + rh);
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    base64::engine::general_purpose::STANDARD.encode(encode_png(&image))
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        rgba[index],
        rgba[index + 1],
        rgba[index + 2],
        rgba[index + 3],
    ]
}

#[derive(Debug, Default)]
struct SizeMatchedTransport {
    submissions: AtomicU64,
    color: Mutex<[u8; 3]>,
}

impl SizeMatchedTransport {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    fn set_color(&self, color: [u8; 3]) {
        *self.color.lock().unwrap() = color;
    }
}

impl GenerativeTransport for SizeMatchedTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        let (w, h) = request
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .unwrap_or((64, 64));
        let color = *self.color.lock().unwrap();
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: solid_png(w, h, color),
            request_id: format!("req-{}", self.submissions.load(Ordering::SeqCst)),
        })
    }
    fn query(
        &self,
        _request_id: &str,
        _cancel: &dyn Fn() -> bool,
    ) -> lumicraft_service::generative::GenerativeQueryOutcome {
        lumicraft_service::generative::GenerativeQueryOutcome::Pending
    }
    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn setup(
    tag: &str,
    photos: &[(&str, [u8; 3])],
) -> (EditorService, PathBuf, Arc<SizeMatchedTransport>) {
    let root = dir(tag);
    let paths: Vec<PathBuf> = photos
        .iter()
        .enumerate()
        .map(|(index, (name, base))| {
            let path = root.join(name);
            let image = RgbaImage::from_fn(64, 64, |x, y| {
                image::Rgba([
                    base[0].wrapping_add((x * 3) as u8),
                    base[1].wrapping_add((y * 3) as u8),
                    base[2],
                    255,
                ])
            });
            std::fs::write(&path, encode_png(&image)).unwrap();
            let _ = index;
            path
        })
        .collect();
    let transport = SizeMatchedTransport::new();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(&paths).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, transport)
}

fn patch_input(operation: GenerativeOperation) -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation,
        description: "remove the sign".to_string(),
        mask_png_base64: Some(mask_png_base64(64, 64, &[(12, 16, 24, 20)])),
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: Some(4),
        expand: None,
        inner_seam: None,
        subject_node_id: None,
        mask_object_id: None,
    }
}

fn wait_candidate(service: &EditorService, draft_id: u64) -> GenerativeDraftView {
    for _ in 0..600 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("candidate did not arrive");
}

fn preview(
    service: &EditorService,
    generation: Option<u64>,
    observation: Observation,
) -> lumicraft_service::PreviewFrame {
    let intent = SEQ.fetch_add(1, Ordering::SeqCst);
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let published = service
        .publish_viewport(
            intent,
            ViewportSignature {
                width: 128,
                height: 128,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
        )
        .unwrap();
    let decision = service
        .request_preview_published_scoped_candidates(
            seq,
            published,
            RenderTarget::Fit {
                width: 128,
                height: 128,
            },
            observation,
            None,
            false,
            None,
            generation,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap()
}

fn adopt_patch(service: &EditorService) -> String {
    let view = service
        .generative_draft_prepare(patch_input(GenerativeOperation::Erase))
        .unwrap();
    let draft_id = view.draft_id;
    let token = service
        .generative_draft_view(draft_id)
        .unwrap()
        .confirmation_token
        .unwrap();
    service.generative_send_confirm(draft_id, token).unwrap();
    let ready = wait_candidate(service, draft_id);
    assert_eq!(ready.status.phase, "candidate");
    let ack = service.generative_candidate_present(draft_id).unwrap();
    let frame = preview(service, Some(ack.generation), Observation::After);
    let activation = service.generative_task_view().unwrap().unwrap().activation;
    let present = GenerativeAdoptPresent {
        draft_id,
        candidate_revision: ack.candidate_revision,
        present_generation: ack.generation,
        frame_plan_id: frame.plan_id.clone(),
        frame_seq: frame.seq,
        frame_revision: service.revision().unwrap(),
        frame_edit_generation: frame.identity.edit_generation,
        frame_activation: activation,
    };
    service.generative_adopt_patch_presented(&present).unwrap();
    flush_saves(service);
    service
        .document()
        .unwrap()
        .generative
        .as_ref()
        .unwrap()
        .patches
        .first()
        .unwrap()
        .id
        .clone()
}

fn png_options(depth: ColorDepth) -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth,
            color: OutputColor::Srgb,
            background: Background::KeepAlpha,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn flush_saves(service: &EditorService) {
    let state = service.flush_saves(Duration::from_secs(15));
    assert!(
        matches!(state, lumicraft_service::SaveState::Saved { .. }),
        "保存未落定: {state:?}"
    );
}

fn export_png_err(service: &EditorService, target: &Path) -> bool {
    let snapshot = service.commit().unwrap();
    let Ok(ExportStart::Accepted(task)) = service.submit_export(ExportSpec {
        snapshot,
        format: OutputFormat::Png,
        target: target.to_path_buf(),
        encode: None,
    }) else {
        return false;
    };
    service.run_export(task.id).is_err()
}

fn export_png(service: &EditorService, target: &Path) -> RgbaImage {
    let snapshot = service.commit().unwrap();
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("导出槽不应忙"),
    };
    service.run_export(task.id).unwrap();
    image::open(target).unwrap().to_rgba8()
}

#[test]
fn adopted_items_disable_enable_remove_and_undo_redo() {
    let (service, _root, transport) = setup("adopted-update", &[("photo.png", [90, 0, 0])]);
    transport.set_color([220, 40, 40]);
    let id = adopt_patch(&service);
    let baseline = service.document().unwrap();
    assert_eq!(baseline.generative.as_ref().unwrap().patches.len(), 1);
    assert!(baseline.generative.as_ref().unwrap().patches[0].enabled);

    let disabled = service
        .generative_adopted_update(&lumicraft_service::generative::GenerativeAdoptedUpdate {
            kind: "patch".to_string(),
            id: id.clone(),
            action: "disable".to_string(),
        })
        .unwrap();
    assert!(!disabled.document.generative.as_ref().unwrap().patches[0].enabled);
    let enabled = service
        .generative_adopted_update(&lumicraft_service::generative::GenerativeAdoptedUpdate {
            kind: "patch".to_string(),
            id: id.clone(),
            action: "enable".to_string(),
        })
        .unwrap();
    assert!(enabled.document.generative.as_ref().unwrap().patches[0].enabled);
    let removed = service
        .generative_adopted_update(&lumicraft_service::generative::GenerativeAdoptedUpdate {
            kind: "patch".to_string(),
            id: id.clone(),
            action: "remove".to_string(),
        })
        .unwrap();
    assert!(
        removed
            .document
            .generative
            .as_ref()
            .is_none_or(|segment| segment.patches.is_empty())
    );

    let undone = service.undo().unwrap();
    assert_eq!(
        undone.document.generative.as_ref().unwrap().patches.len(),
        1
    );
    let redone = service.redo().unwrap();
    assert!(
        redone
            .document
            .generative
            .as_ref()
            .is_none_or(|segment| segment.patches.is_empty())
    );
    // 不合法目标不得改写历史。
    let before = service.revision().unwrap();
    assert_eq!(
        service
            .generative_adopted_update(&lumicraft_service::generative::GenerativeAdoptedUpdate {
                kind: "patch".to_string(),
                id,
                action: "remove".to_string(),
            })
            .unwrap_err()
            .stable_code(),
        "service.generative.adopted_missing"
    );
    assert_eq!(service.revision().unwrap(), before);
}

#[test]
fn spatial_conflict_cancels_or_disables_in_one_undoable_step() {
    let (service, _root, transport) = setup("spatial-conflict", &[("photo.png", [90, 0, 0])]);
    transport.set_color([220, 40, 40]);
    let id = adopt_patch(&service);
    let baseline = service.document().unwrap();
    assert_eq!(baseline.crop, None);

    // 取景变化与裁剪一样改变空间依据，均须预检。
    let framing_change = GenerativeSpatialCommit {
        framing: Some(Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        }),
        ..GenerativeSpatialCommit::default()
    };
    assert_eq!(
        service
            .generative_placement_conflicts_for_change(&GenerativeSpatialChange::from(
                &framing_change
            ))
            .unwrap()
            .len(),
        1
    );

    let change = GenerativeSpatialCommit {
        crop: Some(Some(CropRect {
            x: 4,
            y: 4,
            width: 40,
            height: 40,
        })),
        ..GenerativeSpatialCommit::default()
    };
    let conflicts = service
        .generative_placement_conflicts_for_change(&GenerativeSpatialChange::from(&change))
        .unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].kind, "patch");
    assert_eq!(conflicts[0].id, id);

    // 未确认停用（含空停用列表）时不得提交；取消此次改动后历史与文档不变。
    let before = service.revision().unwrap();
    assert_eq!(
        service
            .generative_commit_spatial_change(&change)
            .unwrap_err()
            .stable_code(),
        "service.generative.adopted_conflict"
    );
    assert_eq!(service.revision().unwrap(), before);
    assert_eq!(service.document().unwrap().crop, None);

    // 同一步提交空间变更与停用；撤销一次恢复原空间关系和原结果。
    let committed = service
        .generative_commit_spatial_change(&GenerativeSpatialCommit {
            disable: vec![lumicraft_service::generative::GenerativeAdoptedUpdate {
                kind: "patch".to_string(),
                id: id.clone(),
                action: "disable".to_string(),
            }],
            ..change.clone()
        })
        .unwrap();
    assert_eq!(committed.document.crop, Some(change.crop.unwrap().unwrap()));
    assert!(!committed.document.generative.as_ref().unwrap().patches[0].enabled);
    assert_eq!(service.revision().unwrap(), before + 1);
    assert_eq!(service.generative_placement_conflicts().unwrap().len(), 0);

    let undone = service.undo().unwrap();
    assert_eq!(undone.document.crop, None);
    assert!(undone.document.generative.as_ref().unwrap().patches[0].enabled);
    let redone = service.redo().unwrap();
    assert_eq!(
        redone.document.crop,
        Some(CropRect {
            x: 4,
            y: 4,
            width: 40,
            height: 40
        })
    );
    assert!(!redone.document.generative.as_ref().unwrap().patches[0].enabled);

    // 空间依据已变的补片即使再次启用，也在提交时由账本自动停用，不复活旧放置。
    service
        .generative_adopted_update(&lumicraft_service::generative::GenerativeAdoptedUpdate {
            kind: "patch".to_string(),
            id: id.clone(),
            action: "enable".to_string(),
        })
        .unwrap();
    assert!(!service.document().unwrap().generative.unwrap().patches[0].enabled);
}

#[test]
fn offline_reopen_exports_frozen_result_and_blocks_only_missing_row() {
    let (service, root, transport) = setup(
        "offline-export",
        &[("a-adopted.png", [90, 0, 0]), ("b-plain.png", [30, 60, 0])],
    );
    transport.set_color([220, 40, 40]);
    let a_photo = service
        .workspace_snapshot()
        .unwrap()
        .entries
        .iter()
        .find(|entry| entry.name == "a-adopted.png")
        .unwrap()
        .photo_id
        .clone();
    service.activate_photo(&a_photo).unwrap();
    let id = adopt_patch(&service);
    let object_id = service
        .document()
        .unwrap()
        .generative
        .unwrap()
        .patches
        .iter()
        .find(|patch| patch.id == id)
        .unwrap()
        .object_id
        .clone();
    let frozen_path = root.join("out").join("frozen.png");
    let first = export_png(&service, frozen_path.as_path());
    assert_eq!(pixel(&first, first.width(), 20, 22), [220, 40, 40, 255]);

    // 断网、清掉运行时传输与凭据后重开同一档库（不安装任何网络适配器）。
    drop(service);
    let offline = EditorService::new();
    offline
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    offline
        .open_group(&[root.join("a-adopted.png"), root.join("b-plain.png")])
        .unwrap();
    assert!(offline.document().unwrap().generative.is_some());
    assert_eq!(offline.generative_placement_conflicts().unwrap().len(), 0);
    assert_eq!(offline.generative_last_completed_attempt().unwrap(), 0);

    // 离线重开后实际出片可读回同一冻结内容；按不覆盖发布语义，既有目标不被覆盖。
    let before_bytes = std::fs::read(&frozen_path).unwrap();
    let rejected = export_png_err(&offline, frozen_path.as_path());
    assert!(rejected, "既有冻结结果不得被无覆盖发布改写");
    assert_eq!(std::fs::read(&frozen_path).unwrap(), before_bytes);
    let reopened_path = root.join("out").join("reopened.png");
    let rewritten = export_png(&offline, reopened_path.as_path());
    assert_eq!(rewritten.width(), first.width());
    assert_eq!(
        pixel(&rewritten, rewritten.width(), 20, 22),
        [220, 40, 40, 255]
    );

    // 模拟单行生成对象缺件：仅阻塞该行，另一独立行照常出片。
    let db =
        rusqlite::Connection::open(root.join("data").join("workspace").join(DB_FILE_NAME)).unwrap();
    db.execute(
        "DELETE FROM generative_object WHERE object_id = ?1",
        rusqlite::params![object_id],
    )
    .unwrap();
    drop(db);
    let out = root.join("out").join("batch");
    std::fs::create_dir_all(&out).unwrap();
    let req = batch_request(&offline, &out, ExportScope::All);
    let review = serde_json::to_value(
        offline
            .prepare_output_review(&req, &png_options(ColorDepth::Eight), None)
            .unwrap(),
    )
    .unwrap();
    let rows = review["rows"].as_array().unwrap();
    let broken_row = rows
        .iter()
        .find(|row| row["photoId"] == a_photo.as_str())
        .unwrap();
    assert!(
        broken_row["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("generative.object_missing")),
        "缺件行应指出生成对象: {broken_row}"
    );
    let fine_row = rows
        .iter()
        .find(|row| row["photoId"] != a_photo.as_str())
        .unwrap();
    assert!(fine_row["reason"].is_null(), "独立行不应受阻: {fine_row}");

    let review_id = review["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = offline.accept_output_review(&req, review_id).unwrap() else {
        panic!("批量导出槽不应忙");
    };
    let done = offline.export_drive(batch.id).unwrap();
    let broken_item = done
        .items
        .iter()
        .find(|item| item.photo_id == a_photo)
        .unwrap();
    assert!(matches!(broken_item.state, BatchItemState::Skipped { .. }));
    let fine_item = done
        .items
        .iter()
        .find(|item| item.photo_id != a_photo)
        .unwrap();
    assert!(matches!(fine_item.state, BatchItemState::Published { .. }));
    assert!(out.join("b-plain.png").is_file(), "独立行应实际出片");
    assert!(!out.join("a-adopted.png").exists(), "缺件行不得产出成片");
}
