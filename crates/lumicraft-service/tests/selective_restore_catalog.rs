//! V4-22/任务 3 · 选择性恢复目录与按需预览：列表/查找/分页、修订确认、缺件降级与临时区清理。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::ParamValue;
use lumicraft_service::backup::selective::SelectivePreviewReq;
use lumicraft_service::{EditorService, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-catalog-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let img = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

struct Fixture {
    dir: PathBuf,
    service: EditorService,
    data_root: PathBuf,
    shot: PathBuf,
    shot_bytes: Vec<u8>,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = workdir(tag);
        let data_root = dir.join("data");
        let service = EditorService::new();
        service.boot_and_attach(&data_root).unwrap();
        let shot = dir.join("photo.png");
        let shot_bytes = png(24, 16, [40, 60, 80]);
        fs::write(&shot, &shot_bytes).unwrap();
        service.open(&shot).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(0.5))
            .unwrap();
        service.commit().unwrap();
        Self {
            dir,
            service,
            data_root,
            shot,
            shot_bytes,
        }
    }

    fn layout_work(&self, name: &str) -> (String, u64) {
        let created = self.service.layout_create_blank(160, 90, name).unwrap();
        let binding = self.service.layout_freeze_current_source().unwrap();
        let (revision, _node) = self
            .service
            .layout_add_frame(&created.asset_id, 1, binding, name)
            .unwrap();
        (created.asset_id, revision)
    }

    fn save_photo(&self) {
        assert_eq!(
            self.service.flush_saves(Duration::from_secs(5)),
            SaveState::Saved { revision: 1 }
        );
    }

    fn publish_bundle(&self, name: &str) -> PathBuf {
        let bundle = self.dir.join("exports").join(name);
        fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        self.service
            .bundle_publish(&bundle, true, &BTreeMap::new())
            .unwrap();
        bundle
    }

    fn staging_dir(&self, candidate_id: &str) -> PathBuf {
        self.data_root
            .join("workspace/backup-staging/selective")
            .join(candidate_id)
    }

    fn finish(self) {
        self.service.close_archive().unwrap();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

use std::collections::BTreeMap;

fn preview_request(
    candidate_id: &str,
    item_id: &str,
    revision: u64,
    token: &str,
) -> SelectivePreviewReq {
    SelectivePreviewReq {
        candidate_id: Some(candidate_id.to_string()),
        item_id: item_id.to_string(),
        expected_revision: Some(revision),
        expected_revision_token: Some(token.to_string()),
        max_edge: Some(128),
    }
}

#[test]
fn catalog_lists_photos_works_queries_pages_and_rejects_stale_candidates() {
    let fx = Fixture::new("catalog");
    let (asset_id, layout_revision) = fx.layout_work("画框作品");
    assert_eq!(layout_revision, 2);
    fx.save_photo();
    let bundle = fx.publish_bundle("bundle-1");

    let view = fx
        .service
        .selective_restore_open(&bundle, "bundle")
        .unwrap();
    assert_eq!(view.photo_count, 1);
    assert_eq!(view.work_count, 1);
    assert_eq!(view.variant_count, 1);
    let candidate_id = view.candidate_id.clone();

    let page = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 0)
        .unwrap();
    assert_eq!(page.candidate_id, candidate_id);
    assert_eq!(page.kind, "bundle");
    assert!(page.created_at > 0);
    assert_eq!(page.photo_count, 1);
    assert_eq!(page.work_count, 1);
    assert_eq!(page.variant_count, 1);
    assert_eq!(page.total_items, 2);
    assert_eq!(page.matched_items, 2);
    assert_eq!(page.offset, 0);
    assert_eq!(page.limit, 80);
    assert!(!page.has_more);
    assert_eq!(page.query, "");
    assert_eq!(page.items.len(), 2);

    let photo = page
        .items
        .iter()
        .find(|item| item.item_kind == "photo")
        .unwrap();
    assert!(photo.item_id.starts_with("photo:"));
    assert_eq!(photo.display_name, "默认方案");
    assert_eq!(photo.source_name, "photo.png");
    assert_eq!(photo.revision, 1);
    assert_ne!(photo.revision_token, "");
    assert!(photo.saved_at > 0);
    assert_eq!(photo.source_sha256.len(), 64);

    let work = page
        .items
        .iter()
        .find(|item| item.item_kind == "layout")
        .unwrap();
    assert_eq!(work.item_id, format!("layout:{asset_id}"));
    assert_eq!(work.display_name, "画框作品");
    assert_eq!(work.source_name, "");
    assert_eq!(work.variant_id, "");
    assert_eq!(work.revision, 2);
    assert_ne!(work.revision_token, "");
    assert!(work.saved_at > 0);
    assert_eq!(work.source_sha256, "");

    // 按名称查找：作品名、原片名（大小写不敏感）与无匹配。
    let by_work = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "画框", 0, 0)
        .unwrap();
    assert_eq!(by_work.matched_items, 1);
    assert_eq!(by_work.items[0].item_kind, "layout");
    assert_eq!(by_work.query, "画框");
    let by_source = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "PHOTO.PNG", 0, 0)
        .unwrap();
    assert_eq!(by_source.matched_items, 1);
    assert_eq!(by_source.items[0].item_kind, "photo");
    let none = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "不存在的条目", 0, 0)
        .unwrap();
    assert_eq!(none.matched_items, 0);
    assert_eq!(none.total_items, 2);
    assert_eq!(none.items.len(), 0);
    assert!(!none.has_more);

    // 分页与单页上限：首屏有剩余，次页无剩余，越界为空。
    let first = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 1)
        .unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.limit, 1);
    assert_eq!(first.matched_items, 2);
    assert!(first.has_more);
    let second = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 1, 1)
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert!(!second.has_more);
    assert_ne!(first.items[0].item_id, second.items[0].item_id);
    let past = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 9, 1)
        .unwrap();
    assert_eq!(past.items.len(), 0);
    assert!(!past.has_more);
    let clamped = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 999)
        .unwrap();
    assert_eq!(clamped.limit, 200);

    // 过期候选标识与无候选的稳定错误码。
    let stale = fx
        .service
        .selective_restore_catalog(Some("sel-other"), "", 0, 0)
        .unwrap_err();
    assert_eq!(
        stale.stable_code(),
        "service.stale.selective.candidate_stale"
    );
    fx.service.selective_restore_close(Some(&candidate_id));
    let none_current = fx
        .service
        .selective_restore_catalog(None, "", 0, 0)
        .unwrap_err();
    assert_eq!(
        none_current.stable_code(),
        "service.stale.selective.no_candidate"
    );

    fx.finish();
}

#[test]
fn empty_library_catalog_reports_zero_items_without_error() {
    let dir = workdir("empty");
    let data_root = dir.join("data");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();
    let bundle = dir.join("exports/empty-bundle");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    service
        .bundle_publish(&bundle, false, &BTreeMap::new())
        .unwrap();

    let view = service.selective_restore_open(&bundle, "bundle").unwrap();
    assert_eq!(view.photo_count, 0);
    assert_eq!(view.work_count, 0);
    let page = service
        .selective_restore_catalog(Some(&view.candidate_id), "", 0, 0)
        .unwrap();
    assert_eq!(page.total_items, 0);
    assert_eq!(page.matched_items, 0);
    assert_eq!(page.items.len(), 0);
    assert!(!page.has_more);

    service.selective_restore_close(None);
    service.close_archive().unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn photo_preview_uses_backup_payload_and_fails_cleanly_when_source_missing() {
    let fx = Fixture::new("photo-preview");
    fx.save_photo();
    let bundle = fx.publish_bundle("bundle-photo");

    let view = fx
        .service
        .selective_restore_open(&bundle, "bundle")
        .unwrap();
    let candidate_id = view.candidate_id.clone();
    let page = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 0)
        .unwrap();
    let photo = page
        .items
        .iter()
        .find(|item| item.item_kind == "photo")
        .unwrap()
        .clone();

    // 原片位置不可用，仅靠目录包内已核验载荷也能生成按需预览。
    fs::remove_file(&fx.shot).unwrap();
    let request = preview_request(
        &candidate_id,
        &photo.item_id,
        photo.revision,
        &photo.revision_token,
    );
    let (meta, png_bytes) = fx.service.selective_restore_preview(&request).unwrap();
    assert_eq!(meta.item_id, photo.item_id);
    assert_eq!(meta.item_kind, "photo");
    assert_eq!(meta.display_name, "默认方案");
    assert_eq!(meta.source_name, "photo.png");
    assert_eq!(meta.revision, 1);
    assert_eq!(meta.revision_token, photo.revision_token);
    assert_eq!(meta.saved_at, photo.saved_at);
    assert_eq!(meta.preview_source, "backup_payload");
    assert!(meta.output_width > 0 && meta.output_width <= 128);
    assert!(meta.output_height > 0 && meta.output_height <= 128);
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
    let decoded = image::load_from_memory(&png_bytes).unwrap().to_rgba8();
    assert_eq!(decoded.width(), meta.output_width);
    assert_eq!(decoded.height(), meta.output_height);

    // 过期修订或令牌被拒绝，不产出预览。
    let stale_revision = SelectivePreviewReq {
        expected_revision: Some(photo.revision + 1),
        ..request.clone()
    };
    assert_eq!(
        fx.service
            .selective_restore_preview(&stale_revision)
            .unwrap_err()
            .stable_code(),
        "service.stale.selective.preview_stale"
    );
    let stale_token = SelectivePreviewReq {
        expected_revision_token: Some("token-old".to_string()),
        ..request.clone()
    };
    assert_eq!(
        fx.service
            .selective_restore_preview(&stale_token)
            .unwrap_err()
            .stable_code(),
        "service.stale.selective.preview_stale"
    );
    let stale_candidate = SelectivePreviewReq {
        candidate_id: Some("sel-other".to_string()),
        ..request.clone()
    };
    assert_eq!(
        fx.service
            .selective_restore_preview(&stale_candidate)
            .unwrap_err()
            .stable_code(),
        "service.stale.selective.candidate_stale"
    );

    // 条目不存在或键名非法：稳定错误码，目录仍可用。
    let missing_item = SelectivePreviewReq {
        item_id: "photo:999999".to_string(),
        ..request.clone()
    };
    assert_eq!(
        fx.service
            .selective_restore_preview(&missing_item)
            .unwrap_err()
            .stable_code(),
        "service.fault.selective.preview_missing"
    );
    let bad_item = SelectivePreviewReq {
        item_id: "bogus".to_string(),
        ..request.clone()
    };
    assert_eq!(
        fx.service
            .selective_restore_preview(&bad_item)
            .unwrap_err()
            .stable_code(),
        "service.fault.selective.preview_item"
    );

    // 预览缺件：包内原片载荷被移走且原片位置不可用 → 预览失败，但文字目录仍可列出。
    let broken = fx.dir.join("exports/bundle-nopayload");
    copy_dir(&bundle, &broken);
    let payload_dir = broken.join("payload");
    for entry in fs::read_dir(&payload_dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("original-") {
            fs::remove_file(entry.path()).unwrap();
        }
    }
    let broken_view = fx
        .service
        .selective_restore_open(&broken, "bundle")
        .unwrap();
    let broken_id = broken_view.candidate_id.clone();
    assert_ne!(broken_id, candidate_id);
    let broken_page = fx
        .service
        .selective_restore_catalog(Some(&broken_id), "", 0, 0)
        .unwrap();
    assert_eq!(broken_page.items.len(), 1);
    let broken_request = SelectivePreviewReq {
        candidate_id: Some(broken_id.clone()),
        ..request.clone()
    };
    let missing_source = fx
        .service
        .selective_restore_preview(&broken_request)
        .unwrap_err();
    assert_eq!(
        missing_source.stable_code(),
        "service.fault.selective.preview_source_missing"
    );
    // 缺件后仍可继续列出目录（不受一次预览失败影响）。
    let still = fx
        .service
        .selective_restore_catalog(Some(&broken_id), "", 0, 0)
        .unwrap();
    assert_eq!(still.items.len(), 1);

    // 旧单文件候选：按记录位置的外部原片生成预览。
    fs::write(&fx.shot, &fx.shot_bytes).unwrap();
    let legacy = fx.dir.join("manual.lcbackup");
    fx.service.backup_create(&legacy).unwrap();
    let legacy_view = fx.service.selective_restore_open(&legacy, "auto").unwrap();
    assert_eq!(legacy_view.kind, "legacy");
    let legacy_id = legacy_view.candidate_id.clone();
    let legacy_page = fx
        .service
        .selective_restore_catalog(Some(&legacy_id), "", 0, 0)
        .unwrap();
    let legacy_photo = legacy_page
        .items
        .iter()
        .find(|item| item.item_kind == "photo")
        .unwrap()
        .clone();
    let (legacy_meta, legacy_png) = fx
        .service
        .selective_restore_preview(&preview_request(
            &legacy_id,
            &legacy_photo.item_id,
            legacy_photo.revision,
            &legacy_photo.revision_token,
        ))
        .unwrap();
    assert_eq!(legacy_meta.preview_source, "external_source");
    assert_eq!(&legacy_png[..8], b"\x89PNG\r\n\x1a\n");

    fx.service.selective_restore_close(None);
    fx.finish();
}

#[test]
fn layout_preview_renders_from_bundle_without_touching_live_library() {
    let fx = Fixture::new("layout-preview");
    let (asset_id, layout_revision) = fx.layout_work("排版预览作品");
    assert_eq!(layout_revision, 2);
    fx.save_photo();
    let live_before = fx
        .service
        .layout_list(lumicraft_service::LayoutAssetKind::Work)
        .unwrap();
    assert_eq!(live_before.len(), 1);
    let bundle = fx.publish_bundle("bundle-layout");

    let view = fx
        .service
        .selective_restore_open(&bundle, "bundle")
        .unwrap();
    let candidate_id = view.candidate_id.clone();
    let page = fx
        .service
        .selective_restore_catalog(Some(&candidate_id), "", 0, 0)
        .unwrap();
    let work = page
        .items
        .iter()
        .find(|item| item.item_kind == "layout")
        .unwrap()
        .clone();
    assert_eq!(work.item_id, format!("layout:{asset_id}"));
    assert_eq!(work.revision, 2);

    // 原片位置不可用：排版预览仍应使用包内原片载荷在私有暂存临时工作区完成渲染。
    fs::remove_file(&fx.shot).unwrap();
    let (meta, png_bytes) = fx
        .service
        .selective_restore_preview(&preview_request(
            &candidate_id,
            &work.item_id,
            work.revision,
            &work.revision_token,
        ))
        .unwrap();
    assert_eq!(meta.item_kind, "layout");
    assert_eq!(meta.display_name, "排版预览作品");
    assert_eq!(meta.revision, 2);
    assert_eq!(meta.revision_token, work.revision_token);
    assert_eq!(meta.preview_source, "layout_render");
    assert!(meta.output_width > 0 && meta.output_width <= 128);
    assert!(meta.output_height > 0 && meta.output_height <= 128);
    let decoded = image::load_from_memory(&png_bytes).unwrap().to_rgba8();
    assert_eq!(decoded.width(), meta.output_width);
    assert_eq!(decoded.height(), meta.output_height);
    assert!(decoded.pixels().any(|pixel| pixel.0 != [0, 0, 0, 0]));

    // 临时预览目录随即清理，候选暂存只剩快照。
    let mut entries = fs::read_dir(fx.staging_dir(&candidate_id))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    entries.sort();
    assert_eq!(entries, vec!["snapshot.sqlite3".to_string()]);

    // 当前档库与会话不受影响：作品列表原样，预览后仍可继续正常操作。
    let live_after = fx
        .service
        .layout_list(lumicraft_service::LayoutAssetKind::Work)
        .unwrap();
    assert_eq!(live_before, live_after);
    let opened = fx.service.layout_open(&asset_id).unwrap();
    assert_eq!(opened.revision, 2);

    // 排版作品修订过期同样被拒绝。
    let stale = SelectivePreviewReq {
        expected_revision: Some(1),
        ..preview_request(
            &candidate_id,
            &work.item_id,
            work.revision,
            &work.revision_token,
        )
    };
    assert_eq!(
        fx.service
            .selective_restore_preview(&stale)
            .unwrap_err()
            .stable_code(),
        "service.stale.selective.preview_stale"
    );

    // 候选关闭后预览入口不再有当前候选。
    fx.service.selective_restore_close(Some(&candidate_id));
    let no_candidate = fx
        .service
        .selective_restore_preview(&preview_request(
            &candidate_id,
            &work.item_id,
            work.revision,
            &work.revision_token,
        ))
        .unwrap_err();
    assert!(matches!(no_candidate, ServiceError::Stale(_)));
    assert_eq!(
        no_candidate.stable_code(),
        "service.stale.selective.no_candidate"
    );

    fx.finish();
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}
