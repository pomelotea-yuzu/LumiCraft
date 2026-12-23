//! V3-15/3.2 · 按人精修随版本写入、历史、备份恢复与对象保活。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::ptr_arg
)]

use std::time::Duration;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, GradientEnd, PortraitEntry, TextureParams};
use lumicraft_service::{EditorService, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v315-persist-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn png(path: &PathBuf) {
    let img = RgbaImage::from_fn(16, 16, |x, y| {
        image::Rgba([120 + x as u8, 90 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn cover_stroke() -> BrushStroke {
    BrushStroke {
        erase: false,
        radius: 512.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: 8.0, y: 8.0 }]],
    }
}

fn setup(root: &PathBuf) -> (EditorService, PathBuf) {
    let src = root.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    (service, src)
}

#[test]
fn portrait_segment_and_range_survive_flush_cold_reopen_and_undo() {
    let root = dir("persist");
    let (service, src) = setup(&root);

    let cover = service
        .paint_portrait_cover(&[cover_stroke()], false)
        .unwrap();
    let mut entry = PortraitEntry::new("e1".to_string(), "p1".to_string());
    entry.texture = TextureParams { smooth: 0.5 };
    let segment = lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry],
    };
    service.apply_portrait(Some(segment)).unwrap();
    service
        .bind_portrait_range("e1", "p1", &cover.object_id, false)
        .unwrap();

    let base_preview = service.export_preview(false).unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    service.close_archive().unwrap();
    drop(service);

    // 冷重开：文档段与范围对象都从档库恢复，绑定预览仍可解析。
    let reopened = EditorService::new();
    reopened
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    reopened.open_group(&[src]).unwrap();
    let restored = reopened.document().unwrap().portrait.clone().unwrap();
    assert_eq!(
        restored.find("e1").unwrap().skin_object_id.as_deref(),
        Some(cover.object_id.as_str())
    );
    let preview = reopened.export_preview(false).unwrap();
    assert_eq!(
        preview.rgba, base_preview.rgba,
        "重开后绑定预览应逐字节一致"
    );

    // 撤销最近一批（bind）后段仍在但已无皮肤范围绑定；再撤销一次移除段。
    reopened.undo().unwrap();
    reopened.undo().unwrap();
    let undone = reopened.document().unwrap();
    assert!(undone.portrait.is_none(), "撤销到建立段之前应移除按人段");
}

#[test]
fn backup_restore_carries_portrait_range_object_and_segment() {
    let root = dir("backup");
    let (service, src) = setup(&root);
    let cover = service
        .paint_portrait_cover(&[cover_stroke()], false)
        .unwrap();
    let mut entry = PortraitEntry::new("e1".to_string(), "p1".to_string());
    entry.texture = TextureParams { smooth: 0.5 };
    service
        .apply_portrait(Some(lumicraft_core::PortraitSegment {
            version: 1,
            entries: vec![entry],
        }))
        .unwrap();
    service
        .bind_portrait_range("e1", "p1", &cover.object_id, false)
        .unwrap();
    let base_preview = service.export_preview(false).unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));

    let dest = root.join("snapshot.lcbackup");
    service.backup_create(&dest).unwrap();
    assert!(dest.exists());
    service.close_archive().unwrap();
    drop(service);

    // 分叉现库：删掉范围对象，确认恢复后从备份带回。
    let db = lumicraft_service::archive::Archive::open(&root.join("data").join("workspace"))
        .unwrap()
        .db_path()
        .to_path_buf();
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "DELETE FROM range_object WHERE object_id = ?1",
            rusqlite::params![cover.object_id],
        )
        .unwrap();
    }
    // 用第一份备份恢复到新库（目标必须在 app data 目录之外）。
    let restored_ws = dir("restored").join("workspace");
    let fresh = EditorService::new();
    let cand = fresh.backup_precheck(&dest, &restored_ws).unwrap();
    fresh
        .backup_restore(&cand.ticket, &cand.digest, &restored_ws)
        .unwrap();

    let service3 = EditorService::new();
    service3.attach_archive(&restored_ws).unwrap();
    service3.open_group(&[src]).unwrap();
    let seg = service3.document().unwrap().portrait.clone().unwrap();
    assert_eq!(
        seg.find("e1").unwrap().skin_object_id.as_deref(),
        Some(cover.object_id.as_str())
    );
    let preview = service3.export_preview(false).unwrap();
    assert_eq!(preview.rgba, base_preview.rgba, "备份恢复后绑定预览应一致");
}

#[test]
fn failed_bind_keeps_prior_confirmed_revision() {
    let root = dir("failed");
    let (service, _) = setup(&root);
    let cover = service
        .paint_portrait_cover(&[cover_stroke()], false)
        .unwrap();
    let mut entry = PortraitEntry::new("e1".to_string(), "p1".to_string());
    entry.texture = TextureParams { smooth: 0.5 };
    service
        .apply_portrait(Some(lumicraft_core::PortraitSegment {
            version: 1,
            entries: vec![entry],
        }))
        .unwrap();
    let before = service.document().unwrap();
    // 绑定不存在的对象：失败，确认修订不变。
    assert!(
        service
            .bind_portrait_range("e1", "p1", "missing-object", false)
            .is_err()
    );
    assert_eq!(
        service.document().unwrap(),
        before,
        "失败写入不改变已确认修订"
    );
    let _ = cover;
}
