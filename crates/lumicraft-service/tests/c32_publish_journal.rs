//! C32-03：正式发布路径写出可核对的本机记录，正常结案不留待核对项。
//! 只验证发布记录与既有出片链的接线；进程中断子进程验证与真机 GUI 另记。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_core::RenderTarget;
use lumicraft_io::{PublishIntent, PublishJournal, PublishSettlement};
use lumicraft_service::{
    EditorService, OutputFormat, ParamValue, PreviewDecision, PreviewEvent, ViewportSignature,
    batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize},
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c32-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ramp_png(w: u32, h: u32) -> Vec<u8> {
    let mut image = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            image.put_pixel(
                x,
                y,
                image::Rgba([(x % 251) as u8, (y % 229) as u8, ((x + y) % 241) as u8, 255]),
            );
        }
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn service_group(dir: &Path, workspace: &Path, bytes: &[u8]) -> EditorService {
    std::fs::write(dir.join("sample.png"), bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(workspace).unwrap();
    let dirs = [dir.to_path_buf()];
    service.open_group(&dirs).unwrap();
    service
}

fn export_current(service: &EditorService, out: &Path) {
    let ws = service.workspace_snapshot().unwrap();
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: None,
        base_revision_token: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&req).unwrap() else {
        panic!("导出应被接纳");
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
}

#[test]
fn formal_export_settles_publish_record_and_leaves_nothing_unsettled() {
    let dir = temp_dir("src");
    let workspace = temp_dir("ws");
    let out = temp_dir("out");
    let service = service_group(&dir, &workspace, &ramp_png(300, 200));
    export_current(&service, &out);

    let journal = service.publish_journal().expect("存档接入后可取发布记录");
    // 正常发布全部结案：没有待核对项。
    let unsettled = journal.unsettled();
    assert_eq!(unsettled.len(), 0, "正常出片不应留下待核对记录");

    // 成片存在且可读：发布事实成立。
    let published = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .find(|e| e.path().extension().is_some_and(|x| x == "png"))
        .expect("PNG 成片")
        .path();
    assert!(published.exists());

    // 重开同一数据根：先释放原写入者（单写所有权），记录仍可读。
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    let reopened_journal = reopened.publish_journal().unwrap();
    assert_eq!(
        reopened_journal.unsettled().len(),
        0,
        "重开后正常发布仍无待核对项"
    );
}

#[test]
fn unsettled_intent_survives_reopen_and_is_read_only() {
    let workspace = temp_dir("ws-unsettled");
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    let journal = service.publish_journal().unwrap();

    let target = workspace.join("pending.png");
    std::fs::write(&target, b"pending-image").unwrap();
    let digest = PublishJournal::digest_of(&target).unwrap();
    let intent = PublishIntent {
        key: service.next_publish_key(),
        target: target.clone(),
        staging_name: "pending.stage".into(),
        digest_hex: digest,
        bytes: std::fs::metadata(&target).unwrap().len(),
    };
    journal.mark_in_flight(&intent.key).unwrap();
    journal.begin(&intent).unwrap();

    // 发布者在途：只显示正在落定，不开放核对。
    let during = journal.unsettled();
    assert_eq!(during.len(), 1);
    assert!(during[0].in_flight);
    assert_eq!(service.unsettled_publishes().unwrap().len(), 1);

    // 发布者真实退出（清在途标记）后仍未结案：显示待核对。
    journal.clear_in_flight(&intent.key);
    service.close_archive().unwrap(); // 释放单写所有权后重开。
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    let after = reopened.unsettled_publishes().unwrap();
    assert_eq!(after.len(), 1);
    assert!(!after[0].in_flight, "发布者退出后才可核对");

    // 只读核对：目标存在且内容一致可证；核对本身不改目标、不结案。
    assert!(
        reopened
            .publish_journal()
            .unwrap()
            .verify_target(&after[0].intent)
    );
    assert_eq!(
        reopened.unsettled_publishes().unwrap().len(),
        1,
        "核对不自动结案"
    );
    assert!(target.exists(), "核对不改目标");

    // 服务端主动结案为已发布（模拟核对成功后的幂等补写）。
    let journal2 = reopened.publish_journal().unwrap();
    journal2
        .settle(&intent.key, &PublishSettlement::Published)
        .unwrap();
    assert_eq!(reopened.unsettled_publishes().unwrap().len(), 0);
    assert_eq!(
        journal2.terminal(&intent.key),
        Some(PublishSettlement::Published)
    );
}

#[test]
fn preview_still_works_after_publish_record_wiring() {
    // 回归：发布记录接线没有破坏预览与确认闭环。
    let dir = temp_dir("preview");
    let workspace = temp_dir("ws-preview");
    let service = service_group(&dir, &workspace, &ramp_png(120, 90));
    let viewport = ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    };
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    let task = match service
        .request_preview(
            1,
            viewport,
            RenderTarget::Fit {
                width: 64,
                height: 48,
            },
        )
        .unwrap()
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).unwrap();
    let done = service.complete_preview(task.token, Ok(frame));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );
}
