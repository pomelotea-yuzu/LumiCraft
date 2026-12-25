//! V4-11 · 日常导出目录身份：旧偏好确认、同路径换绑、接纳前与领取后的目录替换。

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
        "lumicraft-v411-dir-{tag}-{}-{n}",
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

fn entries_len(path: &PathBuf) -> usize {
    std::fs::read_dir(path).map_or(0, |iter| iter.flatten().count())
}

#[test]
fn default_directory_identity_legacy_confirm_and_rebind() {
    let root = temp_dir("pref");
    let data = root.join("data");
    let service = EditorService::new();
    service.attach_archive(&data.join("workspace")).unwrap();
    assert_eq!(service.default_export_directory(), None);

    let dir_a = root.join("daily-a");
    std::fs::create_dir_all(&dir_a).unwrap();
    service.remember_export_directory(&dir_a).unwrap();
    let default = service.default_export_directory().unwrap();
    assert_eq!(
        default.path,
        std::fs::canonicalize(&dir_a).unwrap().to_string_lossy()
    );
    assert!(default.available);
    assert!(default.identity.as_deref().is_some_and(|id| !id.is_empty()));
    assert!(default.identity_matches, "新偏好记录规范路径与目录身份");
    service.close_archive().unwrap();

    // 只有路径的旧偏好：显示位置但与当前目录身份未建立，需用户确认后绑定。
    let pref = data.join("export-directory.json");
    std::fs::write(
        &pref,
        serde_json::json!({
            "version": 1,
            "lastConfirmedDir": std::fs::canonicalize(&dir_a).unwrap().to_string_lossy(),
        })
        .to_string(),
    )
    .unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&data.join("workspace")).unwrap();
    let legacy = reopened.default_export_directory().unwrap();
    assert!(legacy.available);
    assert_eq!(legacy.identity, None, "旧偏好只有路径");
    assert!(!legacy.identity_matches);
    let confirmed = reopened.confirm_export_directory(&dir_a).unwrap();
    assert!(confirmed.identity.is_some(), "确认后绑定本次目录身份");
    assert!(confirmed.identity_matches);

    // 同路径换成另一个仍可写的目录：身份不再匹配，提示重新选址。
    let moved = root.join("daily-a-old");
    std::fs::rename(&dir_a, &moved).unwrap();
    std::fs::create_dir_all(&dir_a).unwrap();
    let replaced = reopened.default_export_directory().unwrap();
    assert!(replaced.available, "新目录同路径仍可用");
    assert!(!replaced.identity_matches, "同路径换绑须重新核对");
    // 离线：保留路径并标记不可用。
    std::fs::remove_dir_all(&dir_a).unwrap();
    let offline = reopened.default_export_directory().unwrap();
    assert!(!offline.available);
    assert!(!offline.identity_matches);
    reopened.close_archive().unwrap();
}

#[test]
fn directory_replaced_before_accept_requires_recheck_and_gets_no_writes() {
    let root = temp_dir("accept");
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let src = temp_dir("accept-src");
    std::fs::write(src.join("a.png"), png(20, 12, 31)).unwrap();
    std::fs::write(src.join("b.png"), png(22, 14, 32)).unwrap();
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
    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: ws_id.clone(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::Culling {
                ordered_ids: ids.clone(),
                binding_generation: binding,
            },
            intent: next_intent(),
        })
        .unwrap();
    let request = BatchExportRequest {
        workspace_id: ws_id.clone(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Culling {
            ordered_ids: ids.clone(),
            binding_generation: binding,
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let review = service
        .prepare_output_review(&request, &output_options(), None)
        .unwrap();
    let id = serde_json::to_value(&review).unwrap()["id"]
        .as_u64()
        .unwrap();

    // 接纳前同路径替换为另一个可写目录：须重新核对，替换目录不产生写入。
    let old = root.join("out-old");
    std::fs::rename(&out, &old).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let error = service.accept_output_review(&request, id).unwrap_err();
    assert!(
        matches!(error, ServiceError::Stale("export.directory_changed")),
        "{error:?}"
    );
    assert_eq!(entries_len(&out), 0, "替换目录无新写入");
    assert_eq!(entries_len(&old), 0);

    // 重新核对绑定新目录后正常出片，旧目录仍未写入。
    let fresh_manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: ws_id,
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::Culling {
                ordered_ids: ids.clone(),
                binding_generation: binding,
            },
            intent: next_intent(),
        })
        .unwrap();
    let mut fresh = request.clone();
    fresh.manifest_id = Some(fresh_manifest.manifest_id);
    let review2 = service
        .prepare_output_review(&fresh, &output_options(), None)
        .unwrap();
    let id2 = serde_json::to_value(&review2).unwrap()["id"]
        .as_u64()
        .unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&fresh, id2).unwrap() else {
        panic!("重新核对后应可接纳");
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. })),
        "{:?}",
        done.items
    );
    assert!(out.join("a.png").exists());
    assert!(out.join("b.png").exists());
    assert_eq!(entries_len(&old), 0, "旧替换目录保持空");
    let _ = service.close_archive();
}

#[test]
fn directory_replaced_after_accept_blocks_claim_without_writing() {
    let root = temp_dir("claim");
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let src = temp_dir("claim-src");
    std::fs::write(src.join("a.png"), png(20, 12, 41)).unwrap();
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
    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: ws_id.clone(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::Culling {
                ordered_ids: ids.clone(),
                binding_generation: binding,
            },
            intent: next_intent(),
        })
        .unwrap();
    let request = BatchExportRequest {
        workspace_id: ws_id,
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Culling {
            ordered_ids: ids,
            binding_generation: binding,
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let review = service
        .prepare_output_review(&request, &output_options(), None)
        .unwrap();
    let id = serde_json::to_value(&review).unwrap()["id"]
        .as_u64()
        .unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&request, id).unwrap() else {
        panic!("应可接纳");
    };
    // 队列已记录目标目录身份。
    let queues = service.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert!(
        queues[0]
            .target_dir_identity
            .as_deref()
            .is_some_and(|identity| !identity.is_empty())
    );

    // 接纳后、领取前同路径替换为另一个可写目录：领取复核失败，不写发布意图也不出片。
    let old = root.join("out-old");
    std::fs::rename(&out, &old).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(done.items[0].state, BatchItemState::Failed { .. }));
    let reason = match &done.items[0].state {
        BatchItemState::Failed { reason, .. } => reason.clone(),
        _ => String::new(),
    };
    assert!(
        reason.ends_with("queue.directory_changed"),
        "应说明目录已变化：{reason}"
    );
    assert_eq!(entries_len(&out), 0, "替换后的新目录无新写入");
    assert_eq!(entries_len(&old), 0, "原目录也没有新文件");
    let _ = service.close_archive();
}
