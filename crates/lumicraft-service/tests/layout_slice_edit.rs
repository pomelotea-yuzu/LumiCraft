//! V4-20 任务10 定向验证：切片设置、切线/裁切/留隙、保序与改行列重新编号、
//! 结构化冲突位置与原始整幅预检可用。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use lumicraft_core::{SliceCrop, SliceSettings};
use lumicraft_service::{EditorService, LayoutNavigate};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-slice-{tag}-{nanos}-{}",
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

#[test]
fn slice_settings_preserve_order_renumber_confirm_and_report_conflict_locations() {
    let root = temp_dir("flow");
    let service = attach(&root);
    let created = service.layout_create_blank(4033, 3025, "切片作品").unwrap();
    let asset_id = created.asset_id.clone();

    // 新建切片：短边取整 1600×1200，3×3 等分 → 列宽 533/533/534（余数列在末列）。
    let rev2 = service
        .layout_set_slice_settings(&asset_id, 1, SliceSettings::grid(3, 3), false, "切片作品")
        .unwrap();
    assert_eq!(rev2, 2);
    let report = service
        .layout_slice_preflight(&asset_id, 1600, "拼图")
        .unwrap();
    assert!(report.conflict.is_none());
    let plan = report.plan.unwrap();
    assert_eq!((plan.target_width, plan.target_height), (1600, 1200));
    let widths: Vec<u32> = plan
        .lines
        .iter()
        .filter(|line| line.row == 0)
        .map(|line| line.width)
        .collect();
    assert_eq!(widths, vec![533, 533, 534]);
    let heights: Vec<u32> = plan
        .lines
        .iter()
        .filter(|line| line.column == 0)
        .map(|line| line.height)
        .collect();
    assert_eq!(heights.iter().sum::<u32>(), 1200);
    assert_eq!(
        plan.lines.iter().map(|l| l.ordinal).collect::<Vec<_>>(),
        (1..=9).collect::<Vec<_>>()
    );

    // 手动顺序：右下格排首位（反序 8..0）。
    let reverse: Vec<u32> = (0..9).rev().collect();
    let rev3 = service
        .layout_set_slice_order(&asset_id, rev2, &reverse, "切片作品")
        .unwrap();
    let plan = service.layout_slice_plan(&asset_id, 1600, "拼图").unwrap();
    assert_eq!(plan.lines[0].index, 8);
    assert_eq!(plan.lines[0].ordinal, 1);

    // 调整既有边界：裁切外沿、切线位置与逐线留隙；同行列保序（提交任意顺序被忽略/规范化）。
    let mut adjusted = SliceSettings::grid(3, 3);
    adjusted.crop = SliceCrop {
        left_permille: 100,
        top_permille: 0,
        right_permille: 900,
        bottom_permille: 1000,
    };
    adjusted.v_cuts_permille = vec![400, 700];
    adjusted.h_cuts_permille = vec![300, 600];
    adjusted.v_gutters = vec![10, 12];
    adjusted.h_gutters = vec![4, 6];
    adjusted.order = (0..9).collect();
    let rev4 = service
        .layout_set_slice_settings(&asset_id, rev3, adjusted, false, "切片作品")
        .unwrap();
    let opened = service.layout_open(&asset_id).unwrap();
    let saved = opened.document.slices.clone().unwrap();
    assert_eq!(saved.order, reverse, "同行列调整边界保留原手动出片顺序");
    assert_eq!(saved.v_cuts_permille, vec![400, 700]);
    assert_eq!(saved.h_gutters, vec![4, 6]);
    assert_eq!(saved.crop.left_permille, 100);
    let plan = service.layout_slice_plan(&asset_id, 1600, "拼图").unwrap();
    assert_eq!(plan.lines[0].index, 8, "保序后首片仍是右下格");
    // 裁切与留隙实际生效：第一片左界=160（100‰×1600），片宽按裁后宽度与留隙缩短。
    let first = plan.lines.iter().find(|line| line.index == 0).unwrap();
    assert!(first.x >= 160, "裁切左界生效: {first:?}");
    let middle = plan.lines.iter().find(|line| line.index == 1).unwrap();
    assert!(
        middle.x > first.x + first.width,
        "竖留隙留出间隔: {first:?} / {middle:?}"
    );

    // 改行列数未确认：拒绝且不改作品（保留 3×3 与手动顺序）。
    let mut reshaped = SliceSettings::grid(2, 2);
    reshaped.order = vec![0, 1, 2, 3];
    let error = service
        .layout_set_slice_settings(&asset_id, rev4, reshaped.clone(), false, "切片作品")
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("slice_renumber_required"),
        "{}",
        error.stable_code()
    );
    let unchanged = service.layout_open(&asset_id).unwrap();
    assert_eq!(unchanged.revision, rev4);
    assert_eq!(unchanged.document.slices.as_ref().unwrap().rows, 3);

    // 确认按行重新编号：2×2 共 4 片，顺序 0..3 行优先（提交的乱序或旧序都不保留）。
    reshaped.order = vec![3, 2, 1, 0];
    let rev5 = service
        .layout_set_slice_settings(&asset_id, rev4, reshaped, true, "切片作品")
        .unwrap();
    let renumbered = service.layout_open(&asset_id).unwrap();
    let slices = renumbered.document.slices.clone().unwrap();
    assert_eq!((slices.rows, slices.columns), (2, 2));
    assert_eq!(slices.order, vec![0, 1, 2, 3], "确认后按行重新编号");
    let plan = service.layout_slice_plan(&asset_id, 1600, "拼图").unwrap();
    assert_eq!(
        plan.lines
            .iter()
            .map(|line| (line.ordinal, line.index))
            .collect::<Vec<_>>(),
        vec![(1, 0), (2, 1), (3, 2), (4, 3)]
    );

    // 撤销回到调整后的 3×3 与手动顺序（切片设置走同一历史）。
    let undone = service
        .layout_navigate_history(&asset_id, rev5, LayoutNavigate::Undo)
        .unwrap()
        .unwrap();
    assert_eq!(undone.document.slices.as_ref().unwrap().rows, 3);
    assert_eq!(undone.document.slices.as_ref().unwrap().order, reverse);
    // 重开（新实例）沿用保存的切片几何与顺序。
    service.close_archive().unwrap();
    drop(service);
    let reopened = attach(&root);
    let open = reopened.layout_open(&asset_id).unwrap();
    let persisted = open.document.slices.clone().unwrap();
    assert_eq!(persisted.order, reverse);
    assert_eq!(persisted.v_cuts_permille, vec![400, 700]);
    let plan = reopened.layout_slice_plan(&asset_id, 1600, "拼图").unwrap();
    assert_eq!(plan.lines[0].index, 8);
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn slice_conflicts_point_to_affected_cell_or_line_and_whole_export_precheck_still_works() {
    let root = temp_dir("conflict");
    let out_dir = root.join("out");
    fs::create_dir_all(&out_dir).unwrap();
    let service = attach(&root);

    // 空片：2px 宽分 3 列，两条切线落在同一像素 → 空片指向受影响切线（第 2 条竖线）。
    let tiny = service.layout_create_blank(2, 10, "空片作品").unwrap();
    let tiny_id = tiny.asset_id.clone();
    service
        .layout_set_slice_settings(&tiny_id, 1, SliceSettings::grid(1, 3), false, "空片作品")
        .unwrap();
    let report = service
        .layout_slice_preflight(&tiny_id, 10, "空片")
        .unwrap();
    assert!(report.plan.is_none());
    let conflict = report.conflict.expect("空片冲突");
    assert_eq!(conflict.code, "layout_slice_plan.conflict.gutter");
    assert_eq!(conflict.axis.as_deref(), Some("vertical"));
    assert_eq!(conflict.line, Some(1));
    assert!(
        conflict.message.contains("竖向第 2 条切线"),
        "{}",
        conflict.message
    );
    // 原整幅预检仍可用（切片冲突不阻断整幅导出预检）。
    let whole = service
        .layout_export_plan(&tiny_id, &out_dir, 10, "png", "空片作品")
        .unwrap();
    assert_eq!((whole.width, whole.height), (2, 10));

    // 留隙挤空：指向竖切线 line=0。
    let wide = service.layout_create_blank(10, 10, "留隙作品").unwrap();
    let wide_id = wide.asset_id.clone();
    let mut settings = SliceSettings::grid(1, 2);
    settings.v_gutters = vec![20];
    service
        .layout_set_slice_settings(&wide_id, 1, settings, false, "留隙作品")
        .unwrap();
    let conflict = service
        .layout_slice_preflight(&wide_id, 10, "留隙")
        .unwrap()
        .conflict
        .expect("留隙冲突");
    assert_eq!(conflict.code, "layout_slice_plan.conflict.gutter");
    assert_eq!(conflict.axis.as_deref(), Some("vertical"));
    assert_eq!(conflict.line, Some(0));
    assert!(
        conflict.message.contains("竖向第 1 条切线"),
        "{}",
        conflict.message
    );
    // 整幅预检依然有实际计划。
    let whole = service
        .layout_export_plan(&wide_id, &out_dir, 10, "png", "留隙作品")
        .unwrap();
    assert_eq!((whole.width, whole.height), (10, 10));

    // 非法设置（切线与列数不符）被拒且不产生修订。
    let mut bad = SliceSettings::grid(1, 2);
    bad.v_cuts_permille = vec![100, 200];
    let before = service.layout_open(&wide_id).unwrap().revision;
    let error = service
        .layout_set_slice_settings(&wide_id, before, bad, false, "留隙作品")
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("slices_invalid"),
        "{}",
        error.stable_code()
    );
    assert_eq!(service.layout_open(&wide_id).unwrap().revision, before);
    drop(service);
    let _ = fs::remove_dir_all(&root);
}
