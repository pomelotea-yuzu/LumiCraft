//! C13-01/02/04/05：本机 LUT 从导入、索引、确认到快照身份的最小闭环。
//!
//! 用代码生成的非对称表，不依赖任何外部来源；同一份内容只建一个索引对象，
//! 等价文本复用，同名异内容另立条目；重绑只换管理位置，不推进修订或身份。

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::cast_precision_loss,
    clippy::similar_names,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::redundant_closure_for_method_calls
)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{EditDocument, LOCAL_LUT_INTERPRETATION, LocalLutRef, RenderTarget};
use lumicraft_service::{EditorService, LutImport, LutQuery, PatchValue, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lumicraft-c13-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn cube_text(size: u32, boost: f32) -> String {
    let mut out = String::from("# synthetic asymmetric table\nLUT_3D_SIZE 2\n");
    let last = (size - 1) as f32;
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let rv = r as f32 / last;
                let gv = g as f32 / last;
                let bv = b as f32 / last;
                let _ = writeln!(
                    out,
                    "{:.9} {:.9} {:.9}",
                    (rv * boost).min(1.0),
                    (gv * (1.0 - boost * 0.2)).max(0.0),
                    bv
                );
            }
        }
    }
    out
}

fn source() -> PathBuf {
    let dir = dir("source");
    let path = dir.join("sample.png");
    let mut bytes = Vec::new();
    {
        use image::{DynamicImage, ImageFormat, RgbaImage};
        let image = RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([20 + x as u8 * 6, 30 + y as u8 * 8, 40 + x as u8, 255])
        });
        DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

fn import(service: &EditorService, dir: &Path, name: &str, boost: f32) -> LutImport {
    let path = dir.join(format!("{name}.cube"));
    fs::write(&path, cube_text(2, boost)).unwrap();
    service.lut_library().unwrap().import(&path, name).unwrap()
}

#[test]
fn import_index_identity_and_rebind_keep_one_object() {
    let data = dir("data");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let a = import(&service, &data, "look", 0.7);
    assert_eq!(a.asset.name, "look");
    assert_eq!(a.asset.content_sha256.len(), 64);
    let b = import(&service, &data, "look", 0.7);
    assert_eq!(a.asset.asset_id, b.asset.asset_id, "等价编码复用同一对象");
    let c = import(&service, &data, "look", 0.4);
    assert_ne!(a.asset.asset_id, c.asset.asset_id, "同名异表必须另立条目");
    assert_eq!(a.short_digest.len(), 8);

    let listed = service
        .lut_library()
        .unwrap()
        .list(&LutQuery::default())
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|entry| entry.available));

    // 重绑必须逐字节等价；异内容拒绝且不改指针。
    let wrong = data.join("wrong.cube");
    fs::write(&wrong, cube_text(2, 0.9)).unwrap();
    assert!(
        service
            .lut_library()
            .unwrap()
            .rebind(&a.asset.asset_id, &wrong)
            .is_err()
    );
    let stored = service
        .archive()
        .unwrap()
        .lut_asset(&a.asset.asset_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.location, a.asset.location, "失败不能切指针");

    let same = data.join("same.cube");
    fs::write(&same, cube_text(2, 0.7)).unwrap();
    let rebound = service
        .lut_library()
        .unwrap()
        .rebind(&a.asset.asset_id, &same)
        .unwrap();
    assert_ne!(
        rebound.asset.location, a.asset.location,
        "重绑换到新管理位置"
    );
    assert_eq!(rebound.asset.content_sha256, a.asset.content_sha256);
    assert_eq!(rebound.asset.asset_id, a.asset.asset_id);

    // 当前档库（C14 起 v5）：旧方案行与文档没被迁移改动。
    let v = service.archive().unwrap();
    let conn = rusqlite::Connection::open(v.db_path()).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION); // 旧链直升到当前版本
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM local_lut", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2);
}

#[test]
fn archive_v3_upgrade_adds_index_only_and_keeps_records() {
    let data = dir("migrate");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let path = source();
    service.open(&path).unwrap();
    service
        .set_param("tone.contrast", lumicraft_core::ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    service.close_archive().unwrap();
    // 退回 v3：删除索引表，留下方案与原片行。
    {
        let conn = rusqlite::Connection::open(data.join("lumicraft.edits.sqlite3")).unwrap();
        conn.execute_batch("DROP INDEX IF EXISTS local_lut_name; DROP INDEX IF EXISTS local_lut_content; DROP TABLE local_lut;").unwrap();
        conn.pragma_update(None, "user_version", 3).unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let archive = service.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION); // 旧链直升到当前版本
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM local_lut", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    // 原片行与方案指针仍在。
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM photo_edit", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn confirmed_slot_changes_identity_but_not_develop_key() {
    let data = dir("identity");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "grade", 0.6);
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        80,
    )
    .unwrap();
    let document = EditDocument::baseline().with_local_lut(Some(reference.clone()));
    let session = EditorService::new();
    session.open(&source()).unwrap();
    let committed = session.committed().unwrap();
    let mut plain = committed.clone();
    plain.local_lut = None;
    let mut with_lut = committed.clone();
    with_lut.local_lut = Some(reference.clone());
    with_lut.versions = with_lut.versions.for_document(&document);
    assert_eq!(plain.develop_key(), with_lut.develop_key());
    // LUT 条目在配方身份里追加，快照自身的 canonical 身份保持不变。
    assert_eq!(plain.imaging_id(), with_lut.imaging_id());
    assert_eq!(with_lut.versions.engine, lumicraft_core::LUT_ENGINE_VERSION);

    let lut = service.prepare_local_lut_ref(&reference).unwrap().unwrap();
    let plan = lumicraft_core::RenderPlan::compile_with_local_lut(
        &with_lut,
        RenderTarget::Full,
        &[],
        Some(std::slice::from_ref(&lut)),
    )
    .unwrap();
    assert!(plan.steps.contains(&lumicraft_core::PlanStep::LocalLut));
    let zero =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 0).unwrap();
    assert!(service.prepare_local_lut_ref(&zero).unwrap().is_none());
}

#[test]
fn patch_v2_only_accepts_explicit_lut_branch() {
    let mut entries = std::collections::BTreeMap::new();
    entries.insert("tone.contrast".to_string(), PatchValue::UseDefault);
    let patch = lumicraft_service::AdjustmentPatch::v2(
        entries,
        Some(lumicraft_service::patch::LutPatch::Reset),
    );
    lumicraft_service::patch::validate(&patch).unwrap();
    let target = EditDocument::baseline().with_local_lut(Some(
        LocalLutRef::new("a".repeat(64), LOCAL_LUT_INTERPRETATION, 100).unwrap(),
    ));
    let applied = lumicraft_service::patch::apply(
        &target,
        &patch,
        lumicraft_core::SourceKind::Ordinary,
        (2, 2),
    )
    .unwrap();
    assert!(applied.document.local_lut.is_none());
    assert!(applied.changed);

    // v1 信封不能携带 LUT 分支。
    let bad = lumicraft_service::AdjustmentPatch {
        format_version: 1,
        entries: std::collections::BTreeMap::new(),
        local_lut: Some(lumicraft_service::patch::LutPatch::Reset),
        film: None,
        light_color: None,
        portrait: None,
        creative_style: None,
    };
    assert_eq!(
        lumicraft_service::patch::validate(&bad),
        Err(lumicraft_service::PatchError::UnsupportedVersion(1))
    );
}

#[test]
fn missing_resource_is_rejected_not_silently_neutral() {
    let data = dir("missing");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "gone", 0.5);
    let asset = service
        .archive()
        .unwrap()
        .lut_asset(&imported.asset.asset_id)
        .unwrap()
        .unwrap();
    fs::remove_file(asset.absolute_location(&data)).unwrap();
    let reference = LocalLutRef::new(asset.content_sha256, LOCAL_LUT_INTERPRETATION, 90).unwrap();
    let error = service.prepare_local_lut_ref(&reference).unwrap_err();
    assert_eq!(error.stable_code(), "lut.missing_object");
    assert!(matches!(error, ServiceError::Archive(_)));
    assert!(
        !service
            .lut_library()
            .unwrap()
            .list(&LutQuery::default())
            .unwrap()[0]
            .available
    );
}

#[test]
fn trial_candidate_ownership_and_cancel_keep_confirmed_untouched() {
    let data = dir("trial");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "trial-look", 0.6);
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        70,
    )
    .unwrap();
    service.open(&source()).unwrap();
    let before = service.document().unwrap();
    let context = service.committed().unwrap();
    let _ = context;
    let state_revision = service.revision().unwrap();
    let ack = service
        .lut_trial_begin(1, 1, 0, &reference, None, None, None, false)
        .unwrap();
    assert_eq!(service.document().unwrap(), before, "试用不写确认文档");
    assert_eq!(service.revision(), Some(state_revision));
    assert_eq!(ack.base_revision, state_revision);

    // 旧候选的应用必须被拒，确认值不变。
    assert!(
        service
            .lut_trial_apply(1, ack.token, 0, None, None, None)
            .is_err()
    );
    assert_eq!(service.document().unwrap(), before);

    // 取消推进意图水位：迟到的旧应用与旧开始都不能复活候选。
    service.lut_trial_cancel(2, None, None).unwrap();
    assert!(
        service
            .lut_trial_apply(1, ack.token, 1, None, None, None)
            .is_err()
    );
    assert!(
        service
            .lut_trial_begin(1, 2, 0, &reference, None, None, None, false)
            .is_err()
    );
    assert_eq!(service.document().unwrap(), before);

    // 相同 token 的末次强度更新后，只认末次候选号。
    let start = service
        .lut_trial_begin(3, 3, 0, &reference, None, None, None, false)
        .unwrap();
    let final_ref =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 25).unwrap();
    let update = service
        .lut_trial_begin(4, 4, start.token, &final_ref, None, None, None, true)
        .unwrap();
    assert_eq!(update.token, start.token);
    assert!(
        service
            .lut_trial_apply(4, start.token, 3, None, None, None)
            .is_err()
    );
    let outcome = service
        .lut_trial_apply(4, start.token, 4, None, None, None)
        .unwrap();
    assert!(outcome.changed());
    let document = service.document().unwrap();
    assert_eq!(
        document.local_lut.as_ref().unwrap().strength_percent,
        25,
        "只确认末次强度"
    );
}

#[test]
fn removed_object_is_detected_at_a_new_acceptance_boundary() {
    let data = dir("boundary");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "boundary-look", 0.55);
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        80,
    )
    .unwrap();
    // 第一次准备会填充缓存。
    service.prepare_local_lut_ref(&reference).unwrap().unwrap();
    let asset = service
        .archive()
        .unwrap()
        .lut_asset(&imported.asset.asset_id)
        .unwrap()
        .unwrap();
    fs::remove_file(asset.absolute_location(&data)).unwrap();
    // 新的接纳边界必须重新核验，不能拿缓存冒充仍可出片。
    let error = service
        .prepare_local_lut_ref_verified(&reference)
        .unwrap_err();
    assert_eq!(error.stable_code(), "lut.missing_object");
}

#[test]
fn over_limit_rejects_before_any_allocation() {
    use lumicraft_service::budget::BudgetConfig;
    use lumicraft_service::faults::FaultInjector;

    let data = dir("overlimit");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "lease-look", 0.65);
    service.close_archive().unwrap();

    // 额度只够一小段，核验通过后分配前就拒绝，不展开表。
    let tight = BudgetConfig {
        max_external_bytes: 32,
        ..BudgetConfig::default()
    };
    let service = EditorService::with_config(tight, FaultInjector::none());
    service.attach_archive(&data).unwrap();
    let reference =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 70).unwrap();
    let error = service
        .prepare_local_lut_ref_verified(&reference)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.budget.over_limit.external");
}

#[test]
fn preparer_exit_keeps_ticket_lease_until_last_holder() {
    let data = dir("lease");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "lease-look", 0.65);
    let reference =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 70).unwrap();
    let held = service
        .prepare_local_lut_ref_verified(&reference)
        .unwrap()
        .unwrap();
    assert!(held.holds_lease());
    // 克隆进票：准备者离场后票仍持租，最后持有者退出才归还。
    let ticket = held.clone();
    drop(held);
    assert!(ticket.holds_lease());
    assert!(service.budget().snapshot().external > 0);
    // 离开试用后释放界面持有的准备缓存，票仍是最后一个持有者。
    service.lut_library().unwrap().release_prepared();
    assert!(ticket.holds_lease());
    assert!(service.budget().snapshot().external > 0);
    drop(ticket);
    assert_eq!(service.budget().snapshot().external, 0);
}

#[test]
fn equivalent_text_encodings_share_one_canonical_object() {
    let data = dir("equiv");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let library = service.lut_library().unwrap();

    // 同一张表：一份带 BOM／注释／不同数值写法，另一份最简写法。
    // 样点值用精确可表示的二进制分数，避免不同十进制写法落到不同 f32。
    let samples = [
        "0 0 0",
        "0.5 0 0",
        "0 0.25 0",
        "0.5 0.25 0",
        "0 0 0.125",
        "0.5 0 0.125",
        "0 0.25 0.125",
        "0.5 0.25 0.125",
    ];
    let plain_text = format!("LUT_3D_SIZE 2\n{}\n", samples.join("\n"));
    let plain = data.join("plain.cube");
    fs::write(&plain, plain_text).unwrap();
    let first = library.import(&plain, "plain").unwrap();

    let alt: Vec<String> = samples
        .iter()
        .map(|line| {
            line.split(' ')
                .map(|v| match v {
                    "0" => "-0.0".to_string(),
                    "0.5" => "5e-1".to_string(),
                    "0.25" => "2.5e-1".to_string(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let decorated_text = format!(
        "\u{feff}# title\nTITLE \"other\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n{}\n",
        alt.join("\n")
    );
    let decorated = data.join("decorated.cube");
    fs::write(&decorated, decorated_text).unwrap();
    let second = library.import(&decorated, "decorated").unwrap();

    assert_eq!(first.asset.content_sha256, second.asset.content_sha256);
    assert_eq!(first.asset.asset_id, second.asset.asset_id);
    assert_eq!(first.asset.size_bytes, second.asset.size_bytes);
    let entries = library.list(&LutQuery::default()).unwrap();
    assert_eq!(entries.len(), 1);
}

/// 用户本机真实 `.cube` 导入实测（路径由环境提供，仓库不记录来源）。
/// 门禁不跑：本机 `C13_REAL_CUBE=<path> cargo test -p lumicraft-service --test c13_local_lut -- --ignored --nocapture`。
#[test]
#[ignore = "需要用户本机 .cube：设置 C13_REAL_CUBE"]
fn user_local_cube_imports_with_bounded_memory() {
    let Ok(source) = std::env::var("C13_REAL_CUBE") else {
        return;
    };
    let source = PathBuf::from(source);
    assert!(source.is_file(), "C13_REAL_CUBE 不是文件");
    let data = dir("real-cube");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let budget_before = service.budget().snapshot().external;
    let out = service
        .lut_library()
        .unwrap()
        .import(&source, "user-local-look")
        .unwrap();
    let expected =
        (lumicraft_core::LOCAL_LUT_CANONICAL_TAG.len() + 8) as u64 + 64u64 * 64 * 64 * 3 * 4;
    assert_eq!(out.asset.size_bytes, expected, "64³ 规范表大小");
    let reference = LocalLutRef::new(
        out.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        80,
    )
    .unwrap();
    let prepared = service
        .prepare_local_lut_ref_verified(&reference)
        .unwrap()
        .unwrap();
    assert!(prepared.holds_lease());
    assert!(service.budget().snapshot().external > budget_before);
    println!(
        "C13 real-cube: name={} digest={} size={} external_peak={}",
        out.asset.name,
        out.short_digest,
        out.asset.size_bytes,
        service.budget().snapshot().peak_external
    );
    service.close_archive().unwrap();
}

#[test]
fn interleaved_cancel_rejects_a_late_lut_trial_apply() {
    use std::sync::{Arc, Barrier};

    let data = dir("interleave");
    let service = Arc::new(EditorService::new());
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "interleave-look", 0.63);
    let reference =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 60).unwrap();
    service.open(&source()).unwrap();
    let before = service.document().unwrap();

    let ack = service
        .lut_trial_begin(1, 1, 0, &reference, None, None, None, false)
        .unwrap();
    let gate = Arc::new(Barrier::new(2));
    let canceller = {
        let service = Arc::clone(&service);
        let gate = Arc::clone(&gate);
        std::thread::spawn(move || {
            gate.wait();
            service.lut_trial_cancel(2, None, None).unwrap();
        })
    };
    gate.wait();
    canceller.join().unwrap();

    // 取消之后的旧候选应用必须被拒，确认文档不动。
    assert!(
        service
            .lut_trial_apply(1, ack.token, 1, None, None, None)
            .is_err()
    );
    assert_eq!(service.document().unwrap(), before);
}

#[test]
fn only_the_higher_intent_candidate_survives_concurrent_begins() {
    let data = dir("intent");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "intent-look", 0.33);
    let reference =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 90).unwrap();
    service.open(&source()).unwrap();

    let low = service
        .lut_trial_begin(1, 1, 0, &reference, None, None, None, false)
        .unwrap();
    // 高意图的新候选先到，低意图迟到开始必须被水位拒绝。
    let high = service
        .lut_trial_begin(2, 2, 0, &reference, None, None, None, false)
        .unwrap();
    assert!(
        service
            .lut_trial_begin(1, 3, 0, &reference, None, None, None, false)
            .is_err()
    );
    // 低 token 不能确认高候选。
    assert!(
        service
            .lut_trial_apply(2, low.token, 2, None, None, None)
            .is_err()
    );
    let outcome = service
        .lut_trial_apply(2, high.token, 2, None, None, None)
        .unwrap();
    assert!(outcome.changed());
}

#[test]
fn two_variant_v3_upgrade_keeps_pointer_revisions_and_needs_no_lut_dependency() {
    let data = dir("two-variant");
    let photo = source();
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    service.open(&photo).unwrap();
    // A 带 LUT、B 无 LUT；两套确认修订在升级前后都必须原样。
    let imported = import(&service, &data, "upgrade-look", 0.7);
    let reference =
        LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 75).unwrap();
    service.apply_lut_patch(&reference).unwrap();
    let rev_a = service.revision().unwrap();
    let a_id = service
        .variant_info()
        .map(|v| v.variant_id)
        .unwrap_or_default();
    let group = service.workspace_snapshot().unwrap();
    let req = lumicraft_service::VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: Some(a_id.clone()),
        name: Some("无 LUT 方案".to_string()),
        abandon: false,
        target_variant_id: None,
    };
    let b_id = service.variant_save_as(req).unwrap().variant.variant_id;
    let req = lumicraft_service::VariantRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        photo_id: service.workspace_snapshot().unwrap().current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: Some(b_id.clone()),
        name: None,
        abandon: false,
        target_variant_id: Some(b_id.clone()),
    };
    service.variant_switch(req).unwrap();
    // 另存会连同确认文档一起复制 LUT 槽；B 上明确移除，成为无 LUT 方案。
    service.remove_local_lut(3, None, None, None).unwrap();
    let rev_b = service.revision().unwrap();
    let b_doc = service.document().unwrap();
    assert!(b_doc.local_lut.is_none());
    service.close_archive().unwrap();

    // 退回 v3：只删 LUT 索引表和索引对象，不碰方案行与指针。
    {
        let conn = rusqlite::Connection::open(data.join("lumicraft.edits.sqlite3")).unwrap();
        conn.execute_batch("DROP INDEX IF EXISTS local_lut_name; DROP INDEX IF EXISTS local_lut_content; DROP TABLE local_lut;").unwrap();
        conn.pragma_update(None, "user_version", 3).unwrap();
    }
    let lut_dir = data.join("local-luts");
    let moved = dir("lut-old");
    if lut_dir.exists() {
        fs::rename(&lut_dir, moved.join("local-luts")).unwrap();
    }

    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    service.open(&photo).unwrap();
    let conn = rusqlite::Connection::open(service.archive().unwrap().db_path()).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION); // 旧链直升到当前版本
    drop(conn);

    // 当前指针仍指 B，B 无 LUT，修订与确认文档不变。
    assert_eq!(service.variant_info().unwrap().variant_id, b_id);
    assert_eq!(service.revision(), Some(rev_b));
    assert_eq!(service.document().unwrap(), b_doc);
    assert!(service.document().unwrap().local_lut.is_none());
    // 无依赖回归：B 照常编辑、确认、出片身份有效。
    service
        .set_param("tone.contrast", lumicraft_core::ParamValue::F32(0.25))
        .unwrap();
    service.commit().unwrap();
    assert!(service.revision().unwrap() > rev_b);

    // 切回 A：修订与文档原样，LUT 槽保留，但对象已失联，不能冒充准确帧。
    let req = lumicraft_service::VariantRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        photo_id: service.workspace_snapshot().unwrap().current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: Some(b_id.clone()),
        name: None,
        abandon: false,
        target_variant_id: Some(a_id.clone()),
    };
    // A 的对象已失联，切换必须在准备阶段拒绝，不拿"无效果"冒充准确帧。
    assert!(service.variant_switch(req).is_err());
    assert_eq!(service.variant_info().unwrap().variant_id, b_id);
    assert!(service.prepare_local_lut_ref_verified(&reference).is_err());
    // 方案行与指针在档库中原样保留：直接只读查档，不经第二次接纳。
    let archive = service.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    let rows: Vec<(String, i64, i64)> = conn
        .prepare("SELECT variant_id, revision, document_schema FROM photo_edit ORDER BY variant_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .filter_map(Result::ok)
        .collect();
    assert_eq!(rows.len(), 2, "升级不增删方案行");
    assert_eq!(
        rows.iter()
            .map(|(_, _, schema)| *schema)
            .collect::<Vec<_>>(),
        vec![5, 4],
        "A 带 LUT 槽是 schema 5，B 无槽保持 schema 4"
    );
    assert!(
        rows.iter().any(|(_, rev, _)| *rev == rev_a.cast_signed()),
        "A 修订原样"
    );
    assert!(
        rows.iter().any(|(_, rev, _)| *rev > 1),
        "B 修订仍在且可继续编辑"
    );
    drop(conn);
    drop(archive);
}

#[test]
fn last_strength_update_wins_under_in_flight_apply_pressure() {
    let data = dir("last-gesture");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "gesture-look", 0.5);
    let base = imported.asset.content_sha256;
    service.open(&source()).unwrap();
    let start = service
        .lut_trial_begin(
            1,
            1,
            0,
            &LocalLutRef::new(base.clone(), LOCAL_LUT_INTERPRETATION, 100).unwrap(),
            None,
            None,
            None,
            false,
        )
        .unwrap();
    // 强度手势连续推进：每次都是同一 token、更高候选号。
    let mut last = start.candidate;
    for strength in [90u8, 70, 45, 20, 10] {
        last += 1;
        let ack = service
            .lut_trial_begin(
                last + 1,
                last,
                start.token,
                &LocalLutRef::new(base.clone(), LOCAL_LUT_INTERPRETATION, strength).unwrap(),
                None,
                None,
                None,
                true,
            )
            .unwrap();
        assert_eq!(ack.token, start.token);
    }
    // 旧候选全部拒绝，只有末次候选能确认一次。
    for candidate in 1..last {
        assert!(
            service
                .lut_trial_apply(last + 1, start.token, candidate, None, None, None)
                .is_err()
        );
    }
    let outcome = service
        .lut_trial_apply(last + 1, start.token, last, None, None, None)
        .unwrap();
    assert!(outcome.changed());
    assert_eq!(
        service
            .document()
            .unwrap()
            .local_lut
            .unwrap()
            .strength_percent,
        10
    );
    // 同一候选再应用也不产生第二次修订。
    let revision = service.revision().unwrap();
    assert!(
        service
            .lut_trial_apply(last + 1, start.token, last, None, None, None)
            .is_err()
    );
    assert_eq!(service.revision(), Some(revision));
}

#[test]
fn rebind_commit_rejection_keeps_unavailable_state_then_recovers() {
    let data = dir("rebind-fail");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "rebind-look", 0.58);
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        80,
    )
    .unwrap();
    let asset = service
        .archive()
        .unwrap()
        .lut_asset(&imported.asset.asset_id)
        .unwrap()
        .unwrap();
    let original_location = asset.location.clone();
    fs::remove_file(asset.absolute_location(&data)).unwrap();
    assert!(service.prepare_local_lut_ref_verified(&reference).is_err());

    // 异内容重绑：事务拒绝，索引指针与不可用状态不变。
    let wrong = data.join("wrong.cube");
    fs::write(&wrong, cube_text(2, 0.91)).unwrap();
    assert!(
        service
            .lut_library()
            .unwrap()
            .rebind(&imported.asset.asset_id, &wrong)
            .is_err()
    );
    let asset = service
        .archive()
        .unwrap()
        .lut_asset(&imported.asset.asset_id)
        .unwrap()
        .unwrap();
    assert_eq!(asset.location, original_location);
    assert!(service.prepare_local_lut_ref_verified(&reference).is_err());

    // 等价内容重绑：同一次事务成功后恢复预期绑定，不改内容身份。
    let right = data.join("right.cube");
    fs::write(&right, cube_text(2, 0.58)).unwrap();
    let rebound = service
        .lut_library()
        .unwrap()
        .rebind(&imported.asset.asset_id, &right)
        .unwrap();
    assert_eq!(rebound.asset.content_sha256, imported.asset.content_sha256);
    assert_ne!(rebound.asset.location, original_location);
    let prepared = service
        .prepare_local_lut_ref_verified(&reference)
        .unwrap()
        .unwrap();
    assert!(prepared.holds_lease());
}

#[test]
fn compare_sides_keep_their_own_lut_bindings() {
    let data = dir("compare");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let photo = source();
    service.open(&photo).unwrap();
    let look_a = import(&service, &data, "look-a", 0.7);
    let ref_a = LocalLutRef::new(
        look_a.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        100,
    )
    .unwrap();
    service.apply_lut_patch(&ref_a).unwrap();
    let group = service.workspace_snapshot().unwrap();
    let req = lumicraft_service::VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: service.variant_info().map(|v| v.variant_id),
        name: Some("无 LUT 侧".to_string()),
        abandon: false,
        target_variant_id: None,
    };
    let b = service.variant_save_as(req).unwrap().variant.variant_id;
    // 当前是 B：移除槽，成为无 LUT 方案。
    service.remove_local_lut(2, None, None, None).unwrap();
    let a = service
        .variant_list()
        .unwrap()
        .into_iter()
        .find(|v| v.variant_id != b)
        .unwrap()
        .variant_id;

    let open = service.compare_open(&a, &b).unwrap();
    assert_eq!(open.activation_id, service.activation_id());
    // 两侧快照各自带自己的 LUT 槽：A 有、B 无。
    let slots = service.compare_slots_for_test(open.session_id).unwrap();
    assert!(slots[0].is_some());
    assert!(slots[1].is_none());
    let bindings = service.compare_bindings_for_test(open.session_id).unwrap();
    assert_eq!(bindings[0].len(), 1);
    assert_eq!(bindings[1].len(), 0);
    assert_ne!(bindings[0], bindings[1]);

    // 当前方案的新试用不能改变已开场的两侧绑定。
    let look_b = import(&service, &data, "look-b", 0.3);
    let ref_b =
        LocalLutRef::new(look_b.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 50).unwrap();
    service
        .lut_trial_begin(3, 1, 0, &ref_b, None, None, None, false)
        .unwrap();
    let after = service.compare_bindings_for_test(open.session_id).unwrap();
    assert_eq!(after, bindings);
    service.compare_close(open.session_id);
}
