//! V4-20 任务13 定向验证：可续停止、状态/核对/续跑、按尝试条件推进与同名/换目录冲突。
//!
//! 覆盖：
//! - 同批次停止、派工、发布和核对按尝试条件推进（旧尝试不推进较新结算）；
//! - 首片完成且下一行在途时停止、发布回执丢失、重复续跑、单行冲突；
//! - 重开只补剩余行且既有成片字节与编号保持；
//! - 确认后同路径换目录；首次派工前或已记录发布意图后同文件名被占用（含同字节）。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    FrameTransform, LayoutDocument, LayoutNode, LayoutNodeKind, LinearRgb, SliceSettings,
    TextContent,
};
use lumicraft_service::layout_ticket::{
    LayoutTicket, PublishIntent, RowState, begin_row, publish_row, stop_resumable,
};
use lumicraft_service::layout_ticket_flow::{
    finish_row, resume_ticket, start_row, stop_resumable_ticket,
};
use lumicraft_service::{EditorService, LayoutPreflightConfirmation};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-ticket-{tag}-{nanos}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn attach(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

fn fake_glyphs(dir: &Path) -> PathBuf {
    let path = dir.join("glyphs.sh");
    fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"t\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(bytes);
    let mut out = String::new();
    for byte in &digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn file_sha(path: &Path) -> String {
    sha256_hex(&fs::read(path).unwrap())
}

fn confirmation(
    preflight: &lumicraft_service::LayoutExportPreflight,
) -> LayoutPreflightConfirmation {
    LayoutPreflightConfirmation {
        key: preflight.preflight_key.clone(),
        file_name: preflight.file_name.clone(),
        document_key: preflight.document_key.clone(),
        directory_key: preflight.directory_key.clone(),
        mode: preflight.mode.clone(),
        file_names: preflight
            .rows
            .iter()
            .map(|row| row.file_name.clone())
            .collect(),
        draft_id: preflight.draft_id.clone().unwrap_or_default(),
    }
}

/// 3 行 1 列切片作品：底色与跨行文字让每片内容各不相同且可核对。
fn seed_slice_work(root: &Path, cols: u32, rows: u32) -> (EditorService, String, PathBuf) {
    let service = attach(root);
    service.set_coretext_binary(Some(fake_glyphs(root)));
    let created = service.layout_create_blank(240, 180, "可续切片").unwrap();
    let asset_id = created.asset_id.clone();
    let opened = service.layout_open(&asset_id).unwrap();
    let mut doc: LayoutDocument = opened.document;
    doc.background = lumicraft_core::CanvasBackground::Solid(LinearRgb {
        r: 0.2,
        g: 0.3,
        b: 0.4,
    });
    doc.root.children.push(LayoutNode {
        node_id: 2,
        name: "文字".to_string(),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["切片文字".to_string()],
            font_family: "system".to_string(),
            font_size: 20,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            ..TextContent::default()
        }),
        transform: FrameTransform {
            x: 10,
            y: 10,
            width: 220,
            height: 40,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let revision = service
        .layout_commit_step(&asset_id, opened.revision, "可续切片", &doc, "")
        .unwrap();
    let mut settings = SliceSettings::grid(rows, cols);
    settings.order = (0..rows * cols).rev().collect();
    service
        .layout_set_slice_settings(&asset_id, revision, settings, false, "可续切片")
        .unwrap();
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    (service, asset_id, out)
}

fn freeze_slice_ticket(
    service: &EditorService,
    asset_id: &str,
    out: &Path,
    base: &str,
) -> LayoutTicket {
    let pre = service
        .layout_export_preflight(asset_id, out, 240, "png", base, "slice")
        .unwrap();
    assert!(pre.conflict.is_none());
    service
        .layout_export_freeze_slices_preflighted(
            asset_id,
            out,
            240,
            "png",
            base,
            &confirmation(&pre),
        )
        .unwrap()
}

#[test]
fn attempt_conditions_and_resumable_stop_guard_state_machine() {
    let root = temp_dir("attempt");
    let service = attach(&root);
    let created = service.layout_create_blank(20, 20, "状态机").unwrap();
    let binding = lumicraft_core::PhotoBinding {
        content_id: "c".to_string(),
        variant_id: String::new(),
        revision: 1,
        crop_width: 4,
        crop_height: 4,
        input_interpretation: "4:4".to_string(),
        imaging_deps: "d".to_string(),
    };
    let (_, frame_id) = service
        .layout_add_frame(&created.asset_id, 1, binding, "状态机")
        .unwrap();
    let _ = frame_id;
    let archive = service.archive().unwrap();
    let mut ticket = LayoutTicket {
        batch_id: "b-attempt".to_string(),
        target_dir: root.to_string_lossy().to_string(),
        scene: lumicraft_service::layout_ticket_flow::freeze_scene(
            "{}".to_string(),
            "doc".to_string(),
            "0.30.0",
            Vec::new(),
            Vec::new(),
        ),
        rows: (1..=3)
            .map(|i| lumicraft_service::layout_ticket::LayoutTicketRow {
                row_id: format!("b-attempt:r{i}"),
                index: i - 1,
                ordinal: i,
                x: 0,
                y: 0,
                width: 10,
                height: 10,
                file_name: format!("p{i}.png"),
                format: "png".to_string(),
                state: RowState::Pending,
                bytes: None,
                reason: None,
                attempt: 0,
                sha256: None,
                scene_index: 0,
                draft_row_id: String::new(),
                publish_intent: None,
            })
            .collect(),
        stopped: false,
        frozen_revision: 1,
        mode: "slice".to_string(),
        scene_width: 10,
        scene_height: 30,
        scenes: Vec::new(),
        draft_id: String::new(),
        directory_key: String::new(),
    };
    archive.put_layout_ticket(&ticket, "running").unwrap();
    // 尝试号条件：旧领取/旧回执不能推进。
    assert!(
        start_row(&archive, "b-attempt", "b-attempt:r1", Some(1))
            .err()
            .unwrap()
            .stable_code()
            .contains("layout_ticket.attempt_stale")
    );
    let started = start_row(&archive, "b-attempt", "b-attempt:r1", Some(0)).unwrap();
    assert_eq!(started.rows[0].attempt, 1);
    assert!(
        finish_row(&archive, "b-attempt", "b-attempt:r1", 100, Some(0))
            .err()
            .unwrap()
            .stable_code()
            .contains("layout_ticket.attempt_stale")
    );
    finish_row(&archive, "b-attempt", "b-attempt:r1", 100, Some(1)).unwrap();
    // 可续停止：未派工行 → NotRun 且停止后不可领取；继续解除停止保留已发布行。
    let stopped = stop_resumable_ticket(&archive, "b-attempt").unwrap();
    assert!(stopped.stopped);
    assert_eq!(stopped.rows[0].state, RowState::Published);
    assert_eq!(stopped.rows[1].state, RowState::NotRun);
    assert!(
        start_row(&archive, "b-attempt", "b-attempt:r2", None)
            .err()
            .unwrap()
            .stable_code()
            .contains("layout_ticket.stopped")
    );
    let resumed = resume_ticket(&archive, "b-attempt").unwrap();
    assert!(!resumed.stopped);
    assert_eq!(resumed.rows[0].state, RowState::Published);
    assert_eq!(resumed.rows[1].state, RowState::Pending);
    // 纯状态机：发布意图随发布结算清空，停止不丢已发布行。
    begin_row(&mut ticket, "b-attempt:r1", Some(0)).unwrap();
    ticket.rows[0].publish_intent = Some(PublishIntent {
        attempt: 1,
        directory_identity: "d".to_string(),
        path: "p1".to_string(),
        file_name: "p1.png".to_string(),
        temp_file_name: ".p1.tmp".to_string(),
        expected_sha256: "abc".to_string(),
    });
    publish_row(&mut ticket, "b-attempt:r1", 123, Some(1)).unwrap();
    assert!(ticket.rows[0].publish_intent.is_none());
    stop_resumable(&mut ticket);
    assert_eq!(ticket.rows[0].state, RowState::Published);
    assert_eq!(ticket.rows[1].state, RowState::NotRun);
    drop(archive);
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn stop_mid_batch_lost_receipt_duplicate_continue_and_single_row_conflict() {
    let root = temp_dir("midstop");
    let out = root.join("out");
    let (service, asset_id, _) = seed_slice_work(&root, 3, 1);
    let reference_dir = root.join("reference");
    // 用同目录另一份票先得到预期成片字节，供同字节占用冲突夹具使用。
    let reference_out = reference_dir.clone();
    fs::create_dir_all(&reference_out).unwrap();
    let reference_ticket = freeze_slice_ticket(&service, &asset_id, &reference_out, "参考");
    let reference_ticket = service
        .layout_export_run(&reference_ticket.batch_id)
        .unwrap();
    assert!(
        reference_ticket
            .rows
            .iter()
            .all(|r| r.state == RowState::Published)
    );
    let expected_bytes: Vec<Vec<u8>> = reference_ticket
        .rows
        .iter()
        .map(|row| fs::read(reference_out.join(&row.file_name)).unwrap())
        .collect();

    let ticket = freeze_slice_ticket(&service, &asset_id, &out, "续跑");
    let batch_id = ticket.batch_id.clone();
    let rows = ticket.rows.clone();
    assert_eq!(rows.len(), 3);
    // 首片完成且下一行在途时停止：通过派工钩子从档库直接写入暂停领取。
    let archive_for_hook = service.archive().unwrap();
    let stop_batch = batch_id.clone();
    let stopped_once = Arc::new(Mutex::new(false));
    let stopped_once_clone = stopped_once.clone();
    service.set_layout_dispatch_hook_for_test(Some(Arc::new(move || {
        let ticket = archive_for_hook
            .load_layout_ticket(&stop_batch)
            .unwrap()
            .unwrap();
        let first_done = ticket.rows[0].state == RowState::Published;
        if first_done && !*stopped_once_clone.lock().unwrap() {
            *stopped_once_clone.lock().unwrap() = true;
            stop_resumable_ticket(&archive_for_hook, &stop_batch).unwrap();
        }
    })));
    let partial = service.layout_export_run(&batch_id).unwrap();
    assert!(partial.stopped);
    assert_eq!(partial.rows[0].state, RowState::Published, "首片已完成");
    assert!(
        partial.rows[1..]
            .iter()
            .all(|row| row.state == RowState::NotRun),
        "其余行回到未派工"
    );
    let first_bytes = fs::read(out.join(&rows[0].file_name)).unwrap();
    let first_sha = sha256_hex(&first_bytes);
    assert_eq!(first_bytes, expected_bytes[0]);
    assert!(!out.join(&rows[1].file_name).exists());
    assert!(!out.join(&rows[2].file_name).exists());

    // 发布回执丢失：第二行已记录发布意图且暂存与成片都已写出，票内仍是 Running。
    let lost_sha = sha256_hex(&expected_bytes[1]);
    let lost_temp = format!(".lc-v420-lost-{}-a1.tmp", rows[1].row_id);
    fs::write(out.join(&rows[1].file_name), &expected_bytes[1]).unwrap();
    fs::write(out.join(&lost_temp), &expected_bytes[1]).unwrap();
    let mut lost = service.layout_export_status(&batch_id).unwrap();
    lost.rows[1].state = RowState::Running;
    lost.rows[1].attempt = 1;
    lost.rows[1].sha256 = Some(lost_sha.clone());
    lost.rows[1].reason = None;
    lost.rows[1].publish_intent = Some(PublishIntent {
        attempt: 1,
        directory_identity: "lost-dir".to_string(),
        path: out.join(&rows[1].file_name).to_string_lossy().to_string(),
        file_name: rows[1].file_name.clone(),
        temp_file_name: lost_temp.clone(),
        expected_sha256: lost_sha.clone(),
    });
    service
        .archive()
        .unwrap()
        .put_layout_ticket(&lost, "stopped")
        .unwrap();
    // 状态核对按成片与暂存摘要补结算（不重新渲染），但因 directory_identity 与现状不符先核对为目录变化。
    // 用当前目录身份重记意图，模拟同目录的丢失回执。
    let mut check = service.layout_export_status(&batch_id).unwrap();
    assert_eq!(check.rows[1].state, RowState::NeedsReconcile);
    assert_eq!(
        check.rows[1].reason.as_deref(),
        Some("layout_export.dir_changed")
    );
    let dir_key = service
        .layout_export_status(&batch_id)
        .unwrap()
        .directory_key
        .clone();
    assert_ne!(dir_key, "");
    check.rows[1].state = RowState::Running;
    check.rows[1]
        .publish_intent
        .as_mut()
        .unwrap()
        .directory_identity = dir_key.clone();
    service
        .archive()
        .unwrap()
        .put_layout_ticket(&check, "stopped")
        .unwrap();
    let reconciled = service.layout_export_reconcile(&batch_id).unwrap();
    assert_eq!(
        reconciled.rows[1].state,
        RowState::Published,
        "丢失回执按同目录暂存+成片摘要补结算"
    );
    assert!(reconciled.rows[1].publish_intent.is_none());
    assert!(!out.join(&lost_temp).exists(), "补结算后清理本次暂存");
    assert_eq!(
        fs::read(out.join(&rows[1].file_name)).unwrap(),
        expected_bytes[1]
    );
    assert_eq!(
        file_sha(&out.join(&rows[0].file_name)),
        first_sha,
        "既有成片字节不变"
    );

    // 单行冲突：第三行同文件名（甚至字节完全相同）已被占用，重开续跑不覆盖、不复用。
    fs::write(out.join(&rows[2].file_name), &expected_bytes[2]).unwrap();
    let occupied_sha = file_sha(&out.join(&rows[2].file_name));
    service.set_layout_dispatch_hook_for_test(None);
    let resumed = service.layout_export_resume(&batch_id).unwrap();
    assert_eq!(resumed.rows[0].state, RowState::Published);
    assert_eq!(resumed.rows[1].state, RowState::Published);
    assert_eq!(resumed.rows[2].state, RowState::NeedsReconcile);
    assert_eq!(
        resumed.rows[2].reason.as_deref(),
        Some("layout_export.target_exists")
    );
    assert_eq!(
        file_sha(&out.join(&rows[2].file_name)),
        occupied_sha,
        "保留原文件（同字节亦不覆盖）"
    );
    assert_eq!(resumed.rows[2].ordinal, 3, "编号保持");

    // 重复续跑：已发布行与待核对行都不改写文件。
    let again = service.layout_export_run(&batch_id).unwrap();
    assert_eq!(again.rows[0].bytes, resumed.rows[0].bytes);
    assert_eq!(again.rows[1].bytes, resumed.rows[1].bytes);
    assert_eq!(again.rows[2].state, RowState::NeedsReconcile);
    assert_eq!(file_sha(&out.join(&rows[0].file_name)), first_sha);
    assert_eq!(file_sha(&out.join(&rows[2].file_name)), occupied_sha);
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        3,
        "目录中只有三张成片（无残留暂存）"
    );
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn confirmed_directory_replaced_at_same_path_is_detected_without_writing() {
    let root = temp_dir("dirswap");
    let out = root.join("out");
    let (service, asset_id, _) = seed_slice_work(&root, 2, 1);
    let ticket = freeze_slice_ticket(&service, &asset_id, &out, "换目录");
    assert_ne!(ticket.directory_key, "");
    let batch_id = ticket.batch_id.clone();
    let rows = ticket.rows.clone();

    // 确认后同路径换目录：身份变化，未向新目录写出。
    fs::remove_dir_all(&out).unwrap();
    fs::create_dir_all(&out).unwrap();
    let status = service.layout_export_status(&batch_id).unwrap();
    assert!(
        status
            .rows
            .iter()
            .all(|row| row.state == RowState::NeedsReconcile)
    );
    assert!(
        status
            .rows
            .iter()
            .all(|row| row.reason.as_deref() == Some("layout_export.dir_changed"))
    );
    let run = service.layout_export_run(&batch_id).unwrap();
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0, "新目录未被写入");
    assert!(
        run.rows
            .iter()
            .all(|row| row.state == RowState::NeedsReconcile)
    );
    assert_eq!(run.rows[0].ordinal, rows[0].ordinal);
    assert_eq!(run.rows[1].file_name, rows[1].file_name);
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn identical_occupying_file_before_dispatch_and_after_intent_preserves_original() {
    let root = temp_dir("samebytes");
    let out = root.join("out");
    let (service, asset_id, _) = seed_slice_work(&root, 2, 1);
    let reference_out = root.join("expected");
    fs::create_dir_all(&reference_out).unwrap();
    let reference = freeze_slice_ticket(&service, &asset_id, &reference_out, "预期");
    let reference = service.layout_export_run(&reference.batch_id).unwrap();
    let expected: Vec<Vec<u8>> = reference
        .rows
        .iter()
        .map(|row| fs::read(reference_out.join(&row.file_name)).unwrap())
        .collect();

    // 首次派工前占用同一文件名（字节完全相同）→ 保留原文件并停在可核对状态。
    let ticket = freeze_slice_ticket(&service, &asset_id, &out, "占用");
    let batch_id = ticket.batch_id.clone();
    let rows = ticket.rows.clone();
    fs::write(out.join(&rows[0].file_name), &expected[0]).unwrap();
    let original_sha = file_sha(&out.join(&rows[0].file_name));
    let run = service.layout_export_run(&batch_id).unwrap();
    assert_eq!(run.rows[0].state, RowState::NeedsReconcile);
    assert_eq!(
        run.rows[0].reason.as_deref(),
        Some("layout_export.target_exists")
    );
    assert_eq!(run.rows[1].state, RowState::Published, "其他行照常");
    assert_eq!(
        file_sha(&out.join(&rows[0].file_name)),
        original_sha,
        "原文件字节保持"
    );

    // 已记录发布意图后被占用同一文件名（同字节且无原暂存证据）→ 保留原文件并停在可核对状态。
    // 目标目录已有「占用」批次的文件；为第二批腾出目标名，使用独立子目录。
    let out2 = root.join("out2");
    fs::create_dir_all(&out2).unwrap();
    let ticket2 = freeze_slice_ticket(&service, &asset_id, &out2, "意图占用");
    let batch2 = ticket2.batch_id.clone();
    let rows2 = ticket2.rows.clone();
    let mut intent_ticket = service.layout_export_status(&batch2).unwrap();
    intent_ticket.rows[0].state = RowState::Running;
    intent_ticket.rows[0].attempt = 1;
    intent_ticket.rows[0].sha256 = Some(sha256_hex(&expected[0]));
    intent_ticket.rows[0].publish_intent = Some(PublishIntent {
        attempt: 1,
        directory_identity: intent_ticket.directory_key.clone(),
        path: out2.join(&rows2[0].file_name).to_string_lossy().to_string(),
        file_name: rows2[0].file_name.clone(),
        temp_file_name: ".lc-v420-missing.tmp".to_string(),
        expected_sha256: sha256_hex(&expected[0]),
    });
    service
        .archive()
        .unwrap()
        .put_layout_ticket(&intent_ticket, "running")
        .unwrap();
    fs::write(out2.join(&rows2[0].file_name), &expected[0]).unwrap();
    let occupied_sha = file_sha(&out2.join(&rows2[0].file_name));
    let checked = service.layout_export_status(&batch2).unwrap();
    assert_eq!(checked.rows[0].state, RowState::NeedsReconcile);
    assert_eq!(
        checked.rows[0].reason.as_deref(),
        Some("layout_export.temp_missing")
    );
    let resumed = service.layout_export_run(&batch2).unwrap();
    assert_eq!(resumed.rows[0].state, RowState::NeedsReconcile);
    assert_eq!(
        file_sha(&out2.join(&rows2[0].file_name)),
        occupied_sha,
        "原文件未被覆盖或删除"
    );
    drop(service);
    let _ = fs::remove_dir_all(&root);
}
