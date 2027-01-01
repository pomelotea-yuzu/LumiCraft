//! V4-22/任务 6 · 目标库比较与冲突计划：同名异内容、不同修法、复用与跳过、另名路径、
//! 同表不同 LUT 解释与同字节独立原片下的基线/歧义诊断。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{LOCAL_LUT_INTERPRETATION, LUT_INTERPRETATION_SRGB_LINEAR, LocalLutRef};
use lumicraft_service::backup::selective::{
    PlanAction, PlanRename, SelectivePlan, SelectivePlanReq,
};
use lumicraft_service::{EditorService, ParamValue, SaveState};
use rusqlite::{Connection, params};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-plan-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cube_text(seed: u8) -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    for r in 0..2u8 {
        for g in 0..2u8 {
            for b in 0..2u8 {
                let _ = writeln!(
                    out,
                    "{:.4} {:.4} {:.4}",
                    f32::from(r) * 0.5 + f32::from(seed) * 0.02,
                    f32::from(g) * 0.4 + f32::from(seed) * 0.01,
                    f32::from(b) * 0.3 + 0.05
                );
            }
        }
    }
    out
}

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let img = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn flush_saved(service: &EditorService) -> u64 {
    match service.flush_saves(Duration::from_secs(15)) {
        SaveState::Saved { revision } => revision,
        other => panic!("保存未落定: {other:?}"),
    }
}

fn apply_cube(service: &EditorService, cube: &Path, name: &str, strength: u8) -> String {
    let imported = service.lut_library().unwrap().import(cube, name).unwrap();
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        strength,
    )
    .unwrap();
    service.apply_lut_patch(&reference).unwrap();
    flush_saved(service);
    imported.asset.content_sha256
}

fn workspace_db(workspace: &Path) -> PathBuf {
    workspace.join("lumicraft.edits.sqlite3")
}

struct BackupInfo {
    dir: PathBuf,
    bundle: PathBuf,
    shot_path: PathBuf,
    shot_sha: String,
    variant_path: PathBuf,
    variant_sha: String,
    reuse_path: PathBuf,
    reuse_sha: String,
    base_path: PathBuf,
    base_sha: String,
    base_copy_path: PathBuf,
    lut1_cube: PathBuf,
    lut1_sha: String,
    lut2_cube: PathBuf,
    lut3_cube: PathBuf,
    lut3_sha: String,
}

fn build_backup(tag: &str) -> BackupInfo {
    let dir = workdir(tag);
    let shared = dir.join("shared");
    let look_dir = dir.join("looks");
    fs::create_dir_all(&shared).unwrap();
    fs::create_dir_all(&look_dir).unwrap();

    let shot_path = shared.join("photo.png");
    let shot_bytes = png(24, 16, [40, 60, 80]);
    fs::write(&shot_path, &shot_bytes).unwrap();
    let shot_sha = lumicraft_service::backup::file_sha256_from_bytes(&shot_bytes);

    let variant_path = shared.join("variant.png");
    let variant_bytes = png(24, 16, [180, 60, 40]);
    fs::write(&variant_path, &variant_bytes).unwrap();
    let variant_sha = lumicraft_service::backup::file_sha256_from_bytes(&variant_bytes);

    let reuse_path = shared.join("reuse.png");
    let reuse_bytes = png(24, 16, [30, 150, 60]);
    fs::write(&reuse_path, &reuse_bytes).unwrap();
    let reuse_sha = lumicraft_service::backup::file_sha256_from_bytes(&reuse_bytes);

    let base_path = shared.join("base.png");
    let base_bytes = png(24, 16, [120, 120, 200]);
    fs::write(&base_path, &base_bytes).unwrap();
    let base_sha = lumicraft_service::backup::file_sha256_from_bytes(&base_bytes);
    let base_copy_path = shared.join("base_copy.png");

    let lut1_cube = look_dir.join("lut1.cube");
    fs::write(&lut1_cube, cube_text(1)).unwrap();
    let lut2_cube = look_dir.join("lut2.cube");
    fs::write(&lut2_cube, cube_text(2)).unwrap();
    let lut3_cube = look_dir.join("lut3.cube");
    fs::write(&lut3_cube, cube_text(3)).unwrap();

    let data_root = dir.join("source-data");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();

    // 1) 同名异内容原片 + 同名异内容/不同解释 LUT。
    service.open(&shot_path).unwrap();
    let lut1_sha = apply_cube(&service, &lut1_cube, "同名LUT", 80);
    let binding = service.layout_freeze_current_source().unwrap();
    let created = service.layout_create_blank(200, 120, "同名作品").unwrap();
    service
        .layout_add_frame(&created.asset_id, created.revision, binding, "同名作品")
        .unwrap();

    // 2) 同一原片不同修法：目标库同一来源绑定已有另一份编辑。
    service.open(&variant_path).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    flush_saved(&service);

    // 3) 目标库已有可证明相同的修订与受管 LUT：应复用目标实际身份。
    service.open(&reuse_path).unwrap();
    let lut3_sha = apply_cube(&service, &lut3_cube, "已导入LUT", 65);

    // 4) 原片基线画框：冻结时修订为 0。
    service.open(&base_path).unwrap();
    let baseline_binding = service.layout_freeze_current_source().unwrap();
    assert_eq!(baseline_binding.revision, 0);
    let baseline_work = service.layout_create_blank(200, 120, "基线作品").unwrap();
    service
        .layout_add_frame(
            &baseline_work.asset_id,
            baseline_work.revision,
            baseline_binding,
            "基线作品",
        )
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.2))
        .unwrap();
    service.commit().unwrap();
    flush_saved(&service);

    let bundle = dir.join("exports/bundle-plan");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    service
        .bundle_publish(&bundle, true, &BTreeMap::new())
        .unwrap();
    service.close_archive().unwrap();
    drop(service);

    BackupInfo {
        dir,
        bundle,
        shot_path,
        shot_sha,
        variant_path,
        variant_sha,
        reuse_path,
        reuse_sha,
        base_path,
        base_sha,
        base_copy_path,
        lut1_cube,
        lut1_sha,
        lut2_cube,
        lut3_cube,
        lut3_sha,
    }
}

struct Target {
    data_root: PathBuf,
    workspace: PathBuf,
    service: EditorService,
    reuse_variant_id: String,
    lut3_asset_id: String,
    lut1_asset_id: String,
    _lut2_asset_id: String,
}

fn setup_target(backup: &BackupInfo) -> Target {
    let data_root = backup.dir.join("target-data");
    let workspace = data_root.join("workspace");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();

    // 同名异内容原片：同一路径写入不同字节。
    fs::write(&backup.shot_path, png(24, 16, [90, 10, 10])).unwrap();
    service.open(&backup.shot_path).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    flush_saved(&service);

    // 同一原片不同修法：同一路径同一字节，目标库已有另一份编辑。
    service.open(&backup.variant_path).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.5))
        .unwrap();
    service.commit().unwrap();
    flush_saved(&service);

    // 复用的受管 LUT 与相同照片修订。
    let imported_l3 = service
        .lut_library()
        .unwrap()
        .import(&backup.lut3_cube, "已导入LUT")
        .unwrap();
    assert_eq!(
        imported_l3.asset.content_sha256.to_ascii_lowercase(),
        backup.lut3_sha.to_ascii_lowercase()
    );
    service.open(&backup.reuse_path).unwrap();
    let reference = LocalLutRef::new(
        imported_l3.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        65,
    )
    .unwrap();
    service.apply_lut_patch(&reference).unwrap();
    flush_saved(&service);

    // 基线目标来源：同字节同路径的一份来源。
    service.open(&backup.base_path).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    flush_saved(&service);

    // 同名 LUT：先把同内容 L1 改成不同成像解释，再导入同名异内容 L2。
    let imported_l1 = service
        .lut_library()
        .unwrap()
        .import(&backup.lut1_cube, "同名LUT")
        .unwrap();
    {
        let conn = Connection::open(workspace_db(&workspace)).unwrap();
        conn.execute(
            "UPDATE local_lut SET interpretation = ?1 WHERE asset_id = ?2",
            params![LUT_INTERPRETATION_SRGB_LINEAR, imported_l1.asset.asset_id],
        )
        .unwrap();
    }
    let imported_l2 = service
        .lut_library()
        .unwrap()
        .import(&backup.lut2_cube, "同名LUT")
        .unwrap();

    // 同名排版作品（不同内容）。
    service.layout_create_blank(100, 100, "同名作品").unwrap();

    let conn = Connection::open(workspace_db(&workspace)).unwrap();
    let reuse_variant_id: String = conn
        .query_row(
            "SELECT DISTINCT variant_id FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
            params![backup.reuse_sha],
            |row| row.get(0),
        )
        .unwrap();
    let lut3_asset_id: String = conn
        .query_row(
            "SELECT asset_id FROM local_lut WHERE content_sha256 = ?1 COLLATE NOCASE
               AND interpretation = ?2",
            params![backup.lut3_sha, LOCAL_LUT_INTERPRETATION],
            |row| row.get(0),
        )
        .unwrap();
    drop(conn);

    Target {
        data_root,
        workspace,
        service,
        reuse_variant_id,
        lut3_asset_id,
        lut1_asset_id: imported_l1.asset.asset_id,
        _lut2_asset_id: imported_l2.asset.asset_id,
    }
}

struct ItemIds {
    shot: String,
    variant: String,
    reuse: String,
    base: String,
    same_work: String,
    baseline_work: String,
}

fn item_ids(service: &EditorService, candidate_id: &str) -> ItemIds {
    let page = service
        .selective_restore_catalog(Some(candidate_id), "", 0, 100)
        .unwrap();
    let photo = |name: &str| {
        page.items
            .iter()
            .find(|item| item.item_kind == "photo" && item.source_name == name)
            .unwrap()
            .item_id
            .clone()
    };
    let layout = |name: &str| {
        page.items
            .iter()
            .find(|item| item.item_kind == "layout" && item.display_name == name)
            .unwrap()
            .item_id
            .clone()
    };
    ItemIds {
        shot: photo("photo.png"),
        variant: photo("variant.png"),
        reuse: photo("reuse.png"),
        base: photo("base.png"),
        same_work: layout("同名作品"),
        baseline_work: layout("基线作品"),
    }
}

fn plan(
    service: &EditorService,
    candidate_id: &str,
    selected: &[&str],
    renames: Vec<PlanRename>,
    skipped: Vec<String>,
) -> SelectivePlan {
    service
        .selective_restore_plan(&SelectivePlanReq {
            candidate_id: Some(candidate_id.to_string()),
            selected_item_ids: selected.iter().map(|id| (*id).to_string()).collect(),
            reconnects: Vec::new(),
            skipped_item_ids: skipped,
            renames,
        })
        .unwrap()
}

fn item_plan<'a>(
    plan: &'a SelectivePlan,
    item_id: &str,
) -> &'a lumicraft_service::backup::selective::ItemPlan {
    plan.items
        .iter()
        .find(|item| item.item_id == item_id)
        .unwrap()
}

fn resource_plan<'a>(
    plan: &'a SelectivePlan,
    kind: lumicraft_service::backup::selective::DependencyKind,
    identity: &str,
) -> &'a lumicraft_service::backup::selective::ResourcePlan {
    plan.resources
        .iter()
        .find(|resource| resource.kind == kind && resource.identity == identity)
        .unwrap()
}

#[test]
fn plan_compares_conflicts_reuses_and_reports_baseline_or_ambiguity() {
    let backup = build_backup("compare");
    let target = setup_target(&backup);
    let candidate_id = target
        .service
        .selective_restore_open(&backup.bundle, "bundle")
        .unwrap()
        .candidate_id;
    let ids = item_ids(&target.service, &candidate_id);
    let selected = [
        ids.shot.as_str(),
        ids.variant.as_str(),
        ids.reuse.as_str(),
        ids.base.as_str(),
        ids.same_work.as_str(),
        ids.baseline_work.as_str(),
    ];
    let first = plan(
        &target.service,
        &candidate_id,
        &selected,
        Vec::new(),
        Vec::new(),
    );
    assert_ne!(first.target_library_path, "");

    // 同名异内容原片：照片按新方案计划，随包原片让出另名落点；不覆盖目标同名文件。
    let shot_item = item_plan(&first, &ids.shot);
    assert_eq!(shot_item.action, PlanAction::AddNew);
    assert!(shot_item.options.contains(&PlanAction::Skip));
    let shot_diff = shot_item.edit_comparison.as_ref().unwrap();
    assert_eq!(shot_diff.basis, "no_target");
    assert_eq!(first.possible_removals.len(), 0);
    let shot_original = resource_plan(
        &first,
        lumicraft_service::backup::selective::DependencyKind::Original,
        &backup.shot_sha,
    );
    assert_eq!(shot_original.action, PlanAction::AddCopy);
    assert_eq!(
        shot_original.reason.as_deref(),
        Some("same_name_other_content")
    );
    let landing = shot_original.landing_path.as_deref().unwrap();
    assert!(
        landing.ends_with("photo-1.png"),
        "原片冲突应另名落点: {landing}"
    );
    assert!(shot_original.options.contains(&PlanAction::Skip));

    // 同名异内容素材 + 同表不同 LUT 成像解释：不误复用，另名登记。
    let lut1 = resource_plan(
        &first,
        lumicraft_service::backup::selective::DependencyKind::Lut,
        &backup.lut1_sha,
    );
    assert_eq!(lut1.action, PlanAction::AddNew);
    assert_eq!(lut1.reason.as_deref(), Some("different_interpretation"));
    assert_eq!(lut1.target_identity, None);
    assert_eq!(lut1.target_name.as_deref(), Some("同名LUT 2"));
    assert_ne!(
        lut1.target_identity.as_deref(),
        Some(target.lut1_asset_id.as_str())
    );

    // 同一原片不同修法：挂为新方案并另名，保留跳过；原片来源本身可复用。
    let variant_item = item_plan(&first, &ids.variant);
    assert_eq!(variant_item.action, PlanAction::AddVariant);
    assert_eq!(
        variant_item.reason.as_deref(),
        Some("same_source_other_edit")
    );
    assert_eq!(variant_item.target_name.as_deref(), Some("默认方案 2"));
    assert!(variant_item.options.contains(&PlanAction::Skip));
    assert_eq!(variant_item.target_variant_id, None);
    let variant_diff = variant_item.edit_comparison.as_ref().unwrap();
    assert_eq!(variant_diff.basis, "target");
    assert!(
        variant_diff
            .changed_groups
            .iter()
            .any(|group| group == "global")
    );
    let variant_original = resource_plan(
        &first,
        lumicraft_service::backup::selective::DependencyKind::Original,
        &backup.variant_sha,
    );
    assert_eq!(variant_original.action, PlanAction::Reuse);
    assert_eq!(variant_original.reason.as_deref(), Some("existing_source"));
    assert!(variant_original.target_identity.is_some());

    // 命中已有修订与已导入 LUT：采用目标库实际方案 ID、修订与资源 ID。
    let reuse_item = item_plan(&first, &ids.reuse);
    assert_eq!(reuse_item.action, PlanAction::Reuse);
    assert_eq!(reuse_item.reason.as_deref(), Some("existing_revision"));
    assert_eq!(
        reuse_item.target_variant_id.as_deref(),
        Some(target.reuse_variant_id.as_str())
    );
    assert_eq!(reuse_item.target_revision, Some(1));
    let reuse_diff = reuse_item.edit_comparison.as_ref().unwrap();
    assert_eq!(reuse_diff.basis, "target");
    assert_eq!(reuse_diff.changed_groups.len(), 0);
    let reuse_input = first
        .photo_inputs
        .iter()
        .find(|input| input.content_id == backup.reuse_sha)
        .unwrap();
    assert_eq!(reuse_input.action, PlanAction::Reuse);
    assert_eq!(
        reuse_input.target_variant_id.as_deref(),
        Some(target.reuse_variant_id.as_str())
    );
    let lut3 = resource_plan(
        &first,
        lumicraft_service::backup::selective::DependencyKind::Lut,
        &backup.lut3_sha,
    );
    assert_eq!(lut3.action, PlanAction::Reuse);
    assert_eq!(
        lut3.target_identity.as_deref(),
        Some(target.lut3_asset_id.as_str())
    );
    assert_eq!(lut3.target_name.as_deref(), Some("已导入LUT"));

    // 同名作品：默认另名副本，保留跳过选项。
    let same_work = item_plan(&first, &ids.same_work);
    assert_eq!(same_work.action, PlanAction::AddCopy);
    assert_eq!(same_work.reason.as_deref(), Some("same_name"));
    assert_eq!(same_work.target_name.as_deref(), Some("同名作品 2"));
    assert!(same_work.options.contains(&PlanAction::Skip));
    let work_diff = same_work.edit_comparison.as_ref().unwrap();
    assert_eq!(work_diff.basis, "target");
    assert!(
        work_diff
            .changed_groups
            .iter()
            .any(|group| group == "objects")
    );

    // 基线画框：目标库同字节来源唯一时按目标来源建立基线方案，不诊断歧义。
    let baseline_work = item_plan(&first, &ids.baseline_work);
    assert_eq!(baseline_work.action, PlanAction::AddNew);
    let baseline_input = first
        .photo_inputs
        .iter()
        .find(|input| input.baseline && input.content_id == backup.base_sha)
        .unwrap();
    assert_eq!(baseline_input.action, PlanAction::AddNew);
    assert_eq!(
        baseline_input.reason.as_deref(),
        Some("baseline_target_source")
    );
    assert!(baseline_input.target_source_id.is_some());
    assert_eq!(baseline_input.target_revision, Some(0));
    assert!(
        !first
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ambiguous_baseline_source")
    );

    // 目标库出现第二份同字节独立原片后：基线绑定无法只按摘要指定，诊断歧义并阻断。
    let target_workspace = target.workspace.clone();
    fs::write(&backup.base_copy_path, png(24, 16, [120, 120, 200])).unwrap();
    target.service.open(&backup.base_copy_path).unwrap();
    target
        .service
        .set_param("exposure.ev", ParamValue::F32(0.3))
        .unwrap();
    target.service.commit().unwrap();
    flush_saved(&target.service);
    let _ = target_workspace;

    let second = plan(
        &target.service,
        &candidate_id,
        &selected,
        Vec::new(),
        Vec::new(),
    );
    let ambiguous_work = item_plan(&second, &ids.baseline_work);
    assert_eq!(ambiguous_work.action, PlanAction::Blocked);
    assert_eq!(
        ambiguous_work.reason.as_deref(),
        Some("ambiguous_baseline_source")
    );
    assert!(second.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "ambiguous_baseline_source"
            && diagnostic.item_id.as_deref() == Some(ids.baseline_work.as_str())
            && diagnostic.identity.as_deref() == Some(backup.base_sha.as_str())
    }));
    let ambiguous_input = second
        .photo_inputs
        .iter()
        .find(|input| input.baseline && input.content_id == backup.base_sha)
        .unwrap();
    assert_eq!(ambiguous_input.action, PlanAction::Blocked);
    assert_eq!(
        ambiguous_input.reason.as_deref(),
        Some("ambiguous_baseline_source")
    );

    // 改名与跳过覆盖：重算时生效，不改动目标库已存在对象。
    let renamed = plan(
        &target.service,
        &candidate_id,
        &selected,
        vec![PlanRename {
            item_id: ids.same_work.clone(),
            name: "我的副本".to_string(),
        }],
        vec![ids.baseline_work.clone()],
    );
    assert_eq!(
        item_plan(&renamed, &ids.same_work).target_name.as_deref(),
        Some("我的副本")
    );
    assert_eq!(
        item_plan(&renamed, &ids.same_work).action,
        PlanAction::AddCopy
    );
    let skipped = item_plan(&renamed, &ids.baseline_work);
    assert_eq!(skipped.action, PlanAction::Skip);
    assert_eq!(skipped.reason.as_deref(), Some("user_skip"));
    // 第二次计划前目标库全部原有来源与作品保留，被跳过的项不产生新写入。
    let conn = Connection::open(workspace_db(&target.workspace)).unwrap();
    let target_sources: i64 = conn
        .query_row("SELECT COUNT(*) FROM photo_source", [], |row| row.get(0))
        .unwrap();
    assert!(target_sources >= 4);
    let target_works: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM layout_asset WHERE kind = 'work'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target_works, 1);
    drop(conn);

    target.service.selective_restore_close(Some(&candidate_id));
    target.service.close_archive().unwrap();
    let _ = fs::remove_dir_all(&backup.dir);
    let _ = fs::remove_dir_all(&target.data_root);
}
