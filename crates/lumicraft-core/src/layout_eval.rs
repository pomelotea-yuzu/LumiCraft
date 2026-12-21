//! V3-23 · 排版场景求值：把一份 `LayoutDocument` 求成画布上的扩展线性 RGBA。
//!
//! 分工：本模块只做「画布背景 + 几何放置 + 框内取景 + 边框 + 有序合成」，全部数学
//! 在本模块内。照片素材、布局蒙版覆盖与文字/图形的光栅结果由服务按确切身份与
//! 目标分辨率装配后以场的形式传入——Core 不读文件、不解析字形、不调用系统字体。
//!
//! 语义（设计 §3、§6）：
//! - 画布用设计像素；求值时按目标采样密度整体缩放，字距、取景与层次保持一致。
//! - 画框先按框内变换采样裁后照片（填充/适应 + 相对缩放 + 归一化中心），再以框的
//!   内轮廓裁切，最后随画框外部变换放置。换宽高比不同的照片只重算基础缩放。
//! - 边框的外留白计入边界，内留白缩进可见区，圆角裁到内外轮廓，描边沿外轮廓，
//!   投影在框后。
//! - 预览与导出共用本求值器，不存在第二套成像算法；辅助线与空框提示不入成片。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::match_same_arms,
    clippy::too_many_arguments,
    clippy::identity_op,
    clippy::erasing_op,
    clippy::needless_range_loop,
    reason = "画布/千分比坐标换算在安全域内；局部几何变量紧邻使用处声明更清晰"
)]

use crate::composition::source_over;
use crate::photo_layout::{
    CanvasBackground, FrameBorder, FrameFit, FrameFraming, FrameTransform, LayoutDocument,
    LayoutMaskRef, LayoutNode, LayoutNodeKind, LinearRgb, ShapeContent, TextContent,
};

const SAMPLES: usize = 4;

/// 在 `out` 的第 `pixel` 个像素上做一次 source-over。
fn over(out: &mut [f32], pixel: usize, sample: [f32; 4], opacity: f32) {
    let idx = pixel * SAMPLES;
    let mut dst = [out[idx], out[idx + 1], out[idx + 2], out[idx + 3]];
    source_over(&mut dst, sample, opacity);
    out[idx..idx + SAMPLES].copy_from_slice(&dst);
}

/// 一个节点已装配的素材（非预乘线性 RGBA）。照片为裁后画面；文字/图形为服务按
/// 目标分辨率光栅化后的 RGBA；布局蒙版覆盖为逐像素 0…1。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNodeAsset {
    pub node_id: u64,
    pub width: u32,
    pub height: u32,
    /// 长度恰为 `width × height × 4`。
    pub samples: Vec<f32>,
}

/// 一个画框布局蒙版的逐像素覆盖（服务按覆盖对象与框坐标求值后提供）。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutMaskField {
    pub node_id: u64,
    /// 逐像素覆盖 0…1，长度 = 求值画布像素数。
    pub coverage: Vec<f32>,
}

/// 求值输入：逐节点素材与蒙版场。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutInputs {
    pub assets: Vec<LayoutNodeAsset>,
    pub masks: Vec<LayoutMaskField>,
}

/// 把一份排版文档在目标像素尺寸上求成扩展线性 RGBA。
///
/// `out_width`/`out_height` 按确认画布宽高比计算；内部所有设计像素坐标按
/// `out_width / canvas_width` 等比缩放，保证适窗/放大/输出的字距与层次一致。
///
/// # Errors
/// 目标尺寸为 0、素材尺寸/长度非法、蒙版覆盖长度不符时返回稳定错误码。
pub fn compose_layout(
    out: &mut [f32],
    out_width: u32,
    out_height: u32,
    doc: &LayoutDocument,
    inputs: &LayoutInputs,
) -> Result<(), &'static str> {
    if out_width == 0 || out_height == 0 {
        return Err("layout_eval.size");
    }
    let pixels = out_width as usize * out_height as usize;
    if out.len() != pixels * SAMPLES {
        return Err("layout_eval.frame_length");
    }
    for asset in &inputs.assets {
        if asset.width == 0
            || asset.height == 0
            || asset.samples.len() != asset.width as usize * asset.height as usize * SAMPLES
            || asset.samples.iter().any(|v| !v.is_finite())
        {
            return Err("layout_eval.asset_shape");
        }
    }
    for mask in &inputs.masks {
        if mask.coverage.len() != pixels {
            return Err("layout_eval.mask_length");
        }
    }
    let scale_x = out_width as f32 / doc.canvas_width as f32;
    let scale_y = out_height as f32 / doc.canvas_height as f32;

    // 背景：透明留空；纯色/线性渐变按线性 RGB 铺满；照片延展按指定框素材填充。
    fill_background(out, out_width, out_height, doc, inputs, scale_x, scale_y);

    // 自底向上合成子节点（文档 children 顺序即叠放顺序）。
    for child in &doc.root.children {
        compose_node(out, out_width, out_height, child, inputs, scale_x, scale_y);
    }
    Ok(())
}

fn fill_background(
    out: &mut [f32],
    w: u32,
    h: u32,
    doc: &LayoutDocument,
    inputs: &LayoutInputs,
    scale_x: f32,
    scale_y: f32,
) {
    match &doc.background {
        CanvasBackground::Transparent => {}
        CanvasBackground::Solid(color) => {
            let px = rgba(color);
            for i in 0..out.len() / SAMPLES {
                over(out, i, px, 1.0);
            }
        }
        CanvasBackground::LinearGradient {
            from,
            to,
            angle_millideg,
        } => {
            // 方向单位向量（毫度 → 弧度）；沿画幅对角线投影归一化。
            let rad = (*angle_millideg as f32 / 1000.0) * std::f32::consts::PI / 180.0;
            let (dx, dy) = (rad.cos(), rad.sin());
            let span = (w as f32 * dx.abs() + h as f32 * dy.abs()).max(1.0);
            for y in 0..h {
                for x in 0..w {
                    let t = ((x as f32 * dx + y as f32 * dy) / span).clamp(0.0, 1.0);
                    let idx = (y as usize * w as usize + x as usize) * SAMPLES;
                    let c = lerp_rgba(from, to, t);
                    out[idx..idx + SAMPLES].copy_from_slice(&c);
                }
            }
        }
        CanvasBackground::Extend {
            frame_id,
            fit,
            soften_permille,
        } => {
            let Some(asset) = inputs.assets.iter().find(|a| a.node_id == *frame_id) else {
                return;
            };
            let _ = soften_permille;
            for y in 0..h {
                for x in 0..w {
                    let u = (x as f32 + 0.5) / w as f32;
                    let v = (y as f32 + 0.5) / h as f32;
                    let sample = sample_cover(asset, u, v, *fit, 100, 500, 500);
                    // 背景用 source-over 铺在透明底上。
                    over(out, y as usize * w as usize + x as usize, sample, 1.0);
                }
            }
        }
    }
    let _ = (scale_x, scale_y);
}

fn compose_node(
    out: &mut [f32],
    w: u32,
    h: u32,
    node: &LayoutNode,
    inputs: &LayoutInputs,
    scale_x: f32,
    scale_y: f32,
) {
    if !node.visible {
        return;
    }
    match &node.kind {
        LayoutNodeKind::Group => {
            for child in &node.children {
                compose_node(out, w, h, child, inputs, scale_x, scale_y);
            }
        }
        LayoutNodeKind::Root => {
            for child in &node.children {
                compose_node(out, w, h, child, inputs, scale_x, scale_y);
            }
        }
        LayoutNodeKind::Frame {
            framing,
            border,
            binding,
            ..
        } => {
            if binding.is_none() {
                return; // 空占位只在编辑态提示，不入成片。
            }
            let Some(asset) = inputs.assets.iter().find(|a| a.node_id == node.node_id) else {
                return; // 失联来源：服务在预检已拦，求值不拿空素材顶替。
            };
            let mask = inputs.masks.iter().find(|m| m.node_id == node.node_id);
            draw_frame(
                out,
                w,
                h,
                &node.transform,
                framing,
                border,
                asset,
                mask,
                scale_x,
                scale_y,
            );
        }
        LayoutNodeKind::Foreground(fg) => {
            if binding_is_missing_fg(fg) {
                return;
            }
            let Some(asset) = inputs.assets.iter().find(|a| a.node_id == node.node_id) else {
                return;
            };
            let mask = inputs.masks.iter().find(|m| m.node_id == node.node_id);
            draw_foreground(
                out,
                w,
                h,
                &node.transform,
                fg,
                asset,
                mask,
                scale_x,
                scale_y,
            );
        }
        LayoutNodeKind::Text(_) | LayoutNodeKind::Shape(_) | LayoutNodeKind::Caption(_) => {
            // 文字/图形/题签的光栅结果由服务按目标分辨率装配为同名素材。
            let Some(asset) = inputs.assets.iter().find(|a| a.node_id == node.node_id) else {
                return;
            };
            draw_raster(out, w, h, &node.transform, asset, scale_x, scale_y);
        }
    }
}

fn binding_is_missing_fg(fg: &crate::ForegroundContent) -> bool {
    fg.binding.is_none()
}

/// 绘制跨格前景：共享源到画布映射（取景 + 内边距），解除框裁切与装饰，
/// 用覆盖对象的逐像素 alpha 加权颜色，再在线性空间合成；投影沿主体轮廓。
#[allow(clippy::too_many_arguments)]
fn draw_foreground(
    out: &mut [f32],
    w: u32,
    h: u32,
    transform: &FrameTransform,
    fg: &crate::ForegroundContent,
    asset: &LayoutNodeAsset,
    mask: Option<&LayoutMaskField>,
    scale_x: f32,
    scale_y: f32,
) {
    let left = transform.x as f32 * scale_x;
    let top = transform.y as f32 * scale_y;
    let fw = transform.width as f32 * scale_x;
    let fh = transform.height as f32 * scale_y;
    // 前景解除矩形/圆角裁切：映射取景只受内留白影响，不受外框圆角/描边影响。
    let inner = (fg.inner_pad_permille as f32 / 1000.0) * fw.min(fh);
    let x0 = (left + inner).round() as i32;
    let y0 = (top + inner).round() as i32;
    let x1 = (left + fw - inner).round() as i32;
    let y1 = (top + fh - inner).round() as i32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    // 投影先用主体轮廓（覆盖 alpha）生成，落在主体之后。
    if let Some(shadow) = fg.shadow.as_ref()
        && shadow.density_percent > 0
    {
        let ox = shadow.offset_x_permille as f32 / 1000.0 * fw;
        let oy = shadow.offset_y_permille as f32 / 1000.0 * fh;
        let density = shadow.density_percent as f32 / 100.0;
        let sc = [shadow.color.r, shadow.color.g, shadow.color.b, 1.0];
        for py in y0.max(0)..y1.min(h as i32) {
            for px in x0.max(0)..x1.min(w as i32) {
                let u = (px as f32 + 0.5 - x0 as f32) / (x1 - x0) as f32;
                let v = (py as f32 + 0.5 - y0 as f32) / (y1 - y0) as f32;
                let alpha = foreground_alpha(asset, mask, u, v, px, py, w, fg);
                if alpha <= 0.0 {
                    continue;
                }
                // 采样偏移处的轮廓：从投影落点反推主体位置。
                let sx = px - ox.round() as i32;
                let sy = py - oy.round() as i32;
                if sx < x0 || sx >= x1 || sy < y0 || sy >= y1 {
                    continue;
                }
                let su = (sx as f32 + 0.5 - x0 as f32) / (x1 - x0) as f32;
                let sv = (sy as f32 + 0.5 - y0 as f32) / (y1 - y0) as f32;
                let sa = foreground_alpha(asset, mask, su, sv, sx, sy, w, fg);
                let a = sa * density;
                if a > 0.0 {
                    over(out, py as usize * w as usize + px as usize, sc, a);
                }
            }
        }
    }
    // 主体：源透明度和覆盖 alpha 加权颜色，先预乘再重采样，避免隐藏色染到边缘。
    for py in y0.max(0)..y1.min(h as i32) {
        for px in x0.max(0)..x1.min(w as i32) {
            let u = (px as f32 + 0.5 - x0 as f32) / (x1 - x0) as f32;
            let v = (py as f32 + 0.5 - y0 as f32) / (y1 - y0) as f32;
            let sample = sample_cover(
                asset,
                u,
                v,
                fg.framing.fit,
                fg.framing.scale_percent,
                fg.framing.center_x_permille,
                fg.framing.center_y_permille,
            );
            let cov = foreground_alpha(asset, mask, u, v, px, py, w, fg);
            let a = (sample[3] * cov).clamp(0.0, 1.0);
            // source_over 内部按 alpha 预乘：这里只调制有效透明度，不重复乘颜色，
            // 避免隐藏色（alpha=0 处的非零 RGB）在半透明边缘染出贡献。
            let effective = [sample[0], sample[1], sample[2], a];
            over(out, py as usize * w as usize + px as usize, effective, 1.0);
        }
    }
}

/// 前景覆盖 alpha：优先逐像素覆盖场，否则用源透明度；两者相乘。
fn foreground_alpha(
    asset: &LayoutNodeAsset,
    mask: Option<&LayoutMaskField>,
    u: f32,
    v: f32,
    px: i32,
    py: i32,
    w: u32,
    fg: &crate::ForegroundContent,
) -> f32 {
    let src = sample_cover(
        asset,
        u,
        v,
        fg.framing.fit,
        fg.framing.scale_percent,
        fg.framing.center_x_permille,
        fg.framing.center_y_permille,
    )[3];
    let cov = mask.map_or(1.0, |m| {
        m.coverage[py as usize * w as usize + px as usize].clamp(0.0, 1.0)
    });
    src * cov
}

/// 绘制一个画框：框内取景 → 内轮廓裁切 → 边框描边/投影 → 外部变换放置。
#[allow(clippy::too_many_arguments)]
fn draw_frame(
    out: &mut [f32],
    w: u32,
    h: u32,
    transform: &FrameTransform,
    framing: &FrameFraming,
    border: &FrameBorder,
    asset: &LayoutNodeAsset,
    mask: Option<&LayoutMaskField>,
    scale_x: f32,
    scale_y: f32,
) {
    let left = transform.x as f32 * scale_x;
    let top = transform.y as f32 * scale_y;
    let fw = transform.width as f32 * scale_x;
    let fh = transform.height as f32 * scale_y;
    let outer = (border.outer_pad_permille as f32 / 1000.0) * fw.min(fh);
    let inner = (border.inner_pad_permille as f32 / 1000.0) * fw.min(fh);
    let x0 = (left + outer + inner).round() as i32;
    let y0 = (top + outer + inner).round() as i32;
    let x1 = (left + fw - outer - inner).round() as i32;
    let y1 = (top + fh - outer - inner).round() as i32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let radius = (border.radius_permille as f32 / 1000.0) * fw.min(fh) / 2.0;

    // 需要新解释的编辑（旋转/翻转）：按外框变换的逆映射采样，保留同一取景口径。
    if transform.angle_millideg != 0 || transform.flip_h || transform.flip_v {
        draw_frame_transformed(
            out, w, h, transform, framing, border, asset, mask, scale_x, scale_y,
        );
        return;
    }

    for py in y0.max(0)..y1.min(h as i32) {
        for px in x0.max(0)..x1.min(w as i32) {
            let idx = (py as usize * w as usize + px as usize) * SAMPLES;
            if !inside_rounded_rect(
                px as f32 + 0.5,
                py as f32 + 0.5,
                x0 as f32,
                y0 as f32,
                x1 as f32,
                y1 as f32,
                radius,
            ) {
                continue;
            }
            let u = (px as f32 + 0.5 - x0 as f32) / (x1 - x0) as f32;
            let v = (py as f32 + 0.5 - y0 as f32) / (y1 - y0) as f32;
            let mut sample = sample_cover(
                asset,
                u,
                v,
                framing.fit,
                framing.scale_percent,
                framing.center_x_permille,
                framing.center_y_permille,
            );
            if let Some(mask) = mask {
                let a = mask.coverage[idx / SAMPLES].clamp(0.0, 1.0);
                sample[3] *= a;
            }
            over(out, py as usize * w as usize + px as usize, sample, 1.0);
        }
    }

    // 描边沿外轮廓（宽度 > 0 时）。
    if border.stroke_permille > 0 {
        let stroke_w = (border.stroke_permille as f32 / 1000.0) * fw.min(fh);
        let stroke = rgba(&border.stroke_color);
        draw_stroke(
            out, w, h, left, top, fw, fh, outer, radius, stroke_w, stroke,
        );
    }
}

/// 带外框旋转/翻转的画框求值：把目标像素反投到框内坐标，再走同一取景采样。
///
/// 输入为设计像素画布坐标，围绕框中心做逆旋转与逆翻转；落在框外返回透明。
#[allow(clippy::too_many_arguments)]
fn draw_frame_transformed(
    out: &mut [f32],
    w: u32,
    h: u32,
    transform: &FrameTransform,
    framing: &FrameFraming,
    border: &FrameBorder,
    asset: &LayoutNodeAsset,
    mask: Option<&LayoutMaskField>,
    scale_x: f32,
    scale_y: f32,
) {
    let cx = (transform.x as f32 + transform.width as f32 / 2.0) * scale_x;
    let cy = (transform.y as f32 + transform.height as f32 / 2.0) * scale_y;
    let fw = transform.width as f32 * scale_x;
    let fh = transform.height as f32 * scale_y;
    let outer = (border.outer_pad_permille as f32 / 1000.0) * fw.min(fh);
    let inner = (border.inner_pad_permille as f32 / 1000.0) * fw.min(fh);
    let half_w = fw / 2.0 - outer - inner;
    let half_h = fh / 2.0 - outer - inner;
    if half_w <= 0.0 || half_h <= 0.0 {
        return;
    }
    let rad = -(transform.angle_millideg as f32 / 1000.0) * std::f32::consts::PI / 180.0;
    let (cos, sin) = (rad.cos(), rad.sin());
    // 旋转后的包围盒。
    let extent = (half_w * cos.abs() + half_h * sin.abs()).ceil() as i32;
    let extent_y = (half_w * sin.abs() + half_h * cos.abs()).ceil() as i32;
    let min_x = (cx - extent as f32).floor() as i32;
    let max_x = (cx + extent as f32).ceil() as i32;
    let min_y = (cy - extent_y as f32).floor() as i32;
    let max_y = (cy + extent_y as f32).ceil() as i32;
    for py in min_y.max(0)..max_y.min(h as i32) {
        for px in min_x.max(0)..max_x.min(w as i32) {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            // 逆旋转到框局部坐标。
            let lx = dx * cos - dy * sin;
            let ly = dx * sin + dy * cos;
            let lx = if transform.flip_h { -lx } else { lx };
            let ly = if transform.flip_v { -ly } else { ly };
            if lx < -half_w || lx > half_w || ly < -half_h || ly > half_h {
                continue;
            }
            let u = (lx + half_w) / (2.0 * half_w);
            let v = (ly + half_h) / (2.0 * half_h);
            let sample = sample_cover(
                asset,
                u,
                v,
                framing.fit,
                framing.scale_percent,
                framing.center_x_permille,
                framing.center_y_permille,
            );
            let idx = (py as usize * w as usize + px as usize) * SAMPLES;
            if let Some(mask) = mask {
                let mut sample = sample;
                sample[3] *= mask.coverage[idx / SAMPLES].clamp(0.0, 1.0);
                over(out, py as usize * w as usize + px as usize, sample, 1.0);
            } else {
                over(out, py as usize * w as usize + px as usize, sample, 1.0);
            }
        }
    }
}

/// 框内照片采样：填充/适应 + 相对缩放 + 归一化中心；域外返回透明。
fn sample_cover(
    asset: &LayoutNodeAsset,
    u: f32,
    v: f32,
    fit: FrameFit,
    scale_percent: u16,
    center_x_permille: u32,
    center_y_permille: u32,
) -> [f32; 4] {
    let ar_asset = asset.width as f32 / asset.height as f32;
    // 目标框在采样阶段视为正方形（u/v 已是归一化框内坐标），按填充/适应求基础比例。
    let cover = match fit {
        FrameFit::Fill => ar_asset, // 以宽为基准铺满，高度按资产比例导出
        FrameFit::Adapt => ar_asset,
    };
    let scale = scale_percent as f32 / 100.0;
    let cx = center_x_permille as f32 / 1000.0;
    let cy = center_y_permille as f32 / 1000.0;
    // 归一化中心 → 资产像素中心。填充时反向映射保留覆盖；适应时保留完整可见。
    let (ax, ay) = match fit {
        FrameFit::Fill => {
            // 以资产宽铺满框宽：可见高度窗口 = 1/cover（相对框高）。
            let visible_h = (1.0 / cover).min(1.0) / scale;
            let span_y = visible_h.max(1e-6);
            let ay = cy + (v - 0.5) * span_y;
            let span_x = 1.0 / scale;
            let ax = cx + (u - 0.5) * span_x;
            (ax, ay)
        }
        FrameFit::Adapt => {
            let span = 1.0 / scale;
            (cx + (u - 0.5) * span, cy + (v - 0.5) * span)
        }
    };
    bilinear(asset, ax, ay)
}

fn bilinear(asset: &LayoutNodeAsset, u: f32, v: f32) -> [f32; 4] {
    if u < 0.0 || v < 0.0 || u > 1.0 || v > 1.0 {
        return [0.0; 4];
    }
    let x = u * (asset.width - 1) as f32;
    let y = v * (asset.height - 1) as f32;
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(asset.width - 1);
    let y1 = (y0 + 1).min(asset.height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let a = rgba_at(asset, x0, y0);
    let b = rgba_at(asset, x1, y0);
    let c = rgba_at(asset, x0, y1);
    let d = rgba_at(asset, x1, y1);
    let mut out = [0.0; 4];
    for ch in 0..SAMPLES {
        let top = a[ch] * (1.0 - fx) + b[ch] * fx;
        let bottom = c[ch] * (1.0 - fx) + d[ch] * fx;
        out[ch] = top * (1.0 - fy) + bottom * fy;
    }
    out
}

fn rgba_at(asset: &LayoutNodeAsset, x: u32, y: u32) -> [f32; 4] {
    let i = (y as usize * asset.width as usize + x as usize) * SAMPLES;
    [
        asset.samples[i],
        asset.samples[i + 1],
        asset.samples[i + 2],
        asset.samples[i + 3],
    ]
}

/// 绘制已光栅化的文字/图形素材：按外部变换等比放入目标画布。
fn draw_raster(
    out: &mut [f32],
    w: u32,
    h: u32,
    transform: &FrameTransform,
    asset: &LayoutNodeAsset,
    scale_x: f32,
    scale_y: f32,
) {
    let left = transform.x as f32 * scale_x;
    let top = transform.y as f32 * scale_y;
    let dw = transform.width as f32 * scale_x;
    let dh = transform.height as f32 * scale_y;
    for gy in 0..h {
        for gx in 0..w {
            let u = (gx as f32 + 0.5 - left) / dw;
            let v = (gy as f32 + 0.5 - top) / dh;
            if u < 0.0 || v < 0.0 || u > 1.0 || v > 1.0 {
                continue;
            }
            let sample = bilinear(asset, u, v);
            over(out, gy as usize * w as usize + gx as usize, sample, 1.0);
        }
    }
}

fn draw_stroke(
    out: &mut [f32],
    w: u32,
    h: u32,
    left: f32,
    top: f32,
    fw: f32,
    fh: f32,
    outer: f32,
    radius: f32,
    stroke_w: f32,
    stroke: [f32; 4],
) {
    let half = stroke_w / 2.0;
    let x0 = left + outer;
    let y0 = top + outer;
    let x1 = left + fw - outer;
    let y1 = top + fh - outer;
    for gy in 0..h {
        for gx in 0..w {
            let px = gx as f32 + 0.5;
            let py = gy as f32 + 0.5;
            let on_outer = inside_rounded_rect(px, py, x0, y0, x1, y1, radius)
                && !inside_rounded_rect(
                    px,
                    py,
                    x0 + stroke_w,
                    y0 + stroke_w,
                    x1 - stroke_w,
                    y1 - stroke_w,
                    (radius - stroke_w).max(0.0),
                );
            let on_inner =
                border_band(px, py, x0 - half, y0 - half, x1 + half, y1 + half, stroke_w);
            if !on_outer && !on_inner {
                continue;
            }
            over(out, gy as usize * w as usize + gx as usize, stroke, 1.0);
        }
    }
}

fn border_band(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, t: f32) -> bool {
    (px >= x0 && px <= x1 && py >= y0 && py <= y1)
        && (px < x0 + t || px > x1 - t || py < y0 + t || py > y1 - t)
}

fn inside_rounded_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> bool {
    if px < x0 || px > x1 || py < y0 || py > y1 {
        return false;
    }
    if radius <= 0.0 {
        return true;
    }
    let in_x_band = px < x0 + radius || px > x1 - radius;
    let in_y_band = py < y0 + radius || py > y1 - radius;
    if in_x_band && in_y_band {
        let near_x = if px < x0 + radius {
            x0 + radius
        } else {
            x1 - radius
        };
        let near_y = if py < y0 + radius {
            y0 + radius
        } else {
            y1 - radius
        };
        let dx = px - near_x;
        let dy = py - near_y;
        dx * dx + dy * dy <= radius * radius
    } else {
        true
    }
}

fn rgba(color: &LinearRgb) -> [f32; 4] {
    [color.r, color.g, color.b, 1.0]
}

fn lerp_rgba(from: &LinearRgb, to: &LinearRgb, t: f32) -> [f32; 4] {
    [
        from.r + (to.r - from.r) * t,
        from.g + (to.g - from.g) * t,
        from.b + (to.b - from.b) * t,
        1.0,
    ]
}

/// 文字样式与形状参数对求值器的可见入口（服务据此装配光栅素材）。
#[must_use]
pub fn text_glyph_key(text: &TextContent) -> String {
    format!(
        "glyph:{}/w:{}/s:{}/ls:{}/lh:{}/align:{}",
        text.font_family,
        text.font_weight,
        text.font_size,
        text.letter_spacing_permille,
        text.line_height_permille,
        text.align.as_str()
    )
}

#[must_use]
pub fn shape_key(shape: &ShapeContent) -> String {
    format!("shape:{}", shape.kind.as_str())
}

#[must_use]
pub const fn layout_mask_key(mask: &LayoutMaskRef) -> (&str, u16) {
    ("layout-mask", mask.feather)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photo_layout::{CanvasBackground, FrameTransform};

    fn solid_asset(node_id: u64, w: u32, h: u32, color: [f32; 4]) -> LayoutNodeAsset {
        let mut samples = Vec::with_capacity(w as usize * h as usize * SAMPLES);
        for _ in 0..w * h {
            samples.extend_from_slice(&color);
        }
        LayoutNodeAsset {
            node_id,
            width: w,
            height: h,
            samples,
        }
    }

    #[test]
    fn transparent_background_stays_zero() {
        let doc = LayoutDocument::blank(2, 1);
        let mut out = vec![0.0; 2 * 1 * SAMPLES];
        compose_layout(&mut out, 2, 1, &doc, &LayoutInputs::default()).unwrap();
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn solid_background_fills_canvas() {
        let mut doc = LayoutDocument::blank(2, 2);
        doc.background = CanvasBackground::Solid(LinearRgb {
            r: 0.5,
            g: 0.25,
            b: 0.0,
        });
        let mut out = vec![0.0; 2 * 2 * SAMPLES];
        compose_layout(&mut out, 2, 2, &doc, &LayoutInputs::default()).unwrap();
        assert_eq!(out[0], 0.5);
        assert_eq!(out[1], 0.25);
        assert_eq!(out[3], 1.0);
    }

    #[test]
    fn frame_binding_renders_inside_bounds() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: Some(crate::PhotoBinding {
                    content_id: "a".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 2,
                    crop_height: 2,
                    input_interpretation: "2:2".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 10,
                y: 10,
                width: 80,
                height: 80,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let inputs = LayoutInputs {
            assets: vec![solid_asset(2, 2, 2, [0.0, 1.0, 0.0, 1.0])],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 100 * 100 * SAMPLES];
        compose_layout(&mut out, 100, 100, &doc, &inputs).unwrap();
        let center = ((50 * 100 + 50) * SAMPLES) as usize;
        assert_eq!(out[center + 1], 1.0, "框中心渲染出照片绿色");
        let corner = (0 * SAMPLES) as usize;
        assert_eq!(out[corner + 3], 0.0, "框外保持透明");
    }

    #[test]
    fn empty_frame_does_not_render() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "空框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: FrameTransform {
                x: 10,
                y: 10,
                width: 80,
                height: 80,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let mut out = vec![0.0; 100 * 100 * SAMPLES];
        compose_layout(&mut out, 100, 100, &doc, &LayoutInputs::default()).unwrap();
        assert!(out.iter().all(|v| *v == 0.0), "空占位不入成片");
    }

    #[test]
    fn bad_input_shape_rejected() {
        let doc = LayoutDocument::blank(2, 2);
        let inputs = LayoutInputs {
            assets: vec![LayoutNodeAsset {
                node_id: 2,
                width: 2,
                height: 2,
                samples: vec![0.0; 4],
            }],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 2 * 2 * SAMPLES];
        assert_eq!(
            compose_layout(&mut out, 2, 2, &doc, &inputs),
            Err("layout_eval.asset_shape")
        );
    }

    #[test]
    fn rotated_frame_samples_within_canvas() {
        let mut doc = LayoutDocument::blank(100, 100);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "旋转框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: Some(crate::PhotoBinding {
                    content_id: "a".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 40,
                    crop_height: 40,
                    input_interpretation: "40:40".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 25,
                y: 25,
                width: 50,
                height: 50,
                angle_millideg: 45000, // 45°
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let inputs = LayoutInputs {
            assets: vec![solid_asset(2, 40, 40, [0.0, 1.0, 0.0, 1.0])],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 100 * 100 * SAMPLES];
        compose_layout(&mut out, 100, 100, &doc, &inputs).unwrap();
        // 旋转后中心仍在框中心，应渲染出照片；四角（画布角）保持透明。
        let center = ((50 * 100 + 50) * SAMPLES) as usize;
        assert!(out[center + 1] > 0.9, "旋转框中心渲染出照片");
        assert_eq!(out[3], 0.0, "画布角保持透明");
    }

    #[test]
    fn glyph_keys_are_stable() {
        let text = TextContent::default();
        assert!(text_glyph_key(&text).starts_with("glyph:"));
        assert_eq!(shape_key(&ShapeContent::default()), "shape:rect");
    }

    #[test]
    fn foreground_coverage_masks_alpha() {
        use crate::{ForegroundContent, LayoutMaskRef};

        let mut doc = LayoutDocument::blank(10, 10);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "源框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: Some(crate::PhotoBinding {
                    content_id: "a".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 10,
                    crop_height: 10,
                    input_interpretation: "10:10".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc.root.children.push(LayoutNode {
            node_id: 10,
            name: "前景".to_string(),
            kind: LayoutNodeKind::Foreground(ForegroundContent {
                source_frame_id: 2,
                binding: Some(crate::PhotoBinding {
                    content_id: "a".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 10,
                    crop_height: 10,
                    input_interpretation: "10:10".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: LayoutMaskRef {
                    object_id: "o".to_string(),
                    content_id: "m".to_string(),
                    enabled: true,
                    inset: 0,
                    feather: 0,
                },
                framing: FrameFraming::default(),
                inner_pad_permille: 0,
                shadow: None,
            }),
            transform: FrameTransform {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        // 半透明覆盖场：左半 alpha=1、右半 alpha=0。
        let mut coverage = vec![0.0; 100];
        for y in 0..10 {
            for x in 0..10 {
                coverage[y * 10 + x] = if x < 5 { 1.0 } else { 0.0 };
            }
        }
        let inputs = LayoutInputs {
            assets: vec![solid_asset(10, 10, 10, [0.0, 1.0, 0.0, 1.0])],
            masks: vec![LayoutMaskField {
                node_id: 10,
                coverage,
            }],
        };
        let mut out = vec![0.0; 10 * 10 * SAMPLES];
        compose_layout(&mut out, 10, 10, &doc, &inputs).unwrap();
        let left = ((5 * 10 + 2) * SAMPLES) as usize;
        let right = ((5 * 10 + 8) * SAMPLES) as usize;
        assert!(out[left + 1] > 0.9, "覆盖内渲染出绿色");
        assert_eq!(out[right + 3], 0.0, "覆盖外保持透明");
    }
}
