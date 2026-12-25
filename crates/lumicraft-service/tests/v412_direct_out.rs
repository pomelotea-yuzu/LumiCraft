//! V4-12/2 · 临时「看直出」：服务按当前工作区、已确认配对与两侧文件绑定解析输入。
//!
//! 真 RAW 与同拍 JPEG 依赖本机 `datasets/proto-photos/_DSC3073.NEF` 与 `_DSC3073.JPG`，
//! 按仓库惯例标 `#[ignore]`：门禁不跑，本机用
//! `cargo test -p lumicraft-service --test v412_direct_out -- --ignored` 取证。

#![cfg(target_os = "macos")]
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "真机诊断测试，panic 即取证失败"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::RenderTarget;
use lumicraft_service::archive::SharedFlag;
use lumicraft_service::curation_flow::{MarkRequest, MarkRequestItem};
use lumicraft_service::{
    DisplayTarget, EditorService, ExportSpec, ExportStart, Observation, OpenSource, OutputFormat,
    ParamValue, PreviewDecision, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v412-direct-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 把同拍 RAW/JPEG 复制进临时目录，返回 (目录, raw 路径, jpeg 路径)。
fn sample_pair(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = temp_dir(tag);
    let src = repo_root().join("datasets/proto-photos");
    let raw = dir.join("_DSC3073.NEF");
    let jpeg = dir.join("_DSC3073.JPG");
    std::fs::copy(src.join("_DSC3073.NEF"), &raw).unwrap();
    std::fs::copy(src.join("_DSC3073.JPG"), &jpeg).unwrap();
    (dir, raw, jpeg)
}

fn entry_id(service: &EditorService, name: &str) -> String {
    service
        .workspace_snapshot()
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap()
        .photo_id
}

fn confirm_pair(service: &EditorService, ws_id: &str, raw_id: &str, jpeg_id: &str) {
    let ws = service.workspace_snapshot().unwrap();
    service
        .curation_apply_marks(&MarkRequest {
            scope: ws_id.to_string(),
            binding_generation: ws.binding_generation,
            items: vec![MarkRequestItem::ConfirmPair {
                raw_id: raw_id.to_string(),
                jpeg_id: jpeg_id.to_string(),
                expected_raw_revision: 0,
                expected_jpeg_revision: 0,
                flag: SharedFlag::Selected,
            }],
        })
        .unwrap();
}

fn decode_compare_frame(bytes: &[u8]) -> (usize, usize, &[u8]) {
    let meta_len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    let meta: serde_json::Value = serde_json::from_slice(&bytes[4..4 + meta_len]).unwrap();
    let width = usize::try_from(meta["width"].as_u64().unwrap()).unwrap();
    let height = usize::try_from(meta["height"].as_u64().unwrap()).unwrap();
    assert_eq!(meta["version"].as_u64(), Some(1));
    let pixels = &bytes[4 + meta_len..];
    assert_eq!(pixels.len(), width * height * 4);
    (width, height, pixels)
}

fn baseline_preview(jpeg: &Path, width: u32, height: u32) -> Vec<u8> {
    let service = EditorService::new();
    service.open(jpeg).unwrap();
    let published = service
        .publish_viewport(
            1,
            ViewportSignature {
                width,
                height,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
        )
        .unwrap();
    let decision = service
        .request_preview_published(
            1,
            published,
            RenderTarget::Fit { width, height },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap().pixels.rgba
}

#[test]
#[ignore = "需要本机 RAW 与同拍 JPEG 样片（datasets/proto-photos/_DSC3073.*）"]
fn direct_view_resolves_confirmed_pair_baseline_and_keeps_editing() {
    let (dir, _raw, jpeg) = sample_pair("baseline");
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    let opened = service
        .open_group_with_source(std::slice::from_ref(&dir), OpenSource::Directory)
        .unwrap();
    let ws_id = opened["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let raw_id = entry_id(&service, "_DSC3073.NEF");
    let jpeg_id = entry_id(&service, "_DSC3073.JPG");
    confirm_pair(&service, &ws_id, &raw_id, &jpeg_id);

    // JPEG 已有一份保存过的强曝光编辑：直出必须无视它，按原文件基线显示。
    service.activate_photo(&jpeg_id).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.6))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(4));
    service.activate_photo(&jpeg_id).unwrap();
    assert!(
        service.revision().unwrap_or(0) > 0,
        "JPEG 保存版本应能在重开时读到，避免测试空跑"
    );

    service.activate_photo(&raw_id).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.35))
        .unwrap();
    let confirmed = service.commit().unwrap();
    let raw_revision = confirmed.revision;

    let open = service
        .compare_open_direct(&ws_id, &raw_id)
        .expect("已确认配对与两侧绑定应能解析直出");
    assert!(open.installed);
    assert_eq!(open.left.origin, Some("rawDevelop"));
    assert_eq!(open.right.origin, Some("cameraJpeg"));
    assert_eq!(open.left.reason, None);
    assert_eq!(open.right.reason, None);
    assert_eq!(open.left.revision, raw_revision, "RAW 侧应标当前确认修订");
    assert_eq!(open.right.revision, 0, "JPEG 侧应是原片基线而非已保存版本");
    assert_eq!(open.right.variant_id, "");

    // JPEG 侧实际像素与无档基线一致（若误读保存的 +1.6EV，均值会明显不同）。
    let viewport = ViewportSignature {
        width: 160,
        height: 107,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let bytes = service
        .compare_frame_with_display(
            open.session_id,
            1,
            1,
            RenderTarget::Fit {
                width: viewport.width,
                height: viewport.height,
            },
            DisplayTarget::Srgb,
            0,
        )
        .unwrap();
    let (w, h, pixels) = decode_compare_frame(&bytes);
    let baseline = baseline_preview(&jpeg, viewport.width, viewport.height);
    assert_eq!(baseline.len(), w * h * 4);
    assert_eq!(
        pixels,
        baseline.as_slice(),
        "直出侧应与原文件基线逐字节一致"
    );

    // 退出直出后，当前编辑仍是 RAW；按已确认修订可以正常出片。
    service.compare_close(open.session_id);
    assert_eq!(
        service.open_info().unwrap().source_kind,
        lumicraft_core::SourceKind::Raw
    );
    let out = dir.join("raw-still-exports.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: confirmed,
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    let report = service
        .run_export(task.id)
        .expect("返回修图后 RAW 仍可出片");
    assert!(report.bytes > 0);
    assert!(out.exists());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "需要本机 RAW 与同拍 JPEG 样片（datasets/proto-photos/_DSC3073.*）"]
fn direct_view_reports_unconfirmed_missing_and_unreadable_sides() {
    // 1) 未确认配对：拒绝开场并给稳定原因。
    let (dir, _raw, _jpeg) = sample_pair("unconfirmed");
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    let opened = service
        .open_group_with_source(std::slice::from_ref(&dir), OpenSource::Directory)
        .unwrap();
    let ws_id = opened["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let raw_id = entry_id(&service, "_DSC3073.NEF");
    service.activate_photo(&raw_id).unwrap();
    let err = service.compare_open_direct(&ws_id, &raw_id).unwrap_err();
    assert!(
        matches!(err, ServiceError::Fault("compare.pair_missing")),
        "{err:?}"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    // 2) 配对的 JPEG 不在当前工作区：RAW 侧仍可用，JPEG 侧说明成员缺失。
    let (dir, raw, _jpeg) = sample_pair("member");
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    let opened = service
        .open_group_with_source(std::slice::from_ref(&dir), OpenSource::Directory)
        .unwrap();
    let ws_id = opened["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let raw_id = entry_id(&service, "_DSC3073.NEF");
    let jpeg_id = entry_id(&service, "_DSC3073.JPG");
    confirm_pair(&service, &ws_id, &raw_id, &jpeg_id);
    let single = service.open_group(std::slice::from_ref(&raw)).unwrap();
    let single_ws = single["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let single_raw = entry_id(&service, "_DSC3073.NEF");
    service.activate_photo(&single_raw).unwrap();
    let open = service
        .compare_open_direct(&single_ws, &single_raw)
        .unwrap();
    assert!(open.installed);
    assert_eq!(open.left.origin, Some("rawDevelop"));
    assert_eq!(open.right.origin, Some("cameraJpeg"));
    assert_eq!(open.right.reason, Some("pair.member_missing"));
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    // 3) JPEG 原文件读取失败：该侧说明原因，不遮掉 RAW 侧。
    let (dir, _raw, jpeg) = sample_pair("unreadable");
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    let opened = service
        .open_group_with_source(std::slice::from_ref(&dir), OpenSource::Directory)
        .unwrap();
    let ws_id = opened["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let raw_id = entry_id(&service, "_DSC3073.NEF");
    let jpeg_id = entry_id(&service, "_DSC3073.JPG");
    confirm_pair(&service, &ws_id, &raw_id, &jpeg_id);
    service.activate_photo(&raw_id).unwrap();
    std::fs::remove_file(&jpeg).unwrap();
    let open = service.compare_open_direct(&ws_id, &raw_id).unwrap();
    assert!(open.installed);
    assert_eq!(open.left.reason, None);
    assert_eq!(open.right.reason, Some("source.unavailable"));
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
