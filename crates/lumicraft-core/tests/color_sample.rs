//! V4-14/11 · 按实际呈现帧取色：透明/留白拒绝、邻域混合、色块区分与 HDR 转换提示。

#![allow(clippy::unwrap_used)]

use lumicraft_core::sample_color;

fn frame(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [f32; 4]) -> Vec<f32> {
    let mut out = vec![0.0f32; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            out[i..i + 4].copy_from_slice(&pixel(x, y));
        }
    }
    out
}

#[test]
fn transparent_or_outside_points_return_none_without_canvas_color() {
    let data = frame(5, 5, |x, y| {
        if x == 2 && y == 2 {
            [0.0, 0.0, 0.0, 0.0] // 透明点
        } else {
            [0.9, 0.2, 0.1, 1.0] // 邻域有色
        }
    });
    assert_eq!(
        sample_color(&data, (5, 5), 2, 2, 1),
        None,
        "透明点不给邻域色或画布底色"
    );
    assert_eq!(
        sample_color(&data, (5, 5), 5, 2, 0),
        None,
        "留白/越界返回 None"
    );
    assert!(
        sample_color(&data, (5, 5), 1, 2, 1).is_some(),
        "有效照片点仍可混合邻域"
    );
}

#[test]
fn distinct_blocks_and_high_contrast_edges_sample_presented_frame() {
    let data = frame(8, 4, |x, _| {
        if x < 4 {
            [0.8, 0.1, 0.1, 1.0]
        } else {
            [0.1, 0.1, 0.8, 1.0]
        }
    });
    let red = sample_color(&data, (8, 4), 1, 2, 1).unwrap();
    let blue = sample_color(&data, (8, 4), 6, 2, 1).unwrap();
    assert!(red.r > red.b && blue.b > blue.r, "不同色块应给出不同色样");
    let edge = sample_color(&data, (8, 4), 3, 2, 1).unwrap();
    assert!(edge.r > 0 && edge.b > 0, "高反差边缘按邻域混合");

    // 透明邻域像素被剔除，不影响有效中心色样。
    let mixed = frame(5, 5, |x, y| {
        if (x, y) == (3, 2) {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [0.5, 0.5, 0.5, 1.0]
        }
    });
    let s = sample_color(&mixed, (5, 5), 2, 2, 1).unwrap();
    assert_eq!(
        [s.r, s.g, s.b],
        [188, 188, 188],
        "有效像素邻域混合跳过透明像素"
    );
}

#[test]
fn hdr_sample_marks_conversion_to_srgb() {
    let data = frame(3, 3, |_, _| [1.8, 1.6, 1.4, 1.0]);
    let s = sample_color(&data, (3, 3), 1, 1, 0).unwrap();
    assert!(s.converted);
    assert_eq!(s.space, "sRGB(HDR→SDR)");
}
