//! 端到端回归入口（任务 4.6，V11–13）。
//!
//! 对照的两端**不是**两个内部缓冲：一边是已发布文件被独立解码后的像素，
//! 另一边是 100% 裁片帧。编码丢通道、写错标签、导出后二次旋转都会在这里露出来。
//!
//! 真样片部分默认 `#[ignore]`（原片不入库）：
//!
//! ```bash
//! cargo test -p lumicraft-io --test pipeline_e2e -- --ignored --nocapture --test-threads=1
//! ```

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::float_cmp
)]

use std::path::{Path, PathBuf};

use lumicraft_io::regress::run_one;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("lumicraft-e2e-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// 造一张带 alpha、方位标记与**真平坦区**的 PNG。
///
/// - 背景是随 (x,y) 变化的渐变：任何翻转、转置、镜像都会让角/边对不上；
/// - 左上亮块与右下暗块是方位标记，用来独立确认"没有二次旋转"；
/// - 中央纯色平坦区给 V13 的有损门槛用（平坦区每通道 ≤5 码值）。
///   拿棋盘硬边缘当有损判据是错的——DCT 在硬边缘上必然过冲。
const FLAT: [u32; 4] = [28, 28, 44, 16]; // x0, y0, w, h
const FLAT_COLOR: [u8; 3] = [200, 30, 90];

fn synthetic_png(path: &Path, w: u32, h: u32) {
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let base = ((x * 3 + y * 5) % 200) as u8;
            let mut px = [base, 128u8, 255u8 - base, 255u8];
            // 右半边带半透明，用来盯 alpha 是否被悄悄丢掉
            if x >= w / 2 {
                px[3] = 128;
            }
            if x < 8 && y < 8 {
                px = [255, 255, 255, 255];
            }
            if x >= w - 8 && y >= h - 8 {
                px = [0, 0, 0, 255];
            }
            if FLAT[0] <= x && x < FLAT[0] + FLAT[2] && FLAT[1] <= y && y < FLAT[1] + FLAT[3] {
                px = [FLAT_COLOR[0], FLAT_COLOR[1], FLAT_COLOR[2], 255];
            }
            img.put_pixel(x, y, image::Rgba(px));
        }
    }
    img.save(path).unwrap();
}

/// 独立重读成品：平坦区每通道最大偏差，以及两个方位标记是否各自就位。
fn inspect_published(path: &Path) -> (u32, bool, bool) {
    let img = image::open(path).unwrap().to_rgb8();
    let mut worst = 0u32;
    for y in FLAT[1] + 6..FLAT[1] + FLAT[3] - 6 {
        for x in FLAT[0] + 6..FLAT[0] + FLAT[2] - 6 {
            let p = img.get_pixel(x, y).0;
            for c in 0..3 {
                worst = worst.max(u32::from(p[c]).abs_diff(u32::from(FLAT_COLOR[c])));
            }
        }
    }
    let bright = img.get_pixel(4, 4).0.iter().all(|v| *v > 235);
    let dark = img
        .get_pixel(img.width() - 5, img.height() - 5)
        .0
        .iter()
        .all(|v| *v < 25);
    (worst, bright, dark)
}

#[test]
fn png_closed_loop_is_lossless_and_carries_no_direction_tag() {
    let dir = tmp("png");
    let source = dir.join("input.png");
    synthetic_png(&source, 96, 72);
    let report = run_one(&source, &dir, 1.0, true).expect("闭环应成功");

    // 身份与阶段
    assert_ne!(report.imaging_id, String::new());
    assert_ne!(
        report.full_plan_id, report.region_plan_id,
        "不同目标必须有不同计划身份"
    );
    assert_eq!(
        report.stages,
        vec!["io.normalize", "working.linear_gain"],
        "普通图应当是规范化 + 恰好一次增益"
    );

    // 尺寸与几何
    assert_eq!(
        report.redecoded_size, report.effective_size,
        "成品尺寸被改了"
    );
    assert_eq!(report.anchors.len(), 9, "四角、四边中点与中心都要覆盖");
    for a in &report.anchors {
        assert_eq!(
            a.max_channel, 0,
            "{} 处成品与 100% 帧不一致：{a:?}",
            a.label
        );
    }
    assert_eq!(report.max_code_diff, 0, "PNG 端到端必须逐通道精确");
    assert!(report.alpha_exact, "alpha 必须逐位保留");

    // 标签
    assert_eq!(report.color_declaration, "Srgb", "成品必须自带 sRGB 声明");
    assert_eq!(
        report.orientation_tag, None,
        "成品不得带方向标签：像素已校正，再转一次就是二次旋转"
    );
    assert!(report.published.exists());
    assert!(report.published_bytes > 0);
    println!("{}", report.text());

    // 无临时残留：目录里只有输入与成片
    let leftovers = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".lumicraft-"))
        .count();
    assert_eq!(leftovers, 0, "闭环结束后仍有临时文件");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn jpeg_closed_loop_flattens_alpha_and_stays_within_the_lossy_gate() {
    let dir = tmp("jpeg");
    let source = dir.join("input.png");
    synthetic_png(&source, 96, 72);
    let report = run_one(&source, &dir, 0.0, false).expect("闭环应成功");
    assert!(report.alpha_exact, "展平后两端都应是 255");
    assert_eq!(report.redecoded_size, report.effective_size);
    // V13 有损门槛按**平坦区**判：每通道 ≤5 码值
    let (flat_worst, bright, dark) = inspect_published(&report.published);
    assert!(
        flat_worst <= 5,
        "平坦区偏差 {flat_worst} 码值，超过有损门槛"
    );
    // 方位标记各自就位 ⇒ 没有转置也没有二次旋转（尺寸相同时翻转只能靠方位判）
    assert!(bright && dark, "方位标记错位：亮块 {bright}，暗块 {dark}");
    assert_eq!(report.orientation_tag, None, "JPEG 也不得留下方向标签");
    println!("{}", report.text());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn republishing_the_same_target_is_refused_and_leaves_the_old_file() {
    // V18–20 的端到端一面：同一目标名重跑不得覆盖既有成片
    let dir = tmp("republish");
    let source = dir.join("input.png");
    synthetic_png(&source, 32, 32);
    let first = run_one(&source, &dir, 0.0, true).unwrap();
    let keep = std::fs::read(&first.published).unwrap();
    let second = run_one(&source, &dir, 0.0, true);
    let e = second.expect_err("同一目标名不该允许覆盖发布");
    assert_eq!(e.stage(), lumicraft_io::Stage::Publish);
    assert_eq!(e.code(), lumicraft_io::IoErrorCode::TargetExists);
    assert_eq!(
        std::fs::read(&first.published).unwrap(),
        keep,
        "旧成片被改写"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
#[ignore = "需要本机许可样片（不入库），由任务 4.6／7.1 执行并记录"]
fn real_samples_complete_the_same_closed_loop() {
    let root = repo_root();
    let out = tmp("real");
    let cases = [
        ("datasets/raw-samples/_DSC3505.NEF", "RAW 方向 1"),
        ("~/Pictures/精选/_DSC2916.NEF", "RAW 方向 6"),
        ("datasets/proto-photos/_DSC3505.JPG", "普通 JPEG"),
    ];
    for (rel, label) in cases {
        let path = if let Some(rest) = rel.strip_prefix("~/") {
            PathBuf::from(std::env::var("HOME").unwrap()).join(rest)
        } else {
            root.join(rel)
        };
        assert!(
            path.exists(),
            "{label} 的样片不在 {path:?}——该用例记 blocked，不当通过"
        );
        // 每例一个子目录：`_DSC3505.NEF` 与 `_DSC3505.JPG` 的主干名相同，
        // 写进同一个目录会撞上"不覆盖已有目标"这条正确行为
        let case_dir = out.join(label.replace(' ', "-"));
        std::fs::create_dir_all(&case_dir).unwrap();
        let report = run_one(&path, &case_dir, 0.0, true).expect("真样片闭环应成功");
        println!("### {label}\n{}", report.text());
        assert_eq!(
            report.redecoded_size, report.effective_size,
            "{label} 成品尺寸与源结论不符"
        );
        assert_eq!(
            report.max_code_diff, 0,
            "{label} 端到端出现 {} 码值偏差",
            report.max_code_diff
        );
        assert!(report.alpha_exact);
        assert_eq!(report.orientation_tag, None, "{label} 导出件带了方向标签");
        if label.starts_with("RAW") {
            assert_eq!(
                report.stages,
                vec!["raw.develop"],
                "{label} 不该有工作图增益"
            );
        }
    }
    std::fs::remove_dir_all(&out).ok();
}
