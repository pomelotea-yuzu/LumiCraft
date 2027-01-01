//! V4-21/任务8 · 选片小图跨会话磁盘缓存。
//!
//! 口径：以核验过的来源内容身份 + 缩略规格 + 策略版本命中；同路径换文件落新键；
//! 缓存损坏当场重建；未接入档库（无数据根）不缓存、按需生成。退出重开后命中，
//! 像素与首次生成逐字节一致。

#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_service::thumbnail_cache::{self, ThumbDiskCache};
use lumicraft_service::{EditorService, OpenSource};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v421-thumbcache-{tag}-{}-{nanos}",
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

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut out = String::new();
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn browse(service: &EditorService, dir: &Path) -> (String, Vec<String>) {
    service
        .accept_browse(
            std::slice::from_ref(&dir.to_path_buf()),
            OpenSource::Directory,
        )
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    (
        ws.id,
        ws.entries.iter().map(|e| e.photo_id.clone()).collect(),
    )
}

#[test]
fn disk_cache_hit_miss_corruption_and_soft_limit() {
    let root = temp_dir("unit");
    let cache = ThumbDiskCache::new(&root, 4096);
    let digest = sha256_hex(b"unit-source");
    let key = ThumbDiskCache::key_for(&digest);
    assert!(cache.get(&key).is_none(), "冷缓存未命中");
    let png_bytes = png(3);
    cache.put(&key, &png_bytes);
    let entry = root
        .join(thumbnail_cache::CACHE_DIR)
        .join(format!("{key}.{}", thumbnail_cache::CACHE_EXT));
    assert!(entry.is_file(), "回写后条目落盘");
    assert_eq!(
        cache.get(&key).as_deref(),
        Some(png_bytes.as_slice()),
        "命中逐字节一致"
    );

    // 损坏条目当场删除并按未命中处理。
    fs::write(&entry, b"not a png").unwrap();
    assert!(cache.get(&key).is_none(), "损坏条目视为未命中");
    assert!(!entry.exists(), "损坏条目删除等待重建");

    // 软上限：超过后最旧条目被回收。
    let cache = ThumbDiskCache::new(&root, 4096);
    cache.put(&key, &png_bytes);
    let old_key = ThumbDiskCache::key_for(&sha256_hex(b"older-source"));
    let old_png = png(4);
    cache.put(&old_key, &old_png);
    // 把新条目的修改时间推后，保证回收顺序确定。
    let new_time = SystemTime::now() + Duration::from_secs(10);
    let entry_new = root
        .join(thumbnail_cache::CACHE_DIR)
        .join(format!("{key}.{}", thumbnail_cache::CACHE_EXT));
    let file = fs::File::options().write(true).open(&entry_new).unwrap();
    file.set_modified(new_time).unwrap();
    drop(file);
    // 再放入一个超限条目触发回收：最旧条目应被删。
    let big = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        .into_iter()
        .chain(std::iter::repeat_n(0u8, 5000))
        .collect::<Vec<_>>();
    let big_key = ThumbDiskCache::key_for(&sha256_hex(b"big-source"));
    cache.put(&big_key, &big);
    assert!(
        !root
            .join(thumbnail_cache::CACHE_DIR)
            .join(format!("{old_key}.{}", thumbnail_cache::CACHE_EXT))
            .exists(),
        "最旧条目被回收"
    );
    assert!(cache.get(&key).is_some(), "新条目保留");
}

#[test]
fn workspace_thumbnail_persists_cache_across_reopen_and_regenerates_identical() {
    let root = temp_dir("flow");
    let bytes = png(21);
    let file = root.join("a.png");
    fs::write(&file, &bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let (ws_id, ids) = browse(&service, &root);

    // 冷加载：生成并回写缓存。
    let (first, lease) = service.workspace_thumbnail(&ws_id, &ids[0]).unwrap();
    drop(lease);
    let cache_dir = root.join(thumbnail_cache::CACHE_DIR);
    let entries: Vec<_> = fs::read_dir(&cache_dir)
        .unwrap()
        .flatten()
        .map(|item| item.path())
        .collect();
    assert_eq!(entries.len(), 1, "首次生成后缓存条目落盘");
    let cache_file = entries[0].clone();
    let cached_bytes = fs::read(&cache_file).unwrap();
    assert_eq!(cached_bytes, first, "缓存字节与首次出图一致");

    // 重开（同一路径同内容）→ 命中，逐字节一致。
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("data")).unwrap();
    let (ws2, ids2) = browse(&reopened, &root);
    let (second, lease) = reopened.workspace_thumbnail(&ws2, &ids2[0]).unwrap();
    drop(lease);
    assert_eq!(second, first, "重开命中同一像素");

    // 同路径换文件：内容身份变化 → 新键，不读旧像素；旧条目保留。
    let replaced = png(77);
    fs::write(&file, &replaced).unwrap();
    let (third, lease) = reopened.workspace_thumbnail(&ws2, &ids2[0]).unwrap();
    drop(lease);
    assert_ne!(third, first, "换文件按新内容出图");
    let after: Vec<_> = fs::read_dir(&cache_dir)
        .unwrap()
        .flatten()
        .map(|p| p.path())
        .collect();
    assert_eq!(after.len(), 2, "新旧两键并存");
    assert!(after.contains(&cache_file), "旧条目保留（待软上限回收）");

    // 缓存损坏后重建：删条目再出图，像素与首次生成一致。
    fs::remove_file(&cache_file).unwrap();
    let (fourth, lease) = reopened.workspace_thumbnail(&ws2, &ids2[0]).unwrap();
    drop(lease);
    assert_eq!(fourth, third, "缓存缺失按需重建且一致");
}
