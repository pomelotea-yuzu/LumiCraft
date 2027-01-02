//! V4-24/4.1 · 复用 V4-02 恢复回归并补正式入口、目标机已有凭据与同进程切库。
//! 恢复后停用、旧确认与迟到结果不进入新库；新库无传输且已采用结果离线出片；
//! 重新启用仍需逐次确认，偏好应用与选择性恢复保持目标库授权。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::backup::bundle::restore::candidate_to_json;
use lumicraft_service::generative::{
    CredentialStore as _, GenerativeDraftInput, GenerativeOperation, GenerativeQueryOutcome,
    GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    MemoryCredentialStore,
};
use lumicraft_service::{EditorService, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-restore-{tag}-{}-{n}",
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

fn erase_input(width: u32, height: u32) -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation: GenerativeOperation::Erase,
        description: "remove the sign".to_string(),
        mask_png_base64: Some(mask_png_base64(width, height, &[(12, 16, 24, 20)])),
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

#[derive(Debug, Default)]
struct CountingTransport {
    submissions: AtomicU64,
    color: Mutex<[u8; 3]>,
}

impl CountingTransport {
    fn new(color: [u8; 3]) -> Arc<Self> {
        Arc::new(Self {
            submissions: AtomicU64::new(0),
            color: Mutex::new(color),
        })
    }
    fn calls(&self) -> u64 {
        self.submissions.load(Ordering::SeqCst)
    }
}

impl GenerativeTransport for CountingTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        let n = self.submissions.fetch_add(1, Ordering::SeqCst) + 1;
        let (w, h) = request
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .unwrap_or((64, 64));
        let color = *self.color.lock().unwrap();
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: solid_png(w, h, color),
            request_id: format!("req-{n}"),
        })
    }
    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        GenerativeQueryOutcome::Pending
    }
    fn download(&self, _url: &str) -> Result<Vec<u8>, lumicraft_service::ServiceError> {
        Err(lumicraft_service::ServiceError::Generative(
            "unexpected_download".to_string(),
        ))
    }
}

fn photo(path: &Path, base: [u8; 3]) -> PathBuf {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([
            base[0].wrapping_add((x * 3) as u8),
            base[1].wrapping_add((y * 3) as u8),
            base[2],
            255,
        ])
    });
    std::fs::write(path, encode_png(&image)).unwrap();
    path.to_path_buf()
}

fn wait_candidate(
    service: &EditorService,
    draft_id: u64,
) -> lumicraft_service::generative::GenerativeDraftView {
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

fn adopt_patch(service: &EditorService) {
    let view = service
        .generative_draft_prepare(erase_input(64, 64))
        .unwrap();
    let draft_id = view.draft_id;
    let token = service
        .generative_draft_view(draft_id)
        .unwrap()
        .confirmation_token
        .unwrap();
    service.generative_send_confirm(draft_id, token).unwrap();
    let ready = wait_candidate(service, draft_id);
    let ack = service.generative_candidate_present(draft_id).unwrap();
    let intent = SEQ.fetch_add(1, Ordering::SeqCst);
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let published = service
        .publish_viewport(
            intent,
            lumicraft_service::ViewportSignature {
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
            lumicraft_service::RenderTarget::Fit {
                width: 128,
                height: 128,
            },
            lumicraft_service::Observation::After,
            None,
            false,
            None,
            Some(ack.generation),
        )
        .unwrap();
    let task = match decision {
        lumicraft_service::PreviewDecision::Start(task)
        | lumicraft_service::PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).unwrap();
    let activation = service.generative_task_view().unwrap().unwrap().activation;
    let present = lumicraft_service::generative::GenerativeAdoptPresent {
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
    let _ = ready;
    assert!(matches!(
        service.flush_saves(Duration::from_secs(10)),
        SaveState::Saved { .. }
    ));
}

fn export_current_png(service: &EditorService, dir: &Path) -> RgbaImage {
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
    };
    let ws = service.workspace_snapshot().unwrap();
    let variant = service.variant_info();
    let req = BatchExportRequest {
        workspace_id: ws.id.clone(),
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: lumicraft_service::OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: dir.to_path_buf(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => {
            let done = service.export_drive(batch.id).unwrap();
            assert!(done.done);
            assert!(
                done.items
                    .iter()
                    .all(|item| matches!(item.state, BatchItemState::Published { .. })),
                "离线出片应发布成功"
            );
        }
        BatchStart::Busy => panic!("首个批次不该忙"),
    }
    let path = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "png"))
        .expect("应产出 PNG");
    image::open(path).unwrap().to_rgba8()
}

#[test]
fn same_process_restore_keeps_target_authorization_and_rejects_stale_confirm() {
    let root = dir("same-process");
    let src = photo(&root.join("source.png"), [60, 90, 120]);
    let local = photo(&root.join("local.png"), [30, 40, 50]);

    // 源机：开启服务、采用生成补片并发布完整备份（含服务键与密钥，包内剥离）。
    let data_a = root.join("data-a");
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    let store_a = Arc::new(MemoryCredentialStore::new());
    service_a.set_generative_credential_store(store_a.clone());
    let transport_a = CountingTransport::new([220, 40, 40]);
    service_a.set_generative_transport(transport_a.clone());
    service_a.attach_archive(&data_a.join("workspace")).unwrap();
    service_a.open_group(std::slice::from_ref(&src)).unwrap();
    service_a.generative_set_enabled(true).unwrap();
    let secret_a = format!("sk-proj-{}", "a".repeat(32));
    service_a.generative_set_credential(&secret_a).unwrap();
    adopt_patch(&service_a);
    assert_eq!(transport_a.calls(), 1);
    let bundle = root.join("backup.bundle");
    service_a
        .bundle_publish(
            &bundle,
            true,
            &BTreeMap::from([
                ("serviceEnabled".to_string(), "true".to_string()),
                ("apiKey".to_string(), secret_a.clone()),
                ("theme".to_string(), "dark".to_string()),
            ]),
        )
        .unwrap();
    assert!(
        !std::fs::read_to_string(bundle.join("preferences.json"))
            .unwrap()
            .contains("apiKey")
    );

    // 目标机（同一进程）：已有本机凭据与传输，并持有一个在途确认与已提交任务。
    let data_b = root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let store_b = Arc::new(MemoryCredentialStore::new());
    let secret_b = format!("sk-proj-{}", "b".repeat(32));
    store_b.save(&secret_b).unwrap();
    service_b.set_generative_credential_store(store_b.clone());
    let transport_b = CountingTransport::new([10, 210, 30]);
    service_b.set_generative_transport(transport_b.clone());
    service_b.attach_archive(&data_b.join("workspace")).unwrap();
    service_b.open_group(std::slice::from_ref(&local)).unwrap();
    service_b.generative_set_enabled(true).unwrap();
    let stale_view = service_b
        .generative_draft_prepare(erase_input(64, 64))
        .unwrap();
    let stale_draft_id = stale_view.draft_id;
    let stale_token = stale_view.confirmation_token.unwrap();
    service_b
        .generative_send_confirm(stale_draft_id, stale_token)
        .unwrap();
    let stale_ready = wait_candidate(&service_b, stale_draft_id);
    assert_eq!(transport_b.calls(), 1);

    // 正式恢复入口：预检 → 偏好应用（只应用外观组）→ 确认 → 同进程接入新库。
    let summary = service_b.bundle_precheck(&bundle).unwrap();
    let prefs_status = &summary.preferences_status;
    assert_eq!(prefs_status.status, "ready");
    let prefs_view = service_b
        .bundle_preferences_apply(
            &summary.ticket,
            &prefs_status.digest,
            &["appearance".into()],
        )
        .unwrap();
    assert_eq!(
        prefs_view
            .snapshot
            .values
            .get("lumicraft.theme")
            .map(String::as_str),
        Some("dark")
    );
    let restored_originals = root.join("restored-originals");
    service_b.close_archive().unwrap();
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&restored_originals),
        )
        .unwrap();
    let report = service_b.boot_and_attach(&data_b).unwrap();
    assert!(report.recovered);

    // 新库停用、目标机凭据保持不变、旧确认与迟到结果均不进入新库。
    let prefs = service_b.generative_preferences().unwrap();
    assert!(!prefs.enabled);
    assert!(prefs.configured);
    assert_eq!(store_b.secret().as_deref(), Some(secret_b.as_str()));
    assert_eq!(transport_b.calls(), 1, "启动与恢复不发起外部请求");
    assert!(
        service_b
            .generative_send_confirm(stale_draft_id, stale_token)
            .is_err(),
        "旧确认在替换后的档库中必须失效"
    );
    assert!(
        service_b.generative_draft_view(stale_draft_id).is_err(),
        "旧草稿与迟到候选不进入新库"
    );
    assert_ne!(stale_ready.status.phase, "");

    // 打开恢复的原片：已采用补片可离线出片，传输调用数不变。
    let restored_src = std::fs::read_dir(&restored_originals)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "png"))
        .expect("原片应已恢复");
    service_b
        .open_group(std::slice::from_ref(&restored_src))
        .unwrap();
    assert_eq!(
        service_b
            .document()
            .unwrap()
            .generative
            .as_ref()
            .map_or(0, |segment| segment.patches.len()),
        1
    );
    let preview = service_b.export_preview(true).unwrap();
    assert_eq!(preview.rgba[(22 * preview.width as usize + 20) * 4], 220);
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let exported = export_current_png(&service_b, &out);
    assert_eq!(
        exported.as_raw()[(22 * exported.width() as usize + 20) * 4],
        220
    );
    assert_eq!(transport_b.calls(), 1, "已采用结果离线出片不调用传输");

    // 重新启用后仍需逐次确认才发生传输。
    assert!(service_b.generative_set_enabled(true).unwrap().enabled);
    let view = service_b
        .generative_draft_prepare(erase_input(64, 64))
        .unwrap();
    let calls_before = transport_b.calls();
    assert_eq!(calls_before, 1, "准备不发送");
    service_b
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while transport_b.calls() == calls_before && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(transport_b.calls(), 2, "重新启用后仍需逐次确认发送");
    service_b.close_archive().unwrap();
    service_a.close_archive().unwrap();
    let _ = candidate_to_json(&summary);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn selective_restore_keeps_target_authorization_and_carries_no_service_state() {
    let root = dir("selective");
    let src = photo(&root.join("source.png"), [60, 90, 120]);
    let local = photo(&root.join("local.png"), [30, 40, 50]);

    let data_a = root.join("data-a");
    let service_a = EditorService::new();
    service_a.set_data_root(data_a.clone());
    let store_a = Arc::new(MemoryCredentialStore::new());
    service_a.set_generative_credential_store(store_a.clone());
    let transport_a = CountingTransport::new([220, 40, 40]);
    service_a.set_generative_transport(transport_a.clone());
    service_a.attach_archive(&data_a.join("workspace")).unwrap();
    service_a.open_group(std::slice::from_ref(&src)).unwrap();
    service_a.generative_set_enabled(true).unwrap();
    service_a
        .generative_set_credential(&format!("sk-proj-{}", "a".repeat(32)))
        .unwrap();
    adopt_patch(&service_a);
    let bundle = root.join("backup.bundle");
    service_a
        .bundle_publish_with_groups(&bundle, true, &[])
        .unwrap();

    let data_b = root.join("data-b");
    let service_b = EditorService::new();
    service_b.set_data_root(data_b.clone());
    let store_b = Arc::new(MemoryCredentialStore::new());
    let secret_b = format!("sk-proj-{}", "b".repeat(32));
    store_b.save(&secret_b).unwrap();
    service_b.set_generative_credential_store(store_b.clone());
    let transport_b = CountingTransport::new([10, 210, 30]);
    service_b.set_generative_transport(transport_b.clone());
    service_b.attach_archive(&data_b.join("workspace")).unwrap();
    service_b.open_group(std::slice::from_ref(&local)).unwrap();

    let candidate = service_b.selective_restore_open(&bundle, "bundle").unwrap();
    let catalog = service_b
        .selective_restore_catalog(Some(&candidate.candidate_id), "", 0, 100)
        .unwrap();
    assert!(
        !catalog
            .items
            .iter()
            .any(|item| item.item_kind == "generative_config"
                || item.item_kind == "generative_attempt"),
        "选择性恢复目录不得携带服务配置与尝试状态"
    );
    service_b.selective_restore_close(Some(&candidate.candidate_id));

    let prefs = service_b.generative_preferences().unwrap();
    assert!(!prefs.enabled);
    assert_eq!(store_b.secret().as_deref(), Some(secret_b.as_str()));
    assert_eq!(transport_b.calls(), 0);
    service_b.close_archive().unwrap();
    service_a.close_archive().unwrap();
    std::fs::remove_dir_all(&root).ok();
}
