//! V4-19 任务4 定向验证：来源解析按稳定身份持久定位，重开与来源工作区关闭后
//! 单放与网格仍使用带入时的对应修法；两处同字节文件、原片基线、非当前版与
//! 来源改版各自核对。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::{PendingPhoto, PhotoBinding};
use lumicraft_service::{EditorService, OpenSource, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v419-source-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([
            seed.wrapping_mul(u8::try_from(x).unwrap_or(u8::MAX)),
            seed.wrapping_mul(u8::try_from(y).unwrap_or(u8::MAX)),
            seed,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn workspace_dir(root: &Path) -> PathBuf {
    let dir = root.join("data").join("workspace");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_service(root: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&workspace_dir(root)).unwrap();
    service
}

/// 打开一张照片并按给定曝光确认，返回冻结绑定（含内容身份、方案与确切修订）。
fn seed_photo(service: &EditorService, path: &Path, ev: f32) -> PhotoBinding {
    let paths = [path.to_path_buf()];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    if ev != 0.0 {
        service
            .set_param("exposure.ev", lumicraft_core::ParamValue::F32(ev))
            .unwrap();
        service.commit().unwrap();
    }
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(saved, SaveState::Saved { .. }),
        "保存未落定: {saved:?}"
    );
    // 首存由后台线程生成方案 ID：先按存档回填会话身份，再冻结当前修法。
    let _ = service.variant_info();
    service.layout_freeze_current_source().unwrap()
}

fn pending_from_binding(binding: &PhotoBinding, name: &str) -> PendingPhoto {
    PendingPhoto {
        content_id: binding.content_id.clone(),
        variant_id: binding.variant_id.clone(),
        revision: binding.revision,
        display_name: name.to_string(),
        item_id: format!("test:{}:{}", binding.content_id, binding.revision),
        source_photo_id: String::new(),
        source_revision: binding.revision,
        verified: true,
        unavailable_reason: String::new(),
    }
}

/// 同字节文件的两份拷贝：各自打开、不同修法，带入待放后逐条放入画框。
#[test]
fn same_bytes_in_two_dirs_resolve_by_variant() {
    let root = temp_dir("twin");
    let dir1 = root.join("src1");
    let dir2 = root.join("src2");
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::create_dir_all(&dir2).unwrap();
    let bytes = png(7);
    let a = dir1.join("a.png");
    let b = dir2.join("b.png");
    std::fs::write(&a, &bytes).unwrap();
    std::fs::write(&b, &bytes).unwrap();

    let service = new_service(&root);
    let binding_a = seed_photo(&service, &a, 0.4);
    let binding_b = seed_photo(&service, &b, -0.3);
    assert_eq!(binding_a.content_id, binding_b.content_id, "同字节同摘要");
    assert_ne!(
        binding_a.variant_id, binding_b.variant_id,
        "两处各持方案身份"
    );

    let created = service.layout_create_blank(320, 240, "同字节").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "同字节")
        .unwrap();
    let (rev3, frame2) = service
        .layout_add_empty_frame(&created.asset_id, rev2, "同字节")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev3,
            &[
                pending_from_binding(&binding_a, "甲"),
                pending_from_binding(&binding_b, "乙"),
            ],
            "同字节",
        )
        .unwrap();
    let pending_revision = rev3 + 1;
    let revision = service
        .layout_place_pending_by_content(&created.asset_id, pending_revision, 0, frame1, "同字节")
        .unwrap();
    service
        .layout_place_pending_by_content(&created.asset_id, revision, 0, frame2, "同字节")
        .unwrap();
    let document = service.layout_open(&created.asset_id).unwrap().document;
    let bindings: Vec<&PhotoBinding> = document
        .root
        .children
        .iter()
        .filter_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(bindings.len(), 2);
    assert_eq!(
        bindings[0].variant_id, binding_a.variant_id,
        "第一处按自身方案定位"
    );
    assert_eq!(
        bindings[1].variant_id, binding_b.variant_id,
        "第二处按自身方案定位"
    );
}

/// 退出并关闭原工作区（全新服务实例只接档库）后重开：单放与网格仍按带入时的
/// 对应修法落位；网格按确认顺序填格、超量照片留在待放栏。
#[test]
fn reopen_without_workspace_places_frozen_revisions() {
    let root = temp_dir("reopen");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png(11)).unwrap();
    std::fs::write(&b, png(12)).unwrap();

    let service_a = new_service(&root);
    let binding_a = seed_photo(&service_a, &a, 0.5);
    let binding_b = seed_photo(&service_a, &b, 0.0);
    let created = service_a.layout_create_blank(320, 240, "重开作品").unwrap();
    let (rev2, frame1) = service_a
        .layout_add_empty_frame(&created.asset_id, created.revision, "重开作品")
        .unwrap();
    service_a
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[
                pending_from_binding(&binding_a, "甲"),
                pending_from_binding(&binding_b, "乙"),
            ],
            "重开作品",
        )
        .unwrap();
    let frozen_revision_a = binding_a.revision;
    let frozen_revision_b = binding_b.revision;
    drop(service_a);

    // 全新服务实例：无活动工作区，只接同一档库。
    let service_b = new_service(&root);
    let opened = service_b.layout_open(&created.asset_id).unwrap();
    assert_eq!(opened.document.pending.len(), 2, "重开保留待放项");
    // 单放：仍使用带入时的对应修法。
    let revision = service_b
        .layout_place_pending_by_content(&created.asset_id, opened.revision, 0, frame1, "重开作品")
        .unwrap();
    let after_single = service_b.layout_open(&created.asset_id).unwrap();
    let binding = after_single
        .document
        .root
        .children
        .iter()
        .find_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        binding.revision, frozen_revision_a,
        "单放用带入时的确切修订"
    );
    // 网格：按确认顺序分格；乙按带入修法入格。
    let report = service_b
        .layout_build_grid_from_source(
            &created.asset_id,
            revision,
            &lumicraft_core::GridSpec {
                rows: 2,
                columns: 2,
                margin: 8,
                gutter: 4,
            },
            "重开作品",
        )
        .unwrap();
    assert_eq!(report.empty_slots.len(), 3, "余 1 张填 4 格，3 格留空");
    let document = service_b.layout_open(&created.asset_id).unwrap().document;
    let grid_bindings: Vec<&PhotoBinding> = document
        .root
        .children
        .iter()
        .filter_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(grid_bindings.len(), 2, "此前单放的甲 + 网格带入的乙");
    assert_eq!(
        grid_bindings[0].revision, frozen_revision_a,
        "单放的甲沿用带入修法"
    );
    assert_eq!(
        grid_bindings[1].revision, frozen_revision_b,
        "网格的乙沿用带入修法"
    );
}

/// 非当前版：带入后来源继续改版，放入仍按带入时的修订求值。
#[test]
fn source_moved_forward_places_imported_revision() {
    let root = temp_dir("advance");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    std::fs::write(&a, png(21)).unwrap();

    let service = new_service(&root);
    let binding = seed_photo(&service, &a, 0.3);
    let imported_revision = binding.revision;
    let imported_deps = binding.imaging_deps.clone();

    // 来源继续改版：再进一步并保存。
    let paths = [a.clone()];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.9))
        .unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }));
    let advanced = service.layout_freeze_current_source().unwrap();
    assert!(advanced.revision > imported_revision, "来源已有新修订");

    let created = service.layout_create_blank(320, 240, "改版作品").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "改版作品")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[pending_from_binding(&binding, "甲")],
            "改版作品",
        )
        .unwrap();
    service
        .layout_place_pending_by_content(&created.asset_id, rev2 + 1, 0, frame1, "改版作品")
        .unwrap();
    let document = service.layout_open(&created.asset_id).unwrap().document;
    let placed = document
        .root
        .children
        .iter()
        .find_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b),
            _ => None,
        })
        .unwrap();
    assert_eq!(placed.revision, imported_revision, "放入沿用带入时的修订");
    assert_eq!(
        placed.imaging_deps, imported_deps,
        "成像依赖对应带入时的修法"
    );
}

/// 原片基线：原片最初没有编辑档，按确认的原片解释放入。
#[test]
fn unedited_original_places_with_baseline_interpretation() {
    let root = temp_dir("baseline");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    std::fs::write(&a, png(31)).unwrap();

    let service = new_service(&root);
    // 打开但不做任何编辑：冻结得到修订 0 的原片绑定（确认文档已随冻结保存）。
    let binding = seed_photo(&service, &a, 0.0);
    let created = service.layout_create_blank(320, 240, "原片作品").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "原片作品")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[lumicraft_core::PendingPhoto {
                content_id: binding.content_id.clone(),
                variant_id: String::new(),
                revision: 0,
                display_name: "原片".to_string(),
                item_id: "test:original".to_string(),
                source_photo_id: String::new(),
                source_revision: 0,
                verified: true,
                unavailable_reason: String::new(),
            }],
            "原片作品",
        )
        .unwrap();
    let revision = service
        .layout_place_pending_by_content(&created.asset_id, rev2 + 1, 0, frame1, "原片作品")
        .unwrap();
    assert_eq!(revision, rev2 + 2, "放入产生一步修订");
    let document = service.layout_open(&created.asset_id).unwrap().document;
    let placed = document
        .root
        .children
        .iter()
        .find_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b),
            _ => None,
        })
        .unwrap();
    assert!(placed.variant_id.is_empty(), "原片无方案身份");
    assert!(
        placed.input_interpretation.starts_with("64:48"),
        "按原片实际解释冻结"
    );
}

/// 失联与同名错件：逐项给出稳定原因，不影响其他条目。
#[test]
fn missing_and_replaced_sources_fail_with_stable_reasons() {
    let root = temp_dir("broken");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png(41)).unwrap();
    std::fs::write(&b, png(42)).unwrap();

    let service = new_service(&root);
    let binding_a = seed_photo(&service, &a, 0.2);
    let binding_b = seed_photo(&service, &b, 0.2);
    let created = service.layout_create_blank(320, 240, "失联作品").unwrap();
    let (rev2, _frame) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "失联作品")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[
                pending_from_binding(&binding_a, "甲"),
                pending_from_binding(&binding_b, "乙"),
            ],
            "失联作品",
        )
        .unwrap();

    // 甲失联；乙被同名错件替换。
    std::fs::remove_file(&a).unwrap();
    std::fs::write(&b, png(99)).unwrap();

    let resolution = service
        .layout_pending_resolution(&created.asset_id)
        .unwrap();
    assert_eq!(resolution.len(), 2);
    assert_eq!(resolution[0]["resolvable"], false);
    assert_eq!(
        resolution[0]["reason"], "service.fault.layout.source_missing",
        "甲失联给稳定原因"
    );
    assert_eq!(resolution[1]["resolvable"], false);
    assert_eq!(
        resolution[1]["reason"], "service.fault.layout.source_replaced",
        "乙错件给稳定原因"
    );

    let report = service
        .layout_build_grid_from_source(
            &created.asset_id,
            rev2 + 1,
            &lumicraft_core::GridSpec {
                rows: 2,
                columns: 2,
                margin: 8,
                gutter: 4,
            },
            "失联作品",
        )
        .unwrap();
    assert_eq!(report.empty_slots.len(), 4, "两条都未能解析，四格留空");
}

/// 核验重连：来源移位后按候选路径重连，位置与修法保持；错件拒绝。
#[test]
fn relink_moves_source_to_candidate_with_same_content() {
    let root = temp_dir("relink");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    std::fs::write(&a, png(51)).unwrap();

    let service = new_service(&root);
    let binding = seed_photo(&service, &a, 0.6);
    let created = service.layout_create_blank(320, 240, "重连作品").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "重连作品")
        .unwrap();
    let (rev3, _) = service
        .layout_add_empty_frame(&created.asset_id, rev2, "重连作品")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev3,
            &[pending_from_binding(&binding, "甲")],
            "重连作品",
        )
        .unwrap();

    // 来源移位：旧文件删除，同一份字节出现在新目录（含改名）。
    let moved_dir = root.join("moved");
    std::fs::create_dir_all(&moved_dir).unwrap();
    let moved = moved_dir.join("renamed.png");
    std::fs::rename(&a, &moved).unwrap();

    // 待放条目重连到新路径：解析恢复、修法不变。
    let resolution_before = service
        .layout_pending_resolution(&created.asset_id)
        .unwrap();
    assert_eq!(resolution_before[0]["resolvable"], false, "移位后待放失联");
    let revision = service
        .layout_relink_source(&created.asset_id, Some(0), None, &moved)
        .unwrap();
    assert_eq!(revision, rev3 + 1, "重连不产生额外修订（文档无变化）");
    let resolution_after = service
        .layout_pending_resolution(&created.asset_id)
        .unwrap();
    assert_eq!(resolution_after[0]["resolvable"], true, "重连后可解析");
    let placed_revision = service
        .layout_place_pending_by_content(&created.asset_id, revision, 0, frame1, "重连作品")
        .unwrap();
    assert_eq!(placed_revision, revision + 1);
    let document = service.layout_open(&created.asset_id).unwrap().document;
    let placed = document
        .root
        .children
        .iter()
        .find_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(placed.revision, binding.revision, "重连不改变修法");
    assert_eq!(placed.imaging_deps, binding.imaging_deps);

    // 错件拒绝：候选与内容身份不符。
    let wrong = dir.join("wrong.png");
    std::fs::write(&wrong, png(52)).unwrap();
    let error = service
        .layout_relink_source(&created.asset_id, None, Some(frame1), &wrong)
        .unwrap_err();
    assert!(
        format!("{error}").contains("relink_mismatch"),
        "错件拒绝重连: {error}"
    );
}

/// 显式换片：待放条目改绑另一张已确认照片；其余条目不变。
#[test]
fn replace_pending_rebinds_explicitly() {
    let root = temp_dir("replace");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png(61)).unwrap();
    std::fs::write(&b, png(62)).unwrap();

    let service = new_service(&root);
    let binding_a = seed_photo(&service, &a, 0.2);
    let binding_b = seed_photo(&service, &b, 0.7);
    let created = service.layout_create_blank(320, 240, "换片作品").unwrap();
    let (rev2, _) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "换片作品")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[pending_from_binding(&binding_a, "甲")],
            "换片作品",
        )
        .unwrap();
    // 显式换片：条目改绑乙（只有该动作能另绑内容）。
    let revision = service
        .layout_replace_pending(&created.asset_id, rev2 + 1, 0, &binding_b, "换片作品")
        .unwrap();
    let opened = service.layout_open(&created.asset_id).unwrap();
    let photo = &opened.document.pending[0];
    assert_eq!(photo.content_id, binding_b.content_id, "条目内容改为乙");
    assert_eq!(photo.variant_id, binding_b.variant_id);
    assert_eq!(photo.revision, binding_b.revision);
    assert!(photo.verified, "换片后保持已验");
    // 放入即用乙的修法。
    let (rev_after_frame, frame) = service
        .layout_add_empty_frame(&created.asset_id, revision, "换片作品")
        .unwrap();
    service
        .layout_place_pending_by_content(&created.asset_id, rev_after_frame, 0, frame, "换片作品")
        .unwrap();
    let document = service.layout_open(&created.asset_id).unwrap().document;
    let placed = document
        .root
        .children
        .iter()
        .find_map(|n| match &n.kind {
            lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => Some(b.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(placed.content_id, binding_b.content_id);
    assert_ne!(placed.content_id, binding_a.content_id, "显式换片生效");
}

/// 自动落位：优先空框 → 第一个空框 → 无空框错开新建框；重开后仍可放入。
#[test]
fn place_auto_prefers_empty_then_staggers_new_frame() {
    let root = temp_dir("auto");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    std::fs::write(&a, png(71)).unwrap();
    let service = new_service(&root);
    let binding = seed_photo(&service, &a, 0.1);
    let created = service.layout_create_blank(1200, 900, "自动落位").unwrap();
    // 两个空框：不指定 → 填第一个。
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "自动落位")
        .unwrap();
    let (rev3, frame2) = service
        .layout_add_empty_frame(&created.asset_id, rev2, "自动落位")
        .unwrap();
    let pending_batch = [
        pending_from_binding(&binding, "甲"),
        pending_from_binding(&binding, "乙"),
        pending_from_binding(&binding, "丙"),
        pending_from_binding(&binding, "丁"),
    ];
    service
        .layout_add_pending_batch(&created.asset_id, rev3, &pending_batch, "自动落位")
        .unwrap();
    // 不指定 → 填第一个空框。
    let report = service
        .layout_place_auto(&created.asset_id, rev3 + 1, Some(0), None, "自动落位")
        .unwrap();
    assert_eq!(report.frame_id, frame1, "未指定时填第一个空框");
    assert!(!report.created_frame);
    // 指定空框 → 填指定框（待放项移除后索引仍取 0）。
    let report = service
        .layout_place_auto(
            &created.asset_id,
            report_frame_revision(&service, &created.asset_id),
            Some(0),
            Some(frame2),
            "自动落位",
        )
        .unwrap();
    assert_eq!(report.frame_id, frame2);
    // 无空框 → 错开新建框。
    let report = service
        .layout_place_auto(
            &created.asset_id,
            report_frame_revision(&service, &created.asset_id),
            Some(0),
            None,
            "自动落位",
        )
        .unwrap();
    assert!(report.created_frame, "无空框时错开新建");
    assert!(report.frame_id > frame2);
    // 指定已占框 → 返回 frame_occupied（界面走预览换片）。
    let error = service
        .layout_place_auto(
            &created.asset_id,
            report_frame_revision(&service, &created.asset_id),
            Some(0),
            Some(frame1),
            "自动落位",
        )
        .unwrap_err();
    assert!(
        format!("{error}").contains("frame_occupied"),
        "已占框返回占用诊断: {error}"
    );
    // 第 4 条仍可放入（错开新建第二处）。
    let report = service
        .layout_place_auto(
            &created.asset_id,
            report_frame_revision(&service, &created.asset_id),
            Some(0),
            None,
            "自动落位",
        )
        .unwrap();
    assert!(report.created_frame);
    // 待放项已耗尽：无可解析项。
    let error = service
        .layout_place_auto(
            &created.asset_id,
            report_frame_revision(&service, &created.asset_id),
            None,
            None,
            "自动落位",
        )
        .unwrap_err();
    assert!(format!("{error}").contains("pending_unresolvable"));
}

fn report_frame_revision(service: &EditorService, asset_id: &str) -> u64 {
    service.layout_open(asset_id).unwrap().revision
}

/// 指定已占框的预览换片：保留外框变换与样式，待放项消费。
#[test]
fn replace_from_pending_keeps_frame_transform() {
    let root = temp_dir("replace2");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png(81)).unwrap();
    std::fs::write(&b, png(82)).unwrap();
    let service = new_service(&root);
    let binding_a = seed_photo(&service, &a, 0.0);
    let binding_b = seed_photo(&service, &b, 0.0);
    let created = service.layout_create_blank(320, 240, "预览换片").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "预览换片")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[pending_from_binding(&binding_a, "甲")],
            "预览换片",
        )
        .unwrap();
    // 甲入框后给框设置外框变换（模拟用户摆位）。
    service
        .layout_edit_frame(
            &created.asset_id,
            rev2 + 1,
            frame1,
            &lumicraft_core::FrameEdit {
                transform: Some(lumicraft_core::FrameTransformEdit {
                    x: Some(30),
                    y: Some(20),
                    width: Some(260),
                    height: Some(180),
                    ..Default::default()
                }),
                framing: None,
                border: None,
                locked: None,
                visible: None,
            },
            "预览换片",
        )
        .unwrap();
    // 乙带入待放，指定已占框预览换片。
    service
        .layout_add_pending_batch(
            &created.asset_id,
            service.layout_open(&created.asset_id).unwrap().revision,
            &[pending_from_binding(&binding_b, "乙")],
            "预览换片",
        )
        .unwrap();
    let current = service.layout_open(&created.asset_id).unwrap();
    assert_eq!(current.document.pending.len(), 2, "甲与乙都在待放栏");
    // 指定已占框换片：替换第 2 条（乙），第 1 条（甲）保留待放。
    let revision = service
        .layout_replace_frame_from_pending(
            &created.asset_id,
            current.revision,
            1,
            frame1,
            "预览换片",
        )
        .unwrap();
    assert_eq!(revision, current.revision + 1);
    let document = service.layout_open(&created.asset_id).unwrap().document;
    let frame = document
        .root
        .children
        .iter()
        .find(|n| n.node_id == frame1)
        .unwrap();
    assert_eq!(frame.transform.x, 30, "外框位置保留");
    assert_eq!(frame.transform.width, 260, "外框尺寸保留");
    let placed = match &frame.kind {
        lumicraft_core::LayoutNodeKind::Frame {
            binding: Some(b), ..
        } => b.clone(),
        _ => panic!("应已绑定"),
    };
    assert_eq!(placed.content_id, binding_b.content_id, "内容换为乙");
    assert_eq!(document.pending.len(), 1, "换片只消费被替换的乙");
    assert_eq!(
        document.pending[0].content_id, binding_a.content_id,
        "甲仍在待放栏"
    );
}

/// V4-19 任务8 · 动作结算：等值提交无修订、无历史；单击不移动不写历史；
/// 修订过期保留原画面（迟到回执被拒）。
#[test]
fn settlement_equal_value_commit_adds_no_history() {
    let root = temp_dir("settle");
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.png");
    std::fs::write(&a, png(91)).unwrap();
    let service = new_service(&root);
    let binding = seed_photo(&service, &a, 0.0);
    let created = service.layout_create_blank(320, 240, "结算作品").unwrap();
    let (rev2, frame1) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "结算作品")
        .unwrap();
    service
        .layout_add_pending_batch(
            &created.asset_id,
            rev2,
            &[pending_from_binding(&binding, "甲")],
            "结算作品",
        )
        .unwrap();
    let rev3 = service
        .layout_place_pending_by_content(&created.asset_id, rev2 + 1, 0, frame1, "结算作品")
        .unwrap();
    let document = service.layout_open(&created.asset_id).unwrap().document;

    // 等值提交（同一份文档）：修订不推进、历史不增加。
    let same = service
        .layout_commit_step(&created.asset_id, rev3, "结算作品", &document, "")
        .unwrap();
    assert_eq!(same, rev3, "等值提交返回当前修订");
    let after = service.layout_open(&created.asset_id).unwrap();
    assert_eq!(after.revision, rev3, "等值提交不推进修订");
    // 修订过期：拒绝写入（迟到回执 fail closed）。
    let stale = service.layout_commit_step(&created.asset_id, rev3 - 1, "结算作品", &document, "");
    assert!(stale.is_err(), "过期修订整笔退回");
    // 真实变更仍推进一步并可撤销。
    let mut changed = document.clone();
    if let Some(node) = changed.root.children.first_mut() {
        node.transform.x += 10;
    }
    let rev4 = service
        .layout_commit_step(&created.asset_id, rev3, "结算作品", &changed, "")
        .unwrap();
    assert_eq!(rev4, rev3 + 1);
    let undone = service
        .layout_navigate_history(
            &created.asset_id,
            rev4,
            lumicraft_service::LayoutNavigate::Undo,
        )
        .unwrap();
    assert!(undone.is_some(), "撤销一步");
    let after_undo = service.layout_open(&created.asset_id).unwrap();
    assert_eq!(after_undo.revision, rev3);
    assert_eq!(after_undo.document, document, "撤销回到等值前的确认文档");
}
