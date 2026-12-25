//! V4-11 · 接纳状态机与幂等：同一次确认只持久接纳一次、未接纳后重试、
//! 工作线程启动失败后队列等待继续、接纳后冻结版本与晚到重名保护。

#![allow(clippy::doc_markdown, clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::archive::SourceBinding;
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OpenSource, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);
static INTENT: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v411-accept-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(w: u32, h: u32, seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([
            seed.wrapping_mul(3),
            u8::try_from(x).unwrap_or(0),
            u8::try_from(y).unwrap_or(0),
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn output_options() -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::KeepAlpha,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn next_intent() -> u64 {
    INTENT.fetch_add(1, Ordering::SeqCst)
}

struct Culling {
    service: EditorService,
    root: PathBuf,
    src: PathBuf,
    ws_id: String,
    binding: u64,
    ids: Vec<String>,
}

fn culling_setup(tag: &str) -> Culling {
    let root = temp_dir(tag);
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.png"), png(20, 12, 101)).unwrap();
    std::fs::write(src.join("b.png"), png(22, 14, 102)).unwrap();
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let opened = service
        .accept_browse(std::slice::from_ref(&src), OpenSource::Directory)
        .unwrap();
    let ws = &opened["workspace"];
    let ws_id = ws["workspaceId"].as_str().unwrap().to_string();
    let binding = ws["bindingGeneration"].as_u64().unwrap_or(0);
    let ids: Vec<String> = ws["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["photoId"].as_str().unwrap().to_string())
        .collect();
    Culling {
        service,
        root,
        src,
        ws_id,
        binding,
        ids,
    }
}

impl Culling {
    fn review(&self, out: &std::path::Path) -> (BatchExportRequest, u64) {
        let manifest = self
            .service
            .prepare_desktop_export_manifest(&ExportManifestRequest {
                workspace_id: self.ws_id.clone(),
                current_photo_id: String::new(),
                activation_id: 0,
                scope: ExportScope::Culling {
                    ordered_ids: self.ids.clone(),
                    binding_generation: self.binding,
                },
                intent: next_intent(),
            })
            .unwrap();
        let req = BatchExportRequest {
            workspace_id: self.ws_id.clone(),
            current_photo_id: String::new(),
            activation_id: 0,
            base_revision: 0,
            variant_id: None,
            base_revision_token: None,
            current_confirmation: None,
            target_variants: Vec::new(),
            scope: ExportScope::Culling {
                ordered_ids: self.ids.clone(),
                binding_generation: self.binding,
            },
            format: OutputFormat::Png,
            size: OutputSize::Original,
            target_dir: out.to_path_buf(),
            target_file: None,
            manifest_id: Some(manifest.manifest_id),
            naming: None,
            privacy: None,
        };
        let review = self
            .service
            .prepare_output_review(&req, &output_options(), None)
            .unwrap();
        let id = serde_json::to_value(&review).unwrap()["id"]
            .as_u64()
            .unwrap();
        (req, id)
    }
}

#[test]
fn duplicate_accept_is_idempotent_and_associated_with_durable_queue() {
    let setup = culling_setup("dup");
    let out = setup.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (req, id) = setup.review(&out);
    let (start, newly) = setup
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    assert!(newly);
    let BatchStart::Accepted(batch) = start else {
        panic!("首次接纳应成功");
    };
    let state = setup.service.export_accept_state(id).unwrap();
    assert_eq!(state.state, "accepted");
    assert_eq!(state.batch_id, Some(batch.id));
    assert!(state.queue_id.as_deref().is_some_and(|q| !q.is_empty()));

    // 同一次确认的重复请求：返回同一批次，不再持久接纳第二份队列。
    let (again, newly) = setup
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    assert!(!newly, "重复请求不重新接纳");
    let BatchStart::Accepted(same) = again else {
        panic!("重复请求应返回已接纳批次");
    };
    assert_eq!(same.id, batch.id);
    let queues = setup.service.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1, "只持久接纳一次");
    assert_eq!(queues[0].batch_id, state.queue_id.unwrap());
    // 旧的非幂等入口保持原语义：同一确认不能再次消费。
    assert!(setup.service.accept_output_review(&req, id).is_err());

    let done = setup.service.export_drive(batch.id).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. })),
        "{:?}",
        done.items
    );
    assert!(out.join("a.png").exists());
    assert!(out.join("b.png").exists());
    let _ = setup.service.close_archive();
}

#[test]
fn busy_accept_records_not_accepted_and_allows_retry() {
    let setup = culling_setup("busy");
    let out1 = setup.root.join("out1");
    let out2 = setup.root.join("out2");
    std::fs::create_dir_all(&out1).unwrap();
    std::fs::create_dir_all(&out2).unwrap();
    let (req1, id1) = setup.review(&out1);
    let (start1, newly) = setup
        .service
        .accept_output_review_tracked(&req1, id1, &[])
        .unwrap();
    assert!(newly);
    let BatchStart::Accepted(batch1) = start1 else {
        panic!("首批次应接纳");
    };
    // 首批仍占用批位时接纳第二批：明确未接纳，可稍后重试同一确认。
    let (req2, id2) = setup.review(&out2);
    let (start2, newly2) = setup
        .service
        .accept_output_review_tracked(&req2, id2, &[])
        .unwrap();
    assert!(!newly2);
    assert!(matches!(start2, BatchStart::Busy));
    assert_eq!(
        setup.service.export_accept_state(id2).unwrap().state,
        "notAccepted"
    );

    // 释放首批后同一确认可重试接纳。
    setup.service.export_stop(batch1.id);
    let _ = setup.service.export_drive(batch1.id).unwrap();
    let (retry, newly) = setup
        .service
        .accept_output_review_tracked(&req2, id2, &[])
        .unwrap();
    assert!(newly, "明确未接纳后重试成功");
    let BatchStart::Accepted(batch2) = retry else {
        panic!("重试应接纳");
    };
    assert_eq!(
        setup.service.export_accept_state(id2).unwrap().state,
        "accepted"
    );
    let done2 = setup.service.export_drive(batch2.id).unwrap();
    assert!(
        done2
            .items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. }))
    );
    assert!(out2.join("a.png").exists());
    let _ = setup.service.close_archive();
}

#[test]
fn thread_start_failure_releases_slot_and_queue_waits_for_continue() {
    let setup = culling_setup("unstarted");
    let out = setup.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (req, id) = setup.review(&out);
    let (start, newly) = setup
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    assert!(newly);
    let BatchStart::Accepted(batch) = start else {
        panic!("应可接纳");
    };
    // 模拟工作线程启动失败：释放内存槽位，已接纳队列保持未开工等待继续。
    setup.service.release_unstarted_export(batch.id);
    assert!(!setup.service.batch_busy(), "批位已释放");
    let state = setup.service.export_accept_state(id).unwrap();
    assert_eq!(state.state, "accepted", "持久接纳事实保留");
    let queues = setup.service.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert!(
        queues[0]
            .items
            .iter()
            .all(|item| item.state == lumicraft_service::archive::QueueItemState::Pending),
        "未开工队列全部待继续"
    );
    let continued = setup.service.export_continue(&queues[0].batch_id).unwrap();
    let done = setup.service.export_drive(continued).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. })),
        "{:?}",
        done.items
    );
    assert!(out.join("a.png").exists());
    assert!(out.join("b.png").exists());
    let _ = setup.service.close_archive();
}

#[test]
fn accepted_plan_freezes_versions_and_protects_late_target() {
    let setup = culling_setup("freeze");
    let out = setup.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (req, id) = setup.review(&out);
    let (start, _) = setup
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    let BatchStart::Accepted(batch) = start else {
        panic!("应可接纳");
    };
    let queues = setup.service.export_unfinished().unwrap();
    let queued_b = queues[0]
        .items
        .iter()
        .find(|item| item.photo_id == setup.ids[1])
        .unwrap()
        .revision_token
        .clone();
    assert_eq!(queued_b, None, "接纳时 b 为无档基线");

    // 提交后给 b 保存一个新版本（新修订/令牌）：冻结票不应改变。
    let path_b = setup.src.join("b.png").canonicalize().unwrap();
    let candidates = setup
        .service
        .prepare_photo_set_file_candidates(&[path_b.to_string_lossy().to_string()])
        .unwrap();
    let binding_b = SourceBinding::new(
        path_b.clone(),
        candidates["candidates"][0]["sha256"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    let document = lumicraft_core::EditDocument::baseline();
    let versions = lumicraft_core::ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "1".to_string(),
    };
    setup
        .service
        .archive()
        .unwrap()
        .save(&binding_b, 1, &document, &versions)
        .unwrap();

    // 提交后新增目标重名：原文件保护，b 行按冻结版本照常发布。
    std::fs::write(out.join("a.png"), b"late-target-sentinel").unwrap();
    let done = setup.service.export_drive(batch.id).unwrap();
    let item_a = done
        .items
        .iter()
        .find(|item| item.photo_id == setup.ids[0])
        .unwrap();
    let item_b = done
        .items
        .iter()
        .find(|item| item.photo_id == setup.ids[1])
        .unwrap();
    assert!(
        matches!(item_a.state, BatchItemState::Failed { .. }),
        "新增重名由该行失败"
    );
    assert!(matches!(item_b.state, BatchItemState::Published { .. }));
    assert_eq!(
        std::fs::read(out.join("a.png")).unwrap(),
        b"late-target-sentinel",
        "既有文件保持原样"
    );
    assert!(out.join("b.png").exists());
    let _ = setup.service.close_archive();
}
