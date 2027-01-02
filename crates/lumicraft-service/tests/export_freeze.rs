//! V3-25/3.3 · 出片预检/冻结与断网续跑：原尺寸、缩放与透明 PNG 回读，跨带接缝，
//! 排队后改版/重开续跑冻结生成结果，以及损坏对象单行受阻、其余行继续。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::collections::VecDeque;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeDraftInput, GenerativeDraftView, GenerativeOperation,
    GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    MemoryCredentialStore,
};
use lumicraft_service::{EditorService, OutputFormat, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-export-{tag}-{}-{n}",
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
            request_id: "req-export".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(
    tag: &str,
    photos: &[(&str, RgbaImage)],
) -> (
    EditorService,
    PathBuf,
    PathBuf,
    Vec<PathBuf>,
    Arc<CandidateQueue>,
) {
    let root = dir(tag);
    let mut paths = Vec::new();
    for (name, image) in photos {
        let path = root.join(name);
        std::fs::write(&path, encode_png(image)).unwrap();
        paths.push(path);
    }
    let workspace = root.join("data").join("workspace");
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    let transport = CandidateQueue::new();
    service.set_generative_transport(transport.clone());
    service.attach_archive(&workspace).unwrap();
    service.open_group(&paths).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, workspace, paths, transport)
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

fn adopt_patch(service: &EditorService, transport: &CandidateQueue) -> String {
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Replace,
            description: "red square".to_string(),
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
        })
        .unwrap();
    transport.push(encode_png(&RgbaImage::from_pixel(
        1024,
        1024,
        image::Rgba([255, 0, 0, 255]),
    )));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(service, view.draft_id);
    service
        .generative_adopt_patch_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap()
        .patch_id
}

fn adopt_left_expansion(service: &EditorService, transport: &CandidateQueue) {
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Outpaint,
            description: "extend left".to_string(),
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
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    transport.push(encode_png(&RgbaImage::from_pixel(
        1024,
        1536,
        image::Rgba([0, 200, 120, 255]),
    )));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(service, view.draft_id);
    service
        .generative_adopt_expansion_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap();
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

fn request(
    service: &EditorService,
    out: &Path,
    scope: ExportScope,
    size: OutputSize,
    target_file: Option<PathBuf>,
) -> BatchExportRequest {
    let ws = service.workspace_snapshot().unwrap();
    let variant = service.variant_info();
    let mut manifest_id = None;
    if !matches!(scope, ExportScope::Current) {
        let manifest = service
            .prepare_export_manifest(&ExportManifestRequest {
                workspace_id: ws.id.clone(),
                current_photo_id: ws.current.clone().unwrap(),
                activation_id: service.activation_id(),
                scope: scope.clone(),
                intent: SEQ.fetch_add(1, Ordering::SeqCst) + 100,
            })
            .unwrap();
        manifest_id = Some(manifest.manifest_id);
    }
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope,
        format: OutputFormat::Png,
        size,
        target_dir: out.to_path_buf(),
        target_file,
        manifest_id,
        naming: None,
        privacy: None,
    }
}

fn run_batch(
    service: &EditorService,
    req: &BatchExportRequest,
) -> lumicraft_service::batch_export::ExportBatch {
    let batch = match service.export_begin(req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("批项应被接纳"),
    };
    service.export_drive(batch.id).unwrap()
}

#[test]
fn original_scaled_and_alpha_png_roundtrip_across_band_seams() {
    let photo = RgbaImage::from_fn(16, 1100, |x, y| {
        if (6..10).contains(&x) && (1018..1028).contains(&y) {
            image::Rgba([0, 0, 0, 0])
        } else {
            image::Rgba([60, 90, 120, 255])
        }
    });
    let (service, root, _workspace, _paths, transport) = setup("roundtrip", &[("tall.png", photo)]);
    adopt_left_expansion(&service, &transport);
    let preview = service.export_preview(true).unwrap();
    assert_eq!((preview.width, preview.height), (24, 1100));
    assert_eq!(pixel(&preview.rgba, 24, 14, 1024)[3], 0, "跨带透明留白");
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();

    // 原尺寸 PNG：最终扩展画幅、透明留白与跨带接缝逐字节等于共享预览。
    let original = out.join("original.png");
    let batch = run_batch(
        &service,
        &request(
            &service,
            &out,
            ExportScope::Current,
            OutputSize::Original,
            Some(original.clone()),
        ),
    );
    assert!(matches!(
        batch.items[0].state,
        BatchItemState::Published { .. }
    ));
    let decoded = image::open(&original).unwrap().to_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (24, 1100));
    assert_eq!(
        decoded.as_raw(),
        &preview.rgba,
        "原尺寸成片应逐字节等于共享预览（含跨带接缝）"
    );
    assert_eq!(decoded.get_pixel(2, 1023).0, [0, 200, 120, 255]);
    assert_eq!(decoded.get_pixel(2, 1024).0, [0, 200, 120, 255]);
    assert_eq!(decoded.get_pixel(14, 1023).0[3], 0);
    assert_eq!(decoded.get_pixel(14, 1024).0[3], 0);

    // 缩放成片：按最终画幅等比缩到长边 600，成片与同目标预览一致。
    let scaled_path = out.join("scaled.png");
    let batch = run_batch(
        &service,
        &request(
            &service,
            &out,
            ExportScope::Current,
            OutputSize::MaxLongEdge(600),
            Some(scaled_path.clone()),
        ),
    );
    assert!(matches!(
        batch.items[0].state,
        BatchItemState::Published { .. }
    ));
    let scaled_preview = service
        .export_preview_for_size(OutputSize::MaxLongEdge(600))
        .unwrap();
    let expected_dims = lumicraft_core::target_extent(
        (24, 1100),
        &lumicraft_core::RenderTarget::Fit {
            width: 600,
            height: 600,
        },
    );
    assert_eq!((scaled_preview.width, scaled_preview.height), expected_dims);
    let scaled = image::open(&scaled_path).unwrap().to_rgba8();
    assert_eq!((scaled.width(), scaled.height()), expected_dims);
    assert_eq!(scaled.as_raw(), &scaled_preview.rgba, "缩放成片与预览一致");
    assert!(
        scaled.pixels().any(|pixel| pixel.0[3] < 255),
        "缩放 PNG 保留原画幅透明留白"
    );
}

#[test]
fn queued_export_resumes_frozen_generative_revision_after_edit_and_reopen() {
    let photo = RgbaImage::from_pixel(64, 64, image::Rgba([60, 90, 120, 255]));
    let (service, root, workspace, paths, transport) = setup("resume", &[("a.png", photo)]);
    adopt_patch(&service, &transport);
    let patched = service.export_preview(true).unwrap();
    assert!(pixel(&patched.rgba, 64, 22, 26)[0] > 200);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();

    let req = request(
        &service,
        &out,
        ExportScope::Current,
        OutputSize::Original,
        Some(out.join("frozen.png")),
    );
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("首选批次应被接纳"),
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let unfinished = service.export_unfinished().unwrap();
    assert_eq!(unfinished.len(), 1);
    assert!(
        unfinished[0].items[0].frozen_document.is_some(),
        "当前项出片也应冻结确认文档"
    );
    assert!(!out.join("frozen.png").exists());

    // 排队后改版：撤掉生成补片、停用服务并保存。
    service.set_generative_segment(None).unwrap();
    service.commit().unwrap();
    service.generative_set_enabled(false).unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let current_preview = service.export_preview(true).unwrap();
    assert!(
        pixel(&current_preview.rgba, 64, 22, 26)[0] < 120,
        "当前版已无红色补片"
    );
    service.close_archive().unwrap();
    drop(service);

    // 清内存缓存并重开：离线按队列冻结文档续跑，仍产出补片版本。
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open_group(&paths).unwrap();
    let qid = reopened.export_unfinished().unwrap()[0].batch_id.clone();
    let new_id = reopened
        .export_continue(&qid)
        .expect("冻结生成项续跑应成功");
    let done = reopened.export_drive(new_id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    let exported = image::open(out.join("frozen.png")).unwrap().to_rgba8();
    assert_eq!(exported.width(), 64);
    assert_eq!(
        exported.as_raw(),
        &patched.rgba,
        "续跑按冻结生成修订出片，不读取当前已撤掉的编辑"
    );
    reopened.close_archive().unwrap();
}

#[test]
fn corrupted_generative_object_blocks_its_row_and_other_row_continues() {
    let photo_a = RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([60, (x * 3) as u8, (y * 3) as u8, 255])
    });
    let photo_b = RgbaImage::from_pixel(64, 64, image::Rgba([20, 180, 90, 255]));
    let (service, root, workspace, paths, transport) =
        setup("corrupt", &[("a.png", photo_a), ("b.png", photo_b)]);
    let patch_id = adopt_patch(&service, &transport);
    let object_id = service
        .document()
        .unwrap()
        .generative
        .unwrap()
        .patches
        .into_iter()
        .find(|patch| patch.id == patch_id)
        .unwrap()
        .object_id;
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let req = request(&service, &out, ExportScope::All, OutputSize::Original, None);
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("批项应被接纳"),
    };
    assert_eq!(batch.items.len(), 2);
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    assert_eq!(service.export_unfinished().unwrap().len(), 1);
    service.close_archive().unwrap();
    drop(service);

    // 模拟第一张照片的生成对象损坏（删掉分块）。
    let db = workspace.join(lumicraft_service::archive::DB_FILE_NAME);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "DELETE FROM generative_chunk WHERE object_id = ?1",
            rusqlite::params![object_id],
        )
        .unwrap();
    }

    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open_group(&paths).unwrap();
    let document = reopened.document().unwrap();
    let patch = document
        .generative
        .as_ref()
        .unwrap()
        .patches
        .iter()
        .find(|patch| patch.id == patch_id)
        .unwrap();
    assert_eq!(patch.object_id, object_id, "原编辑记录保留以便恢复");
    let error = reopened.export_preview(true).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.object_corrupt");

    let qid = reopened.export_unfinished().unwrap()[0].batch_id.clone();
    let new_id = reopened
        .export_continue(&qid)
        .expect("仅受损行受阻，另一行应继续");
    let done = reopened.export_drive(new_id).unwrap();
    let mut failed = 0_usize;
    let mut published = 0_usize;
    for item in &done.items {
        match &item.state {
            BatchItemState::Failed { reason, .. } => {
                assert_eq!(reason, "service.generative.object_corrupt");
                failed += 1;
            }
            BatchItemState::Published { .. } => published += 1,
            other => panic!("意外行状态: {other:?}"),
        }
    }
    assert_eq!(
        (failed, published),
        (1, 1),
        "单行受阻、其余行继续: {done:?}"
    );
    assert!(!out.join("a.png").exists(), "受阻行不得发布");
    assert!(out.join("b.png").exists(), "其他行继续发布");
    reopened.close_archive().unwrap();
}
