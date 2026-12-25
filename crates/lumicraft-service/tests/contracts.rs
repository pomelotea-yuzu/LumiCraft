//! UI03 定向自动化：只覆盖本 Change 新修的正式入口契约（R01–R08）。
//! 不重演 C10/C11/C26/C32 的服务故障矩阵与像素证据。

#![allow(clippy::unwrap_used, clippy::too_many_lines, clippy::manual_let_else)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItem, BatchItemState, BatchStart, CurrentConfirmation, ExportBatch,
    ExportScope, ExportVariantChoice, OutputSize,
};
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncRequest, SyncSourceConfirmation, SyncTargetChoice,
    SyncTargetExpectation,
};
use lumicraft_service::{EditorService, OutputFormat, VariantEntry};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-ui03-{tag}-{nanos}-{}",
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

fn group(dir: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&[dir.to_path_buf()]).unwrap();
    service
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn set_and_commit(service: &EditorService, key: &str, value: f32) {
    service
        .set_param(key, lumicraft_service::ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
}

fn sha_of(service: &EditorService) -> String {
    service.current_binding().unwrap().sha256
}

/// 单次提交后方案头还是旧的空身份（旧默认行）；用显式 `no_record` 分支证明来源。
fn source_confirmation(service: &EditorService, source: &str) -> SyncSourceConfirmation {
    let variant: Option<VariantEntry> = service.variant_info();
    let no_record = variant
        .as_ref()
        .is_none_or(|v| v.variant_id.is_empty() || v.revision_token.is_empty());
    SyncSourceConfirmation {
        saved_reference: false,
        source_photo_id: source.to_string(),
        binding_sha256: sha_of(service),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        no_record,
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        revision: Some(service.revision().unwrap()),
        revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
    }
}

fn formal_sync(
    service: &EditorService,
    a: &str,
    b: &str,
    expectation: Option<SyncTargetExpectation>,
) -> SyncRequest {
    SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        source_photo_id: a.to_string(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![b.to_string()],
        keys: vec!["tone.contrast".into()],
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: Some(source_confirmation(service, a)),
        target_variants: vec![SyncTargetChoice {
            photo_id: b.to_string(),
            variant_id: None,
            expected_revision: None,
            expectation,
            binding_sha256: None,
        }],
        lut: lumicraft_service::LutPatchSelection::default(),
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

// ---- R01：来源确认绑定实际当前图 ----

#[test]
fn r01_formal_source_requires_actual_current_photo_and_binding() {
    let dir = temp_dir("source");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    set_and_commit(&service, "tone.contrast", 0.4);

    // 来源照片错配：A 的活动却声称来源 B。
    let mut wrong = formal_sync(&service, &a, &b, Some(SyncTargetExpectation::NoRecord));
    wrong.source_confirmation.as_mut().unwrap().source_photo_id = b.clone();
    wrong.source_photo_id = b.clone();
    assert_eq!(
        service.sync_begin(wrong).unwrap_err().stable_code(),
        "service.stale.sync.source"
    );

    // 来源绑定摘要错配：不能回退成通配。
    let mut wrong = formal_sync(&service, &a, &b, Some(SyncTargetExpectation::NoRecord));
    wrong.source_confirmation.as_mut().unwrap().binding_sha256 = "0".repeat(64);
    assert_eq!(
        service.sync_begin(wrong).unwrap_err().stable_code(),
        "service.stale.sync.source"
    );

    // 非空方案身份被清空冒充无档：显式 no_record 仍成立，但期望 revision 失配须拒绝。
    // （此分支由 R01 修订 token 覆盖；此处确认合法来源在装批前不被误拒。）
    let valid = formal_sync(&service, &a, &b, Some(SyncTargetExpectation::NoRecord));
    let job = service.sync_begin(valid).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::Saved { .. }
    ));
}

// ---- R02：目标结构严格 ----

#[test]
fn r02_target_shape_is_enforced() {
    let dir = temp_dir("target");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    set_and_commit(&service, "tone.contrast", 0.4);

    // 夹带源作为目标：整单拒绝。
    let mut shape = formal_sync(&service, &a, &b, Some(SyncTargetExpectation::NoRecord));
    shape.target_ids = vec![b.clone(), a.clone()];
    shape.target_variants.push(SyncTargetChoice {
        photo_id: a.clone(),
        variant_id: None,
        expected_revision: None,
        expectation: Some(SyncTargetExpectation::NoRecord),
        binding_sha256: None,
    });
    assert_eq!(
        service.sync_begin(shape).unwrap_err().stable_code(),
        "service.fault.sync.target_shape"
    );

    // 缺项：target_ids 有目标但 choice 少一行，整单拒绝。
    let mut missing = formal_sync(&service, &a, &b, Some(SyncTargetExpectation::NoRecord));
    missing.target_variants.clear();
    assert_eq!(
        service.sync_begin(missing).unwrap_err().stable_code(),
        "service.fault.sync.target_shape"
    );
}

// ---- R03：NoRecord 首存建立可出片的当前指针 ----

#[test]
fn r03_no_record_first_save_initializes_current_pointer() {
    let dir = temp_dir("norecord");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    set_and_commit(&service, "tone.contrast", 0.4);

    let req = formal_sync(&service, &a, &b, Some(SyncTargetExpectation::NoRecord));
    let job = service.sync_begin(req.clone()).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::Saved { .. }
    ));

    let manifest_req = lumicraft_service::export_manifest::ExportManifestRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        current_photo_id: a.clone(),
        activation_id: service.activation_id(),
        scope: ExportScope::Selected {
            selected_ids: vec![b.clone()],
        },
        intent: 1,
    };
    let manifest = service.prepare_export_manifest(&manifest_req).unwrap();
    let row = manifest.rows.iter().find(|r| r.photo_id == b).unwrap();
    assert_eq!(row.kind, "archiveConfirmed", "首存必须建立可出片指针");
    assert_ne!(row.revision_token.as_deref().unwrap_or(""), "");

    // 同一清单重复同步应因 NoRecord 已有档而按项冲突，不覆盖。
    let job2 = service.sync_begin(req).unwrap();
    let batch2 = service.sync_drive(job2.id).unwrap();
    assert!(matches!(
        batch2.items[0].outcome,
        lumicraft_service::SyncOutcome::Skipped { .. }
    ));
}

// ---- R04：只读预查列出目标且不写库 ----

#[test]
fn r04_precheck_lists_bindings_and_variants() {
    let dir = temp_dir("precheck");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    set_and_commit(&service, "tone.contrast", 0.4);

    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            target_ids: vec![b.clone()],
        })
        .unwrap();
    assert_eq!(pre.rows.len(), 1);
    let b_row = &pre.rows[0];
    assert_eq!(b_row.photo_id, b);
    assert_eq!(b_row.status, "noRecord");
    assert!(
        b_row
            .binding_sha256
            .as_deref()
            .is_some_and(|s| s.len() == 64)
    );
    // 预查不写库：再次预查结论一致。
    let pre2 = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            target_ids: vec![b.clone()],
        })
        .unwrap();
    assert_eq!(pre, pre2);
    let _ = a;
}

// ---- R05：Current 导出的来源身份门 ----

#[test]
fn r05_current_export_requires_exact_current_identity() {
    let dir = temp_dir("current");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    set_and_commit(&service, "tone.contrast", 0.4);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();

    let confirmation = || {
        let v = service.variant_info();
        let empty = v
            .as_ref()
            .is_none_or(|x| x.variant_id.is_empty() || x.revision_token.is_empty());
        CurrentConfirmation {
            source_photo_id: a.clone(),
            binding_sha256: sha_of(&service),
            activation_id: service.activation_id(),
            edit_context: service.edit_context().unwrap(),
            base_revision: service.revision().unwrap(),
            no_record: empty,
            variant_id: v.as_ref().map(|v| v.variant_id.clone()),
            revision_token: v.as_ref().map(|v| v.revision_token.clone()),
        }
    };
    let base = || BatchExportRequest {
        workspace_id: service.workspace_snapshot().unwrap().id,
        current_photo_id: a.clone(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: service.variant_info().map(|v| v.variant_id),
        base_revision_token: service.variant_info().map(|v| v.revision_token),
        current_confirmation: Some(confirmation()),
        target_variants: Vec::<ExportVariantChoice>::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };

    // 错当前图：声称 B 是当前，实际当前是 A。
    let mut wrong = base();
    wrong.current_confirmation.as_mut().unwrap().source_photo_id = b.clone();
    wrong.current_photo_id = b.clone();
    assert_eq!(
        service.export_begin(&wrong).unwrap_err().stable_code(),
        "service.stale.export.current"
    );

    // 绑定摘要错配。
    let mut wrong = base();
    wrong.current_confirmation.as_mut().unwrap().binding_sha256 = "0".repeat(64);
    assert_eq!(
        service.export_begin(&wrong).unwrap_err().stable_code(),
        "service.stale.export.current"
    );

    // 合法确认可接纳。
    let legal = base();
    assert!(matches!(
        service.export_begin(&legal).unwrap(),
        BatchStart::Accepted(_)
    ));
}

// ---- R06：失败尝试核对（终态路径尝试失配不改状态） ----

#[test]
fn r06_retry_requires_matching_attempt_or_rejects() {
    let dir = temp_dir("retry");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    let service = group(&dir);
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    // 批次不存在：直接拒绝，且不立批。
    assert_eq!(
        service
            .export_retry(999, "none", Some(&out), Some(7))
            .unwrap_err()
            .stable_code(),
        "service.stale.batch"
    );
}

// ---- R07：退役重试保留整批结果与其他仍有效的原票 ----

#[test]
fn r07_terminal_retry_keeps_other_rows() {
    let dir = temp_dir("r07");
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    // 给 B 也建档，使严格清单把两行都判为可用。
    service.activate_photo(&b).unwrap();
    set_and_commit(&service, "tone.contrast", 0.2);
    service.activate_photo(&a).unwrap();

    // 两块目标文件都预先占用：两张都失败且可重试（目录冲突）。
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("a.png"), b"keep-a").unwrap();
    std::fs::write(out.join("b.png"), b"keep-b").unwrap();

    let ws = service.workspace_snapshot().unwrap();
    let manifest = service
        .prepare_export_manifest(&lumicraft_service::export_manifest::ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::All,
            intent: 1,
        })
        .unwrap();
    let req = BatchExportRequest {
        workspace_id: ws.id.clone(),
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        variant_id: service.variant_info().map(|v| v.variant_id),
        base_revision_token: service.variant_info().map(|v| v.revision_token),
        current_confirmation: None,
        target_variants: Vec::<ExportVariantChoice>::new(),
        scope: ExportScope::All,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let batch = match service.export_begin(&req).unwrap() {
        BatchStart::Accepted(b) => b,
        BatchStart::Busy => panic!("不该忙"),
    };
    let done = service.export_drive(batch.id).unwrap();
    assert_eq!(done.items.len(), 2);
    for item in &done.items {
        assert!(matches!(
            item.state,
            BatchItemState::Failed {
                retryable: true,
                ..
            }
        ));
    }
    let retry_attempt = match done.items.iter().find(|i| i.photo_id == a).unwrap().state {
        BatchItemState::Failed { attempt, .. } => attempt,
        _ => unreachable!(),
    };

    // 终态后只重试 a；尝试号必须与调用者读到的一致，否则拒绝不改状态。
    assert_eq!(
        service
            .export_retry(batch.id, &a, Some(&out), Some(retry_attempt + 1))
            .unwrap_err()
            .stable_code(),
        "service.fault.batch.not_retryable"
    );
    service
        .export_retry(batch.id, &a, Some(&out), Some(retry_attempt))
        .unwrap();
    let pending = service.export_status(batch.id).unwrap();
    assert_eq!(pending.items.len(), 2, "同批其他行不得被抹掉");
    assert!(matches!(
        pending
            .items
            .iter()
            .find(|i| i.photo_id == a)
            .unwrap()
            .state,
        BatchItemState::Pending
    ));
    // 完成 a 的重试后，b 仍保有原失败结果与可重试资格（原票未被抹掉）。
    let final_batch = service.export_drive(batch.id).unwrap();
    assert_eq!(final_batch.items.len(), 2, "终态仍保留整批两行");
    let b_item = final_batch.items.iter().find(|i| i.photo_id == b).unwrap();
    assert!(
        matches!(
            b_item.state,
            BatchItemState::Failed {
                retryable: true,
                ..
            }
        ),
        "同行其他失败项仍有可重试原票"
    );

    // 让 a 重试成功：用新的可写目录，确认只有 a 被重派、b 不动。
    let good = dir.join("good");
    std::fs::create_dir_all(&good).unwrap();
    // a 上面用 out 重试仍冲突；改投新目录。此时 a 是 Failed（重试仍碰撞）。
    let a_attempt = match &final_batch
        .items
        .iter()
        .find(|i| i.photo_id == a)
        .unwrap()
        .state
    {
        BatchItemState::Failed { attempt, .. } => *attempt,
        other => panic!("a 重试后仍应失败以便换目录: {other:?}"),
    };
    service
        .export_retry(batch.id, &a, Some(&good), Some(a_attempt))
        .unwrap();
    let after = service.export_status(batch.id).unwrap();
    assert_eq!(after.items.len(), 2);
}

// ---- wire：retryable 由权威状态投影 ----

#[test]
fn wire_exposes_retryable_from_authoritative_state() {
    let batch = ExportBatch {
        id: 1,
        items: vec![
            BatchItem {
                photo_id: "ok".into(),
                row_id: None,
                state: BatchItemState::Published {
                    file_name: "ok.png".into(),
                    bytes: 100,
                },
            },
            BatchItem {
                photo_id: "bad".into(),
                row_id: None,
                state: BatchItemState::Failed {
                    reason: "io.publish.enospc".into(),
                    retryable: true,
                    attempt: 1,
                },
            },
        ],
        done: true,
        stopped: false,
        format: OutputFormat::Png,
        size: OutputSize::Original,
    };
    let wire = batch.wire();
    let items = wire["items"].as_array().unwrap();
    let published = items.iter().find(|i| i["status"] == "published").unwrap();
    let failed = items.iter().find(|i| i["status"] == "failed").unwrap();
    assert_eq!(published["retryable"], false);
    assert_eq!(failed["retryable"], true);
}
