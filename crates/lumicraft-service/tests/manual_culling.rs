//! C22 定向自动化：只覆盖本 Change 新修的星标真值、星标出票与比较接缝。
//! 不重演 C09–C11／UI03／C26 的全套矩阵与像素证据。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OpenSource, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c22-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let raw = RgbaImage::from_fn(24, 24, |_, _| image::Rgba([r, g, b, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn group(dir: &Path, names: &[&str], source: OpenSource) -> EditorService {
    for name in names {
        std::fs::write(dir.join(name), png(20, 40, 60)).unwrap();
    }
    let paths = names.iter().map(|n| dir.join(n)).collect::<Vec<_>>();
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group_with_source(&paths, source).unwrap();
    service
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn manifest_req(service: &EditorService, scope: ExportScope, intent: u64) -> ExportManifestRequest {
    let ws = service.workspace_snapshot().unwrap();
    ExportManifestRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        scope,
        intent,
    }
}

#[test]
fn c22_01_files_source_initializes_stars_but_directory_and_single_do_not() {
    let dir = temp_dir("source-stars");
    let files = group(&dir, &["a.png", "b.png", "c.png"], OpenSource::Files);
    let ws = files.workspace_snapshot().unwrap();
    assert_eq!(
        ws.stars,
        ws.entries
            .iter()
            .map(|e| e.photo_id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(ws.star_generation, 1);

    let d = temp_dir("source-dir");
    let directory = group(&d, &["a.png", "b.png"], OpenSource::Directory);
    let ws = directory.workspace_snapshot().unwrap();
    assert_eq!(ws.stars, Vec::<String>::new());
    assert_eq!(ws.star_generation, 0);

    let s = temp_dir("source-single");
    let single = group(&s, &["a.png"], OpenSource::Single);
    assert_eq!(
        single.workspace_snapshot().unwrap().stars,
        Vec::<String>::new()
    );
}

#[test]
fn c22_01_star_mutation_is_generation_guarded() {
    let dir = temp_dir("star-guard");
    let service = group(&dir, &["a.png", "b.png"], OpenSource::Directory);
    let ws = service.workspace_snapshot().unwrap();
    let a = photo_id(&service, 0);
    let receipt = service
        .set_workspace_star(&ws.id, &a, true, ws.star_generation)
        .unwrap();
    assert_eq!(receipt["starGeneration"], 1);
    // 过期代次不得覆盖新状态。
    assert!(service.set_workspace_star(&ws.id, &a, false, 0).is_err());
    assert_eq!(service.workspace_snapshot().unwrap().star_generation, 1);
    assert!(service.workspace_snapshot().unwrap().is_starred(&a));
}

#[test]
fn c22_03_star_manifest_binds_generation_and_scope_kind() {
    let dir = temp_dir("star-manifest");
    let service = group(&dir, &["a.png", "b.png"], OpenSource::Directory);
    let ws = service.workspace_snapshot().unwrap();
    let a = photo_id(&service, 0);
    service
        .set_workspace_star(&ws.id, &a, true, ws.star_generation)
        .unwrap();

    let manifest = service
        .prepare_export_manifest(&manifest_req(&service, ExportScope::Stars, 1))
        .unwrap();
    assert_eq!(manifest.star_generation, Some(1));
    assert_eq!(manifest.scope["scope"], "stars");
    assert_eq!(manifest.photo_ids(), vec![a.clone()]);

    // 改星后又改回：代次前进，旧清单代次不再匹配。
    let _ = service.set_workspace_star(&ws.id, &a, false, 1).unwrap();
    let _ = service.set_workspace_star(&ws.id, &a, true, 2).unwrap();
    let req = BatchExportRequest {
        workspace_id: ws.id.clone(),
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: None,
        base_revision_token: None,
        current_confirmation: None,
        target_variants: vec![],
        scope: ExportScope::Stars,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: dir.join("out"),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    std::fs::create_dir_all(&req.target_dir).unwrap();
    match service.export_begin(&req) {
        Err(error) => assert!(
            error.stable_code().contains("star_generation")
                || error.stable_code().contains("manifest"),
            "过期星标代次应被拒: {}",
            error.stable_code()
        ),
        Ok(_) => panic!("过期星标代次不得装批"),
    }
}

#[test]
fn c22_04_compare_two_photos_is_independent_of_variant_compare() {
    let dir = temp_dir("compare-photos");
    let service = group(&dir, &["a.png", "b.png"], OpenSource::Files);
    let ws = service.workspace_snapshot().unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let open = service.compare_open_photos(&ws.id, &a, &b).unwrap();
    assert!(open.installed);
    assert_eq!(open.left.photo_id.as_deref(), Some(a.as_str()));
    assert_eq!(open.right.photo_id.as_deref(), Some(b.as_str()));
    assert!(!service.compare_active(open.session_id + 1));
}

#[test]
fn c22_05_exit_gate_arbitrates_choice_and_admission() {
    use lumicraft_service::exit_flow::{ExitChoice, ExitKind};
    let service = EditorService::new();
    // 无在办：直接进入保存门，但已经阻止新的出片接纳。
    let v = service.begin_exit(ExitKind::WindowClose, None);
    assert_eq!(v.status, "save-gate");
    assert_eq!(v.kind, "window");
    // 退出意图存在：新出片接纳被拒。
    assert!(service.require_exit_admission().is_err());
    // 留下先赢：解除本轮，可继续接纳。
    let stayed = service.choose_exit(v.generation, ExitChoice::Stay.as_str());
    assert_eq!(stayed.status, "stayed");
    assert!(service.require_exit_admission().is_ok());
}

#[test]
fn c22_05_exit_choice_generation_guarded_and_terminal_kind_preserved() {
    use lumicraft_service::exit_flow::ExitKind;
    let service = EditorService::new();
    let v = service.begin_exit(ExitKind::AppExit, Some(42));
    assert_eq!(v.status, "need-choice");
    assert_eq!(v.kind, "app");
    assert_eq!(v.active_task, Some(42));
    // 重复退出不重建代次。
    let again = service.begin_exit(ExitKind::WindowClose, Some(42));
    assert_eq!(again.generation, v.generation);
    assert_eq!(again.kind, "app", "重复退出不改变原发起的终结类型");
    // 过期代次选择无效。
    let stale = service.choose_exit(v.generation + 99, "wait");
    assert_eq!(stale.status, "need-choice");
    // 等待 → 最终关闭仲裁。
    let wait = service.choose_exit(v.generation, "wait");
    assert_eq!(wait.status, "awaiting");
    let _ = service.exit_tasks_settled(v.generation);
    let finalizing = service.settle_exit_final(v.generation, true);
    assert_eq!(finalizing.status, "finalizing");
    assert_eq!(
        service.choose_exit(v.generation, "stay").status,
        "finalizing"
    );
    let granted = service.grant_exit(v.generation);
    assert_eq!(granted.status, "granted");
    assert_eq!(granted.kind, "app");
}

#[test]
fn c22_05_stop_choice_does_not_treat_a_held_worker_as_settled() {
    use lumicraft_service::batch_export::{BatchItemState, BatchStart, ExportVariantChoice};
    use lumicraft_service::exit_flow::ExitKind;
    let dir = temp_dir("exit-before-claim");
    let service = group(&dir, &["a.png", "b.png"], OpenSource::Files);
    let spec = manifest_req(&service, ExportScope::Stars, 1);
    let manifest = service.prepare_export_manifest(&spec).unwrap();
    let target_dir = dir.join("exports");
    std::fs::create_dir(&target_dir).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&BatchExportRequest {
            workspace_id: spec.workspace_id,
            current_photo_id: spec.current_photo_id,
            activation_id: spec.activation_id,
            base_revision: manifest.base_revision,
            variant_id: manifest.variant_id.clone(),
            base_revision_token: manifest.revision_token.clone(),
            current_confirmation: None,
            target_variants: manifest
                .rows
                .iter()
                .map(|row| ExportVariantChoice {
                    photo_id: row.photo_id.clone(),
                    variant_id: row.variant_id.clone(),
                    revision_token: row.revision_token.clone(),
                })
                .collect(),
            scope: ExportScope::Stars,
            format: OutputFormat::Png,
            size: OutputSize::Original,
            target_dir: target_dir.clone(),
            target_file: None,
            manifest_id: Some(manifest.manifest_id),
            naming: None,
            privacy: None,
        })
        .unwrap()
    else {
        panic!("星标批未接纳")
    };
    let intent = service.begin_exit(ExitKind::WindowClose, None);
    assert_eq!(intent.active_task, Some(batch.id));
    let generation = intent.generation;
    assert_eq!(service.choose_exit(generation, "stop").status, "awaiting");
    assert_eq!(service.exit_tasks_settled(generation).status, "awaiting");
    assert_eq!(
        service.settle_exit_final(generation, true).status,
        "awaiting"
    );
    let settled = service.export_drive(batch.id).unwrap();
    assert!(settled.done);
    assert!(
        settled
            .items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::NotRun))
    );
    assert_eq!(std::fs::read_dir(&target_dir).unwrap().count(), 0);
    assert_eq!(service.exit_tasks_settled(generation).status, "save-gate");
}
