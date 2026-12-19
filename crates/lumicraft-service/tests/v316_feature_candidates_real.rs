//! V3-16/1.2、1.3 · 本机五官/妆容候选派生真机探针。
//!
//! 依赖本机授权单人像片（Vision 语义地标），按仓库惯例标 `#[ignore]`：
//! 门禁不跑，本机用 `LUMICRAFT_PERSON_SAMPLE=<单人照> cargo test --test
//! v316_feature_candidates_real -- --ignored` 取证。牙齿按设计以手绘为交付路径，不出候选。
#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::PathBuf;

use lumicraft_core::{PortraitEntry, PortraitSegment};
use lumicraft_service::EditorService;

fn sample() -> PathBuf {
    PathBuf::from(
        std::env::var("LUMICRAFT_PERSON_SAMPLE")
            .expect("set LUMICRAFT_PERSON_SAMPLE to a local single-person photo"),
    )
}

fn dir() -> PathBuf {
    let path = std::env::temp_dir().join(format!("lumicraft-v316-cand-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
#[ignore = "requires LUMICRAFT_PERSON_SAMPLE and local Vision"]
fn derives_eye_brow_lip_candidates_from_real_face() {
    let source = sample();
    let root = dir();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();

    let entry = PortraitEntry::new("e-real".to_string(), "p-real".to_string());
    service
        .apply_portrait(Some(PortraitSegment {
            version: 1,
            entries: vec![entry],
        }))
        .unwrap();

    let wire = service.suggest_feature_candidates("e-real").unwrap();
    assert_eq!(wire.entry_id, "e-real");
    let labels: Vec<&str> = wire.candidates.iter().map(|c| c.label.as_str()).collect();
    assert!(labels.contains(&"left_eye"), "应派生左眼候选: {labels:?}");
    assert!(labels.contains(&"right_eye"), "应派生右眼候选: {labels:?}");
    assert!(labels.contains(&"lips"), "应派生唇候选: {labels:?}");
    assert!(labels.contains(&"hair"), "应派生头发候选: {labels:?}");
    assert!(!labels.contains(&"teeth"), "牙齿以手绘交付，不出候选");
    let reliable = wire
        .candidates
        .iter()
        .filter(|c| c.reliability >= 0.6 && c.reason.is_empty() && c.x1 > c.x0)
        .count();
    assert!(reliable >= 3, "正面人像应至少 3 处可靠候选: {wire:?}");
}
