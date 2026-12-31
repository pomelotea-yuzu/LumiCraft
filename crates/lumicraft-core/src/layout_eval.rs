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
            empty_color,
        } => {
            let Some(asset) = inputs.assets.iter().find(|a| a.node_id == *frame_id) else {
                // V4-20：空槽显示底色（透明或实色）；填图后按新片求值。
                if let Some(color) = empty_color {
                    let px = rgba(color);
                    for i in 0..out.len() / SAMPLES {
                        over(out, i, px, 1.0);
                    }
                }
                return;
            };
            let _ = soften_permille;
            let aspect = w as f32 / h.max(1) as f32;
            for y in 0..h {
                for x in 0..w {
                    let u = (x as f32 + 0.5) / w as f32;
                    let v = (y as f32 + 0.5) / h as f32;
                    let sample = sample_cover(asset, u, v, aspect, *fit, 100, 500, 500);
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
        LayoutNodeKind::Text(_)
        | LayoutNodeKind::Shape(_)
        | LayoutNodeKind::Caption(_)
        | LayoutNodeKind::Badge(_) => {
            // 文字/图形/题签/本机标识的光栅结果由服务按目标分辨率装配为同名素材。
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
/// 用照片／覆盖的有效透明度加权颜色，再在线性空间合成；支持独立旋转与翻转，
/// 投影按主体轮廓外扩并柔化（可落在主体及原来源框之外）。
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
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
    let cx = (transform.x as f32 + transform.width as f32 / 2.0) * scale_x;
    let cy = (transform.y as f32 + transform.height as f32 / 2.0) * scale_y;
    let fw = transform.width as f32 * scale_x;
    let fh = transform.height as f32 * scale_y;
    if fw <= 0.0 || fh <= 0.0 {
        return;
    }
    // 前景解除矩形/圆角裁切：只受内留白影响，不受外框圆角/描边影响。
    let inner = (fg.inner_pad_permille as f32 / 1000.0) * fw.min(fh);
    let inner_hw = fw / 2.0 - inner;
    let inner_hh = fh / 2.0 - inner;
    if inner_hw <= 0.0 || inner_hh <= 0.0 {
        return;
    }
    let aspect = inner_hw / inner_hh;
    let rad = -(transform.angle_millideg as f32 / 1000.0) * std::f32::consts::PI / 180.0;
    let (cos, sin) = (rad.cos(), rad.sin());
    // 像素中心反投到前景局部坐标，再取框内取景与覆盖透明度；域外返回全零。
    let sample_pixel = |px: i32, py: i32| -> [f32; 4] {
        if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
            return [0.0; 4];
        }
        let dx = px as f32 + 0.5 - cx;
        let dy = py as f32 + 0.5 - cy;
        let mut lx = dx * cos - dy * sin;
        let mut ly = dx * sin + dy * cos;
        if transform.flip_h {
            lx = -lx;
        }
        if transform.flip_v {
            ly = -ly;
        }
        if lx.abs() > inner_hw || ly.abs() > inner_hh {
            return [0.0; 4];
        }
        let u = (lx + inner_hw) / (2.0 * inner_hw);
        let v = (ly + inner_hh) / (2.0 * inner_hh);
        let mut sample = sample_cover(
            asset,
            u,
            v,
            aspect,
            fg.framing.fit,
            fg.framing.scale_percent,
            fg.framing.center_x_permille,
            fg.framing.center_y_permille,
        );
        if let Some(mask) = mask {
            sample[3] *= mask.coverage[py as usize * w as usize + px as usize].clamp(0.0, 1.0);
        }
        sample
    };
    let extent_x = (fw / 2.0) * cos.abs() + (fh / 2.0) * sin.abs();
    let extent_y = (fw / 2.0) * sin.abs() + (fh / 2.0) * cos.abs();
    let base_min_x = (cx - extent_x).floor() as i32;
    let base_max_x = (cx + extent_x).ceil() as i32;
    let base_min_y = (cy - extent_y).floor() as i32;
    let base_max_y = (cy + extent_y).ceil() as i32;

    // 投影先用主体覆盖轮廓生成，落在主体之后；偏移与柔化后允许伸出主体边界。
    if let Some(shadow) = fg.shadow.as_ref()
        && shadow.density_percent > 0
    {
        let ox = (shadow.offset_x_permille as f32 / 1000.0 * fw).round() as i32;
        let oy = (shadow.offset_y_permille as f32 / 1000.0 * fh).round() as i32;
        let density = shadow.density_percent as f32 / 100.0;
        let blur = (shadow.blur_permille as f32 / 1000.0 * fw.min(fh)).max(0.0);
        let radius = if blur > 0.0 {
            (blur.round() as i32).max(1)
        } else {
            0
        };
        // 两次可分离盒化扩散至多 2×半径，外边留同样余量让软边在域内衰减完。
        let pad = if radius > 0 { radius * 2 + 1 } else { 0 };
        let sx0 = base_min_x + ox - pad;
        let sx1 = base_max_x + ox + pad;
        let sy0 = base_min_y + oy - pad;
        let sy1 = base_max_y + oy + pad;
        let sw = (sx1 - sx0).max(1) as usize;
        let sh = (sy1 - sy0).max(1) as usize;
        let mut field = vec![0.0_f32; sw * sh];
        for gy in 0..sh {
            let py = sy0 + gy as i32;
            for gx in 0..sw {
                let px = sx0 + gx as i32;
                let contour = sample_pixel(px - ox, py - oy);
                field[gy * sw + gx] = contour[3].clamp(0.0, 1.0);
            }
        }
        if radius > 0 {
            let mut scratch = vec![0.0_f32; sw * sh];
            for _ in 0..2 {
                box_blur_rows(&field, &mut scratch, sw, sh, radius as usize);
                box_blur_cols(&scratch, &mut field, sw, sh, radius as usize);
            }
        }
        let sc = [shadow.color.r, shadow.color.g, shadow.color.b, 1.0];
        for gy in 0..sh {
            let py = sy0 + gy as i32;
            if py < 0 || py >= h as i32 {
                continue;
            }
            for gx in 0..sw {
                let px = sx0 + gx as i32;
                if px < 0 || px >= w as i32 {
                    continue;
                }
                let a = (field[gy * sw + gx].clamp(0.0, 1.0) * density).clamp(0.0, 1.0);
                if a > 0.0 {
                    over(out, py as usize * w as usize + px as usize, sc, a);
                }
            }
        }
    }

    // 主体：照片透明度与覆盖透明度（服务装配时已乘入素材 alpha，另兼容画布覆盖场），
    // 先预乘再重采样，避免隐藏色染到边缘。
    for py in base_min_y.max(0)..base_max_y.min(h as i32) {
        for px in base_min_x.max(0)..base_max_x.min(w as i32) {
            let sample = sample_pixel(px, py);
            if sample[3] <= 0.0 {
                continue;
            }
            over(out, py as usize * w as usize + px as usize, sample, 1.0);
        }
    }
}

/// 单行盒化（按实际有效窗口长度归一，边缘不抬亮）。
fn box_blur_rows(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let mut prefix = vec![0.0_f32; w + 1];
    for y in 0..h {
        let row = y * w;
        let mut sum = 0.0_f32;
        for x in 0..w {
            sum += src[row + x];
            prefix[x + 1] = sum;
        }
        for x in 0..w {
            let lo = x.saturating_sub(radius);
            let hi = (x + radius + 1).min(w);
            let count = (hi - lo).max(1) as f32;
            dst[row + x] = (prefix[hi] - prefix[lo]) / count;
        }
    }
}

/// 单列盒化（与行盒化同口径）。
fn box_blur_cols(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: usize) {
    let mut prefix = vec![0.0_f32; h + 1];
    for x in 0..w {
        let mut sum = 0.0_f32;
        for y in 0..h {
            sum += src[y * w + x];
            prefix[y + 1] = sum;
        }
        for y in 0..h {
            let lo = y.saturating_sub(radius);
            let hi = (y + radius + 1).min(h);
            let count = (hi - lo).max(1) as f32;
            dst[y * w + x] = (prefix[hi] - prefix[lo]) / count;
        }
    }
}

/// 绘制一个画框：按外框变换逆映射到局部坐标，统一处理取景、圆角裁切、描边与翻转。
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
    let cx = (transform.x as f32 + transform.width as f32 / 2.0) * scale_x;
    let cy = (transform.y as f32 + transform.height as f32 / 2.0) * scale_y;
    let fw = transform.width as f32 * scale_x;
    let fh = transform.height as f32 * scale_y;
    if fw <= 0.0 || fh <= 0.0 {
        return;
    }
    let outer_pad = (border.outer_pad_permille as f32 / 1000.0) * fw.min(fh);
    let inner_pad = (border.inner_pad_permille as f32 / 1000.0) * fw.min(fh);
    let outer_hw = fw / 2.0 - outer_pad;
    let outer_hh = fh / 2.0 - outer_pad;
    if outer_hw <= 0.0 || outer_hh <= 0.0 {
        return;
    }
    let radius = ((border.radius_permille as f32 / 1000.0) * fw.min(fh) / 2.0)
        .min(outer_hw)
        .min(outer_hh);
    let inner_hw = outer_hw - inner_pad;
    let inner_hh = outer_hh - inner_pad;
    let inner_radius = radius.min(inner_hw.max(0.0)).min(inner_hh.max(0.0));
    let stroke_w = if border.stroke_permille > 0 {
        (border.stroke_permille as f32 / 1000.0) * fw.min(fh)
    } else {
        0.0
    };
    let stroke = rgba(&border.stroke_color);
    // 外框逆旋转与逆翻转：与取景、圆角及描边共用同一局部坐标。
    let rad = -(transform.angle_millideg as f32 / 1000.0) * std::f32::consts::PI / 180.0;
    let (cos, sin) = (rad.cos(), rad.sin());
    let extent_x = outer_hw * cos.abs() + outer_hh * sin.abs();
    let extent_y = outer_hw * sin.abs() + outer_hh * cos.abs();
    let min_x = (cx - extent_x).floor() as i32;
    let max_x = (cx + extent_x).ceil() as i32;
    let min_y = (cy - extent_y).floor() as i32;
    let max_y = (cy + extent_y).ceil() as i32;
    for py in min_y.max(0)..max_y.min(h as i32) {
        for px in min_x.max(0)..max_x.min(w as i32) {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let mut lx = dx * cos - dy * sin;
            let mut ly = dx * sin + dy * cos;
            if transform.flip_h {
                lx = -lx;
            }
            if transform.flip_v {
                ly = -ly;
            }
            let d_outer = rounded_rect_distance(lx, ly, outer_hw, outer_hh, radius);
            if d_outer > 0.0 {
                continue;
            }
            let pixel = py as usize * w as usize + px as usize;
            if inner_hw > 0.0
                && inner_hh > 0.0
                && rounded_rect_distance(lx, ly, inner_hw, inner_hh, inner_radius) <= 0.0
            {
                let u = (lx + inner_hw) / (2.0 * inner_hw);
                let v = (ly + inner_hh) / (2.0 * inner_hh);
                let aspect = (2.0 * inner_hw) / (2.0 * inner_hh);
                let mut sample = sample_cover(
                    asset,
                    u,
                    v,
                    aspect,
                    framing.fit,
                    framing.scale_percent,
                    framing.center_x_permille,
                    framing.center_y_permille,
                );
                if let Some(mask) = mask {
                    sample[3] *= mask.coverage[pixel].clamp(0.0, 1.0);
                }
                over(out, pixel, sample, 1.0);
            }
            if stroke_w > 0.0 && d_outer > -stroke_w {
                over(out, pixel, stroke, 1.0);
            }
        }
    }
}

/// 圆角矩形有向距离：中心在原点，负值在内、零在边界、正值在外。
fn rounded_rect_distance(x: f32, y: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let r = radius.clamp(0.0, half_w.min(half_h));
    let qx = x.abs() - (half_w - r);
    let qy = y.abs() - (half_h - r);
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// 框内照片采样：按框与素材宽高比做填充/适应 + 相对缩放 + 归一化取景中心。
/// 填充始终覆盖框内并夹紧中心；适应保留完整可见，中心越界留透明。
#[allow(clippy::too_many_arguments)]
fn sample_cover(
    asset: &LayoutNodeAsset,
    u: f32,
    v: f32,
    frame_aspect: f32,
    fit: FrameFit,
    scale_percent: u16,
    center_x_permille: u32,
    center_y_permille: u32,
) -> [f32; 4] {
    let fa = frame_aspect.max(1e-6);
    let aa = asset.width as f32 / asset.height.max(1) as f32;
    // 画框宽度为 1 单位时素材的基准显示宽度：填充取覆盖框高的较大值，适应取完整容纳的较小值。
    let base_w = match fit {
        FrameFit::Fill => (aa / fa).max(1.0),
        FrameFit::Adapt => (aa / fa).min(1.0),
    };
    let mut user = scale_percent as f32 / 100.0;
    if matches!(fit, FrameFit::Fill) {
        user = user.max(1.0);
    }
    let scale_w = (base_w * user).max(1e-6);
    // 素材显示高度（同为框宽单位）；一帧高度为 1/fa。
    let scale_h = (scale_w / aa).max(1e-6);
    let mut cx = center_x_permille as f32 / 1000.0;
    let mut cy = center_y_permille as f32 / 1000.0;
    if matches!(fit, FrameFit::Fill) {
        let half_x = (0.5 / scale_w).min(0.5);
        let half_y = (0.5 / (fa * scale_h)).min(0.5);
        cx = cx.clamp(half_x, 1.0 - half_x);
        cy = cy.clamp(half_y, 1.0 - half_y);
    }
    let ax = cx + (u - 0.5) / scale_w;
    let ay = cy + ((v - 0.5) / fa) / scale_h;
    bilinear(asset, ax, ay)
}

/// V4-20 · 按框内取景把可见区归一化坐标映射到裁后照片并采样单通道覆盖（0…1）。
///
/// 与 [`sample_cover`] 共用同一取景几何（填充/适应、相对缩放、归一化中心与夹紧），
/// 供服务把前景覆盖叠加到画布时与成片位置一致。
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn sample_cover_scalar(
    coverage: &[f32],
    width: u32,
    height: u32,
    u: f32,
    v: f32,
    frame_aspect: f32,
    fit: FrameFit,
    scale_percent: u16,
    center_x_permille: u32,
    center_y_permille: u32,
) -> f32 {
    if width == 0 || height == 0 || coverage.len() != width as usize * height as usize {
        return 0.0;
    }
    let fa = frame_aspect.max(1e-6);
    let aa = width as f32 / height.max(1) as f32;
    let base_w = match fit {
        FrameFit::Fill => (aa / fa).max(1.0),
        FrameFit::Adapt => (aa / fa).min(1.0),
    };
    let mut user = scale_percent as f32 / 100.0;
    if matches!(fit, FrameFit::Fill) {
        user = user.max(1.0);
    }
    let scale_w = (base_w * user).max(1e-6);
    let scale_h = (scale_w / aa).max(1e-6);
    let mut cx = center_x_permille as f32 / 1000.0;
    let mut cy = center_y_permille as f32 / 1000.0;
    if matches!(fit, FrameFit::Fill) {
        let half_x = (0.5 / scale_w).min(0.5);
        let half_y = (0.5 / (fa * scale_h)).min(0.5);
        cx = cx.clamp(half_x, 1.0 - half_x);
        cy = cy.clamp(half_y, 1.0 - half_y);
    }
    let ax = cx + (u - 0.5) / scale_w;
    let ay = cy + ((v - 0.5) / fa) / scale_h;
    if ax < 0.0 || ay < 0.0 || ax > 1.0 || ay > 1.0 {
        return 0.0;
    }
    let x = ax * (width - 1) as f32;
    let y = ay * (height - 1) as f32;
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let at = |ix: u32, iy: u32| coverage[iy as usize * width as usize + ix as usize];
    let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
    let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
    (top * (1.0 - fy) + bottom * fy).clamp(0.0, 1.0)
}

/// 预乘 alpha 的双线性采样：隐藏像素（alpha=0）的非零 RGB 不参与插值，
/// 输出恢复为非预乘线性 RGBA 供 source-over 合成。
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
    let samples = [
        (rgba_at(asset, x0, y0), (1.0 - fx) * (1.0 - fy)),
        (rgba_at(asset, x1, y0), fx * (1.0 - fy)),
        (rgba_at(asset, x0, y1), (1.0 - fx) * fy),
        (rgba_at(asset, x1, y1), fx * fy),
    ];
    let mut premul = [0.0_f32; 4];
    for (sample, weight) in samples {
        let a = sample[3];
        premul[0] += sample[0] * a * weight;
        premul[1] += sample[1] * a * weight;
        premul[2] += sample[2] * a * weight;
        premul[3] += a * weight;
    }
    let alpha = premul[3];
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    [
        premul[0] / alpha,
        premul[1] / alpha,
        premul[2] / alpha,
        alpha,
    ]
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

/// V4-20 · 把源网格 S 上的蒙版覆盖按该修法的构图几何映射到裁后照片网格 O。
///
/// 逐 O 像素中心反投到源坐标（已含直角转、细转、翻转、透视、长宽、缩放、位移与裁框），
/// 由 `weight_at_source` 在有效源坐标处取样；落在源域或有效源四边形外为空覆盖。
#[must_use]
pub fn map_source_coverage_to_output(
    geometry: &crate::FrameGeometry,
    weight_at_source: &dyn Fn(f32, f32) -> f32,
) -> Vec<f32> {
    let output = geometry.output();
    let source = geometry.source();
    let (ow, oh) = (output.width, output.height);
    let (sw, sh) = (f64::from(source.width), f64::from(source.height));
    let mut out = vec![0.0_f32; ow as usize * oh as usize];
    for y in 0..oh {
        for x in 0..ow {
            // 先把 O 像素中心换到构图网格 G：有效性判据与反投都吃 G 坐标。
            let grid_point = geometry.output_to_grid(crate::geometry::Point::new(
                f64::from(x) + 0.5,
                f64::from(y) + 0.5,
            ));
            if !geometry.is_inside_source(grid_point) {
                continue;
            }
            let point = geometry.grid_to_source(grid_point);
            if point.x < 0.0 || point.y < 0.0 || point.x > sw || point.y > sh {
                continue;
            }
            let weight = weight_at_source(point.x as f32, point.y as f32).clamp(0.0, 1.0);
            out[y as usize * ow as usize + x as usize] = weight;
        }
    }
    out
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
    fn extend_background_uses_empty_color_then_frame_photo() {
        let mut doc = LayoutDocument::blank(4, 2);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc.background = CanvasBackground::Extend {
            frame_id: 2,
            fit: FrameFit::Fill,
            soften_permille: 0,
            empty_color: Some(LinearRgb {
                r: 0.25,
                g: 0.5,
                b: 0.75,
            }),
        };
        // 空槽：铺空槽底色。
        let mut out = vec![0.0; 4 * 2 * SAMPLES];
        compose_layout(&mut out, 4, 2, &doc, &LayoutInputs::default()).unwrap();
        assert_eq!(&out[0..4], &[0.25, 0.5, 0.75, 1.0]);
        assert_eq!(&out[(7 * 4)..(7 * 4 + 4)], &[0.25, 0.5, 0.75, 1.0]);
        // 填入新片：改由新片求值，不再用空槽底色。
        let inputs = LayoutInputs {
            assets: vec![LayoutNodeAsset {
                node_id: 2,
                width: 1,
                height: 1,
                samples: vec![0.0, 1.0, 0.0, 1.0],
            }],
            masks: Vec::new(),
        };
        let mut filled = vec![0.0; 4 * 2 * SAMPLES];
        compose_layout(&mut filled, 4, 2, &doc, &inputs).unwrap();
        assert_eq!(&filled[0..4], &[0.0, 1.0, 0.0, 1.0]);
        // 旧文档缺省空槽底色为透明（None）。
        doc.background = CanvasBackground::Extend {
            frame_id: 2,
            fit: FrameFit::Fill,
            soften_permille: 0,
            empty_color: None,
        };
        let mut transparent = vec![0.0; 4 * 2 * SAMPLES];
        compose_layout(&mut transparent, 4, 2, &doc, &LayoutInputs::default()).unwrap();
        assert!(transparent.iter().all(|v| *v == 0.0));
        let legacy: CanvasBackground =
            serde_json::from_str(r#"{"Extend":{"frame_id":2,"fit":"Fill","soften_permille":0}}"#)
                .unwrap();
        assert!(matches!(
            legacy,
            CanvasBackground::Extend {
                empty_color: None,
                ..
            }
        ));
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

    fn frame_node(
        transform: FrameTransform,
        framing: FrameFraming,
        border: FrameBorder,
    ) -> LayoutNode {
        LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing,
                border,
                binding: Some(crate::PhotoBinding {
                    content_id: "a".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 4,
                    crop_height: 2,
                    input_interpretation: "4:2".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform,
            visible: true,
            locked: false,
            children: Vec::new(),
        }
    }

    fn two_tone_asset(node_id: u64, w: u32, h: u32) -> LayoutNodeAsset {
        let mut samples = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                if x < w / 2 {
                    samples.extend_from_slice(&[1.0, 0.0, 0.0, 1.0]);
                } else {
                    samples.extend_from_slice(&[0.0, 0.0, 1.0, 1.0]);
                }
                let _ = y;
            }
        }
        LayoutNodeAsset {
            node_id,
            width: w,
            height: h,
            samples,
        }
    }

    fn pixel_at(out: &[f32], w: u32, x: u32, y: u32) -> [f32; 4] {
        let i = ((y * w + x) * 4) as usize;
        [out[i], out[i + 1], out[i + 2], out[i + 3]]
    }

    #[test]
    fn framing_uses_frame_aspect_for_fill_and_adapt() {
        // 40×20 横幅画框 + 4×2 横幅素材：填充与适应都完整匹配比例，不拉伸。
        let mut doc = LayoutDocument::blank(40, 20);
        doc.root.children.push(frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 40,
                height: 20,
                ..FrameTransform::default()
            },
            FrameFraming::default(),
            FrameBorder::default(),
        ));
        let mut inputs = LayoutInputs {
            assets: vec![two_tone_asset(2, 4, 2)],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 40 * 20 * 4];
        compose_layout(&mut out, 40, 20, &doc, &inputs).unwrap();
        let left = pixel_at(&out, 40, 5, 10);
        let right = pixel_at(&out, 40, 35, 10);
        assert!(left[0] > 0.9 && left[2] < 0.1, "左半红: {left:?}");
        assert!(right[2] > 0.9 && right[0] < 0.1, "右半蓝: {right:?}");
        assert!(left[3] > 0.99, "left alpha {}", left[3]);
        assert!(right[3] > 0.99, "right alpha {}", right[3]);

        // 1×2 竖素材在横幅画框适应：完整可见、左右透明留白；旧实现会拉伸铺满。
        let tall = LayoutNodeAsset {
            node_id: 2,
            width: 1,
            height: 2,
            samples: vec![0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0],
        };
        inputs.assets = vec![tall.clone()];
        doc.root.children[0] = frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 40,
                height: 20,
                ..FrameTransform::default()
            },
            FrameFraming {
                fit: FrameFit::Adapt,
                ..FrameFraming::default()
            },
            FrameBorder::default(),
        );
        let mut out_adapt = vec![0.0; 40 * 20 * 4];
        compose_layout(&mut out_adapt, 40, 20, &doc, &inputs).unwrap();
        assert_eq!(pixel_at(&out_adapt, 40, 5, 10)[3], 0.0, "适应左侧留白");
        assert_eq!(pixel_at(&out_adapt, 40, 35, 10)[3], 0.0, "适应右侧留白");
        assert_eq!(
            pixel_at(&out_adapt, 40, 20, 10)[3],
            1.0,
            "竖直照片居中完整可见"
        );

        // 同竖素材填充横幅：等比覆盖不露底，左右不透明。
        doc.root.children[0] = frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 40,
                height: 20,
                ..FrameTransform::default()
            },
            FrameFraming::default(),
            FrameBorder::default(),
        );
        let mut out_fill = vec![0.0; 40 * 20 * 4];
        compose_layout(&mut out_fill, 40, 20, &doc, &inputs).unwrap();
        assert_eq!(pixel_at(&out_fill, 40, 2, 2)[3], 1.0, "填充覆盖画框角");
        assert_eq!(pixel_at(&out_fill, 40, 37, 17)[3], 1.0, "填充覆盖右下角");
        let _ = &mut inputs;
    }

    #[test]
    fn fill_center_clamps_to_cover_and_adapt_zero_endpoint_leaves_blank() {
        let mut doc = LayoutDocument::blank(20, 20);
        let mut inputs = LayoutInputs {
            assets: vec![two_tone_asset(2, 4, 2)],
            masks: Vec::new(),
        };
        // 宽素材填满方框：中心 0 夹到仍覆盖范围，画面不露出透明。
        doc.root.children.push(frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 20,
                height: 20,
                ..FrameTransform::default()
            },
            FrameFraming {
                fit: FrameFit::Fill,
                center_x_permille: 0,
                ..FrameFraming::default()
            },
            FrameBorder::default(),
        ));
        let mut out = vec![0.0; 20 * 20 * 4];
        compose_layout(&mut out, 20, 20, &doc, &inputs).unwrap();
        assert_eq!(pixel_at(&out, 20, 1, 10)[3], 1.0, "填充零端点仍铺满");
        let left = pixel_at(&out, 20, 1, 10);
        assert!(left[0] > 0.8, "夹紧后显示素材左侧红区: {left:?}");

        // 适应模式零中心是有效取景：照片向右偏移，左半留透明。
        doc.root.children[0] = frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 20,
                height: 20,
                ..FrameTransform::default()
            },
            FrameFraming {
                fit: FrameFit::Adapt,
                center_x_permille: 0,
                ..FrameFraming::default()
            },
            FrameBorder::default(),
        );
        let mut adapt = vec![0.0; 20 * 20 * 4];
        compose_layout(&mut adapt, 20, 20, &doc, &inputs).unwrap();
        assert_eq!(pixel_at(&adapt, 20, 2, 10)[3], 0.0, "中心零左半留白");
        assert!(pixel_at(&adapt, 20, 17, 10)[3] > 0.9, "右半显示照片");
        let _ = &mut inputs;
    }

    #[test]
    fn premultiplied_sampling_ignores_hidden_color_at_edges() {
        let mut doc = LayoutDocument::blank(4, 2);
        doc.root.children.push(frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
                ..FrameTransform::default()
            },
            FrameFraming::default(),
            FrameBorder::default(),
        ));
        let samples = vec![
            1.0, 0.0, 0.0, 1.0, // 左：不透明纯红
            0.0, 1.0, 0.0, 0.0, // 右：alpha=0 的隐藏绿
        ];
        let inputs = LayoutInputs {
            assets: vec![LayoutNodeAsset {
                node_id: 2,
                width: 2,
                height: 1,
                samples,
            }],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 4 * 2 * 4];
        compose_layout(&mut out, 4, 2, &doc, &inputs).unwrap();
        let edge = pixel_at(&out, 4, 0, 1);
        assert!(edge[3] > 0.8, "半透明覆盖保持 alpha: {edge:?}");
        assert!(edge[0] > 0.99, "边缘仍为纯红: {edge:?}");
        assert!(edge[1] < 0.01, "隐藏绿色不得渗入边缘: {edge:?}");
    }

    #[test]
    fn rotated_frame_applies_rounded_corners_and_inner_stroke() {
        let border = FrameBorder {
            radius_permille: 400,
            stroke_permille: 100,
            stroke_color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            ..FrameBorder::default()
        };
        let mut doc = LayoutDocument::blank(40, 40);
        doc.root.children.push(frame_node(
            FrameTransform {
                x: 5,
                y: 10,
                width: 30,
                height: 20,
                angle_millideg: 90_000,
                ..FrameTransform::default()
            },
            FrameFraming::default(),
            border,
        ));
        let inputs = LayoutInputs {
            assets: vec![solid_asset(2, 30, 20, [0.0, 1.0, 0.0, 1.0])],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 40 * 40 * 4];
        compose_layout(&mut out, 40, 40, &doc, &inputs).unwrap();
        let center = pixel_at(&out, 40, 20, 20);
        assert!(
            center[1] > 0.9 && center[3] > 0.9,
            "旋转后中心仍为照片: {center:?}"
        );
        // 旋转后外框左上角位于 (约 29,5)，圆角内缩后该角应透明。
        assert_eq!(pixel_at(&out, 40, 29, 5)[3], 0.0, "旋转框圆角裁掉尖角");
        // 旋转后上边中点 (20,6) 落在 2px 描边带，应为白色。
        let stroke = pixel_at(&out, 40, 20, 6);
        assert!(
            stroke[0] > 0.9 && stroke[1] > 0.9 && stroke[2] > 0.9 && stroke[3] > 0.9,
            "旋转框描边沿外轮廓: {stroke:?}"
        );
    }

    #[test]
    fn flipped_frame_mirrors_photo_and_keeps_rounded_stroke() {
        let border = FrameBorder {
            radius_permille: 500,
            stroke_permille: 100,
            stroke_color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            ..FrameBorder::default()
        };
        let mut doc = LayoutDocument::blank(20, 10);
        doc.root.children.push(frame_node(
            FrameTransform {
                x: 0,
                y: 0,
                width: 20,
                height: 10,
                flip_h: true,
                ..FrameTransform::default()
            },
            FrameFraming::default(),
            border,
        ));
        let inputs = LayoutInputs {
            assets: vec![two_tone_asset(2, 4, 2)],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 20 * 10 * 4];
        compose_layout(&mut out, 20, 10, &doc, &inputs).unwrap();
        let left = pixel_at(&out, 20, 4, 5);
        let right = pixel_at(&out, 20, 15, 5);
        assert!(
            left[2] > 0.8 && left[0] < 0.2,
            "水平翻转后左侧为蓝: {left:?}"
        );
        assert!(
            right[0] > 0.8 && right[2] < 0.2,
            "水平翻转后右侧为红: {right:?}"
        );
        assert_eq!(pixel_at(&out, 20, 0, 0)[3], 0.0, "翻转框圆角裁角");
        let stroke = pixel_at(&out, 20, 10, 0);
        assert!(
            stroke[0] > 0.9 && stroke[2] > 0.9,
            "翻转框描边可见: {stroke:?}"
        );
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

    fn fg_binding() -> crate::PhotoBinding {
        crate::PhotoBinding {
            content_id: "c".to_string(),
            variant_id: String::new(),
            revision: 1,
            crop_width: 4,
            crop_height: 4,
            input_interpretation: "4:4".to_string(),
            imaging_deps: "d".to_string(),
        }
    }

    fn foreground_node(
        node_id: u64,
        transform: FrameTransform,
        inner_pad_permille: u16,
        shadow: Option<crate::LayoutShadow>,
    ) -> LayoutNode {
        LayoutNode {
            node_id,
            name: "前景".to_string(),
            kind: LayoutNodeKind::Foreground(crate::ForegroundContent {
                source_frame_id: 2,
                binding: Some(fg_binding()),
                mask: LayoutMaskRef {
                    object_id: "brush:1".to_string(),
                    content_id: "m".to_string(),
                    enabled: true,
                    inset: 0,
                    feather: 0,
                },
                framing: FrameFraming::default(),
                inner_pad_permille,
                shadow,
            }),
            transform,
            visible: true,
            locked: false,
            children: Vec::new(),
        }
    }

    #[test]
    fn foreground_rotates_flips_and_respects_inner_pad() {
        // 90° 顺时针：左红右蓝 → 上红下蓝。
        let mut doc = LayoutDocument::blank(4, 4);
        doc.root.children.push(foreground_node(
            10,
            FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                angle_millideg: 90_000,
                flip_h: false,
                flip_v: false,
            },
            0,
            None,
        ));
        let inputs = LayoutInputs {
            assets: vec![two_tone_asset(10, 4, 4)],
            masks: Vec::new(),
        };
        let mut out = vec![0.0; 4 * 4 * SAMPLES];
        compose_layout(&mut out, 4, 4, &doc, &inputs).unwrap();
        assert_eq!(
            pixel_at(&out, 4, 0, 0),
            [1.0, 0.0, 0.0, 1.0],
            "旋转后上半为原左半红"
        );
        assert_eq!(
            pixel_at(&out, 4, 3, 3),
            [0.0, 0.0, 1.0, 1.0],
            "旋转后下半为原右半蓝"
        );
        // 水平翻转：左红右蓝 → 左蓝右红。
        let mut flipped = doc.clone();
        flipped.root.children[0].transform.angle_millideg = 0;
        flipped.root.children[0].transform.flip_h = true;
        let mut out = vec![0.0; 4 * 4 * SAMPLES];
        compose_layout(&mut out, 4, 4, &flipped, &inputs).unwrap();
        assert_eq!(pixel_at(&out, 4, 0, 1), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(pixel_at(&out, 4, 3, 1), [1.0, 0.0, 0.0, 1.0]);
        // 内留白 250‰（4×4 上内收 1 像素）：四角透明，中心 2×2 可见。
        let mut padded = LayoutDocument::blank(4, 4);
        padded.root.children.push(foreground_node(
            10,
            FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            250,
            None,
        ));
        let white = LayoutNodeAsset {
            node_id: 10,
            width: 4,
            height: 4,
            samples: vec![1.0; 4 * 4 * SAMPLES],
        };
        let mut out = vec![0.0; 4 * 4 * SAMPLES];
        compose_layout(
            &mut out,
            4,
            4,
            &padded,
            &LayoutInputs {
                assets: vec![white],
                masks: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(pixel_at(&out, 4, 0, 0)[3], 0.0, "内留白外角透明");
        assert_eq!(pixel_at(&out, 4, 3, 3)[3], 0.0, "内留白外角透明");
        assert_eq!(pixel_at(&out, 4, 1, 1)[3], 1.0, "内留白内可见");
        assert_eq!(pixel_at(&out, 4, 2, 2)[3], 1.0, "内留白内可见");
    }

    #[test]
    fn foreground_soft_shadow_extends_outside_and_stays_behind_body() {
        let mut doc = LayoutDocument::blank(24, 24);
        doc.root.children.push(foreground_node(
            10,
            FrameTransform {
                x: 10,
                y: 10,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            0,
            Some(crate::LayoutShadow {
                offset_x_permille: 0,
                offset_y_permille: 500,
                blur_permille: 500,
                color: LinearRgb {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                },
                density_percent: 60,
            }),
        ));
        let green = LayoutNodeAsset {
            node_id: 10,
            width: 4,
            height: 4,
            samples: vec![0.0, 1.0, 0.0, 1.0]
                .into_iter()
                .cycle()
                .take(4 * 4 * SAMPLES)
                .collect(),
        };
        let mut out = vec![0.0; 24 * 24 * SAMPLES];
        compose_layout(
            &mut out,
            24,
            24,
            &doc,
            &LayoutInputs {
                assets: vec![green],
                masks: Vec::new(),
            },
        )
        .unwrap();
        // 主体不透明且在投影之上。
        let body = pixel_at(&out, 24, 11, 11);
        assert_eq!(body[3], 1.0);
        assert!(body[1] > 0.9 && body[0] < 0.05, "主体保持绿色: {body:?}");
        // 主体边界之外（y=15..20，原框与前景外）仍见软投影，且向外衰减。
        let near = pixel_at(&out, 24, 11, 15)[3];
        let mid = pixel_at(&out, 24, 11, 17)[3];
        let far = pixel_at(&out, 24, 11, 18)[3];
        let farther = pixel_at(&out, 24, 11, 22)[3];
        assert!(mid > 0.0, "投影伸出前景盒外: {mid}");
        assert!(
            near > mid && mid > far,
            "投影向外衰减: {near} > {mid} > {far}"
        );
        assert!(far >= 0.0 && near <= 0.6 + 1e-3, "密度受限: {near} / {far}");
        assert_eq!(farther, 0.0, "投影远端归零");
        // 主体内部不因投影变暗。
        let inner = pixel_at(&out, 24, 11, 12);
        assert!(
            inner[1] > 0.9 && inner[3] > 0.999,
            "主体覆盖投影: {inner:?}"
        );
    }

    #[test]
    fn foreground_layer_order_follows_children_order() {
        let red = LayoutNodeAsset {
            node_id: 2,
            width: 4,
            height: 4,
            samples: vec![1.0, 0.0, 0.0, 1.0]
                .into_iter()
                .cycle()
                .take(4 * 4 * SAMPLES)
                .collect(),
        };
        let green = LayoutNodeAsset {
            node_id: 10,
            width: 4,
            height: 4,
            samples: vec![0.0, 1.0, 0.0, 1.0]
                .into_iter()
                .cycle()
                .take(4 * 4 * SAMPLES)
                .collect(),
        };
        let frame = LayoutNode {
            node_id: 2,
            name: "框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: Some(crate::PhotoBinding {
                    content_id: "p".to_string(),
                    variant_id: String::new(),
                    revision: 1,
                    crop_width: 4,
                    crop_height: 4,
                    input_interpretation: "4:4".to_string(),
                    imaging_deps: "d".to_string(),
                }),
                mask: None,
            },
            transform: FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        };
        let fg = foreground_node(
            10,
            FrameTransform {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
                ..FrameTransform::default()
            },
            0,
            None,
        );
        let inputs = LayoutInputs {
            assets: vec![red, green],
            masks: Vec::new(),
        };
        // 前景在框后（先画框再画前景）：前景盖住框。
        let mut doc = LayoutDocument::blank(4, 4);
        doc.root.children.push(frame.clone());
        doc.root.children.push(fg.clone());
        let mut out = vec![0.0; 4 * 4 * SAMPLES];
        compose_layout(&mut out, 4, 4, &doc, &inputs).unwrap();
        let top = pixel_at(&out, 4, 1, 1);
        assert!(top[1] > 0.9 && top[0] < 0.05, "前景在框上: {top:?}");
        // 前景在框前（先画前景再画框）：框盖住前景。
        let mut doc = LayoutDocument::blank(4, 4);
        doc.root.children.push(fg);
        doc.root.children.push(frame);
        let mut out = vec![0.0; 4 * 4 * SAMPLES];
        compose_layout(&mut out, 4, 4, &doc, &inputs).unwrap();
        let top = pixel_at(&out, 4, 1, 1);
        assert!(top[0] > 0.9 && top[1] < 0.05, "框在前景上: {top:?}");
    }

    #[test]
    fn map_source_coverage_follows_quarter_turn_flip_and_deformation() {
        use crate::document::Framing;
        use crate::frame_extras::FrameExtras;
        use crate::geometry::{Extent, FrameGeometry, Point};
        // 源网格 8×4：左上 2×2 区域被覆盖。
        let corner = |x: f32, y: f32| if x < 2.0 && y < 2.0 { 1.0 } else { 0.0 };
        // 90° 顺时针 + 水平翻转：源左上 2×2 → 基准网格 (2..4, 0..2) → 翻转回 (0..2, 0..2)。
        let flip = FrameExtras {
            flip_h: true,
            ..FrameExtras::default()
        };
        let geometry = FrameGeometry::new_extras(
            Extent::new(8, 4),
            Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            },
            None,
            Some(flip),
        )
        .unwrap();
        assert_eq!(
            (geometry.output().width, geometry.output().height),
            (4, 8),
            "直角转后裁后网格交换宽高"
        );
        let mapped = map_source_coverage_to_output(&geometry, &corner);
        for y in 0..8u32 {
            for x in 0..4u32 {
                let expected = u8::from(x < 2 && y < 2);
                let actual = mapped[(y * 4 + x) as usize];
                assert_eq!(
                    actual,
                    f32::from(expected),
                    "旋转+翻转后 (x={x}, y={y}) 覆盖应为 {expected}"
                );
            }
        }
        // 透视形变（p=+0.2）：有效源四边形收缩，仅四边形内的像素有覆盖，边界与几何判据一致。
        let deformed = FrameExtras {
            perspective_p_milli: 200,
            ..FrameExtras::default()
        };
        let geometry =
            FrameGeometry::new_extras(Extent::new(8, 4), Framing::NEUTRAL, None, Some(deformed))
                .unwrap();
        let full = map_source_coverage_to_output(&geometry, &|_, _| 1.0);
        let mut covered = 0_u32;
        for y in 0..4u32 {
            for x in 0..8u32 {
                let value = full[(y * 8 + x) as usize];
                let inside =
                    geometry.is_inside_source(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5));
                assert_eq!(
                    value,
                    if inside { 1.0 } else { 0.0 },
                    "形变边界 (x={x}, y={y}) 与有效源四边形一致"
                );
                if value > 0.0 {
                    covered += 1;
                }
            }
        }
        assert!(
            covered > 0 && covered < 32,
            "透视后部分格点落在有效源之外，实际 {covered}"
        );
        assert_eq!(full[(0 * 8 + 7) as usize], 0.0, "右缘被透视收出有效源");
    }
}
