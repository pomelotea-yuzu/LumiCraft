//! V3-23 · 排版题签的字段读取与冻结。
//!
//! 分工：本模块只管「按确切来源身份与请求代次接收字段值、区分三种状态、冻结成
//! 可出片的文本」，不做成像、不读文件字节（读取由调用方按 io 的四项参数读取 +
//! 机身/日期探测完成后把结果交给本模块）。
//!
//! 口径（设计 §4、审阅 R4）：
//! - 自动字段有且仅有三种终态：**确认缺失**（标签确实没有）、**已核验值**、**读失败**。
//!   还在读取是第四种「未核实」中间态，绝不当作缺失，也不采用上一张的旧值。
//! - 只接受当前框绑定内容身份 + 请求代次匹配的回执，迟到/换片后的旧回执一律丢弃。
//! - 手动覆盖含显式空值；隐藏字段不占多余分隔符。手动空值可恢复自动。
//! - 已核验的缺失按设置排版（默认不留分隔符）；隐藏框若只用于题签，已核验值可随
//!   成片文字冻结，续跑无需再读原片。
//! - 排进画面的拍摄信息不写入成片文件元数据。

#![allow(clippy::too_many_lines)]

use std::collections::BTreeMap;

use lumicraft_core::{Caption, CaptionField, CaptionFieldValue, ExifFieldKind};

/// 一个自动字段的核验状态。与手动覆盖互斥。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutoFieldState {
    /// 请求已发出但回执未到；预检不能接纳。
    Pending,
    /// 已核验到值（冻结文本）。
    Verified(String),
    /// 已确认来源确实没有该标签（非读取失败）。
    ConfirmedMissing,
    /// 读取失败，带稳定原因码。
    ReadFailed(String),
}

/// 一条字段回执。携带来源框的确切内容身份与请求代次。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionFieldReceipt {
    pub frame_content_id: String,
    pub request_generation: u64,
    pub kind: ExifFieldKind,
    pub state: AutoFieldState,
}

/// 题签解析器：持有当前来源身份与代次，逐字段接收回执并冻结。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionResolver {
    /// 当前框绑定的确切内容身份；空表示空占位（无来源）。
    pub frame_content_id: String,
    /// 当前请求代次；换片/改来源时递增，旧代次回执作废。
    pub generation: u64,
    /// 已核验字段：类别 → 状态。
    fields: BTreeMap<ExifFieldKind, AutoFieldState>,
}

impl CaptionResolver {
    #[must_use]
    pub fn new(frame_content_id: String) -> Self {
        Self {
            frame_content_id,
            generation: 1,
            fields: BTreeMap::new(),
        }
    }

    /// 换片：更新来源身份并递增代次，清掉旧来源的全部已核验值。
    pub fn rebind(&mut self, frame_content_id: String) {
        self.frame_content_id = frame_content_id;
        self.generation += 1;
        self.fields.clear();
    }

    /// 接收一条字段回执；来源身份或代次不匹配时丢弃，返回 `false`。
    pub fn accept(&mut self, receipt: CaptionFieldReceipt) -> bool {
        if receipt.frame_content_id != self.frame_content_id
            || receipt.request_generation != self.generation
        {
            return false;
        }
        self.fields.insert(receipt.kind, receipt.state);
        true
    }

    fn auto_state(&self, kind: ExifFieldKind) -> AutoFieldState {
        if self.frame_content_id.is_empty() {
            // 空占位：自动字段按无来源处理（视为确认缺失，可隐藏）。
            return AutoFieldState::ConfirmedMissing;
        }
        self.fields
            .get(&kind)
            .cloned()
            .unwrap_or(AutoFieldState::Pending)
    }
}

/// 一个字段的冻结输出。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenField {
    pub kind: ExifFieldKind,
    /// 排进画面的文本；隐藏或确认缺失时为 `None`。
    pub text: Option<String>,
    /// 可见字段的来源状态，供预检展示。
    pub status: FrozenFieldStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FrozenFieldStatus {
    Manual,
    Hidden,
    Verified,
    ConfirmedMissing,
    /// 自动字段仍在读取（未核实）：预检需拦，可重试、手动覆盖或隐藏。
    Pending,
    /// 自动字段读取失败（未核实）：预检需拦，带稳定原因。
    ReadFailed,
}

impl FrozenFieldStatus {
    /// 未核实（等待或读取失败）：预检不能接纳。
    #[must_use]
    pub fn is_unverified(self) -> bool {
        matches!(self, Self::Pending | Self::ReadFailed)
    }
}

/// 预检结果：是否可接纳，以及逐字段状态与原因。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionPreflight {
    pub can_accept: bool,
    pub fields: Vec<FrozenField>,
    /// 未核实字段的稳定原因码（读取中/失败），可空。
    pub reasons: Vec<String>,
}

/// 按题签定义冻结所有字段：应用手动覆盖、隐藏与自动核验状态。
///
/// `missing_style` 为确认缺失时排版的文本（`None` 表示不留分隔符/不显示）。
#[must_use]
pub fn freeze_caption(
    caption: &Caption,
    resolver: &CaptionResolver,
    missing_style: Option<&str>,
) -> CaptionPreflight {
    let mut fields = Vec::with_capacity(caption.fields.len());
    let mut reasons = Vec::new();
    let mut can_accept = true;
    for field in &caption.fields {
        let (frozen, reason) = freeze_field(field, resolver, missing_style);
        if let Some(reason) = reason {
            can_accept = false;
            reasons.push(reason);
        }
        fields.push(frozen);
    }
    CaptionPreflight {
        can_accept,
        fields,
        reasons,
    }
}

fn freeze_field(
    field: &CaptionField,
    resolver: &CaptionResolver,
    missing_style: Option<&str>,
) -> (FrozenField, Option<String>) {
    match &field.value {
        CaptionFieldValue::Hidden => (
            FrozenField {
                kind: field.kind,
                text: None,
                status: FrozenFieldStatus::Hidden,
            },
            None,
        ),
        CaptionFieldValue::Manual(text) => (
            FrozenField {
                kind: field.kind,
                text: Some(text.clone()),
                status: FrozenFieldStatus::Manual,
            },
            None,
        ),
        CaptionFieldValue::Auto => match resolver.auto_state(field.kind) {
            AutoFieldState::Verified(value) => (
                FrozenField {
                    kind: field.kind,
                    text: Some(format_value(field, &value)),
                    status: FrozenFieldStatus::Verified,
                },
                None,
            ),
            AutoFieldState::ConfirmedMissing => (
                FrozenField {
                    kind: field.kind,
                    text: missing_style.map(str::to_string),
                    status: FrozenFieldStatus::ConfirmedMissing,
                },
                None,
            ),
            AutoFieldState::Pending => (
                FrozenField {
                    kind: field.kind,
                    text: None,
                    status: FrozenFieldStatus::Pending,
                },
                Some(format!("{}:pending", field.kind.as_str())),
            ),
            AutoFieldState::ReadFailed(code) => (
                FrozenField {
                    kind: field.kind,
                    text: None,
                    status: FrozenFieldStatus::ReadFailed,
                },
                Some(format!("{}:read_failed:{}", field.kind.as_str(), code)),
            ),
        },
    }
}

/// 按格式串填值：`{v}` 占位替换为实际值；格式为空时原值。
fn format_value(field: &CaptionField, value: &str) -> String {
    if field.format.is_empty() {
        return value.to_string();
    }
    field.format.replace("{v}", value)
}

/// 把冻结字段拼成排进画面的文本，跳过隐藏与确认缺失，不留多余分隔符。
#[must_use]
pub fn render_caption_line(frozen: &CaptionPreflight, separator: &str) -> String {
    frozen
        .fields
        .iter()
        .filter_map(|f| f.text.as_deref())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

/// 题签字段之间的分隔符；缺失或隐藏字段不留多余分隔符。
pub const CAPTION_SEPARATOR: &str = " · ";

/// V4-20 · 题签回执的作用域：作品或套版行、修订、来源框、绑定与请求代次。
/// 换片、换框、切行或离开后，作用域不符的回执作废。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionScope {
    /// `work`（作品）或后续的套版行。
    pub target_kind: String,
    pub target_id: String,
    pub revision: u64,
    pub caption_node_id: u64,
    pub source_frame_id: u64,
    pub content_id: String,
    pub variant_id: String,
    pub binding_revision: u64,
    pub request_generation: u64,
}

/// 单个字段的解析视图（取值方式、状态与实际排进画面的文本）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCaptionField {
    pub kind: ExifFieldKind,
    pub format: String,
    /// `auto` | `manual` | `hidden`
    pub mode: String,
    pub status: FrozenFieldStatus,
    pub text: Option<String>,
}

/// 题签字形信息：实际字体、回退位置与缺字提示（画布与输出检查共用）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionGlyphInfo {
    pub requested_font: String,
    pub primary_font: String,
    pub fonts_used: Vec<String>,
    /// 与主字体不同的实际回退字体。
    pub fallback_fonts: Vec<String>,
    /// 请求的字体族不可用（实际按回退字体排版）。
    pub font_missing: bool,
    pub missing_glyphs: usize,
    pub line_count: usize,
    pub layout: crate::layout_glyphs::GlyphLayout,
}

/// 一份题签解析回执：解析字段、可接纳状态、排进画面的文字与字形信息。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionResolution {
    pub scope: CaptionScope,
    /// `verified` | `empty` | `failed:<code>`
    pub source_state: String,
    pub fields: Vec<ResolvedCaptionField>,
    pub can_accept: bool,
    pub reasons: Vec<String>,
    pub line: String,
    pub glyphs: Option<CaptionGlyphInfo>,
    pub glyph_error: Option<String>,
}

/// 由实际读取的字段状态构造解析器（来源身份与代次与回执口径一致）。
#[must_use]
pub fn resolver_from_states(
    frame_content_id: &str,
    states: &[(ExifFieldKind, AutoFieldState)],
) -> CaptionResolver {
    let mut resolver = CaptionResolver::new(frame_content_id.to_string());
    let generation = resolver.generation;
    for (kind, state) in states {
        resolver.accept(CaptionFieldReceipt {
            frame_content_id: frame_content_id.to_string(),
            request_generation: generation,
            kind: *kind,
            state: state.clone(),
        });
    }
    resolver
}

/// 由题签定义与解析器形成字段视图与排进画面的文字（缺失策略取题签自身设置）。
#[must_use]
pub fn resolve_caption(
    caption: &Caption,
    resolver: &CaptionResolver,
    source_state: &str,
) -> (CaptionPreflight, String, Vec<ResolvedCaptionField>) {
    let pre = freeze_caption(caption, resolver, caption.missing.placeholder());
    let line = render_caption_line(&pre, CAPTION_SEPARATOR);
    let fields = caption
        .fields
        .iter()
        .zip(pre.fields.iter())
        .map(|(field, frozen)| {
            let mode = match &field.value {
                CaptionFieldValue::Auto => "auto",
                CaptionFieldValue::Manual(_) => "manual",
                CaptionFieldValue::Hidden => "hidden",
            };
            ResolvedCaptionField {
                kind: field.kind,
                format: field.format.clone(),
                mode: mode.to_string(),
                status: frozen.status,
                text: frozen.text.clone(),
            }
        })
        .collect();
    let _ = source_state;
    (pre, line, fields)
}

/// 请求的字体族是否不在实际使用的字体里（`system` 与空表示系统字体，不判缺）。
#[must_use]
pub fn requested_font_missing(requested: &str, fonts_used: &[String]) -> bool {
    let requested = requested.trim();
    if requested.is_empty() || requested.eq_ignore_ascii_case("system") {
        return false;
    }
    let key: String = requested
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if key.is_empty() {
        return false;
    }
    !fonts_used.iter().any(|font| {
        let used: String = font
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        used.contains(&key)
    })
}

/// 由 Core Text 布局记录形成字形信息（实际字体、回退与缺字）。
#[must_use]
pub fn glyph_info(
    requested_font: &str,
    layout: &crate::layout_glyphs::GlyphLayout,
) -> CaptionGlyphInfo {
    let fonts_used = layout.fonts_used();
    let fallback_fonts: Vec<String> = fonts_used
        .iter()
        .filter(|font| **font != layout.primary_font)
        .cloned()
        .collect();
    CaptionGlyphInfo {
        requested_font: requested_font.to_string(),
        primary_font: layout.primary_font.clone(),
        font_missing: requested_font_missing(requested_font, &fonts_used),
        fonts_used,
        fallback_fonts,
        missing_glyphs: layout.missing_glyphs,
        line_count: layout.line_count,
        layout: layout.clone(),
    }
}

/// 把自动字段结果转成可缓存的核验记录：只存已核验或确认缺失，未核实不缓存。
#[must_use]
pub fn verified_cache_entry(state: &AutoFieldState) -> Option<String> {
    match state {
        AutoFieldState::Verified(value) => Some(format!("v:{value}")),
        AutoFieldState::ConfirmedMissing => Some("missing".to_string()),
        AutoFieldState::Pending | AutoFieldState::ReadFailed(_) => None,
    }
}

/// 把 io 读出的拍摄参数按字段类别格式化成核验状态。
///
/// 读取失败用 `read_failed` 稳定原因码区分；四项之外的类别（机身/镜头/日期）
/// 不属于拍摄参数表，来源确实没有该标签，记为确认缺失。
#[must_use]
pub fn field_state_from_meta(
    meta: Option<&lumicraft_io::exif::ShootingMeta>,
    kind: ExifFieldKind,
    read_failed: Option<&str>,
) -> AutoFieldState {
    if let Some(reason) = read_failed {
        return AutoFieldState::ReadFailed(reason.to_string());
    }
    let Some(meta) = meta else {
        return AutoFieldState::ConfirmedMissing;
    };
    let rational = |r: Option<&lumicraft_io::exif::Rational>| -> Option<String> {
        r.map(|v| {
            if v.denominator == 0 {
                return format!("{}", v.numerator);
            }
            if v.numerator == 1 && v.denominator > 1 {
                return format!("1/{}", v.denominator);
            }
            let value = f64::from(v.numerator) / f64::from(v.denominator);
            format!("{value:.1}")
        })
    };
    let value = match kind {
        ExifFieldKind::Shutter => rational(meta.exposure_time.as_ref()).map(|v| format!("{v}s")),
        ExifFieldKind::Aperture => rational(meta.f_number.as_ref()).map(|v| format!("f{v}")),
        ExifFieldKind::FocalLength => {
            rational(meta.focal_length.as_ref()).map(|v| format!("{v}mm"))
        }
        ExifFieldKind::Iso => meta.iso.map(|v| format!("ISO {v}")),
        ExifFieldKind::Camera | ExifFieldKind::Lens | ExifFieldKind::Date => None,
    };
    value.map_or(AutoFieldState::ConfirmedMissing, AutoFieldState::Verified)
}

/// 从已读出的拍摄参数生成一条字段回执（来源身份 + 代次由调用方给定）。
#[must_use]
pub fn receipt_from_meta(
    meta: Option<&lumicraft_io::exif::ShootingMeta>,
    frame_content_id: &str,
    generation: u64,
    kind: ExifFieldKind,
    read_failed: Option<&str>,
) -> CaptionFieldReceipt {
    CaptionFieldReceipt {
        frame_content_id: frame_content_id.to_string(),
        request_generation: generation,
        kind,
        state: field_state_from_meta(meta, kind, read_failed),
    }
}

/// 从完整 TIFF 元数据解析机身/镜头/日期文本；缺标签返回 `None`（确认缺失）。
#[must_use]
pub fn identity_field_text(
    meta: Option<&lumicraft_io::tiff::TiffMeta>,
    kind: ExifFieldKind,
) -> Option<String> {
    let meta = meta?;
    match kind {
        ExifFieldKind::Camera => match (&meta.make, &meta.model) {
            (Some(make), Some(model)) => Some(format!("{make} {model}")),
            (Some(make), None) => Some(make.clone()),
            (None, Some(model)) => Some(model.clone()),
            (None, None) => None,
        },
        ExifFieldKind::Date => meta.date_time_original.clone(),
        ExifFieldKind::Lens => meta.lens_model.clone(),
        ExifFieldKind::FocalLength
        | ExifFieldKind::Aperture
        | ExifFieldKind::Shutter
        | ExifFieldKind::Iso => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_io::exif::{Rational, ShootingMeta};

    fn meta() -> ShootingMeta {
        ShootingMeta {
            exposure_time: Some(Rational {
                numerator: 1,
                denominator: 250,
            }),
            f_number: Some(Rational {
                numerator: 28,
                denominator: 10,
            }),
            iso: Some(400),
            focal_length: Some(Rational {
                numerator: 35,
                denominator: 1,
            }),
        }
    }

    #[test]
    fn shooting_meta_maps_to_verified_text() {
        let m = meta();
        assert_eq!(
            field_state_from_meta(Some(&m), ExifFieldKind::Shutter, None),
            AutoFieldState::Verified("1/250s".to_string())
        );
        assert_eq!(
            field_state_from_meta(Some(&m), ExifFieldKind::Aperture, None),
            AutoFieldState::Verified("f2.8".to_string())
        );
        assert_eq!(
            field_state_from_meta(Some(&m), ExifFieldKind::Iso, None),
            AutoFieldState::Verified("ISO 400".to_string())
        );
        assert_eq!(
            field_state_from_meta(Some(&m), ExifFieldKind::FocalLength, None),
            AutoFieldState::Verified("35.0mm".to_string())
        );
    }

    #[test]
    fn non_shooting_tags_and_missing_values_are_confirmed_missing() {
        let m = meta();
        assert_eq!(
            field_state_from_meta(Some(&m), ExifFieldKind::Camera, None),
            AutoFieldState::ConfirmedMissing
        );
        let empty = ShootingMeta {
            iso: None,
            ..ShootingMeta::default()
        };
        assert_eq!(
            field_state_from_meta(Some(&empty), ExifFieldKind::Iso, None),
            AutoFieldState::ConfirmedMissing
        );
        assert_eq!(
            field_state_from_meta(None, ExifFieldKind::Shutter, None),
            AutoFieldState::ConfirmedMissing
        );
    }

    #[test]
    fn read_failure_is_distinct_from_missing() {
        assert_eq!(
            field_state_from_meta(Some(&meta()), ExifFieldKind::Iso, Some("io.decode")),
            AutoFieldState::ReadFailed("io.decode".to_string())
        );
        assert_eq!(
            verified_cache_entry(&AutoFieldState::ReadFailed("io.decode".into())),
            None,
            "读失败不缓存，与确认缺失区分"
        );
    }

    #[test]
    fn identity_fields_from_tiff_meta() {
        let m = lumicraft_io::tiff::TiffMeta {
            make: Some("Apple".to_string()),
            model: Some("iPhone 15 Pro".to_string()),
            orientation: None,
            color_space: None,
            date_time_original: Some("2026:12:21 10:30:00".to_string()),
            body_serial: Some("SN123".to_string()),
            lens_model: Some("FE 35mm F1.4 GM".to_string()),
        };
        assert_eq!(
            identity_field_text(Some(&m), ExifFieldKind::Camera),
            Some("Apple iPhone 15 Pro".to_string())
        );
        assert_eq!(
            identity_field_text(Some(&m), ExifFieldKind::Date),
            Some("2026:12:21 10:30:00".to_string())
        );
        assert_eq!(
            identity_field_text(Some(&m), ExifFieldKind::Lens),
            Some("FE 35mm F1.4 GM".to_string()),
            "镜头型号取 LensModel，不用机身序号顶替"
        );
        assert_eq!(
            identity_field_text(Some(&m), ExifFieldKind::Iso),
            None,
            "拍摄参数类不由 TIFF 身份字段提供"
        );
        assert_eq!(identity_field_text(None, ExifFieldKind::Camera), None);
    }

    #[test]
    fn receipt_carries_source_identity_and_generation() {
        let r = receipt_from_meta(Some(&meta()), "cid-a", 3, ExifFieldKind::Iso, None);
        assert_eq!(r.frame_content_id, "cid-a");
        assert_eq!(r.request_generation, 3);
        assert_eq!(r.kind, ExifFieldKind::Iso);
        assert_eq!(r.state, AutoFieldState::Verified("ISO 400".to_string()));
    }

    fn caption() -> Caption {
        Caption {
            source_frame_id: 2,
            fields: vec![
                CaptionField {
                    kind: ExifFieldKind::Camera,
                    format: "机：{v}".to_string(),
                    value: CaptionFieldValue::Auto,
                },
                CaptionField {
                    kind: ExifFieldKind::Lens,
                    format: String::new(),
                    value: CaptionFieldValue::Manual("手动镜头".to_string()),
                },
                CaptionField {
                    kind: ExifFieldKind::Date,
                    format: String::new(),
                    value: CaptionFieldValue::Auto,
                },
            ],
            style: lumicraft_core::CaptionStyle::default(),
            missing: lumicraft_core::CaptionMissingPolicy::default(),
        }
    }

    fn receipt(
        cid: &str,
        generation: u64,
        kind: ExifFieldKind,
        state: AutoFieldState,
    ) -> CaptionFieldReceipt {
        CaptionFieldReceipt {
            frame_content_id: cid.to_string(),
            request_generation: generation,
            kind,
            state,
        }
    }

    #[test]
    fn stale_and_wrong_source_receipts_rejected() {
        let mut resolver = CaptionResolver::new("cid-a".to_string());
        assert!(resolver.accept(receipt(
            "cid-a",
            1,
            ExifFieldKind::Camera,
            AutoFieldState::Verified("A7".into())
        )));
        // 同来源旧代次（0 < 当前 1）回执丢弃。
        assert!(!resolver.accept(receipt(
            "cid-a",
            0,
            ExifFieldKind::Camera,
            AutoFieldState::Verified("OLD".into())
        )));
        // 同代次重复回执是合法重试，可覆盖为最新值。
        assert!(resolver.accept(receipt(
            "cid-a",
            1,
            ExifFieldKind::Camera,
            AutoFieldState::Verified("A7".into())
        )));
        // 换片后旧来源回执丢弃。
        resolver.rebind("cid-b".to_string());
        assert!(!resolver.accept(receipt(
            "cid-a",
            2,
            ExifFieldKind::Camera,
            AutoFieldState::Verified("OLD".into())
        )));
        let pre = freeze_caption(&caption(), &resolver, None);
        assert_eq!(
            pre.fields[0].status,
            FrozenFieldStatus::Pending,
            "换片后不采用旧值（回到等待核验）"
        );
    }

    #[test]
    fn distinguishes_missing_pending_and_failed() {
        let mut resolver = CaptionResolver::new("cid".to_string());
        resolver.accept(receipt(
            "cid",
            1,
            ExifFieldKind::Camera,
            AutoFieldState::Verified("A7".into()),
        ));
        resolver.accept(receipt(
            "cid",
            1,
            ExifFieldKind::Date,
            AutoFieldState::ConfirmedMissing,
        ));
        let pre = freeze_caption(&caption(), &resolver, Some("—"));
        assert_eq!(pre.fields[0].status, FrozenFieldStatus::Verified);
        assert_eq!(pre.fields[0].text.as_deref(), Some("机：A7"));
        assert_eq!(pre.fields[1].status, FrozenFieldStatus::Manual);
        assert_eq!(pre.fields[1].text.as_deref(), Some("手动镜头"));
        assert_eq!(pre.fields[2].status, FrozenFieldStatus::ConfirmedMissing);
        assert_eq!(
            pre.fields[2].text.as_deref(),
            Some("—"),
            "确认缺失按设置排版"
        );
        assert!(pre.can_accept, "确认缺失不是未核实，可接纳");
    }

    #[test]
    fn pending_and_failed_block_acceptance() {
        let mut resolver = CaptionResolver::new("cid".to_string());
        resolver.accept(receipt(
            "cid",
            1,
            ExifFieldKind::Camera,
            AutoFieldState::ReadFailed("io".into()),
        ));
        // Date 仍在读（Pending）。
        let pre = freeze_caption(&caption(), &resolver, None);
        assert!(!pre.can_accept);
        assert_eq!(pre.reasons.len(), 2, "读失败与读取中都要拦");
        assert_eq!(pre.fields[0].status, FrozenFieldStatus::ReadFailed);
        assert_eq!(pre.fields[2].status, FrozenFieldStatus::Pending);
        assert!(pre.reasons[0].contains("read_failed"), "{:?}", pre.reasons);
        assert_eq!(
            render_caption_line(&pre, " · "),
            "手动镜头",
            "未核实字段不出现在画面"
        );
    }

    #[test]
    fn manual_override_survives_auto_changes() {
        let mut resolver = CaptionResolver::new("cid".to_string());
        resolver.accept(receipt(
            "cid",
            1,
            ExifFieldKind::Camera,
            AutoFieldState::Verified("X".into()),
        ));
        let pre = freeze_caption(&caption(), &resolver, None);
        assert_eq!(
            pre.fields[1].text.as_deref(),
            Some("手动镜头"),
            "手动覆盖不受自动回执影响"
        );
    }

    #[test]
    fn hidden_field_leaves_no_separator() {
        let mut c = caption();
        if let CaptionFieldValue::Manual(_) = c.fields[1].value {
            c.fields[1].value = CaptionFieldValue::Hidden;
        }
        let resolver = CaptionResolver::new(String::new());
        let pre = freeze_caption(&c, &resolver, None);
        assert_eq!(pre.fields[1].status, FrozenFieldStatus::Hidden);
        let line = render_caption_line(&pre, " · ");
        assert!(!line.contains("·"), "隐藏字段不留多余分隔符");
    }

    #[test]
    fn empty_placeholder_treats_auto_as_missing() {
        let resolver = CaptionResolver::new(String::new());
        let pre = freeze_caption(&caption(), &resolver, Some("无"));
        assert_eq!(pre.fields[0].status, FrozenFieldStatus::ConfirmedMissing);
        assert!(pre.can_accept, "空占位按无来源处理，可读出");
    }

    #[test]
    fn verified_cache_only_stores_terminal_states() {
        assert_eq!(
            verified_cache_entry(&AutoFieldState::Verified("A7".into())),
            Some("v:A7".into())
        );
        assert_eq!(
            verified_cache_entry(&AutoFieldState::ConfirmedMissing),
            Some("missing".into())
        );
        assert_eq!(verified_cache_entry(&AutoFieldState::Pending), None);
        assert_eq!(
            verified_cache_entry(&AutoFieldState::ReadFailed("x".into())),
            None
        );
    }
}
