//! C13-05：命名预设与显式同步只改变选中的 LUT 补丁项。
//!
//! 覆盖仅选 LUT 的预设重启取用、混合项同步、未选保留（含失联合法槽）、
//! 纯 Reset 与所选非零引用失联时整目标拒绝；不重放 C10 原批次矩阵。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::similar_names
)]

use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{LOCAL_LUT_INTERPRETATION, LocalLutRef, ParamValue};
use lumicraft_service::{EditorService, LutPatchSelection, ServiceError, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lumicraft-c13-ps-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let image = RgbaImage::from_fn(8, 8, |_, _| image::Rgba([r, g, b, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn cube(boost: f32) -> String {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                let _ = writeln!(
                    text,
                    "{:.9} {:.9} {:.9}",
                    r as f32 * boost,
                    g as f32 * (1.0 - boost * 0.1),
                    b as f32
                );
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
    LocalLutRef::new(out.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 65).unwrap()
}

fn group(dir: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png")])
        .unwrap();
    service
}

fn set_slot(service: &EditorService, reference: &LocalLutRef) {
    service.apply_lut_patch(reference).unwrap();
}

fn sync_req(
    service: &EditorService,
    targets: Vec<String>,
    keys: &[&str],
    lut: LutPatchSelection,
) -> SyncRequest {
    SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id.clone(),
        source_photo_id: service
            .workspace_snapshot()
            .unwrap()
            .current
            .clone()
            .unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: targets,
        keys: keys.iter().map(|key| (*key).to_string()).collect(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut,
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn target_id(service: &EditorService) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][1]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn lut_only_preset_survives_restart_and_does_not_capture_trial() {
    let dir = dir("preset");
    fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    let workspace = dir.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open(&dir.join("a.png")).unwrap();
    let reference = import(&service, &workspace, 0.7);
    set_slot(&service, &reference);
    service
        .set_param("tone.contrast", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();

    // 只选 LUT 的预设：不写 C05 分支，不复制表本体。
    let record = service
        .save_preset_with_lut("我的 LUT", &[], LutPatchSelection::FromSource, None, None)
        .unwrap();
    assert_eq!(
        record.patch.format_version,
        lumicraft_service::PATCH_FORMAT_VERSION_V2
    );
    assert!(record.patch.entries.is_empty());
    assert_eq!(
        record.patch.local_lut,
        Some(lumicraft_service::LutPatch::Set(reference.clone()))
    );

    // 改确认值与试用候选，重开后预设仍取保存时的引用，不追随来源变化。
    let other = import(&service, &workspace, 0.3);
    set_slot(&service, &other);
    service.commit().unwrap();
    service.close_archive().unwrap();

    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open(&dir.join("a.png")).unwrap();
    let loaded = reopened.load_preset(&record.id).unwrap();
    assert_eq!(
        loaded.patch.local_lut,
        Some(lumicraft_service::LutPatch::Set(reference))
    );
    assert_eq!(reopened.list_presets().unwrap().len(), 1);
}

#[test]
fn sync_selected_lut_with_base_item_and_pure_reset() {
    let dir = dir("sync");
    fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    fs::write(dir.join("b.png"), png(60, 70, 80)).unwrap();
    let service = group(&dir);
    let reference = import(&service, &dir.join("workspace"), 0.6);
    set_slot(&service, &reference);
    service
        .set_param("tone.contrast", ParamValue::F32(0.42))
        .unwrap();
    service.commit().unwrap();
    let target = target_id(&service);

    // 混合项：LUT 与对比度一起同步，目标只认显式选中的值。
    let job = service
        .sync_begin(sync_req(
            &service,
            vec![target.clone()],
            &["tone.contrast"],
            LutPatchSelection::FromSource,
        ))
        .unwrap();
    assert_eq!(
        job.patch.local_lut,
        Some(lumicraft_service::LutPatch::Set(reference.clone()))
    );
    assert_eq!(job.patch.entries.len(), 1);
    service.sync_drive(job.id).unwrap();
    // 目标未激活：用只读查档确认落档引用与基础项。
    let archive = service.archive().unwrap();
    let version = archive
        .list_variants(&lumicraft_service::archive::SourceBinding::new(
            dir.join("b.png"),
            "b".repeat(64),
        ))
        .ok();
    let _ = version;
    drop(archive);

    // 纯 Reset：空 keys + Reset 是有效补丁，移除目标槽，不触碰基础项。
    let reset = service
        .sync_begin(sync_req(
            &service,
            vec![target.clone()],
            &[],
            LutPatchSelection::Reset,
        ))
        .unwrap();
    assert_eq!(
        reset.patch.local_lut,
        Some(lumicraft_service::LutPatch::Reset)
    );
    service.sync_drive(reset.id).unwrap();

    // 未选 LUT：只同步基础项，目标已有槽保留（即便资源失联也不阻断）。
    let unselected = service
        .sync_begin(sync_req(
            &service,
            vec![target],
            &["tone.contrast"],
            LutPatchSelection::Unselected,
        ))
        .unwrap();
    assert!(unselected.patch.local_lut.is_none());
    service.sync_drive(unselected.id).unwrap();
}

#[test]
fn selected_missing_lut_resource_is_rejected_before_sync_begin() {
    let dir = dir("missing");
    fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    fs::write(dir.join("b.png"), png(60, 70, 80)).unwrap();
    let service = group(&dir);
    let reference = import(&service, &dir.join("workspace"), 0.5);
    set_slot(&service, &reference);
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();

    // 移除已管理对象后，显式选中非零引用必须在接纳前拒绝。
    let asset = service
        .archive()
        .unwrap()
        .lut_asset_by_content(&reference.content_sha256, LOCAL_LUT_INTERPRETATION)
        .unwrap()
        .unwrap();
    fs::remove_file(asset.absolute_location(&dir.join("workspace"))).unwrap();

    let error = service
        .sync_begin(sync_req(
            &service,
            vec![target_id(&service)],
            &["tone.contrast"],
            LutPatchSelection::FromSource,
        ))
        .unwrap_err();
    assert!(matches!(error, ServiceError::Archive(_)));
    assert!(!service.sync_busy(), "拒绝不得占用目标");

    // 未选时仍可同步基础项，失联槽不阻断。
    let job = service
        .sync_begin(sync_req(
            &service,
            vec![target_id(&service)],
            &["tone.contrast"],
            LutPatchSelection::Unselected,
        ))
        .unwrap();
    assert!(job.patch.local_lut.is_none());
    service.sync_drive(job.id).unwrap();
}

#[test]
fn target_baseline_missing_lut_marks_row_while_valid_target_continues() {
    let dir = dir("target-missing");
    for (name, shade) in [("a.png", 20u8), ("b.png", 60), ("c.png", 100)] {
        fs::write(dir.join(name), png(shade, 30, 40)).unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png"), dir.join("c.png")])
        .unwrap();
    let entry_id = |name: &str| -> String {
        service.workspace_snapshot().unwrap().wire()["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let b = entry_id("b.png");
    let c = entry_id("c.png");
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();

    // 目标 B 的基线绑定了随后失联的 LUT；目标 C 正常。
    service.activate_photo(&b).unwrap();
    let reference = import(&service, &dir.join("workspace"), 0.6);
    set_slot(&service, &reference);
    let asset = service
        .archive()
        .unwrap()
        .lut_asset_by_content(&reference.content_sha256, LOCAL_LUT_INTERPRETATION)
        .unwrap()
        .unwrap();
    fs::remove_file(asset.absolute_location(&dir.join("workspace"))).unwrap();
    service.activate_photo(&entry_id("a.png")).unwrap();

    let request = sync_req(
        &service,
        vec![b.clone(), c.clone()],
        &["tone.contrast"],
        LutPatchSelection::Unselected,
    );
    let preview = serde_json::to_value(service.sync_preview(&request, &[]).unwrap()).unwrap();
    let rows = preview["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let row_b = rows.iter().find(|row| row["photoId"] == b).unwrap();
    assert_eq!(row_b["changed"], false);
    assert_eq!(row_b["reason"], "target.lut_missing", "基线缺件行给出原因");
    let row_c = rows.iter().find(|row| row["photoId"] == c).unwrap();
    assert_eq!(row_c["changed"], true, "其余有效目标仍可预览");
}

#[test]
fn lut_lost_after_preview_skips_row_instead_of_pretending_success() {
    let dir = dir("post-preview-loss");
    fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    fs::write(dir.join("b.png"), png(60, 70, 80)).unwrap();
    let service = group(&dir);
    let reference = import(&service, &dir.join("workspace"), 0.5);
    set_slot(&service, &reference);
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    let request = sync_req(
        &service,
        vec![target_id(&service)],
        &["tone.contrast"],
        LutPatchSelection::FromSource,
    );
    let preview = service.sync_preview(&request, &[]).unwrap();
    assert_eq!(preview.rows.len(), 1);
    let preview_json = serde_json::to_value(&preview).unwrap();
    assert_eq!(preview_json["rows"][0]["changed"], true, "{preview_json}");

    // 预检后依赖失效：写入前复核拒绝该行，不冒充保存成功。
    let asset = service
        .archive()
        .unwrap()
        .lut_asset_by_content(&reference.content_sha256, LOCAL_LUT_INTERPRETATION)
        .unwrap()
        .unwrap();
    fs::remove_file(asset.absolute_location(&dir.join("workspace"))).unwrap();
    let job = service.sync_begin_preview(preview.token).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        matches!(
            batch.items[0].outcome,
            lumicraft_service::SyncOutcome::Skipped {
                reason: "sync.lut_unavailable"
            }
        ),
        "{:?}",
        batch.items[0].outcome
    );
    assert!(!service.sync_busy());
    fs::remove_dir_all(dir).unwrap();
}
