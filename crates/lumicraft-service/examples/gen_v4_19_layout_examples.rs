//! V4-19 任务2 · 生成随包排版示例小图（经正式整幅求值）。
//!
//! 运行：`LUMICRAFT_DEV=1 cargo run --release -p lumicraft-service \
//!        --example gen_v4_19_layout_examples -- <输出目录>`
//!
//! 口径：
//! - 三件随包模板（摄影边框、规则拼图、自由排版）取自
//!   [`lumicraft_service::layout_builtin`]，示例在模板文档上临时挂接
//!   自制合成样片与示例文字后，走与预览/导出**同一**的
//!   [`export_layout_bytes`] 整幅求值编码，不存在第二套成像。
//! - 合成样片为项目自有、确定性生成的可再分发图片（无第三方素材）。
//! - 输出 JPEG 写入 `<输出目录>/<模板 id>.jpg`，随包交付；
//!   模板本身保持空框（无绑定、无待放、无示例文字）。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::similar_names,
    clippy::many_single_char_names,
    reason = "合成样片与卡片缩放的坐标换算集中在像素循环；u/v/r/g/b 为归一化坐标与通道惯例"
)]

use std::path::PathBuf;

use lumicraft_core::{
    FrameTransform, LayoutInputs, LayoutNode, LayoutNodeAsset, LayoutNodeKind, PhotoBinding,
    TextAlign, TextContent,
};
use lumicraft_service::layout_builtin::{builtin_template_cards, builtin_template_document};
use lumicraft_service::layout_export::{LayoutExportFormat, LayoutExportSpec, export_layout_bytes};
use lumicraft_service::layout_glyphs::{CoreTextAssembler, GlyphRasterRequest};

/// 卡片示例小图长边（像素）。高度按画布比例取整。
const CARD_LONG_EDGE: u32 = 560;

fn main() {
    let out_dir = std::env::args().nth(1).map_or_else(
        || PathBuf::from("apps/desktop/src/assets/layout-examples"),
        PathBuf::from,
    );
    if let Err(message) = generate(&out_dir) {
        eprintln!("gen_v4_19_layout_examples: 失败：{message}");
        std::process::exit(1);
    }
    println!("gen_v4_19_layout_examples: 写入 {}", out_dir.display());
}

fn generate(out_dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("建目录失败：{e}"))?;
    let photos = [
        sample_photo(1, 1200, 800),
        sample_photo(2, 1200, 900),
        sample_photo(3, 1000, 1000),
        sample_photo(4, 900, 1200),
    ];
    let assembler = coretext_assembler();
    for card in builtin_template_cards() {
        let (doc, warning) = example_document(card.id, &photos, assembler.as_ref());
        if let Some(warning) = warning {
            eprintln!("  警告：{warning}");
        }
        let (long_w, long_h) = if doc.canvas_width >= doc.canvas_height {
            (
                CARD_LONG_EDGE,
                scale_edge(CARD_LONG_EDGE, doc.canvas_width, doc.canvas_height),
            )
        } else {
            (
                scale_edge(CARD_LONG_EDGE, doc.canvas_height, doc.canvas_width),
                CARD_LONG_EDGE,
            )
        };
        let inputs = LayoutInputs {
            assets: example_assets(card.id, &doc, &photos, assembler.as_ref(), long_w, long_h),
            masks: Vec::new(),
        };
        let spec = LayoutExportSpec {
            width: long_w,
            height: long_h,
            format: LayoutExportFormat::Jpeg,
            quality: 88,
        };
        let bytes = export_layout_bytes(&doc, &inputs, &spec)
            .map_err(|e| format!("整幅求值失败（{}）：{}", card.id, e.stable_code()))?;
        let target = out_dir.join(format!("{}.jpg", card.id));
        std::fs::write(&target, &bytes).map_err(|e| format!("写出失败：{e}"))?;
        println!(
            "  {} → {}（{} 字节）",
            card.id,
            target.display(),
            bytes.len()
        );
    }
    Ok(())
}

fn scale_edge(long: u32, canvas_long: u32, canvas_short: u32) -> u32 {
    ((u64::from(long) * u64::from(canvas_short) + u64::from(canvas_long) / 2)
        / u64::from(canvas_long)) as u32
}

fn coretext_assembler() -> Option<CoreTextAssembler> {
    // 开发搜索要求 LUMICRAFT_DEV=1（由 fixtures 脚本显式设置，不在此改环境）。
    lumicraft_service::layout_glyphs::resolve_coretext_binary().map(CoreTextAssembler::new)
}

/// 示例文档：模板版式 + 示例绑定；自由排版另挂一行示例文字（仅示例，不进模板）。
fn example_document(
    id: &str,
    photos: &[LayoutNodeAsset],
    assembler: Option<&CoreTextAssembler>,
) -> (lumicraft_core::LayoutDocument, Option<String>) {
    let mut doc = builtin_template_document(id).expect("内置模板存在");
    let frames: Vec<u64> = doc.frame_ids();
    // 自由排版主图取湖面（index+1），更明亮；其余按顺序分配。
    let offset = usize::from(id == "free-canvas");
    for (index, frame_id) in frames.iter().enumerate() {
        let photo = &photos[(index + offset) % photos.len()];
        set_frame_binding(&mut doc, *frame_id, photo);
    }
    // 自由排版示例补一行文字，展示文字与图形可加入；装配器缺失时省略。
    let warning = if id == "free-canvas" {
        match assembler {
            Some(_) => {
                doc.root.children.push(LayoutNode {
                    node_id: 9,
                    name: "示例文字".to_string(),
                    kind: LayoutNodeKind::Text(TextContent {
                        lines: vec!["山与湖 · 夏".to_string()],
                        font_family: "system".to_string(),
                        font_weight: 600,
                        font_size: 72,
                        letter_spacing_permille: 0,
                        line_height_permille: 1200,
                        color: lumicraft_core::LinearRgb {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                        },
                        align: TextAlign::Right,
                        wrap: false,
                    }),
                    transform: FrameTransform {
                        x: 150,
                        y: 620,
                        width: 840,
                        height: 150,
                        ..FrameTransform::default()
                    },
                    visible: true,
                    locked: false,
                    children: Vec::new(),
                });
                None
            }
            None => Some("未找到 Core Text 辅助程序（npm run glyphs），示例省略文字".to_string()),
        }
    } else {
        None
    };
    doc.validate()
        .map_err(|e| format!("示例文档非法：{e:?}"))
        .ok();
    (doc, warning)
}

fn set_frame_binding(
    doc: &mut lumicraft_core::LayoutDocument,
    frame_id: u64,
    photo: &LayoutNodeAsset,
) {
    map_frames(&mut doc.root, &mut |node| {
        if node.node_id != frame_id {
            return;
        }
        if let LayoutNodeKind::Frame { binding, .. } = &mut node.kind {
            *binding = Some(PhotoBinding {
                content_id: format!("example-photo-{}", photo.node_id),
                variant_id: String::new(),
                revision: 1,
                crop_width: photo.width,
                crop_height: photo.height,
                input_interpretation: "srgb".to_string(),
                imaging_deps: String::new(),
            });
        }
    });
}

/// 按层序对整棵树内每个画框节点调用 `visit`。
fn map_frames(node: &mut LayoutNode, visit: &mut impl FnMut(&mut LayoutNode)) {
    if node.kind.is_frame() {
        visit(node);
    }
    for child in &mut node.children {
        map_frames(child, visit);
    }
}

/// 组装示例素材：照片 + （自由排版的）文字光栅。
fn example_assets(
    id: &str,
    doc: &lumicraft_core::LayoutDocument,
    photos: &[LayoutNodeAsset],
    assembler: Option<&CoreTextAssembler>,
    card_w: u32,
    card_h: u32,
) -> Vec<LayoutNodeAsset> {
    let mut assets: Vec<LayoutNodeAsset> = Vec::new();
    let frames = doc.frame_ids();
    let offset = usize::from(id == "free-canvas");
    for (index, frame_id) in frames.iter().enumerate() {
        let mut photo = photos[(index + offset) % photos.len()].clone();
        photo.node_id = *frame_id;
        assets.push(photo);
    }
    if id == "free-canvas"
        && let Some(assembler) = assembler
    {
        // 先按值取出文字内容与变换，避免借用冲突。
        let text_info = doc
            .root
            .children
            .iter()
            .find(|n| n.node_id == 9)
            .and_then(|n| {
                if let LayoutNodeKind::Text(text) = &n.kind {
                    Some((text.clone(), n.transform))
                } else {
                    None
                }
            });
        if let Some((text, transform)) = text_info {
            let scale_x = f64::from(card_w) / f64::from(doc.canvas_width);
            let scale_y = f64::from(card_h) / f64::from(doc.canvas_height);
            let req = GlyphRasterRequest::from_text(
                &text,
                transform.width,
                transform.height,
                scale_x.midpoint(scale_y),
            );
            let tmp = std::env::temp_dir().join(format!(
                "lc-v419-example-glyph-{}.raster",
                std::process::id()
            ));
            if let Ok(raster) = assembler.rasterize(&req, &tmp) {
                let _ = std::fs::remove_file(&tmp);
                let inverse = 1.0_f32 / 255.0;
                let mut samples = Vec::with_capacity(raster.coverage.len() * 4);
                for coverage in &raster.coverage {
                    let alpha = f32::from(*coverage) * inverse;
                    samples.extend_from_slice(&[text.color.r, text.color.g, text.color.b, alpha]);
                }
                assets.push(LayoutNodeAsset {
                    node_id: 9,
                    width: raster.width,
                    height: raster.height,
                    samples,
                });
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    assets
}

/// 自制合成样片：确定性生成、可再分发（无第三方素材）。
///
/// seed 决定主题：1=山与天，2=湖面，3=暖坡，4=竖幅晨雾；其余按 seed 混合渐变。
fn sample_photo(seed: u64, width: u32, height: u32) -> LayoutNodeAsset {
    let mut samples = Vec::with_capacity(width as usize * height as usize * 4);
    let w_max = width.saturating_sub(1).max(1) as f32;
    let h_max = height.saturating_sub(1).max(1) as f32;
    for y in 0..height {
        for x in 0..width {
            let u = x as f32 / w_max;
            let v = y as f32 / h_max;
            let (r, g, b) = match seed {
                1 => sky_scene(u, v),
                2 => lake_scene(u, v),
                3 => meadow_scene(u, v),
                _ => mist_scene(u, v, seed),
            };
            samples.extend_from_slice(&[
                r.clamp(0.0, 1.0),
                g.clamp(0.0, 1.0),
                b.clamp(0.0, 1.0),
                1.0,
            ]);
        }
    }
    LayoutNodeAsset {
        node_id: seed,
        width,
        height,
        samples,
    }
}

/// 山与天：上蓝下暖的地平线渐变 + 两层山形剪影 + 暖色太阳。
fn sky_scene(u: f32, v: f32) -> (f32, f32, f32) {
    let horizon = 0.62;
    let sky_t = smooth_step(0.0, horizon, v);
    let sky = [
        lerp(0.16, 0.58, sky_t),
        lerp(0.30, 0.48, sky_t),
        lerp(0.55, 0.34, sky_t),
    ];
    // 太阳：圆形小日轮 + 柔和光晕（暖白，向四周快速衰减）。
    let sun_dx = u - 0.74;
    let sun_dy = (v - 0.26) * 1.0;
    let sun_d = (sun_dx * sun_dx + sun_dy * sun_dy).sqrt();
    let core = smooth_step(0.055, 0.03, sun_d);
    let glow = smooth_step(0.17, 0.04, sun_d) * 0.9;
    let mut rgb = sky;
    for (channel, warm) in rgb.iter_mut().zip([1.0_f32, 0.88, 0.62]) {
        *channel = lerp(*channel, warm, glow);
        *channel = lerp(*channel, 1.0, core);
    }
    // 远山与近山剪影。
    let ridge_far = 0.66 + 0.06 * ridge(u, 2.1);
    let ridge_near = 0.76 + 0.05 * ridge(u + 0.3, 3.4);
    if v > ridge_near {
        let depth = smooth_step(ridge_near, 1.0, v);
        return (
            lerp(0.05, 0.02, depth),
            lerp(0.09, 0.05, depth),
            lerp(0.07, 0.04, depth),
        );
    }
    if v > ridge_far {
        return (0.13, 0.19, 0.22);
    }
    (rgb[0], rgb[1], rgb[2])
}

/// 湖面：冷色横向渐变 + 波纹横带 + 倒影亮带。
fn lake_scene(u: f32, v: f32) -> (f32, f32, f32) {
    let base = [
        lerp(0.10, 0.22, u),
        lerp(0.26, 0.44, u),
        lerp(0.44, 0.66, u),
    ];
    let ripple = 0.035 * ((v * 46.0 + u * 5.0).sin() * 0.5 + 0.5) * smooth_step(0.35, 1.0, v);
    let shine = 0.14
        * smooth_step(0.25, 0.0, (v - 0.28).abs())
        * (0.6 + 0.4 * ((u * 9.0).sin() * 0.5 + 0.5));
    let mut rgb = base;
    for channel in &mut rgb {
        *channel += ripple + shine;
    }
    (rgb[0], rgb[1], rgb[2])
}

/// 暖坡：金黄到深绿的暖色渐变 + 草地纹理。
fn meadow_scene(u: f32, v: f32) -> (f32, f32, f32) {
    let t = smooth_step(0.0, 0.9, v);
    let base = [
        lerp(0.72, 0.12, t),
        lerp(0.55, 0.30, t),
        lerp(0.22, 0.10, t),
    ];
    let blade = 0.03 * ((u * 120.0 + v * 8.0).sin() * 0.5 + 0.5) * t;
    let cloud = 0.10
        * smooth_step(0.45, 0.0, (v - 0.16).abs())
        * (0.5 + f32::midpoint((u * 6.0 + 1.7).sin() * 0.5, 0.5));
    let mut rgb = base;
    rgb[0] += cloud;
    rgb[1] += cloud * 0.95;
    rgb[2] += cloud * 0.8;
    for channel in &mut rgb {
        *channel += blade * 0.3;
    }
    (rgb[0], rgb[1], rgb[2])
}

/// 竖幅晨雾：冷灰蓝竖向渐变 + 雾带 + 树影。
fn mist_scene(u: f32, v: f32, seed: u64) -> (f32, f32, f32) {
    let shift = f32::from((seed % 7) as u16) * 0.01;
    let t = smooth_step(0.0, 1.0, v);
    let base = [
        lerp(0.50, 0.10, t) + shift,
        lerp(0.56, 0.14, t),
        lerp(0.62, 0.18, t),
    ];
    // 三层山影：越近越深，层间以雾带隔开。
    let layers = [
        (0.44, 4.0, 0.16, 0.22, 0.26),
        (0.62, 6.5, 0.10, 0.15, 0.19),
        (0.82, 9.0, 0.05, 0.08, 0.11),
    ];
    let mut rgb = base;
    for (base_y, freq, dr, dg, db) in layers {
        let ridge_y = base_y + 0.05 * ridge(u + base_y, freq);
        let depth = smooth_step(ridge_y, ridge_y + 0.18, v);
        rgb[0] = lerp(rgb[0], dr, depth);
        rgb[1] = lerp(rgb[1], dg, depth);
        rgb[2] = lerp(rgb[2], db, depth);
    }
    // 山间雾带：横带提亮。
    let band = 0.10
        * smooth_step(0.30, 0.0, (v - 0.55).abs())
        * (0.6 + 0.4 * f32::midpoint((u * 3.0 + 0.8).sin(), 1.0));
    rgb[0] += band;
    rgb[1] += band;
    rgb[2] += band;
    (rgb[0], rgb[1], rgb[2])
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 平滑山脊曲线（0..1）。
fn ridge(u: f32, frequency: f32) -> f32 {
    let a = (u * frequency).sin() * 0.5;
    let b = (u * frequency * 2.3 + 1.1).sin() * 0.3;
    let c = (u * frequency * 4.7 + 2.6).sin() * 0.2;
    (a + b + c) * 0.5 + 0.5
}
