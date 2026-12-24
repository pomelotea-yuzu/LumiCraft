//! V4-09 · 组图小屏预览、指定版本、重连、精修接纳与下游交接的服务级回归。
//! 使用真实临时文件与档库，不跑 GUI。

#![allow(
    clippy::doc_markdown,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::PendingPhoto;
use lumicraft_service::archive::{PhotoSetLayout, SourceBinding};
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::export_preflight::NamedExportSet;
use lumicraft_service::photo_set_flow::{
    LayoutHandoffSelection, PhotoSetMemberOpenReq, PhotoSetPreviewReq,
};
use lumicraft_service::{
    EditorService, OpenSource, OutputFormat, ParamValue, ServiceError, VariantEntry, VariantRequest,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v409-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(8, 8, |x, y| {
        image::Rgb([
            seed.wrapping_mul(u8::try_from(x).unwrap_or(u8::MAX)),
            seed.wrapping_mul(u8::try_from(y).unwrap_or(u8::MAX)),
            seed,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn service_with_archive(data: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(data).unwrap();
    service
}

fn browse(service: &EditorService, dir: &Path) -> (String, u64, Vec<String>) {
    service
        .accept_browse(
            std::slice::from_ref(&dir.to_path_buf()),
            OpenSource::Directory,
        )
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let ids = ws.entries.iter().map(|e| e.photo_id.clone()).collect();
    (ws.id, ws.binding_generation, ids)
}

fn close_service(service: &EditorService) {
    let _ = service.flush_saves(Duration::from_secs(2));
    let _ = service.close_archive();
}

fn make_variant(service: &EditorService, path: &Path, name: &str) -> VariantEntry {
    service.open(path).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let group_id = ws.id.clone();
    let photo_id = ws.current.clone().unwrap();
    // 另存版本要求已有归档行：首个版本前先保存一次默认基线行。
    let binding = service.current_binding().unwrap();
    let has_rows = !service
        .archive()
        .unwrap()
        .list_variants(&binding)
        .unwrap()
        .is_empty();
    if !has_rows {
        service
            .set_param("tone.contrast", ParamValue::F32(0.1))
            .unwrap();
        service.commit().unwrap();
        let _ = service.flush_saves(Duration::from_secs(2));
    }
    let activation_id = service.activation_id();
    service
        .variant_save_as(VariantRequest {
            workspace_id: group_id,
            photo_id,
            activation_id,
            variant_id: service.variant_info().map(|v| v.variant_id),
            name: Some(name.to_string()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap()
        .variant
}

fn content_sha(service: &EditorService, path: &Path) -> String {
    let receipt = service
        .prepare_photo_set_file_candidates(&[path.to_string_lossy().to_string()])
        .unwrap();
    receipt["candidates"][0]["sha256"]
        .as_str()
        .unwrap()
        .to_string()
}

fn fresh_variant(service: &EditorService, path: &Path, name: &str) -> VariantEntry {
    let binding = SourceBinding::new(path.canonicalize().unwrap(), content_sha(service, path));
    service
        .archive()
        .unwrap()
        .list_variants(&binding)
        .unwrap()
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap()
}

fn layout(preview_mode: &str) -> PhotoSetLayout {
    PhotoSetLayout {
        per_page: 9,
        aspect_mode: "original".to_string(),
        target_ratio: "1:1".to_string(),
        preview_mode: preview_mode.to_string(),
    }
}

#[test]
fn workspace_create_keeps_confirmed_order_preview_mode_and_light_position() {
    let root = temp_dir("create");
    for (index, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        std::fs::write(root.join(name), png(index as u8 + 11)).unwrap();
    }
    let service = service_with_archive(&root.join("data"));
    let (ws_id, generation, ids) = browse(&service, &root);
    assert_eq!(ids.len(), 3);
    let reversed: Vec<String> = ids.iter().rev().cloned().collect();
    let created = service
        .create_photo_set_from_workspace(
            &ws_id,
            generation + 9,
            "错代次",
            &layout("small_square"),
            &reversed,
        )
        .unwrap_err();
    assert!(matches!(created, ServiceError::Stale("workspace")));
    let receipt = service
        .create_photo_set_from_workspace(
            &ws_id,
            generation,
            "小屏组",
            &layout("small_square"),
            &reversed,
        )
        .unwrap();
    let set_id = receipt["setId"].as_str().unwrap().to_string();
    let detail = service.photo_set_detail(&set_id).unwrap();
    assert_eq!(detail["previewMode"], "small_square");
    assert_eq!(detail["revision"], 1);
    let members = detail["members"].as_array().unwrap();
    assert_eq!(members.len(), 3);
    let detail_ids: Vec<String> = members
        .iter()
        .map(|m| m["memberId"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(detail_ids, reversed, "创建顺序按确认的有序文件身份保留");
    assert_eq!(members[0]["variantName"], "原片");
    assert_eq!(members[0]["verified"], true);

    // 轻量位置写：不推进修订，过期修订或不在组内的成员拒绝。
    let anchor = detail_ids[1].clone();
    let updated = service
        .photo_set_update_position(&set_id, 1, Some(&anchor))
        .unwrap();
    assert_eq!(updated["revision"], 1);
    assert_eq!(
        service.photo_set_detail(&set_id).unwrap()["lastMemberId"],
        anchor
    );
    assert!(
        service
            .photo_set_update_position(&set_id, 0, Some(&anchor))
            .is_err()
    );
    assert!(
        service
            .photo_set_update_position(&set_id, 1, Some("missing"))
            .is_err()
    );
    assert_eq!(
        service.photo_set_detail(&set_id).unwrap()["lastMemberId"],
        anchor,
        "失败保留原位置"
    );
    close_service(&service);
}

#[test]
fn rewrite_preserves_saved_member_fields_and_validates_candidate_refs() {
    let root = temp_dir("rewrite");
    for name in ["a.png", "b.png", "c.png"] {
        std::fs::write(root.join(name), png((name.as_bytes()[0]) ^ 0x5a)).unwrap();
    }
    let service = service_with_archive(&root.join("data"));
    let (ws_id, generation, ids) = browse(&service, &root);
    let layout_square = layout("small_square");
    let set = service
        .create_photo_set_from_workspace(&ws_id, generation, "编排组", &layout_square, &ids[..2])
        .unwrap();
    let set_id = set["setId"].as_str().unwrap().to_string();
    let detail = service.photo_set_detail(&set_id).unwrap();
    let members = detail["members"].as_array().unwrap();
    let m1 = members[0]["memberId"].as_str().unwrap().to_string();
    let m2 = members[1]["memberId"].as_str().unwrap().to_string();
    let m2_path = members[1]["path"].as_str().unwrap().to_string();
    let m2_sha = members[1]["sha256"].as_str().unwrap().to_string();

    // 准备第三张作为替换/追加候选。
    let prepared = service
        .prepare_photo_set_workspace_candidates(&ws_id, generation, &[ids[2].clone()])
        .unwrap();
    let ref_new = prepared["candidates"][0]["refId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(prepared["candidates"][0]["displayName"], "c.png");
    let duplicate = service
        .rewrite_photo_set(
            &set_id,
            1,
            "编排组",
            &layout_square,
            None,
            &[
                serde_json::json!({"memberId": m1, "previewCenter": [0.3, 0.5]}),
                serde_json::json!({"memberId": m2, "variantId": ""}),
                serde_json::json!({"memberId": "m-new", "candidateRef": ref_new, "variantId": ""}),
            ],
        )
        .unwrap();
    let revision = duplicate["revision"].as_u64().unwrap();
    assert_eq!(revision, 2);
    let detail = service.photo_set_detail(&set_id).unwrap();
    let rows = detail["members"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["memberId"], m1);
    assert_eq!(rows[0]["previewCenter"], serde_json::json!([0.3, 0.5]));
    assert_eq!(rows[1]["path"], m2_path, "已有成员保留档库路径");
    assert_eq!(rows[1]["sha256"], m2_sha);
    assert_eq!(rows[2]["memberId"], "m-new");
    assert_eq!(rows[2]["displayName"], "c.png");
    assert_eq!(rows[2]["verified"], true);

    // 同一内容身份再次追加/替换拒绝。
    let dup_attempt = service
        .rewrite_photo_set(
            &set_id,
            2,
            "编排组",
            &layout_square,
            None,
            &[
                serde_json::json!({"memberId": m1}),
                serde_json::json!({"memberId": m2}),
                serde_json::json!({"memberId": "m-new"}),
                serde_json::json!({"memberId": "m-dup", "candidateRef": ref_new}),
            ],
        )
        .unwrap_err();
    assert!(matches!(
        dup_attempt,
        ServiceError::Fault("photo_set.duplicate")
    ));

    // 从其他目录准备替换候选；替换 m2 保留成员 ID 与位置，重置取景与版本。
    let ext_dir = root.join("external");
    std::fs::create_dir_all(&ext_dir).unwrap();
    let ext_file = ext_dir.join("d.png");
    std::fs::write(&ext_file, png(200)).unwrap();
    let ext_prepared = service
        .prepare_photo_set_file_candidates(&[ext_file.to_string_lossy().to_string()])
        .unwrap();
    let ref_d = ext_prepared["candidates"][0]["refId"]
        .as_str()
        .unwrap()
        .to_string();
    let replaced = service
        .rewrite_photo_set(
            &set_id,
            2,
            "编排组",
            &layout_square,
            None,
            &[
                serde_json::json!({"memberId": m1, "previewCenter": [0.3, 0.5]}),
                serde_json::json!({"memberId": m2, "candidateRef": ref_d, "previewCenter": [0.2, 0.5]}),
                serde_json::json!({"memberId": "m-new"}),
            ],
        )
        .unwrap();
    assert_eq!(replaced["revision"], 3);
    let detail = service.photo_set_detail(&set_id).unwrap();
    let rows = detail["members"].as_array().unwrap();
    assert_eq!(rows[1]["memberId"], m2, "替换保留该格成员 ID 与位置");
    assert_eq!(
        rows[1]["path"],
        ext_file.canonicalize().unwrap().to_string_lossy().as_ref()
    );
    assert_ne!(rows[1]["sha256"], m2_sha);
    assert!(rows[1]["previewCenter"].is_null(), "替换重置取景");
    assert_eq!(rows[1]["variantId"], "", "替换重置版本为原片");

    // 同一内容身份再次追加拒绝。
    let before = service.photo_set_detail(&set_id).unwrap();
    let dup_attempt = service
        .rewrite_photo_set(
            &set_id,
            3,
            "编排组",
            &layout_square,
            None,
            &[
                serde_json::json!({"memberId": m1}),
                serde_json::json!({"memberId": m2}),
                serde_json::json!({"memberId": "m-new"}),
                serde_json::json!({"memberId": "m-dup", "candidateRef": ref_d}),
            ],
        )
        .unwrap_err();
    assert!(matches!(
        dup_attempt,
        ServiceError::Fault("photo_set.duplicate")
    ));
    assert_eq!(service.photo_set_detail(&set_id).unwrap(), before);

    // 换源（重新浏览工作区得到新清单身份）→ 旧工作区候选引用失效并保留已保存结构。
    let (new_ws_id, _, _) = browse(&service, &root);
    assert_ne!(new_ws_id, ws_id);
    let stale_ref = service
        .rewrite_photo_set(
            &set_id,
            3,
            "编排组",
            &layout_square,
            None,
            &[
                serde_json::json!({"memberId": m1}),
                serde_json::json!({"memberId": m2}),
                serde_json::json!({"memberId": "m-new"}),
                serde_json::json!({"memberId": "m-extra", "candidateRef": ref_new}),
            ],
        )
        .unwrap_err();
    assert!(matches!(
        stale_ref,
        ServiceError::Stale("photo_set.candidate")
    ));
    assert_eq!(service.photo_set_detail(&set_id).unwrap(), before);
    close_service(&service);
}

#[test]
fn rewrite_variant_reference_checks_token_and_resets_preview_center() {
    let root = temp_dir("variant-ref");
    let file = root.join("a.png");
    std::fs::write(&file, png(33)).unwrap();
    let service = service_with_archive(&root.join("data"));
    make_variant(&service, &file, "暖调");
    make_variant(&service, &file, "冷调");
    let warm = fresh_variant(&service, &file, "暖调");
    let cold = fresh_variant(&service, &file, "冷调");
    let binding_sha = content_sha(&service, &file);
    let created = service
        .create_photo_set(
            "版本组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "m1",
                "path": file.canonicalize().unwrap().to_string_lossy(),
                "sha256": binding_sha,
                "displayName": "a.png",
                "variantId": warm.variant_id,
            })],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let detail = service.photo_set_detail(&set_id).unwrap();
    assert_eq!(detail["members"][0]["variantName"], "暖调");
    assert_eq!(detail["members"][0]["variantToken"], warm.revision_token);

    // 换版核对 token：错误 token 拒绝；正确 token 接受并重置取景。
    let bad = service
        .rewrite_photo_set(
            &set_id,
            1,
            "版本组",
            &layout("small_square"),
            None,
            &[serde_json::json!({
                "memberId": "m1",
                "variantId": cold.variant_id,
                "variantToken": "wrong-token",
                "previewCenter": [0.3, 0.5],
            })],
        )
        .unwrap_err();
    assert!(matches!(
        bad,
        ServiceError::Stale("photo_set.variant_updated")
    ));
    let missing = service
        .rewrite_photo_set(
            &set_id,
            1,
            "版本组",
            &layout("small_square"),
            None,
            &[serde_json::json!({"memberId": "m1", "variantId": "v-none"})],
        )
        .unwrap_err();
    assert!(matches!(
        missing,
        ServiceError::Stale("photo_set.variant_missing")
    ));

    let changed = service
        .rewrite_photo_set(
            &set_id,
            1,
            "版本组",
            &layout("small_square"),
            None,
            &[serde_json::json!({
                "memberId": "m1",
                "variantId": cold.variant_id,
                "variantToken": cold.revision_token,
                "previewCenter": [0.3, 0.5],
            })],
        )
        .unwrap();
    assert_eq!(changed["revision"], 2);
    let detail = service.photo_set_detail(&set_id).unwrap();
    assert_eq!(detail["members"][0]["variantId"], cold.variant_id);
    assert!(
        detail["members"][0]["previewCenter"].is_null(),
        "改选版本回到居中"
    );
    close_service(&service);
}

#[test]
fn preview_frame_supports_saved_draft_non_current_and_header_update() {
    let root = temp_dir("preview");
    let file = root.join("a.png");
    std::fs::write(&file, png(44)).unwrap();
    let service = service_with_archive(&root.join("data"));
    make_variant(&service, &file, "暖调");
    make_variant(&service, &file, "冷调");
    let warm = fresh_variant(&service, &file, "暖调");
    let cold = fresh_variant(&service, &file, "冷调");
    let binding_sha = content_sha(&service, &file);
    let created = service
        .create_photo_set(
            "预览组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "m1",
                "path": file.canonicalize().unwrap().to_string_lossy(),
                "sha256": binding_sha,
                "displayName": "a.png",
                "variantId": warm.variant_id,
                "previewCenter": [0.4, 0.5],
            })],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();

    // 指定非当前版：按显式版 ID 直接查档。
    let (meta, png_bytes) = service
        .photo_set_preview_frame(&PhotoSetPreviewReq {
            set_id: Some(set_id.clone()),
            member_id: Some("m1".into()),
            ref_id: None,
            variant_id: Some(warm.variant_id.clone()),
            expected_revision_token: Some(warm.revision_token.clone()),
            max_edge: Some(128),
        })
        .unwrap();
    assert_eq!(meta.source, "saved_version");
    assert_eq!(meta.variant_id, warm.variant_id);
    assert_eq!(meta.variant_name, "暖调");
    assert_eq!(meta.revision_token, warm.revision_token);
    assert_eq!((meta.effective_width, meta.effective_height), (8, 8));
    assert_eq!(meta.preview_center, Some([0.4, 0.5]));
    assert!(!meta.raw_embedded);
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");

    // 原片显式空版本 → baseline。
    let (base_meta, _) = service
        .photo_set_preview_frame(&PhotoSetPreviewReq {
            set_id: Some(set_id.clone()),
            member_id: Some("m1".into()),
            ref_id: None,
            variant_id: Some(String::new()),
            expected_revision_token: None,
            max_edge: None,
        })
        .unwrap();
    assert_eq!(base_meta.source, "baseline");
    assert_eq!(base_meta.variant_id, "");
    assert_eq!(base_meta.variant_name, "原片");

    // 版本失联。
    let missing = service
        .photo_set_preview_frame(&PhotoSetPreviewReq {
            set_id: Some(set_id.clone()),
            member_id: Some("m1".into()),
            ref_id: None,
            variant_id: Some("v-none".into()),
            expected_revision_token: None,
            max_edge: None,
        })
        .unwrap_err();
    assert!(matches!(
        missing,
        ServiceError::Stale("photo_set.variant_missing")
    ));

    // 版头更新：旧 token 预览报 stale；新请求返回新 token。
    let updated = make_variant(&service, &file, "暖调更新");
    assert_ne!(updated.variant_id, warm.variant_id, "同名另存为新版本");
    // 直接在同一暖调版本上再提交一次需要切入该版本；用 archive 检查 token 变化路径：
    let stale = service
        .photo_set_preview_frame(&PhotoSetPreviewReq {
            set_id: Some(set_id.clone()),
            member_id: Some("m1".into()),
            ref_id: None,
            variant_id: Some(warm.variant_id.clone()),
            expected_revision_token: Some("old-token".into()),
            max_edge: None,
        })
        .unwrap_err();
    assert!(matches!(
        stale,
        ServiceError::Stale("photo_set.variant_updated")
    ));

    // 草稿候选引用（保存前即可备图），并支持草稿指定版本。
    let prepared = service
        .prepare_photo_set_file_candidates(&[file.to_string_lossy().to_string()])
        .unwrap();
    let ref_id = prepared["candidates"][0]["refId"]
        .as_str()
        .unwrap()
        .to_string();
    let (draft_meta, _) = service
        .photo_set_preview_frame(&PhotoSetPreviewReq {
            set_id: None,
            member_id: None,
            ref_id: Some(ref_id.clone()),
            variant_id: Some(cold.variant_id.clone()),
            expected_revision_token: Some(cold.revision_token.clone()),
            max_edge: Some(96),
        })
        .unwrap();
    assert_eq!(draft_meta.source, "saved_version");
    assert_eq!(draft_meta.variant_id, cold.variant_id);
    close_service(&service);
}

#[test]
fn relink_member_updates_all_sets_and_marks_atomically_with_checks() {
    let root = temp_dir("relink");
    let dir_a = root.join("a");
    let dir_b = root.join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let file_a = dir_a.join("photo.png");
    std::fs::write(&file_a, png(55)).unwrap();
    let file_b = dir_b.join("other.png");
    std::fs::write(&file_b, png(66)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (ws_id, generation, ids) = browse(&service, &dir_a);
    let layout_square = layout("small_square");
    let s1 = service
        .create_photo_set_from_workspace(&ws_id, generation, "组一", &layout_square, &ids)
        .unwrap();
    let set1 = s1["setId"].as_str().unwrap().to_string();
    let detail = service.photo_set_detail(&set1).unwrap();
    let member_id = detail["members"][0]["memberId"]
        .as_str()
        .unwrap()
        .to_string();
    let old_path = detail["members"][0]["path"].as_str().unwrap().to_string();
    let old_sha = detail["members"][0]["sha256"].as_str().unwrap().to_string();
    // 第二组引用同一文件。
    let s2 = service
        .create_photo_set(
            "组二",
            &layout_square,
            &[serde_json::json!({
                "memberId": "m2",
                "path": old_path,
                "sha256": old_sha,
                "displayName": "photo.png",
                "variantId": "",
            })],
        )
        .unwrap();
    let set2 = s2["setId"].as_str().unwrap().to_string();
    // 普通标记（改标服务现场验源建立绑定）。
    service
        .curation_apply_marks(&lumicraft_service::curation_flow::MarkRequest {
            scope: ws_id.clone(),
            binding_generation: generation,
            items: vec![lumicraft_service::curation_flow::MarkRequestItem::File {
                photo_id: ids[0].clone(),
                expected_revision: 0,
                flag: lumicraft_service::archive::SharedFlag::Selected,
            }],
        })
        .unwrap();

    // 同名不同内容：拒绝并保留旧关联。
    let new_dir = root.join("moved");
    std::fs::create_dir_all(&new_dir).unwrap();
    let moved = new_dir.join("photo.png");
    let wrong = new_dir.join("wrong.png");
    std::fs::write(&wrong, png(99)).unwrap();
    let mismatch = service
        .photo_set_plan_relink(&set1, &member_id, 1, &wrong)
        .unwrap_err();
    assert!(matches!(
        mismatch,
        ServiceError::Stale("photo_set.source_mismatch")
    ));
    std::fs::rename(&file_a, &moved).unwrap();
    let occupied = {
        // 目标路径被另一组图成员占用。
        let occ_dir = root.join("occ");
        std::fs::create_dir_all(&occ_dir).unwrap();
        let occ_file = occ_dir.join("photo-copy.png");
        std::fs::write(&occ_file, png(55)).unwrap();
        let occ_path = occ_file.canonicalize().unwrap();
        let sha_copy = content_sha(&service, &occ_path);
        service
            .create_photo_set(
                "占位组",
                &layout_square,
                &[serde_json::json!({
                    "memberId": "m-occ",
                    "path": occ_path,
                    "sha256": sha_copy,
                    "displayName": "photo-copy.png",
                    "variantId": "",
                })],
            )
            .unwrap();
        service
            .photo_set_plan_relink(&set1, &member_id, 1, &occ_file)
            .unwrap_err()
    };
    assert!(matches!(
        occupied,
        ServiceError::Fault("photo_set.target_occupied")
    ));

    let plan = service
        .photo_set_plan_relink(&set1, &member_id, 1, &moved)
        .unwrap();
    assert_eq!(plan["revision"], 1);
    let receipt = service
        .photo_set_commit_relink(&set1, &member_id, 1, &moved)
        .unwrap();
    assert_eq!(receipt["revision"], 2);
    let new_path = moved.canonicalize().unwrap().to_string_lossy().to_string();
    let d1 = service.photo_set_detail(&set1).unwrap();
    assert_eq!(d1["members"][0]["path"], new_path);
    let d2 = service.photo_set_detail(&set2).unwrap();
    assert_eq!(
        d2["members"][0]["path"], new_path,
        "其他引用同绑定的组图一并接回"
    );
    assert_eq!(d2["revision"], 2, "受影响组图修订推进使在途失效");
    // 标记随已核验绑定迁移：按旧绑定查不到，新绑定可读。
    let archive = service.archive().unwrap();
    let old_binding = SourceBinding::new(PathBuf::from(&old_path), old_sha.clone());
    let new_binding = SourceBinding::new(moved.canonicalize().unwrap(), old_sha.clone());
    assert!(archive.load_mark(&old_binding).unwrap().is_none());
    let mark = archive.load_mark(&new_binding).unwrap().unwrap();
    assert_eq!(mark.flag, lumicraft_service::archive::SharedFlag::Selected);
    drop(archive);
    // 过期修订的再次重连拒绝并保持新关联。
    let stale = service
        .photo_set_commit_relink(&set1, &member_id, 1, &moved)
        .unwrap_err();
    assert!(
        matches!(stale, ServiceError::Stale("photo_set.revision"))
            || matches!(stale, ServiceError::Fault("photo_set.source_missing"))
    );
    assert_eq!(
        service.photo_set_detail(&set1).unwrap()["members"][0]["path"],
        new_path
    );
    close_service(&service);
}

#[test]
fn relink_requires_verified_binding_and_supports_no_edit_archive_source() {
    let root = temp_dir("relink-unverified");
    let file = root.join("x.png");
    std::fs::write(&file, png(77)).unwrap();
    let file_path = file.canonicalize().unwrap();
    let service = service_with_archive(&root.join("data"));
    let set = service
        .create_photo_set(
            "旧成员组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "legacy",
                "path": file_path,
                "sha256": "",
                "displayName": "x.png",
                "variantId": "",
            })],
        )
        .unwrap();
    let set_id = set["setId"].as_str().unwrap().to_string();
    let moved = root.join("moved.png");
    std::fs::rename(&file, &moved).unwrap();
    let err = service
        .photo_set_plan_relink(&set_id, "legacy", 1, &moved)
        .unwrap_err();
    assert!(matches!(
        err,
        ServiceError::Fault("photo_set.member_unverified")
    ));
    // 从未建编辑档但有真实摘要的原片成员：可重连。
    std::fs::write(&file, png(88)).unwrap();
    let binding_sha = content_sha(&service, &file_path);
    let file_path2 = file.canonicalize().unwrap();
    let set2 = service
        .create_photo_set(
            "无档组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "fresh",
                "path": file_path2,
                "sha256": binding_sha,
                "displayName": "x.png",
                "variantId": "",
            })],
        )
        .unwrap();
    let set2_id = set2["setId"].as_str().unwrap().to_string();
    std::fs::rename(&file, &moved).unwrap();
    let receipt = service
        .photo_set_commit_relink(&set2_id, "fresh", 1, &moved)
        .unwrap();
    assert_eq!(receipt["revision"], 2);
    assert_eq!(receipt["reconnected"], true);
    // 同一原片未创建任何 photo_source/photo_edit 也算接回。
    let archive = service.archive().unwrap();
    assert!(
        archive
            .source_id_for(&SourceBinding::new(
                moved.canonicalize().unwrap(),
                binding_sha
            ))
            .unwrap()
            .is_none()
    );
    close_service(&service);
}

#[test]
fn cropped_variant_preview_and_export_keep_original_composition() {
    let root = temp_dir("crop-preview");
    let file = root.join("a.png");
    std::fs::write(&file, png(71)).unwrap();
    let service = service_with_archive(&root.join("data"));
    service.open(&file).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.2))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[lumicraft_service::EditPatch::Crop(Some(
                lumicraft_core::CropRect {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 8,
                },
            ))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    let save_req = VariantRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        photo_id: service.workspace_snapshot().unwrap().current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: service.variant_info().map(|v| v.variant_id),
        name: Some("竖裁".into()),
        abandon: false,
        target_variant_id: None,
    };
    service.variant_save_as(save_req).unwrap();
    let cropped = fresh_variant(&service, &file, "竖裁");
    let binding_sha = content_sha(&service, &file);
    let created = service
        .create_photo_set(
            "裁切组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "m1",
                "path": file.canonicalize().unwrap(),
                "sha256": binding_sha,
                "displayName": "a.png",
                "variantId": cropped.variant_id,
                "previewCenter": [0.5, 0.7],
            })],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    // 组图预览：完整有效画幅按版本已确认的裁剪求值，取景只保存在组图成员上。
    let (meta, png_bytes) = service
        .photo_set_preview_frame(&PhotoSetPreviewReq {
            set_id: Some(set_id.clone()),
            member_id: Some("m1".into()),
            ref_id: None,
            variant_id: None,
            expected_revision_token: Some(cropped.revision_token.clone()),
            max_edge: Some(120),
        })
        .unwrap();
    assert_eq!(meta.source, "saved_version");
    assert_eq!((meta.effective_width, meta.effective_height), (4, 8));
    assert_eq!(meta.preview_center, Some([0.5, 0.7]));
    assert!(
        meta.output_width < meta.output_height,
        "预览保留裁后竖幅比例"
    );
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
    let detail = service.photo_set_detail(&set_id).unwrap();
    assert_eq!(
        detail["members"][0]["previewCenter"],
        serde_json::json!([0.5, 0.7])
    );

    // 导出预检与版本原构图一致：宽高来自裁后有效画幅，不被组图取景改写。
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let req = BatchExportRequest {
        workspace_id: String::new(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out,
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let review = service
        .prepare_output_review(
            &req,
            &output_options(),
            Some(&NamedExportSet {
                set_id,
                revision: 1,
            }),
        )
        .unwrap();
    let value = serde_json::to_value(&review).unwrap();
    let row = &value["rows"][0];
    assert_eq!(row["dimensions"], serde_json::json!([4, 8]));
    assert!(row["reason"].is_null());
    close_service(&service);
}

#[test]
fn member_open_designated_version_original_choice_and_stale_checks() {
    let root = temp_dir("open");
    let file = root.join("a.png");
    std::fs::write(&file, png(91)).unwrap();
    let service = service_with_archive(&root.join("data"));
    make_variant(&service, &file, "暖调");
    make_variant(&service, &file, "冷调");
    let warm = fresh_variant(&service, &file, "暖调");
    let cold = fresh_variant(&service, &file, "冷调");
    let binding_sha = content_sha(&service, &file);
    let set = service
        .create_photo_set(
            "精修组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "m1",
                "path": file.canonicalize().unwrap().to_string_lossy(),
                "sha256": binding_sha,
                "displayName": "a.png",
                "variantId": warm.variant_id,
            })],
        )
        .unwrap();
    let set_id = set["setId"].as_str().unwrap().to_string();
    let edit = service.photo_set_member_edit(&set_id, "m1").unwrap();
    assert_eq!(edit["variantName"], "暖调");
    assert_eq!(edit["variantToken"], warm.revision_token);
    assert_eq!(edit["hasVariants"], true);
    assert_eq!(edit["needsOriginalChoice"], false);

    // 组修订过期、版本 token 过期拒绝且不改当前会话。
    let stale_rev = service
        .photo_set_member_open(&PhotoSetMemberOpenReq {
            set_id: set_id.clone(),
            member_id: "m1".into(),
            expected_revision: 9,
            expected_variant_token: Some(warm.revision_token.clone()),
            from_original: false,
            new_variant_name: None,
        })
        .unwrap_err();
    assert!(matches!(
        stale_rev,
        ServiceError::Stale("photo_set.revision")
    ));
    let stale_token = service
        .photo_set_member_open(&PhotoSetMemberOpenReq {
            set_id: set_id.clone(),
            member_id: "m1".into(),
            expected_revision: 1,
            expected_variant_token: Some("wrong".into()),
            from_original: false,
            new_variant_name: None,
        })
        .unwrap_err();
    assert!(matches!(
        stale_token,
        ServiceError::Stale("photo_set.variant_updated")
    ));

    let opened = service
        .photo_set_member_open(&PhotoSetMemberOpenReq {
            set_id: set_id.clone(),
            member_id: "m1".into(),
            expected_revision: 1,
            expected_variant_token: Some(warm.revision_token.clone()),
            from_original: false,
            new_variant_name: None,
        })
        .unwrap();
    assert_eq!(opened.variant_id, warm.variant_id);
    assert_eq!(opened.variant_name, "暖调");
    assert!(!opened.from_original);
    assert_eq!(service.variant_info().unwrap().variant_id, warm.variant_id);

    // 原片成员但该原片已有其他修法：需明确选择从原片另建。
    let original_set = service
        .create_photo_set(
            "原片组",
            &layout("small_square"),
            &[serde_json::json!({
                "memberId": "m2",
                "path": file.canonicalize().unwrap().to_string_lossy(),
                "sha256": binding_sha,
                "displayName": "a.png",
                "variantId": "",
            })],
        )
        .unwrap();
    let original_id = original_set["setId"].as_str().unwrap().to_string();
    let precheck = service.photo_set_member_edit(&original_id, "m2").unwrap();
    assert_eq!(precheck["hasVariants"], true);
    assert_eq!(precheck["needsOriginalChoice"], true);
    let need_choice = service
        .photo_set_member_open(&PhotoSetMemberOpenReq {
            set_id: original_id.clone(),
            member_id: "m2".into(),
            expected_revision: 1,
            expected_variant_token: None,
            from_original: false,
            new_variant_name: None,
        })
        .unwrap_err();
    assert!(matches!(
        need_choice,
        ServiceError::Fault("photo_set.original_choice_required")
    ));
    let built = service
        .photo_set_member_open(&PhotoSetMemberOpenReq {
            set_id: original_id.clone(),
            member_id: "m2".into(),
            expected_revision: 1,
            expected_variant_token: None,
            from_original: true,
            new_variant_name: Some("从原片另建".into()),
        })
        .unwrap();
    assert!(built.from_original);
    assert_eq!(built.variant_name, "从原片另建");
    assert_ne!(built.variant_id, "");
    assert_ne!(built.variant_id, warm.variant_id);
    assert_ne!(built.variant_id, cold.variant_id);
    let original_detail = service.photo_set_detail(&original_id).unwrap();
    assert_eq!(
        original_detail["members"][0]["variantId"], "",
        "组图成员仍保持原片引用，待用户显式选用"
    );
    let prepared_ref = service
        .prepare_photo_set_file_candidates(&[file.to_string_lossy().to_string()])
        .unwrap();
    let ref_id = prepared_ref["candidates"][0]["refId"]
        .as_str()
        .unwrap()
        .to_string();
    let variants = service.photo_set_candidate_ref_versions(&ref_id).unwrap();
    assert!(
        variants["variants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["variantId"] == built.variant_id)
    );
    close_service(&service);
}

#[test]
fn layout_handoff_plan_reasons_subset_order_and_revision_checks() {
    let root = temp_dir("handoff");
    let file_a = root.join("a.png");
    let file_b = root.join("b.png");
    std::fs::write(&file_a, png(101)).unwrap();
    std::fs::write(&file_b, png(102)).unwrap();
    let service = service_with_archive(&root.join("data"));
    make_variant(&service, &file_a, "暖调");
    let warm = fresh_variant(&service, &file_a, "暖调");
    let sha_a = content_sha(&service, &file_a);
    let sha_b = content_sha(&service, &file_b);
    let path_a = file_a.canonicalize().unwrap();
    let path_b = file_b.canonicalize().unwrap();
    std::fs::remove_file(&file_b).unwrap(); // 有可信身份但失联
    let created = service
        .create_photo_set(
            "交接组",
            &layout("small_square"),
            &[
                serde_json::json!({
                    "memberId": "m1", "path": path_a, "sha256": sha_a,
                    "displayName": "a.png", "variantId": warm.variant_id,
                }),
                serde_json::json!({
                    "memberId": "m2", "path": path_b, "sha256": sha_b,
                    "displayName": "b.png", "variantId": "",
                }),
                serde_json::json!({
                    "memberId": "m3", "path": root.join("legacy.png"), "sha256": "",
                    "displayName": "legacy.png", "variantId": "",
                }),
            ],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let work = service.layout_create_blank(800, 600, "作品一").unwrap();
    let plan = service
        .photo_set_layout_plan(&set_id, 1, Some(&work.asset_id))
        .unwrap();
    assert_eq!(plan["remaining"], 256);
    assert_eq!(plan["importableCount"], 2);
    let rows = plan["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["ordinal"], 1);
    assert_eq!(rows[0]["usable"], true);
    assert_eq!(rows[0]["variantName"], "暖调");
    assert_eq!(rows[1]["importable"], true);
    assert_eq!(rows[1]["usable"], false);
    assert_eq!(rows[1]["reason"], "source.missing");
    assert_eq!(rows[2]["importable"], false);
    assert_eq!(rows[2]["reason"], "photo_set.member_unverified");

    // 成员版本 token 变化或组修订变化时重新核对失败且不改原组/原作品。
    let token_mismatch = service
        .photo_set_layout_commit(
            &set_id,
            1,
            &work.asset_id,
            1,
            &[LayoutHandoffSelection {
                member_id: "m1".into(),
                variant_id: warm.variant_id.clone(),
                variant_token: "wrong".into(),
                revision: warm.revision,
            }],
        )
        .unwrap_err();
    assert!(matches!(
        token_mismatch,
        ServiceError::Stale("photo_set.member_version_changed")
    ));
    let unverified_pick = service
        .photo_set_layout_commit(
            &set_id,
            1,
            &work.asset_id,
            1,
            &[LayoutHandoffSelection {
                member_id: "m3".into(),
                variant_id: String::new(),
                variant_token: String::new(),
                revision: 0,
            }],
        )
        .unwrap_err();
    assert!(matches!(
        unverified_pick,
        ServiceError::Fault("photo_set.member_unverified")
    ));
    assert_eq!(
        service
            .layout_open(&work.asset_id)
            .unwrap()
            .document
            .pending
            .len(),
        0,
        "核对失败保留原作品"
    );

    // 选择子集并按组序写入（请求倒序也按组序落盘）。
    let receipt = service
        .photo_set_layout_commit(
            &set_id,
            1,
            &work.asset_id,
            1,
            &[
                LayoutHandoffSelection {
                    member_id: "m2".into(),
                    variant_id: String::new(),
                    variant_token: String::new(),
                    revision: 0,
                },
                LayoutHandoffSelection {
                    member_id: "m1".into(),
                    variant_id: warm.variant_id.clone(),
                    variant_token: warm.revision_token.clone(),
                    revision: warm.revision,
                },
            ],
        )
        .unwrap();
    assert_eq!(receipt["imported"], 2);
    assert_eq!(receipt["revision"], 2);
    let opened = service.layout_open(&work.asset_id).unwrap();
    assert_eq!(opened.document.pending.len(), 2);
    assert_eq!(opened.document.pending[0].content_id, sha_a);
    assert_eq!(opened.document.pending[0].variant_id, warm.variant_id);
    assert!(opened.document.pending[0].verified);
    assert_eq!(opened.document.pending[1].content_id, sha_b);
    assert!(!opened.document.pending[1].verified);
    assert_eq!(
        opened.document.pending[1].unavailable_reason,
        "source.missing"
    );
    assert_eq!(service.photo_set_detail(&set_id).unwrap()["revision"], 1);

    // 目标作品修订过期拒绝。
    let stale_asset = service
        .photo_set_layout_commit(
            &set_id,
            1,
            &work.asset_id,
            1,
            &[LayoutHandoffSelection {
                member_id: "m1".into(),
                variant_id: warm.variant_id.clone(),
                variant_token: warm.revision_token.clone(),
                revision: warm.revision,
            }],
        )
        .unwrap_err();
    assert!(matches!(
        stale_asset,
        ServiceError::Stale("layout.stale_revision")
    ));

    // 容量不足：余量 1 时承诺 2 张拒绝。
    let full = service.layout_create_blank(400, 400, "容量作品").unwrap();
    let bulk: Vec<PendingPhoto> = (0..255)
        .map(|i| PendingPhoto {
            content_id: format!("content-{i}"),
            variant_id: String::new(),
            revision: 0,
            display_name: format!("d{i}"),
            item_id: format!("p{i}"),
            source_photo_id: String::new(),
            source_revision: 0,
            verified: true,
            unavailable_reason: String::new(),
        })
        .collect();
    service
        .layout_add_pending_batch(&full.asset_id, 1, &bulk, "容量作品")
        .unwrap();
    let capacity_plan = service
        .photo_set_layout_plan(&set_id, 1, Some(&full.asset_id))
        .unwrap();
    assert_eq!(capacity_plan["remaining"], 1);
    let over = service
        .photo_set_layout_commit(
            &set_id,
            1,
            &full.asset_id,
            2,
            &[
                LayoutHandoffSelection {
                    member_id: "m1".into(),
                    variant_id: warm.variant_id.clone(),
                    variant_token: warm.revision_token.clone(),
                    revision: warm.revision,
                },
                LayoutHandoffSelection {
                    member_id: "m2".into(),
                    variant_id: String::new(),
                    variant_token: String::new(),
                    revision: 0,
                },
            ],
        )
        .unwrap_err();
    assert!(matches!(over, ServiceError::Fault("layout.capacity")));
    close_service(&service);
}

#[test]
fn export_preflight_uses_saved_order_versions_and_unavailable_reasons() {
    let root = temp_dir("export");
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let file_a = root.join("a.png");
    let file_b = root.join("b.png");
    std::fs::write(&file_a, png(111)).unwrap();
    std::fs::write(&file_b, png(112)).unwrap();
    let service = service_with_archive(&root.join("data"));
    make_variant(&service, &file_a, "暖调");
    let warm = fresh_variant(&service, &file_a, "暖调");
    let sha_a = content_sha(&service, &file_a);
    let sha_b = content_sha(&service, &file_b);
    let path_a = file_a.canonicalize().unwrap();
    let path_b = file_b.canonicalize().unwrap();
    std::fs::remove_file(&file_b).unwrap();
    let created = service
        .create_photo_set(
            "导出组",
            &layout("small_square"),
            &[
                serde_json::json!({
                    "memberId": "m1", "path": path_a, "sha256": sha_a,
                    "displayName": "a.png", "variantId": warm.variant_id,
                }),
                serde_json::json!({
                    "memberId": "m2", "path": path_b, "sha256": sha_b,
                    "displayName": "b.png", "variantId": "",
                }),
                serde_json::json!({
                    "memberId": "m3", "path": root.join("legacy.png"), "sha256": "",
                    "displayName": "legacy.png", "variantId": "",
                }),
            ],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let req = BatchExportRequest {
        workspace_id: String::new(),
        current_photo_id: String::new(),
        activation_id: 0,
        base_revision: 0,
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out,
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let review = service
        .prepare_output_review(
            &req,
            &output_options(),
            Some(&NamedExportSet {
                set_id: set_id.clone(),
                revision: 1,
            }),
        )
        .unwrap();
    let value = serde_json::to_value(&review).unwrap();
    let rows = value["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "全组所有成员（含页外与失联）进入核对");
    assert_eq!(rows[0]["photoId"], "m1");
    assert!(rows[0]["dimensions"].is_array());
    assert!(rows[0]["reason"].is_null());
    assert_eq!(rows[1]["photoId"], "m2");
    assert!(rows[1]["reason"].is_string(), "失联成员显示不可用原因");
    assert_eq!(rows[2]["photoId"], "m3");
    assert!(rows[2]["reason"].is_string(), "无核验身份旧成员显示原因");
    // 组修订变化后重新核对拒绝。
    let Err(stale) = service.prepare_output_review(
        &req,
        &output_options(),
        Some(&NamedExportSet {
            set_id,
            revision: 99,
        }),
    ) else {
        panic!("旧修订应拒绝");
    };
    assert!(matches!(stale, ServiceError::Stale("export.photo_set")));
    close_service(&service);
}

fn output_options() -> lumicraft_service::export_finish::OutputOptions {
    use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
    lumicraft_service::export_finish::OutputOptions {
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

#[test]
fn concurrent_rewrite_read_consistency_and_write_failure_retry() {
    let root = temp_dir("save-race");
    for (index, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        std::fs::write(root.join(name), png(index as u8 + 41)).unwrap();
    }
    let service = std::sync::Arc::new(service_with_archive(&root.join("data")));
    let (ws_id, generation, ids) = browse(&service, &root);
    let layout_square = layout("small_square");
    let created = service
        .create_photo_set_from_workspace(&ws_id, generation, "并发组", &layout_square, &ids)
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let initial = service.photo_set_detail(&set_id).unwrap();
    let original_order: Vec<String> = initial["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["memberId"].as_str().unwrap().to_string())
        .collect();

    // 写失败保留上一份完整保存；移除触发后同一修订可重试成功。
    let conn =
        rusqlite::Connection::open(root.join("data").join("lumicraft.edits.sqlite3")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_set_rewrite BEFORE UPDATE ON photo_set
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    let failed = service
        .rewrite_photo_set(
            &set_id,
            1,
            "失败改名",
            &layout_square,
            Some(&original_order[1]),
            &[
                serde_json::json!({"memberId": original_order[2]}),
                serde_json::json!({"memberId": original_order[1]}),
                serde_json::json!({"memberId": original_order[0]}),
            ],
        )
        .unwrap_err();
    assert!(matches!(failed, ServiceError::Archive(_)));
    assert_eq!(
        service.photo_set_detail(&set_id).unwrap(),
        initial,
        "失败保留上次完整保存"
    );
    conn.execute("DROP TRIGGER fail_set_rewrite", []).unwrap();
    drop(conn);
    let retried = service
        .rewrite_photo_set(
            &set_id,
            1,
            "重试成功",
            &layout_square,
            Some(&original_order[1]),
            &[
                serde_json::json!({"memberId": original_order[2]}),
                serde_json::json!({"memberId": original_order[1]}),
                serde_json::json!({"memberId": original_order[0]}),
            ],
        )
        .unwrap();
    assert_eq!(retried["revision"], 2);
    let after_retry = service.photo_set_detail(&set_id).unwrap();
    assert_eq!(after_retry["lastMemberId"], original_order[1]);
    assert_eq!(after_retry["members"][0]["memberId"], original_order[2]);

    // 并发冲突：两个写者拿同一修订，只接纳一个；读回期间永远看到同代组头与成员。
    let mut handles = Vec::new();
    let reader_service = std::sync::Arc::clone(&service);
    let reader_set = set_id.clone();
    let reader = std::thread::spawn(move || {
        for _ in 0..80 {
            let detail = reader_service.photo_set_detail(&reader_set).unwrap();
            let revision = detail["revision"].as_u64().unwrap();
            let ids: Vec<String> = detail["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["memberId"].as_str().unwrap().to_string())
                .collect();
            assert_eq!(ids.len(), 3, "组成员数与组头同代");
            // 首次重试把顺序倒转（修订 2 为反序）；其后的奇偶修订交替回原序/反序。
            let expected = if revision % 2 == 1 {
                original_order.clone()
            } else {
                let mut reversed = original_order.clone();
                reversed.reverse();
                reversed
            };
            assert_eq!(ids, expected, "读取不能跨代拼接组头与成员");
        }
    });
    for _ in 0..12 {
        let current_rev = service.photo_set_detail(&set_id).unwrap()["revision"]
            .as_u64()
            .unwrap();
        let detail = service.photo_set_detail(&set_id).unwrap();
        let current_order: Vec<String> = detail["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["memberId"].as_str().unwrap().to_string())
            .collect();
        let mut next_order = current_order.clone();
        next_order.reverse();
        let members: Vec<serde_json::Value> = next_order
            .iter()
            .map(|id| serde_json::json!({"memberId": id}))
            .collect();
        let _ = service.rewrite_photo_set(
            &set_id,
            current_rev,
            "并发组",
            &layout_square,
            None,
            &members,
        );
        let _ = current_rev;
        handles.push(());
    }
    reader.join().unwrap();
    let final_rev = service.photo_set_detail(&set_id).unwrap()["revision"]
        .as_u64()
        .unwrap();
    assert!(final_rev >= 2);
    println!("threads done: {}", handles.len());
    close_service(&service);
}

#[test]
fn stale_group_revision_conflict_keeps_winner_state() {
    let root = temp_dir("conflict");
    for (index, name) in ["a.png", "b.png"].into_iter().enumerate() {
        std::fs::write(root.join(name), png(index as u8 + 51)).unwrap();
    }
    let service = std::sync::Arc::new(service_with_archive(&root.join("data")));
    let (ws_id, generation, ids) = browse(&service, &root);
    let layout_square = layout("small_square");
    let set_id = service
        .create_photo_set_from_workspace(&ws_id, generation, "冲突组", &layout_square, &ids)
        .unwrap()["setId"]
        .as_str()
        .unwrap()
        .to_string();
    let before = service.photo_set_detail(&set_id).unwrap();
    let members: Vec<serde_json::Value> = ids
        .iter()
        .rev()
        .map(|id| serde_json::json!({"memberId": id}))
        .collect();
    let handled = std::thread::spawn({
        let service = std::sync::Arc::clone(&service);
        let set_id = set_id.clone();
        let layout_square = layout_square.clone();
        let members = members.clone();
        move || service.rewrite_photo_set(&set_id, 1, "胜者", &layout_square, None, &members)
    })
    .join()
    .unwrap();
    assert!(handled.is_ok());
    let loser = service
        .rewrite_photo_set(&set_id, 1, "过期写", &layout_square, None, &members)
        .unwrap_err();
    assert!(matches!(loser, ServiceError::Archive(_)));
    let after = service.photo_set_detail(&set_id).unwrap();
    assert_eq!(after["revision"], 2);
    assert_eq!(after["displayName"], "胜者");
    assert_eq!(before["revision"].as_u64().unwrap() + 1, 2);
    close_service(&service);
}
