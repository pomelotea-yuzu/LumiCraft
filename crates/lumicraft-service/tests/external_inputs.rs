//! BR02 定向集成：绑定等价表示、冻结后换源、失败隔离、重试租约与无引用回归。
//! 只用自研合成样点表与合成照片；不重跑历史 RAW／格式／GUI 矩阵。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines
)]

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Barrier;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{RenderTarget, SampleTable};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{
    EditorService, OutputFormat, ParamValue, PreviewDecision, PreviewTask, ServiceError,
    ViewportSignature,
};

#[path = "support/br02_inputs.rs"]
mod inputs;
#[path = "support/br02_provider.rs"]
mod provider_support;

use provider_support::TestExternalProvider;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-br02-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sha256(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(std::fs::read(path).unwrap());
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    hex
}

fn table(samples: Vec<f32>) -> SampleTable {
    let (w, h, c) = inputs::dimensions();
    SampleTable {
        width: w,
        height: h,
        channels: c,
        samples,
    }
}

fn fixture(dir: &Path) -> (Arc<TestExternalProvider>, Vec<f32>, Vec<f32>, PathBuf) {
    let base_samples = inputs::canonical_samples(1);
    let later_samples = inputs::changed_samples();
    let base = table(base_samples.clone());
    let later = table(later_samples.clone());
    let provider = Arc::new(TestExternalProvider::new(&base, &later));
    let original = inputs::write_table(
        dir,
        "table-base.bin",
        &base_samples,
        inputs::Representation::CANONICAL,
    );
    let equivalent = inputs::write_table(
        dir,
        "table-equivalent.bin",
        &base_samples,
        inputs::Representation::EQUIVALENT,
    );
    let changed = inputs::write_table(
        dir,
        "table-later.bin",
        &later_samples,
        inputs::Representation::CANONICAL,
    );
    provider.set_candidate(
        &base.content_id(),
        original,
        inputs::Representation::CANONICAL,
    );
    provider.set_candidate(
        &later.content_id(),
        changed,
        inputs::Representation::CANONICAL,
    );
    (provider, base_samples, later_samples, equivalent)
}

fn single_service(dir: &Path, provider: Arc<TestExternalProvider>) -> EditorService {
    std::fs::write(dir.join("sample.png"), inputs::ramp_png(48, 32)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.set_external_provider_for_test(provider);
    service.open_group(&[dir.to_path_buf()]).unwrap();
    service
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn capture(
    service: &EditorService,
    seq: u64,
    target: RenderTarget,
) -> (PreviewTask, lumicraft_io::Srgb8) {
    let task = match service.request_preview(seq, viewport(), target).unwrap() {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).unwrap();
    let done = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, lumicraft_service::PreviewEvent::FrameAccepted(_)))
    );
    (task, frame.pixels)
}

fn source_pixels(dir: &Path, name: &str) -> Vec<u8> {
    let decoded = image::open(dir.join(name)).unwrap().to_rgba8();
    decoded.into_raw()
}

/// BR02-01：等价表示逐像素一致；错内容、缺候选、坏解释明确失败；慢旧帧不倒写新上下文。
#[test]
fn preview_binds_canonical_content_and_rejects_stale_or_wrong_inputs() {
    let dir = temp_dir("preview");
    let (provider, base_samples, _later_samples, equivalent) = fixture(&dir);
    let service = single_service(&dir, Arc::clone(&provider));
    let source = source_pixels(&dir, "sample.png");
    let expected = inputs::expected_rgba(&source, &base_samples, 1);

    let (task, frame) = capture(&service, 1, RenderTarget::Full);
    assert_eq!(frame.rgba, expected, "预览必须等于同构建独立参考");
    let original_digest = task.inputs[0].raw_digest.clone();
    let original_id = task.snapshot.imaging_id();
    let develop_key = task.snapshot.develop_key();
    let original_plan = task.plan_id.clone();

    // 第二表示：原字节不同、表示不同，解码后规范内容相同。
    provider.set_candidate(
        &provider.base_id(),
        equivalent,
        inputs::Representation::EQUIVALENT,
    );
    let (task2, frame2) = capture(&service, 2, RenderTarget::Full);
    assert_eq!(frame2.rgba, expected);
    assert_ne!(task2.inputs[0].raw_digest, original_digest);
    assert_ne!(
        task2.inputs[0].representation,
        task.inputs[0].representation
    );
    assert_eq!(task2.snapshot.imaging_id(), original_id);
    assert_eq!(task2.plan_id, original_plan);

    // 不相容解释、同名异内容、缺失候选分别失败，不能静默走中性快路。
    provider.set_interpretation(99);
    assert_eq!(
        service
            .request_preview(3, viewport(), RenderTarget::Full)
            .unwrap_err(),
        ServiceError::External("unsupported_interpretation".to_string())
    );
    provider.set_interpretation(1);
    provider.remove_candidate(&provider.base_id());
    assert_eq!(
        service
            .request_preview(4, viewport(), RenderTarget::Full)
            .unwrap_err(),
        ServiceError::External("candidate_missing".to_string())
    );
    provider.set_candidate(
        &provider.base_id(),
        dir.join("table-base.bin"),
        inputs::Representation::CANONICAL,
    );

    // 解释版本变化：成像／计划身份变，显影缓存键不变，像素按解释改变。
    provider.set_interpretation(2);
    let (task5, frame5) = capture(&service, 5, RenderTarget::Full);
    assert_eq!(
        frame5.rgba,
        inputs::expected_rgba(&source, &base_samples, 2)
    );
    assert_ne!(task5.snapshot.imaging_id(), original_id);
    assert_ne!(task5.plan_id, original_plan);
    assert_eq!(task5.snapshot.develop_key(), develop_key);
    provider.set_interpretation(1);

    // 慢准备交错：旧请求停在绑定，新上下文的失败请求先返回，旧帧不能冒充成功。
    let barrier = Arc::new(Barrier::new(2));
    provider.set_barrier(&provider.base_id(), Some(Arc::clone(&barrier)));
    let service = Arc::new(service);
    let (notify_tx, notify_rx) = std::sync::mpsc::channel();
    provider.set_notify(Some(notify_tx));
    let old_thread = {
        let service = Arc::clone(&service);
        std::thread::spawn(move || service.request_preview(6, viewport(), RenderTarget::Full))
    };
    barrier.wait();
    service
        .set_param("tone.contrast", ParamValue::F32(0.0))
        .unwrap();
    service.commit().unwrap();
    service.bump_view_generation();
    provider.set_source_content(&sha256(&dir.join("sample.png")), provider.later_id());
    provider.remove_candidate(&provider.later_id());
    let newer_thread = {
        let service = Arc::clone(&service);
        std::thread::spawn(move || service.request_preview(7, viewport(), RenderTarget::Full))
    };
    let later_id = provider.later_id();
    let mut notified = String::new();
    while notified != later_id {
        notified = notify_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("新请求应到达定位点");
    }
    barrier.wait();
    let newer = newer_thread.join().unwrap().unwrap_err();
    assert_eq!(
        newer,
        ServiceError::External("candidate_missing".to_string())
    );
    let outcome = old_thread.join().unwrap();
    provider.set_notify(None);
    let service = Arc::try_unwrap(service).expect("测试线程已退出");
    assert!(
        !matches!(
            outcome,
            Ok(PreviewDecision::Start(_) | PreviewDecision::Queue(_))
        ),
        "旧准备完成后不得拿到票据"
    );
    provider.set_barrier(&provider.base_id(), None);
    provider.set_candidate(
        &provider.later_id(),
        dir.join("table-later.bin"),
        inputs::Representation::CANONICAL,
    );
    provider.set_source_content(&sha256(&dir.join("sample.png")), provider.base_id());
    let (task8, frame8) = capture(&service, 8, RenderTarget::Full);
    assert_eq!(frame8.rgba, expected, "失败之后的有效请求仍能完成");
    assert_eq!(task8.snapshot.imaging_id(), original_id);
}

static MANIFEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn export_request(service: &EditorService, dir: &Path, scope: ExportScope) -> BatchExportRequest {
    let ws = service.workspace_snapshot().unwrap();
    // FIX05：所选／整组必须展示同一份清单；当前范围沿用原请求。
    let manifest_id = if matches!(scope, ExportScope::Current) {
        None
    } else {
        let ids: Vec<String> = match &scope {
            ExportScope::All => ws.entries.iter().map(|e| e.photo_id.clone()).collect(),
            ExportScope::Selected { selected_ids } => selected_ids.clone(),
            ExportScope::Current => Vec::new(),
            ExportScope::Stars => ws.stars.clone(),
            ExportScope::Culling { .. } | ExportScope::PhotoSet { .. } => {
                unreachable!("选片与组图来源不在该编辑器夹具中使用")
            }
        };
        let manifest = service
            .prepare_export_manifest(&ExportManifestRequest {
                workspace_id: ws.id.clone(),
                current_photo_id: ws.current.clone().unwrap(),
                activation_id: service.activation_id(),
                scope: scope.clone(),
                intent: MANIFEST_SEQ.fetch_add(1, Ordering::SeqCst),
            })
            .unwrap();
        assert_eq!(manifest.photo_ids(), ids);
        Some(manifest.manifest_id)
    };
    let variant = service.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: dir.to_path_buf(),
        target_file: None,
        manifest_id,
        naming: None,
        privacy: None,
    }
}

fn read_output(out: &Path, name: &str) -> Vec<u8> {
    let decoded = image::open(out.join(name)).unwrap().to_rgba8();
    decoded.into_raw()
}

/// BR02-02：接纳后换源／改确认不影响成片；准备失败项不派工、不发布，邻项继续。
#[test]
fn accepted_export_uses_frozen_inputs_and_isolates_prepare_failure() {
    let dir = temp_dir("export");
    let out = temp_dir("out");
    let (provider, base_samples, later_samples, _equivalent) = fixture(&dir);
    for (seed, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        std::fs::write(
            dir.join(name),
            inputs::ramp_png_seeded(48, 32, seed as u32 + 1),
        )
        .unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.set_external_provider_for_test(
        provider.clone() as Arc<dyn lumicraft_service::external::ExternalProvider>
    );
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png"), dir.join("c.png")])
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let ids: Vec<String> = ws.entries.iter().map(|e| e.photo_id.clone()).collect();
    let names: Vec<String> = ws.entries.iter().map(|e| e.name.clone()).collect();

    // B 用已确认修订绑定另一张表；A 有未确认草稿；C 绑到缺失候选。
    service.activate_photo(&ids[1]).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.activate_photo(&ids[0]).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.5))
        .unwrap();
    let bad_id = table(inputs::canonical_samples(2)).content_id();
    provider.set_source_content(&sha256(&dir.join("c.png")), bad_id);

    let req = export_request(&service, &out, ExportScope::All);
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("首个批次不该忙"),
    };
    let failed_before = batch.items[2].state.clone();
    assert!(
        matches!(failed_before, BatchItemState::Failed { ref reason, .. } if reason.contains("candidate_missing")),
        "接纳前无法满足绑定的项只留失败回执: {failed_before:?}"
    );

    // 接纳后原地换源并改当前确认态。
    let changed = inputs::write_table(
        &dir,
        "swapped-base.bin",
        &inputs::changed_samples(),
        inputs::Representation::CANONICAL,
    );
    provider.set_candidate(
        &provider.base_id(),
        changed,
        inputs::Representation::CANONICAL,
    );
    service.commit().unwrap();

    let done = service.export_drive(batch.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "A 应成功: {:?}",
        done.items[0].state
    );
    assert!(
        matches!(done.items[1].state, BatchItemState::Published { .. }),
        "B 应成功: {:?}",
        done.items[1].state
    );
    assert_eq!(
        done.items[2].state, failed_before,
        "失败原因不被停止或派工覆写"
    );
    assert!(!out.join(&names[2]).exists(), "失败项没有成片");

    let a = source_pixels(&dir, "a.png");
    assert_eq!(
        read_output(&out, &names[0]),
        inputs::expected_rgba(&a, &base_samples, 1)
    );
    let b = source_pixels(&dir, "b.png");
    assert_eq!(
        read_output(&out, &names[1]),
        inputs::expected_rgba(&b, &later_samples, 1)
    );
}

/// BR02-05：资源请求失败不影响无引用旧档的预览、出片、保存与重开。
#[test]
fn no_reference_workflow_survives_a_failed_resource_request() {
    let dir = temp_dir("noref");
    let out = temp_dir("noref-out");
    let (provider, _, _, _) = fixture(&dir);
    let failed = EditorService::new();
    failed.attach_archive(&dir.join("workspace-a")).unwrap();
    failed.set_external_provider_for_test(
        provider.clone() as Arc<dyn lumicraft_service::external::ExternalProvider>
    );
    std::fs::write(dir.join("a.png"), inputs::ramp_png(48, 32)).unwrap();
    failed.open_group(&[dir.join("a.png")]).unwrap();
    provider.remove_candidate(&provider.base_id());
    assert_eq!(
        failed
            .request_preview(1, viewport(), RenderTarget::Full)
            .unwrap_err(),
        ServiceError::External("candidate_missing".to_string())
    );
    failed.close_archive().unwrap();
    drop(failed);

    // 同一个源文件、无提供者：V1 路径不新增引用，也不要求资源租约。
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace-b")).unwrap();
    service.open_group(&[dir.join("a.png")]).unwrap();
    let (baseline_task, baseline) = capture(&service, 1, RenderTarget::Full);
    assert_eq!(baseline_task.snapshot.external_refs.len(), 0);
    assert_eq!(service.budget_snapshot().external, 0);
    assert_eq!(
        baseline.rgba,
        source_pixels(&dir, "a.png"),
        "无引用路径保持 V1 基线像素"
    );

    // 同输入、同目标的另一无提供者服务：三层身份与像素逐项一致。
    let reference = EditorService::new();
    reference
        .attach_archive(&dir.join("workspace-reference"))
        .unwrap();
    reference.open_group(&[dir.join("a.png")]).unwrap();
    let (reference_task, reference_frame) = capture(&reference, 1, RenderTarget::Full);
    assert_eq!(reference_frame.rgba, baseline.rgba);
    assert_eq!(
        reference_task.snapshot.imaging_id(),
        baseline_task.snapshot.imaging_id()
    );
    assert_eq!(reference_task.plan_id, baseline_task.plan_id);
    assert_eq!(
        reference_task.snapshot.develop_key(),
        baseline_task.snapshot.develop_key()
    );
    reference.close_archive().unwrap();
    drop(reference);

    let req = export_request(&service, &out, ExportScope::Current);
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    let revision = service.revision().unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.25))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(service.revision().unwrap(), revision + 1);
    service.close_archive().unwrap();
    drop(service);

    let reopened = EditorService::new();
    reopened.attach_archive(&dir.join("workspace-b")).unwrap();
    reopened.open_group(&[dir.join("a.png")]).unwrap();
    assert_eq!(reopened.revision().unwrap(), revision + 1);
    assert_eq!(
        reopened
            .document()
            .unwrap()
            .global
            .f32(&lumicraft_core::ParamKey::new(
                lumicraft_core::Domain::Tone,
                "contrast"
            )),
        0.25
    );
}

/// BR02-03：在办重试由同一驱动拿原冻结值；终态重试只接受可验证的等效输入。
#[test]
fn retries_keep_the_original_frozen_inputs() {
    use lumicraft_service::budget::BudgetConfig;
    use lumicraft_service::faults::{FaultInjector, FaultPoint};

    let dir = temp_dir("retry");
    let out = temp_dir("retry-out");
    let alternate = temp_dir("retry-alternate");
    let (provider, base_samples, _, equivalent) = fixture(&dir);
    for (seed, name) in ["a.png", "b.png"].into_iter().enumerate() {
        std::fs::write(
            dir.join(name),
            inputs::ramp_png_seeded(48, 32, seed as u32 + 1),
        )
        .unwrap();
    }
    std::fs::write(out.join("a.png"), b"keep-me").unwrap();
    let service = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(
            FaultPoint::BeforePublish,
            std::time::Duration::from_millis(80),
        ),
    ));
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.set_external_provider_for_test(
        provider.clone() as Arc<dyn lumicraft_service::external::ExternalProvider>
    );
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png")])
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let ids: Vec<String> = ws.entries.iter().map(|e| e.photo_id.clone()).collect();
    let names: Vec<String> = ws.entries.iter().map(|e| e.name.clone()).collect();

    let req = export_request(&service, &out, ExportScope::All);
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    let located_before = provider.calls(&provider.base_id());
    let driver = {
        let service = Arc::clone(&service);
        let id = batch.id;
        std::thread::spawn(move || service.export_drive(id))
    };
    while !matches!(
        service.export_status(batch.id).unwrap().items[0].state,
        BatchItemState::Failed { .. }
    ) {
        std::thread::yield_now();
    }
    // 同名异内容替换：在办重试不能回读它。
    let changed = inputs::write_table(
        &dir,
        "retry-wrong.bin",
        &inputs::changed_samples(),
        inputs::Representation::CANONICAL,
    );
    provider.set_candidate(
        &provider.base_id(),
        changed,
        inputs::Representation::CANONICAL,
    );
    service
        .export_retry(batch.id, &ids[0], Some(&alternate), None)
        .unwrap();
    let done = driver.join().unwrap().unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "A 在办重试应成功: {:?}",
        done.items[0].state
    );
    assert!(matches!(
        done.items[1].state,
        BatchItemState::Published { .. }
    ));
    assert_eq!(
        provider.calls(&provider.base_id()),
        located_before,
        "在办重试不再定位候选"
    );
    // 整个批次只由上面那一个驱动线程跑完；没有第二个 export_drive 接线。
    assert_eq!(done.id, batch.id);
    let source = source_pixels(&dir, "a.png");
    assert_eq!(
        read_output(&alternate, &names[0]),
        inputs::expected_rgba(&source, &base_samples, 1)
    );
    assert_eq!(std::fs::read(out.join(&names[0])).unwrap(), b"keep-me");

    // 恢复正确候选，再为终态重试构造一次可重试的发布冲突。
    provider.set_candidate(
        &provider.base_id(),
        dir.join("table-base.bin"),
        inputs::Representation::CANONICAL,
    );
    // 终态重试：同名异内容明确失败，等效表示可恢复；两次都不改原回执资格。
    let terminal = temp_dir("terminal");
    let failed_dir = temp_dir("terminal-fail");
    let failed_out = temp_dir("terminal-out");
    std::fs::write(failed_dir.join("a.png"), inputs::ramp_png_seeded(48, 32, 9)).unwrap();
    std::fs::write(failed_out.join("a.png"), b"keep-me").unwrap();
    let terminal_service = EditorService::new();
    terminal_service
        .attach_archive(&failed_dir.join("workspace"))
        .unwrap();
    terminal_service.set_external_provider_for_test(
        provider.clone() as Arc<dyn lumicraft_service::external::ExternalProvider>
    );
    terminal_service
        .open_group(&[failed_dir.join("a.png")])
        .unwrap();
    let failed_id = terminal_service
        .workspace_snapshot()
        .unwrap()
        .current
        .unwrap();
    let failed_req = export_request(&terminal_service, &failed_out, ExportScope::Current);
    let failed_batch = match terminal_service.export_begin(&failed_req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    let failed_done = terminal_service.export_drive(failed_batch.id).unwrap();
    assert!(
        matches!(failed_done.items[0].state, BatchItemState::Failed { .. }),
        "终态批次应先失败: {:?}",
        failed_done.items[0].state
    );
    // 同名异内容：终态重取失败，不改回执和重试资格。
    provider.set_candidate(
        &provider.base_id(),
        dir.join("retry-wrong.bin"),
        inputs::Representation::CANONICAL,
    );
    let err = terminal_service
        .export_retry(failed_batch.id, &failed_id, Some(&terminal), None)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.external.content_mismatch");
    assert_eq!(
        terminal_service
            .export_status(failed_batch.id)
            .unwrap()
            .items[0]
            .state,
        failed_done.items[0].state,
        "失败重取不改回执"
    );
    // 可验证的第二表示：只重试该失败项，像素仍按原冻结引用。
    provider.set_candidate(
        &provider.base_id(),
        equivalent,
        inputs::Representation::EQUIVALENT,
    );
    terminal_service
        .export_retry(failed_batch.id, &failed_id, Some(&terminal), None)
        .unwrap();
    let retried = terminal_service.export_drive(failed_batch.id).unwrap();
    assert!(matches!(
        retried.items[0].state,
        BatchItemState::Published { .. }
    ));
    let source = source_pixels(&failed_dir, "a.png");
    assert_eq!(
        read_output(&terminal, "a.png"),
        inputs::expected_rgba(&source, &base_samples, 1)
    );
}

/// BR02-04：先租后分配、重叠计入峰值、单项提前释放、停止后归零且可再接纳。
#[test]
fn small_budget_rejects_before_allocation_and_releases_per_item() {
    use lumicraft_service::budget::BudgetConfig;
    use lumicraft_service::faults::{FaultInjector, FaultPoint};

    let dir = temp_dir("budget");
    let out = temp_dir("budget-out");
    let (provider, base_samples, _, _) = fixture(&dir);
    for (seed, name) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        std::fs::write(
            dir.join(name),
            inputs::ramp_png_seeded(48, 32, seed as u32 + 1),
        )
        .unwrap();
    }
    let config = BudgetConfig {
        max_external_bytes: inputs::TABLE_BYTES * 3,
        ..BudgetConfig::default()
    };
    let service = Arc::new(EditorService::with_config(
        config,
        FaultInjector::none().with_delay(
            FaultPoint::BeforePublish,
            std::time::Duration::from_millis(60),
        ),
    ));
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.set_external_provider_for_test(
        provider.clone() as Arc<dyn lumicraft_service::external::ExternalProvider>
    );
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png"), dir.join("c.png")])
        .unwrap();

    let req = export_request(&service, &out, ExportScope::All);
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    assert_eq!(
        batch.items[2].state,
        BatchItemState::Failed {
            reason: "service.budget.external".to_string(),
            retryable: false,
            attempt: 0,
        }
    );
    assert_eq!(service.budget_snapshot().external, inputs::TABLE_BYTES * 2);
    assert_eq!(
        service.budget_snapshot().peak_external,
        inputs::TABLE_BYTES * 3
    );
    let allocations = service.external_allocations();
    assert_eq!(
        allocations, 5,
        "两项各两次分配，第三项只在原字节后拒绝解码分配"
    );

    let driver = {
        let service = Arc::clone(&service);
        let id = batch.id;
        std::thread::spawn(move || service.export_drive(id))
    };
    let mut saw_partial_release = false;
    while !service.export_status(batch.id).unwrap().done {
        if service.budget_snapshot().external == inputs::TABLE_BYTES {
            saw_partial_release = true;
        }
        std::thread::yield_now();
    }
    let done = driver.join().unwrap().unwrap();
    assert!(saw_partial_release, "单项完成后不必等整批就归还独占额度");
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert!(matches!(
        done.items[1].state,
        BatchItemState::Published { .. }
    ));
    assert_eq!(service.budget_snapshot().external, 0, "终态全部归还");
    assert_eq!(
        service.external_allocations(),
        allocations,
        "超限在大分配前拒绝"
    );

    // 非法维度不申请字节；损坏候选只申请原字节、不申请解码临时量。
    provider.set_dimensions(&provider.base_id(), Some((0, 2, 2)));
    assert_eq!(
        service
            .request_preview(1, viewport(), RenderTarget::Full)
            .unwrap_err(),
        ServiceError::External("invalid_dimensions".to_string())
    );
    assert_eq!(service.external_allocations(), allocations);
    provider.set_dimensions(&provider.base_id(), None);
    std::fs::write(dir.join("table-base.bin"), b"short").unwrap();
    assert_eq!(
        service
            .request_preview(2, viewport(), RenderTarget::Full)
            .unwrap_err(),
        ServiceError::External("invalid_length".to_string())
    );
    assert_eq!(service.external_allocations(), allocations + 1);

    // 停止仍在办的一批：未运行项不发布、已发布项不回滚，额度归零后可再接纳。
    std::fs::write(
        dir.join("table-base.bin"),
        inputs::stored_bytes(&base_samples, inputs::Representation::CANONICAL),
    )
    .unwrap();
    let stop_req = export_request(&service, &out, ExportScope::All);
    let stop_batch = match service.export_begin(&stop_req).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("终态应释放工作位"),
    };
    assert!(service.export_stop(stop_batch.id));
    let stopped = service.export_drive(stop_batch.id).unwrap();
    assert!(stopped.stopped);
    assert_eq!(service.budget_snapshot().external, 0);
    let next_req = export_request(&service, &out, ExportScope::Current);
    assert!(matches!(
        service.export_begin(&next_req).unwrap(),
        BatchStart::Accepted(_)
    ));
}
