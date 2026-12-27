//! V4-18/15 · 逐层叠加负载对照（本机真实样片，需环境变量绝对路径）。
//!
//! 沿用随记 43 的四档层次，在适窗 O 网格上用与预览／出片同源的
//! `compose_tree_on_o_grid` 测图层叠加开销；输出逐档耗时与估算工作集。
//! 上屏帧率、内存峰值与 100%/自定倍率 GUI 操作需在正式安装版单独取证。
#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::time::Instant;

use lumicraft_core::{
    AdjustmentParams, LayerBlendMode, LayerComposition, LayerKind, LayerMaskRef, LayerNode,
    NodeTransform, PhotoSource, ShadowParams, SolidColor, StrokeParams, TreeInputs,
    layer_composition_eval::{NodeAsset, NodeMask, compose_tree_on_o_grid},
};

fn load_work(path: &str, ow: u32, oh: u32) -> (Vec<f32>, Vec<f32>) {
    let bytes = std::fs::read(path).unwrap();
    let input = lumicraft_io::ReadOnlyInput::from_bytes(bytes);
    let verified = lumicraft_io::VerifiedBytes::establish(input);
    let source = lumicraft_io::inspect(&verified, &lumicraft_io::Limits::default()).unwrap();
    let work = lumicraft_io::normalize(&source, &verified).unwrap();
    let mut frame = vec![0.0f32; ow as usize * oh as usize * 4];
    let sw = work.width() as usize;
    let sh = work.height() as usize;
    let src = work.as_slice();
    for y in 0..oh as usize {
        for x in 0..ow as usize {
            let sx = (x * sw / ow as usize).min(sw.saturating_sub(1));
            let sy = (y * sh / oh as usize).min(sh.saturating_sub(1));
            let s = (sy * sw + sx) * 4;
            let d = (y * ow as usize + x) * 4;
            frame[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    let half = frame.clone();
    (frame, half)
}

fn node(id: u64, name: &str, kind: LayerKind) -> LayerNode {
    LayerNode {
        id,
        name: name.into(),
        kind,
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn photo(id: u64, name: &str) -> LayerNode {
    node(
        id,
        name,
        LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
    )
}

fn adjustment(id: u64, ev: f32) -> LayerNode {
    node(
        id,
        "整幅调整",
        LayerKind::Adjustment(AdjustmentParams {
            exposure_ev: ev,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: -0.15,
            soften_permille: 0,
            match_source: String::new(),
        }),
    )
}

fn measure(
    label: &str,
    base: &[f32],
    ow: u32,
    oh: u32,
    tree: &LayerComposition,
    inputs: &TreeInputs,
) -> serde_json::Value {
    let mut samples = Vec::new();
    for _ in 0..5 {
        let mut frame = base.to_vec();
        let t = Instant::now();
        compose_tree_on_o_grid(&mut frame, ow, oh, tree, inputs).unwrap();
        samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    let median = samples[2];
    let p95 = samples[4];
    let workset_mb =
        (base.len() * 4 * (2 + tree.root.children.len().min(8))) as f64 / (1024.0 * 1024.0);
    println!("[{label}] median={median:.2}ms p95={p95:.2}ms workset~={workset_mb:.1}MB");
    serde_json::json!({
        "label": label,
        "median_ms": median,
        "p95_ms": p95,
        "estimated_workset_mb": workset_mb,
        "layers": tree.root.children.len(),
    })
}

#[test]
#[allow(clippy::too_many_lines)]
#[ignore = "本机真实样片负载探针：用 V418_JPEG / V418_RAW_PNG 绝对路径显式运行"]
fn v418_layer_load_probe() {
    let jpeg = std::env::var("V418_JPEG").unwrap_or_else(|_| {
        "/Users/yangzhicheng/Developer/project/LumiCraft/datasets/proto-photos/DSC_0055.JPG".into()
    });
    let raw = std::env::var("V418_RAW_PNG").unwrap_or_else(|_| {
        "/Users/yangzhicheng/Developer/project/LumiCraft/datasets/raw-samples/_DSC3073.png".into()
    });
    let (ow, oh) = (910u32, 608u32);
    let mut rows = Vec::new();
    for (name, path) in [("jpeg", jpeg.as_str()), ("raw_derived", raw.as_str())] {
        if !std::path::Path::new(path).exists() {
            eprintln!("skip missing sample: {path}");
            continue;
        }
        let (base, asset_samples) = load_work(path, ow, oh);
        let mut inputs = TreeInputs::default();
        inputs.assets.push(NodeAsset {
            node_id: 4,
            width: ow,
            height: oh,
            samples: asset_samples.clone(),
        });
        inputs.assets.push(NodeAsset {
            node_id: 6,
            width: ow,
            height: oh,
            samples: asset_samples,
        });
        let pixels = (ow * oh) as usize;
        inputs.masks.push(NodeMask {
            node_id: 2,
            coverage: (0..pixels)
                .map(|i| {
                    let x = i % ow as usize;
                    let y = i / ow as usize;
                    if x > 200 && x < 700 && y > 100 && y < 500 {
                        1.0
                    } else {
                        0.0
                    }
                })
                .collect(),
        });

        // 档 1：仅主图（对应基础光色/曲线后的合成入口）
        let mut t1 = LayerComposition::new();
        t1.root.children.push(photo(2, "当前照片"));
        rows.push(measure(
            &format!("{name}/1_primary"),
            &base,
            ow,
            oh,
            &t1,
            &inputs,
        ));

        // 档 2：新增一张附加照片与纯色
        let mut t2 = t1.clone();
        t2.root.children.push(node(
            3,
            "纯色",
            LayerKind::Solid(SolidColor {
                color: [0.12, 0.2, 0.35],
                interpretation: 1,
            }),
        ));
        let mut extra = photo(4, "附加照片");
        extra.transform = NodeTransform {
            center_x_permille: 650,
            center_y_permille: 450,
            scale_percent: 65,
            ..NodeTransform::default()
        };
        t2.root.children.push(extra);
        rows.push(measure(
            &format!("{name}/2_plus_photo_solid"),
            &base,
            ow,
            oh,
            &t2,
            &inputs,
        ));

        // 档 3：组内合成 + 描边 + 阴影 + 蒙版
        let mut t3 = t2.clone();
        let mut group = node(5, "组", LayerKind::Group);
        let mut grouped = photo(6, "组内照片");
        grouped.transform = NodeTransform {
            center_x_permille: 420,
            center_y_permille: 520,
            scale_percent: 70,
            ..NodeTransform::default()
        };
        grouped.stroke = Some(StrokeParams {
            enabled: true,
            color: [0.0, 0.0, 0.0],
            width_permille: 12,
            opacity_percent: 100,
        });
        grouped.shadow = Some(ShadowParams {
            enabled: true,
            offset_x_permille: 20,
            offset_y_permille: 30,
            blur_permille: 12,
            color: [0.0, 0.0, 0.0],
            density_percent: 70,
        });
        group.children.push(grouped);
        t3.root.children.push(group);
        t3.root.children[0].mask = Some(LayerMaskRef {
            object_id: "builtin:white".into(),
            content_id: "builtin:white".into(),
            enabled: true,
            inset: 32,
            smooth: 3,
            feather: 4,
            defringe: false,
            detached_transform: None,
            relative_transform: None,
        });
        let grouped_fx = &t3.root.children[3].children[0];
        let mut t3a = t2.clone();
        let mut ga = node(5, "组", LayerKind::Group);
        let mut pa = photo(6, "组内照片");
        pa.stroke = grouped_fx.stroke;
        ga.children.push(pa);
        t3a.root.children.push(ga);
        rows.push(measure(
            &format!("{name}/3a_stroke_only"),
            &base,
            ow,
            oh,
            &t3a,
            &inputs,
        ));

        let mut t3b = t2.clone();
        let mut gb = node(5, "组", LayerKind::Group);
        let mut pb = photo(6, "组内照片");
        pb.shadow = grouped_fx.shadow;
        gb.children.push(pb);
        t3b.root.children.push(gb);
        rows.push(measure(
            &format!("{name}/3b_shadow_only"),
            &base,
            ow,
            oh,
            &t3b,
            &inputs,
        ));

        let mut t3c = t2.clone();
        t3c.root.children[0].mask = t3.root.children[0].mask.clone();
        rows.push(measure(
            &format!("{name}/3c_mask_edge_only"),
            &base,
            ow,
            oh,
            &t3c,
            &inputs,
        ));

        rows.push(measure(
            &format!("{name}/3_plus_group_fx_mask"),
            &base,
            ow,
            oh,
            &t3,
            &inputs,
        ));

        // 档 4：整幅调整 + 层内调整
        let mut t4 = t3.clone();
        t4.root.children.push(adjustment(8, 0.25));
        t4.root.children[0].children.push(adjustment(9, -0.2));
        rows.push(measure(
            &format!("{name}/4_plus_root_adjustments"),
            &base,
            ow,
            oh,
            &t4,
            &inputs,
        ));
    }
    let report = serde_json::json!({
        "change": "V4-18",
        "target": "Fit 910x608 O-grid",
        "samples_per_point": 5,
        "note": "同源图层求值耗时与工作集估算；上屏帧率、峰值内存、100%/自定倍率及后台出片开关对照未测",
        "rows": rows,
    });
    println!("RESULT_JSON={report}");
    if let Ok(dir) = std::env::var("V418_PROBE_OUT") {
        let path = std::path::Path::new(&dir).join("layer-load-probe.json");
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::write(path, serde_json::to_string_pretty(&report).unwrap());
    }
}
