//! V3-09 T4：LUT 输入解释与失联恢复的端到端验证。
//! 用代码生成的合成表，不依赖外部资源。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::manual_assert,
    reason = "合成 LUT 夹具按整数网格生成，索引转 f32/u8 是表构造惯例"
)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    LOCAL_LUT_INTERPRETATION, LUT_INTERPRETATION_P3_SRGB, LUT_INTERPRETATION_SRGB_LINEAR,
    LocalLutRef, interpretation_label, is_supported_interpretation,
};
use lumicraft_service::{EditorService, LutImport};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v309-lut-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn cube_text(size: u32) -> String {
    let mut out = String::from("# synthetic\nLUT_3D_SIZE 2\n");
    let last = (size - 1) as f32;
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let _ = writeln!(
                    out,
                    "{:.9} {:.9} {:.9}",
                    r as f32 / last,
                    g as f32 / last,
                    b as f32 / last
                );
            }
        }
    }
    out
}

fn source() -> PathBuf {
    let dir = dir("source");
    let path = dir.join("sample.png");
    let mut bytes = Vec::new();
    {
        use image::{DynamicImage, ImageFormat, RgbaImage};
        let image = RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([20 + x as u8 * 6, 30 + y as u8 * 8, 40 + x as u8, 255])
        });
        DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

fn import(service: &EditorService, dir: &Path, name: &str) -> LutImport {
    let path = dir.join(format!("{name}.cube"));
    fs::write(&path, cube_text(2)).unwrap();
    service.lut_library().unwrap().import(&path, name).unwrap()
}

#[test]
fn three_interpretations_are_distinct_and_labelled() {
    let all = [
        LOCAL_LUT_INTERPRETATION,
        LUT_INTERPRETATION_SRGB_LINEAR,
        LUT_INTERPRETATION_P3_SRGB,
    ];
    for interp in all {
        assert!(is_supported_interpretation(interp));
        assert_ne!(interpretation_label(interp), "");
        // 引用校验接受新解释。
        let digest = "a".repeat(64);
        assert!(LocalLutRef::new(&digest, interp, 80).is_ok());
    }
    assert!(!is_supported_interpretation("style.lut.unknown.v1"));
}

#[test]
fn cold_open_with_missing_lut_enters_recovery_then_rebind() {
    let data = dir("recovery");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let imported = import(&service, &data, "recover-look");
    let photo = source();

    service.open(&photo).unwrap();
    // 应用 LUT 到确认文档（直接走试用→应用）。
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        80,
    )
    .unwrap();
    let start = service
        .lut_trial_begin(1, 1, 0, &reference, None, None, None, false)
        .unwrap();
    service
        .lut_trial_apply(1, start.token, 1, None, None, None)
        .unwrap();
    assert!(service.document().unwrap().local_lut.is_some());

    // 关闭档库释放锁，供新实例重开。
    service.close_archive().unwrap();

    // 移走管理对象（模拟失联）。
    let lut_dir = data.join("local-luts");
    let moved = dir("lut-moved");
    fs::rename(&lut_dir, moved.join("local-luts")).unwrap();

    // 冷开：原确认文档仍带 LUT 引用，但对象失联 → 进入恢复态而非失败。
    let reopened = EditorService::new();
    reopened.attach_archive(&data).unwrap();
    reopened.open(&photo).unwrap();
    assert!(
        reopened.is_lut_recovery(),
        "失联应以恢复态打开，不应拒绝冷开"
    );
    // 确认文档与引用原样保留（不冒充无 LUT 的准确成片）。
    assert!(reopened.document().unwrap().local_lut.is_some());

    // 误选其它表：摘要不符，必须拒绝、保留原引用与恢复态。
    let wrong = dir("wrong-lut");
    let wrong_path = wrong.join("wrong.cube");
    fs::write(&wrong_path, cube_text_with_boost(2)).unwrap();
    assert!(reopened.reconnect_lut_from_path(&wrong_path).is_err());
    assert!(reopened.is_lut_recovery());
    assert!(reopened.document().unwrap().local_lut.is_some());

    // 重连相同内容：按文档摘要核对后接回（即使索引缺失也重建），清除恢复态。
    // 移走的是管理对象，源 cube 文件仍在 data 目录，按它重连。
    let source_cube = data.join("recover-look.cube");
    let reimported = reopened.reconnect_lut_from_path(&source_cube).unwrap();
    assert_eq!(
        reimported.asset.content_sha256,
        imported.asset.content_sha256
    );
    assert!(!reopened.is_lut_recovery());
}

fn cube_text_with_boost(size: u32) -> String {
    let mut out = String::from("# synthetic boosted\nLUT_3D_SIZE 2\n");
    let last = (size - 1) as f32;
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let _ = writeln!(
                    out,
                    "{:.9} {:.9} {:.9}",
                    (r as f32 / last * 0.9).min(1.0),
                    g as f32 / last,
                    b as f32 / last
                );
            }
        }
    }
    out
}
