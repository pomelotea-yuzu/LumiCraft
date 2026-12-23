//! V3-15/3.3 · 逐人精修与肤色保护进入单张与冻结队列出片，接纳后改参数仍按冻结解释。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::ptr_arg,
    clippy::implicit_clone,
    clippy::match_wildcard_for_single_variants,
    clippy::manual_let_else
)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, GradientEnd, PortraitEntry, TextureParams};
use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v315-export-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn png() -> Vec<u8> {
    let img = RgbaImage::from_fn(32, 16, |x, y| {
        image::Rgba([180 + x as u8 / 2, 60 + y as u8 / 2, 40, 255])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn service(root: &Path) -> (EditorService, PathBuf) {
    let src = root.join("photo.png");
    fs::write(&src, png()).unwrap();
    let s = EditorService::new();
    s.attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    s.open_group(std::slice::from_ref(&src)).unwrap();
    (s, src)
}

fn full_stroke() -> BrushStroke {
    BrushStroke {
        erase: false,
        radius: 512.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: 16.0, y: 8.0 }]],
    }
}

fn bind_portrait(s: &EditorService, smooth: f32) {
    let cover = s.paint_portrait_cover(&[full_stroke()], false).unwrap();
    let mut entry = PortraitEntry::new("e1".to_string(), "p1".to_string());
    entry.texture = TextureParams { smooth };
    s.apply_portrait(Some(lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry],
    }))
    .unwrap();
    s.bind_portrait_range("e1", "p1", &cover.object_id, false)
        .unwrap();
}

fn export_png(s: &EditorService, target: &Path) -> u64 {
    let snapshot = s.committed().unwrap();
    let start = s
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .expect("导出应被接纳");
    let ExportStart::Accepted(task) = start else {
        panic!("导出应被接纳")
    };
    let id = task.id;
    s.run_export(id).expect("导出应成功");
    id
}

#[test]
fn portrait_reaches_single_export_with_stable_plan() {
    let root = dir("single");
    let (s, _) = service(&root);
    s.commit().unwrap();
    bind_portrait(&s, 0.9);
    s.commit().unwrap();
    let target = root.join("out.png");
    export_png(&s, &target);
    assert!(fs::metadata(&target).unwrap().len() > 0, "成片应非空");
}

#[test]
fn missing_portrait_range_blocks_export_fail_closed() {
    let root = dir("missing");
    let (s, _) = service(&root);
    s.commit().unwrap();
    // 生效条目但无皮肤范围：接纳必须失败，不静默跳过精修出片。
    let mut entry = PortraitEntry::new("e1".to_string(), "p1".to_string());
    entry.texture = TextureParams { smooth: 0.9 };
    s.apply_portrait(Some(lumicraft_core::PortraitSegment {
        version: 1,
        entries: vec![entry],
    }))
    .unwrap();
    s.commit().unwrap();
    let target = root.join("bad.png");
    let start = s.submit_export(ExportSpec {
        snapshot: s.committed().unwrap(),
        format: OutputFormat::Png,
        target: target.to_path_buf(),
        encode: None,
    });
    assert!(start.is_err(), "缺逐人范围对象必须阻止出片");
    assert!(!target.exists(), "不得产出降级成片");
}
