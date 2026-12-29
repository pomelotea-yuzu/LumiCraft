//! V4-12/10–11 · 工作图与导出目标曝光/色域诊断、目标统计与只读取样。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "合成图逐像素阈值与诊断位置是判据"
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::WorkingImage;
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, HdrOutput, OutputColor};
use lumicraft_service::batch_export::OutputSize;
use lumicraft_service::diagnostics::{
    DIAGNOSTIC_TOLERANCE, DiagnosticSelection, MASK_GAMUT, MASK_HIGHLIGHT, MASK_SHADOW,
    diagnose_export_target, diagnose_work_image, target_sample, target_stats,
};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_preflight::PreviewView;
use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn row_image(pixels: &[[f32; 4]]) -> WorkingImage {
    let mut image = WorkingImage::zeros(u32::try_from(pixels.len()).unwrap(), 1).unwrap();
    for (x, px) in pixels.iter().enumerate() {
        assert!(image.set_pixel(u32::try_from(x).unwrap(), 0, *px));
    }
    image
}

fn selection() -> DiagnosticSelection {
    DiagnosticSelection {
        exposure: true,
        gamut: true,
    }
}

#[test]
fn work_diagnostics_cover_black_white_superwhite_gamut_overlap_and_alpha() {
    let image = row_image(&[
        [0.0, 0.0, 0.0, 1.0], // 0 纯黑：接近裁切
        [1.0, 1.0, 1.0, 1.0], // 1 纯白：接近裁切
        [
            1.0 + DIAGNOSTIC_TOLERANCE * 0.5,
            1.0 + DIAGNOSTIC_TOLERANCE * 0.5,
            1.0,
            1.0,
        ], // 2 近白溢出
        [
            1.0 + DIAGNOSTIC_TOLERANCE * 2.0,
            1.0 + DIAGNOSTIC_TOLERANCE * 2.0,
            1.0,
            1.0,
        ], // 3 高光
        [1.5, 1.5, 1.5, 1.0], // 4 中性超白：只高光不色域
        [1.1, 0.1, 0.1, 1.0], // 5 颜色越界：只色域
        [3.0, 2.0, 0.2, 1.0], // 6 双警示重叠
        [5.0, 5.0, 5.0, 0.0], // 7 全透明：忽略
        [-1.0, 0.5, 0.5, 0.5], // 8 半透明负通道：保留透明 -> 色域
        [0.5, 0.5, 0.5, 0.5], // 9 普通半透明
    ]);
    let keep = diagnose_work_image(&image, selection(), Background::KeepAlpha);
    assert_eq!(keep.stats.width, 10);
    assert_eq!(keep.stats.scope, "work");
    assert_eq!(keep.stats.valid, 8.0, "全透明不计，半透明按有效 alpha 计权");
    assert_eq!(keep.pixel(0, 0), MASK_SHADOW, "接近纯黑标暗部");
    assert_eq!(keep.pixel(1, 0), MASK_HIGHLIGHT, "接近纯白标高光");
    assert_eq!(keep.pixel(2, 0), MASK_HIGHLIGHT, "近白溢出标高光");
    assert_eq!(keep.pixel(3, 0), MASK_HIGHLIGHT);
    assert_eq!(keep.pixel(4, 0), MASK_HIGHLIGHT, "中性超白只标高光");
    assert_eq!(keep.pixel(5, 0), MASK_GAMUT);
    assert_eq!(keep.pixel(6, 0), MASK_HIGHLIGHT | MASK_GAMUT);
    assert_eq!(keep.pixel(7, 0), 0);
    assert_eq!(keep.pixel(8, 0), MASK_GAMUT);
    assert_eq!(keep.stats.highlight, 5.0);
    assert_eq!(keep.stats.shadow, 1.0);
    assert_eq!(keep.stats.gamut, 2.5);
    assert_eq!(keep.stats.overlap, 1.0);

    // 白底：半透明负通道按线性白合成后不再越界；透明仍忽略。
    let white = diagnose_work_image(&image, selection(), Background::LinearWhite);
    assert_eq!(white.pixel(8, 0), 0, "铺底后可见贡献落在范围内");
    assert_eq!(white.stats.valid, 8.0);
    assert_eq!(white.stats.gamut, 2.0);
}

#[test]
fn work_diagnostics_flag_near_clipping_inside_range() {
    let near_white = lumicraft_core::srgb_decode(0.995);
    let mid = lumicraft_core::srgb_decode(0.5);
    let near_black = lumicraft_core::srgb_decode(0.005);
    let image = row_image(&[
        [near_white, near_white, near_white, 1.0],
        [mid, mid, mid, 1.0],
        [near_black, near_black, near_black, 1.0],
        [0.995 * 1.3, 0.995, 0.995, 1.0],
    ]);
    let mask = diagnose_work_image(&image, selection(), Background::KeepAlpha);
    assert_eq!(mask.pixel(0, 0), MASK_HIGHLIGHT, "未超 1 的近白也标高光");
    assert_eq!(mask.pixel(1, 0), 0, "中间调不警示");
    assert_eq!(mask.pixel(2, 0), MASK_SHADOW, "未低于 0 的近黑也标暗部");
    assert_eq!(
        mask.pixel(3, 0),
        MASK_HIGHLIGHT | MASK_GAMUT,
        "近白单通道越界标重叠"
    );
    assert_eq!(mask.stats.highlight, 2.0);
    assert_eq!(mask.stats.shadow, 1.0);
    assert_eq!(mask.stats.gamut, 1.0);
    assert_eq!(mask.stats.overlap, 1.0);
}

#[test]
fn export_target_diagnostics_distinguish_sdr_p3_and_pq_thresholds() {
    let image = row_image(&[
        [0.0, 0.0, 0.0, 1.0],  // 0 黑
        [1.0, 1.0, 1.0, 1.0],  // 1 白（SDR 上界/参考白）
        [1.5, 1.5, 1.5, 1.0],  // 2 中性超白：SDR 高光，PQ 有效高光
        [1.1, 0.1, 0.1, 1.0],  // 3 sRGB 越界、Display P3 内
        [3.0, 2.0, 0.2, 1.0],  // 4 双警示重叠
        [-0.5, 0.0, 0.0, 1.0], // 5 暗部负通道：暗部 + 色域重叠
        [5.5, 5.5, 5.5, 1.0],  // 6 超 PQ 编码上界
        [8.0, 8.0, 8.0, 0.5],  // 7 半透明：保留透明超 PQ；白底合成 4.5 不超
        [0.0, 0.8, -0.2, 1.0], // 8 BT.2020 负通道：PQ 色域
        [6.0, 5.5, -2.0, 1.0], // 9 PQ 双警示重叠
        [9.0, 9.0, 9.0, 0.0],  // 10 全透明忽略
    ]);

    let sdr = diagnose_export_target(
        &image,
        None,
        OutputColor::Srgb,
        Background::KeepAlpha,
        selection(),
        None,
    );
    assert_eq!(sdr.pixel(0, 0), 0);
    assert_eq!(sdr.pixel(1, 0), 0);
    assert_eq!(sdr.pixel(2, 0), MASK_HIGHLIGHT);
    assert_eq!(sdr.pixel(3, 0), MASK_GAMUT);
    assert_eq!(sdr.pixel(4, 0), MASK_HIGHLIGHT | MASK_GAMUT);
    assert_eq!(sdr.pixel(5, 0), MASK_SHADOW | MASK_GAMUT);
    assert_eq!(sdr.pixel(6, 0), MASK_HIGHLIGHT, "SDR 上界之上为高光");
    assert_eq!(sdr.pixel(7, 0), MASK_HIGHLIGHT);
    assert_eq!(sdr.stats.valid, 9.5);
    assert_eq!(sdr.stats.highlight, 4.5);
    assert_eq!(sdr.stats.shadow, 1.0);
    assert_eq!(sdr.stats.gamut, 5.0);
    assert_eq!(sdr.stats.overlap, 3.0);

    // 目标切换：同一个 sRGB 越界颜色在 Display P3 目标内不再标色域。
    let p3 = diagnose_export_target(
        &image,
        None,
        OutputColor::DisplayP3,
        Background::KeepAlpha,
        selection(),
        None,
    );
    assert_eq!(p3.pixel(3, 0), 0, "sRGB 越界红在 Display P3 内");
    assert!(p3.stats.gamut < sdr.stats.gamut);
    assert_eq!(
        p3.stats.highlight, sdr.stats.highlight,
        "色域目标切换不改亮度阈值"
    );

    // PQ：编码上界 1000/203≈4.926；参考白与上界之间仍是有效高光。
    let pq_keep = diagnose_export_target(
        &image,
        Some(HdrOutput::Pq),
        OutputColor::Srgb,
        Background::KeepAlpha,
        selection(),
        None,
    );
    assert_eq!(pq_keep.stats.scope, "target");
    assert!((pq_keep.stats.ceiling - 1000.0 / 203.0).abs() < 0.001);
    assert_eq!(pq_keep.pixel(0, 0), 0);
    assert_eq!(pq_keep.pixel(1, 0), 0);
    assert_eq!(pq_keep.pixel(2, 0), 0, "PQ 参考白以上、上界以内不算超限");
    assert_eq!(
        pq_keep.pixel(6, 0),
        MASK_HIGHLIGHT,
        "超过 PQ 编码上界才标高光"
    );
    assert_eq!(pq_keep.pixel(7, 0), MASK_HIGHLIGHT);
    assert_eq!(pq_keep.pixel(8, 0), MASK_GAMUT, "BT.2020 负通道色域越界");
    assert_eq!(pq_keep.pixel(9, 0), MASK_HIGHLIGHT | MASK_GAMUT);

    // 白底合成：半透明 8.0 在白底上可见贡献为 4.5，低于 PQ 上界不再标高光。
    let pq_white = diagnose_export_target(
        &image,
        Some(HdrOutput::Pq),
        OutputColor::Srgb,
        Background::LinearWhite,
        selection(),
        None,
    );
    assert_eq!(pq_white.pixel(7, 0), 0, "白底可见贡献 4.5 在 PQ 上界内");

    // 局部区域只报告该区域（坐标/尺寸对应显示区域）。
    let region = diagnose_export_target(
        &image,
        Some(HdrOutput::Pq),
        OutputColor::Srgb,
        Background::KeepAlpha,
        selection(),
        Some([6, 0, 3, 1]),
    );
    assert_eq!((region.stats.width, region.stats.height), (3, 1));
    assert_eq!(region.pixel(0, 0), MASK_HIGHLIGHT);
    assert_eq!(region.pixel(2, 0), MASK_GAMUT);
}

#[test]
fn target_stats_and_readonly_sample_use_target_primaries_and_transfer() {
    let mut mapped = WorkingImage::zeros(2, 1).unwrap();
    assert!(mapped.set_pixel(0, 0, [0.5, 0.5, 0.5, 1.0]));
    assert!(mapped.set_pixel(1, 0, [4.0, 4.0, 4.0, 1.0]));
    let sdr = target_stats(
        &mapped,
        OutputFormat::Png,
        OutputColor::Srgb,
        Background::KeepAlpha,
    );
    assert_eq!(sdr.color_space, "sRGB");
    assert_eq!(sdr.transfer, "SDR");
    assert!(
        (sdr.code_mean[0]
            - f32::midpoint(
                lumicraft_core::srgb_encode(0.5),
                lumicraft_core::srgb_encode(4.0)
            ))
        .abs()
            < 1e-4
    );
    let sample = target_sample(
        &mapped,
        OutputFormat::Png,
        OutputColor::Srgb,
        Background::KeepAlpha,
        0,
        0,
    )
    .unwrap();
    assert_eq!(sample.x, 0);
    assert_eq!(sample.color_space, "sRGB");
    assert_eq!(sample.transfer, "SDR");
    assert!((sample.code[0] - lumicraft_core::srgb_encode(0.5)).abs() < 1e-6);
    assert!(sample.in_range);

    let pq = target_stats(
        &mapped,
        OutputFormat::Heif10,
        OutputColor::Srgb,
        Background::LinearWhite,
    );
    assert_eq!(pq.color_space, "BT.2020");
    assert_eq!(pq.transfer, "PQ");
    let pq_sample = target_sample(
        &mapped,
        OutputFormat::Heif10,
        OutputColor::Srgb,
        Background::LinearWhite,
        1,
        0,
    )
    .unwrap();
    assert_eq!(pq_sample.color_space, "BT.2020");
    assert_eq!(pq_sample.transfer, "PQ");
    assert!(
        pq_sample.code[0] > 0.5 && pq_sample.code[0] < 1.0,
        "PQ 编码 4.0 参考白单位落在扩展高光段"
    );
    assert!(pq_sample.in_range);
}

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v412-diag-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn rgba_png(pixels: &[[u8; 4]]) -> Vec<u8> {
    let width = u32::try_from(pixels.len()).unwrap();
    let mut img = RgbaImage::new(width, 1);
    for (x, px) in pixels.iter().enumerate() {
        img.put_pixel(u32::try_from(x).unwrap(), 0, image::Rgba(*px));
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn png_options(color: OutputColor, background: Background) -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth: ColorDepth::Eight,
            color,
            background,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

#[test]
fn export_preview_diagnostics_read_only_and_do_not_change_preview_or_files() {
    let dir = temp_dir("export");
    let source = dir.join("source.png");
    // 黑、白、中性超白（线性约 2.0 的 8 位码）、纯红、半透明黑、全透明。
    let pixels = [
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [188, 188, 188, 255],
        [255, 32, 32, 255],
        [0, 0, 0, 128],
        [255, 0, 255, 0],
    ];
    std::fs::write(&source, rgba_png(&pixels)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    service.open(&source).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.clone().unwrap();
    // +2EV 把线性白推到参考白之上，8 位 PNG 也能量出中性超白阈值。
    service
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    service.commit().unwrap();
    let revision = service.revision().unwrap();

    let options = png_options(OutputColor::Srgb, Background::KeepAlpha);
    let baseline = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &options,
            PreviewView::default(),
            None,
        )
        .unwrap();
    assert!(baseline.diagnostics.is_none());
    assert!(baseline.target_stats.is_none());
    assert!(baseline.sample.is_none());

    let diagnosed = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &options,
            PreviewView {
                diagnose_exposure: true,
                diagnose_gamut: true,
                sample: Some([3, 0]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(
        diagnosed.pixels, baseline.pixels,
        "开关诊断不得改变同规格预览像素"
    );
    let diagnostics = diagnosed.diagnostics.expect("应返回诊断位图");
    assert_eq!((diagnostics.stats.width, diagnostics.stats.height), (6, 1));
    assert_eq!(diagnostics.pixel(0, 0), 0, "黑在边界内");
    assert!(
        diagnostics.pixel(1, 0) & MASK_HIGHLIGHT != 0,
        "白经 +2EV 成为超白"
    );
    assert!(diagnostics.pixel(2, 0) & MASK_HIGHLIGHT != 0, "中性超白");
    assert!(
        diagnostics.pixel(3, 0) & MASK_GAMUT != 0,
        "饱和红越出 sRGB 参考色域"
    );
    assert_eq!(diagnostics.pixel(4, 0), 0, "半透明黑在白底外不越界");
    assert_eq!(diagnostics.pixel(5, 0), 0, "全透明忽略");
    let stats = diagnosed.target_stats.expect("目标统计");
    assert_eq!(stats.color_space, "sRGB");
    assert_eq!(stats.transfer, "SDR");
    let sample = diagnosed.sample.expect("只读取样");
    assert_eq!((sample.x, sample.y), (3, 0));
    assert_eq!(sample.color_space, "sRGB");
    assert_eq!(sample.transfer, "SDR");

    // Display P3 目标切换：同一饱和红在 P3 目标内，色域统计与目标空间名同步变化。
    let p3_options = png_options(OutputColor::DisplayP3, Background::KeepAlpha);
    let p3 = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &p3_options,
            PreviewView {
                diagnose_exposure: true,
                diagnose_gamut: true,
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(p3.target_stats.unwrap().color_space, "Display P3");
    assert!(p3.diagnostics.is_some());

    // 同规格实际文件：诊断开关不改变输出字节与色彩声明。
    let mut files = Vec::new();
    for (name, color) in [("a.png", OutputColor::Srgb), ("b.png", OutputColor::Srgb)] {
        let target = dir.join(name);
        let options = png_options(color, Background::KeepAlpha);
        let task = match service
            .submit_export(ExportSpec {
                snapshot: service.committed().unwrap(),
                format: OutputFormat::Png,
                target: target.clone(),
                encode: Some(options.encode),
            })
            .unwrap()
        {
            ExportStart::Accepted(task) => task,
            ExportStart::Busy => panic!("不该忙"),
        };
        service.run_export(task.id).unwrap();
        files.push(std::fs::read(target).unwrap());
    }
    assert_eq!(files[0], files[1], "同规格实际文件逐字节一致");
    assert!(
        files[0].windows(4).any(|w| w == b"sRGB"),
        "PNG 保留 sRGB 色彩标记"
    );
    let _ = service.flush_saves(Duration::from_secs(2));
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "需要 macOS Core Image 与 fixtures/v3-19/iso-staircase.jpg"]
fn pq_local_target_readout_is_identical_for_native_edr_and_sdr_simulation() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap()
        .join("fixtures/v3-19/iso-staircase.jpg");
    let dir = temp_dir("pq-readout");
    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    service.open(&path).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo = ws.current.unwrap();
    service.commit().unwrap();
    let revision = service.revision().unwrap();
    let options = OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Heif10,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::LinearWhite,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    };
    let base = PreviewView {
        diagnose_exposure: true,
        diagnose_gamut: true,
        sample: Some([45, 33]),
        ..PreviewView::default()
    };
    let native = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &options,
            PreviewView {
                edr_headroom: Some(1.4),
                ..base.clone()
            },
            None,
        )
        .unwrap();
    let simulated = service
        .preview_output_row(
            None,
            &photo,
            revision,
            OutputSize::Original,
            &options,
            base,
            None,
        )
        .unwrap();
    assert!(
        native.edr_pixels.is_some(),
        "原生 EDR 分支应保留目标读数前的扩展像素"
    );
    assert!(simulated.edr_pixels.is_none());
    assert_eq!(
        native.target_stats, simulated.target_stats,
        "PQ 目标统计在分流前取得，两种观看一致"
    );
    assert_eq!(native.sample, simulated.sample, "PQ 局部只读取样一致");
    let sample = native.sample.unwrap();
    assert_eq!(sample.color_space, "BT.2020");
    assert_eq!(sample.transfer, "PQ");
    assert_eq!(
        native.diagnostics.unwrap().mask,
        simulated.diagnostics.unwrap().mask
    );
    let _ = service.flush_saves(Duration::from_secs(2));
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
