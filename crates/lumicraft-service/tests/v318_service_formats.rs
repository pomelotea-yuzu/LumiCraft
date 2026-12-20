//! V3-18 · 服务层六格式出片端到端。
//!
//! 从正式 `submit_export` / `run_export` 入口对同一已确认编辑生成六种格式成片，
//! 验证服务层确实接通了新增编码后端（不靠脚本或调试开关）。成片用独立容器签名与
//! image crate 解码核对；全格式预览与队列语义由各自测试覆盖。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_service_formats
//! ```

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    reason = "测试像素来自有界小循环，必然落在 u8 内"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn fixture_dir() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v318-formats-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn make_shot(dir: &Path) -> PathBuf {
    use image::{Rgba, RgbaImage};
    let mut img = RgbaImage::new(24, 16);
    for y in 0..16 {
        for x in 0..24 {
            img.put_pixel(
                x,
                y,
                Rgba([(x * 10 % 256) as u8, (y * 15 % 256) as u8, 128, 255]),
            );
        }
    }
    let path = dir.join("shot.png");
    img.save(&path).unwrap();
    path
}

fn service_with_edit(shot: &Path) -> EditorService {
    let service = EditorService::new();
    service.open(shot).expect("open");
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .expect("edit");
    service.commit().expect("commit");
    service
}

fn signature(path: &Path) -> Vec<u8> {
    let bytes = std::fs::read(path).expect("成片字节");
    bytes[..12.min(bytes.len())].to_vec()
}

#[test]
fn all_six_formats_export_from_service_entry() {
    let dir = fixture_dir();
    let shot = make_shot(&dir);
    let formats = [
        (OutputFormat::Png, "png"),
        (OutputFormat::Jpeg, "jpg"),
        (OutputFormat::Tiff, "tiff"),
        (OutputFormat::Heic, "heic"),
        (OutputFormat::Webp, "webp"),
        (OutputFormat::Avif, "avif"),
    ];
    for (format, ext) in formats {
        let service = service_with_edit(&shot);
        let snapshot = service.committed().expect("committed");
        let out = dir.join(format!("out.{ext}"));
        let start = service
            .submit_export(ExportSpec {
                snapshot,
                format,
                target: out.clone(),
                encode: None,
            })
            .expect("submit");
        let ExportStart::Accepted(task) = start else {
            panic!("{format:?} 应被接纳");
        };
        service
            .run_export(task.id)
            .unwrap_or_else(|e| panic!("{format:?} 出片失败: {e}"));
        let bytes = std::fs::read(&out).expect("成片存在");
        assert!(bytes.len() > 32, "{format:?} 成片不应为空");
        match format {
            OutputFormat::Png => assert_eq!(&signature(&out)[1..4], b"PNG"),
            OutputFormat::Jpeg => assert_eq!(&signature(&out)[0..2], &[0xFF, 0xD8]),
            OutputFormat::Tiff => {
                let s = &signature(&out)[0..2];
                assert!(s == b"II" || s == b"MM", "TIFF 头应小端或大端");
            }
            OutputFormat::Heic | OutputFormat::Avif | OutputFormat::Heif10 => {
                assert_eq!(&signature(&out)[4..8], b"ftyp", "ISO BMFF 容器签名");
            }
            OutputFormat::Webp => assert_eq!(&signature(&out)[0..4], b"RIFF"),
        }
    }
}

#[test]
fn exported_png_and_jpeg_decode_independently() {
    let dir = fixture_dir();
    let shot = make_shot(&dir);
    for (format, ext) in [(OutputFormat::Png, "png"), (OutputFormat::Jpeg, "jpg")] {
        let service = service_with_edit(&shot);
        let snapshot = service.committed().unwrap();
        let out = dir.join(format!("decode.{ext}"));
        let ExportStart::Accepted(task) = service
            .submit_export(ExportSpec {
                snapshot,
                format,
                target: out.clone(),
                encode: None,
            })
            .expect("submit")
        else {
            panic!("接纳失败")
        };
        service.run_export(task.id).expect("run");
        let img = image::open(&out).expect("独立解码");
        assert_eq!(img.width(), 24);
        assert_eq!(img.height(), 16);
    }
}
#[test]
fn single_export_honors_selected_p3_spec() {
    use lumicraft_io::{Background, ColorDepth, EncodeSpec, OutputColor};
    let dir = fixture_dir();
    let shot = make_shot(&dir);
    let service = service_with_edit(&shot);
    let snapshot = service.committed().unwrap();
    let out = dir.join("p3.png");
    let spec = EncodeSpec {
        format: OutputFormat::Png.encode_format(),
        depth: ColorDepth::Eight,
        color: OutputColor::DisplayP3,
        background: Background::LinearWhite,
        quality: 90,
        compression: 6,
    };
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: out.clone(),
            encode: Some(spec),
        })
        .expect("submit")
    else {
        panic!("接纳失败")
    };
    service.run_export(task.id).expect("run");
    let bytes = std::fs::read(&out).expect("成片");
    assert!(
        bytes.windows(4).any(|w| w == b"iCCP"),
        "P3 成片应带 iCCP 色彩声明"
    );
    assert!(
        !bytes.windows(4).any(|w| w == b"sRGB"),
        "P3 成片不应再写 sRGB 块"
    );
}
