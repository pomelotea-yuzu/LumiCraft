//! V4-11 · 任务视图：有序结果、预检跳过/失败/未执行区分、发布位置动作、
//! 停止后继续与换目录重试核对。

#![allow(clippy::doc_markdown, clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OpenSource, OutputFormat, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);
static INTENT: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v411-task-{tag}-{}-{n}",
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

struct Fixture {
    service: EditorService,
    root: PathBuf,
    src: PathBuf,
    ws_id: String,
    binding: u64,
    ids: Vec<String>,
}

fn fixture(tag: &str) -> Fixture {
    let root = temp_dir(tag);
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.png"), png(20, 12, 121)).unwrap();
    std::fs::write(src.join("b.png"), png(22, 14, 122)).unwrap();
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
    Fixture {
        service,
        root,
        src,
        ws_id,
        binding,
        ids,
    }
}

impl Fixture {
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
fn task_view_reports_active_done_locations_and_expired() {
    let f = fixture("loc");
    let out = f.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (req, id) = f.review(&out);
    let (start, _) = f
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    let BatchStart::Accepted(batch) = start else {
        panic!("应可接纳");
    };
    let active = f.service.export_task_view(Some(batch.id), None);
    assert_eq!(active.state, "active");
    assert!(!active.done);
    assert_eq!(active.total, 2);
    assert_eq!(active.published, 0);
    assert_eq!(active.rows.len(), 2);
    assert_eq!(active.rows[0].row_key, f.ids[0]);
    assert_eq!(active.rows[0].status, "pending");
    assert!(
        active.rows[0]
            .planned_path
            .as_deref()
            .is_some_and(|path| path.ends_with("a.png"))
    );
    let done = f.service.export_drive(batch.id).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. }))
    );
    let view = f.service.export_task_view(Some(batch.id), None);
    assert_eq!(view.state, "done");
    assert!(view.done);
    assert_eq!(view.published, 2);
    assert_eq!(view.rows[0].status, "published");
    let path = f
        .service
        .export_row_location(Some(batch.id), None, &f.ids[0])
        .unwrap();
    assert_eq!(path, out.join("a.png"));
    assert!(view.rows[0].location_confirmed);
    // 文件移动后定位给出明确原因。
    std::fs::rename(out.join("a.png"), f.root.join("moved-a.png")).unwrap();
    let error = f
        .service
        .export_row_location(Some(batch.id), None, &f.ids[0])
        .unwrap_err();
    assert!(matches!(
        error,
        ServiceError::Fault("export.reveal.missing")
    ));
    // 超出可查范围提示结果已过期。
    let expired = f.service.export_task_view(Some(999_999), None);
    assert!(expired.expired);
    assert_eq!(expired.state, "expired");
    assert!(matches!(
        f.service
            .export_row_location(Some(999_999), None, &f.ids[0]),
        Err(ServiceError::Fault("export.reveal.expired"))
    ));
    let _ = f.service.close_archive();
}

#[test]
fn task_view_distinguishes_preflight_skipped_and_not_run_with_continue() {
    let f = fixture("skip");
    let out = f.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("a.png"), b"existing").unwrap();
    let (req, id) = f.review(&out);
    let (start, _) = f
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    let BatchStart::Accepted(batch) = start else {
        panic!("应可接纳");
    };
    let done = f.service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Skipped { .. }
    ));
    assert!(matches!(
        done.items[1].state,
        BatchItemState::Published { .. }
    ));
    let view = f.service.export_task_view(Some(batch.id), None);
    assert_eq!(view.skipped, 1, "预检跳过与运行失败区分");
    assert_eq!(view.failed, 0);
    assert_eq!(view.published, 1);
    assert_eq!(view.rows[0].status, "skipped");
    assert_eq!(view.rows[0].reason.as_deref(), Some("export.target_exists"));
    assert!(
        view.rows[0]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("另发新导出"))
    );
    assert_eq!(std::fs::read(out.join("a.png")).unwrap(), b"existing");

    // 另一批次：停止后未执行行进入持久队列，可按队列定位并继续完成。
    let out2 = f.root.join("out2");
    std::fs::create_dir_all(&out2).unwrap();
    let (req2, id2) = f.review(&out2);
    let (start2, _) = f
        .service
        .accept_output_review_tracked(&req2, id2, &[])
        .unwrap();
    let BatchStart::Accepted(batch2) = start2 else {
        panic!("应可接纳");
    };
    f.service.export_stop(batch2.id);
    let done2 = f.service.export_drive(batch2.id).unwrap();
    assert!(
        done2
            .items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::NotRun))
    );
    let stopped = f.service.export_task_view(Some(batch2.id), None);
    assert_eq!(stopped.state, "stopped");
    assert!(stopped.can_continue);
    assert!(stopped.rows.iter().all(|row| row.status == "notRun"));
    assert!(
        stopped.rows[0]
            .note
            .as_deref()
            .is_some_and(|note| note.contains("继续"))
    );
    let queue_id = stopped.queue_id.clone().unwrap();
    let durable = f.service.export_task_view(None, Some(&queue_id));
    assert_eq!(durable.state, "durable");
    assert_eq!(durable.published, 0);
    assert!(
        durable
            .rows
            .iter()
            .all(|row| row.status == "notRun" && row.resumable)
    );
    assert!(durable.can_continue);

    // 继续派工后仍可用原队列身份定位结果与发布位置。
    let resumed = f.service.export_continue(&queue_id).unwrap();
    let done3 = f.service.export_drive(resumed).unwrap();
    assert!(
        done3
            .items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. }))
    );
    let after = f.service.export_task_view(None, Some(&queue_id));
    assert_eq!(after.published, 2, "继续后仍可用原队列身份定位");
    assert_eq!(after.queue_id.as_deref(), Some(queue_id.as_str()));
    let located = f
        .service
        .export_row_location(None, Some(&queue_id), &f.ids[1])
        .unwrap();
    assert_eq!(located, out2.join("b.png"));
    let _ = f.service.close_archive();
}

#[test]
fn failed_row_retry_checks_target_and_preserves_planned_name() {
    let f = fixture("retry");
    let out = f.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (req, id) = f.review(&out);
    let (start, _) = f
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    let BatchStart::Accepted(batch) = start else {
        panic!("应可接纳");
    };
    // 接纳后新增目标重名：a 行失败，b 行发布。
    std::fs::write(out.join("a.png"), b"sentinel-a").unwrap();
    let done = f.service.export_drive(batch.id).unwrap();
    assert!(matches!(done.items[0].state, BatchItemState::Failed { .. }));
    assert!(matches!(
        done.items[1].state,
        BatchItemState::Published { .. }
    ));
    let view = f.service.export_task_view(Some(batch.id), None);
    assert_eq!(view.failed, 1);
    let failed = &view.rows[0];
    assert_eq!(failed.status, "failed");
    assert!(failed.retryable, "重名失败可换目录重试");
    assert!(failed.attempt.is_some());
    let planned_name = failed.file_name.clone().unwrap();

    // 换目录先核对实际路径、文件名与冲突。
    let other = f.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let ready = f
        .service
        .export_retry_target_check(batch.id, &f.ids[0], &other)
        .unwrap();
    assert_eq!(ready["fileName"], planned_name.as_str());
    assert_eq!(ready["exists"], false);
    assert_eq!(ready["ready"], true);
    std::fs::write(other.join(&planned_name), b"existing-other").unwrap();
    let conflict = f
        .service
        .export_retry_target_check(batch.id, &f.ids[0], &other)
        .unwrap();
    assert_eq!(conflict["exists"], true);
    assert_eq!(conflict["ready"], false);
    std::fs::remove_file(other.join(&planned_name)).unwrap();

    // 原票重试沿用冻结编号与规格，只换目录；原位置同名文件保持原样。
    f.service
        .export_retry(batch.id, &f.ids[0], Some(&other), failed.attempt)
        .unwrap();
    let done_retry = f.service.export_drive(batch.id).unwrap();
    let retried = done_retry
        .items
        .iter()
        .find(|item| item.identity() == f.ids[0])
        .unwrap();
    assert!(matches!(retried.state, BatchItemState::Published { .. }));
    assert!(other.join(&planned_name).exists(), "新目录写出同名成片");
    assert_eq!(std::fs::read(out.join("a.png")).unwrap(), b"sentinel-a");
    let after = f.service.export_task_view(Some(batch.id), None);
    let row = after
        .rows
        .iter()
        .find(|row| row.row_key == f.ids[0])
        .unwrap();
    assert_eq!(row.status, "published");
    assert!(
        row.published_path
            .as_deref()
            .is_some_and(|path| path.ends_with(&planned_name)),
        "换目录重试后行定位到新实际位置"
    );
    let _ = f.service.close_archive();
}

#[test]
fn durable_queue_marks_offline_input_not_resumable() {
    let f = fixture("offline");
    let out = f.root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let (req, id) = f.review(&out);
    let (start, _) = f
        .service
        .accept_output_review_tracked(&req, id, &[])
        .unwrap();
    let BatchStart::Accepted(batch) = start else {
        panic!("应可接纳");
    };
    let queue_id = f.service.export_accept_state(id).unwrap().queue_id.unwrap();
    // 模拟工作线程未启动即中断：队列保持未开工，随后重开。
    f.service.release_unstarted_export(batch.id);
    let _ = f.service.close_archive();
    drop(f.service);
    std::fs::remove_file(f.src.join("b.png")).unwrap();
    let reopened = EditorService::new();
    reopened
        .attach_archive(&f.root.join("data").join("workspace"))
        .unwrap();
    let view = reopened.export_task_view(None, Some(&queue_id));
    assert_eq!(view.state, "durable");
    let offline = view
        .rows
        .iter()
        .find(|row| row.photo_id == f.ids[1])
        .unwrap();
    assert_eq!(offline.status, "pending");
    assert!(!offline.resumable);
    assert!(
        offline
            .note
            .as_deref()
            .is_some_and(|note| note.contains("离线"))
    );
    let available = view
        .rows
        .iter()
        .find(|row| row.photo_id == f.ids[0])
        .unwrap();
    assert!(available.resumable);
    assert!(view.can_continue, "队列中仍有可继续行");
    let _ = reopened.close_archive();
}
