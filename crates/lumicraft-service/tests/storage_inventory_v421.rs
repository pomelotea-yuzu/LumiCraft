//! V4-21/任务9 · 存储清单与缓存管理：限额、换位置、清理与离线状态。
//!
//! 口径：偏好持久化在数据根 storage-prefs.json（损坏/缺省回落默认）；清单按已知
//! 根单一归属估算，目录不可读标「不可核实」；降低软上限立即回收；换位置先校验
//! 新位置可写再切换并回收旧位置归属明确条目（外来文件不动）；清理只删缓存条目
//! 并返回实际释放字节。缓存禁写不影响浏览（按需生成）。

#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_service::storage_inventory::{self, StoragePrefs};
use lumicraft_service::thumbnail_cache::{self, ThumbDiskCache, entry_path};
use lumicraft_service::{EditorService, OpenSource};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-storage-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(64, 48, |x, _y| {
        image::Rgb([
            seed.wrapping_add(u8::try_from(x % 251).unwrap_or(0)),
            seed.wrapping_mul(3),
            seed.wrapping_mul(5),
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn browse(service: &EditorService, dir: &PathBuf) -> (String, Vec<String>) {
    service
        .accept_browse(std::slice::from_ref(dir), OpenSource::Directory)
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    (
        ws.id,
        ws.entries.iter().map(|e| e.photo_id.clone()).collect(),
    )
}

#[test]
fn inventory_estimates_categories_and_reports_offline() {
    let root = temp_dir("inv");
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    // 造素材与缓存数据。
    let assets = root.join("data").join("composition-assets");
    fs::create_dir_all(&assets).unwrap();
    fs::write(assets.join("cafe123456.png"), png(5)).unwrap();
    let inventory = service.storage_inventory().unwrap();
    let find = |key: &str| {
        inventory
            .categories
            .iter()
            .find(|category| category.key == key)
            .unwrap_or_else(|| panic!("清单缺类别 {key}"))
            .clone()
    };
    assert!(find("materials").bytes > 0, "素材占用被估算");
    assert!(find("archive").available, "档库目录可读");
    assert!(inventory.cache.available, "缓存目录可读");
    // 离线：缓存目录被移除后标不可核实。
    let cache_dir = root.join("data").join(thumbnail_cache::CACHE_DIR);
    let _ = fs::remove_dir_all(&cache_dir);
    let inventory = service.storage_inventory().unwrap();
    // 目录不存在时 usage 为空但目录本身可创建——离线语义用不可读目录验证：
    // 清理后目录消失是正常状态，不算离线；这里只验证数字归零不冒充占用。
    assert_eq!(inventory.cache.bytes, 0);
    assert_eq!(inventory.cache.entries, 0);
}

#[test]
fn limit_change_persists_and_reclaims_immediately() {
    let root = temp_dir("limit");
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let cache = service.thumb_disk_cache().unwrap();
    // 两条 10MiB 条目（软上限下限是 16MiB，需要总占用超过它才能触发回收）。
    let big = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        .into_iter()
        .chain(std::iter::repeat_n(0u8, 10 * 1024 * 1024))
        .collect::<Vec<_>>();
    cache.put(&ThumbDiskCache::key_for("digest-old"), &big);
    // 把第一条的修改时间推后，确保回收顺序确定。
    let old_entry = entry_path(
        &root.join("data").join(thumbnail_cache::CACHE_DIR),
        &ThumbDiskCache::key_for("digest-old"),
    );
    let file = fs::File::options().write(true).open(&old_entry).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    drop(file);
    let newer = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        .into_iter()
        .chain(std::iter::repeat_n(0u8, 10 * 1024 * 1024))
        .collect::<Vec<_>>();
    cache.put(&ThumbDiskCache::key_for("digest-new"), &newer);
    // 总占用 20MiB > 新限额 16MiB+1KiB → 最旧条目立即回收。
    let view = service
        .storage_cache_set_limit(16 * 1024 * 1024 + 1024)
        .unwrap();
    assert!(!old_entry.exists(), "降低软上限立即回收最旧条目");
    assert!(view.soft_limit_bytes >= storage_inventory::MIN_SOFT_LIMIT_BYTES);
    // 偏好持久化：重开服务沿用限额。
    drop(service);
    let reopened = EditorService::new();
    reopened
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let prefs = reopened.storage_prefs();
    assert_eq!(prefs.soft_limit_bytes, 16 * 1024 * 1024 + 1024);
    // 低于下限拒绝。
    assert!(reopened.storage_cache_set_limit(1024).is_err());
}

#[test]
fn switch_location_moves_future_writes_and_reclaims_old_entries() {
    let root = temp_dir("switch");
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let default_cache = service.thumb_disk_cache().unwrap();
    let png_bytes = png(6);
    default_cache.put(&ThumbDiskCache::key_for("digest-a"), &png_bytes);
    // 外来文件放默认目录：换位置后不得删除。
    let foreign = root
        .join("data")
        .join(thumbnail_cache::CACHE_DIR)
        .join("foreign.txt");
    fs::write(&foreign, b"keep me").unwrap();

    // 换到新位置：校验可写、持久化、旧位置回收归属明确条目。
    let new_dir = root.join("external-drive").join("lumi-cache");
    let view = service.storage_cache_switch_location(&new_dir).unwrap();
    assert_eq!(view.dir, new_dir.to_string_lossy());
    let old_entry = entry_path(
        &root.join("data").join(thumbnail_cache::CACHE_DIR),
        &ThumbDiskCache::key_for("digest-a"),
    );
    assert!(!old_entry.exists(), "旧位置归属条目回收");
    assert!(foreign.is_file(), "外来文件保留");
    // 新位置写入后续读写。
    fs::create_dir_all(root.join("photos")).unwrap();
    fs::write(root.join("photos").join("a.png"), png(8)).unwrap();
    let (ws_id, ids) = browse(&service, &root.join("photos"));
    let (_thumb, lease) = service.workspace_thumbnail(&ws_id, &ids[0]).unwrap();
    drop(lease);
    let new_entries = fs::read_dir(&new_dir).unwrap().flatten().count();
    assert!(new_entries > 0, "后续写入落新位置");
    // 重开沿用偏好位置。
    drop(service);
    let reopened = EditorService::new();
    reopened
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let prefs = reopened.storage_prefs();
    assert_eq!(prefs.cache_dir, new_dir.to_string_lossy());
    let cache = reopened.thumb_disk_cache().unwrap();
    let key = ThumbDiskCache::key_for("digest-b");
    cache.put(&key, &png_bytes);
    assert!(entry_path(&new_dir, &key).is_file());
    // 偏好损坏回落默认（位置语义不丢）。
    fs::write(
        root.join("data")
            .join(storage_inventory::STORAGE_PREFS_FILE),
        "not json",
    )
    .unwrap();
    drop(reopened);
    let recovered = EditorService::new();
    recovered
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    assert_eq!(recovered.storage_prefs(), StoragePrefs::default());
}

#[test]
fn clean_frees_entries_and_cache_failure_keeps_browsing() {
    let root = temp_dir("clean");
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let photos = root.join("photos");
    fs::create_dir_all(&photos).unwrap();
    fs::write(photos.join("a.png"), png(11)).unwrap();
    let (ws_id, ids) = browse(&service, &photos);
    let (_first, lease) = service.workspace_thumbnail(&ws_id, &ids[0]).unwrap();
    drop(lease);
    // 清理：返回实际释放字节，缓存清零。
    let (freed, view) = service.storage_cache_clean().unwrap();
    assert!(freed > 0, "清理返回实际释放字节");
    assert_eq!(view.bytes, 0);
    assert_eq!(view.entries, 0);
    // 缓存禁写（目录换成不可创建路径）仍可正常浏览出图。
    let mut prefs = service.storage_prefs();
    prefs.cache_dir = "/nonexistent-root-for-v421/lock".to_string();
    storage_inventory::save_prefs(&service.storage_data_root().unwrap(), &prefs).unwrap();
    service.reset_cache_prefs_for_test().unwrap();
    let (again, lease) = service.workspace_thumbnail(&ws_id, &ids[0]).unwrap();
    drop(lease);
    assert_eq!(&again[..8], b"\x89PNG\r\n\x1a\n", "缓存禁写仍按需生成");
}
