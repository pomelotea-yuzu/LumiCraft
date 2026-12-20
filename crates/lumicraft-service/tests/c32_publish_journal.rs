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
    EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue, PreviewDecision,
    PreviewEvent, ViewportSignature,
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
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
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
        digest_kind: lumicraft_io::publish_journal::DigestKind::Limited,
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

// ---- T12：正式发布路径的子进程中断与重启核对 ----

/// 子进程专用：走正式出片路径，在 `publish_recorded` 的钩子点由环境变量触发 abort。
/// 父进程用 `kill -9` 之外的 abort 模拟在链接前/链接后崩溃；目录从环境变量传入。
#[test]
fn c32_crash_child_export() {
    if std::env::var("LUMICRAFT_C32_CHILD").as_deref() != Ok("1") {
        return;
    }
    let src = PathBuf::from(std::env::var("LUMICRAFT_C32_CHILD_SRC").unwrap());
    let workspace = PathBuf::from(std::env::var("LUMICRAFT_C32_CHILD_WS").unwrap());
    let out = PathBuf::from(std::env::var("LUMICRAFT_C32_CHILD_OUT").unwrap());
    let service = service_group(&src, &workspace, &ramp_png(300, 200));
    // 单张同步导出：run_export 在调用线程内走到 publish_recorded 的钩子点，
    // abort 会让整个进程在链接前/链接后立刻终止，留下持久意图。
    let snapshot = service.committed().unwrap();
    let spec = ExportSpec {
        snapshot,
        format: OutputFormat::Png,
        target: out.join("crash.png"),
        encode: None,
    };
    let ExportStart::Accepted(task) = service.submit_export(spec).unwrap() else {
        panic!("子进程导出应被接纳");
    };
    let _ = service.run_export(task.id);
    // 若钩子点未命中，正常结束（父测试会断言崩溃模式）。
}

fn run_crash_child(
    point: &str,
    src: &Path,
    workspace: &Path,
    out: &Path,
) -> std::process::ExitStatus {
    let exe = std::env::current_exe().unwrap();
    std::process::Command::new(exe)
        .arg("--exact")
        .arg("c32_crash_child_export")
        .env("LUMICRAFT_C32_CHILD", "1")
        .env("LUMICRAFT_C32_CRASH_POINT", point)
        .env("LUMICRAFT_C32_CHILD_SRC", src.as_os_str())
        .env("LUMICRAFT_C32_CHILD_WS", workspace.as_os_str())
        .env("LUMICRAFT_C32_CHILD_OUT", out.as_os_str())
        .status()
        .unwrap()
}

#[test]
fn crash_after_intent_reopen_shows_settling_then_reviewable() {
    let src = temp_dir("crash-src-a");
    let workspace = temp_dir("crash-ws-a");
    let out = temp_dir("crash-out-a");
    let status = run_crash_child("after_intent", &src, &workspace, &out);
    assert!(!status.success(), "子进程应在意图后崩溃");

    // 重开：意图已落、无终态。崩溃时 PID 已死，发布者不存活，可核对。
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    let items = reopened.unsettled_publishes().unwrap();
    assert_eq!(items.len(), 1, "崩溃后留下一条未闭环意图");
    assert!(!items[0].in_flight, "发布者已死，不应停在正在落定");
    // 核对：目标还没链接，不可证 → 保持待核对。
    let view = reopened.reconcile_publishes().unwrap();
    assert_eq!(view.len(), 1);
    assert_eq!(view[0].status, "needs_review");
    reopened.close_archive().unwrap();
}

#[test]
fn crash_after_link_reopen_reconciles_to_published() {
    let src = temp_dir("crash-src-b");
    let workspace = temp_dir("crash-ws-b");
    let out = temp_dir("crash-out-b");
    let status = run_crash_child("after_link_ok", &src, &workspace, &out);
    assert!(!status.success(), "子进程应在链接后、回执前崩溃");

    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    // 链接已成功：成片存在，只读核对可证 → 补回执，结案为已发布。
    let view = reopened.reconcile_publishes().unwrap();
    assert_eq!(view.len(), 1, "崩溃后有一条未闭环意图");
    assert_eq!(view[0].status, "published", "可证目标应补回执为已发布");
    assert_eq!(
        reopened.unsettled_publishes().unwrap().len(),
        0,
        "结案后无待核对"
    );
    // 重复核对不降级。
    let again = reopened.reconcile_publishes().unwrap();
    assert!(again.is_empty(), "结案后无未闭环项");
    reopened.close_archive().unwrap();
}

#[test]
fn v310_full_digest_detects_same_size_tail_change() {
    // 构造一个大于限长窗口（1 MiB）的文件，只在尾部之外改动一个字节，
    // 限长摘要看不出差异，全摘要必须能识别。
    let root = temp_dir("tail");
    let target = root.join("out.bin");
    let mut bytes = vec![0x11u8; 1024 * 1024 + 64];
    std::fs::write(&target, &bytes).unwrap();
    let limited = PublishJournal::digest_of(&target).unwrap();
    let full = lumicraft_io::publish_journal::digest_of_kind(
        &target,
        lumicraft_io::publish_journal::DigestKind::Full,
    )
    .unwrap();
    assert_ne!(limited, full, "本夹具两种摘要应不同");

    // 改动只在 VERIFY_LIMIT 之后：长度不变、限长摘要不变。
    bytes[1024 * 1024 + 32] = 0x22;
    std::fs::write(&target, &bytes).unwrap();
    assert_eq!(
        PublishJournal::digest_of(&target).unwrap(),
        limited,
        "限长摘要看不到尾部变化"
    );
    assert_ne!(
        lumicraft_io::publish_journal::digest_of_kind(
            &target,
            lumicraft_io::publish_journal::DigestKind::Full,
        )
        .unwrap(),
        full,
        "全摘要应识别尾部变化"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn v310_full_digest_intent_roundtrip_and_verify() {
    let root = temp_dir("verify-full");
    let ws = root.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    let journal = service.publish_journal().unwrap();

    let target = ws.join("published.png");
    let bytes = {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(32, 24)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };
    std::fs::write(&target, &bytes).unwrap();
    let digest = lumicraft_io::publish_journal::digest_of_kind(
        &target,
        lumicraft_io::publish_journal::DigestKind::Full,
    )
    .unwrap();
    let intent = PublishIntent {
        key: service.next_publish_key(),
        target: target.clone(),
        staging_name: "published.stage".into(),
        digest_hex: digest,
        bytes: bytes.len() as u64,
        digest_kind: lumicraft_io::publish_journal::DigestKind::Full,
    };
    journal.begin(&intent).unwrap();
    assert!(journal.verify_target(&intent), "原文应可核对");

    // 同大小但内容变化：全摘要核对失败。
    let mut modified = bytes.clone();
    let last = modified.len() - 1;
    modified[last] ^= 0xFF;
    std::fs::write(&target, &modified).unwrap();
    assert!(!journal.verify_target(&intent), "同大小改动应被全摘要拒绝");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
