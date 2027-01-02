//! V3-25/2.5 · 候选复核：修边代次、旧帧/检查图不可采用、重新生成替换候选、
//! 采用一步历史与保存后重新列出已采用项。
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
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeDraftInput, GenerativeDraftView, GenerativeOperation,
    GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    GenerativeTrimInput, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-review-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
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

fn mask_png_base64(width: u32, height: u32, rect: (u32, u32, u32, u32)) -> String {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let inside = x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3;
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    base64::engine::general_purpose::STANDARD.encode(encode_png(&image))
}

#[derive(Debug, Default)]
struct CandidateQueue {
    candidates: Mutex<VecDeque<Vec<u8>>>,
}

impl CandidateQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn push(&self, png: Vec<u8>) {
        self.candidates.lock().unwrap().push_back(png);
    }
}

impl GenerativeTransport for CandidateQueue {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        let Some(png) = self.candidates.lock().unwrap().pop_front() else {
            return GenerativeSubmitOutcome::Rejected {
                code: "candidate_queue_empty".to_string(),
            };
        };
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: png,
            request_id: "req-review".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, PathBuf, PathBuf, Arc<CandidateQueue>) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let photo = RgbaImage::from_pixel(64, 64, image::Rgba([90, 110, 130, 255]));
    std::fs::write(&src, encode_png(&photo)).unwrap();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    let transport = CandidateQueue::new();
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, src, transport)
}

fn wait_candidate(service: &EditorService, draft_id: u64) -> GenerativeDraftView {
    for _ in 0..400 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("候选未到达");
}

fn patch_input() -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation: GenerativeOperation::Erase,
        description: "remove sign".to_string(),
        mask_png_base64: Some(mask_png_base64(64, 64, (12, 16, 20, 20))),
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

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        rgba[index],
        rgba[index + 1],
        rgba[index + 2],
        rgba[index + 3],
    ]
}

#[test]
fn trim_changes_candidate_revision_and_only_current_frame_can_adopt() {
    let (service, root, src, transport) = setup("trim");
    let baseline = service.export_preview(true).unwrap();
    let revision_before = service.revision().unwrap();
    let view = service.generative_draft_prepare(patch_input()).unwrap();
    let draft_id = view.draft_id;
    // 尚无候选时修边被拒。
    let error = service
        .generative_draft_trim(
            draft_id,
            GenerativeTrimInput {
                edge_feather: Some(2),
                ..GenerativeTrimInput::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_candidate");

    transport.push(solid_png(1024, 1024, [255, 0, 0]));
    service
        .generative_send_confirm(draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(&service, draft_id);
    let rev1 = ready.status.candidate_revision;
    assert!(rev1 > 0);

    // 未对应当前候选代次的帧不能采用。
    let error = service
        .generative_adopt_patch_checked(draft_id, rev1 + 7)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_candidate");
    assert_eq!(service.revision().unwrap(), revision_before);
    assert_eq!(
        service
            .generative_draft_view(draft_id)
            .unwrap()
            .status
            .phase,
        "candidate"
    );

    // 修边推进代次：旧帧（rev1）仍可显示但不可采用。
    let trimmed = service
        .generative_draft_trim(
            draft_id,
            GenerativeTrimInput {
                blend_radius: Some(6),
                edge_feather: Some(4),
                inner_seam: None,
            },
        )
        .unwrap();
    let rev2 = trimmed.status.candidate_revision;
    assert!(rev2 > rev1);
    let error = service
        .generative_adopt_patch_checked(draft_id, rev1)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_candidate");
    assert_eq!(service.revision().unwrap(), revision_before);

    let adopted = service
        .generative_adopt_patch_checked(draft_id, rev2)
        .unwrap();
    assert_eq!(adopted.revision, revision_before + 1, "确认采用只增加一步");
    let patch = service
        .document()
        .unwrap()
        .generative
        .unwrap()
        .patches
        .remove(0);
    assert_eq!(patch.id, adopted.patch_id);
    assert_eq!(patch.blend_radius, 6, "修边后的融合半径已采用");
    assert_eq!(patch.edge_feather, 4, "修边后的羽化已采用");
    let adopted_preview = service.export_preview(true).unwrap();
    let center = pixel(&adopted_preview.rgba, 64, 22, 26);
    assert!(
        center[0] > 200 && center[1] < 80,
        "候选中心仍为红色：{center:?}"
    );

    // 一步撤销回基线，重做恢复采用结果。
    service.undo().unwrap();
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    service.redo().unwrap();
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        adopted_preview.rgba
    );

    // 保存重开后可重新列出已采用项（「已调整」返回入口的数据依据）。
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let workspace = root.join("data").join("workspace");
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open_group(std::slice::from_ref(&src)).unwrap();
    let saved = reopened.document().unwrap().generative.unwrap();
    assert_eq!(saved.patches.len(), 1);
    assert_eq!(saved.patches[0].id, adopted.patch_id);
    assert_eq!(saved.patches[0].edge_feather, 4);
    assert_eq!(saved.patches[0].blend_radius, 6);
    assert_eq!(
        reopened.export_preview(true).unwrap().rgba,
        adopted_preview.rgba
    );
}

#[test]
fn regenerating_replaces_candidate_and_old_draft_cannot_adopt() {
    let (service, _root, _src, transport) = setup("regenerate");
    let baseline = service.export_preview(true).unwrap();
    let revision_before = service.revision().unwrap();
    let first = service.generative_draft_prepare(patch_input()).unwrap();
    transport.push(solid_png(1024, 1024, [255, 0, 0]));
    service
        .generative_send_confirm(first.draft_id, first.confirmation_token.unwrap())
        .unwrap();
    let first_ready = wait_candidate(&service, first.draft_id);
    assert!(first_ready.status.candidate_ready);

    // 从同一入口重新生成：新草稿取代旧候选，旧草稿不能再采用。
    let second = service.generative_draft_prepare(patch_input()).unwrap();
    assert_ne!(second.draft_id, first.draft_id);
    let error = service.generative_draft_view(first.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");
    let error = service
        .generative_adopt_patch_checked(first.draft_id, first_ready.status.candidate_revision)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");
    let error = service.generative_adopt_patch(second.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_candidate");

    transport.push(solid_png(1024, 1024, [0, 0, 255]));
    service
        .generative_send_confirm(second.draft_id, second.confirmation_token.unwrap())
        .unwrap();
    let second_ready = wait_candidate(&service, second.draft_id);
    let adopted = service
        .generative_adopt_patch_checked(second.draft_id, second_ready.status.candidate_revision)
        .unwrap();
    assert_eq!(adopted.revision, revision_before + 1);
    let preview = service.export_preview(true).unwrap();
    let center = pixel(&preview.rgba, 64, 22, 26);
    assert!(
        center[2] > 200 && center[0] < 80,
        "应采用新候选蓝色：{center:?}"
    );
    let segment = service.document().unwrap().generative.unwrap();
    assert_eq!(segment.patches.len(), 1, "重新生成替换候选，不叠加旧补片");
    assert_eq!(segment.patches[0].id, adopted.patch_id);
    let unchanged = pixel(&preview.rgba, 64, 2, 2);
    let base = pixel(&baseline.rgba, 64, 2, 2);
    assert_eq!(unchanged, base);
}

#[test]
fn outpaint_trim_adjusts_inner_seam_and_requires_current_revision() {
    let (service, _root, _src, transport) = setup("seam-trim");
    let input = |seam: u32| GenerativeDraftInput {
        operation: GenerativeOperation::Outpaint,
        description: "extend".to_string(),
        mask_png_base64: None,
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: None,
        expand: Some(ExpansionPixels {
            left: 8,
            top: 0,
            right: 0,
            bottom: 0,
        }),
        inner_seam: Some(seam),
        subject_node_id: None,
        mask_object_id: None,
    };
    let view = service.generative_draft_prepare(input(0)).unwrap();
    transport.push(solid_png(1024, 1024, [0, 200, 120]));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(&service, view.draft_id);
    let rev1 = ready.status.candidate_revision;
    let trimmed = service
        .generative_draft_trim(
            view.draft_id,
            GenerativeTrimInput {
                inner_seam: Some(4),
                ..GenerativeTrimInput::default()
            },
        )
        .unwrap();
    let rev2 = trimmed.status.candidate_revision;
    assert!(rev2 > rev1);
    let error = service
        .generative_adopt_expansion_checked(view.draft_id, rev1)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_candidate");
    let adopted = service
        .generative_adopt_expansion_checked(view.draft_id, rev2)
        .unwrap();
    assert_eq!(adopted.inner_seam, 4);
    let preview = service.export_preview(true).unwrap();
    assert_eq!((preview.width, preview.height), (72, 64));
    let boundary = pixel(&preview.rgba, 72, 8, 32);
    assert!(
        boundary[1] > 150 && boundary[0] < 80,
        "修边后的接缝应混入候选：{boundary:?}"
    );
    let error = service
        .generative_draft_trim(
            view.draft_id,
            GenerativeTrimInput {
                blend_radius: Some(2),
                ..GenerativeTrimInput::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");
}
