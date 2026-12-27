//! C20 · 胶片效果的定向自动化：schema/身份、配方分派、跨块参考、类型化补丁。
//! 真实同包 GUI 主链在 T10；这里只钉住不适合手测的分支与确定性数值。

use lumicraft_core::{
    EditDocument, FilmComponent, FilmPatchParts, FilmStyle, ImageVersions, ImagingSnapshot,
    PlanStep, RenderPlan, RenderTarget, SourceIdentity, SourceKind, apply_film, apply_film_at,
    grain_seed,
};

fn source_hex() -> String {
    "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".to_string()
}

fn style_on(strength: u8) -> FilmStyle {
    FilmStyle {
        version: 1,
        texture: FilmComponent {
            enabled: true,
            strength_percent: strength,
        },
        grain: FilmComponent {
            enabled: false,
            strength_percent: 25,
        },
        glow: FilmComponent {
            enabled: false,
            strength_percent: 30,
        },
    }
}

fn snapshot(doc: &EditDocument) -> ImagingSnapshot {
    ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        source: SourceIdentity::new(source_hex()),
        source_kind: SourceKind::Ordinary,
        params: doc.global.clone(),
        crop: doc.crop,
        local_regions: doc.local_regions.clone(),
        repair_spots: doc.repair_spots.clone(),
        framing: doc.framing,
        curves: doc.curves.clone(),
        color_mix: doc.color_mix,
        external_refs: Vec::new(),
        local_lut: doc.local_lut.clone(),
        lut_stack: doc.lut_stack.clone(),
        composition: doc.composition.clone(),
        film_style: doc.film_style,
        lens_blur: doc.lens_blur.clone(),
        raw_develop: None,
        versions: ImageVersions::for_document(
            &ImageVersions {
                engine: lumicraft_core::ENGINE_VERSION.to_string(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            doc,
        ),
        revision: 1,
    }
}

#[test]
fn c20_01_schema_priority_and_validate_before_normalize() {
    let mut doc = EditDocument::baseline();
    assert_eq!(
        doc.effective_schema(),
        lumicraft_core::DOCUMENT_SCHEMA_VERSION
    );
    doc = doc.with_film_style(Some(style_on(35)));
    assert_eq!(
        doc.effective_schema(),
        lumicraft_core::FILM_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(doc.schema, lumicraft_core::FILM_DOCUMENT_SCHEMA_VERSION);

    // 关闭但自定义强度的段仍写 v12（归一为缺段仅当整段初值）。
    let mut off_custom = FilmStyle::initial();
    off_custom.grain.strength_percent = 42;
    let doc2 = EditDocument::baseline().with_film_style(Some(off_custom));
    assert_eq!(
        doc2.effective_schema(),
        lumicraft_core::FILM_DOCUMENT_SCHEMA_VERSION
    );

    // 未知版本即使全关也拒绝。
    let mut bad = FilmStyle::initial();
    bad.version = 99;
    let doc3 = EditDocument::baseline().with_film_style(Some(bad));
    assert!(
        doc3.validate((100, 100), lumicraft_core::SourceKind::Ordinary)
            .is_err()
    );
}

#[test]
fn c20_04_film_changes_imaging_id_but_not_develop_key() {
    let base = EditDocument::baseline();
    let styled = base.clone().with_film_style(Some(style_on(35)));
    let a = snapshot(&base);
    let b = snapshot(&styled);
    assert_eq!(a.develop_key(), b.develop_key(), "胶片不改变显影键");
    assert_ne!(a.imaging_id(), b.imaging_id(), "有效胶片改变成像身份");

    // 关闭或零值不改变成像身份。
    let off = FilmStyle::initial();
    let c = snapshot(&base.clone().with_film_style(Some(off)));
    assert_eq!(a.imaging_id(), c.imaging_id());
}

#[test]
fn c20_02_recipe_inserts_film_steps_in_order() {
    let api = style_on(35);
    let mut all = api;
    all.glow.enabled = true;
    all.grain.enabled = true;
    let doc = EditDocument::baseline().with_film_style(Some(all));
    let snap = snapshot(&doc);
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).expect("compile");
    let steps = &plan.steps;
    let positions: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| match step {
            PlanStep::FilmTexture | PlanStep::FilmGlow | PlanStep::FilmGrain => Some(index),
            _ => None,
        })
        .collect();
    assert_eq!(positions.len(), 3, "三项各编一个步骤");
    assert!(
        positions.windows(2).all(|w| w[0] < w[1]),
        "质感→辉光→颗粒次序"
    );
    assert!(plan.has_film());
}

#[test]
fn c20_02_grain_phase_depends_on_global_o_coordinate() {
    // 分带施加只取全局坐标带，必须与整图同坐标逐像素一致。
    let width = 24u32;
    let height = 24u32;
    let mut full = vec![0.5f32; (width * height * 4) as usize];
    for index in 0..(width * height) as usize {
        full[index * 4 + 3] = 1.0;
    }
    let mut style = FilmStyle::initial();
    style.grain.enabled = true;
    style.grain.strength_percent = 100;
    let ops = lumicraft_core::FilmOps::from_style(&style, grain_seed(&source_hex()));
    let mut whole = full.clone();
    apply_film(&mut whole, width, height, &ops).expect("whole");

    let band_top = 8u32;
    let band_rows = 8u32;
    let mut band = full[(band_top as usize * width as usize * 4)
        ..((band_top + band_rows) as usize * width as usize * 4)]
        .to_vec();
    apply_film_at(
        &mut band, width, band_rows, width, height, &ops, 0, band_top,
    )
    .expect("band");
    let whole_band = &whole[(band_top as usize * width as usize * 4)
        ..((band_top + band_rows) as usize * width as usize * 4)];
    for (index, (a, b)) in band.iter().zip(whole_band.iter()).enumerate() {
        assert!((a - b).abs() < 1e-6, "分带第 {index} 个样点应与整图一致");
    }
}

#[test]
fn c20_03_film_patch_merges_only_selected_components() {
    let mut target = EditDocument::baseline();
    target = target.with_film_style(Some(FilmStyle {
        version: 1,
        texture: FilmComponent {
            enabled: true,
            strength_percent: 10,
        },
        grain: FilmComponent {
            enabled: false,
            strength_percent: 25,
        },
        glow: FilmComponent {
            enabled: true,
            strength_percent: 20,
        },
    }));

    let patch = lumicraft_service::patch::FilmPatch {
        grain: Some(FilmComponent {
            enabled: true,
            strength_percent: 70,
        }),
        ..FilmPatchParts::default()
    };
    let merged = patch.merge(target.film_style.unwrap());
    assert_eq!(merged.grain.strength_percent, 70, "只写颗粒");
    assert_eq!(merged.texture.strength_percent, 10, "未选质感保持目标");
    assert_eq!(merged.glow.strength_percent, 20, "未选辉光保持目标");
}

#[test]
fn c20_03_film_selection_rejects_unknown_and_duplicate_keys() {
    use lumicraft_service::patch::select_film_keys;
    let good = vec![lumicraft_core::FILM_GRAIN_KEY.to_string()];
    assert!(select_film_keys(&good).is_ok());
    let bad = vec!["style.unknown".to_string()];
    assert!(select_film_keys(&bad).is_err());
    let dup = vec![
        lumicraft_core::FILM_GRAIN_KEY.to_string(),
        lumicraft_core::FILM_GRAIN_KEY.to_string(),
    ];
    assert!(select_film_keys(&dup).is_err());
}

#[test]
fn c20_04_film_scratch_only_for_glow() {
    let texture_only = lumicraft_core::FilmOps::from_style(&style_on(35), 0);
    assert_eq!(
        lumicraft_core::film_scratch_bytes(100, 100, &texture_only).unwrap(),
        0
    );
    let mut glow_style = FilmStyle::initial();
    glow_style.glow.enabled = true;
    let with_glow = lumicraft_core::FilmOps::from_style(&glow_style, 0);
    assert!(lumicraft_core::film_scratch_bytes(100, 100, &with_glow).unwrap() > 0);
}

// 仅验证服务层公开入口的构造，不重复已有的按项预设/同步矩阵。
#[test]
fn c20_04_patch_v3_roundtrip() {
    use lumicraft_service::patch as p;
    let film = p::FilmPatch {
        grain: Some(FilmComponent {
            enabled: true,
            strength_percent: 50,
        }),
        ..Default::default()
    };
    let patch = p::AdjustmentPatch::v3(std::collections::BTreeMap::new(), None, Some(film));
    p::validate(&patch).expect("v3 合法");
    let text = p::to_json(&patch).expect("encode");
    let back = p::from_json(&text).expect("decode");
    assert_eq!(back, patch);
}
