#![allow(clippy::unwrap_used, clippy::float_cmp)]

use super::{
    BandAdjust, C06_DOCUMENT_SCHEMA_VERSION, C06Document, CURVE_TICKS, ColorMix, CropRect,
    CurveChannel, CurvePoint, Curves, DOCUMENT_SCHEMA_VERSION, DocumentError, EditDocument,
    Framing, GLOBAL_PARAM_KEYS, GradientEnd, HueBand, InputProfile, LEGACY_DOCUMENT_SCHEMA_VERSION,
    LOCAL_PARAM_KEYS, LegacyDocument, LinearGradient, MAX_QUARTER_TURNS,
    PREVIOUS_DOCUMENT_SCHEMA_VERSION, ParamScope, PreviousDocument, ToneCurve, local_exposure_spec,
    migrate_gradient,
};
use crate::lens_blur::LensBlurSlot;
use crate::local::{LocalRegion, RegionGeometry};
use crate::param::{Domain, ParamKey, ParamValue, SourceKind};

const EXTENT: (u32, u32) = (100, 50);

fn curve(points: &[(u16, u16)]) -> ToneCurve {
    ToneCurve {
        interpolation: crate::CurveInterpolation::default(),
        points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
    }
}

fn gradient(start: (f32, f32), end: (f32, f32), ev: f32) -> LinearGradient {
    LinearGradient {
        start: GradientEnd {
            x: start.0,
            y: start.1,
        },
        end: GradientEnd { x: end.0, y: end.1 },
        exposure_ev: ev,
    }
}

fn doc_with_global(key: &str, value: f32) -> EditDocument {
    let mut doc = EditDocument::baseline();
    let (domain, name) = key.split_once('.').unwrap();
    let domain = match domain {
        "exposure" => Domain::Exposure,
        "color" => Domain::Color,
        "tone" => Domain::Tone,
        "detail" => Domain::Detail,
        other => panic!("测试里没有 {other} 域"),
    };
    doc.global
        .insert(
            &ParamKey::new(domain, name),
            ParamValue::F32(value),
            SourceKind::Ordinary,
        )
        .unwrap();
    doc
}

#[test]
fn scopes_are_a_dimension_not_a_second_key_table() {
    // 全局与局部共用同一个稳定 key：作用域是维度，不得出现 local.exposure.ev 这种同义名
    assert_eq!(
        GLOBAL_PARAM_KEYS,
        [
            "exposure.ev",
            "color.temperature",
            "color.tint",
            "tone.brightness",
            "tone.highlights",
            "tone.shadows",
            "tone.whites",
            "tone.blacks",
            "tone.contrast",
            "color.vibrance",
            "color.saturation",
            "detail.texture",
            "detail.clarity",
            "detail.dehaze",
            "detail.sharpen",
            "detail.denoise",
        ]
    );
    assert_eq!(
        LOCAL_PARAM_KEYS,
        ["exposure.ev", "tone.highlights", "tone.shadows"]
    );
    assert!(ParamScope::Global.accepts("exposure.ev"));
    assert!(ParamScope::Local.accepts("exposure.ev"));
    assert!(!ParamScope::Local.accepts("color.temperature"));
    assert!(!ParamScope::Global.accepts("gradient.mask"));
    assert_eq!(ParamScope::Global.as_str(), "global");
    assert_eq!(ParamScope::Local.as_str(), "local");
    // 局部曝光的 f32／EV／值域／默认值就是全局曝光那份定义
    let spec = local_exposure_spec().unwrap();
    assert_eq!(spec.key.as_str(), "exposure.ev");
    assert_eq!(spec.unit, crate::ParamUnit::ExposureValue);
    assert_eq!((spec.min, spec.max, spec.default), (-5.0, 5.0, 0.0));
}

#[test]
fn crop_is_a_half_open_integer_rect_inside_the_source_grid() {
    assert_eq!(CropRect::full(8, 4).right(), 8);
    assert_eq!(CropRect::full(8, 4).bottom(), 4);
    assert!(CropRect::full(8, 4).covers_all((8, 4)));
    assert!(!CropRect::full(8, 4).covers_all((8, 5)));
    // 半开区间：右下角恰好压在边界上是合法的（右/下不含）
    let edge = CropRect {
        x: 99,
        y: 49,
        width: 1,
        height: 1,
    };
    assert_eq!(edge.validate(EXTENT), Ok(()));
    assert_eq!(
        CropRect {
            x: 99,
            y: 49,
            width: 2,
            height: 1
        }
        .validate(EXTENT),
        Err(DocumentError::CropOutOfBounds {
            right: 101,
            bottom: 50,
            width: 100,
            height: 50
        })
    );
    for crop in [
        CropRect {
            x: 0,
            y: 0,
            width: 0,
            height: 5,
        },
        CropRect {
            x: 0,
            y: 0,
            width: 5,
            height: 0,
        },
    ] {
        assert_eq!(crop.validate(EXTENT), Err(DocumentError::CropEmpty));
    }
    assert_eq!(
        CropRect {
            x: u32::MAX,
            y: 0,
            width: 2,
            height: 2
        }
        .validate(EXTENT),
        Err(DocumentError::CropOverflow)
    );
}

#[test]
fn gradient_geometry_rules_reject_degenerate_and_out_of_bounds() {
    assert_eq!(
        gradient((0.0, 0.0), (100.0, 50.0), 1.0).validate(EXTENT),
        Ok(())
    );
    // 允许端点落在图边界上（0 与 width/height）
    assert_eq!(
        gradient((0.0, 25.0), (100.0, 25.0), 0.0).validate(EXTENT),
        Ok(())
    );
    assert_eq!(
        gradient((0.0, 0.0), (0.9, 0.0), 1.0).validate(EXTENT),
        Err(DocumentError::GradientTooClose)
    );
    assert_eq!(
        gradient((0.0, 0.0), (1.0, 0.0), 1.0).validate(EXTENT),
        Ok(()),
        "恰好 1 个源像素是合法下限"
    );
    assert_eq!(
        gradient((-1.0, 0.0), (10.0, 0.0), 1.0).validate(EXTENT),
        Err(DocumentError::GradientOutOfBounds)
    );
    assert_eq!(
        gradient((0.0, 0.0), (101.0, 0.0), 1.0).validate(EXTENT),
        Err(DocumentError::GradientOutOfBounds)
    );
    assert_eq!(
        gradient((f32::NAN, 0.0), (10.0, 0.0), 1.0).validate(EXTENT),
        Err(DocumentError::GradientNotFinite)
    );
    // 局部曝光走同一份规格
    assert_eq!(
        gradient((0.0, 0.0), (10.0, 0.0), 5.000_1).validate(EXTENT),
        Err(DocumentError::LocalExposure(None))
    );
    assert_eq!(
        gradient((0.0, 0.0), (10.0, 0.0), f32::INFINITY).validate(EXTENT),
        Err(DocumentError::LocalExposure(None))
    );
}

#[test]
fn weight_is_projection_from_zero_to_one_clamped_at_the_ends() {
    // 水平渐变：起点权重 0、终点权重 1、中点严格线性、外侧截断
    let g = gradient((10.0, 0.0), (30.0, 0.0), 1.0);
    assert_eq!(g.weight_at(GradientEnd { x: 10.0, y: 0.0 }), 0.0);
    assert_eq!(g.weight_at(GradientEnd { x: 20.0, y: 0.0 }), 0.5);
    assert_eq!(g.weight_at(GradientEnd { x: 30.0, y: 0.0 }), 1.0);
    assert_eq!(
        g.weight_at(GradientEnd { x: 5.0, y: 0.0 }),
        0.0,
        "起点之前截断为 0"
    );
    assert_eq!(
        g.weight_at(GradientEnd { x: 100.0, y: 49.0 }),
        1.0,
        "终点之外截断为 1"
    );
    // 水平渐变与 y 无关：同一 x 的任意行权重相同
    assert_eq!(
        g.weight_at(GradientEnd { x: 20.0, y: 49.0 }),
        g.weight_at(GradientEnd { x: 20.0, y: 0.0 })
    );
    // 取样落在像素中心 (x+0.5, y+0.5)：分母 400，逐值可手算
    assert_eq!(g.weight_at_pixel(9, 0), 0.0, "9.5 在起点之前");
    assert_eq!(g.weight_at_pixel(10, 0), 0.025);
    assert_eq!(g.weight_at_pixel(29, 0), 0.975);
    assert_eq!(g.weight_at_pixel(30, 0), 1.0, "30.5 越过终点");
    // 对角渐变按投影计算：(0,0)→(100,50)，|d|²=12500
    let d = gradient((0.0, 0.0), (100.0, 50.0), 2.0);
    assert_eq!(d.weight_at(GradientEnd { x: 50.0, y: 25.0 }), 0.5);
    assert_eq!(
        d.weight_at(GradientEnd { x: 0.0, y: 25.0 }),
        0.1,
        "垂直分量按投影计入"
    );
    // 增益 = 2^(w×EV)：端点处恰为 1 与 2^EV，中间不提前钳位
    let g2 = gradient((0.0, 0.0), (20.0, 0.0), 1.0);
    assert_eq!(
        g2.gain_at(GradientEnd { x: 0.0, y: 0.0 }),
        1.0,
        "权重 0 处不得改变像素"
    );
    assert_eq!(
        g2.gain_at(GradientEnd { x: 10.0, y: 0.0 }),
        (2.0f32).powf(0.5)
    );
    assert_eq!(g2.gain_at(GradientEnd { x: 20.0, y: 0.0 }), 2.0);
    // 负 EV 一侧：权重 1 处恰为 2^EV
    let dark = gradient((0.0, 0.0), (20.0, 0.0), -1.0);
    assert_eq!(dark.gain_at(GradientEnd { x: 20.0, y: 0.0 }), 0.5);
    assert_eq!(dark.gain_at_pixel(0, 0), (2.0f32).powf(-0.025));
}

#[test]
fn baseline_is_unmodified_and_full_crop_normalizes_away() {
    let base = EditDocument::baseline();
    assert!(base.is_unmodified(EXTENT));
    assert!(base.is_baseline());
    assert_eq!(base.schema, DOCUMENT_SCHEMA_VERSION);
    // Some(full) 归一成 None：同一成像只能有一个身份
    let whole = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect::full(100, 50)),
        global: doc_with_global("exposure.ev", 0.0).global,
        ..EditDocument::baseline()
    };
    assert!(whole.is_unmodified(EXTENT), "显式全图裁剪仍是未修改");
    let norm = whole.normalized(EXTENT);
    assert_eq!(norm.crop, None);
    assert!(norm.global.is_empty(), "写回默认值等于没动过");
    assert_eq!(norm, base, "归一化后必须与基线逐字段相同");
    // 真正的编辑不会被抹掉
    let edited = doc_with_global("exposure.ev", 0.5);
    assert!(!edited.is_unmodified(EXTENT));
    assert_eq!(edited.clone().normalized(EXTENT).global.iter().count(), 1);
}

#[test]
#[allow(clippy::too_many_lines)]
fn content_key_ignores_order_and_sign_of_zero_but_not_any_real_change() {
    let a = doc_with_global("exposure.ev", 0.5);
    let mut b = EditDocument::baseline();
    b.global
        .insert(
            &ParamKey::new(Domain::Color, "tint"),
            ParamValue::F32(0.25),
            SourceKind::Raw,
        )
        .unwrap();
    b.global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(0.5),
            SourceKind::Raw,
        )
        .unwrap();
    let mut a_raw = a.clone();
    a_raw
        .global
        .insert(
            &ParamKey::new(Domain::Color, "tint"),
            ParamValue::F32(0.25),
            SourceKind::Raw,
        )
        .unwrap();
    assert_eq!(
        a_raw.content_key(),
        b.content_key(),
        "写入顺序不该产生新内容"
    );
    assert_ne!(a.content_key(), a_raw.content_key());
    // -0.0 与 0.0 是同一个请求，与 plan 的身份口径保持一致
    let mut minus = EditDocument::baseline();
    minus
        .global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(-0.0),
            SourceKind::Ordinary,
        )
        .unwrap();
    assert_eq!(
        minus.normalized(EXTENT).content_key(),
        EditDocument::baseline().content_key()
    );
    // 端点末位变化必须可分辨，否则重开后会"看不出改了哪里"
    let g1 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        local_regions: vec![LocalRegion::linear(
            1,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd { x: 50.0, y: 25.0 },
            1.0,
        )],
        ..EditDocument::baseline()
    };
    let g2 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        local_regions: vec![LocalRegion::linear(
            1,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd {
                x: 50.0,
                y: 25.000_004,
            },
            1.0,
        )],
        ..EditDocument::baseline()
    };
    assert_ne!(g1.content_key(), g2.content_key());
    let c1 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        }),
        ..EditDocument::baseline()
    };
    let c2 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect {
            x: 1,
            y: 2,
            width: 3,
            height: 5,
        }),
        ..EditDocument::baseline()
    };
    assert_ne!(c1.content_key(), c2.content_key(), "裁剪变化必须进身份");
}

#[test]
#[allow(clippy::too_many_lines, reason = "逐段往返与拒绝样例集中在同一测试里")]
fn json_roundtrips_typed_and_rejects_unknown_shapes() {
    let mut color_mix = ColorMix::default();
    color_mix.set(
        HueBand::Blue,
        BandAdjust {
            hue_shift: -12,
            saturation: 20,
            lightness: -5,
        },
    );
    let doc = EditDocument {
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        global: doc_with_global("exposure.ev", 1.5).global,
        crop: Some(CropRect {
            x: 4,
            y: 5,
            width: 6,
            height: 7,
        }),
        local_regions: vec![LocalRegion::linear(
            1,
            GradientEnd { x: 1.0, y: 2.0 },
            GradientEnd { x: 30.0, y: 40.0 },
            -0.75,
        )],
        framing: Framing {
            quarter_turns: 1,
            angle_tenths: -25,
        },
        curves: Curves {
            rgb: Some(curve(&[(0, 0), (2048, 2200), (CURVE_TICKS, CURVE_TICKS)])),
            ..Curves::default()
        },
        color_mix,
        schema: DOCUMENT_SCHEMA_VERSION,

        repair_spots: Vec::new(),
        local_lut: None,
        lut_stack: None,

        skin: None,
        warp: None,
        makeup: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        input_profile: None,
    };
    let text = doc.to_json().unwrap();
    // typed JSON：值带类型标签，schema 号自描述，字段名稳定
    assert!(text.contains("\"f32\":1.5"), "{text}");
    assert!(text.contains("\"schema\":4"), "{text}");
    assert!(text.contains("\"quarter_turns\":1"), "{text}");
    assert!(text.contains("\"hue_shift\":-12"), "{text}");
    let back = EditDocument::from_json(&text).unwrap();
    assert_eq!(back.content_key(), doc.content_key());
    assert_eq!(back.local_regions, doc.local_regions);
    assert_eq!(back.crop, doc.crop);
    assert_eq!(back.framing, doc.framing);
    assert_eq!(back.curves, doc.curves);
    assert_eq!(back.color_mix, doc.color_mix);

    let unknown_field = text.replace("\"schema\":4", "\"schema\":4,\"tool\":\"crop\"");
    assert_eq!(
        EditDocument::from_json(&unknown_field),
        Err(DocumentError::Malformed),
        "未知字段必须当坏记录，不能被忽略"
    );
    let missing = "{\"schema\":4}";
    assert_eq!(
        EditDocument::from_json(missing),
        Err(DocumentError::Malformed),
        "新字段缺失也是坏记录，不补默认值"
    );
    let renamed = text.replace("\"curves\"", "\"curves_v1\"");
    assert_eq!(
        EditDocument::from_json(&renamed),
        Err(DocumentError::Malformed)
    );
    let legacy = text.replace("\"schema\":4", "\"schema\":1");
    assert_eq!(
        EditDocument::from_json(&legacy),
        Err(DocumentError::UnsupportedSchema(1)),
        "v1 由存档层按旧版白名单迁移，core 只认 v4"
    );
    let previous = text.replace("\"schema\":4", "\"schema\":3");
    assert_eq!(
        EditDocument::from_json(&previous),
        Err(DocumentError::UnsupportedSchema(3)),
        "v3 同样由存档层迁移"
    );
    let future = text.replace("\"schema\":4", "\"schema\":5");
    assert_eq!(
        EditDocument::from_json(&future),
        Err(DocumentError::UnsupportedSchema(5))
    );
    assert_eq!(
        EditDocument::from_json("not json"),
        Err(DocumentError::Malformed)
    );
    assert_eq!(EditDocument::from_json(""), Err(DocumentError::Malformed));
}

#[test]
fn default_document_is_neutral_in_every_slice() {
    let base = EditDocument::baseline();
    assert_eq!(base.schema, DOCUMENT_SCHEMA_VERSION);
    assert_eq!(base.framing, Framing::NEUTRAL);
    assert!(base.curves.is_neutral());
    assert!(base.color_mix.is_neutral());
    assert!(base.is_baseline());
    assert!(base.is_unmodified(EXTENT));
    // 默认值不因序列化/反序列化而变成"编辑过"
    let back = EditDocument::from_json(&base.to_json().unwrap()).unwrap();
    assert_eq!(back, base);
    assert_eq!(back.content_key(), base.content_key());
}

#[test]
fn framing_bounds_quarter_turns_and_fine_angle() {
    assert_eq!(Framing::NEUTRAL.validate(), Ok(()));
    assert_eq!(
        Framing {
            quarter_turns: MAX_QUARTER_TURNS,
            angle_tenths: 0
        }
        .validate(),
        Ok(())
    );
    assert_eq!(
        Framing {
            quarter_turns: MAX_QUARTER_TURNS + 1,
            angle_tenths: 0
        }
        .validate(),
        Err(DocumentError::QuarterTurnsOutOfRange)
    );
    for angle in [-450, -1, 0, 1, 450] {
        assert_eq!(
            Framing {
                quarter_turns: 0,
                angle_tenths: angle
            }
            .validate(),
            Ok(()),
            "{angle} 在 ±45.0° 内"
        );
    }
    for angle in [-451, 451] {
        assert_eq!(
            Framing {
                quarter_turns: 0,
                angle_tenths: angle
            }
            .validate(),
            Err(DocumentError::FineAngleOutOfRange)
        );
    }
    assert_eq!(
        Framing {
            quarter_turns: 0,
            angle_tenths: 15
        }
        .angle_degrees(),
        1.5
    );
    // 等价四分之一转：4 次与 0 次、5 次与 1 次是同一构图
    assert_eq!(
        Framing {
            quarter_turns: 4,
            angle_tenths: 0
        }
        .normalized(),
        Framing::NEUTRAL
    );
    assert_eq!(
        Framing {
            quarter_turns: 5,
            angle_tenths: -30
        }
        .normalized(),
        Framing {
            quarter_turns: 1,
            angle_tenths: -30
        }
    );
    assert!(Framing::NEUTRAL.is_neutral());
    assert!(
        !Framing {
            quarter_turns: 0,
            angle_tenths: 1
        }
        .is_neutral()
    );
    // 只有零细转能给出确定的 G 尺寸；奇数转交换宽高
    assert_eq!(Framing::NEUTRAL.grid_extent(EXTENT), Some(EXTENT));
    assert_eq!(
        Framing {
            quarter_turns: 1,
            angle_tenths: 0
        }
        .grid_extent(EXTENT),
        Some((EXTENT.1, EXTENT.0))
    );
    assert_eq!(
        Framing {
            quarter_turns: 0,
            angle_tenths: 3
        }
        .grid_extent(EXTENT),
        None
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn crop_is_checked_against_the_quarter_turned_grid_and_needs_a_frame_when_angled() {
    // 转 90° 后 G 是 50×100：按源尺寸 100×50 判会误拒
    let turned = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        framing: Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        },
        crop: Some(CropRect {
            x: 0,
            y: 0,
            width: 50,
            height: 100,
        }),
        ..EditDocument::baseline()
    };
    assert_eq!(turned.validate(EXTENT, SourceKind::Ordinary), Ok(()));
    let too_wide = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect {
            x: 0,
            y: 0,
            width: 60,
            height: 100,
        }),
        ..turned.clone()
    };
    assert_eq!(
        too_wide.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::CropOutOfBounds {
            right: 60,
            bottom: 100,
            width: 50,
            height: 100,
        })
    );
    // 非零细转不持有裁框：没有可交付的成片范围
    let angled = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        framing: Framing {
            quarter_turns: 0,
            angle_tenths: 5,
        },
        ..EditDocument::baseline()
    };
    assert_eq!(
        angled.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::CropRequiredForAngle)
    );
    // 细转后 G 的角落没有像素：裁框必须落在有效源四边形内
    let outside_quad = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        }),
        ..angled.clone()
    };
    assert_eq!(
        outside_quad.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::CropOutsideSource)
    );
    let angled_with_crop = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect {
            x: 45,
            y: 20,
            width: 10,
            height: 10,
        }),
        ..angled
    };
    assert_eq!(
        angled_with_crop.validate(EXTENT, SourceKind::Ordinary),
        Ok(())
    );
    let angled_empty = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(CropRect {
            x: 0,
            y: 0,
            width: 0,
            height: 10,
        }),
        ..angled_with_crop
    };
    assert_eq!(
        angled_empty.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::CropEmpty)
    );
}

#[test]
fn normalization_collapses_equivalent_compositions() {
    let base = EditDocument::baseline();
    // 4 次四分之一转 = 不转
    let four = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        framing: Framing {
            quarter_turns: 4,
            angle_tenths: 0,
        },
        ..base.clone()
    };
    assert_eq!(four.clone().normalized(EXTENT).framing, Framing::NEUTRAL);
    assert_eq!(
        four.normalized(EXTENT).content_key(),
        base.content_key(),
        "等价转数不得产生第二个身份"
    );
    // 整幅裁框（含转 90° 后交换的宽高）= 没有裁框
    let full_frame = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        framing: Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        },
        crop: Some(CropRect::full(EXTENT.1, EXTENT.0)),
        ..base.clone()
    };
    let normalized = full_frame.clone().normalized(EXTENT);
    assert_eq!(normalized.crop, None);
    assert!(
        !normalized.is_unmodified(EXTENT),
        "转 90° 本身就是编辑，只是不该再叠一个整幅裁框"
    );
    assert_eq!(
        full_frame.clone().normalized(EXTENT).content_key(),
        EditDocument {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            framing: full_frame.framing,
            ..base.clone()
        }
        .normalized(EXTENT)
        .content_key()
    );
    // 单位曲线 = 没有曲线
    let identity = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        curves: Curves {
            rgb: Some(curve(&[(0, 0), (CURVE_TICKS, CURVE_TICKS)])),
            ..Curves::default()
        },
        ..base.clone()
    };
    assert!(identity.clone().normalized(EXTENT).curves.is_neutral());
    assert_eq!(
        identity.clone().normalized(EXTENT).content_key(),
        base.content_key()
    );
    assert!(identity.is_unmodified(EXTENT));
}

#[test]
fn curve_points_are_ticks_with_fixed_endpoints_and_strict_order() {
    assert_eq!(
        curve(&[(0, 0), (2048, 2600), (CURVE_TICKS, CURVE_TICKS)]).validate(),
        Ok(())
    );
    assert!(curve(&[(0, 0), (CURVE_TICKS, CURVE_TICKS)]).is_identity());
    assert!(!curve(&[(0, 0), (CURVE_TICKS, 4000)]).is_identity());
    // 点数 2…16
    assert_eq!(curve(&[(0, 0)]).validate(), Err(DocumentError::CurveLength));
    let mut sixteen = vec![(0u16, 0u16)];
    for step in 1..15u16 {
        sixteen.push((step * 256, 0));
    }
    sixteen.push((CURVE_TICKS, 0));
    assert_eq!(sixteen.len(), 16);
    assert_eq!(curve(&sixteen).validate(), Ok(()));
    let mut seventeen = sixteen.clone();
    seventeen.insert(1, (1, 0));
    assert_eq!(
        curve(&seventeen).validate(),
        Err(DocumentError::CurveLength)
    );
    // 端点 x 固定
    assert_eq!(
        curve(&[(1, 0), (CURVE_TICKS, CURVE_TICKS)]).validate(),
        Err(DocumentError::CurveEndpoint)
    );
    assert_eq!(
        curve(&[(0, 0), (CURVE_TICKS - 1, CURVE_TICKS)]).validate(),
        Err(DocumentError::CurveEndpoint)
    );
    // 内部 x 严格递增
    assert_eq!(
        curve(&[(0, 0), (100, 0), (100, 4096), (CURVE_TICKS, CURVE_TICKS)]).validate(),
        Err(DocumentError::CurveOrder)
    );
    assert_eq!(
        curve(&[(0, 0), (200, 0), (100, 4096), (CURVE_TICKS, CURVE_TICKS)]).validate(),
        Err(DocumentError::CurveOrder)
    );
    // 刻度上限
    assert_eq!(
        curve(&[(0, 0), (2048, 4097), (CURVE_TICKS, CURVE_TICKS)]).validate(),
        Err(DocumentError::CurveTicks)
    );
    // 通道取值只属于固定四个
    assert_eq!(
        CurveChannel::ALL.map(CurveChannel::as_str),
        ["rgb", "red", "green", "blue"]
    );
    let mut curves = Curves::default();
    curves.set(
        CurveChannel::Green,
        Some(curve(&[(0, 0), (2048, 1024), (CURVE_TICKS, CURVE_TICKS)])),
    );
    assert_eq!(
        curves.get(CurveChannel::Green).map(|c| c.points.len()),
        Some(3)
    );
    assert!(curves.get(CurveChannel::Red).is_none());
    assert_eq!(curves.iter().count(), 4);
}

#[test]
fn color_mix_axes_are_bounded_and_neutral_only_at_zero() {
    assert!(ColorMix::default().is_neutral());
    assert_eq!(ColorMix::default().validate(), Ok(()));
    assert_eq!(
        BandAdjust {
            hue_shift: 30,
            saturation: -100,
            lightness: 100,
        }
        .validate(),
        Ok(())
    );
    assert_eq!(
        BandAdjust {
            hue_shift: 31,
            ..BandAdjust::NEUTRAL
        }
        .validate(),
        Err(DocumentError::ColorMixRange)
    );
    assert_eq!(
        BandAdjust {
            saturation: 101,
            ..BandAdjust::NEUTRAL
        }
        .validate(),
        Err(DocumentError::ColorMixRange)
    );
    assert_eq!(
        BandAdjust {
            lightness: -101,
            ..BandAdjust::NEUTRAL
        }
        .validate(),
        Err(DocumentError::ColorMixRange)
    );
    // 色相中心固定，顺序即环上顺序
    assert_eq!(
        HueBand::ALL.map(HueBand::center_degrees),
        [0, 30, 60, 120, 180, 240, 280, 320]
    );
    assert_eq!(
        HueBand::ALL.map(HueBand::as_str),
        [
            "red", "orange", "yellow", "green", "cyan", "blue", "purple", "magenta"
        ]
    );
    let mut mix = ColorMix::default();
    mix.set(
        HueBand::Blue,
        BandAdjust {
            hue_shift: -10,
            ..BandAdjust::NEUTRAL
        },
    );
    assert!(!mix.is_neutral());
    assert_eq!(mix.get(HueBand::Blue).hue_shift, -10);
    assert!(mix.get(HueBand::Red).is_neutral(), "不得连带改到其它色域");
    assert_eq!(mix.iter().count(), 8);
    // 覆盖该色域不得影响其它七项
    mix.set(HueBand::Blue, BandAdjust::NEUTRAL);
    assert!(mix.is_neutral());
}

#[test]
fn new_slices_enter_identity_without_touching_other_slices() {
    let base = EditDocument::baseline();
    let curve_doc = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        curves: Curves {
            rgb: Some(curve(&[(0, 0), (2048, 2200), (CURVE_TICKS, CURVE_TICKS)])),
            ..Curves::default()
        },
        ..base.clone()
    };
    let mut mix = ColorMix::default();
    mix.set(
        HueBand::Blue,
        BandAdjust {
            saturation: 40,
            ..BandAdjust::NEUTRAL
        },
    );
    let mix_doc = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        color_mix: mix,
        ..base.clone()
    };
    assert!(!curve_doc.is_unmodified(EXTENT));
    assert!(!mix_doc.is_unmodified(EXTENT));
    assert_ne!(curve_doc.content_key(), base.content_key());
    assert_ne!(mix_doc.content_key(), base.content_key());
    assert_ne!(curve_doc.content_key(), mix_doc.content_key());
    // 只改下游数据：全局参数、构图与裁框都不动
    for doc in [&curve_doc, &mix_doc] {
        assert!(doc.global.is_empty());
        assert_eq!(doc.framing, Framing::NEUTRAL);
        assert!(doc.crop.is_none());
    }
    // 曲线文档不因颜色混合中性而改变身份，反之亦然
    assert_eq!(
        curve_doc.content_key(),
        EditDocument {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            curves: curve_doc.curves.clone(),
            ..base.clone()
        }
        .content_key()
    );
}

#[test]
fn display_never_carries_user_values() {
    for e in [
        DocumentError::CropOutOfBounds {
            right: 101,
            bottom: 51,
            width: 100,
            height: 50,
        },
        DocumentError::LocalExposure(Some("999.5".into())),
        DocumentError::UnknownGlobalKey("skin.smooth".into()),
        DocumentError::QuarterTurnsOutOfRange,
        DocumentError::FineAngleOutOfRange,
        DocumentError::CropRequiredForAngle,
        DocumentError::CurveLength,
        DocumentError::CurveEndpoint,
        DocumentError::CurveOrder,
        DocumentError::CurveTicks,
        DocumentError::ColorMixRange,
    ] {
        let text = e.to_string();
        assert!(
            text.starts_with("geometry.")
                || text.starts_with("param.")
                || text.starts_with("curve.")
                || text.starts_with("color_mix."),
            "{text}"
        );
        assert!(!text.contains("999.5"), "数值不得进日志: {text}");
    }
}

#[test]
fn global_validation_uses_c05_admission_and_keeps_old_negatives_elsewhere() {
    let mut doc = EditDocument::baseline();
    doc.global
        .insert_unchecked(&ParamKey::new(Domain::Skin, "smooth"), ParamValue::F32(0.5));
    let e = doc.validate(EXTENT, SourceKind::Raw).unwrap_err();
    assert_eq!(e, DocumentError::UnknownGlobalKey("skin.smooth".into()));
    assert_eq!(e.to_string(), "param.unknown_key (skin.smooth)");
    // 越界/非有限按 C03 细分错误返回，不再冒充未知 key
    let mut out_of_range = EditDocument::baseline();
    out_of_range.global.insert_unchecked(
        &ParamKey::new(Domain::Tone, "contrast"),
        ParamValue::F32(2.0),
    );
    assert!(matches!(
        out_of_range.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::Parameter(
            crate::ParamError::OutOfRange { .. }
        ))
    ));
    let mut not_finite = EditDocument::baseline();
    not_finite.global.insert_unchecked(
        &ParamKey::new(Domain::Detail, "texture"),
        ParamValue::F32(f32::NAN),
    );
    assert!(matches!(
        not_finite.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::Parameter(
            crate::ParamError::NotFinite { .. }
        ))
    ));
    // C05：普通图的色温/色调是合法编辑；旧版本标签的负例由 T06 按版本组拒绝
    let mut ordinary_wb = EditDocument::baseline();
    ordinary_wb
        .global
        .insert(
            &ParamKey::new(Domain::Color, "temperature"),
            ParamValue::F32(0.5),
            SourceKind::Ordinary,
        )
        .unwrap();
    assert_eq!(ordinary_wb.validate(EXTENT, SourceKind::Ordinary), Ok(()));
    assert_eq!(ordinary_wb.validate(EXTENT, SourceKind::Raw), Ok(()));
    // 十四项的端点/默认在文档层都准入（逐项由 param 规格测试覆盖）
    let mut full = EditDocument::baseline();
    for key in GLOBAL_PARAM_KEYS {
        let (domain, name) = key.split_once('.').unwrap();
        let domain = match domain {
            "exposure" => Domain::Exposure,
            "color" => Domain::Color,
            "tone" => Domain::Tone,
            _ => Domain::Detail,
        };
        full.global
            .insert(
                &ParamKey::new(domain, name),
                ParamValue::F32(0.15),
                SourceKind::Ordinary,
            )
            .unwrap();
    }
    assert_eq!(full.validate(EXTENT, SourceKind::Ordinary), Ok(()));
    assert_eq!(
        full.global.iter().count(),
        GLOBAL_PARAM_KEYS.len(),
        "全局准入覆盖十四项基础调整与两条画质轴"
    );
}

#[test]
fn legacy_documents_parse_validate_on_the_source_grid_and_map_to_neutral_slices() {
    let legacy = LegacyDocument {
        schema: LEGACY_DOCUMENT_SCHEMA_VERSION,
        global: doc_with_global("exposure.ev", 1.0).global,
        crop: Some(CropRect {
            x: 1,
            y: 2,
            width: 30,
            height: 20,
        }),
        gradient: Some(gradient((0.0, 0.0), (50.0, 25.0), 0.5)),
    };
    let text = legacy.to_json().unwrap();
    assert!(text.contains("\"schema\":1"), "{text}");
    assert!(!text.contains("framing"), "v1 没有构图角字段: {text}");
    let back = LegacyDocument::from_json(&text).unwrap();
    assert_eq!(back, legacy);
    // 按 v1 的规则在 S 上校验：越界框与非法局部曝光都拒
    assert_eq!(legacy.validate(EXTENT, SourceKind::Ordinary), Ok(()));
    let out_of_bounds = LegacyDocument {
        crop: Some(CropRect {
            x: 90,
            y: 0,
            width: 20,
            height: 10,
        }),
        ..legacy.clone()
    };
    assert!(matches!(
        out_of_bounds.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::CropOutOfBounds { .. })
    ));
    // 迁读：零构图、中性曲线与颜色，裁框与渐变原样
    let current = back.into_current();
    assert_eq!(current.schema, DOCUMENT_SCHEMA_VERSION);
    assert_eq!(current.framing, Framing::NEUTRAL);
    assert!(current.curves.is_neutral());
    assert!(current.color_mix.is_neutral());
    assert_eq!(current.crop, legacy.crop);
    assert_eq!(current.local_regions, migrate_gradient(legacy.gradient));
    assert_eq!(
        current.global.f32(&ParamKey::new(Domain::Exposure, "ev")),
        1.0
    );
    // v1 也只认自己的 schema 与四字段
    assert_eq!(
        LegacyDocument::from_json(&text.replace("\"schema\":1", "\"schema\":2")),
        Err(DocumentError::UnsupportedSchema(2))
    );
    let extra = text.replace("\"schema\":1", "\"schema\":1,\"framing\":{}");
    assert_eq!(
        LegacyDocument::from_json(&extra),
        Err(DocumentError::Malformed)
    );
}

#[test]
fn c06_documents_migrate_the_single_gradient_into_one_enabled_region() {
    let previous = C06Document {
        schema: C06_DOCUMENT_SCHEMA_VERSION,
        global: doc_with_global("exposure.ev", 0.5).global,
        crop: Some(CropRect {
            x: 2,
            y: 3,
            width: 40,
            height: 30,
        }),
        gradient: Some(gradient((1.0, 2.0), (60.0, 40.0), -0.75)),
        framing: Framing {
            quarter_turns: 1,
            angle_tenths: 0,
        },
        curves: Curves::default(),
        color_mix: ColorMix::default(),
    };
    let text = previous.to_json().unwrap();
    assert!(text.contains("\"schema\":2"), "{text}");
    let back = C06Document::from_json(&text).unwrap();
    assert_eq!(back, previous);
    back.clone().validate(EXTENT, SourceKind::Ordinary).unwrap();
    let current = back.into_current();
    assert_eq!(current.schema, DOCUMENT_SCHEMA_VERSION);
    assert_eq!(current.crop, previous.crop);
    assert_eq!(current.framing, previous.framing);
    assert_eq!(current.local_regions.len(), 1);
    let region = &current.local_regions[0];
    assert_eq!(region.id, 1);
    assert!(region.enabled);
    assert_eq!(
        region.geometry,
        RegionGeometry::Linear {
            start: GradientEnd { x: 1.0, y: 2.0 },
            end: GradientEnd { x: 60.0, y: 40.0 },
        }
    );
    assert_eq!(region.param("exposure.ev"), -0.75);
    // 迁读只补空点列：旧档本来没有修补点
    assert_eq!(current.repair_spots.len(), 0);
    // 零 EV 的旧渐变也保留几何：它仍是一个可选中的选区
    let zero = C06Document {
        gradient: Some(gradient((0.0, 0.0), (10.0, 0.0), 0.0)),
        ..previous
    };
    let current = zero.into_current();
    assert_eq!(current.local_regions.len(), 1);
    assert!(current.local_regions[0].params.is_empty());
    assert!(current.local_regions[0].geometry.is_effective());
    // v2 只认自己的 schema 与七个字段
    assert_eq!(
        C06Document::from_json(&text.replace("\"schema\":2", "\"schema\":3")),
        Err(DocumentError::UnsupportedSchema(3))
    );
    let extra = text.replace("\"schema\":2", "\"schema\":2,\"local_regions\":[]");
    assert_eq!(
        C06Document::from_json(&extra),
        Err(DocumentError::Malformed),
        "旧档不得混入新字段"
    );
}

#[test]
fn c07_documents_migrate_by_adding_empty_spots_and_neutral_detail() {
    let previous = PreviousDocument {
        schema: PREVIOUS_DOCUMENT_SCHEMA_VERSION,
        global: doc_with_global("exposure.ev", 0.5).global,
        crop: Some(CropRect {
            x: 2,
            y: 3,
            width: 40,
            height: 30,
        }),
        local_regions: vec![LocalRegion::linear(
            7,
            GradientEnd { x: 1.0, y: 2.0 },
            GradientEnd { x: 60.0, y: 40.0 },
            -0.75,
        )],
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
    };
    let text = previous.to_json().unwrap();
    assert!(text.contains("\"schema\":3"), "{text}");
    let back = PreviousDocument::from_json(&text).unwrap();
    assert_eq!(back, previous);
    back.clone().validate(EXTENT, SourceKind::Ordinary).unwrap();
    let current = back.into_current();
    assert_eq!(current.schema, DOCUMENT_SCHEMA_VERSION);
    // 既有选区的 ID 与几何原样保留：不重新生成、不量化
    assert_eq!(current.local_regions.len(), 1);
    assert_eq!(current.local_regions[0].id, 7);
    assert_eq!(current.local_regions[0].param("exposure.ev"), -0.75);
    // 只补空点列与中性画质
    assert_eq!(current.repair_spots.len(), 0);
    assert_eq!(
        current
            .global
            .f32(&ParamKey::new(Domain::Detail, "sharpen")),
        0.0
    );
    assert_eq!(
        current
            .global
            .f32(&ParamKey::new(Domain::Detail, "denoise")),
        0.0
    );
    // v3 只认自己的 schema
    assert_eq!(
        PreviousDocument::from_json(&text.replace("\"schema\":3", "\"schema\":4")),
        Err(DocumentError::UnsupportedSchema(4))
    );
    // 旧档不得偷带新 key 或空点列
    let mut with_detail = previous.clone();
    with_detail.global = doc_with_global("detail.sharpen", 0.0).global;
    assert_eq!(
        with_detail.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::UnknownGlobalKey(
            "detail.sharpen".to_string()
        )),
        "v3 不得带上 C08 的画质轴"
    );
    let extra = text.replace("\"schema\":3", "\"schema\":3,\"repair_spots\":[]");
    assert_eq!(
        PreviousDocument::from_json(&extra),
        Err(DocumentError::Malformed),
        "旧档不得混入修补点"
    );
}

#[test]
fn content_key_includes_warp_controls_and_strokes() {
    let base = EditDocument::baseline();
    let slot = |controls: [f64; 5], stroke: bool| crate::WarpSlot {
        object_id: "warp-1".to_string(),
        interpretation: 1,
        person_object_id: "person-1".to_string(),
        enabled: true,
        controls,
        strokes: if stroke {
            vec![crate::LiquifyStroke {
                radius: 8.0,
                strength: 0.5,
                points: vec![
                    crate::Point { x: 10.0, y: 10.0 },
                    crate::Point { x: 20.0, y: 20.0 },
                ],
            }]
        } else {
            Vec::new()
        },
    };
    let neutral = [0.0; 5];
    let mut waist = neutral;
    waist[4] = 60.0;

    let a = base.clone().with_warp(Some(slot(neutral, false)));
    let b = base.clone().with_warp(Some(slot(waist, false)));
    let c = base.clone().with_warp(Some(slot(waist, true)));
    let d = base.clone().with_warp(Some(slot(waist, false)));
    assert_ne!(a.content_key(), b.content_key(), "控制值变化必须进内容身份");
    assert_ne!(b.content_key(), c.content_key(), "手推笔迹必须进内容身份");
    assert_eq!(b.content_key(), d.content_key(), "相同形变内容身份稳定");
}

// ===== V3-03/3.2：输入配置进内容身份 =====

#[test]
fn v303_input_profile_enters_content_identity() {
    let auto = EditDocument::baseline();
    let srgb = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: Some(InputProfile::Srgb),
        ..EditDocument::baseline()
    };
    let p3 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: Some(InputProfile::DisplayP3),
        ..EditDocument::baseline()
    };
    // 自动 / sRGB / P3 三者身份两两不同
    assert_ne!(auto.content_key(), srgb.content_key());
    assert_ne!(auto.content_key(), p3.content_key());
    assert_ne!(srgb.content_key(), p3.content_key());
    // 相同配置身份稳定
    let srgb_again = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: Some(InputProfile::Srgb),
        ..EditDocument::baseline()
    };
    assert_eq!(srgb.content_key(), srgb_again.content_key());
}

#[test]
fn v303_input_profile_is_orthogonal_to_schema() {
    // 输入配置不改变 schema 派生：清除后 schema 由剩余效果决定（正交于成像槽）
    let base = EditDocument::baseline();
    let with_profile = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: Some(InputProfile::DisplayP3),
        ..EditDocument::baseline()
    };
    assert_eq!(base.effective_schema(), with_profile.effective_schema());
    // 有 lens_blur 槽时 schema 由该槽决定，输入配置不掺入
    let lens = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        lens_blur: Some(LensBlurSlot::initial()),
        raw_develop: None,
        ..EditDocument::baseline()
    };
    let lens_p3 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        lens_blur: Some(LensBlurSlot::initial()),
        raw_develop: None,
        input_profile: Some(InputProfile::DisplayP3),
        ..EditDocument::baseline()
    };
    assert_eq!(lens.effective_schema(), lens_p3.effective_schema());
}

#[test]
fn v303_input_profile_roundtrips_and_absent_json_is_auto() {
    let p3 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: Some(InputProfile::DisplayP3),
        ..EditDocument::baseline()
    };
    let text = p3.to_json().unwrap();
    assert!(text.contains("display_p3"), "{text}");
    assert_eq!(EditDocument::from_json(&text).unwrap(), p3);

    // 显式自动：序列化省略该字段，身份与缺省旧档一致
    let auto_text = EditDocument::baseline().to_json().unwrap();
    assert!(!auto_text.contains("input_profile"), "{auto_text}");
    assert_eq!(
        EditDocument::from_json(&auto_text).unwrap().input_profile,
        None
    );

    // 旧档（无 input_profile 字段）严格解析仍成功，且为自动 —— 向后兼容。
    // 用真实序列化结果构造，避免手写 JSON 与 typed ParamSet/Curves 格式不符。
    let p3_text = p3.to_json().unwrap();
    let legacy_json = p3_text.replace(",\"input_profile\":\"display_p3\"", "");
    assert!(!legacy_json.contains("input_profile"), "夹具应已移除该字段");
    let parsed = EditDocument::from_json(&legacy_json);
    assert!(parsed.is_ok(), "旧档必须可读: {parsed:?}");
    assert_eq!(parsed.unwrap().input_profile, None);
}

#[test]
fn v303_clearing_input_profile_restores_auto_identity() {
    // "恢复自动"移除非缺省指定后，身份回到从未指定过的自动文档
    let auto = EditDocument::baseline();
    let p3 = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: Some(InputProfile::DisplayP3),
        ..EditDocument::baseline()
    };
    let restored = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        input_profile: None,
        ..p3.clone()
    };
    assert_eq!(restored.content_key(), auto.content_key());
    // 而且复原后 is_baseline 也回到真
    assert!(restored.is_baseline());
    assert!(!p3.is_baseline());
}

fn raw_segment_for_doc() -> crate::raw_develop::RawDevelopSegment {
    use crate::raw_develop::*;
    RawDevelopSegment {
        version: RAW_DEVELOP_SEGMENT_VERSION,
        baseline: RawBaseline {
            version: RAW_DEVELOP_SEGMENT_VERSION,
            decoder_id: "com.nikon.raw-image|4.5.0".into(),
            wb_basis: WhiteBalanceBasis::AsShot,
            neutral_temperature: 5000.0,
            neutral_tint: 11.0,
            highlight_recovery: true,
            luminance_denoise: 30,
            color_denoise: 40,
            sharpen: 20,
            lens_state: LensCorrectionState::NoData,
        },
        overrides: RawOverrides::default(),
        lens: LensManuals::default(),
    }
}

#[test]
fn v304_raw_segment_sets_schema_v14_and_enters_content_key() {
    let mut doc = EditDocument::baseline();
    doc.raw_develop = Some(raw_segment_for_doc());
    doc.schema = doc.effective_schema();
    assert_eq!(doc.schema, crate::RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION);
    // RAW 源可用
    assert!(doc.validate(EXTENT, SourceKind::Raw).is_ok());
    // 段进入内容身份：有段与无段不同
    assert_ne!(doc.content_key(), EditDocument::baseline().content_key());
    // 有段即非基线
    assert!(!doc.is_baseline());
}

#[test]
fn v304_raw_segment_rejected_for_ordinary_source() {
    let mut doc = EditDocument::baseline();
    doc.raw_develop = Some(raw_segment_for_doc());
    doc.schema = doc.effective_schema();
    assert_eq!(
        doc.validate(EXTENT, SourceKind::Ordinary),
        Err(DocumentError::RawDevelopNotApplicable)
    );
}

#[test]
fn v304_raw_segment_equal_override_normalizes_to_same_content_key() {
    let mut a = EditDocument::baseline();
    a.raw_develop = Some(raw_segment_for_doc());
    a.schema = a.effective_schema();

    let mut b = a.clone();
    let mut seg = b.raw_develop.clone().unwrap();
    seg.overrides.color_denoise = Some(40); // 等于初值
    b.raw_develop = Some(seg);
    b = b.normalized(EXTENT);

    assert_eq!(a.content_key(), b.content_key());
}

#[test]
fn v304_raw_segment_json_roundtrip_preserves_segment() {
    let mut doc = EditDocument::baseline();
    doc.raw_develop = Some(raw_segment_for_doc());
    doc.schema = doc.effective_schema();
    let json = serde_json::to_string(&doc).unwrap();
    assert!(json.contains("raw_develop"));
    let parsed: EditDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.raw_develop, doc.raw_develop);
    assert_eq!(parsed.content_key(), doc.content_key());
}

// ===== V3-08 · 光色段 =====

fn light_segment_for_doc() -> crate::light_color::LightColorSegment {
    use crate::light_color::{ColorGrading, LightColorSegment};
    let mut grading = ColorGrading::default();
    grading.highlights.saturation = 25;
    LightColorSegment {
        grading: Some(grading),
        ..LightColorSegment::default()
    }
}

#[test]
fn v308_light_color_sets_schema_v16_and_enters_content_key() {
    use crate::LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION;
    let mut doc = EditDocument::baseline();
    doc.light_color = Some(light_segment_for_doc());
    doc.schema = doc.effective_schema();
    assert_eq!(doc.schema, LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION);
    assert!(doc.validate(EXTENT, SourceKind::Ordinary).is_ok());
    assert_ne!(doc.content_key(), EditDocument::baseline().content_key());
    assert!(!doc.is_baseline());
    assert!(!doc.is_unmodified(EXTENT));
}

#[test]
fn v308_neutral_light_color_normalizes_away_and_schema_falls_back() {
    use crate::light_color::{ColorGrading, LightColorSegment};
    let mut doc = EditDocument::baseline();
    // 显式中性段 + 构图扩展段：归一后只剩构图段，schema 回落到 v15。
    doc.frame_extras = Some(crate::frame_extras::FrameExtras {
        flip_h: true,
        ..crate::frame_extras::FrameExtras::default()
    });
    doc.light_color = Some(LightColorSegment {
        grading: Some(ColorGrading::default()),
        ..LightColorSegment::default()
    });
    let doc = doc.normalized(EXTENT);
    assert!(doc.light_color.is_none());
    assert_eq!(doc.schema, crate::FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION);
}

#[test]
fn v308_light_color_json_roundtrip_preserves_all_three_segments() {
    let mut doc = EditDocument::baseline();
    // 三段共存：RAW 显影（先换成普通图可容纳的光色/构图，这里只验 JSON 字段不校验源）。
    doc.light_color = Some(light_segment_for_doc());
    doc.frame_extras = Some(crate::frame_extras::FrameExtras {
        flip_h: true,
        ..crate::frame_extras::FrameExtras::default()
    });
    doc.schema = doc.effective_schema();
    assert_eq!(doc.schema, crate::LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION);
    let json = doc.to_json().unwrap();
    assert!(json.contains("light_color"));
    assert!(json.contains("frame_extras"));
    let parsed = EditDocument::from_json(&json).unwrap();
    assert_eq!(parsed.light_color, doc.light_color);
    assert_eq!(parsed.frame_extras, doc.frame_extras);
    assert_eq!(parsed.content_key(), doc.content_key());
}

#[test]
fn v308_disabled_group_value_survives_content_key_but_not_imaging() {
    use crate::light_color::{ColorGrading, LightColorGroups, LightColorSegment};
    let base = LightColorSegment {
        groups: LightColorGroups {
            grading: false,
            ..LightColorGroups::default()
        },
        ..LightColorSegment::default()
    };
    let mut with_value = base.clone();
    with_value.grading = Some(ColorGrading {
        highlights: crate::light_color::GradeBand {
            saturation: 30,
            ..crate::light_color::GradeBand::NEUTRAL
        },
        ..ColorGrading::default()
    });
    // 停用组改值：内容身份不同，成像身份相同。
    assert_ne!(base.canonical(), with_value.canonical());
    assert_eq!(base.imaging_canonical(), with_value.imaging_canonical());
}

// ===== V3-22 / 1.1：图层树接入文档、版本组与快照、旧栈转换 =====

fn v322_tree_with_photo() -> crate::LayerComposition {
    use crate::{LayerBlendMode, LayerKind, LayerNode, NodeTransform, PhotoSource};
    let mut tree = crate::LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "人物".into(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: true,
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
    tree
}

#[test]
fn v322_roundtrip_with_hdr_depth_and_tree() {
    use crate::hdr::{HdrBranch, HdrInput, HdrSegment, SdrBase};
    let mut doc = EditDocument::default().with_layer_composition(Some(v322_tree_with_photo()));
    // 同时带 HDR 与景深段：schema 仍须派生到 v26（树优先）。
    doc.hdr = Some(HdrSegment {
        version: crate::hdr::HDR_SEGMENT_VERSION,
        input: HdrInput::new(HdrBranch::PqMaster, 1, SdrBase::Verified),
        highlight_ev: 0.5,
        enabled: true,
        blocked: None,
    });
    doc.photo_blur = Some(crate::PhotoBlurSegment {
        version: crate::PHOTO_BLUR_SEGMENT_VERSION,
        depth: None,
        motion: Some(crate::MotionBlurItem::initial()),
    });
    doc.schema = doc.effective_schema();
    assert_eq!(doc.schema, crate::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION);

    let json = doc.to_json().unwrap();
    let back = EditDocument::from_json(&json).unwrap();
    assert_eq!(back, doc, "HDR+景深+树三共存的文档须逐字节往返");
    assert!(back.layer_composition.as_ref().unwrap().is_effective());
    assert!(back.hdr.is_some());
    assert!(back.photo_blur.is_some());
    assert!(back.validate((100, 100), SourceKind::Raw).is_ok());
}

#[test]
fn v322_illegal_relations_rejected() {
    use crate::{LayerBlendMode, LayerKind, LayerMaskRef, LayerNode, NodeTransform, RepairRef};
    // 背景关联指向不存在的主体。
    let mut tree = v322_tree_with_photo();
    tree.root.children[0].background_for = Some(999);
    assert_eq!(
        tree.validate(),
        Err(crate::LayerCompositionError::BackgroundTarget)
    );

    // 修复层指向非照片节点。
    let mut tree = v322_tree_with_photo();
    tree.root.children.push(LayerNode {
        id: 3,
        name: "修复".into(),
        kind: LayerKind::Repair(RepairRef {
            photo_id: 999,
            object_id: "r".into(),
            content_id: "c".into(),
            enabled: true,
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
    assert_eq!(
        tree.validate(),
        Err(crate::LayerCompositionError::RepairTarget)
    );

    // 蒙版引用缺对象身份。
    let mut tree = v322_tree_with_photo();
    tree.root.children[0].mask = Some(LayerMaskRef {
        object_id: String::new(),
        content_id: "c".into(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    });
    assert_eq!(tree.validate(), Err(crate::LayerCompositionError::MaskRef));

    // 与旧平铺栈同时非空有效 → 文档校验拒绝。
    let mut stack = crate::CompositionStack::new();
    stack.layers.push(crate::CompositionLayer {
        id: 1,
        content: crate::LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: crate::LayerTransform::default(),
        background: false,
    });
    let doc = EditDocument::default()
        .with_layer_composition(Some(v322_tree_with_photo()))
        .with_composition(Some(stack));
    assert_eq!(
        doc.validate((100, 100), SourceKind::Ordinary),
        Err(DocumentError::CompositionConflict)
    );
}

#[test]
fn v322_legacy_upgrade_and_undo_cutout_once() {
    use crate::composition::{CompositionLayer, CompositionStack, LayerContent, LayerTransform};
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: true,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    });
    // 首次升级：旧栈转树，主体裁切标志只保留一次。
    let tree = crate::LayerComposition::from_legacy_stack(&stack);
    assert!(tree.validate().is_ok());
    let cutouts = tree
        .root
        .children
        .iter()
        .filter(|n| {
            matches!(
                &n.kind,
                crate::LayerKind::Photo(crate::PhotoSource::CurrentPhoto {
                    subject_cutout: true,
                    ..
                })
            )
        })
        .count();
    assert_eq!(cutouts, 1, "主体裁切只保留一次，不能在图层阶段再乘一次");
    // 撤销：回到旧栈仍可独立解释（空树不携带新身份）。
    let undone = EditDocument::default().with_composition(Some(stack));
    assert!(undone.layer_composition.is_none());
    assert_eq!(
        undone.effective_schema(),
        crate::COMPOSITION_DOCUMENT_SCHEMA_VERSION
    );
    assert!(undone.validate((100, 100), SourceKind::Ordinary).is_ok());
}

#[test]
fn v408_smooth_curve_serialization_schema_and_engine() {
    use crate::plan::ImageVersions;
    use crate::{
        CurveChannel, CurveInterpolation, CurvePoint, SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION,
        SMOOTH_CURVE_ENGINE_VERSION,
    };
    let smooth = ToneCurve {
        interpolation: CurveInterpolation::Smooth,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let mut doc = EditDocument::baseline();
    doc.curves.set(CurveChannel::Rgb, Some(smooth.clone()));
    assert_eq!(doc.effective_schema(), SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION);
    doc.schema = doc.effective_schema();
    let json = doc.to_json().unwrap();
    assert!(json.contains("\"interpolation\":\"smooth\""), "{json}");
    assert!(json.contains("\"schema\":28"), "{json}");

    let mut linear_doc = EditDocument::baseline();
    linear_doc.curves.set(
        CurveChannel::Rgb,
        Some(ToneCurve {
            interpolation: CurveInterpolation::Linear,
            points: smooth.points.clone(),
        }),
    );
    let linear_json = linear_doc.to_json().unwrap();
    assert!(
        !linear_json.contains("interpolation"),
        "旧折线省略字段：{linear_json}"
    );
    assert_eq!(linear_doc.schema, crate::DOCUMENT_SCHEMA_VERSION);

    let base = ImageVersions {
        engine: SMOOTH_CURVE_ENGINE_VERSION.to_string(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    };
    assert!(base.is_supported_group());
    let derived = ImageVersions {
        engine: crate::ENGINE_VERSION.to_string(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    }
    .for_document(&doc);
    assert_eq!(derived.engine, SMOOTH_CURVE_ENGINE_VERSION);
    assert!(derived.accepts_document_schema(SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION));
    assert!(!derived.accepts_document_schema(crate::DOCUMENT_SCHEMA_VERSION));

    // 未知插值模式按坏数据拒绝。
    let bad = linear_json.replace("{\"points\":", "{\"interpolation\":\"cubic\",\"points\":");
    assert!(EditDocument::from_json(&bad).is_err());

    // 清除最后一条平滑曲线后回到其余保留段派生。
    doc.curves.set(CurveChannel::Rgb, None);
    doc.schema = doc.effective_schema();
    assert_eq!(doc.schema, crate::DOCUMENT_SCHEMA_VERSION);
    // 停用曲线组仍保留平滑元数据、文档版本与内容身份。
    let mut disabled = EditDocument::baseline();
    disabled.curves.set(CurveChannel::Rgb, Some(smooth));
    disabled.light_color = Some(crate::light_color::LightColorSegment {
        groups: crate::light_color::LightColorGroups {
            curves: false,
            ..crate::light_color::LightColorGroups::default()
        },
        ..crate::light_color::LightColorSegment::default()
    });
    disabled.schema = disabled.effective_schema();
    assert_eq!(disabled.schema, SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION);
    assert!(disabled.curves.has_smooth());
}
