//! V4-20 任务11 定向验证：整幅／切片／套版逐行出片预检与确认凭证。
//!
//! 覆盖：服务端核对场景依赖、目标矩形、格式、目录身份与文件名；凭证过期分类
//! （改内容、换目录、预检失效）；同名文件出现后拒绝覆盖并重新预检建议新名；
//! 切片顺序与命名一致、冲突位置；套版编号空位、单行受阻、修复后按原编号补位。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use lumicraft_core::{LayoutBatchDraft, LayoutBatchRow, SliceSettings};
use lumicraft_service::{EditorService, LayoutPreflightConfirmation, RowState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-pf-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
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

fn confirmation(
    preflight: &lumicraft_service::LayoutExportPreflight,
) -> LayoutPreflightConfirmation {
    LayoutPreflightConfirmation {
        key: preflight.preflight_key.clone(),
        file_name: preflight.file_name.clone(),
        document_key: preflight.document_key.clone(),
        directory_key: preflight.directory_key.clone(),
        ..Default::default()
    }
}

#[test]
fn whole_preflight_binds_content_directory_and_file_name_and_guards_acceptance() {
    let root = temp_dir("whole");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let service = attach(&root);
    let created = service.layout_create_blank(300, 200, "全景作品").unwrap();
    let asset_id = created.asset_id.clone();

    let preflight = service
        .layout_export_preflight(&asset_id, &out, 600, "png", "全景作品", "whole")
        .unwrap();
    assert_eq!(preflight.mode, "whole");
    assert_eq!(preflight.revision, 1);
    assert_eq!((preflight.width, preflight.height), (600, 400));
    assert_eq!(preflight.format, "png");
    assert_eq!(preflight.file_name, "全景作品.png");
    assert_eq!(preflight.rows.len(), 1);
    let row = &preflight.rows[0];
    assert_eq!(row.ordinal, 1);
    assert_eq!(row.state, "ready");
    assert_eq!((row.x, row.y, row.width, row.height), (0, 0, 600, 400));
    assert_eq!(row.file_name, "全景作品.png");
    assert_ne!(preflight.preflight_key, "");
    assert_ne!(preflight.document_key, "");
    assert_ne!(preflight.directory_key, "");

    // 预检后改内容（新增空框提交一步）：确认凭证失效并归类为内容变化，不落任何文件。
    let stale = confirmation(&preflight);
    let _ = service
        .layout_add_empty_frame(&asset_id, 1, "全景作品")
        .unwrap();
    let error = service
        .layout_export_freeze_preflighted(&asset_id, &out, 600, "png", "全景作品", &stale)
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("content_changed"),
        "{}",
        error.stable_code()
    );
    assert!(!out.join("全景作品.png").exists());

    // 重新预检后换目录（同路径替换为新目录）：目录身份变化被拒。
    let preflight = service
        .layout_export_preflight(&asset_id, &out, 600, "png", "全景作品", "whole")
        .unwrap();
    assert_ne!(preflight.preflight_key, stale.key);
    let confirm_dir = confirmation(&preflight);
    let old_out = root.join("out-old");
    fs::rename(&out, &old_out).unwrap();
    fs::create_dir_all(&out).unwrap();
    let error = service
        .layout_export_freeze_preflighted(&asset_id, &out, 600, "png", "全景作品", &confirm_dir)
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("dir_changed"),
        "{}",
        error.stable_code()
    );

    // 新目录预检后出现同名文件：保留原文件并拒绝接纳。
    let preflight = service
        .layout_export_preflight(&asset_id, &out, 600, "png", "全景作品", "whole")
        .unwrap();
    let planned_name = preflight.file_name.clone();
    fs::write(out.join(&planned_name), b"original-bytes").unwrap();
    let error = service
        .layout_export_freeze_preflighted(
            &asset_id,
            &out,
            600,
            "png",
            "全景作品",
            &confirmation(&preflight),
        )
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("file_conflict"),
        "{}",
        error.stable_code()
    );
    assert_eq!(
        fs::read(out.join(&planned_name)).unwrap(),
        b"original-bytes",
        "同名原文件必须保留"
    );

    // 重新预检：建议顺延新名（-1），确认后写出新文件且原文件字节不变。
    let preflight = service
        .layout_export_preflight(&asset_id, &out, 600, "png", "全景作品", "whole")
        .unwrap();
    assert_eq!(preflight.file_name, "全景作品-1.png");
    assert_ne!(preflight.preflight_key, stale.key);
    let ticket = service
        .layout_export_freeze_preflighted(
            &asset_id,
            &out,
            600,
            "png",
            "全景作品",
            &confirmation(&preflight),
        )
        .unwrap();
    assert_eq!(ticket.rows[0].file_name, "全景作品-1.png");
    let ticket = service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        ticket.rows[0].state,
        RowState::Published,
        "{:?}",
        ticket.rows[0].reason
    );
    assert!(out.join("全景作品-1.png").exists());
    assert_eq!(
        fs::read(out.join(&planned_name)).unwrap(),
        b"original-bytes",
        "发布后原同名文件保持原样"
    );
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn slice_preflight_checks_order_naming_rects_format_and_reconfirms_on_file_or_content_change() {
    let root = temp_dir("slice");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let service = attach(&root);
    let created = service.layout_create_blank(4033, 3025, "拼图作品").unwrap();
    let asset_id = created.asset_id.clone();
    service
        .layout_set_slice_settings(&asset_id, 1, SliceSettings::grid(3, 3), false, "拼图作品")
        .unwrap();
    let reverse: Vec<u32> = (0..9).rev().collect();
    let revision = service
        .layout_set_slice_order(&asset_id, 2, &reverse, "拼图作品")
        .unwrap();

    let preflight = service
        .layout_export_preflight(&asset_id, &out, 1600, "png", "拼图", "slice")
        .unwrap();
    assert_eq!(preflight.mode, "slice");
    assert_eq!((preflight.width, preflight.height), (1600, 1200));
    assert!(preflight.conflict.is_none());
    assert_eq!(preflight.rows.len(), 9);
    // 出片顺序与命名一致：序号 1..9 对应手动顺序（右下格排首位）与 _1.._9。
    for (position, row) in preflight.rows.iter().enumerate() {
        let ordinal = u32::try_from(position + 1).unwrap();
        assert_eq!(row.ordinal, ordinal);
        assert_eq!(row.file_name, format!("拼图_{ordinal}.png"));
        assert_eq!(row.state, "ready");
        assert_eq!(row.format, "png");
    }
    let first = &preflight.rows[0];
    assert_eq!((first.index, first.row, first.column), (8, 2, 2));
    assert_eq!(
        (first.x, first.y, first.width, first.height),
        (1066, 799, 534, 401)
    );
    let last = &preflight.rows[8];
    assert_eq!((last.index, last.row, last.column), (0, 0, 0));
    assert_eq!((last.x, last.y, last.width, last.height), (0, 0, 533, 400));
    let mut total_width = 0;
    for row in preflight.rows.iter().filter(|row| row.row == 0) {
        total_width += row.width;
    }
    assert_eq!(total_width, 1600, "首行余数列合计整幅宽");

    // JPEG 使用同一目标矩形与顺序、命名扩展名为 .jpg。
    let jpeg = service
        .layout_export_preflight(&asset_id, &out, 1600, "jpeg", "拼图", "slice")
        .unwrap();
    assert_eq!(jpeg.format, "jpeg");
    assert_eq!(jpeg.rows[0].file_name, "拼图_1.jpg");
    assert_eq!(jpeg.rows.len(), 9);
    assert_eq!(jpeg.rows[0].x, first.x, "格式不影响目标矩形");
    assert_ne!(jpeg.preflight_key, preflight.preflight_key);

    // 同名文件出现：再次预检建议新名并换凭证，原文件不动。
    fs::write(out.join("拼图_1.png"), b"keep-original").unwrap();
    let conflict = service
        .layout_export_preflight(&asset_id, &out, 1600, "png", "拼图", "slice")
        .unwrap();
    assert_eq!(conflict.rows[0].file_name, "拼图_1-1.png");
    assert_eq!(conflict.rows[1].file_name, "拼图_2.png");
    assert_ne!(conflict.preflight_key, preflight.preflight_key);
    assert_eq!(fs::read(out.join("拼图_1.png")).unwrap(), b"keep-original");

    // 改内容（调整切片顺序）：顺序、矩形与凭证随之变化。
    let new_order: Vec<u32> = (0..9).collect();
    service
        .layout_set_slice_order(&asset_id, revision, &new_order, "拼图作品")
        .unwrap();
    let changed = service
        .layout_export_preflight(&asset_id, &out, 1600, "png", "拼图", "slice")
        .unwrap();
    assert_ne!(changed.preflight_key, conflict.preflight_key);
    assert_eq!(changed.rows[0].index, 0);
    assert_eq!((changed.rows[0].x, changed.rows[0].y), (0, 0));
    assert_eq!(
        changed.rows[0].file_name, "拼图_1-1.png",
        "同名文件仍在时仍建议顺延名"
    );

    // 切片几何冲突：返回受影响切线位置与空计划，不阻断整幅预检。
    let tiny = service.layout_create_blank(2, 10, "空片作品").unwrap();
    service
        .layout_set_slice_settings(
            &tiny.asset_id,
            1,
            SliceSettings::grid(1, 3),
            false,
            "空片作品",
        )
        .unwrap();
    let conflict = service
        .layout_export_preflight(&tiny.asset_id, &out, 10, "png", "空片", "slice")
        .unwrap();
    let detail = conflict.conflict.expect("切片冲突位置");
    assert_eq!(detail.code, "layout_slice_plan.conflict.gutter");
    assert_eq!(detail.axis.as_deref(), Some("vertical"));
    assert_eq!(detail.line, Some(1));
    assert_eq!(
        conflict.rows,
        Vec::<lumicraft_service::ExportPreflightRow>::new()
    );
    let whole = service
        .layout_export_preflight(&tiny.asset_id, &out, 10, "png", "空片", "whole")
        .unwrap();
    assert!(whole.conflict.is_none());
    assert_eq!(whole.rows.len(), 1);
    drop(service);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn batch_preflight_keeps_numbering_gaps_and_blocked_rows_and_reconfirms() {
    let root = temp_dir("batch");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let service = attach(&root);
    let work1 = service.layout_create_blank(300, 200, "第一件").unwrap();
    let work2 = service.layout_create_blank(200, 300, "第二件").unwrap();
    let archive = service.archive().unwrap();
    let mut draft = LayoutBatchDraft::new(
        "lb-pf".to_string(),
        "tpl-1".to_string(),
        1,
        "curation".to_string(),
    );
    let row = |id: &str, work: &str| {
        let mut row = LayoutBatchRow::new(
            id.to_string(),
            format!("cid-{id}"),
            String::new(),
            0,
            format!("{id}.png"),
        );
        row.work_asset_id = work.to_string();
        row
    };
    draft.rows = vec![
        row("r1", &work1.asset_id),
        row("r2", ""),
        row("r3", &work2.asset_id),
        row("r4", ""),
        row("r5", "missing-work"),
    ];
    draft.excluded.push("r4".to_string());
    archive.create_layout_batch_draft(&mut draft).unwrap();

    let preflight = service
        .layout_batch_export_preflight("lb-pf", &out, 600, "png", "套版")
        .unwrap();
    assert_eq!(preflight.mode, "batch");
    assert_eq!(preflight.draft_id.as_deref(), Some("lb-pf"));
    assert_eq!(preflight.rows.len(), 5);
    // 行 1、3 就绪且保留编号空位（_1/_3）；行 2 未生成、行 4 已排除、行 5 作品缺失均受阻。
    let states: Vec<(&str, &str)> = preflight
        .rows
        .iter()
        .map(|r| (r.state.as_str(), r.reason.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        states,
        vec![
            ("ready", ""),
            ("blocked", "layout_batch.not_generated"),
            ("ready", ""),
            ("blocked", "layout_batch.excluded"),
            ("blocked", "layout_export.work_missing"),
        ]
    );
    assert_eq!(preflight.rows[0].ordinal, 1);
    assert_eq!(preflight.rows[0].file_name, "套版_1.png");
    assert_eq!(
        (preflight.rows[0].width, preflight.rows[0].height),
        (600, 400)
    );
    assert_eq!(
        preflight.rows[0].work_asset_id.as_deref(),
        Some(work1.asset_id.as_str())
    );
    assert_eq!(preflight.rows[0].work_revision, Some(1));
    assert_eq!(preflight.rows[1].ordinal, 2);
    assert_eq!(preflight.rows[1].file_name, "", "受阻行不占文件名");
    assert_eq!(preflight.rows[2].ordinal, 3);
    assert_eq!(preflight.rows[2].file_name, "套版_3.png", "编号空位保留");
    assert_eq!(
        (preflight.rows[2].width, preflight.rows[2].height),
        (400, 600)
    );
    assert_eq!(preflight.rows[3].file_name, "");
    assert_eq!(
        preflight.rows[4].reason.as_deref(),
        Some("layout_export.work_missing")
    );
    assert_ne!(preflight.preflight_key, "");

    // 同名文件出现：就绪行建议顺延名并换凭证；原文件保留。
    fs::write(out.join("套版_1.png"), b"prev-export").unwrap();
    let conflict = service
        .layout_batch_export_preflight("lb-pf", &out, 600, "png", "套版")
        .unwrap();
    assert_eq!(conflict.rows[0].file_name, "套版_1-1.png");
    assert_eq!(conflict.rows[2].file_name, "套版_3.png");
    assert_ne!(conflict.preflight_key, preflight.preflight_key);
    assert_eq!(fs::read(out.join("套版_1.png")).unwrap(), b"prev-export");

    // 修好失联作品后补位：行 2 用原编号 _2，不改动其他行编号。
    draft.rows[1].work_asset_id = work2.asset_id.clone();
    archive.save_layout_batch_draft(&mut draft, 1).unwrap();
    let fixed = service
        .layout_batch_export_preflight("lb-pf", &out, 600, "png", "套版")
        .unwrap();
    assert_eq!(fixed.rows[1].state, "ready");
    assert_eq!(fixed.rows[1].ordinal, 2);
    assert_eq!(fixed.rows[1].file_name, "套版_2.png");
    assert_eq!(fixed.rows[0].file_name, "套版_1-1.png", "其他行命名不漂移");
    assert_eq!(fixed.rows[2].file_name, "套版_3.png");
    assert_eq!(fixed.rows[3].file_name, "");
    assert_ne!(fixed.preflight_key, conflict.preflight_key);

    // 预检后改作品内容（修订推进）：凭证失效并带出新修订。
    service
        .layout_add_empty_frame(&work1.asset_id, 1, "第一件")
        .unwrap();
    let changed = service
        .layout_batch_export_preflight("lb-pf", &out, 600, "png", "套版")
        .unwrap();
    assert_eq!(changed.rows[0].work_revision, Some(2));
    assert_ne!(changed.preflight_key, fixed.preflight_key);

    // 换目录（不同规范路径）→ 目录身份与凭证变化。
    let other = root.join("other-out");
    fs::create_dir_all(&other).unwrap();
    let moved = service
        .layout_batch_export_preflight("lb-pf", &other, 600, "png", "套版")
        .unwrap();
    assert_ne!(moved.directory_key, changed.directory_key);
    assert_ne!(moved.preflight_key, changed.preflight_key);
    drop(archive);
    drop(service);
    let _ = fs::remove_dir_all(&root);
}
