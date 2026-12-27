//! V4-14/15 · v2 创意段存档、快照、兼容导入、冻结票版本与跨片补丁语义。
#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::field_reassign_with_default
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION, CREATIVE_STYLE_V2_ENGINE_VERSION, ColorGrade,
    CreativeStylePatch, CreativeStyleSegment, DEFAULT_COLOR_ORDER, Duotone, EffectStack,
    GlowExtension, GradientMap, LUT_STACK_ENGINE_VERSION, STYLE_TICKS, SoftFocus, StyleComponent,
    StyleRange, StyleStop,
};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v414-v2-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn write_png(path: &PathBuf) {
    let img = RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba([x as u8 * 7, y as u8 * 7, 120, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn v2_style() -> CreativeStyleSegment {
    let seg = CreativeStyleSegment {
        version: 2,
        color_order: DEFAULT_COLOR_ORDER
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        color: Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 35,
                },
                range: StyleRange::whole_image(),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [28, 30, 72],
                    },
                    StyleStop {
                        position: STYLE_TICKS,
                        color: [244, 224, 190],
                    },
                ],
            }),
            ..ColorGrade::default()
        }),
        effects: Some(EffectStack {
            soft_focus: Some(SoftFocus {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 35,
                },
                radius: 6,
            }),
            glow_ext: Some(GlowExtension {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 35,
                },
                threshold: 720,
                radius: 12,
            }),
            ..EffectStack::default()
        }),
    };
    seg.validate().unwrap();
    seg
}

#[test]
fn v2_persists_reopens_and_preserves_source_and_frozen_engine() {
    let d = dir("persist");
    let src = d.join("source.png");
    write_png(&src);
    let before = fs::read(&src).unwrap();
    let workspace = d.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open(&src).unwrap();
    let v1 = service.commit().unwrap();
    assert_eq!(
        v1.versions.engine,
        lumicraft_core::ENGINE_VERSION,
        "未加创意段仍用基础标签"
    );

    let seg = v2_style();
    service.set_creative_style(Some(seg.clone())).unwrap();
    let snap = service.commit().unwrap();
    assert_eq!(snap.versions.engine, CREATIVE_STYLE_V2_ENGINE_VERSION);
    assert_eq!(snap.creative_style.as_ref().unwrap().version, 2);
    let frozen_doc = service.document().unwrap().to_json().unwrap();
    assert_eq!(fs::read(&src).unwrap(), before, "原片字节不变");

    // 入队后改顺序/色标，冻结文档与引擎标签不受影响。
    let mut next = seg.clone();
    next.color_order.swap(2, 3);
    next.color
        .as_mut()
        .unwrap()
        .gradient
        .as_mut()
        .unwrap()
        .stops[0]
        .color = [9, 9, 9];
    service.set_creative_style(Some(next)).unwrap();
    let changed = service.commit().unwrap();
    assert_eq!(changed.versions.engine, CREATIVE_STYLE_V2_ENGINE_VERSION);
    let frozen = lumicraft_core::EditDocument::from_json(&frozen_doc).unwrap();
    assert_eq!(
        snap.versions.for_document(&frozen).engine,
        CREATIVE_STYLE_V2_ENGINE_VERSION,
        "旧冻结票按原语义"
    );
    assert_eq!(frozen.creative_style, Some(seg), "冻结文档不随后续编辑变化");

    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open(&src).unwrap();
    let style = reopened.creative_style().unwrap();
    assert_eq!(style.version, 2, "v2 段重开保持语义版本");
    assert_eq!(
        reopened.committed().unwrap().versions.engine,
        CREATIVE_STYLE_V2_ENGINE_VERSION
    );
}

#[test]
fn v2_engine_tag_precedes_lut_stack_and_smooth_curve() {
    let d = dir("derive");
    let src = d.join("source.png");
    write_png(&src);
    let service = EditorService::new();
    service.attach_archive(&d.join("workspace")).unwrap();
    service.open(&src).unwrap();

    let mut doc = lumicraft_core::EditDocument::default();
    doc.lut_stack = Some(lumicraft_core::LutStackSegment {
        version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
        entries: Vec::new(),
    });
    doc.creative_style = Some(v2_style());
    let mut versions = service.committed().unwrap().versions;
    versions.engine = CREATIVE_STYLE_V2_ENGINE_VERSION.to_string();
    assert_eq!(
        doc.effective_schema(),
        CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(
        versions.for_document(&doc).engine,
        CREATIVE_STYLE_V2_ENGINE_VERSION
    );

    doc.creative_style = Some({
        let mut old = v2_style();
        old.version = 1;
        old
    });
    assert_eq!(
        versions.for_document(&doc).engine,
        LUT_STACK_ENGINE_VERSION,
        "旧段与有序 LUT 共存仍用旧标签"
    );
}

#[test]
fn cross_photo_patch_keeps_semantics_and_target_order() {
    let mut v2 = v2_style();
    v2.color.as_mut().unwrap().duotone = Some(Duotone {
        component: StyleComponent {
            enabled: true,
            strength_percent: 50,
        },
        range: StyleRange::whole_image(),
        shadow: [20, 30, 40],
        highlight: [210, 200, 190],
        balance: 500,
        transition: 320,
    });
    let keys = vec!["style.color.duotone".to_string()];
    let new_patch = CreativeStylePatch::capture(Some(&v2), &keys).unwrap();
    assert_eq!(new_patch.version, Some(2), "v2 源补丁带语义标记");

    let mut old_target = CreativeStyleSegment::default();
    old_target.color_order.swap(2, 4);
    let merged = new_patch.clone().merge(Some(old_target.clone())).unwrap();
    assert_eq!(merged.version, 2, "新补丁升级旧目标");
    assert_eq!(merged.color_order, old_target.color_order, "目标顺序保留");
    assert_eq!(
        merged.color.as_ref().unwrap().duotone,
        v2.color.as_ref().unwrap().duotone
    );
    assert_eq!(
        merged.color.as_ref().unwrap().gradient,
        None,
        "未选项不串入"
    );

    let mut old_source = v2.clone();
    old_source.version = 1;
    let old_patch = CreativeStylePatch::capture(Some(&old_source), &keys).unwrap();
    assert_eq!(old_patch.version, None, "旧补丁无新语义标记");
    assert_eq!(
        old_patch
            .clone()
            .merge(Some(merged.clone()))
            .unwrap()
            .version,
        2,
        "旧补丁不降级目标"
    );
    assert_eq!(CreativeStylePatch::capture(Some(&old_source), &[]), None);
    assert_eq!(
        old_patch
            .clone()
            .merge(Some(old_target.clone()))
            .unwrap()
            .version,
        1,
        "目标无段时按补丁原语义"
    );
}
