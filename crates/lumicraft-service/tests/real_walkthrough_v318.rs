//! V3-18 · 真实素材服务层走查：从正式入口用真实 JPEG/RAW 生成六种格式并独立验真。
//!
//! 用仓库登记的真实样片（datasets/proto-photos），不入库成片。覆盖：
//! - 真实 JPEG：六格式出片 + 容器签名 + 独立解码尺寸；
//! - 真实 RAW：至少 JPEG/PNG/TIFF 三格式，确认显影后出片可用。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_real_walkthrough -- --ignored --nocapture
//! ```

#![allow(clippy::unwrap_used)]

use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(PathBuf::from)
        .expect("repo root")
}

fn out_dir() -> PathBuf {
    let root = repo_root().join("artifacts/v3-18-verification/real");
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn open_and_edit(shot: &Path) -> EditorService {
    let s = EditorService::new();
    s.open(shot)
        .unwrap_or_else(|e| panic!("打开 {}: {e}", shot.display()));
    s.set_param("tone.contrast", ParamValue::F32(0.15))
        .expect("edit");
    s.commit().expect("commit");
    s
}

fn export_one(service: &EditorService, format: OutputFormat, out: &Path) {
    let snapshot = service.committed().expect("committed");
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot,
            format,
            target: out.to_path_buf(),
            encode: None,
        })
        .expect("submit")
    else {
        panic!("接纳失败")
    };
    service
        .run_export(task.id)
        .unwrap_or_else(|e| panic!("{format:?} 出片失败: {e}"));
}

fn verify_container(path: &Path, format: OutputFormat) {
    let bytes = std::fs::read(path).expect("读成片");
    assert!(bytes.len() > 64, "成片不应为空: {}", path.display());
    let sig = |n: usize| &bytes[..n.min(bytes.len())];
    match format {
        OutputFormat::Png => assert_eq!(&sig(4)[1..4], b"PNG"),
        OutputFormat::Jpeg => assert_eq!(&sig(2)[0..2], &[0xFF, 0xD8]),
        OutputFormat::Tiff => assert!(sig(2) == b"II" || sig(2) == b"MM"),
        OutputFormat::Heic | OutputFormat::Avif | OutputFormat::Heif10 => {
            assert_eq!(&sig(8)[4..8], b"ftyp");
        }
        OutputFormat::Webp => assert_eq!(&sig(4)[0..4], b"RIFF"),
    }
    // 独立解码（image crate 对六种格式中 JPEG/PNG/TIFF/WebP 均可解；HEIC/AVIF 用容器签名）。
    // WebP 的独立解码由 IO 层 v318_webp_e2e 用 webp crate + PIL 验证；
    // 这里只核对容器签名（service 的 dev-deps 未启用 image 的 webp feature）。
    if matches!(
        format,
        OutputFormat::Png | OutputFormat::Jpeg | OutputFormat::Tiff
    ) {
        let img = image::open(path).unwrap_or_else(|e| panic!("独立解码 {}: {e}", path.display()));
        assert!(img.width() > 0 && img.height() > 0);
        println!(
            "  {} 独立解码 {}×{}",
            format.as_str(),
            img.width(),
            img.height()
        );
    }
}

#[test]
#[ignore = "真实素材走查：从 datasets 固定样片生成成片到 artifacts，不入库"]
fn real_jpeg_six_formats() {
    let shot = repo_root().join("datasets/proto-photos/DSC_0055.JPG");
    assert!(shot.exists(), "真实 JPEG 样片缺失");
    let dir = out_dir().join("jpeg");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let service = open_and_edit(&shot);
    for format in [
        OutputFormat::Png,
        OutputFormat::Jpeg,
        OutputFormat::Tiff,
        OutputFormat::Heic,
        OutputFormat::Webp,
        OutputFormat::Avif,
    ] {
        let out = dir.join(format!("out.{}", format.extension()));
        export_one(&service, format, &out);
        verify_container(&out, format);
        println!("真实 JPEG → {} 通过: {}", format.as_str(), out.display());
    }
}

#[test]
#[ignore = "真实 RAW 走查：显影后出片，慢路径"]
fn real_raw_three_formats() {
    let shot = repo_root().join("datasets/proto-photos/_DSC3073.NEF");
    assert!(shot.exists(), "真实 RAW 样片缺失");
    let dir = out_dir().join("raw");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let service = open_and_edit(&shot);
    for format in [OutputFormat::Jpeg, OutputFormat::Png, OutputFormat::Tiff] {
        let out = dir.join(format!("out.{}", format.extension()));
        export_one(&service, format, &out);
        verify_container(&out, format);
        println!("真实 RAW → {} 通过: {}", format.as_str(), out.display());
    }
}
