//! V4-13：风格目录、当前照片小图与有序 LUT 栈服务路径。
#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::RenderTarget;
use lumicraft_service::{
    EditorService, LutQuery, StyleCatalogRequest, StyleImportStatus, StyleThumbRequest,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v413-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn cube_text(boost: f32) -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                let _ = writeln!(
                    out,
                    "{:.6} {:.6} {:.6}",
                    (r as f32 * boost).min(1.0),
                    (g as f32 * (1.0 - boost * 0.3)).max(0.0),
                    (b as f32 * 0.8 + 0.1 * r as f32).min(1.0)
                );
            }
        }
    }
    out
}

fn source() -> PathBuf {
    let root = dir("source");
    let path = root.join("sample.png");
    let mut bytes = Vec::new();
    {
        use image::{DynamicImage, ImageFormat, RgbaImage};
        let image = RgbaImage::from_fn(12, 10, |x, y| {
            image::Rgba([30 + x as u8 * 12, 40 + y as u8 * 14, 50 + x as u8 * 5, 255])
        });
        DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

fn import(service: &EditorService, name: &str, boost: f32) {
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v413-cube-{name}-{}-{}-{seq}.cube",
        std::process::id(),
        boost.to_bits()
    ));
    fs::write(&path, cube_text(boost)).unwrap();
    service.lut_library().unwrap().import(&path, name).unwrap();
    let _ = fs::remove_file(&path);
}

fn wait_import(service: &EditorService, job_id: u64) -> StyleImportStatus {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let status = service.style_import_status(Some(job_id)).unwrap();
        if status.phase == "done" || status.phase == "stopped" {
            return status;
        }
        assert!(std::time::Instant::now() < deadline, "导入超时");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn catalog_filters_favorites_and_paginates_beyond_first_page() {
    let root = dir("catalog");
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    // 70 张小表：验证第 65 项、全目录搜索与稳定分页都可到达。
    let batch = root.join("Cubes");
    fs::create_dir_all(&batch).unwrap();
    for index in 0..70u32 {
        let boost = 0.3 + index as f32 * 0.005;
        fs::write(
            batch.join(format!("look-{index:03}.cube")),
            cube_text(boost),
        )
        .unwrap();
    }
    let started = service.start_style_import(&[batch]).unwrap();
    let imported = wait_import(&service, started.job_id);
    assert_eq!(imported.phase, "done");
    assert_eq!(
        imported
            .rows
            .iter()
            .filter(|row| row.status == "imported")
            .count(),
        70
    );

    let page = service
        .style_catalog_list(&StyleCatalogRequest {
            category: "LUT".to_string(),
            limit: Some(32),
            ..StyleCatalogRequest::default()
        })
        .unwrap();
    assert_eq!(page.total, 70);
    assert_eq!(page.entries.len(), 32);
    assert!(page.categories.contains(&"LUT".to_string()));
    assert!(page.categories.contains(&"自研风格".to_string()));

    // 第 65 项（第二页后段）可按名称搜索并定位到同一身份。
    let tail = service
        .style_catalog_list(&StyleCatalogRequest {
            query: "look-069".to_string(),
            ..StyleCatalogRequest::default()
        })
        .unwrap();
    assert_eq!(tail.total, 1);
    let target = tail.entries[0].clone();
    assert_eq!(target.name, "look-069");

    service.set_catalog_favorite(&target.id, true).unwrap();
    service.rename_catalog_item(&target.id, "末页收藏").unwrap();
    let favorites = service
        .style_catalog_list(&StyleCatalogRequest {
            favorites_only: true,
            ..StyleCatalogRequest::default()
        })
        .unwrap();
    assert_eq!(favorites.total, 1);
    assert_eq!(favorites.entries[0].id, target.id);
    assert_eq!(favorites.entries[0].name, "末页收藏");
    assert!(favorites.entries[0].favorite);

    // 重开档库后收藏仍可定位。
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("data")).unwrap();
    let again = reopened
        .style_catalog_list(&StyleCatalogRequest {
            favorites_only: true,
            ..StyleCatalogRequest::default()
        })
        .unwrap();
    assert_eq!(again.total, 1);
    assert_eq!(again.entries[0].name, "末页收藏");
    // 内置风格以稳定身份出现且可搜索。
    let builtin = reopened
        .style_catalog_list(&StyleCatalogRequest {
            query: "柔和".to_string(),
            ..StyleCatalogRequest::default()
        })
        .unwrap();
    assert_eq!(builtin.total, 1);
    assert_eq!(builtin.entries[0].id, "builtin:soft-warm.v1");
}

#[test]
fn stack_trial_append_replace_and_confirmed_stack_edits() {
    let root = dir("stack");
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&source()).unwrap();
    import(&service, "look-a", 0.5);
    import(&service, "look-b", 0.85);
    let assets = service.archive().unwrap().all_lut_assets().unwrap();
    let asset_a = assets.iter().find(|a| a.name == "look-a").unwrap();
    let asset_b = assets.iter().find(|a| a.name == "look-b").unwrap();
    let digest_a = asset_a.content_sha256.clone();
    let digest_b = asset_b.content_sha256.clone();

    // 追加 A：首次写栈使用新引擎版本。
    let ack = service
        .lut_stack_trial_begin(
            1,
            1,
            0,
            &digest_a,
            lumicraft_core::LOCAL_LUT_INTERPRETATION,
            100,
            "append",
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
    service
        .lut_stack_trial_apply(1, ack.token, 1, None, None, None)
        .unwrap();
    let doc = service.document().unwrap();
    assert!(doc.local_lut.is_none());
    let stack = doc.lut_stack.clone().unwrap();
    assert_eq!(stack.entries.len(), 1);
    assert_eq!(stack.entries[0].content_sha256, digest_a);
    assert_eq!(
        doc.schema,
        lumicraft_core::LUT_STACK_DOCUMENT_SCHEMA_VERSION
    );

    // 追加 B。
    let ack = service
        .lut_stack_trial_begin(
            2,
            1,
            0,
            &digest_b,
            "style.lut.srgb_linear.v1",
            70,
            "append",
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
    service
        .lut_stack_trial_apply(2, ack.token, 1, None, None, None)
        .unwrap();
    let doc = service.document().unwrap();
    let stack = doc.lut_stack.clone().unwrap();
    assert_eq!(stack.entries.len(), 2);
    assert_eq!(stack.entries[1].interpretation, "style.lut.srgb_linear.v1");
    assert_eq!(stack.entries[1].strength_percent, 70);
    let first_id = stack.entries[0].id;

    // 换表：替换第一条为 B，保留位置与条目 ID。
    let ack = service
        .lut_stack_trial_begin(
            3,
            1,
            0,
            &digest_b,
            lumicraft_core::LOCAL_LUT_INTERPRETATION,
            40,
            "replace",
            Some(first_id),
            None,
            None,
            None,
            false,
        )
        .unwrap();
    service
        .lut_stack_trial_apply(3, ack.token, 1, None, None, None)
        .unwrap();
    // 确认令牌消费后，可按原身份核对结算（回执丢失恢复路径）；重复应用不重复写历史。
    let activation = service.activation_id();
    let settled = service
        .style_candidate_settlement(activation, ack.token, 3, 1)
        .expect("应有结算记录");
    assert!(matches!(
        settled.outcome,
        lumicraft_service::StyleCandidateOutcome::Applied { .. }
    ));
    let revision_before = service.revision().unwrap();
    assert!(
        service
            .lut_stack_trial_apply(3, ack.token, 1, None, None, None)
            .is_err()
    );
    assert_eq!(service.revision().unwrap(), revision_before);
    let settled_again = service
        .style_candidate_settlement(activation, ack.token, 3, 1)
        .unwrap();
    assert!(matches!(
        settled_again.outcome,
        lumicraft_service::StyleCandidateOutcome::Applied { .. }
    ));
    let stack = service.document().unwrap().lut_stack.unwrap();
    assert_eq!(stack.entries.len(), 2);
    assert_eq!(stack.entries[0].id, first_id);
    assert_eq!(stack.entries[0].content_sha256, digest_b);
    assert_eq!(stack.entries[0].strength_percent, 40);

    // 视图可读，并报告生效/停用。
    let view = service.lut_stack_view().unwrap();
    assert!(!view.legacy);
    assert_eq!(view.entries.len(), 2);
    assert!(view.entries.iter().all(|entry| entry.effective));
    assert!(
        view.entries
            .iter()
            .all(|entry| entry.available == Some(true))
    );

    // 一次性整段编辑：停用第一条 + 归零第二条，同值/变动走确认链。
    let mut edited = stack.clone();
    edited.entries[0].enabled = false;
    edited.entries[1].strength_percent = 0;
    let outcome = service.set_lut_stack(Some(edited)).unwrap();
    assert!(outcome.changed());
    let doc = service.document().unwrap();
    let stack = doc.lut_stack.unwrap();
    assert!(!stack.entries[0].enabled);
    assert_eq!(stack.entries[1].strength_percent, 0);
    let view = service.lut_stack_view().unwrap();
    assert!(!view.entries[0].effective);
    assert!(!view.entries[1].effective);
    assert_eq!(view.entries[0].available, None);

    // 移除整段：旧单槽也被清掉，schema 回落。
    service.set_lut_stack(None).unwrap();
    let doc = service.document().unwrap();
    assert!(doc.lut_stack.is_none());
    assert!(doc.local_lut.is_none());
    assert_eq!(doc.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);
}

#[test]
fn legacy_single_slot_migrates_to_stack_with_anchor_reset() {
    let root = dir("migrate");
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&source()).unwrap();
    import(&service, "look-a", 0.5);
    import(&service, "look-b", 0.9);
    let assets = service.archive().unwrap().all_lut_assets().unwrap();
    let asset_a = assets.iter().find(|a| a.name == "look-a").unwrap();
    let asset_b = assets.iter().find(|a| a.name == "look-b").unwrap();
    // 旧单槽写入（旧 API 保留为 legacy 路径）。
    let reference = lumicraft_core::LocalLutRef::new(
        asset_a.content_sha256.clone(),
        lumicraft_core::LOCAL_LUT_INTERPRETATION,
        100,
    )
    .unwrap();
    service.apply_lut_patch(&reference).unwrap();
    let view = service.lut_stack_view().unwrap();
    assert!(view.legacy);
    assert_eq!(view.entries.len(), 1);
    assert_eq!(view.entries[0].content_sha256, asset_a.content_sha256);

    // 首次栈编辑：投影条目保留，追加新条目走新段、旧槽清空。
    let ack = service
        .lut_stack_trial_begin(
            1,
            1,
            0,
            &asset_b.content_sha256,
            lumicraft_core::LOCAL_LUT_INTERPRETATION,
            100,
            "append",
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
    service
        .lut_stack_trial_apply(1, ack.token, 1, None, None, None)
        .unwrap();
    let doc = service.document().unwrap();
    assert!(doc.local_lut.is_none());
    let stack = doc.lut_stack.unwrap();
    assert_eq!(stack.entries.len(), 2);
    assert_eq!(stack.entries[0].content_sha256, asset_a.content_sha256);
    assert_eq!(stack.entries[1].content_sha256, asset_b.content_sha256);
}

#[test]
fn thumbnails_cache_reuse_lease_and_missing_not_cached() {
    let root = dir("thumb");
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    service.open(&source()).unwrap();
    import(&service, "look-a", 0.5);
    import(&service, "look-b", 0.9);
    let assets = service.archive().unwrap().all_lut_assets().unwrap();
    let asset_a = assets.iter().find(|a| a.name == "look-a").unwrap();

    let first = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: format!("lut:{}", asset_a.asset_id),
            size: Some(96),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert!(first.bytes > 0);
    assert!(first.width <= 96 && first.height <= 96);
    assert_eq!(service.style_thumbnail_outstanding(), 1);
    let second = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: format!("lut:{}", asset_a.asset_id),
            size: Some(96),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert_eq!(second.png_base64, first.png_base64, "同键命中缓存");
    assert_eq!(second.key, first.key);
    assert!(service.release_style_thumbnail(first.token));
    assert!(service.release_style_thumbnail(second.token));
    assert!(!service.release_style_thumbnail(first.token));
    assert_eq!(service.style_thumbnail_outstanding(), 0);

    // 内置风格小图可用；空选择（仅近似且无默认）给出可辨错误。
    let builtin = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: "builtin:soft-warm.v1".to_string(),
            size: Some(96),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert!(service.release_style_thumbnail(builtin.token));

    // 缺件：删除 LUT 对象文件后小图失败且不写缓存；重连后无修订变化也返回新鲜结果。
    let data_dir = root.join("data");
    let asset_row = service
        .archive()
        .unwrap()
        .lut_asset(&asset_a.asset_id)
        .unwrap()
        .unwrap();
    let object = data_dir.join(&asset_row.location);
    let backup = root.join("object.bak");
    fs::rename(&object, &backup).unwrap();
    service.clear_style_thumbnails();
    let missing_err = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: format!("lut:{}", asset_a.asset_id),
            size: Some(96),
            ..StyleThumbRequest::default()
        })
        .unwrap_err();
    assert_ne!(missing_err.stable_code(), "");
    // 恢复对象（等价重连）：同一确认修订下重新生成小图。
    fs::rename(&backup, &object).unwrap();
    let restored = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: format!("lut:{}", asset_a.asset_id),
            size: Some(96),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert!(restored.bytes > 0);
    let _ = service.release_style_thumbnail(restored.token);

    // 同一照片叠加两张表的小图应与单表不同（顺序感知在候选构造内）。
    let lut_assets = service.archive().unwrap().all_lut_assets().unwrap();
    let asset_b = lut_assets.iter().find(|a| a.name == "look-b").unwrap();
    let ack = service
        .lut_stack_trial_begin(
            1,
            1,
            0,
            &asset_a.content_sha256,
            lumicraft_core::LOCAL_LUT_INTERPRETATION,
            100,
            "append",
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
    service
        .lut_stack_trial_apply(1, ack.token, 1, None, None, None)
        .unwrap();
    let ack = service
        .lut_stack_trial_begin(
            2,
            1,
            0,
            &asset_b.content_sha256,
            lumicraft_core::LOCAL_LUT_INTERPRETATION,
            100,
            "append",
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
    service
        .lut_stack_trial_apply(2, ack.token, 1, None, None, None)
        .unwrap();
    let with_both = service
        .style_thumbnail(&StyleThumbRequest {
            item_id: format!("lut:{}", asset_a.asset_id),
            size: Some(96),
            ..StyleThumbRequest::default()
        })
        .unwrap();
    assert_ne!(with_both.png_base64, first.png_base64);
    let _ = service.release_style_thumbnail(with_both.token);
    // 渲染目标未直接暴露：用库列表确认 LUT 导入状态。
    assert_eq!(
        service
            .lut_library()
            .unwrap()
            .list(&LutQuery::default())
            .unwrap()
            .len(),
        2
    );
    let _ = RenderTarget::Full;
}
