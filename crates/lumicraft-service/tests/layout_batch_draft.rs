//! V4-20 任务5 定向验证：从选片范围与命名组图范围建立持久套版草稿。
//!
//! 覆盖：单框模板校验（多框/含照片引用/修订过期拒绝）、按确认文件与修法解析稳定行
//! （同一文件两个修法、同名不同文件、未验与失联行保留原因）、草稿持久重开、改模板后
//! 重开仍用原确认输入、按期望修订保存与删除。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::PendingPhoto;
use lumicraft_service::{EditorService, OpenSource, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-batch-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(48, 64, |x, y| {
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

fn new_service(root: &Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

fn seed_photo(service: &EditorService, path: &Path, ev: f32) -> lumicraft_core::PhotoBinding {
    let paths = [path.to_path_buf()];
    service
        .open_group_with_source(&paths, OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(ev))
        .unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }), "{saved:?}");
    let _ = service.variant_info();
    service.layout_freeze_current_source().unwrap()
}

fn pending(binding: &lumicraft_core::PhotoBinding, item_id: &str, name: &str) -> PendingPhoto {
    PendingPhoto {
        content_id: binding.content_id.clone(),
        variant_id: binding.variant_id.clone(),
        revision: binding.revision,
        display_name: name.to_string(),
        item_id: item_id.to_string(),
        source_photo_id: format!("photo-{item_id}"),
        source_revision: binding.revision,
        verified: true,
        unavailable_reason: String::new(),
    }
}

fn single_frame_template(service: &EditorService, name: &str) -> (String, u64) {
    let work = service.layout_create_blank(320, 240, name).unwrap();
    let (rev2, _) = service
        .layout_add_empty_frame(&work.asset_id, work.revision, name)
        .unwrap();
    let (tpl_id, _) = service
        .layout_save_as_template(
            &work.asset_id,
            rev2,
            "",
            0,
            name,
            &lumicraft_core::TemplateSaveOptions::default(),
        )
        .unwrap();
    (tpl_id, 1)
}

#[test]
fn batch_draft_resolves_rows_persists_and_keeps_confirmed_input() {
    let root = temp_dir("draft");
    let dir1 = root.join("dir1");
    let dir2 = root.join("dir2");
    let dir3 = root.join("dir3");
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::create_dir_all(&dir2).unwrap();
    std::fs::create_dir_all(&dir3).unwrap();
    // 同名不同文件：不同目录同名 "同名.png"，内容不同。
    let file_a = dir1.join("同名.png");
    let file_b = dir2.join("同名.png");
    std::fs::write(&file_a, png(1)).unwrap();
    std::fs::write(&file_b, png(2)).unwrap();
    // 同一文件的两个修法：同字节拷到另一目录，各自确认不同修法（内容身份相同、版本不同）。
    let file_a2 = dir3.join("copy.png");
    std::fs::write(&file_a2, png(1)).unwrap();

    let service = new_service(&root);
    let binding_a1 = seed_photo(&service, &file_a, 0.4);
    let binding_a2 = seed_photo(&service, &file_a2, -0.3);
    let binding_b = seed_photo(&service, &file_b, 0.1);
    assert_eq!(binding_a1.content_id, binding_a2.content_id);
    assert_ne!(binding_a1.variant_id, binding_a2.variant_id);
    assert_ne!(binding_a1.content_id, binding_b.content_id);
    // 同名不同文件各自带确切来源路径。
    assert_eq!(file_a.file_name(), file_b.file_name());

    let (tpl_id, tpl_rev) = single_frame_template(&service, "摄影边框模板");
    let tpl_doc = service.layout_open(&tpl_id).unwrap().document;

    let mut lost = PendingPhoto {
        content_id: "lost-content".to_string(),
        variant_id: String::new(),
        revision: 0,
        display_name: "失联.png".to_string(),
        item_id: "item-lost".to_string(),
        source_photo_id: "photo-lost".to_string(),
        source_revision: 0,
        verified: false,
        unavailable_reason: "source.missing".to_string(),
    };
    lost.item_id = "item-lost".to_string();
    let missing = PendingPhoto {
        content_id: "missing-content".to_string(),
        variant_id: String::new(),
        revision: 0,
        display_name: "缺件.png".to_string(),
        item_id: "item-missing".to_string(),
        source_photo_id: "photo-missing".to_string(),
        source_revision: 0,
        verified: true,
        unavailable_reason: String::new(),
    };
    let photos = vec![
        pending(&binding_a1, "item-a1", "同名.png"),
        pending(&binding_a2, "item-a2", "同名.png"),
        pending(&binding_b, "item-b", "同名.png"),
        lost,
        missing,
    ];
    let mut draft = service
        .layout_batch_create(&tpl_id, tpl_rev, "curation", &photos)
        .unwrap();
    assert_eq!(draft.revision, 1);
    assert_eq!(draft.template_id, tpl_id);
    assert_eq!(draft.template_revision, tpl_rev);
    assert_eq!(draft.scope, "curation");
    assert_eq!(draft.template_snapshot, Some(tpl_doc.clone()));
    assert_eq!(draft.rows.len(), 5);
    // 行 ID 稳定且与照片身份分离；同一文件的两个修法各占一行。
    let row_ids: Vec<String> = draft.rows.iter().map(|r| r.row_id.clone()).collect();
    assert_eq!(row_ids.len(), 5);
    let unique: std::collections::BTreeSet<&String> = row_ids.iter().collect();
    assert_eq!(unique.len(), 5, "行 ID 不重复");
    assert_eq!(
        draft
            .rows
            .iter()
            .map(|r| r.item_id.as_str())
            .collect::<Vec<_>>(),
        vec!["item-a1", "item-a2", "item-b", "item-lost", "item-missing"],
        "按确认顺序还原来源定位"
    );
    assert!(draft.rows[0].usable && draft.rows[1].usable && draft.rows[2].usable);
    assert_eq!(
        draft.rows[0].binding.as_ref().unwrap().variant_id,
        binding_a1.variant_id
    );
    assert_eq!(
        draft.rows[1].binding.as_ref().unwrap().variant_id,
        binding_a2.variant_id,
        "同一文件的第二个修法按自身版本解析"
    );
    assert_eq!(
        draft.rows[2].binding.as_ref().unwrap().content_id,
        binding_b.content_id,
        "同名不同文件按内容身份分辨"
    );
    assert_eq!(
        draft.rows[0].binding.as_ref().unwrap().content_id,
        draft.rows[1].binding.as_ref().unwrap().content_id,
        "同内容两个修法仍是两行"
    );
    assert!(!draft.rows[3].usable);
    assert_eq!(draft.rows[3].reason.as_deref(), Some("source.missing"));
    assert!(draft.rows[3].binding.is_none());
    assert!(!draft.rows[4].usable, "核实但失联的行保留不可用");
    assert!(draft.rows[4].reason.is_some());
    assert!(draft.rows[4].binding.is_none());
    assert_eq!(
        draft.confirmable_rows().len(),
        3,
        "可用行才可确认，失联行保留占位"
    );

    // 全新服务实例重开：草稿原样读回。
    drop(service);
    let service = new_service(&root);
    let reopened = service.layout_batch_open(&draft.draft_id).unwrap();
    assert_eq!(reopened, draft);
    // 列表可见。
    let listed = service.layout_batch_list().unwrap();
    assert!(listed.iter().any(|item| item.draft_id == draft.draft_id));

    // 模板后续更新（改名/新修订）与分组顺序变化不影响既有草稿。
    let work = service
        .layout_list(lumicraft_service::LayoutAssetKind::Work)
        .unwrap();
    let source_work = work
        .iter()
        .find(|entry| entry.display_name == "摄影边框模板")
        .unwrap();
    let (same_tpl, _) = service
        .layout_save_as_template(
            &source_work.asset_id,
            source_work.revision,
            &tpl_id,
            tpl_rev,
            "摄影边框模板 第二版",
            &lumicraft_core::TemplateSaveOptions::default(),
        )
        .unwrap();
    assert_eq!(same_tpl, tpl_id);
    assert_eq!(service.layout_open(&tpl_id).unwrap().revision, 2);
    let again = service.layout_batch_open(&draft.draft_id).unwrap();
    assert_eq!(again, draft, "改模板后重开仍使用原确认输入");
    assert_eq!(again.template_revision, 1);
    assert_eq!(again.template_snapshot, Some(tpl_doc));

    // 单框校验与过期修订。
    let multi_work = service.layout_create_blank(200, 150, "双框").unwrap();
    let (rev2, _) = service
        .layout_add_empty_frame(&multi_work.asset_id, multi_work.revision, "双框")
        .unwrap();
    let (rev3, _) = service
        .layout_add_empty_frame(&multi_work.asset_id, rev2, "双框")
        .unwrap();
    let (two_frame_tpl, _) = service
        .layout_save_as_template(
            &multi_work.asset_id,
            rev3,
            "",
            0,
            "双框模板",
            &lumicraft_core::TemplateSaveOptions::default(),
        )
        .unwrap();
    let error = service
        .layout_batch_create(&two_frame_tpl, 1, "curation", &photos)
        .err()
        .unwrap();
    assert!(
        error.stable_code().contains("template_frames"),
        "{}",
        error.stable_code()
    );
    let stale = service
        .layout_batch_create(&tpl_id, 1, "curation", &photos)
        .err()
        .unwrap();
    assert!(stale.stable_code().contains("template_changed"));

    // 按期望修订保存与删除：排除一行后回写；过期写/删拒绝。
    assert!(draft.exclude(&row_ids[2]));
    let mut saved = service.layout_batch_save(draft.clone(), 1).unwrap();
    assert_eq!(saved.revision, 2);
    assert_eq!(saved.excluded, vec![row_ids[2].clone()]);
    assert_eq!(service.layout_batch_open(&saved.draft_id).unwrap(), saved);
    let stale_save = service.layout_batch_save(draft.clone(), 1).err().unwrap();
    assert!(stale_save.stable_code().contains("layout_batch.stale"));
    let stale_delete = service
        .layout_batch_delete(&saved.draft_id, 1)
        .err()
        .unwrap();
    assert!(stale_delete.stable_code().contains("layout_batch.stale"));
    assert!(service.layout_batch_delete(&saved.draft_id, 2).unwrap());
    assert!(
        service
            .layout_batch_open(&saved.draft_id)
            .err()
            .unwrap()
            .stable_code()
            .contains("layout_batch.missing")
    );
    // 旧模板（仍含照片引用）不能作为套版模板。
    let mut dirty_doc = lumicraft_core::LayoutDocument::blank(200, 150);
    dirty_doc.root.children.push(lumicraft_core::LayoutNode {
        node_id: 2,
        name: "旧框".to_string(),
        kind: lumicraft_core::LayoutNodeKind::Frame {
            framing: lumicraft_core::FrameFraming::default(),
            border: lumicraft_core::FrameBorder::default(),
            binding: Some(binding_a1.clone()),
            mask: None,
        },
        transform: lumicraft_core::FrameTransform::default(),
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    let archive = service.archive().unwrap();
    archive
        .create_layout_asset(
            "dirty-tpl",
            lumicraft_service::LayoutAssetKind::Template,
            "脏模板",
            &dirty_doc,
            "",
        )
        .unwrap();
    let dirty_error = service
        .layout_batch_create("dirty-tpl", 1, "curation", &photos)
        .err()
        .unwrap();
    assert!(
        dirty_error.stable_code().contains("template_needs_cleanup"),
        "{}",
        dirty_error.stable_code()
    );
    let _ = &mut saved;
    drop(service);
    std::fs::remove_dir_all(&root).ok();
}
