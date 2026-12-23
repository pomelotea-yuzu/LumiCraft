//! C13-04：批导在办／终态重试只使用原票冻结的 LUT 绑定。
//!
//! 在办重试保持原快照与计划身份；终态重试只有核验等价内容和原身份才可执行，
//! 不符时保留原回执与重试资格，不发布去掉 LUT 或换成错误强度的成片。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::needless_borrow
)]

use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{LOCAL_LUT_INTERPRETATION, LocalLutRef};
use lumicraft_service::EditorService;
use lumicraft_service::OutputFormat;
use lumicraft_service::batch_export::{BatchExportRequest, OutputSize};
use lumicraft_service::batch_export::{BatchItemState, BatchStart, ExportScope};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-c13-retry-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn png() -> Vec<u8> {
    let image = RgbaImage::from_fn(8, 8, |x, y| {
        image::Rgba([20 + x as u8 * 6, 30 + y as u8 * 8, 40 + x as u8, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn cube(boost: f32) -> String {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                let _ = writeln!(text, "{} {} {}", r as f32 * boost, g, b);
            }
        }
    }
    text
}

fn import(service: &EditorService, dir: &Path, boost: f32) -> LocalLutRef {
    let path = dir.join(format!("look-{boost}.cube"));
    fs::write(&path, cube(boost)).unwrap();
    let out = service
        .lut_library()
        .unwrap()
        .import(&path, format!("look-{boost}"))
        .unwrap();
    LocalLutRef::new(out.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 80).unwrap()
}

fn request(service: &EditorService, out: &Path) -> BatchExportRequest {
    let ws = service.workspace_snapshot().unwrap();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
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

fn group(dir: &Path, out: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&[dir.join("a.png")]).unwrap();
    let reference = import(&service, &dir.join("workspace"), 0.6);
    service.apply_lut_patch(&reference).unwrap();
    let _ = out;
    service
}

#[test]
fn in_flight_retry_keeps_frozen_lut_and_plan() {
    let dir = dir("inflight");
    let blocked = dir.join("blocked");
    fs::create_dir_all(&blocked).unwrap();
    fs::write(dir.join("a.png"), png()).unwrap();
    fs::write(blocked.join("a.png"), b"occupied").unwrap();
    let service = group(&dir, &blocked);

    let batch = match service.export_begin(&request(&service, &blocked)).unwrap() {
        BatchStart::Accepted(b) => b,
        BatchStart::Busy => panic!("不该忙"),
    };
    let photo_id = batch.items[0].photo_id.clone();
    // 接纳即冻结：在派工前读回票内 LUT 引用与计划身份。
    let frozen = service.export_ticket_frozen_for_test(&photo_id).unwrap();
    assert!(frozen.0.is_some(), "票必须冻结 LUT 引用");

    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Failed {
            retryable: true,
            ..
        }
    ));

    // 在办重试：换目标目录，仍用原票的快照与绑定。
    let alternate = dir.join("alternate");
    fs::create_dir_all(&alternate).unwrap();
    service
        .export_retry(batch.id, &photo_id, Some(&alternate), None)
        .unwrap();
    let after = service.export_ticket_frozen_for_test(&photo_id).unwrap();
    assert_eq!(after, frozen, "在办重试不得换绑定或计划身份");
}

#[test]
fn terminal_retry_rejects_non_equivalent_lut_binding() {
    let dir = dir("terminal");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(dir.join("a.png"), png()).unwrap();
    let service = group(&dir, &out);
    fs::write(out.join("a.png"), b"occupied").unwrap();
    let batch = match service.export_begin(&request(&service, &out)).unwrap() {
        BatchStart::Accepted(b) => b,
        BatchStart::Busy => panic!("不该忙"),
    };
    let photo_id = batch.items[0].photo_id.clone();
    let frozen = service.export_ticket_frozen_for_test(&photo_id).unwrap();
    assert!(frozen.0.is_some());

    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Failed {
            retryable: true,
            ..
        }
    ));
    // 终态票保留原冻结引用与计划身份。
    let retired = service.retired_ticket_frozen_for_test(&photo_id).unwrap();
    assert_eq!(retired, frozen);

    // LUT 对象被换成异内容：终态重试重新准备时核验失败，回执与资格保留。
    let asset = service
        .archive()
        .unwrap()
        .lut_asset_by_content(
            &frozen.0.as_ref().unwrap().content_sha256,
            LOCAL_LUT_INTERPRETATION,
        )
        .unwrap()
        .unwrap();
    let object = service
        .archive()
        .unwrap()
        .db_path()
        .parent()
        .unwrap()
        .join(&asset.location);
    fs::write(&object, b"tampered").unwrap();
    let alternate = dir.join("alternate");
    fs::create_dir_all(&alternate).unwrap();
    let retry = service.export_retry(batch.id, &photo_id, Some(&alternate), None);
    assert!(
        retry.is_err(),
        "终态重试必须因内容/身份不符或批次失效而拒绝: {:?}",
        retry.err().map(|e| e.stable_code())
    );
    assert_eq!(
        service.retired_ticket_frozen_for_test(&photo_id).unwrap(),
        frozen,
        "失败的重试不得改动原票"
    );
    assert!(!alternate.join("a.png").exists(), "不发布替代成片");
}
