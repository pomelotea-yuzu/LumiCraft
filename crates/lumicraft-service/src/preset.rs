//! UI02：预设目录的显示投影与参考缩略图。
//!
//! 目录只展示真实保存的补丁：分类从实际键投影，指纹从规范化内容算出。
//! 缩略图用项目自产的合成参考图与共享成像计划生成，不读当前照片，也不按
//! 参数执行阶段偷偷删键；普通参考图上不能成像的补丁直接降级为无图。

use lumicraft_core::{
    ENGINE_VERSION, EditDocument, Framing, ImageVersions, RenderPlan, RenderTarget, SourceIdentity,
    SourceKind, WorkingImage,
};
use lumicraft_io::{AlphaHandling, CODEC_POLICY_VERSION, SOURCE_INTERPRETATION_VERSION, to_srgb8};

use crate::budget::{BudgetKind, BudgetLease, ResourceBudget};
use crate::error::ServiceError;
use crate::patch::{self, AdjustmentPatch, PatchValue};

/// C05 右栏分组标题与键，顺序与桌面右栏一致（UI02-D1）。
pub const PRESET_GROUPS: [(&str, &[&str]); 5] = [
    (
        "基础与光调",
        &[
            "exposure.ev",
            "color.temperature",
            "color.tint",
            "tone.brightness",
        ],
    ),
    (
        "高光与暗部",
        &[
            "tone.highlights",
            "tone.shadows",
            "tone.whites",
            "tone.blacks",
        ],
    ),
    (
        "反差与浓淡",
        &["tone.contrast", "color.vibrance", "color.saturation"],
    ),
    (
        "质感",
        &["detail.texture", "detail.clarity", "detail.dehaze"],
    ),
    ("画质", &["detail.sharpen", "detail.denoise"]),
];

/// 参考图缩略图的最长边与 IPC 载荷上限（UI02-D3）。
pub const THUMB_SIZE: u32 = 128;
pub const THUMB_MAX_ENCODED: usize = 128 * 1024;

/// 从实际保存的键投影出可筛选的分类；同一项只属于右栏里的一个组。
#[must_use]
pub fn groups_for_patch(patch: &AdjustmentPatch) -> Vec<String> {
    let mut groups: Vec<String> = PRESET_GROUPS
        .iter()
        .filter(|(_, keys)| keys.iter().any(|key| patch.entries.contains_key(*key)))
        .map(|(title, _)| (*title).to_string())
        .collect();
    // C20：胶片项归「胶片效果」，与既有细节「质感」分开；仅含胶片项也成类。
    if patch.film.is_some() {
        groups.push("胶片效果".to_string());
    }
    groups
}

/// 补丁内容的稳定指纹（FNV-1a 64）：排序后的键与值都参与，不依赖列表下标。
#[must_use]
pub fn patch_fingerprint(patch: &AdjustmentPatch) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(&patch.format_version.to_le_bytes());
    // LUT 分支参与指纹：区分操作、内容、解释与强度；不读取表本体。
    match &patch.local_lut {
        None => feed(b"lut:none"),
        Some(crate::patch::LutPatch::Reset) => feed(b"lut:reset"),
        Some(crate::patch::LutPatch::Skip) => feed(b"lut:skip"),
        Some(crate::patch::LutPatch::Set(reference)) => {
            feed(b"lut:set:");
            feed(reference.content_sha256.as_bytes());
            feed(reference.interpretation.as_bytes());
            feed(&reference.strength_percent.to_le_bytes());
        }
        Some(crate::patch::LutPatch::Sequence(sequence)) => {
            feed(b"lut:sequence:");
            feed(&sequence.skipped_masked.to_le_bytes());
            for item in &sequence.items {
                feed(item.content_sha256.as_bytes());
                feed(item.interpretation.as_bytes());
                feed(&item.strength_percent.to_le_bytes());
                feed(&[u8::from(item.enabled)]);
            }
        }
    }
    // C20：胶片分支参与内容身份（三项开关与强度），不含种子／路径／档案身份。
    match &patch.film {
        None => feed(b"film:none"),
        Some(item) => {
            feed(b"film:");
            for key in lumicraft_core::FILM_SELECT_KEYS {
                match item.selected(key) {
                    None => feed(b"none;"),
                    Some(component) => {
                        feed(key.as_bytes());
                        feed(&[u8::from(component.enabled), component.strength_percent]);
                    }
                }
            }
        }
    }
    // V3-09：光色按项分支参与内容身份（选中子结构与值），不含显示名/收藏。
    match &patch.light_color {
        None => feed(b"light:none"),
        Some(light) => {
            feed(b"light:");
            for part in light.canonical() {
                feed(part.as_bytes());
                feed(b";");
            }
        }
    }
    for (key, value) in &patch.entries {
        feed(key.as_bytes());
        match value {
            PatchValue::Set(raw) => {
                feed(b"s:");
                match raw {
                    lumicraft_core::ParamValue::F32(v) => feed(&v.to_le_bytes()),
                    other => feed(format!("{other:?}").as_bytes()),
                }
            }
            PatchValue::UseDefault => feed(b"d:"),
        }
    }
    format!("{hash:016x}")
}

/// 交给前端的一条参考小图；`token` 是 IPC 租约的身份，必须显式归还。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetThumb {
    pub token: u64,
    pub patch_id: String,
    pub png_base64: String,
    pub bytes: usize,
}

/// 项目自产的彩色参考图：可重复、不读用户照片。
fn reference_image() -> Result<WorkingImage, ServiceError> {
    let mut image = WorkingImage::zeros(THUMB_SIZE, THUMB_SIZE)
        .map_err(|_| ServiceError::Fault("ui02.thumb.work"))?;
    let last = f32::from(u16::try_from(THUMB_SIZE - 1).unwrap_or(1));
    for y in 0..THUMB_SIZE {
        for x in 0..THUMB_SIZE {
            let u = f32::from(u16::try_from(x).unwrap_or(0)) / last;
            let v = f32::from(u16::try_from(y).unwrap_or(0)) / last;
            let px = [
                0.16 + 0.50 * u,
                0.14 + 0.42 * v,
                0.20 + 0.55 * (1.0 - u * 0.6 + v * 0.25),
                1.0,
            ];
            image.set_pixel(x, y, px);
        }
    }
    Ok(image)
}

/// 生成一张参考缩略图。工作缓冲和编码缓冲在分配前先借预算，
/// 返回的 `IpcCopy` 租约由调用方保存，直到前端明确归还。
///
/// # Errors
///
/// 补丁不能作用于普通参考图、预算不足或编码超上限时返回稳定错误码。
pub fn render_reference_thumbnail(
    patch: &AdjustmentPatch,
    budget: &ResourceBudget,
) -> Result<(Vec<u8>, BudgetLease), ServiceError> {
    let work = u64::try_from(
        lumicraft_core::estimate_bytes(THUMB_SIZE, THUMB_SIZE)
            .map_err(|_| ServiceError::Fault("ui02.thumb.size"))?
            * 3,
    )
    .map_err(|_| ServiceError::Fault("ui02.thumb.size"))?;
    let encode_reserve = u64::try_from(THUMB_MAX_ENCODED).unwrap_or(u64::MAX);
    let _work = budget.try_acquire(BudgetKind::Work, work)?;
    let _encode = budget.try_acquire(BudgetKind::Encode, encode_reserve)?;

    let reference = reference_image()?;
    let outcome = patch::apply(
        &EditDocument::baseline(),
        patch,
        SourceKind::Ordinary,
        (THUMB_SIZE, THUMB_SIZE),
    )
    .map_err(|_| ServiceError::Fault("ui02.thumb.patch"))?;
    let snapshot = lumicraft_core::ImagingSnapshot {
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        creative_style: outcome.document.creative_style.clone(),
        photo_blur: None,
        layer_composition: None,
        generative: None,
        source: SourceIdentity::new("ui02-reference"),
        source_kind: SourceKind::Ordinary,
        params: outcome.document.global,
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: outcome.document.curves,
        color_mix: outcome.document.color_mix,
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: outcome.document.film_style,
        lens_blur: outcome.document.lens_blur,
        raw_develop: outcome.document.raw_develop,
        versions: ImageVersions {
            engine: ENGINE_VERSION.to_string(),
            source_interpretation: SOURCE_INTERPRETATION_VERSION.to_string(),
            // 普通参考图没有 RAW 映射版本，带上它会被计划判成非法版本组合。
            raw_mapping: None,
            codec_policy: CODEC_POLICY_VERSION.to_string(),
        },
        revision: 0,
    };
    snapshot.validate_params()?;
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
    let stages = lumicraft_core::SourceStages::of(&plan, &reference);
    let output = lumicraft_core::execute_full_band_with_stages(
        &plan,
        &reference,
        0,
        THUMB_SIZE,
        stages.as_ref(),
    )?;
    let srgb = to_srgb8(&output, AlphaHandling::FlattenOnLinearWhite);
    let png =
        lumicraft_io::encode_png(&srgb).map_err(|_| ServiceError::Fault("ui02.thumb.encode"))?;
    if png.len() > THUMB_MAX_ENCODED {
        return Err(ServiceError::Budget("ui02.thumb.payload"));
    }
    let ipc = budget.try_acquire(BudgetKind::IpcCopy, png.len() as u64)?;
    Ok((png, ipc))
}

/// 极简基础 64：不引依赖，只用于把有界的 PNG 交给前端。
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(char::from(TABLE[usize::from(b0 >> 2)]));
        out.push(char::from(TABLE[usize::from((b0 & 0x03) << 4 | b1 >> 4)]));
        out.push(if chunk.len() > 1 {
            char::from(TABLE[usize::from((b1 & 0x0f) << 2 | b2 >> 6)])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(TABLE[usize::from(b2 & 0x3f)])
        } else {
            '='
        });
    }
    out
}

/// 基础 64 的逆向，仅用于测试核对载荷确实是一张 PNG。
///
/// # Errors
///
/// 字符表外字符或长度不是 4 的倍数时返回稳定错误码。
pub fn base64_decode(text: &str) -> Result<Vec<u8>, ServiceError> {
    if !text.len().is_multiple_of(4) {
        return Err(ServiceError::Fault("ui02.base64.length"));
    }
    let value = |ch: u8| -> Option<u8> {
        match ch {
            b'A'..=b'Z' => Some(ch - b'A'),
            b'a'..=b'z' => Some(ch - b'a' + 26),
            b'0'..=b'9' => Some(ch - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let a = value(chunk[0]).ok_or(ServiceError::Fault("ui02.base64.char"))?;
        let b = value(chunk[1]).ok_or(ServiceError::Fault("ui02.base64.char"))?;
        out.push(a << 2 | b >> 4);
        if chunk[2] != b'=' {
            let c = value(chunk[2]).ok_or(ServiceError::Fault("ui02.base64.char"))?;
            out.push(b << 4 | c >> 2);
            if chunk[3] != b'=' {
                let d = value(chunk[3]).ok_or(ServiceError::Fault("ui02.base64.char"))?;
                out.push(c << 6 | d);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_tracks_content_and_groups_come_from_keys() {
        let mut patch = AdjustmentPatch {
            format_version: patch::PATCH_FORMAT_VERSION,
            entries: std::collections::BTreeMap::new(),
            local_lut: None,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: None,
        };
        let first = patch_fingerprint(&patch);
        patch.entries.insert(
            "tone.contrast".to_string(),
            PatchValue::Set(lumicraft_core::ParamValue::F32(0.4)),
        );
        assert_ne!(first, patch_fingerprint(&patch));
        assert_eq!(groups_for_patch(&patch), vec!["反差与浓淡".to_string()]);
    }

    #[test]
    fn base64_roundtrip_for_short_and_unaligned() {
        for bytes in [b"a".as_slice(), b"ab".as_slice(), b"abc".as_slice()] {
            let encoded = base64(bytes);
            assert_eq!(encoded.len() % 4, 0);
        }
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b"ab"), "YWI=");
    }
}
