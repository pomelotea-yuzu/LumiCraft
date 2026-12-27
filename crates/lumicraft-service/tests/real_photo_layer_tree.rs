//! V3-22 / 5.5 · 真实 JPEG 经正常服务入口的图层树走查（非 GUI）。
//!
//! 从服务公开入口打开真实样片 → 建树（当前照片 + 纯色覆盖层）→ 提交 → 请求/执行 100% 预览，
//! 验证帧被接纳且像素确实反映图层树。GUI 逐项肉眼走查仍按环境能力另行标注（见 tasks.md）。
//! 真图样片：datasets/proto-photos/DSC_0055.JPG（不入库）。
//! 按仓库惯例标 `#[ignore]`：门禁不跑，本机用
//! `cargo test -p lumicraft-service --test v322_real_photo_layer_tree -- --ignored` 定向取证。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "走查用直接断言表达可见结果"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    PixelRegion, RenderTarget, SolidColor,
};
use lumicraft_service::{EditorService, PreviewDecision, PreviewEvent, ViewportSignature};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn temp_workspace(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lc-v322-real-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn tree_with_solid(opacity: u8) -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "当前照片".into(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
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
    });
    tree.root.children.push(LayerNode {
        id: 3,
        name: "街景纯色".into(),
        kind: LayerKind::Solid(SolidColor {
            color: [0.0, 0.0, 0.0],
            interpretation: 1,
        }),
        visible: true,
        locked: false,
        opacity,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    tree
}

fn capture(service: &EditorService, region: PixelRegion) -> lumicraft_io::Srgb8 {
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let decision = service
        .request_preview(seq, viewport(), RenderTarget::Region(region))
        .expect("预览请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("预览执行应成功");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "同一上下文的图层树帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels
}

#[test]
#[ignore = "需要本机真实样片 datasets/proto-photos/DSC_0055.JPG（不入库）；本机用 --ignored 定向运行"]
fn real_jpeg_layer_tree_visible_through_preview() {
    let photo = repo_root().join("datasets/proto-photos/DSC_0055.JPG");
    assert!(photo.exists(), "缺少真实样片 {}", photo.display());
    let service = EditorService::new();
    service.attach_archive(&temp_workspace("preview")).unwrap();
    service.open(&photo).expect("打开真实 JPEG");

    let region = PixelRegion {
        x: 0,
        y: 0,
        width: 32,
        height: 24,
    };
    // 基线：无树，真实照片画面。
    let base = capture(&service, region);

    // 从正常入口建树：当前照片 + 半透明黑色覆盖（压暗街景），提交为一次可撤销步。
    service
        .set_layer_composition(Some(tree_with_solid(80)))
        .expect("树设置应被接纳");
    service.commit().expect("提交应成功");
    let doc = service.document().expect("确认文档");
    assert!(
        doc.layer_composition
            .as_ref()
            .is_some_and(lumicraft_core::LayerComposition::is_effective)
    );
    assert_eq!(
        doc.schema,
        lumicraft_core::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION
    );

    // 带树预览：画面被压暗，且帧被接纳（走正式 compile→exec 树求值路径）。
    let dark = capture(&service, region);
    let lum = |img: &lumicraft_io::Srgb8| -> f64 {
        let mut sum = 0u64;
        let mut n = 0u64;
        for px in img.rgba.as_chunks::<4>().0 {
            sum += u64::from(px[0]) + u64::from(px[1]) + u64::from(px[2]);
            n += 3;
        }
        sum as f64 / n.max(1) as f64
    };
    assert!(
        lum(&dark) < lum(&base) - 5.0,
        "纯色覆盖应明显压暗画面 base={} dark={}",
        lum(&base),
        lum(&dark)
    );
}
