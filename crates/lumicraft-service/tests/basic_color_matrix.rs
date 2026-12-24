//! V4-08/3.1–3.2 · 十四项基础光色的可重放服务矩阵。
//! 记录控件值、确认修订、实际成片与导出 PNG 逐像素回读；覆盖中性、正负中间档、
//! 合法两端、复位、撤销重做、白平衡/曝光在组停用时的保留，以及白色色阶的亮部前提。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::manual_let_else,
    clippy::float_cmp,
    clippy::match_wildcard_for_single_variants,
    clippy::chunks_exact_to_as_chunks,
    reason = "集成夹具按像素坐标与固定参数档位构造，断言可直接比较 8 位结果"
)]

use lumicraft_core::{
    C05_KEYS, EditDocument, LightColorGroups, LightColorSegment, ParamValue, spec_for_str,
};
use lumicraft_service::{EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-v408-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn clamp8(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// 合成样片：高光/暗部/饱和度色块/薄雾与细纹在同一张图内，供十四项算子逐项作用。
fn write_rich(path: &Path) {
    let size = 64u32;
    let mut image = image::RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 / 63.0;
            let stripe = if (x + y) % 2 == 0 { 4.0 } else { -4.0 };
            let (r, g, b) = if y < 14 {
                // 高光带：亮度越过 0.78 线性起效点，带细纹。
                let base = 212.0 + 40.0 * fx + stripe;
                (base, base * 0.98, base * 0.94)
            } else if y < 28 {
                // 暗部带：15..95 带局部结构。
                let base = 24.0 + 62.0 * fx + if y % 3 == 0 { 6.0 } else { -3.0 };
                (base * 0.92, base, base * 1.06)
            } else if y < 42 {
                // 上半饱和色块、下半低饱和柔和色块。
                let block = (x / 8) % 4;
                let color = match block {
                    0 => (230.0, 40.0, 40.0),
                    1 => (40.0, 200.0, 60.0),
                    2 => (50.0, 80.0, 230.0),
                    _ => (230.0, 200.0, 50.0),
                };
                let saturation = if y < 35 { 0.95 } else { 0.28 };
                let gray = 128.0;
                (
                    gray + (color.0 - gray) * saturation,
                    gray + (color.1 - gray) * saturation,
                    gray + (color.2 - gray) * saturation,
                )
            } else {
                // 薄雾带：低对比明亮区域，内嵌一块较暗结构供去雾与清晰度作用。
                let haze = 196.0 + 22.0 * fx + if (x / 4 + y / 4) % 2 == 0 { 2.0 } else { -2.0 };
                if (20..36).contains(&x) && (48..60).contains(&y) {
                    (74.0, 79.0, 84.0)
                } else {
                    (haze, haze * 1.01, haze * 0.97)
                }
            };
            image.put_pixel(x, y, image::Rgba([clamp8(r), clamp8(g), clamp8(b), 255]));
        }
    }
    image.save(path).unwrap();
}

/// 缺少亮部的暗调样片：线性亮度低于白色色阶起效点。
fn write_low(path: &Path) {
    let size = 48u32;
    let mut image = image::RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let base = 40.0 + 90.0 * (x as f32 / 47.0) + if (x + y) % 2 == 0 { 3.0 } else { -3.0 };
            image.put_pixel(
                x,
                y,
                image::Rgba([clamp8(base), clamp8(base * 0.98), clamp8(base * 0.95), 255]),
            );
        }
    }
    image.save(path).unwrap();
}

fn open(path: &Path) -> EditorService {
    let service = EditorService::new();
    service.open(path).unwrap();
    service
}

fn rgba_of(service: &EditorService) -> Vec<u8> {
    let preview = service.export_preview(true).unwrap();
    preview.rgba
}

fn changed(a: &[u8], b: &[u8]) -> bool {
    a.len() != b.len() || a.iter().zip(b.iter()).any(|(x, y)| x != y)
}

fn apply_patch(service: &EditorService, patch: EditPatch) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, &[patch]).unwrap();
    service.draft_commit(token).unwrap();
}

fn disabled_groups() -> LightColorSegment {
    LightColorSegment {
        groups: LightColorGroups {
            base_tone: false,
            vibrance_saturation: false,
            curves: false,
            split: false,
            grading: false,
            texture: false,
        },
        ..LightColorSegment::default()
    }
}

#[test]
fn v408_fourteen_param_matrix_preview_export_undo_reset() {
    let dir = temp_dir("matrix");
    let source = dir.join("rich.png");
    write_rich(&source);
    let mut checked = Vec::new();
    for key in C05_KEYS {
        let spec = spec_for_str(key).unwrap();
        let service = open(&source);
        let baseline = rgba_of(&service);
        let base_revision = service.revision().unwrap_or(0);
        let base_key = service.document().unwrap().content_key();
        for (label, value) in [
            ("mid+", 0.5_f32),
            ("mid-", -0.5_f32),
            ("max", spec.max),
            ("min", spec.min),
        ] {
            if !(spec.min..=spec.max).contains(&value) {
                continue;
            }
            service.set_param(key, ParamValue::F32(value)).unwrap();
            let _ = service.commit().unwrap();
            let revision = service.revision().unwrap_or(0);
            let document = service.document().unwrap();
            let stored = document
                .global
                .iter()
                .find(|(name, _)| *name == key)
                .and_then(|(_, value)| value.as_f32())
                .unwrap_or(0.0);
            assert!((stored - value).abs() < 1e-6, "{key} {label} 控件/文档回显");
            assert!(revision > base_revision, "{key} {label} 产生确认修订");
            let rendered = rgba_of(&service);
            assert!(
                changed(&baseline, &rendered),
                "{key} {label} ({value}) 应在样片上产生画面变化"
            );
            let doc_key = document.content_key();

            // 撤销/重做：只应退回这一步并恢复同一成片。
            let undone = service.undo().unwrap();
            assert_eq!(undone.document.content_key(), base_key);
            assert_eq!(rgba_of(&service), baseline, "{key} {label} 撤销恢复基线");
            let redone = service.redo().unwrap();
            assert_eq!(redone.document.content_key(), doc_key);
            assert_eq!(rgba_of(&service), rendered, "{key} {label} 重做恢复结果");

            // 单项复位回中性，画面回到基线。
            service.set_param(key, ParamValue::F32(0.0)).unwrap();
            let _ = service.commit().unwrap();
            assert_eq!(rgba_of(&service), baseline, "{key} {label} 复位中性");
            checked.push((key.to_string(), label, value, revision));
        }

        // 导出 PNG 回读与同一确认版本的成片预览逐像素一致。
        service.set_param(key, ParamValue::F32(0.5)).unwrap();
        let snapshot = service.commit().unwrap();
        let preview = rgba_of(&service);
        let target = dir.join(format!("{}.png", key.replace('.', "_")));
        let task = match service
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: target.clone(),
                encode: None,
            })
            .unwrap()
        {
            ExportStart::Accepted(task) => task,
            other => panic!("首个导出必须接纳: {other:?}"),
        };
        service.run_export(task.id).unwrap();
        let read = image::open(&target).unwrap().to_rgba8();
        assert_eq!(
            read.as_raw(),
            &preview,
            "{key} 导出 PNG 回读应与确认预览逐像素一致"
        );
        // 文档 JSON 保存重开：内容身份与曲面值一致。
        let document = service.document().unwrap();
        let json = document.to_json().unwrap();
        let reopened = EditDocument::from_json(&json).unwrap();
        assert_eq!(reopened.content_key(), document.content_key());
        assert_eq!(reopened.schema, reopened.effective_schema());
    }
    assert_eq!(checked.len(), C05_KEYS.len() * 4, "十四项 × 四档均检查");
    println!("basic-color matrix rows: {}", checked.len());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn v408_white_levels_need_highlights_and_group_switches_bypass() {
    let dir = temp_dir("groups");
    let rich = dir.join("rich.png");
    let low = dir.join("low.png");
    write_rich(&rich);
    write_low(&low);

    // 白色色阶：有亮部层次的照片可见变化；缺少亮部时允许无变化。
    let rich_service = open(&rich);
    let rich_base = rgba_of(&rich_service);
    rich_service
        .set_param("tone.whites", ParamValue::F32(0.5))
        .unwrap();
    let _ = rich_service.commit().unwrap();
    assert!(
        changed(&rich_base, &rgba_of(&rich_service)),
        "有亮部样片应见变化"
    );

    let low_service = open(&low);
    let low_base = rgba_of(&low_service);
    low_service
        .set_param("tone.whites", ParamValue::F32(0.5))
        .unwrap();
    let _ = low_service.commit().unwrap();
    assert_eq!(rgba_of(&low_service), low_base, "无亮部样片允许不变");

    // 调整基础明暗/浓淡/质感后，停用对应组：这些组的值被旁路；恢复后回到原样。
    let service = open(&rich);
    let baseline = rgba_of(&service);
    for (key, value) in [
        ("tone.brightness", 0.5_f32),
        ("color.vibrance", 0.5),
        ("detail.texture", 0.5),
    ] {
        service.set_param(key, ParamValue::F32(value)).unwrap();
    }
    let _ = service.commit().unwrap();
    let full = rgba_of(&service);
    assert!(changed(&baseline, &full));

    apply_patch(&service, EditPatch::LightColor(Some(disabled_groups())));
    assert_eq!(rgba_of(&service), baseline, "停用组不消费算子");
    apply_patch(&service, EditPatch::LightColor(None));
    assert_eq!(rgba_of(&service), full, "恢复组回到原效果");

    // 曝光与白平衡在其他组停用时保留本来作用。
    let reference = open(&rich);
    reference
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    reference
        .set_param("color.temperature", ParamValue::F32(0.5))
        .unwrap();
    let _ = reference.commit().unwrap();
    let expected = rgba_of(&reference);

    let gated = open(&rich);
    apply_patch(&gated, EditPatch::LightColor(Some(disabled_groups())));
    gated
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    gated
        .set_param("color.temperature", ParamValue::F32(0.5))
        .unwrap();
    let _ = gated.commit().unwrap();
    let with_groups_disabled = rgba_of(&gated);
    assert_ne!(with_groups_disabled, baseline, "曝光/白平衡组外仍生效");
    assert_eq!(
        with_groups_disabled, expected,
        "组停用不改变曝光与白平衡结果"
    );
    gated
        .set_param("tone.whites", ParamValue::F32(0.5))
        .unwrap();
    let _ = gated.commit().unwrap();
    assert_eq!(rgba_of(&gated), expected, "停用基础明暗时白色色阶不生效");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn v408_smooth_curve_archive_reopen_and_clear_schema_fallback() {
    use lumicraft_core::{
        CurveChannel, CurveInterpolation, CurvePoint, SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION,
        SMOOTH_CURVE_ENGINE_VERSION, ToneCurve,
    };
    let dir = temp_dir("smooth-archive");
    let source = dir.join("rich.png");
    write_rich(&source);
    let data = dir.join("app-data");
    std::fs::create_dir_all(&data).unwrap();
    let smooth = ToneCurve {
        interpolation: CurveInterpolation::Smooth,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    service.open(&source).unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Curve {
                channel: CurveChannel::Rgb,
                curve: Some(smooth.clone()),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    let reopened = EditorService::new();
    reopened.attach_archive(&data).unwrap();
    reopened.open(&source).unwrap();
    assert_eq!(
        reopened.archive_note(),
        Some(lumicraft_service::ArchiveNote::Restored { revision: 1 }),
        "平滑曲线存档应可重开，而不是被 schema 白名单拒绝"
    );
    let document = reopened.document().unwrap().clone();
    assert_eq!(document.schema, SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION);
    assert_eq!(document.curves.rgb.as_ref(), Some(&smooth));
    assert!(
        document
            .curves
            .rgb
            .as_ref()
            .is_some_and(ToneCurve::is_smooth)
    );

    // 清除最后一条平滑曲线：schema 回退并在重开后保持。
    let token = reopened.begin_gesture().unwrap();
    reopened
        .draft_apply(
            token,
            &[EditPatch::Curve {
                channel: CurveChannel::Rgb,
                curve: None,
            }],
        )
        .unwrap();
    reopened.draft_commit(token).unwrap();
    let _ = reopened.commit().unwrap();
    let _ = reopened.flush_saves(std::time::Duration::from_secs(5));
    reopened.close_archive().unwrap();
    drop(reopened);

    let again = EditorService::new();
    again.attach_archive(&data).unwrap();
    again.open(&source).unwrap();
    assert_eq!(
        again.archive_note(),
        Some(lumicraft_service::ArchiveNote::Restored { revision: 2 })
    );
    let cleared = again.document().unwrap().clone();
    assert_eq!(cleared.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);
    assert!(cleared.curves.rgb.is_none());
    let stored = sqlite_versions(&data);
    assert_ne!(stored, SMOOTH_CURVE_ENGINE_VERSION);
    std::fs::remove_dir_all(&dir).ok();
}

fn sqlite_versions(data: &Path) -> String {
    let db = data.join("lumicraft.edits.sqlite3");
    let conn = rusqlite::Connection::open(db).unwrap();
    let text: String = conn
        .query_row(
            "SELECT image_versions FROM photo_edit ORDER BY photo_id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["engine"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn v408_preview_budget_shortage_recovers_and_export_keeps_stacked_effects() {
    use lumicraft_core::{CurveChannel, CurveInterpolation, CurvePoint, RenderTarget, ToneCurve};
    use lumicraft_service::budget::BudgetConfig;
    use lumicraft_service::faults::FaultInjector;
    use lumicraft_service::{
        ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision, PreviewEvent,
        ServiceError, ViewportSignature,
    };

    let dir = temp_dir("budget-stacked");
    let source = dir.join("rich.png");
    write_rich(&source);
    let smooth = ToneCurve {
        interpolation: CurveInterpolation::Smooth,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let stacked = vec![
        EditPatch::Global {
            key: "exposure.ev".into(),
            value: ParamValue::F32(0.4),
        },
        EditPatch::Global {
            key: "color.temperature".into(),
            value: ParamValue::F32(0.4),
        },
        EditPatch::Global {
            key: "tone.brightness".into(),
            value: ParamValue::F32(0.3),
        },
        EditPatch::Global {
            key: "tone.highlights".into(),
            value: ParamValue::F32(-0.4),
        },
        EditPatch::Global {
            key: "tone.shadows".into(),
            value: ParamValue::F32(0.4),
        },
        EditPatch::Global {
            key: "tone.contrast".into(),
            value: ParamValue::F32(0.3),
        },
        EditPatch::Curve {
            channel: CurveChannel::Rgb,
            curve: Some(smooth.clone()),
        },
    ];
    // 帧预算只容得下较小适窗（32×24×4=3072），容不下 64×64×4=16,384。
    let service = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 10_000,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    service.open(&source).unwrap();
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, &stacked).unwrap();
    service.draft_commit(token).unwrap();
    let confirmed = service.document().unwrap().clone();
    let content_key = confirmed.content_key();
    assert!(
        confirmed
            .curves
            .rgb
            .as_ref()
            .is_some_and(ToneCurve::is_smooth)
    );

    let viewport = ViewportSignature {
        width: 64,
        height: 64,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    // 预算不足：预览帧租约拒绝，确认值、所有生效项与预算占用保持原样。
    let decision = service
        .request_preview_observed(
            1,
            viewport,
            RenderTarget::Fit {
                width: 64,
                height: 64,
            },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let error = service.execute_preview(&task).unwrap_err();
    assert_eq!(error, ServiceError::BudgetOverLimit("preview_frame"));
    let completion = service.complete_preview(task.token, Err(error));
    assert!(
        !completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
    );
    assert_eq!(service.document().unwrap().content_key(), content_key);
    assert_eq!(service.budget_snapshot().preview_frame, 0);

    // 恢复可用预算（较小取景）：无需重做编辑即补出末值画面。
    let decision = service
        .request_preview_observed(
            2,
            viewport,
            RenderTarget::Fit {
                width: 32,
                height: 24,
            },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("较小适窗帧应可执行");
    let completion = service.complete_preview(task.token, Ok(frame));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
    );
    drop(completion);
    assert_eq!(service.budget_snapshot().preview_frame, 0);
    assert_eq!(service.document().unwrap().content_key(), content_key);

    // 成片导出仍是同一份叠加配方：与无编辑基线比较有实质像素差异。
    let snapshot = service.commit().unwrap();
    let target = dir.join("stacked.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        other => panic!("导出应被接纳: {other:?}"),
    };
    service.run_export(task.id).unwrap();
    let baseline = EditorService::new();
    baseline.open(&source).unwrap();
    let base_snapshot = baseline.commit().unwrap();
    let base_target = dir.join("baseline.png");
    let base_task = match baseline
        .submit_export(ExportSpec {
            snapshot: base_snapshot,
            format: OutputFormat::Png,
            target: base_target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        other => panic!("基线导出应被接纳: {other:?}"),
    };
    baseline.run_export(base_task.id).unwrap();
    let stacked_img = image::open(&target).unwrap().to_rgba8();
    let base_img = image::open(&base_target).unwrap().to_rgba8();
    assert_eq!(stacked_img.dimensions(), base_img.dimensions());
    let changed = stacked_img
        .pixels()
        .zip(base_img.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        changed > (64 * 64) / 2,
        "叠加的白平衡/亮暗/反差/曲线应进入成片，实际变化像素 {changed}"
    );
    let document = service.document().unwrap().clone();
    assert_eq!(document.curves.rgb.as_ref(), Some(&smooth));
    assert_eq!(
        document.global.f32(&lumicraft_core::ParamKey::new(
            lumicraft_core::Domain::Tone,
            "contrast"
        )),
        0.3
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn v408_mix_grading_mono_projects_and_group_toggles() {
    use lumicraft_core::{BandAdjust, ColorGrading, GradeBand, HueBand, MonochromeMix};
    let dir = temp_dir("projects");
    let source = dir.join("rich.png");
    write_rich(&source);
    let service = open(&source);
    let baseline = rgba_of(&service);

    // 颜色混合：红域加饱和可见；停用 split 组后旁路；恢复后回到原样。
    apply_patch(
        &service,
        EditPatch::ColorBand {
            band: HueBand::Red,
            adjust: BandAdjust {
                hue_shift: 0,
                saturation: 60,
                lightness: 0,
            },
        },
    );
    let mixed = rgba_of(&service);
    assert!(changed(&baseline, &mixed), "颜色混合应作用于红色域");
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
    assert_eq!(rgba_of(&service), baseline, "停用 split 组旁路颜色混合");
    apply_patch(&service, EditPatch::LightColor(None));
    assert_eq!(rgba_of(&service), mixed, "恢复 split 组回到混色效果");
    apply_patch(
        &service,
        EditPatch::ColorBand {
            band: HueBand::Red,
            adjust: BandAdjust::NEUTRAL,
        },
    );
    assert_eq!(rgba_of(&service), baseline, "色域归零恢复基线");

    // 分级：阴影染色可见；停用 grading 组保留值但旁路；恢复后同效。
    let grading_segment = LightColorSegment {
        grading: Some(ColorGrading {
            shadows: GradeBand {
                hue_shift: 30,
                saturation: 45,
                lightness: 0,
            },
            ..ColorGrading::default()
        }),
        ..LightColorSegment::default()
    };
    apply_patch(
        &service,
        EditPatch::LightColor(Some(grading_segment.clone())),
    );
    let graded = rgba_of(&service);
    assert!(changed(&baseline, &graded), "分级应作用于画面");
    let paused = LightColorSegment {
        groups: LightColorGroups {
            grading: false,
            ..LightColorGroups::default()
        },
        ..grading_segment.clone()
    };
    apply_patch(&service, EditPatch::LightColor(Some(paused)));
    assert_eq!(rgba_of(&service), baseline, "停用 grading 组旁路分级");
    apply_patch(
        &service,
        EditPatch::LightColor(Some(grading_segment.clone())),
    );
    assert_eq!(rgba_of(&service), graded, "恢复 grading 组回到原效果");

    // 黑白：开启后输出灰阶；开启时暂停分级，关闭后按保留的分级值回到彩色。
    let mono_segment = LightColorSegment {
        monochrome: Some(MonochromeMix {
            enabled: true,
            weights: [0; 8],
        }),
        ..grading_segment.clone()
    };
    apply_patch(&service, EditPatch::LightColor(Some(mono_segment)));
    let mono = service.export_preview(true).unwrap();
    for pixel in mono.rgba.chunks_exact(4) {
        assert_eq!(pixel[0], pixel[1], "黑白输出应三通道一致");
        assert_eq!(pixel[1], pixel[2], "黑白输出应三通道一致");
    }
    let mono_only = open(&source);
    apply_patch(
        &mono_only,
        EditPatch::LightColor(Some(LightColorSegment {
            monochrome: Some(MonochromeMix {
                enabled: true,
                weights: [0; 8],
            }),
            ..LightColorSegment::default()
        })),
    );
    assert_eq!(
        mono.rgba,
        rgba_of(&mono_only),
        "黑白开启时暂停分级，仅按黑白权重求值"
    );
    let mono_off = LightColorSegment {
        monochrome: Some(MonochromeMix {
            enabled: false,
            weights: [0; 8],
        }),
        ..grading_segment
    };
    apply_patch(&service, EditPatch::LightColor(Some(mono_off)));
    assert_eq!(rgba_of(&service), graded, "关闭黑白恢复保留的分级效果");
    std::fs::remove_dir_all(&dir).ok();
}
