//! FIX10 · 任务20：缩略图复用核验输入与真实预算租约。工作区、最近工作与组图预览
//! 都只读取同一份核验字节，租约随返回/释放对应归零。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "缩略图读取与身份错误场景逐项展开断言"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_service::archive::PhotoSetLayout;
use lumicraft_service::photo_set_flow::PhotoSetPreviewReq;
use lumicraft_service::{EditorService, OpenSource};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix10-thumb-{tag}-{nanos}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(16, 12, |x, y| {
        image::Rgb([
            seed.wrapping_add(u8::try_from(x % 251).unwrap_or(0)),
            seed.wrapping_mul(3)
                .wrapping_add(u8::try_from(y % 241).unwrap_or(0)),
            seed.wrapping_mul(5),
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(bytes);
    let mut out = String::new();
    for byte in hash.finalize() {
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
fn workspace_and_recent_thumbnails_reuse_verified_input_and_release_leases() {
    let root = temp_dir("workspace");
    let bytes = png(17);
    let file = root.join("a.png");
    std::fs::write(&file, &bytes).unwrap();
    let sha = sha256_hex(&bytes);
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let (ws_id, ids) = browse(&service, &root);
    assert_eq!(ids.len(), 1);

    let (thumb, lease) = service.workspace_thumbnail(&ws_id, &ids[0]).unwrap();
    assert_eq!(&thumb[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(lease.bytes(), u64::try_from(thumb.len()).unwrap());
    let snap = service.budget_snapshot();
    assert_eq!(snap.source, 0, "读取租约随缩略图完成归还");
    assert_eq!(snap.ipc_copy, lease.bytes());
    drop(lease);
    assert_eq!(service.budget_snapshot().ipc_copy, 0);

    // 最近工作：预期摘要一致才出图，错误/缺失给出既有稳定码；租约同样归还。
    // FIX11：最近工作封面改为 512px JPEG（工作区与组图预览仍为 PNG）。
    let (recent, lease) = service.recent_thumbnail(&file, Some(&sha)).unwrap();
    assert_eq!(&recent[..2], b"\xff\xd8");
    drop(lease);
    assert_eq!(service.budget_snapshot().source, 0);
    assert_eq!(service.budget_snapshot().ipc_copy, 0);
    let wrong = service
        .recent_thumbnail(&file, Some(&"0".repeat(64)))
        .unwrap_err();
    assert_eq!(
        wrong.stable_code(),
        "service.fault.source.identity_mismatch"
    );
    let missing = service
        .recent_thumbnail(&root.join("missing.png"), None)
        .unwrap_err();
    assert_eq!(missing.stable_code(), "io.open.not_found");

    let _ = service.flush_saves(Duration::from_secs(1));
    let _ = service.close_archive();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn photo_set_preview_keeps_missing_and_changed_source_semantics_after_single_read() {
    let root = temp_dir("photoset");
    let bytes = png(31);
    let file = root.join("a.png");
    std::fs::write(&file, &bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("data")).unwrap();
    let canonical = file.canonicalize().unwrap();
    let receipt = service
        .prepare_photo_set_file_candidates(&[canonical.to_string_lossy().to_string()])
        .unwrap();
    let sha = receipt["candidates"][0]["sha256"]
        .as_str()
        .unwrap()
        .to_string();
    let created = service
        .create_photo_set(
            "预览组",
            &PhotoSetLayout {
                per_page: 9,
                aspect_mode: "original".to_string(),
                target_ratio: "1:1".to_string(),
                preview_mode: "small_square".to_string(),
            },
            &[serde_json::json!({
                "memberId": "m1",
                "path": canonical.to_string_lossy(),
                "sha256": sha,
                "displayName": "a.png",
                "variantId": "",
            })],
        )
        .unwrap();
    let set_id = created["setId"].as_str().unwrap().to_string();
    let req = PhotoSetPreviewReq {
        set_id: Some(set_id),
        member_id: Some("m1".into()),
        ref_id: None,
        variant_id: Some(String::new()),
        expected_revision_token: None,
        max_edge: Some(96),
    };
    let (meta, thumb) = service.photo_set_preview_frame(&req).unwrap();
    assert_eq!(meta.source, "baseline");
    assert_eq!(&thumb[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        service.budget_snapshot().source,
        0,
        "源读取租约已随会话归还"
    );

    // 同名异内容：仍按源变化拒绝。
    std::fs::write(&file, png(99)).unwrap();
    let changed = service.photo_set_preview_frame(&req).unwrap_err();
    assert_eq!(
        changed.stable_code(),
        "service.stale.photo_set.source_mismatch"
    );

    // 缺件：仍按源缺失拒绝。
    std::fs::remove_file(&file).unwrap();
    let missing = service.photo_set_preview_frame(&req).unwrap_err();
    assert_eq!(
        missing.stable_code(),
        "service.fault.photo_set.source_missing"
    );

    let _ = service.flush_saves(Duration::from_secs(1));
    let _ = service.close_archive();
    let _ = std::fs::remove_dir_all(root);
}
