//! FIX08/R01 · 背景见证隔离与重排/撤销可辨的域内确定性断言。
//! 沿用 C19 受控小夹具口径（不依赖原片尺寸，不用截图代签主链）。

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use lumicraft_core::{
    COMPOSITION_OPERATOR_VERSION, CompositionAsset, CompositionAssetRef, CompositionBinding,
    CompositionLayer, CompositionStack, LayerContent, LayerTransform, compose_stack_on_o_grid,
};

fn solid(id: u32, color: [f32; 3], bg: bool) -> CompositionLayer {
    CompositionLayer {
        id,
        content: LayerContent::Solid { color },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: bg,
    }
}

fn photo() -> CompositionLayer {
    CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    }
}

fn image_layer(id: u32, content_id: &str, bg: bool) -> CompositionLayer {
    CompositionLayer {
        id,
        content: LayerContent::Image {
            asset: CompositionAssetRef {
                content_id: content_id.to_string(),
                width: 4,
                height: 4,
                interpretation: 1,
                operator_version: COMPOSITION_OPERATOR_VERSION,
                byte_sha256: String::new(),
                locator: String::new(),
                builtin: String::new(),
            },
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: bg,
    }
}

fn image_asset(id: u32, color: [f32; 4], content_id: &str) -> CompositionAsset {
    let samples = [color; 16].into_iter().flatten().collect::<Vec<f32>>();
    CompositionAsset {
        layer_id: id,
        width: 4,
        height: 4,
        samples: Arc::from(samples.into_boxed_slice()),
        content_id: content_id.to_string(),
    }
}

fn compose(
    stack: CompositionStack,
    assets: Vec<CompositionAsset>,
    photo_frame: [f32; 4],
) -> Vec<f32> {
    let mut frame = photo_frame.repeat(16);
    let binding = CompositionBinding {
        stack,
        subject: None,
        assets,
    };
    compose_stack_on_o_grid(&mut frame, 4, 4, &binding).unwrap();
    frame
}

#[test]
fn r01_background_witness_unchanged_when_photo_tone_changes() {
    // 纯色背景 + 照片层。照片输入（已调色原片）改变时，纯背景见证像素不变，
    // 主体区像素随照片调色改变——证明背景隔离。
    let mut stack = CompositionStack::new();
    stack.layers.push(solid(2, [0.1, 0.2, 0.3], true)); // 背景
    stack.layers.push(photo()); // 照片

    // 照片层变换为 40% 居中，让角落露出背景见证；中心是照片。
    stack.layers[1].transform = LayerTransform {
        scale_percent: 40,
        ..LayerTransform::default()
    };

    // 两张不同"调色"的照片输入（原片贡献），背景层不随它变。
    let tone_a = compose(stack.clone(), Vec::new(), [0.8, 0.1, 0.1, 1.0]);
    let tone_b = compose(stack, Vec::new(), [0.1, 0.8, 0.1, 1.0]);

    let corner = 0usize; // (0,0) 纯背景见证
    let center = (2 * 4 + 2) * 4; // (2,2) 主体见证
    assert_eq!(
        tone_a[corner * 4..corner * 4 + 3],
        tone_b[corner * 4..corner * 4 + 3],
        "纯背景见证不得随原片调色改变"
    );
    assert_ne!(
        tone_a[center..center + 3],
        tone_b[center..center + 3],
        "主体见证应随原片调色改变"
    );
}

#[test]
fn r01_reorder_and_undo_restore_are_visible_and_distinct() {
    // 两个有重叠贡献的层 + 透明照片。交换层序产生可见差异；交换回来逐通道还原。
    let mut a = CompositionStack::new();
    a.layers.push(image_layer(2, "red", true));
    a.layers.push(image_layer(3, "blue", false));
    a.layers.push(photo());
    let red = image_asset(2, [1.0, 0.0, 0.0, 1.0], "red");
    let blue = image_asset(3, [0.0, 0.0, 1.0, 1.0], "blue");

    let fa = compose(
        a.clone(),
        vec![red.clone(), blue.clone()],
        [0.0, 0.0, 0.0, 0.0],
    );
    let mut b = a.clone();
    b.layers.swap(0, 1); // 重排
    let fb = compose(b, vec![red.clone(), blue.clone()], [0.0, 0.0, 0.0, 0.0]);
    assert_ne!(fa, fb, "重排必须有可辨效果");
    // 撤销重排 = 回到原栈，逐通道还原。
    let f_undo = compose(a, vec![red, blue], [0.0, 0.0, 0.0, 0.0]);
    assert_eq!(fa, f_undo, "撤销重排须逐通道还原");
    // 见证：红/蓝在重叠区的先后决定某像素的红通道谁占优（方向相反）。
    let red_dom_a = fa.iter().step_by(4).filter(|&&r| r > 0.9).count();
    let red_dom_b = fb.iter().step_by(4).filter(|&&r| r > 0.9).count();
    assert_ne!(red_dom_a, red_dom_b, "重排改变红通道占优的像素数");
}
