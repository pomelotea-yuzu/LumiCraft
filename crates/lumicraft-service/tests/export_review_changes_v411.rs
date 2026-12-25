//! V4-11 · 预检变化行、明确排除变化行与重名保护回归。
//! 覆盖单行修订推进、冲突出现/解除、排除后原序位与编号保留、组修订未变的指定版本推进。

#![allow(
    clippy::doc_markdown,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::archive::{PhotoSetLayout, SourceBinding};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, NamingSpec, OutputSize,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);
static INTENT: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v411-changes-{tag}-{}-{n}",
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

fn close_service(service: &EditorService) {
    let _ = service.flush_saves(Duration::from_secs(2));
    let _ = service.close_archive();
}

#[test]
fn revision_change_exclusion_keeps_order_and_sequence_numbers() {
    let root = temp_dir("rev");
    let out = temp_dir("rev-out");
    for (index, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        std::fs::write(root.join(name), png(24, 16, index as u8 + 71)).unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let opened = service.open_group(std::slice::from_ref(&root)).unwrap();
    let ws = &opened["workspace"];
    let ws_id = ws["workspaceId"].as_str().unwrap().to_string();
    let entries = ws["entries"].as_array().unwrap();
    let ids: Vec<String> = entries
        .iter()
        .map(|e| e["photoId"].as_str().unwrap().to_string())
        .collect();
    let (a, b, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
    // 给 b 保存一个版本，再切回 a 作为当前照片。
    service.activate_photo(&b).unwrap();
    service
        .set_param("tone.contrast", lumicraft_service::ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    service.activate_photo(&a).unwrap();
    let variant = service.variant_info();
    let activation = service.activation_id();
    let base_revision = service.revision().unwrap_or(0);

    let manifest_request = || ExportManifestRequest {
        workspace_id: ws_id.clone(),
        current_photo_id: a.clone(),
        activation_id: activation,
        scope: ExportScope::Selected {
            selected_ids: vec![a.clone(), b.clone(), c.clone()],
        },
        intent: next_intent(),
    };
    let request = |manifest_id: u64| BatchExportRequest {
        workspace_id: ws_id.clone(),
        current_photo_id: a.clone(),
        activation_id: activation,
        base_revision,
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Selected {
            selected_ids: vec![a.clone(), b.clone(), c.clone()],
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest_id),
        naming: Some(NamingSpec::Sequence {
            prefix: "img_".into(),
            suffix: String::new(),
            start: 1,
            digits: 1,
        }),
        privacy: None,
    };

    let manifest1 = service
        .prepare_desktop_export_manifest(&manifest_request())
        .unwrap();
    let review1 = service
        .prepare_output_review(&request(manifest1.manifest_id), &output_options(), None)
        .unwrap();
    let json1 = serde_json::to_value(&review1).unwrap();
    let rows1 = json1["rows"].as_array().unwrap();
    assert_eq!(rows1[0]["fileName"], "img_1.png");
    assert_eq!(rows1[1]["fileName"], "img_2.png");
    assert_eq!(rows1[2]["fileName"], "img_3.png");
    assert!(
        rows1
            .iter()
            .all(|row| row["changed"] == serde_json::json!(false))
    );

    // 推进 b 的已保存修订（组/会话不变）。
    let path_b = root.join("b.png").canonicalize().unwrap();
    let candidates = service
        .prepare_photo_set_file_candidates(&[path_b.to_string_lossy().to_string()])
        .unwrap();
    let binding_b = SourceBinding::new(
        path_b.clone(),
        candidates["candidates"][0]["sha256"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    let record = match service
        .archive()
        .unwrap()
        .lookup_variant(
            &binding_b,
            None,
            lumicraft_core::SourceKind::Ordinary,
            (24, 16),
            true,
        )
        .unwrap()
    {
        lumicraft_service::archive::Lookup::Matched(record) => record,
        other => panic!("b 应有已保存版本：{other:?}"),
    };
    let versions = service
        .committed()
        .unwrap()
        .versions
        .for_document(&record.document);
    service
        .archive()
        .unwrap()
        .save_variant(
            &binding_b,
            (!record.variant_id.is_empty()).then_some(record.variant_id.as_str()),
            record.revision + 1,
            &record.document,
            &versions,
        )
        .unwrap();

    // 重新取清单并预检：同一份计划只有 b 被标为修订变化。
    let manifest2 = service
        .prepare_desktop_export_manifest(&manifest_request())
        .unwrap();
    assert!(manifest2.rows[1].revision > manifest1.rows[1].revision);
    let req2 = request(manifest2.manifest_id);
    let review2 = service
        .prepare_output_review(&req2, &output_options(), None)
        .unwrap();
    let json2 = serde_json::to_value(&review2).unwrap();
    let rows2 = json2["rows"].as_array().unwrap();
    assert_eq!(rows2[0]["changed"], serde_json::json!(false));
    assert_eq!(rows2[1]["changed"], serde_json::json!(true));
    assert_eq!(rows2[1]["change"], "revision");
    assert_eq!(rows2[2]["changed"], serde_json::json!(false));
    assert_eq!(rows2[1]["fileName"], "img_2.png", "变化行仍占原编号");
    let id2 = json2["id"].as_u64().unwrap();
    // 只能排除已标为变化的行。
    assert!(
        service
            .accept_output_review_excluding(&req2, id2, std::slice::from_ref(&a))
            .is_err()
    );
    let BatchStart::Accepted(batch) = service
        .accept_output_review_excluding(&req2, id2, std::slice::from_ref(&b))
        .unwrap()
    else {
        panic!("排除变化行后余项可提交");
    };
    assert_eq!(batch.items.len(), 2, "排除行不进入批次");
    assert_eq!(batch.items[0].photo_id, a);
    assert_eq!(batch.items[1].photo_id, c);
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. })),
        "{:?}",
        done.items
    );
    assert!(out.join("img_1.png").exists());
    assert!(!out.join("img_2.png").exists(), "排除行不写出");
    assert!(out.join("img_3.png").exists(), "其余行保留原编号");
    // 旧审阅已失效：再次提交同一确认会被拒绝。
    assert!(service.accept_output_review(&req2, id2).is_err());
    close_service(&service);
}

#[test]
fn target_conflict_appears_and_clears_between_reviews_and_late_rename_is_protected() {
    let root = temp_dir("conflict");
    let out = temp_dir("conflict-out");
    std::fs::write(root.join("a.png"), png(20, 12, 81)).unwrap();
    std::fs::write(root.join("b.png"), png(22, 14, 82)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let opened = service
        .accept_browse(
            std::slice::from_ref(&root),
            lumicraft_service::OpenSource::Directory,
        )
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
    let manifest_request = || ExportManifestRequest {
        workspace_id: ws_id.clone(),
        current_photo_id: String::new(),
        activation_id: 0,
        scope: ExportScope::Culling {
            ordered_ids: ids.clone(),
            binding_generation: binding,
        },
        intent: next_intent(),
    };
    let request = |manifest_id: u64| BatchExportRequest {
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
        manifest_id: Some(manifest_id),
        naming: None,
        privacy: None,
    };
    let manifest = service
        .prepare_desktop_export_manifest(&manifest_request())
        .unwrap();
    let req = request(manifest.manifest_id);
    let review1 = service
        .prepare_output_review(&req, &output_options(), None)
        .unwrap();
    let json1 = serde_json::to_value(&review1).unwrap();
    assert!(json1["rows"][0]["reason"].is_null());
    assert!(json1["rows"][1]["reason"].is_null());

    // 目标位置出现同名文件：再次预检标出冲突变化。
    std::fs::write(out.join("a.png"), b"existing-sentinel").unwrap();
    let review2 = service
        .prepare_output_review(&req, &output_options(), None)
        .unwrap();
    let json2 = serde_json::to_value(&review2).unwrap();
    assert_eq!(json2["rows"][0]["reason"], "export.target_exists");
    assert_eq!(json2["rows"][0]["changed"], serde_json::json!(true));
    assert_eq!(json2["rows"][0]["change"], "conflict");
    assert_eq!(json2["rows"][1]["changed"], serde_json::json!(false));

    // 冲突解除后再次预检：标出冲突已解除并恢复为有效行。
    std::fs::remove_file(out.join("a.png")).unwrap();
    let review3 = service
        .prepare_output_review(&req, &output_options(), None)
        .unwrap();
    let json3 = serde_json::to_value(&review3).unwrap();
    assert!(json3["rows"][0]["reason"].is_null());
    assert_eq!(json3["rows"][0]["changed"], serde_json::json!(true));
    assert_eq!(json3["rows"][0]["change"], "conflict_cleared");

    // 重新核对后确认全部有效余项；接纳后新增的同名文件由该行处理并保护原文件。
    let id = json3["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&req, id).unwrap() else {
        panic!("冲突解除后应可接纳");
    };
    std::fs::write(out.join("a.png"), b"late-sentinel").unwrap();
    let done = service.export_drive(batch.id).unwrap();
    // a 行在发布时发现同名文件：保留原文件并记失败；b 行照常发布。
    let states: Vec<_> = done
        .items
        .iter()
        .map(|item| match &item.state {
            BatchItemState::Published { .. } => "published",
            BatchItemState::Failed { .. } => "failed",
            _ => "other",
        })
        .collect();
    assert!(
        states.contains(&"published") && states.contains(&"failed"),
        "{:?}",
        done.items
    );
    assert_eq!(
        std::fs::read(out.join("a.png")).unwrap(),
        b"late-sentinel",
        "接纳后新增的同名文件原样保留"
    );
    assert!(out.join("b.png").exists());
    close_service(&service);
}

#[test]
fn photo_set_saved_version_advances_while_group_revision_stays() {
    let root = temp_dir("set-rev");
    let out = temp_dir("set-rev-out");
    std::fs::write(root.join("a.png"), png(24, 16, 91)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let path_a = root.join("a.png").canonicalize().unwrap();
    service.open(&path_a).unwrap();
    service
        .set_param("tone.contrast", lumicraft_service::ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    let variant = service.variant_info().unwrap();
    let sha = service.current_binding().unwrap().sha256;
    let binding = SourceBinding::new(path_a.clone(), sha.clone());
    let layout = PhotoSetLayout {
        per_page: 9,
        aspect_mode: "original".to_string(),
        target_ratio: "1:1".to_string(),
        preview_mode: "original".to_string(),
    };
    let created = service
        .create_photo_set(
            "推进组",
            &layout,
            &[serde_json::json!({
                "memberId": "m-a",
                "path": path_a.to_string_lossy(),
                "sha256": sha,
                "displayName": "a.png",
                "variantId": variant.variant_id,
            })],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let manifest_request = || ExportManifestRequest {
        workspace_id: String::new(),
        current_photo_id: String::new(),
        activation_id: 0,
        scope: ExportScope::PhotoSet {
            set_id: set_id.clone(),
            revision: 1,
        },
        intent: next_intent(),
    };
    let request = |manifest_id: u64| BatchExportRequest {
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
        manifest_id: Some(manifest_id),
        naming: None,
        privacy: None,
    };
    let manifest1 = service
        .prepare_desktop_export_manifest(&manifest_request())
        .unwrap();
    let review1 = service
        .prepare_output_review(&request(manifest1.manifest_id), &output_options(), None)
        .unwrap();
    let json1 = serde_json::to_value(&review1).unwrap();
    assert_eq!(json1["rows"][0]["changed"], serde_json::json!(false));
    let revision1 = manifest1.rows[0].revision;
    assert!(revision1 > 0);

    // 推进成员指定版本的已保存修订，组修订保持不变。
    let record = match service
        .archive()
        .unwrap()
        .lookup_variant(
            &binding,
            Some(&variant.variant_id),
            lumicraft_core::SourceKind::Ordinary,
            (24, 16),
            true,
        )
        .unwrap()
    {
        lumicraft_service::archive::Lookup::Matched(record) => record,
        other => panic!("已保存版本应可读：{other:?}"),
    };
    let versions = service
        .committed()
        .unwrap()
        .versions
        .for_document(&record.document);
    service
        .archive()
        .unwrap()
        .save_variant(
            &binding,
            Some(variant.variant_id.as_str()),
            record.revision + 1,
            &record.document,
            &versions,
        )
        .unwrap();
    let manifest2 = service
        .prepare_desktop_export_manifest(&manifest_request())
        .unwrap();
    assert_eq!(manifest2.photo_set_revision, Some(1), "组修订未变");
    let new_token = manifest2.rows[0].revision_token.clone().unwrap();
    assert_ne!(manifest2.rows[0].revision, revision1);
    let req2 = request(manifest2.manifest_id);
    let review2 = service
        .prepare_output_review(&req2, &output_options(), None)
        .unwrap();
    let json2 = serde_json::to_value(&review2).unwrap();
    assert_eq!(json2["rows"][0]["changed"], serde_json::json!(true));
    assert_eq!(json2["rows"][0]["change"], "revision");
    // 重新核对（不排除）后按推进的版本出片。
    let id2 = json2["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&req2, id2).unwrap() else {
        panic!("核对新版本后应可接纳");
    };
    let queues = service.export_unfinished().unwrap();
    let item = &queues[0].items[0];
    assert_eq!(item.revision_token.as_deref(), Some(new_token.as_str()));
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert!(out.join("a.png").exists());
    close_service(&service);
}

#[test]
fn duplicate_names_in_group_receive_unique_file_names() {
    let root = temp_dir("dup-names");
    let out = temp_dir("dup-names-out");
    std::fs::write(root.join("x.png"), png(18, 12, 95)).unwrap();
    std::fs::write(root.join("y.png"), png(20, 14, 96)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let path_x = root.join("x.png").canonicalize().unwrap();
    let path_y = root.join("y.png").canonicalize().unwrap();
    let candidates = service
        .prepare_photo_set_file_candidates(&[
            path_x.to_string_lossy().to_string(),
            path_y.to_string_lossy().to_string(),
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
            "同名组",
            &layout,
            &[
                serde_json::json!({
                    "memberId": "m1",
                    "path": path_x.to_string_lossy(),
                    "sha256": sha(0),
                    "displayName": "same.png",
                    "variantId": "",
                }),
                serde_json::json!({
                    "memberId": "m2",
                    "path": path_y.to_string_lossy(),
                    "sha256": sha(1),
                    "displayName": "same.png",
                    "variantId": "",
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
    let req = BatchExportRequest {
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
        target_dir: out,
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let review = service
        .prepare_output_review(&req, &output_options(), None)
        .unwrap();
    let json = serde_json::to_value(&review).unwrap();
    let rows = json["rows"].as_array().unwrap();
    assert_eq!(rows[0]["name"], "same.png");
    assert_eq!(rows[0]["fileName"], "same.png");
    assert_eq!(rows[1]["name"], "same.png");
    assert_eq!(
        rows[1]["fileName"], "same-2.png",
        "组内同名自动区分且保留原序位"
    );
    close_service(&service);
}
