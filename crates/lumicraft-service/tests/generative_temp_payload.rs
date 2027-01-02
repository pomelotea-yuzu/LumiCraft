//! V4-24/2.5 · 传输临时载荷收口的集成回归：
//! 工作目录与档库没有请求／响应／凭据遗留；备份不携带载荷；
//! 接库（重开）清理可核验属本应用且已无传输占用的异常退出遗留。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeOperation, GenerativeReply, GenerativeRequest,
    GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-temp-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn make_photo(root: &std::path::Path, name: &str, tint: u8) -> PathBuf {
    let path = root.join(name);
    let image = RgbaImage::from_fn(240, 160, |x, y| {
        image::Rgba([tint, (x * 2) as u8, (y * 2) as u8, 255])
    });
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(&path, cursor.into_inner()).unwrap();
    path
}

#[derive(Debug, Default)]
struct SilentTransport;

impl GenerativeTransport for SilentTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: vec![6, 6, 6],
            request_id: "req-temp".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, PathBuf, PathBuf) {
    let root = dir(tag);
    let photo = make_photo(&root, "photo.png", 70);
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(Arc::new(SilentTransport));
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&photo)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, photo)
}

fn staging_dir() -> PathBuf {
    std::env::temp_dir().join("lumicraft-generative-staging")
}

fn collect_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

#[test]
fn workspace_and_archive_carry_no_request_or_reply_payloads() {
    let (service, root, _photo) = setup("clean");
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: Some(lumicraft_core::RepairShape::Circle {
                center: lumicraft_core::GradientEnd { x: 120.0, y: 80.0 },
                radius: 18.0,
                feather: 0.2,
            }),
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(4),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    for _ in 0..600 {
        if service.generative_last_completed_attempt().unwrap() >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // 工作目录（档库、备份暂存、诊断）没有本应用传输载荷文件。
    let workspace = root.join("data").join("workspace");
    for file in collect_files(&root) {
        let name = file.to_string_lossy().to_string();
        assert!(
            !name.contains("lumicraft-gen-") && !name.contains("lumicraft-generative-result"),
            "工作目录不得遗留传输载荷: {name}"
        );
    }
    let _ = workspace;

    // 档库尝试记录表不含二进制载荷列（请求／响应只存在于专用暂存文件）。
    let archive_db = workspace.join("lumicraft.edits.sqlite3");
    let conn = rusqlite::Connection::open_with_flags(
        &archive_db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap();
    let columns: Vec<(String, String)> = {
        let mut statement = conn
            .prepare("PRAGMA table_info(generative_attempt)")
            .unwrap();
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })
            .unwrap();
        rows.filter_map(Result::ok).collect()
    };
    conn.close().unwrap();
    assert!(columns.len() >= 10, "尝试记录表应已建立");
    for (name, kind) in &columns {
        assert_ne!(
            kind.to_uppercase().split('(').next().unwrap_or(kind),
            "BLOB",
            "尝试记录列 {name} 不得承载二进制载荷"
        );
    }
    service.close_archive().unwrap();
}

#[test]
fn attach_sweeps_abandoned_payloads_and_keeps_fresh_foreign_files() {
    let staging = staging_dir();
    std::fs::create_dir_all(&staging).unwrap();
    let abandoned = staging.join("lumicraft-gen-987654-abandoned.body");
    let fresh = staging.join("lumicraft-gen-987655-fresh.reply");
    for path in [&abandoned, &fresh] {
        let _ = std::fs::remove_file(path);
        std::fs::write(path, b"stale-payload").unwrap();
    }
    // 把废弃文件时间回拨到时限之外（模拟异常退出后的遗留）。
    let _ = std::process::Command::new("/usr/bin/touch")
        .args(["-t", "202001010000", "-h"])
        .arg(&abandoned)
        .status();

    let root = dir("sweep");
    let photo = make_photo(&root, "photo.png", 90);
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(Arc::new(SilentTransport));
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&photo)).unwrap();

    assert!(
        !abandoned.exists(),
        "接库应清理可核验属本应用且超时限的遗留载荷"
    );
    assert!(fresh.exists(), "时限内的并行实例载荷保守保留");
    let _ = std::fs::remove_file(&fresh);
    service.close_archive().unwrap();
}
