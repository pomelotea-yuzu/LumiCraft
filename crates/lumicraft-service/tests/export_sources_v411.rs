//! V4-11 · 选片纯浏览与命名组图来源的清单、预检、预览与接纳回归。
//! 使用真实临时文件与档库，不跑 GUI。

#![allow(
    clippy::doc_markdown,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::archive::PhotoSetLayout;
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::export_preflight::PreviewView;
use lumicraft_service::{EditorService, OpenSource, OutputFormat, ParamValue, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);
static MANIFEST_INTENT: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v411-{tag}-{}-{n}", std::process::id()));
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
    MANIFEST_INTENT.fetch_add(1, Ordering::SeqCst)
}

fn culling_request(
    workspace_id: &str,
    binding_generation: u64,
    ordered_ids: &[String],
    manifest_id: u64,
    out: &Path,
) -> BatchExportRequest {
    BatchExportRequest {
        workspace_id: workspace_id.to_string(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Culling {
            ordered_ids: ordered_ids.to_vec(),
            binding_generation,
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest_id),
        naming: None,
        privacy: None,
    }
}

fn close_service(service: &EditorService) {
    let _ = service.flush_saves(Duration::from_secs(2));
    let _ = service.close_archive();
}

#[test]
fn culling_manifest_preflight_preview_and_accept_use_saved_versions() {
    let root = temp_dir("culling");
    let out = temp_dir("culling-out");
    let data = root.join("data");
    std::fs::write(root.join("a.png"), png(24, 16, 1)).unwrap();
    std::fs::write(root.join("b.png"), png(32, 18, 2)).unwrap();
    std::fs::write(root.join("c.png"), png(40, 20, 3)).unwrap();
    std::fs::write(root.join("gone.png"), png(12, 12, 4)).unwrap();
    // 先保存 b 的一个版本；关闭后重新纯浏览打开，确保没有活动修图会话。
    {
        let editor = EditorService::new();
        editor.attach_archive(&data).unwrap();
        let opened = editor.open_group(std::slice::from_ref(&root)).unwrap();
        let entries = opened["workspace"]["entries"].as_array().unwrap();
        let b = entries.iter().find(|e| e["name"] == "b.png").unwrap()["photoId"]
            .as_str()
            .unwrap()
            .to_string();
        editor.activate_photo(&b).unwrap();
        editor
            .set_param("tone.contrast", ParamValue::F32(0.4))
            .unwrap();
        editor.commit().unwrap();
        close_service(&editor);
    }
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let opened = service
        .accept_browse(std::slice::from_ref(&root), OpenSource::Directory)
        .unwrap();
    let ws = &opened["workspace"];
    let ws_id = ws["workspaceId"].as_str().unwrap().to_string();
    let binding = ws["bindingGeneration"].as_u64().unwrap_or(0);
    let entries = ws["entries"].as_array().unwrap();
    let id_of = |name: &str| {
        entries.iter().find(|e| e["name"] == name).unwrap()["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (a, b, c, gone) = (
        id_of("a.png"),
        id_of("b.png"),
        id_of("c.png"),
        id_of("gone.png"),
    );
    std::fs::remove_file(root.join("gone.png")).unwrap();
    let ordered = vec![c.clone(), gone.clone(), a.clone(), b.clone()];
    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: ws_id.clone(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::Culling {
                ordered_ids: ordered.clone(),
                binding_generation: binding,
            },
            intent: next_intent(),
        })
        .unwrap();
    assert_eq!(manifest.source, "culling");
    assert_eq!(manifest.workspace_id, ws_id);
    assert_eq!(
        manifest
            .rows
            .iter()
            .map(|r| r.photo_id.clone())
            .collect::<Vec<_>>(),
        ordered,
        "清单保持客户端给出的网格排序"
    );
    assert_eq!(manifest.rows[0].kind, "noRecord", "明确无档从原片起点");
    assert_eq!(manifest.rows[1].kind, "unavailable");
    assert_eq!(manifest.rows[1].reason, Some("source.unavailable"));
    assert_eq!(manifest.rows[2].kind, "noRecord");
    assert_eq!(manifest.rows[3].kind, "archiveConfirmed");
    assert!(manifest.rows[3].revision > 0);
    assert!(
        manifest.rows[3]
            .revision_token
            .as_deref()
            .is_some_and(|t| !t.is_empty())
    );

    let request = culling_request(&ws_id, binding, &ordered, manifest.manifest_id, &out);
    let review = service
        .prepare_output_review(&request, &output_options(), None)
        .unwrap();
    let review_json = serde_json::to_value(&review).unwrap();
    let rows = review_json["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["photoId"], c.as_str());
    assert_eq!(rows[0]["fileName"], "c.png");
    assert_eq!(rows[0]["dimensions"], serde_json::json!([40, 20]));
    assert_eq!(rows[0]["kind"], "noRecord");
    assert!(rows[0]["target"].as_str().unwrap().ends_with("c.png"));
    assert!(rows[1]["reason"].is_string(), "离线的原片逐行受阻");
    assert_eq!(
        rows[3]["variantId"].as_str(),
        manifest.rows[3].variant_id.as_deref()
    );
    assert_eq!(rows[3]["kind"], "archiveConfirmed");

    let preview = service
        .preview_output_row(
            Some(manifest.manifest_id),
            &b,
            0,
            OutputSize::Original,
            &output_options(),
            PreviewView::default(),
            None,
        )
        .unwrap();
    assert_eq!(preview.dimensions, (32, 18), "预览取该行确认配方与尺寸");
    assert_eq!(preview.identity.row_key, b);
    assert_eq!(preview.identity.photo_id, b);
    assert_eq!(preview.identity.revision, manifest.rows[3].revision);
    assert_eq!(
        preview.identity.revision_token,
        manifest.rows[3].revision_token.clone()
    );
    assert_eq!(
        preview.identity.variant_id,
        manifest.rows[3].variant_id.clone()
    );
    assert_eq!(preview.identity.binding_sha256.len(), 64);
    assert_eq!(preview.identity.format, "png");
    assert_eq!(preview.identity.size, "original");
    assert_eq!(preview.identity.dimensions, (32, 18));
    assert_eq!(preview.identity.view, "fit");
    assert!(!preview.identity.clip);

    let id = review_json["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&request, id).unwrap() else {
        panic!("选片清单应可接纳");
    };
    assert_eq!(batch.items.len(), 4);
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert!(matches!(
        done.items[1].state,
        BatchItemState::Skipped { .. }
    ));
    assert!(matches!(
        done.items[2].state,
        BatchItemState::Published { .. }
    ));
    assert!(matches!(
        done.items[3].state,
        BatchItemState::Published { .. }
    ));
    for name in ["a.png", "b.png", "c.png"] {
        assert!(out.join(name).exists(), "{name} 应已写出");
    }
    assert!(!out.join("gone.png").exists());
    assert_ne!(
        std::fs::read(out.join("b.png")).unwrap(),
        std::fs::read(root.join("b.png")).unwrap(),
        "b 的成片应来自已保存版本而非原片"
    );
    close_service(&service);
}

#[test]
fn culling_manifest_rejects_wrong_binding_and_stale_scope() {
    let root = temp_dir("culling-stale");
    let out = temp_dir("culling-stale-out");
    std::fs::write(root.join("a.png"), png(20, 10, 9)).unwrap();
    std::fs::write(root.join("b.png"), png(22, 11, 10)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let opened = service
        .accept_browse(std::slice::from_ref(&root), OpenSource::Directory)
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
    let request = |generation: u64, ordered: &[String], intent: u64| ExportManifestRequest {
        workspace_id: ws_id.clone(),
        current_photo_id: String::new(),
        activation_id: 0,
        scope: ExportScope::Culling {
            ordered_ids: ordered.to_vec(),
            binding_generation: generation,
        },
        intent,
    };
    let wrong = service
        .prepare_desktop_export_manifest(&request(binding + 1, &ids, next_intent()))
        .unwrap_err();
    assert!(matches!(wrong, ServiceError::Stale("manifest.binding")));
    let manifest = service
        .prepare_desktop_export_manifest(&request(binding, &ids, next_intent()))
        .unwrap();
    // 顺序与清单不同：预检直接视为过期。
    let reordered = vec![ids[1].clone(), ids[0].clone()];
    let stale = service
        .prepare_output_review(
            &culling_request(&ws_id, binding, &reordered, manifest.manifest_id, &out),
            &output_options(),
            None,
        )
        .unwrap_err();
    assert!(matches!(stale, ServiceError::Stale("manifest.scope")));
    // 绑定代次变化：预检同样拒绝。
    let stale = service
        .prepare_output_review(
            &culling_request(&ws_id, binding + 1, &ids, manifest.manifest_id, &out),
            &output_options(),
            None,
        )
        .unwrap_err();
    assert!(matches!(stale, ServiceError::Stale("manifest.scope")));
    close_service(&service);
}

#[test]
fn photo_set_manifest_reads_group_revision_order_and_saved_versions() {
    let root = temp_dir("photoset");
    let out = temp_dir("photoset-out");
    std::fs::write(root.join("a.png"), png(24, 16, 21)).unwrap();
    std::fs::write(root.join("b.png"), png(32, 18, 22)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let path_a = root.join("a.png").canonicalize().unwrap();
    service.open(&path_a).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    let variant = service.variant_info().unwrap();
    let sha_a = service.current_binding().unwrap().sha256;
    let path_b = root.join("b.png").canonicalize().unwrap();
    let candidates = service
        .prepare_photo_set_file_candidates(&[path_b.to_string_lossy().to_string()])
        .unwrap();
    let sha_b = candidates["candidates"][0]["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let layout = PhotoSetLayout {
        per_page: 9,
        aspect_mode: "original".to_string(),
        target_ratio: "1:1".to_string(),
        preview_mode: "original".to_string(),
    };
    let created = service
        .create_photo_set(
            "倒序组",
            &layout,
            &[
                serde_json::json!({
                    "memberId": "m-b",
                    "path": path_b.to_string_lossy(),
                    "sha256": sha_b,
                    "displayName": "b.png",
                    "variantId": "",
                }),
                serde_json::json!({
                    "memberId": "m-a",
                    "path": path_a.to_string_lossy(),
                    "sha256": sha_a,
                    "displayName": "a.png",
                    "variantId": variant.variant_id,
                }),
            ],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let stale = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: String::new(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::PhotoSet {
                set_id: set_id.clone(),
                revision: 99,
            },
            intent: next_intent(),
        })
        .unwrap_err();
    assert!(matches!(stale, ServiceError::Stale("export.photo_set")));

    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: String::new(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::PhotoSet {
                set_id: set_id.clone(),
                revision: 1,
            },
            intent: next_intent(),
        })
        .unwrap();
    assert_eq!(manifest.source, "photoSet");
    assert_eq!(manifest.rows.len(), 2);
    assert_eq!(manifest.rows[0].photo_id, "m-b");
    assert_eq!(manifest.rows[0].kind, "noRecord", "原片成员沿用原片起点");
    assert_eq!(manifest.rows[1].photo_id, "m-a");
    assert_eq!(manifest.rows[1].kind, "archiveConfirmed");
    assert_eq!(
        manifest.rows[1].variant_id.as_deref(),
        Some(variant.variant_id.as_str())
    );
    let request = BatchExportRequest {
        workspace_id: String::new(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::PhotoSet {
            set_id: set_id.clone(),
            revision: 1,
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
    let review_json = serde_json::to_value(&review).unwrap();
    let rows = review_json["rows"].as_array().unwrap();
    assert_eq!(rows[0]["photoId"], "m-b");
    assert_eq!(rows[0]["dimensions"], serde_json::json!([32, 18]));
    assert_eq!(rows[1]["photoId"], "m-a");
    assert_eq!(rows[1]["dimensions"], serde_json::json!([24, 16]));
    assert_eq!(rows[1]["variantId"], variant.variant_id.as_str());
    let id = review_json["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&request, id).unwrap() else {
        panic!("组图清单应可接纳");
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
    assert_ne!(
        std::fs::read(out.join("a.png")).unwrap(),
        std::fs::read(root.join("a.png")).unwrap(),
        "a 的成片应来自成员指定版本"
    );
    // 组结构变化后旧清单不可再用：改写组修订后按旧修订准备清单返回过期。
    let rewritten = service
        .rewrite_photo_set(
            &set_id,
            1,
            "倒序组",
            &layout,
            None,
            &[serde_json::json!({"memberId": "m-b"})],
        )
        .unwrap();
    assert_eq!(rewritten["revision"], 2);
    let stale = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: String::new(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::PhotoSet {
                set_id: set_id.clone(),
                revision: 1,
            },
            intent: next_intent(),
        })
        .unwrap_err();
    assert!(matches!(stale, ServiceError::Stale("export.photo_set")));
    close_service(&service);
}

#[test]
fn photo_set_manifest_marks_missing_source_unavailable() {
    let root = temp_dir("photoset-missing");
    std::fs::write(root.join("a.png"), png(24, 16, 31)).unwrap();
    std::fs::write(root.join("b.png"), png(32, 18, 32)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let path_a = root.join("a.png").canonicalize().unwrap();
    let path_b = root.join("b.png").canonicalize().unwrap();
    let candidates = service
        .prepare_photo_set_file_candidates(&[
            path_a.to_string_lossy().to_string(),
            path_b.to_string_lossy().to_string(),
        ])
        .unwrap();
    let sha = |index: usize| {
        candidates["candidates"][index]["sha256"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let layout = PhotoSetLayout {
        per_page: 9,
        aspect_mode: "original".to_string(),
        target_ratio: "1:1".to_string(),
        preview_mode: "original".to_string(),
    };
    let created = service
        .create_photo_set(
            "缺件组",
            &layout,
            &[
                serde_json::json!({
                    "memberId": "m-a",
                    "path": path_a.to_string_lossy(),
                    "sha256": sha(0),
                    "displayName": "a.png",
                    "variantId": "",
                }),
                serde_json::json!({
                    "memberId": "m-b",
                    "path": path_b.to_string_lossy(),
                    "sha256": sha(1),
                    "displayName": "b.png",
                    "variantId": "",
                }),
            ],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    std::fs::remove_file(&path_b).unwrap();
    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: String::new(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::PhotoSet {
                set_id,
                revision: 1,
            },
            intent: next_intent(),
        })
        .unwrap();
    assert_eq!(manifest.rows[0].kind, "noRecord");
    assert_eq!(manifest.rows[1].kind, "unavailable");
    assert_eq!(manifest.rows[1].reason, Some("source.unavailable"));
    assert_eq!(manifest.rows[1].photo_id, "m-b", "缺件成员仍保留原序位");
    close_service(&service);
}

#[test]
fn culling_export_upscale_and_representative_readback() {
    use lumicraft_service::batch_export::{ResizeMode, ResizeSpec};

    let root = temp_dir("culling-upscale");
    let out = temp_dir("culling-upscale-out");
    std::fs::write(root.join("a.png"), png(24, 16, 51)).unwrap();
    std::fs::write(root.join("b.png"), png(32, 18, 52)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let opened = service
        .accept_browse(std::slice::from_ref(&root), OpenSource::Directory)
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
    let mut request = culling_request(&ws_id, binding, &ids, manifest.manifest_id, &out);
    request.size = OutputSize::Custom(ResizeSpec {
        mode: ResizeMode::LongEdge(200),
        allow_upscale: true,
    });
    let review = service
        .prepare_output_review(&request, &output_options(), None)
        .unwrap();
    let review_json = serde_json::to_value(&review).unwrap();
    let rows = review_json["rows"].as_array().unwrap();
    assert_eq!(
        rows[0]["dimensions"],
        serde_json::json!([200, 133]),
        "允许放大后长边 200"
    );
    assert_eq!(rows[1]["dimensions"], serde_json::json!([200, 113]));
    let id = review_json["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&request, id).unwrap() else {
        panic!("放大成片应可接纳");
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. })),
        "{:?}",
        done.items
    );
    assert_eq!(
        image::image_dimensions(out.join("a.png")).unwrap(),
        (200, 133),
        "回读成片尺寸与预检一致"
    );
    assert_eq!(
        image::image_dimensions(out.join("b.png")).unwrap(),
        (200, 113)
    );

    // 规格组合非法：JPEG 不支持 16 位，预检直接给出稳定原因。
    let fresh_manifest = service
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
    let mut invalid = culling_request(&ws_id, binding, &ids, fresh_manifest.manifest_id, &out);
    invalid.format = OutputFormat::Jpeg;
    let mut bad_output = output_options();
    bad_output.encode.format = EncodeFormat::Jpeg;
    bad_output.encode.depth = ColorDepth::Sixteen;
    let error = service
        .prepare_output_review(&invalid, &bad_output, None)
        .unwrap_err();
    assert!(
        error.stable_code().ends_with("export.output.combination"),
        "{}",
        error.stable_code()
    );
    close_service(&service);
}

#[test]
fn photo_set_hdr_member_is_blocked_while_sdr_rows_export() {
    use lumicraft_core::{EditDocument, HdrBranch, SdrBase};
    use lumicraft_service::archive::SourceBinding;

    let root = temp_dir("photoset-hdr");
    let out = temp_dir("photoset-hdr-out");
    std::fs::write(root.join("sdr.png"), png(24, 16, 61)).unwrap();
    std::fs::write(root.join("hdr.png"), png(20, 12, 62)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let path_hdr = root.join("hdr.png").canonicalize().unwrap();
    let path_sdr = root.join("sdr.png").canonicalize().unwrap();
    // 为一个普通源保存带 HDR 段的版本，模拟组内 HDR 成员。
    service.open(&path_hdr).unwrap();
    let versions = service.committed().unwrap().versions.clone();
    let candidates = service
        .prepare_photo_set_file_candidates(&[path_hdr.to_string_lossy().to_string()])
        .unwrap();
    let sha_hdr = candidates["candidates"][0]["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let binding_hdr = SourceBinding::new(path_hdr.clone(), sha_hdr.clone());
    let document = EditDocument::baseline_for_hdr(HdrBranch::PqMaster, SdrBase::Verified);
    let versions = versions.for_document(&document);
    service
        .archive()
        .unwrap()
        .save(&binding_hdr, 1, &document, &versions)
        .unwrap();
    let hdr_variant = service
        .archive()
        .unwrap()
        .lookup_variant(
            &binding_hdr,
            None,
            lumicraft_core::SourceKind::Ordinary,
            (20, 12),
            true,
        )
        .unwrap();
    let lumicraft_service::archive::Lookup::Matched(hdr_record) = hdr_variant else {
        panic!("HDR 版本应已落档");
    };
    let sdr_candidates = service
        .prepare_photo_set_file_candidates(&[path_sdr.to_string_lossy().to_string()])
        .unwrap();
    let sha_sdr = sdr_candidates["candidates"][0]["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let layout = PhotoSetLayout {
        per_page: 9,
        aspect_mode: "original".to_string(),
        target_ratio: "1:1".to_string(),
        preview_mode: "original".to_string(),
    };
    let created = service
        .create_photo_set(
            "HDR 混排组",
            &layout,
            &[
                serde_json::json!({
                    "memberId": "m-sdr",
                    "path": path_sdr.to_string_lossy(),
                    "sha256": sha_sdr,
                    "displayName": "sdr.png",
                    "variantId": "",
                }),
                serde_json::json!({
                    "memberId": "m-hdr",
                    "path": path_hdr.to_string_lossy(),
                    "sha256": sha_hdr,
                    "displayName": "hdr.png",
                    "variantId": hdr_record.variant_id,
                }),
            ],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: String::new(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::PhotoSet {
                set_id: set_id.clone(),
                revision: 1,
            },
            intent: next_intent(),
        })
        .unwrap();
    assert_eq!(manifest.rows[1].kind, "archiveConfirmed");
    let request = BatchExportRequest {
        workspace_id: String::new(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::PhotoSet {
            set_id,
            revision: 1,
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
    let review_json = serde_json::to_value(&review).unwrap();
    let rows = review_json["rows"].as_array().unwrap();
    assert!(rows[0]["reason"].is_null(), "SDR 行应可导出");
    assert!(
        rows[1]["reason"]
            .as_str()
            .is_some_and(|reason| reason.ends_with("export.hdr.single_only")),
        "组内 HDR 行提示去修图单独出片：{}",
        rows[1]["reason"]
    );
    let id = review_json["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&request, id).unwrap() else {
        panic!("SDR 余项应可提交");
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert!(matches!(
        done.items[1].state,
        BatchItemState::Skipped { .. }
    ));
    assert!(out.join("sdr.png").exists());
    assert!(!out.join("hdr.png").exists());
    close_service(&service);
}

#[test]
fn photo_set_original_member_with_saved_archive_previews_and_exports_baseline() {
    let root = temp_dir("photoset-original");
    let out = temp_dir("photoset-original-out");
    std::fs::write(root.join("a.png"), png(24, 16, 71)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let path_a = root.join("a.png").canonicalize().unwrap();
    service.open(&path_a).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    let sha = service.current_binding().unwrap().sha256;
    let layout = PhotoSetLayout {
        per_page: 9,
        aspect_mode: "original".to_string(),
        target_ratio: "1:1".to_string(),
        preview_mode: "original".to_string(),
    };
    // 组图成员明确取原片起点（variantId 为空），即使档库已有保存版本。
    let created = service
        .create_photo_set(
            "原片成员组",
            &layout,
            &[serde_json::json!({
                "memberId": "m-a",
                "path": path_a.to_string_lossy(),
                "sha256": sha,
                "displayName": "a.png",
                "variantId": "",
            })],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let manifest = service
        .prepare_desktop_export_manifest(&ExportManifestRequest {
            workspace_id: String::new(),
            current_photo_id: String::new(),
            activation_id: 0,
            scope: ExportScope::PhotoSet {
                set_id: set_id.clone(),
                revision: 1,
            },
            intent: next_intent(),
        })
        .unwrap();
    assert_eq!(manifest.rows[0].kind, "noRecord", "原片成员沿用原片起点");
    let preview = service
        .preview_output_row(
            Some(manifest.manifest_id),
            "m-a",
            0,
            OutputSize::Original,
            &output_options(),
            PreviewView::default(),
            None,
        )
        .unwrap();
    assert_eq!(preview.dimensions, (24, 16));
    assert_eq!(preview.identity.revision, 0, "预览按原片起点而非已保存版本");
    assert_eq!(preview.identity.variant_id, None);
    let request = BatchExportRequest {
        workspace_id: String::new(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::PhotoSet {
            set_id,
            revision: 1,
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
    let review_json = serde_json::to_value(&review).unwrap();
    assert!(
        review_json["rows"][0]["reason"].is_null(),
        "原片成员不应误判过期"
    );
    assert_eq!(review_json["rows"][0]["kind"], "noRecord");
    let id = review_json["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&request, id).unwrap() else {
        panic!("原片成员组应可接纳");
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    let exported = image::load_from_memory(&std::fs::read(out.join("a.png")).unwrap())
        .unwrap()
        .to_rgb8();
    let original = image::load_from_memory(&std::fs::read(&path_a).unwrap())
        .unwrap()
        .to_rgb8();
    assert_eq!(exported, original, "成片保持原片像素而非档库保存版本");
    close_service(&service);
}
