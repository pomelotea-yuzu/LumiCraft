//! FIX10 · 任务 13：同一确认配方与依赖装配出片、透明 PNG、冻结层序/版本/非活动网格、
//! 缺件补回、恢复重绑定位与旧票回归。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::similar_names,
    reason = "服务集成测试按场景顺序展开断言"
)]

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use lumicraft_core::{
    AutoSelectKind, CompositionAssetRef, CoverageRect, LayerBlendMode, LayerComposition, LayerKind,
    LayerMaskRef, LayerNode, NodeTransform, PhotoSource, PixelRegion, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, RenderTarget, SolidColor,
};
use lumicraft_io::{Background, ColorDepth, EncodeFormat, EncodeSpec, OutputColor};
use lumicraft_service::archive::StoredRangeObject;
use lumicraft_service::backup::bundle::rebind::{OriginalMapping, rebind_originals};
use lumicraft_service::batch_export::{BatchItemState, BatchStart, ExportScope, OutputSize};
use lumicraft_service::export_finish::OutputOptions;
use lumicraft_service::export_preflight::PreviewView;
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue, PreviewDecision,
    VariantRequest, ViewportSignature,
};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, batch_request, context_for};

static INTENT: AtomicU64 = AtomicU64::new(1);

fn next_intent() -> u64 {
    INTENT.fetch_add(1, Ordering::SeqCst)
}

fn write_rgba(path: &Path, width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) {
    let image = RgbaImage::from_fn(width, height, |x, y| Rgba(pixel(x, y)));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn primary_node(id: u64) -> LayerNode {
    LayerNode {
        id,
        name: "主图".to_string(),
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
    }
}

fn solid_node(id: u64, color: [f32; 3], visible: bool) -> LayerNode {
    LayerNode {
        id,
        name: format!("纯色-{id}"),
        kind: LayerKind::Solid(SolidColor {
            color,
            interpretation: 1,
        }),
        visible,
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

fn managed_node(id: u64, asset: CompositionAssetRef, visible: bool) -> LayerNode {
    LayerNode {
        id,
        name: format!("照片-{id}"),
        kind: LayerKind::Photo(PhotoSource::ManagedImage { asset }),
        visible,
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

fn tree(children: Vec<LayerNode>) -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children = children;
    tree
}

fn confirm_tree(service: &EditorService, tree: LayerComposition) -> u64 {
    let revision = service.revision().unwrap_or(0);
    service
        .confirm_layer_tree(
            Some(tree),
            &context_for(service, Some(revision), Some(next_intent())),
        )
        .unwrap()
        .revision
}

fn mask_ref(object_id: &str, content_id: &str) -> LayerMaskRef {
    LayerMaskRef {
        object_id: object_id.to_string(),
        content_id: content_id.to_string(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    }
}

fn put_mask(
    service: &EditorService,
    object_id: &str,
    source_hex: &str,
    source_size: (u32, u32),
    width: u32,
    height: u32,
    sample: impl Fn(u32, u32) -> f32,
) -> (String, String) {
    let reference = RangeObjectRef {
        object_id: object_id.to_string(),
        kind: RangeKind::Auto(AutoSelectKind::Subject),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        source_size,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: source_size.0,
            y1: source_size.1,
        },
        width,
        height,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    let mut samples = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            samples.push(sample(x, y).clamp(0.0, 1.0));
        }
    }
    let coverage =
        lumicraft_core::build_range_coverage(&reference, width, height, samples.into()).unwrap();
    let content_id = coverage.content_id().to_string();
    let mut stored_ref = reference;
    stored_ref.content_id.clone_from(&content_id);
    let stored = StoredRangeObject::new(stored_ref, &coverage);
    service
        .archive()
        .unwrap()
        .put_range_object(&stored)
        .unwrap();
    (object_id.to_string(), content_id)
}

fn import_asset(
    service: &EditorService,
    root: &Fix10Root,
    name: &str,
    w: u32,
    h: u32,
) -> CompositionAssetRef {
    let path = root.photos().join(name);
    write_rgba(&path, w, h, |_, _| [210, 30, 200, 255]);
    service.import_composition_asset(&path, name).unwrap()
}

fn png_options(depth: ColorDepth) -> OutputOptions {
    OutputOptions {
        encode: EncodeSpec {
            format: EncodeFormat::Png,
            depth,
            color: OutputColor::Srgb,
            background: Background::KeepAlpha,
            quality: 92,
            compression: 6,
        },
        sharpen: false,
        watermark: None,
    }
}

fn flush(service: &EditorService) {
    let state = service.flush_saves(Duration::from_secs(15));
    assert!(
        matches!(state, lumicraft_service::SaveState::Saved { .. }),
        "保存未落定: {state:?}"
    );
}

fn export_single(service: &EditorService, target: &Path, encode: Option<EncodeSpec>) {
    let snapshot = service.committed().unwrap();
    let start = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode,
        })
        .unwrap();
    let ExportStart::Accepted(task) = start else {
        panic!("单张导出槽不应忙");
    };
    service.run_export(task.id).unwrap();
}

fn rgba_at(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

fn is_reddish(pixel: [u8; 4]) -> bool {
    pixel[0] > 150 && pixel[1] < 120 && pixel[2] < 120
}

fn is_greenish(pixel: [u8; 4]) -> bool {
    pixel[1] > 150 && pixel[0] < 130 && pixel[2] < 130
}

fn is_magenta(pixel: [u8; 4]) -> bool {
    pixel[0] > 150 && pixel[2] > 150 && pixel[1] < 120
}

fn mean_luma(path: &Path) -> f64 {
    let img = image::open(path).unwrap().to_rgba8();
    let sum: u64 = img
        .pixels()
        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
        .sum();
    sum as f64 / (f64::from(img.width()) * f64::from(img.height()) * 3.0)
}

fn assert_max_diff(decoded: &RgbaImage, preview_rgba: &[u8], tag: &str) {
    assert_eq!(
        decoded.as_raw().len(),
        preview_rgba.len(),
        "{tag}: 尺寸不符"
    );
    let mut worst = 0u8;
    for (index, pixel) in decoded.pixels().enumerate() {
        for channel in 0..4 {
            let want = preview_rgba[index * 4 + channel];
            worst = worst.max(pixel.0[channel].abs_diff(want));
        }
    }
    assert!(worst <= 2, "{tag}: 成片与确认预览最大通道差 {worst}");
}

fn photo_id_by_name(service: &EditorService, name: &str) -> String {
    let ws = service.workspace_snapshot().unwrap();
    ws.entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap()
        .photo_id
        .clone()
}

fn variant_request(service: &EditorService, name: &str) -> VariantRequest {
    let workspace = service.workspace_snapshot().unwrap();
    let info = service.variant_info();
    VariantRequest {
        workspace_id: workspace.id.clone(),
        photo_id: workspace.current.clone().unwrap(),
        activation_id: service.activation_id(),
        variant_id: info
            .as_ref()
            .map(|v| v.variant_id.clone())
            .filter(|id| !id.is_empty()),
        name: Some(name.to_string()),
        abandon: false,
        target_variant_id: None,
    }
}

fn switch_to(service: &EditorService, target: &str) {
    let workspace = service.workspace_snapshot().unwrap();
    let info = service.variant_info().unwrap();
    service
        .variant_switch(VariantRequest {
            workspace_id: workspace.id.clone(),
            photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            variant_id: Some(info.variant_id),
            name: None,
            abandon: false,
            target_variant_id: Some(target.to_string()),
        })
        .unwrap();
}

fn png_batch(
    service: &EditorService,
    target_dir: &Path,
    scope: ExportScope,
    options: &OutputOptions,
) -> lumicraft_service::batch_export::ExportBatch {
    let req = batch_request(service, target_dir, scope);
    let review =
        serde_json::to_value(service.prepare_output_review(&req, options, None).unwrap()).unwrap();
    let id = review["id"].as_u64().unwrap();
    match service.accept_output_review(&req, id).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("批量导出槽不应忙"),
    }
}

/// 不透明 JPEG 源经位移、隐藏或蒙版产生透明：8 位与 16 位 PNG 都必须保留 alpha，
/// 并与确认预览同配方。
#[test]
fn opaque_jpeg_tree_transparency_keeps_alpha_in_png8_and_png16() {
    let root = Fix10Root::new("export-alpha");
    let service = root.service();
    let photo = root.write_jpeg("source.jpg", 13, 48, 32);
    root.open_group(&service, std::slice::from_ref(&photo));
    let sha = service.current_binding().unwrap().sha256;

    // 位移：主图右移半幅，左半透明。
    let mut shifted = primary_node(2);
    shifted.transform.center_x_permille = 1000;
    let displaced = tree(vec![shifted]);
    // 蒙版：左半覆盖 0，右半 1。
    let (object_id, content_id) =
        put_mask(&service, "alpha-mask", &sha, (48, 32), 48, 32, |x, _| {
            if x < 24 { 0.0 } else { 1.0 }
        });
    let mut masked = primary_node(2);
    masked.mask = Some(mask_ref(&object_id, &content_id));
    let masked_tree = tree(vec![masked]);
    // 隐藏：唯一主图隐藏，全幅透明。
    let mut hidden = primary_node(2);
    hidden.visible = false;
    let hidden_tree = tree(vec![hidden]);

    let spec16 = EncodeSpec {
        format: EncodeFormat::Png,
        depth: ColorDepth::Sixteen,
        color: OutputColor::Srgb,
        background: Background::KeepAlpha,
        quality: 92,
        compression: 6,
    };
    for (tag, current) in [
        ("displace", displaced),
        ("mask", masked_tree),
        ("hide", hidden_tree),
    ] {
        confirm_tree(&service, current);
        let preview = service.export_preview(true).unwrap();
        assert_eq!((preview.width, preview.height), (48, 32));

        let path8 = root.out().join(format!("{tag}-8.png"));
        export_single(&service, &path8, None);
        let bytes8 = std::fs::read(&path8).unwrap();
        assert_eq!(bytes8[24], 8, "{tag}: 8 位 IHDR");
        assert_eq!(bytes8[25], 6, "{tag}: 保留 alpha 的 PNG 必须是 RGBA");
        let decoded8 = image::open(&path8).unwrap().to_rgba8();
        assert_max_diff(&decoded8, &preview.rgba, tag);

        let path16 = root.out().join(format!("{tag}-16.png"));
        export_single(&service, &path16, Some(spec16));
        let bytes16 = std::fs::read(&path16).unwrap();
        assert_eq!(bytes16[24], 16, "{tag}: 16 位 IHDR");
        assert_eq!(bytes16[25], 6, "{tag}: 16 位 PNG 必须保留 alpha");
        let decoded16 = image::open(&path16).unwrap().to_rgba16();
        assert_eq!(decoded16.dimensions(), (48, 32));

        match tag {
            "displace" | "mask" => {
                assert_eq!(rgba_at(&decoded8, 2, 16)[3], 0, "{tag}: 左半应透明");
                assert_eq!(rgba_at(&decoded8, 44, 16)[3], 255, "{tag}: 右半应不透明");
                assert_eq!(decoded16.get_pixel(2, 16)[3], 0, "{tag}: 16 位左半应透明");
                assert_eq!(
                    decoded16.get_pixel(44, 16)[3],
                    65_535,
                    "{tag}: 16 位右半应不透明"
                );
                let preview_px = &preview.rgba[((16 * 48 + 44) * 4) as usize..][..3];
                for (channel, want) in preview_px.iter().enumerate() {
                    let sample8 =
                        u8::try_from((u32::from(decoded16.get_pixel(44, 16)[channel]) + 128) / 257)
                            .unwrap();
                    assert!(
                        sample8.abs_diff(*want) <= 2,
                        "{tag}: 16 位右半通道与预览超差 {sample8} vs {want}"
                    );
                }
            }
            "hide" => {
                assert!(
                    decoded8.pixels().all(|pixel| pixel[3] == 0),
                    "隐藏后 8 位成片应全透明"
                );
                assert!(
                    decoded16.pixels().all(|pixel| pixel[3] == 0),
                    "隐藏后 16 位成片应全透明"
                );
            }
            _ => unreachable!(),
        }
    }
    service.close_archive().unwrap();
}

/// 原票重试沿用同一配方与输出规格：8 位与 16 位 PNG 的透明区域、位深与通道一致。
#[test]
fn retried_ticket_keeps_tree_alpha_and_png_depth() {
    for (tag, depth) in [
        ("retry8", ColorDepth::Eight),
        ("retry16", ColorDepth::Sixteen),
    ] {
        let root = Fix10Root::new(tag);
        let service = root.service();
        let photo = root.write_jpeg("source.jpg", 17, 48, 32);
        root.open_group(&service, std::slice::from_ref(&photo));
        let mut shifted = primary_node(2);
        shifted.transform.center_x_permille = 1000;
        confirm_tree(&service, tree(vec![shifted]));
        flush(&service);

        let blocked = root.root().join("blocked");
        let alternate = root.root().join("alternate");
        std::fs::create_dir_all(&blocked).unwrap();
        std::fs::create_dir_all(&alternate).unwrap();

        let batch = png_batch(&service, &blocked, ExportScope::All, &png_options(depth));
        // 接纳后目标位被占用：执行失败但保留原票可重试。
        std::fs::write(blocked.join("source.png"), b"keep-me").unwrap();
        let failed = service.export_drive(batch.id).unwrap();
        let BatchItemState::Failed {
            retryable, attempt, ..
        } = failed.items[0].state
        else {
            panic!("目标占用必须失败: {:?}", failed.items[0].state);
        };
        assert!(retryable, "目标占用失败可原票重试");

        service
            .export_retry(
                batch.id,
                &failed.items[0].photo_id,
                Some(&alternate),
                Some(attempt),
            )
            .unwrap();
        let done = service.export_drive(batch.id).unwrap();
        assert!(
            matches!(done.items[0].state, BatchItemState::Published { .. }),
            "{done:?}"
        );
        assert_eq!(
            std::fs::read(blocked.join("source.png")).unwrap(),
            b"keep-me",
            "旧目标文件不得被改写"
        );

        let produced = alternate.join("source.png");
        let bytes = std::fs::read(&produced).unwrap();
        assert_eq!(bytes[24], depth.bits(), "{tag}: IHDR 位深");
        assert_eq!(bytes[25], 6, "{tag}: PNG 必须保留 alpha");
        let decoded = image::open(&produced).unwrap().to_rgba8();
        assert_eq!(rgba_at(&decoded, 2, 16)[3], 0, "{tag}: 重试后左半仍透明");
        assert_eq!(
            rgba_at(&decoded, 44, 16)[3],
            255,
            "{tag}: 重试后右半仍不透明"
        );
        service.close_archive().unwrap();
    }
}

/// 编组树：成片与确认预览共用同一配方和依赖，组内素材真实入画。
#[test]
fn grouped_tree_export_matches_confirmed_preview() {
    let root = Fix10Root::new("export-group");
    let service = root.service();
    let photo = root.write_png("photo.png", 41, 40, 30);
    root.open_group(&service, std::slice::from_ref(&photo));
    let asset = import_asset(&service, &root, "badge.png", 12, 12);
    let group = LayerNode {
        id: 10,
        name: "组".to_string(),
        kind: LayerKind::Group,
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform {
            center_x_permille: 700,
            ..NodeTransform::default()
        },
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: vec![managed_node(3, asset, true)],
    };
    confirm_tree(&service, tree(vec![primary_node(2), group]));
    flush(&service);

    let preview = service.export_preview(true).unwrap();
    assert_eq!((preview.width, preview.height), (40, 30));
    let path = root.out().join("grouped.png");
    export_single(&service, &path, None);
    let decoded = image::open(&path).unwrap().to_rgba8();
    assert_max_diff(&decoded, &preview.rgba, "grouped");
    assert!(
        decoded.pixels().any(|pixel| is_magenta(pixel.0)),
        "组内受管素材必须真实入画"
    );
    service.close_archive().unwrap();
}

/// 改层序：在办批次、冷启动续跑、原票重试都必须按冻结时的层序出片。
#[test]
fn reordered_layers_keep_frozen_order_in_flight_and_reopen() {
    const RED: [f32; 3] = [0.9, 0.05, 0.05];
    const GREEN: [f32; 3] = [0.05, 0.8, 0.1];
    let root = Fix10Root::new("export-order");
    let service = root.service();
    let photo = root.write_png("photo.png", 21, 24, 16);
    root.open_group(&service, std::slice::from_ref(&photo));

    // children 后者在上：先绿在上，再红在上。
    let green_top = || tree(vec![solid_node(3, RED, true), solid_node(4, GREEN, true)]);
    let red_top = || tree(vec![solid_node(4, GREEN, true), solid_node(3, RED, true)]);

    // 在办：接纳后改层序，再驱动原批次。
    confirm_tree(&service, green_top());
    flush(&service);
    let out1 = root.root().join("out-inflight");
    std::fs::create_dir_all(&out1).unwrap();
    let BatchStart::Accepted(inflight) = service
        .export_begin(&batch_request(&service, &out1, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    confirm_tree(&service, red_top());
    flush(&service);
    let done = service.export_drive(inflight.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let produced = image::open(out1.join("photo.png")).unwrap().to_rgba8();
    assert!(
        is_greenish(rgba_at(&produced, 12, 8)),
        "在办批次应按冻结层序（绿在上）出片: {:?}",
        rgba_at(&produced, 12, 8)
    );

    // 冷启动：排队后再次改层序再重开续跑，仍按冻结层序（红在上）。
    let out2 = root.root().join("out-reopen");
    std::fs::create_dir_all(&out2).unwrap();
    let BatchStart::Accepted(queued) = service
        .export_begin(&batch_request(&service, &out2, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(queued.id);
    let _ = service.export_drive(queued.id).unwrap();
    let qid = service.export_unfinished().unwrap()[0].batch_id.clone();
    confirm_tree(&service, green_top());
    flush(&service);
    service.close_archive().unwrap();

    let reopened = root.service();
    let batch = reopened.export_continue(&qid).expect("冻结层序可重建");
    let done = reopened.export_drive(batch).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let produced = image::open(out2.join("photo.png")).unwrap().to_rgba8();
    assert!(
        is_reddish(rgba_at(&produced, 12, 8)),
        "重开续跑应按冻结层序（红在上）出片: {:?}",
        rgba_at(&produced, 12, 8)
    );
    reopened.close_archive().unwrap();
}

/// 原票重试：失败后改层序，重试仍按原票冻结层序出片。
#[test]
fn retried_ticket_keeps_frozen_layer_order() {
    const RED: [f32; 3] = [0.9, 0.05, 0.05];
    const GREEN: [f32; 3] = [0.05, 0.8, 0.1];
    let root = Fix10Root::new("export-retry-order");
    let service = root.service();
    let photo = root.write_png("photo.png", 23, 24, 16);
    root.open_group(&service, std::slice::from_ref(&photo));
    confirm_tree(
        &service,
        tree(vec![solid_node(4, GREEN, true), solid_node(3, RED, true)]),
    );
    flush(&service);

    let blocked = root.root().join("blocked");
    let alternate = root.root().join("alternate");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::create_dir_all(&alternate).unwrap();
    std::fs::write(blocked.join("photo.png"), b"keep-me").unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&batch_request(&service, &blocked, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    let failed = service.export_drive(batch.id).unwrap();
    let BatchItemState::Failed {
        retryable, attempt, ..
    } = failed.items[0].state
    else {
        panic!("目标占用必须失败: {:?}", failed.items[0].state);
    };
    assert!(retryable);

    // 失败后改层序为绿在上，原票重试仍按冻结（红在上）出片。
    confirm_tree(
        &service,
        tree(vec![solid_node(3, RED, true), solid_node(4, GREEN, true)]),
    );
    flush(&service);
    service
        .export_retry(
            batch.id,
            &failed.items[0].photo_id,
            Some(&alternate),
            Some(attempt),
        )
        .unwrap();
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let produced = image::open(alternate.join("photo.png")).unwrap().to_rgba8();
    assert!(
        is_reddish(rgba_at(&produced, 12, 8)),
        "原票重试应按冻结层序（红在上）出片: {:?}",
        rgba_at(&produced, 12, 8)
    );
    assert_eq!(
        std::fs::read(blocked.join("photo.png")).unwrap(),
        b"keep-me"
    );
    service.close_archive().unwrap();
}

/// 改版与冻结来源：排队后当前修订前进并另存切换版本，续跑仍按冻结修订的原画面出片。
#[test]
fn frozen_revision_picture_survives_later_save_and_variant_switch() {
    let root = Fix10Root::new("export-frozen-rev");
    let service = root.service();
    let photo = root.write_png("photo.png", 31, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(1.5))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);

    let out = root.root().join("out-frozen");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let queues = service.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    let frozen = &queues[0].items[0];
    assert_eq!(frozen.frozen_revision, Some(1), "应冻结接纳时的确切修订");
    assert!(
        frozen
            .revision_token
            .as_deref()
            .is_some_and(|t| !t.is_empty()),
        "应冻结修订令牌"
    );
    let qid = queues[0].batch_id.clone();

    // 当前修订前进变暗，并另存/切换到新版本（当前画面与冻结来源已完全不同）。
    service
        .set_param("exposure.ev", ParamValue::F32(-1.5))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 2);
    let original_variant = service.variant_info().unwrap().variant_id;
    let created = service
        .variant_save_as(variant_request(&service, "版本 B"))
        .unwrap();
    switch_to(&service, &original_variant);
    switch_to(&service, &created.variant.variant_id);
    flush(&service);
    service.close_archive().unwrap();

    let reopened = root.service();
    let batch = reopened.export_continue(&qid).expect("冻结修订应可重建");
    let done = reopened.export_drive(batch).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let luma = mean_luma(&out.join("photo.png"));
    assert!(
        luma > 140.0,
        "应按冻结 rev1 的提亮画面出片，而不是当前暗画面: luma={luma}"
    );
    reopened.close_archive().unwrap();
}

/// 非活动源网格：活动会话换到不同画幅的另一张照片后，导出与预览仍按该行自己的源画幅装蒙版。
#[test]
fn inactive_source_grid_uses_row_own_frame() {
    let root = Fix10Root::new("export-inactive-grid");
    let service = root.service();
    let wide = root.write_png("a-wide.png", 5, 48, 32);
    let tall = root.write_png("b-tall.png", 9, 24, 16);
    root.open_group(&service, &[wide.clone(), tall.clone()]);
    let wide_id = photo_id_by_name(&service, "a-wide.png");
    let tall_id = photo_id_by_name(&service, "b-tall.png");

    service.activate_photo(&wide_id).unwrap();
    let wide_sha = service.current_binding().unwrap().sha256;
    let (object_id, content_id) = put_mask(
        &service,
        "wide-mask",
        &wide_sha,
        (48, 32),
        48,
        32,
        |x, _| if x < 24 { 0.0 } else { 1.0 },
    );
    let mut node = primary_node(2);
    node.mask = Some(mask_ref(&object_id, &content_id));
    confirm_tree(&service, tree(vec![node]));
    root.flush_saved(&service, 1);

    // 活动会话切到不同画幅的 B；A 成为非活动来源。
    service.activate_photo(&tall_id).unwrap();
    let out = root.root().join("out-grid");
    std::fs::create_dir_all(&out).unwrap();
    let req = batch_request(
        &service,
        &out,
        ExportScope::Selected {
            selected_ids: vec![wide_id.clone()],
        },
    );
    let manifest_id = req.manifest_id;
    let base_revision = req.base_revision;
    let options = png_options(ColorDepth::Eight);
    let review =
        serde_json::to_value(service.prepare_output_review(&req, &options, None).unwrap()).unwrap();
    assert!(
        review["rows"][0]["reason"].is_null(),
        "非活动源蒙版应按自身网格解析: {review}"
    );
    // 非活动行的只读预览同样按该行源画幅装配（先于接纳验证）。
    let preview = service
        .preview_output_row(
            manifest_id,
            &wide_id,
            base_revision,
            OutputSize::Original,
            &options,
            PreviewView {
                region: Some([0, 0, 48, 32]),
                ..PreviewView::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(preview.dimensions, (48, 32));
    assert_eq!(preview.pixels.rgba[(16 * 48 + 2) * 4 + 3], 0);
    assert_eq!(preview.pixels.rgba[(16 * 48 + 44) * 4 + 3], 255);
    let review_id = review["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&req, review_id).unwrap() else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let qid = service.export_unfinished().unwrap()[0].batch_id.clone();
    service.close_archive().unwrap();

    // 冷启动续跑：重开后活动会话仍是不同画幅的 B，原行按自身源网格出片。
    let reopened = root.service();
    root.open_group(&reopened, &[wide.clone(), tall.clone()]);
    let tall_again = photo_id_by_name(&reopened, "b-tall.png");
    reopened.activate_photo(&tall_again).unwrap();
    let resumed = reopened.export_continue(&qid).expect("非活动源网格应可续");
    let done = reopened.export_drive(resumed).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let produced = image::open(out.join("a-wide.png")).unwrap().to_rgba8();
    assert_eq!(produced.dimensions(), (48, 32));
    assert_eq!(rgba_at(&produced, 2, 16)[3], 0, "自身网格左半应被蒙版透明");
    assert_eq!(rgba_at(&produced, 44, 16)[3], 255, "自身网格右半应不透明");
    reopened.close_archive().unwrap();
}

/// 缺件补回：可见依赖缺失只阻塞该行并保留队列；恢复对象后原行可续跑出片。
#[test]
fn missing_layer_tree_dependency_blocks_row_and_recovers_after_restore() {
    let root = Fix10Root::new("export-missing");
    let service = root.service();
    let photo = root.write_png("photo.png", 27, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    let asset = import_asset(&service, &root, "badge.png", 16, 16);
    confirm_tree(
        &service,
        tree(vec![primary_node(2), managed_node(3, asset.clone(), true)]),
    );
    flush(&service);

    let out = root.root().join("out-missing");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let qid = service.export_unfinished().unwrap()[0].batch_id.clone();
    service.close_archive().unwrap();

    // 移走受管素材：续跑时该行受阻并保留原票。
    let asset_path = root.data_root().join(&asset.locator);
    let asset_bytes = std::fs::read(&asset_path).unwrap();
    std::fs::remove_file(&asset_path).unwrap();

    let blocked_run = root.service();
    let error = blocked_run.export_continue(&qid).unwrap_err();
    assert_eq!(error.stable_code(), "service.fault.queue.frozen_none");
    let queues = blocked_run.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1, "受阻行应保留队列");
    let item = &queues[0].items[0];
    assert_eq!(
        item.state,
        lumicraft_service::archive::QueueItemState::Failed
    );
    assert!(
        item.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("composition.asset_missing")),
        "应指出缺失的受管素材: {:?}",
        item.reason
    );
    assert!(
        std::fs::read_dir(&out).unwrap().flatten().next().is_none(),
        "受阻时不得产出成片"
    );
    blocked_run.close_archive().unwrap();

    // 补回同一对象：原行可续并产出含该素材的画面。
    std::fs::write(&asset_path, &asset_bytes).unwrap();
    let restored = root.service();
    let batch = restored.export_continue(&qid).expect("补件后应可续跑");
    let done = restored.export_drive(batch).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let produced = image::open(out.join("photo.png")).unwrap().to_rgba8();
    assert!(
        produced.pixels().any(|pixel| is_magenta(pixel.0)),
        "补回素材后成片应包含该层"
    );
    restored.close_archive().unwrap();
}

/// 复核接纳：缺件行在预检标出原因并按行跳过，其余行照常出片。
#[test]
fn preflight_marks_missing_layer_tree_row_and_other_row_continues() {
    let root = Fix10Root::new("export-preflight-row");
    let service = root.service();
    let broken = root.write_png("a-broken.png", 33, 24, 16);
    let fine = root.write_png("b-fine.png", 35, 24, 16);
    root.open_group(&service, &[broken.clone(), fine.clone()]);
    let broken_id = photo_id_by_name(&service, "a-broken.png");
    service.activate_photo(&broken_id).unwrap();
    let missing = CompositionAssetRef {
        content_id: "missing-content".to_string(),
        width: 4,
        height: 4,
        interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
        operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
        byte_sha256: "missing-sha".to_string(),
        locator: "composition-assets/missing.png".to_string(),
        builtin: String::new(),
    };
    confirm_tree(
        &service,
        tree(vec![primary_node(2), managed_node(3, missing, true)]),
    );
    flush(&service);
    let fine_id = photo_id_by_name(&service, "b-fine.png");
    service.activate_photo(&fine_id).unwrap();

    let out = root.root().join("out-preflight");
    std::fs::create_dir_all(&out).unwrap();
    let req = batch_request(&service, &out, ExportScope::All);
    let review = serde_json::to_value(
        service
            .prepare_output_review(&req, &png_options(ColorDepth::Eight), None)
            .unwrap(),
    )
    .unwrap();
    let rows = review["rows"].as_array().unwrap();
    let broken_row = rows
        .iter()
        .find(|row| row["photoId"] == broken_id.as_str())
        .unwrap();
    assert!(
        broken_row["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("composition.asset_missing")),
        "复核应标出缺件原因: {broken_row}"
    );
    let fine_row = rows
        .iter()
        .find(|row| row["photoId"] == fine_id.as_str())
        .unwrap();
    assert!(fine_row["reason"].is_null(), "另一行不应受阻: {fine_row}");

    let review_id = review["id"].as_u64().unwrap();
    let BatchStart::Accepted(batch) = service.accept_output_review(&req, review_id).unwrap() else {
        panic!("批量导出槽不应忙");
    };
    let done = service.export_drive(batch.id).unwrap();
    let broken_item = done
        .items
        .iter()
        .find(|item| item.photo_id == broken_id)
        .unwrap();
    assert!(
        matches!(broken_item.state, BatchItemState::Skipped { .. }),
        "缺件行应按预检原因跳过: {:?}",
        broken_item.state
    );
    let fine_item = done
        .items
        .iter()
        .find(|item| item.photo_id == fine_id)
        .unwrap();
    assert!(
        matches!(fine_item.state, BatchItemState::Published { .. }),
        "其余行应照常出片: {done:?}"
    );
    assert!(out.join("b-fine.png").is_file());
    assert!(!out.join("a-broken.png").exists());
    service.close_archive().unwrap();
}

/// 旧票无冻结修订但令牌仍可还原：按令牌核验原修订继续出片。
#[test]
fn legacy_ticket_without_frozen_revision_continues_when_token_resolves() {
    let root = Fix10Root::new("export-legacy-token");
    let service = root.service();
    let photo = root.write_png("photo.png", 37, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let out = root.root().join("out-legacy");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let qid = service.export_unfinished().unwrap()[0].batch_id.clone();
    service.close_archive().unwrap();

    // 旧格式票：去掉冻结修订字段，只保留令牌。
    strip_frozen_revision(&root, &qid);

    let reopened = root.service();
    let batch = reopened
        .export_continue(&qid)
        .expect("令牌可核验的旧票应可续");
    let done = reopened.export_drive(batch).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    assert!(out.join("photo.png").is_file());
    reopened.close_archive().unwrap();
}

/// 票带令牌但查不到：当前修订前进后不得用当前修订顶替，该行受阻并保留原票。
#[test]
fn ticket_with_token_that_cannot_resolve_blocks_instead_of_using_current_revision() {
    let root = Fix10Root::new("export-stale-token");
    let service = root.service();
    let photo = root.write_png("photo.png", 39, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let out = root.root().join("out-stale");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let qid = service.export_unfinished().unwrap()[0].batch_id.clone();
    service.close_archive().unwrap();

    strip_frozen_revision(&root, &qid);

    // 当前修订前进：archived 修订令牌被新保存替换，旧令牌不再可查。
    let advancing = root.service();
    root.open_group(&advancing, std::slice::from_ref(&photo));
    advancing
        .set_param("exposure.ev", ParamValue::F32(-1.0))
        .unwrap();
    advancing.commit().unwrap();
    root.flush_saved(&advancing, 2);
    advancing.close_archive().unwrap();

    let reopened = root.service();
    let error = reopened.export_continue(&qid).unwrap_err();
    assert_eq!(error.stable_code(), "service.fault.queue.frozen_none");
    let queues = reopened.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1, "无法核验原修订的行应保留原票");
    let item = &queues[0].items[0];
    assert_eq!(
        item.state,
        lumicraft_service::archive::QueueItemState::Failed
    );
    assert_eq!(
        item.reason.as_deref(),
        Some("service.stale.queue.revision_unverifiable"),
        "应指出冻结令牌不可核验，而不是改用当前修订"
    );
    assert!(
        std::fs::read_dir(&out).unwrap().flatten().next().is_none(),
        "不得用当前修订顶替出片"
    );
    reopened.close_archive().unwrap();
}

/// 同摘要不同源：两张同字节照片各按自身修法与稳定身份续跑；原路径失联受阻，
/// 恢复重绑后按 `source_id` 找回各自新定位。
#[test]
fn same_digest_sources_keep_own_identity_and_follow_rebind() {
    let root = Fix10Root::new("export-twins");
    let (a, b) = root.write_twins("a.png", "b.png");
    let old_a = std::fs::canonicalize(&a).unwrap();
    let old_b = std::fs::canonicalize(&b).unwrap();
    let (sha, qid) = {
        let service = root.service();
        root.open_group(&service, &[a.clone(), b.clone()]);
        let id_a = photo_id_by_name(&service, "a.png");
        let id_b = photo_id_by_name(&service, "b.png");
        service.activate_photo(&id_a).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(1.5))
            .unwrap();
        service.commit().unwrap();
        root.flush_saved(&service, 1);
        service.activate_photo(&id_b).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(-1.5))
            .unwrap();
        service.commit().unwrap();
        root.flush_saved(&service, 1);

        let out = root.root().join("out-twins");
        std::fs::create_dir_all(&out).unwrap();
        let BatchStart::Accepted(batch) = service
            .export_begin(&batch_request(&service, &out, ExportScope::All))
            .unwrap()
        else {
            panic!("批量导出槽不应忙");
        };
        service.export_stop(batch.id);
        let _ = service.export_drive(batch.id).unwrap();
        let queues = service.export_unfinished().unwrap();
        assert_eq!(queues.len(), 1);
        assert_eq!(queues[0].items.len(), 2, "两张同字节照片应各有队列行");
        let first = queues[0].items[0].source_id;
        let second = queues[0].items[1].source_id;
        assert!(first.is_some() && second.is_some(), "应记录归档稳定身份");
        assert_ne!(first, second, "两张同字节照片各有独立稳定身份");
        let sha = service.current_binding().unwrap().sha256;
        let qid = queues[0].batch_id.clone();
        service.close_archive().unwrap();
        (sha, qid)
    };

    // 原路径失联（尚未重绑）：每行按自身身份受阻，不拿另一张顶替，也不出片。
    let moved = root.root().join("moved");
    std::fs::create_dir_all(&moved).unwrap();
    let new_a = moved.join("a.png");
    let new_b = moved.join("b.png");
    std::fs::rename(&a, &new_a).unwrap();
    std::fs::rename(&b, &new_b).unwrap();
    let moved_a = std::fs::canonicalize(&new_a).unwrap();
    let moved_b = std::fs::canonicalize(&new_b).unwrap();

    let blocked_run = root.service();
    let error = blocked_run.export_continue(&qid).unwrap_err();
    assert_eq!(error.stable_code(), "service.fault.queue.frozen_none");
    let queues = blocked_run.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert!(
        queues[0]
            .items
            .iter()
            .all(|item| item.state == lumicraft_service::archive::QueueItemState::Failed),
        "失联行应逐行受阻: {:?}",
        queues[0].items
    );
    assert!(
        std::fs::read_dir(root.root().join("out-twins"))
            .unwrap()
            .flatten()
            .next()
            .is_none(),
        "受阻时不得用其他同摘要路径出片"
    );
    blocked_run.close_archive().unwrap();

    // 走正式恢复重绑：更新定位、保留 source_id 与版本身份。
    {
        use std::os::unix::ffi::OsStrExt;
        let db = root.workspace().join("lumicraft.edits.sqlite3");
        let mappings = vec![
            OriginalMapping {
                old_path: old_a.as_os_str().as_bytes().to_vec(),
                sha256: sha.clone(),
                new_path: moved_a.as_os_str().as_bytes().to_vec(),
                verified: true,
            },
            OriginalMapping {
                old_path: old_b.as_os_str().as_bytes().to_vec(),
                sha256: sha.clone(),
                new_path: moved_b.as_os_str().as_bytes().to_vec(),
                verified: true,
            },
        ];
        let report = rebind_originals(&db, &mappings).unwrap();
        assert!(report.photo_source_rows >= 2, "重绑应更新两条来源");
        assert!(report.photo_edit_rows >= 2, "重绑应更新两条版本");
    }

    let resumed = root.service();
    let batch = resumed.export_continue(&qid).expect("重绑后应按原身份可续");
    let done = resumed.export_drive(batch).unwrap();
    assert!(
        done.items
            .iter()
            .all(|item| matches!(item.state, BatchItemState::Published { .. })),
        "{done:?}"
    );
    let out = root.root().join("out-twins");
    let bright = mean_luma(&out.join("a.png"));
    let dark = mean_luma(&out.join("b.png"));
    assert!(
        bright > dark + 20.0,
        "两张同字节照片应各按自身冻结修法出片: bright={bright} dark={dark}"
    );
    resumed.close_archive().unwrap();
}

/// 在目标版本前先写回旧票缺少冻结修订字段的队列载荷（模拟旧格式票）。
fn strip_frozen_revision(root: &Fix10Root, batch_id: &str) {
    let conn = root.sqlite();
    let payload: String = conn
        .query_row(
            "SELECT payload FROM export_queue WHERE batch_id = ?1",
            [batch_id],
            |row| row.get(0),
        )
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    let item = value["items"][0].as_object_mut().unwrap();
    item.remove("frozenRevision");
    assert!(
        item.get("revisionToken")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|token| !token.is_empty()),
        "旧票夹具应保留非空冻结令牌"
    );
    conn.execute(
        "UPDATE export_queue SET payload = ?1 WHERE batch_id = ?2",
        rusqlite::params![value.to_string(), batch_id],
    )
    .unwrap();
}

/// 单张导出依赖缺件时不得留下占据导出位的在办票。
#[test]
fn single_export_dependency_failure_releases_export_slot() {
    let root = Fix10Root::new("export-slot");
    let service = root.service();
    let photo = root.write_png("photo.png", 43, 24, 16);
    root.open_group(&service, std::slice::from_ref(&photo));
    let missing = CompositionAssetRef {
        content_id: "missing-content".to_string(),
        width: 4,
        height: 4,
        interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
        operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
        byte_sha256: "missing-sha".to_string(),
        locator: "composition-assets/missing.png".to_string(),
        builtin: String::new(),
    };
    confirm_tree(
        &service,
        tree(vec![primary_node(2), managed_node(3, missing, true)]),
    );
    let snapshot = service.committed().unwrap();
    let target = root.out().join("slot.png");
    let error = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap_err();
    assert!(
        error.stable_code().contains("composition.asset_missing"),
        "{error}"
    );
    assert!(!service.export_busy(), "依赖缺件不得留在办票占据导出位");
    assert!(!target.exists());
    // 修复后同一导出位仍可正常接纳其他操作。
    confirm_tree(&service, tree(vec![primary_node(2)]));
    export_single(&service, &target, None);
    assert!(target.is_file());
    service.close_archive().unwrap();
}

/// FIX10 · 任务23：图层树分带导出只完整求值一次，各带从共享整幅帧裁行，不再逐带重算。
#[test]
fn layer_tree_banded_export_reuses_one_full_evaluation() {
    let root = Fix10Root::new("export-tree-bands");
    let service = root.service();
    let photo = root.write_rgba("tall.png", 64, 1100, |x, y| {
        [
            u8::try_from((x * 3) % 256).unwrap_or(0),
            u8::try_from((y / 5) % 256).unwrap_or(0),
            80,
            255,
        ]
    });
    root.open_group(&service, std::slice::from_ref(&photo));
    confirm_tree(
        &service,
        tree(vec![primary_node(2), solid_node(3, [0.1, 0.2, 0.3], true)]),
    );
    flush(&service);
    let preview = service.export_preview(true).unwrap();
    let target = root.out().join("bands.png");
    lumicraft_core::lens_metrics_reset();
    lumicraft_core::lens_metrics_enable();
    export_single(&service, &target, None);
    let metrics = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    assert_eq!(metrics.tree_compose, 1, "图层树整幅只求值一次");
    assert_eq!(metrics.tree_full_recompute, 0, "不得逐带重算整幅");
    assert!(
        metrics.tree_band_from_frame >= 2,
        "多带应从共享整幅帧裁行: {}",
        metrics.tree_band_from_frame
    );
    let decoded = image::open(&target).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (64, 1100));
    assert_eq!((preview.width, preview.height), (64, 1100));
    assert_max_diff(&decoded, &preview.rgba, "banded-tree");
    assert_eq!(rgba_at(&decoded, 32, 0), rgba_at(&decoded, 32, 550));
    assert_eq!(rgba_at(&decoded, 32, 550), rgba_at(&decoded, 32, 1099));
    assert_eq!(rgba_at(&decoded, 32, 550)[3], 255);
    service.close_archive().unwrap();
}

fn preview_fit(service: &EditorService, edge: u32) -> lumicraft_io::Srgb8 {
    let viewport = ViewportSignature {
        width: edge,
        height: edge,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let decision = service
        .request_preview(
            next_intent(),
            viewport,
            RenderTarget::Fit {
                width: edge,
                height: edge,
            },
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap().pixels
}

fn preview_pixel(image: &lumicraft_io::Srgb8, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * image.width + x) * 4) as usize;
    [
        image.rgba[index],
        image.rgba[index + 1],
        image.rgba[index + 2],
        image.rgba[index + 3],
    ]
}

/// FIX10 · 任务23：适窗快路不得绕过图层树，也不得把照片曝光施加在合成结果之后；
/// 区域预览不得按块重算整幅图层树。
#[test]
fn layer_tree_fit_preview_keeps_tree_and_exposure_order() {
    let root = Fix10Root::new("layer-preview-tree");
    let service = root.service();
    let photo = root.write_rgba("blue.png", 1024, 1024, |_, _| [20, 40, 200, 255]);
    root.open_group(&service, std::slice::from_ref(&photo));
    confirm_tree(
        &service,
        tree(vec![primary_node(2), solid_node(3, [0.2, 0.2, 0.2], true)]),
    );
    let first = preview_fit(&service, 1024);
    let (cx, cy) = (first.width / 2, first.height / 2);
    let before = preview_pixel(&first, cx, cy);
    assert!(
        before[0].abs_diff(before[2]) <= 3 && before[1].abs_diff(before[2]) <= 3,
        "适窗预览必须包含图层树中的纯色覆盖: {before:?}"
    );
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let second = preview_fit(&service, 1024);
    let after = preview_pixel(&second, second.width / 2, second.height / 2);
    assert!(
        after[0].abs_diff(before[0]) <= 1,
        "照片曝光不得改变不透明纯色层: {before:?} -> {after:?}"
    );

    lumicraft_core::lens_metrics_reset();
    lumicraft_core::lens_metrics_enable();
    let decision = service
        .request_preview(
            next_intent(),
            ViewportSignature {
                width: 1024,
                height: 1024,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
            RenderTarget::Region(PixelRegion {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            }),
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap();
    let metrics = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    assert_eq!(metrics.tree_compose, 1, "区域预览只完整求值一次图层树");
    assert_eq!(metrics.tree_full_recompute, 0);
    service.close_archive().unwrap();
}
