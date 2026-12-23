//! V3-17/4.1 · 真实素材的正常入口走查（服务层数据路径）。
//!
//! 依赖本机授权样本，按仓库惯例标 `#[ignore]`：门禁不跑，本机用
//! `LUMICRAFT_V317_JPG=<照片> LUMICRAFT_V317_PERSON=<人像> LUMICRAFT_V317_RAW=<RAW>
//! cargo test --test v317_real_walkthrough -- --ignored` 取证。
//! GUI 点击走查另见 artifacts 目录；这里锁定液化/选人/冻结恢复/改构图续修/重开/出片的功能链路。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::field_reassign_with_default,
    clippy::default_trait_access,
    clippy::cast_possible_truncation
)]

use std::fs;
use std::path::PathBuf;

use lumicraft_core::{BrushFootprint, LiquifyKind, Point, RefineSegment};
use lumicraft_service::EditorService;

fn jpg() -> PathBuf {
    PathBuf::from(std::env::var("LUMICRAFT_V317_JPG").expect("set LUMICRAFT_V317_JPG"))
}
fn person() -> PathBuf {
    PathBuf::from(std::env::var("LUMICRAFT_V317_PERSON").expect("set LUMICRAFT_V317_PERSON"))
}
fn raw() -> PathBuf {
    PathBuf::from(std::env::var("LUMICRAFT_V317_RAW").expect("set LUMICRAFT_V317_RAW"))
}
fn dir(tag: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("lumicraft-v317-real-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn stroke(id: &str, delta: f64) -> lumicraft_core::RefineStroke {
    let brush = BrushFootprint {
        center: Point::new(40.0, 40.0),
        axis_u: [12.0, 0.0],
        axis_v: [0.0, 12.0],
    };
    lumicraft_core::RefineStroke {
        id: id.to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(36.0, 40.0), Point::new(44.0, 40.0)],
        deltas: vec![[delta, 0.0]],
        brushes: vec![brush.clone(), brush],
        softness: 0.5,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    }
}

#[test]
#[ignore = "requires LUMICRAFT_V317_JPG / PERSON / RAW local samples"]
fn walkthrough_liquify_freeze_restore_and_reopen() {
    let root = dir("jpg");
    let source = jpg().canonicalize().unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();

    // 液化两笔 + 冻结区 + 恢复笔，一次整段提交。
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(stroke("s1", 1.0));
    seg.liquify.strokes.push(stroke("s2", 1.0));
    seg.liquify.freeze.push(lumicraft_core::FreezeStroke {
        id: "f1".to_string(),
        points: vec![Point::new(30.0, 20.0), Point::new(30.0, 60.0)],
        radius: 8.0,
        strength: 1.0,
    });
    seg.liquify.freeze_version = 1;
    seg.liquify.restores.push(lumicraft_core::LiquifyRestore {
        id: "r1".to_string(),
        targets: vec!["s1".to_string()],
        brush: BrushFootprint {
            center: Point::new(38.0, 40.0),
            axis_u: [10.0, 0.0],
            axis_v: [0.0, 10.0],
        },
        weights: vec![0.6],
        disabled: false,
    });
    service.apply_refine_segment(Some(seg)).unwrap();

    // 改构图后续修：refine 段随文档保留，projection 仍可用。
    let revision = service.revision().unwrap();
    let activation = service.activation_id();
    let projected = service
        .project_refine_points(
            activation,
            revision,
            lumicraft_service::refine::RefineProjectDirection::ToSource,
            &[(38.0, 40.0)],
        )
        .unwrap();
    assert_eq!(projected.len(), 1);

    // 重开：稳定笔迹 ID 与冻结引用保留。
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(std::slice::from_ref(&source)).unwrap();
    let kept = reopened.document().unwrap().refine.clone().unwrap();
    assert_eq!(kept.liquify.strokes.len(), 2);
    assert_eq!(kept.liquify.strokes[0].id, "s1");
    assert_eq!(kept.liquify.freeze_version, 1);
    assert_eq!(kept.liquify.restores[0].targets, vec!["s1"]);
}

#[test]
#[ignore = "requires LUMICRAFT_V317_PERSON and local Vision"]
fn walkthrough_select_person_and_shape_candidates() {
    let root = dir("person");
    let source = person().canonicalize().unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();

    // 从候选选人建条目（稳定 entry_id + 本人范围对象），再派生部位候选。
    let mut seg = RefineSegment::default();
    seg.shaping.entries.push(lumicraft_core::ShapingEntry {
        entry_id: "e-real".to_string(),
        person_object_id: "person-real".to_string(),
        enabled: true,
        parts: Vec::new(),
    });
    service.apply_refine_segment(Some(seg)).unwrap();
    let wire = service.suggest_shaping_candidates("e-real").unwrap();
    assert_eq!(wire.entry_id, "e-real");
    assert!(
        wire.candidates
            .iter()
            .any(|c| c.label == "jaw" && c.reliability > 0.0),
        "真人像应派生可信下颌候选: {:?}",
        wire.candidates
    );
    // 迟到响应（错误条目）不采用。
    assert!(service.suggest_shaping_candidates("missing").is_err());
}

#[test]
#[ignore = "requires LUMICRAFT_V317_RAW local sample"]
fn walkthrough_raw_with_refine_keeps_develop_key() {
    let root = dir("raw");
    let source = raw().canonicalize().unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let before = service.document().unwrap().clone();
    let snap_before = lumicraft_io::snapshot_with_document(
        &lumicraft_service::placeholder_export_source(),
        &before,
        1,
    );
    let key = snap_before.develop_key();
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(stroke("raw-s1", 0.8));
    service.apply_refine_segment(Some(seg)).unwrap();
    let after = service.document().unwrap().clone();
    let snap_after = lumicraft_io::snapshot_with_document(
        &lumicraft_service::placeholder_export_source(),
        &after,
        1,
    );
    assert_eq!(snap_after.develop_key(), key, "RAW 上加形变不改显影键");
}
