//! V4-10/6 · 同步逐项影响：真实内容差异、跳过原因与写入结果一致。
//! 只验证本 Change 新增的影响清单与创意/LUT/段合并；既有同步矩阵沿用各 Change 证据。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::too_many_lines
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BandAdjust, ColorGrade, CreativeStyleSegment, CropRect, CurveChannel, CurveInterpolation,
    CurvePoint, FilmComponent, FilmStyle, GradientMap, HueBand, LightColorGroups,
    LightColorSegment, StyleComponent, StyleRange, StyleStop, ToneCurve, spec_for_str,
};
use lumicraft_service::sync::{SyncRowChoice, SyncRowConflictAction};
use lumicraft_service::sync_segments::SegmentSyncOptions;
use lumicraft_service::{EditPatch, EditorService, ParamValue, SyncOutcome, SyncRequest};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-v410-impact-{tag}-{nanos}-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |x, _y| {
        image::Rgba([shade + (x % 20) as u8, 30, 40, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn group(dir: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&[dir.to_path_buf()]).unwrap();
    service
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn set_value(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
}

fn apply_patch(service: &EditorService, patch: EditPatch) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, &[patch]).unwrap();
    service.draft_commit(token).unwrap();
}

#[derive(Default)]
struct Selection<'a> {
    keys: &'a [&'a str],
    light: &'a [&'a str],
    film: &'a [&'a str],
    creative: &'a [&'a str],
    geometry: bool,
}

fn request(service: &EditorService, targets: Vec<String>, sel: &Selection<'_>) -> SyncRequest {
    SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id.clone(),
        source_photo_id: service
            .workspace_snapshot()
            .unwrap()
            .current
            .clone()
            .unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: targets,
        keys: sel.keys.iter().map(|key| (*key).to_string()).collect(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection {
            keys: sel.film.iter().map(|key| (*key).to_string()).collect(),
        },
        light_color_keys: sel.light.iter().map(|key| (*key).to_string()).collect(),
        segments: SegmentSyncOptions {
            raw_develop: false,
            geometry: sel.geometry,
        },
        auto_mask_ids: Vec::new(),
        creative_keys: sel.creative.iter().map(|key| (*key).to_string()).collect(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn creative_gradient() -> CreativeStyleSegment {
    CreativeStyleSegment {
        color: Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 55,
                },
                range: StyleRange::whole_image(),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [0, 0, 0],
                    },
                    StyleStop {
                        position: 1000,
                        color: [255, 255, 255],
                    },
                ],
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn impact_of<'a>(row: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    row["impact"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == key)
        .unwrap_or_else(|| panic!("missing impact {key}"))
}

#[test]
fn preview_impact_reports_actual_merge_differences_and_writes_them() {
    let dir = temp_dir("diff");
    for (name, shade) in [("a.png", 20), ("b.png", 60), ("c.png", 100)] {
        std::fs::write(dir.join(name), png(8, 8, shade)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);

    set_value(&service, "exposure.ev", 0.5);
    set_value(&service, "tone.contrast", 0.4);
    let curve = ToneCurve {
        interpolation: CurveInterpolation::Linear,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    apply_patch(
        &service,
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(curve),
        },
    );
    let mut film = FilmStyle::initial();
    film.grain = FilmComponent {
        enabled: true,
        strength_percent: 45,
    };
    service.set_film_style(Some(film)).unwrap();
    service
        .set_creative_style(Some(creative_gradient()))
        .unwrap();

    service.activate_photo(&b).unwrap();
    set_value(&service, "exposure.ev", 0.1);
    set_value(&service, "tone.contrast", 0.4);
    set_value(&service, "color.vibrance", 0.3);
    service.activate_photo(&a).unwrap();

    let mut req = request(
        &service,
        vec![b.clone(), c.clone()],
        &Selection {
            keys: &["exposure.ev", "tone.contrast", "color.vibrance"],
            light: &["light.curve.rgb"],
            film: &["style.film_grain"],
            creative: &["style.color.gradient"],
            geometry: false,
        },
    );
    req.row_actions = vec![SyncRowChoice {
        photo_id: b.clone(),
        variant_id: None,
        action: SyncRowConflictAction::Replace,
    }];
    let preview = service.sync_preview(&req, &[]).unwrap();
    let value = serde_json::to_value(&preview).unwrap();
    let rows = value["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);

    assert_eq!(impact_of(&rows[0], "exposure.ev")["status"], "replace");
    assert_eq!(impact_of(&rows[0], "tone.contrast")["status"], "keep");
    assert_eq!(impact_of(&rows[0], "color.vibrance")["status"], "reset");
    assert_eq!(impact_of(&rows[0], "light.curve.rgb")["status"], "add");
    assert_eq!(impact_of(&rows[0], "style.film_grain")["status"], "add");
    assert_eq!(impact_of(&rows[0], "style.color.gradient")["status"], "add");

    assert_eq!(impact_of(&rows[1], "exposure.ev")["status"], "add");
    assert_eq!(impact_of(&rows[1], "tone.contrast")["status"], "add");
    assert_eq!(impact_of(&rows[1], "color.vibrance")["status"], "keep");
    assert_eq!(impact_of(&rows[1], "light.curve.rgb")["status"], "add");

    let job = service.sync_begin_preview(preview.token).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );

    service.activate_photo(&b).unwrap();
    let doc = service.document().unwrap();
    let exposure_key = spec_for_str("exposure.ev").unwrap().key.clone();
    assert!((doc.global.f32(&exposure_key) - 0.5).abs() < 1e-5);
    let contrast_key = spec_for_str("tone.contrast").unwrap().key.clone();
    assert!(
        (doc.global.f32(&contrast_key) - 0.4).abs() < 1e-5,
        "同值项保留目标已有值"
    );
    assert!(
        !doc.global
            .contains(&spec_for_str("color.vibrance").unwrap().key),
        "复位写入默认值"
    );
    assert!(
        doc.curves
            .rgb
            .as_ref()
            .is_some_and(|curve| !curve.is_identity())
    );
    assert!(
        doc.film_style
            .is_some_and(|style| { style.grain.enabled && style.grain.strength_percent == 45 })
    );
    assert!(
        doc.creative_style
            .as_ref()
            .and_then(|segment| segment.color.as_ref())
            .and_then(|color| color.gradient.as_ref())
            .is_some()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn preview_impact_marks_paused_group_positioned_effect_and_grid_mismatch_skips() {
    let dir = temp_dir("skip");
    std::fs::write(dir.join("a.png"), png(8, 8, 20)).unwrap();
    std::fs::write(dir.join("b.png"), png(16, 8, 60)).unwrap();
    std::fs::write(dir.join("c.png"), png(8, 8, 100)).unwrap();
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);

    set_value(&service, "exposure.ev", 0.3);
    apply_patch(
        &service,
        EditPatch::LightColor(Some(LightColorSegment {
            groups: LightColorGroups {
                split: false,
                ..LightColorGroups::default()
            },
            ..LightColorSegment::default()
        })),
    );
    apply_patch(
        &service,
        EditPatch::ColorBand {
            band: HueBand::Red,
            adjust: BandAdjust {
                hue_shift: 9,
                saturation: 0,
                lightness: 0,
            },
        },
    );
    apply_patch(
        &service,
        EditPatch::Crop(Some(CropRect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        })),
    );
    let mut spot = creative_gradient();
    spot.effects = Some(lumicraft_core::EffectStack {
        spot: Some(lumicraft_core::LightSpot {
            component: StyleComponent {
                enabled: true,
                strength_percent: 30,
            },
            color: [255, 255, 255],
            shape: lumicraft_core::LightShape::default(),
        }),
        ..Default::default()
    });
    service.set_creative_style(Some(spot)).unwrap();

    let req = request(
        &service,
        vec![b.clone(), c.clone()],
        &Selection {
            keys: &["exposure.ev"],
            light: &["light.band.red"],
            creative: &["style.fx.spot"],
            geometry: true,
            ..Selection::default()
        },
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    let value = serde_json::to_value(&preview).unwrap();
    let rows = value["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);

    let paused = impact_of(&rows[0], "light.band.red");
    assert_eq!(paused["status"], "skip");
    assert_eq!(paused["reason"], "light.group_paused");
    let positioned = impact_of(&rows[0], "style.fx.spot");
    assert_eq!(positioned["status"], "skip");
    assert_eq!(positioned["reason"], "style.positioned");
    let mismatch = impact_of(&rows[0], "segment.geometry");
    assert_eq!(mismatch["status"], "skip");
    assert_eq!(mismatch["reason"], "geometry.grid_mismatch");
    assert_eq!(impact_of(&rows[0], "exposure.ev")["status"], "add");

    assert_eq!(impact_of(&rows[1], "exposure.ev")["status"], "add");
    assert_eq!(impact_of(&rows[1], "segment.geometry")["status"], "add");

    // 跨画幅目标保留原构图，兼容目标写入构图。
    let job = service.sync_begin_preview(preview.token).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );
    service.activate_photo(&b).unwrap();
    assert_eq!(
        service.document().unwrap().crop,
        None,
        "不相容目标保留原构图"
    );
    service.activate_photo(&c).unwrap();
    assert_eq!(
        service.document().unwrap().crop,
        Some(CropRect {
            x: 0,
            y: 0,
            width: 4,
            height: 4
        })
    );
    service.activate_photo(&a).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
