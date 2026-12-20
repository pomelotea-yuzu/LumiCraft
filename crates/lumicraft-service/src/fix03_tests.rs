//! FIX03 · 有界相位握手：单张发布前取消、冻结执行中停止、发布成功后停止。
//! 探针只在 `#[cfg(test)]` 存在，等待有超时；不改生产取消点或截止语义。

use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use super::*;
use crate::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use crate::export_probe::{ExportProbe, ExportProbePoint};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn workspace(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix03-phase-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn zlib(raw: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).expect("zlib");
    encoder.finish().expect("zlib finish")
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut hash = 0xFFFF_FFFFu32;
    for byte in tag.iter().chain(body.iter()) {
        hash ^= u32::from(*byte);
        for _ in 0..8 {
            hash = (hash >> 1) ^ (0xEDB8_8320 & (hash & 1).wrapping_neg());
        }
    }
    !hash
}

#[allow(clippy::cast_possible_truncation, reason = "归一化码值恒在 0..=255")]
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0u8);
        for x in 0..width {
            raw.extend_from_slice(&[
                (x * 255 / width.max(1)) as u8,
                (y * 255 / height.max(1)) as u8,
                96,
                255,
            ]);
        }
    }
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &zlib(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let len = u32::try_from(body.len()).expect("fixture");
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

#[test]
fn fix03_02_single_cancel_before_publish_leaves_no_file() {
    let dir = workspace("single-cancel");
    let shot = dir.join("shot.png");
    let target = dir.join("out.png");
    std::fs::write(&shot, png(48, 32)).expect("png");
    let service = Arc::new(EditorService::new());
    service.open(&shot).expect("open");
    let snapshot = service.committed().expect("committed");
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .expect("submit")
    else {
        panic!("单张应被接纳");
    };
    let probe = Arc::new(ExportProbe::new([ExportProbePoint::SingleBeforePublish]));
    service
        .install_export_probe_for_test(Arc::clone(&probe))
        .expect("install probe");
    let runner = {
        let service = Arc::clone(&service);
        thread::spawn(move || service.run_export(task.id))
    };
    assert!(
        probe.await_arrival(ExportProbePoint::SingleBeforePublish),
        "必须停在发布前"
    );
    assert_eq!(service.cancel_export(task.id), CancelOutcome::Pending);
    probe.release(ExportProbePoint::SingleBeforePublish);
    let result = runner.join().expect("thread").expect_err("取消应失败");
    assert!(matches!(result, ServiceError::Cancelled(_)), "{result:?}");
    assert!(!target.exists(), "取消后不得留下成片");
    assert_eq!(service.cancel_export(task.id), CancelOutcome::Unknown);
}

fn frozen_service(dir: &std::path::Path, shot: &std::path::Path) -> Arc<EditorService> {
    let service = Arc::new(EditorService::new());
    service
        .attach_archive(&dir.join("workspace"))
        .expect("archive");
    service
        .open_group(std::slice::from_ref(&dir.to_path_buf()))
        .expect("open group");
    let _ = shot;
    service
}

fn frozen_request(service: &EditorService, out: &std::path::Path) -> BatchExportRequest {
    let ws = service.workspace_snapshot().expect("workspace");
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().expect("current"),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    }
}

#[test]
fn fix03_02_stop_observed_during_frozen_execution_is_cancelled() {
    let dir = workspace("frozen-cancel");
    let shot = dir.join("shot.png");
    let out = dir.join("out");
    std::fs::write(&shot, png(48, 32)).expect("png");
    std::fs::create_dir_all(&out).expect("out");
    let service = frozen_service(&dir, &shot);
    let BatchStart::Accepted(batch) = service
        .export_begin(&frozen_request(&service, &out))
        .expect("begin")
    else {
        panic!("批项应被接纳");
    };
    let probe = Arc::new(ExportProbe::new([
        ExportProbePoint::FrozenBeforeFinalCancel,
    ]));
    service
        .install_export_probe_for_test(Arc::clone(&probe))
        .expect("install probe");
    let driver = {
        let service = Arc::clone(&service);
        thread::spawn(move || service.export_drive(batch.id))
    };
    assert!(
        probe.await_arrival(ExportProbePoint::FrozenBeforeFinalCancel),
        "必须停在末次检查前"
    );
    assert!(service.export_stop(batch.id), "停止请求应被接受");
    probe.release(ExportProbePoint::FrozenBeforeFinalCancel);
    let done = driver.join().expect("thread").expect("drive");
    assert!(
        matches!(
            done.items[0].state,
            batch_export::BatchItemState::Cancelled { .. }
        ),
        "执行确实观察到停止才记 Cancelled: {:?}",
        done.items[0].state
    );
    assert_eq!(
        std::fs::read_dir(&out).expect("out").count(),
        0,
        "不得发布成片"
    );
}

#[test]
fn fix03_02_stop_after_frozen_success_still_records_published() {
    let dir = workspace("frozen-late-stop");
    let shot = dir.join("shot.png");
    let out = dir.join("out");
    std::fs::write(&shot, png(48, 32)).expect("png");
    std::fs::create_dir_all(&out).expect("out");
    let service = frozen_service(&dir, &shot);
    let BatchStart::Accepted(batch) = service
        .export_begin(&frozen_request(&service, &out))
        .expect("begin")
    else {
        panic!("批项应被接纳");
    };
    let probe = Arc::new(ExportProbe::new([ExportProbePoint::FrozenAfterSuccess]));
    service
        .install_export_probe_for_test(Arc::clone(&probe))
        .expect("install probe");
    let driver = {
        let service = Arc::clone(&service);
        thread::spawn(move || service.export_drive(batch.id))
    };
    assert!(
        probe.await_arrival(ExportProbePoint::FrozenAfterSuccess),
        "必须停在成功返回后"
    );
    assert!(service.export_stop(batch.id), "迟到停止仍被接受");
    probe.release(ExportProbePoint::FrozenAfterSuccess);
    let done = driver.join().expect("thread").expect("drive");
    assert!(
        matches!(
            done.items[0].state,
            batch_export::BatchItemState::Published { .. }
        ),
        "发布已完成，停止不能回滚: {:?}",
        done.items[0].state
    );
    assert_eq!(std::fs::read_dir(&out).expect("out").count(), 1);
}
