//! RAW 显影接缝（任务 3.1；后端定案见 `docs/knowledge/decisions.md` D18）。
//!
//! 平台耦合只允许出现在 [`apple`] 子模块：本文件里的 trait、请求／结果类型、判据与错误
//! 分类都是可移植的，非 macOS 构建既不编译 Apple 代码，也不得回退到内嵌预览或通用 `ImageIO`。
//!
//! 出边界的只有 Rust 自有的 [`WorkingImage`]：`CIImage`／`CIContext`／裸指针都不外泄，
//! 于是 `lumicraft-core` 与桌面壳都不知道 Apple 框架的存在。

use lumicraft_core::WorkingImage;

use crate::decode::Limits;
use crate::error::{IoError, IoErrorCode, Stage};
use crate::probe::Container;
use crate::source::AppliedBy;
use crate::verify::VerifiedBytes;

#[cfg(target_os = "macos")]
mod apple;

/// RAW 参数映射表版本（选型 §7）。
///
/// 任何一轴的符号、比例或可用区间变化都要 bump，缓存与存档身份必须能区分前后两版。
/// `1` = 3.4 定案的映射：曝光直进 `CIRAWFilter.exposure`，色温按 mired 线性偏移
/// （满幅 [`TEMPERATURE_FULL_SWING_MIREDS`]），色调按原生单位线性偏移
/// （满幅 [`TINT_FULL_SWING`]），两轴均以解码器原始中性值为原点。
pub const RAW_MAPPING_VERSION: &str = "1";

/// 交给显影后端的用户设置。三个值都已在计划编译层按 [`crate::ParamSpec`] 校验过。
///
/// 单位口径（选型 §3）：`exposure_ev` 是 EV，两轴偏移是 `[-1, +1]` 归一量，
/// **不是**滤镜的原始旋钮值——换算见 [`neutral_targets`]。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawSettings {
    pub exposure_ev: f32,
    /// 色温偏移：负=偏冷，正=偏暖。
    pub temperature_offset: f32,
    /// 色调偏移：负=偏绿，正=偏品红。
    pub tint_offset: f32,
    /// V3-04：基础显影旋钮的有效值（由 RAW 段的逐片初值 + 覆盖算好）。
    /// `None` = 旧路径（V3-01 三轴显影），后端不碰这些旋钮，行为逐位不变。
    pub develop: Option<RawDevelopSpec>,
}

/// V3-04 交给显影链的有效配方。强度为整数百分比 0–100，
/// 由计划层按本片能力映射后填入；开关是用户最终意图（含继承初值）。
///
/// 四项旋钮交给 Apple 后端；暗角/紫边是跨平台 CPU 算子，由 I/O 层在全尺寸整图上施加，
/// 故一并放在同一份配方里，避免两处各推导一次有效值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RawDevelopSpec {
    pub highlight_recovery: bool,
    pub luminance_denoise: u8,
    pub color_denoise: u8,
    pub sharpen: u8,
    /// 畸变校正开关（系统校正，按 isLensCorrectionSupported 逐文件核对）。
    pub distortion_correction: bool,
    /// 手动暗角提亮强度（0=不施加）。
    pub vignette: u8,
    /// 手动去紫边强度（0=不施加）。
    pub defringe: u8,
}

impl RawDevelopSpec {
    /// 从 core 的 RAW 段一次算出全部有效值（旋钮 + 镜头后处理）。
    #[must_use]
    pub fn from_effective(e: &lumicraft_core::RawEffective) -> Self {
        Self {
            highlight_recovery: e.highlight_recovery,
            luminance_denoise: e.luminance_denoise,
            color_denoise: e.color_denoise,
            sharpen: e.sharpen,
            distortion_correction: e.distortion_correction,
            vignette: e.vignette,
            defringe: e.defringe,
        }
    }

    /// 是否需要整图后处理（暗角/紫边）——用于让适窗缩放快路径正确退避。
    #[must_use]
    pub const fn needs_full_frame_postprocess(self) -> bool {
        self.vignette > 0 || self.defringe > 0
    }
}

impl Default for RawSettings {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            temperature_offset: 0.0,
            tint_offset: 0.0,
            develop: None,
        }
    }
}

impl RawSettings {
    /// 取值校验：非有限一律拒绝；两轴偏移还必须在归一化闭区间内。
    ///
    /// 越界**报错而不是钳制**（3.3 定的口径）：`ParamSpec` 之外再兜一道，
    /// 免得有人绕过计划编译层直接把 `2.0` 塞进适配器。
    ///
    /// # Errors
    ///
    /// 非有限或越界报 `param/invalid_value`、`param/out_of_range`。
    pub fn validate(&self) -> Result<(), IoError> {
        for (value, key) in [
            (self.exposure_ev, "exposure.ev"),
            (self.temperature_offset, "color.temperature"),
            (self.tint_offset, "color.tint"),
        ] {
            if !value.is_finite() {
                return Err(IoError::with_note(
                    Stage::Param,
                    IoErrorCode::InvalidValue,
                    if key == "exposure.ev" {
                        "曝光值非有限"
                    } else {
                        "白平衡偏移非有限"
                    },
                ));
            }
        }
        for (value, key) in [
            (self.temperature_offset, "color.temperature"),
            (self.tint_offset, "color.tint"),
        ] {
            if !(-1.0..=1.0).contains(&value) {
                return Err(IoError::with_note(
                    Stage::Param,
                    IoErrorCode::OutOfRange,
                    if key == "color.temperature" {
                        "色温偏移超出归一化区间"
                    } else {
                        "色调偏移超出归一化区间"
                    },
                ));
            }
        }
        if let Some(develop) = self.develop {
            for value in [
                develop.luminance_denoise,
                develop.color_denoise,
                develop.sharpen,
                develop.vignette,
                develop.defringe,
            ] {
                if value > lumicraft_core::RAW_STRENGTH_MAX {
                    return Err(IoError::with_note(
                        Stage::Param,
                        IoErrorCode::OutOfRange,
                        "显影强度超出 0–100",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// 色温一轴的满幅跨度（mired）。
///
/// 3.4 扫描依据：本机 R-A 基准 4766.5K（209.8 mired）下，`R−B` 对 mired 的变化率
/// 在 `±43 / ±85 / ±124 / ±245 mired` 各档都是 1.0e−3～1.3e−3，**在 mired 空间近似线性**，
/// 而在开尔文空间严重不对称（4766→11000K 只挪 +0.116，4766→2200K 挪 −0.322）。
/// 取 100 mired 满幅 ⇒ 本机 R-A 上 `[-1,+1]` 覆盖 3228K～9108K，全段单调、无饱和、也不逼近
/// 平台在 ±1000 处"上下两档同值"的塌陷区。
pub const TEMPERATURE_FULL_SWING_MIREDS: f32 = 100.0;

/// 色调一轴的满幅跨度（滤镜原生 tint 单位）。
///
/// 3.4 扫描依据：基准 11.18 处 `G−B` 随 tint 单调下降（−60→+0.097、基准→+0.057、+60→+0.013），
/// 每单位约 −9e−4；取 100 满幅后两向偏移量级与色温轴相当（±0.07～0.09），
/// 且离 ±1000 的塌陷区还有一个数量级的余量。
pub const TINT_FULL_SWING: f32 = 100.0;

/// 把归一化偏移换算成滤镜的**绝对**中性基准值。
///
/// 符号由实测钉死，不靠"色温越高越冷"的直觉：`neutralTemperature` **调高画面变暖**
/// （R-A 上 11000K 时 R−B=+0.167、2200K 时 −0.271），而选型 §3 定的是"正=暖"，
/// 所以正偏移必须**降低 mired**（等价抬高开尔文）。色调一侧 `neutralTint` 调高使
/// `G−B` 下降即偏品红，正好与"正=品红"同号，故直接相加。
///
/// 关键口径（选型 §4）：**先读原始中性值再施加偏移**，两轴都从同一个基准出发。
/// 于是"单轴归零"必然回到基准，不会把另一轴的选择一起改掉——3.4 实测已确认
/// 滤镜自身也不会连带改写另一轴。
///
/// # Errors
///
/// 换算后 mired ≤ 0（色温落到无穷大）时报 `decode/raw_decode_failed`。
pub fn neutral_targets(base: RawNeutral, settings: &RawSettings) -> Result<(f32, f32), IoError> {
    if !(base.temperature.is_finite() && base.temperature > 0.0) {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::RawDecodeFailed,
            "解码器未给出有效中性色温",
        ));
    }
    let mired = MIREDS_PER_KELVIN / base.temperature
        - settings.temperature_offset * TEMPERATURE_FULL_SWING_MIREDS;
    if mired <= 0.0 || !mired.is_finite() {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::RawDecodeFailed,
            "色温偏移换算后超出可用区间",
        ));
    }
    Ok((
        MIREDS_PER_KELVIN / mired,
        base.tint + settings.tint_offset * TINT_FULL_SWING,
    ))
}

const MIREDS_PER_KELVIN: f32 = 1_000_000.0;

/// 解码器自身的白平衡基准（"零调整"的锚点，不是任何 UI 数字）。
///
/// 3.4 的两轴映射以它为原点：`neutral` 取的是滤镜刚建好、未施加用户设置时的读数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawNeutral {
    pub temperature: f32,
    pub tint: f32,
}

/// 后端就一次显影给出的结论（不含 `Make`／`Model`：那些由 `decode` 从同一份字节的
/// TIFF IFD0 补齐，避免同一个元数据有两个真相源）。
#[derive(Debug, Clone, PartialEq)]
pub struct RawAdapterInfo {
    /// 实际用于创建滤镜的厂商 RAW UTI。
    pub uti: String,
    /// 真正工作的解码器版本；回退态读不到值（见 [`apple`] 的判据）。
    pub decoder_version: String,
    /// 传感器原生尺寸（**未**应用方向）。
    pub native_size: (u32, u32),
    /// 渲染目标的尺寸（方向已应用）。
    pub rendered_size: (u32, u32),
    /// 依据以核对的方向值：来自 IFD0，由适配器负责在像素里应用。
    pub exif_orientation: Option<u16>,
    pub neutral: RawNeutral,
    /// V3-04：基础显影旋钮的可用性与本片初值（从滤镜回读）。
    pub develop_caps: RawDevelopCaps,
}

/// V3-04：基础显影旋钮的逐片可用性与系统初值。给打开回执和建立版本写初值用。
/// 强度百分比 0–100，由 Apple 的 0…1 量纲换算（四舍五入），保留整数精度。
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawDevelopCaps {
    pub highlight_recovery_supported: bool,
    pub luminance_denoise_supported: bool,
    pub color_denoise_supported: bool,
    pub sharpen_supported: bool,
    pub lens_correction_supported: bool,
    /// V4-12：镜头校正依据（未知时不臆断独立/联动/已处理）。
    pub lens_correction_state: lumicraft_core::LensCorrectionState,
    pub highlight_recovery_default: bool,
    pub luminance_denoise_default: u8,
    pub color_denoise_default: u8,
    pub sharpen_default: u8,
}

impl RawDevelopCaps {
    /// 无能力回退态：各项都不可用、初值中性。非 Apple 后端用它。
    #[must_use]
    pub const fn none() -> Self {
        Self {
            highlight_recovery_supported: false,
            luminance_denoise_supported: false,
            color_denoise_supported: false,
            sharpen_supported: false,
            lens_correction_supported: false,
            lens_correction_state: lumicraft_core::LensCorrectionState::Unknown,
            highlight_recovery_default: false,
            luminance_denoise_default: 0,
            color_denoise_default: 0,
            sharpen_default: 0,
        }
    }
}

/// Apple 的 0…1 强度量纲换算为 0–100 百分比，钳制到合法区间。
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[must_use]
pub fn amount_to_percent(amount: f32) -> u8 {
    if !amount.is_finite() {
        return 0;
    }
    // 先 clamp 到 [0,100] 再转 u8：截断与符号都由 clamp 排除，语义安全。
    (amount * 100.0).round().clamp(0.0, 100.0) as u8
}

/// 一次显影的全部输入。字节必须是已核对身份的那一份（V03）。
pub struct RawRequest<'a> {
    pub bytes: &'a VerifiedBytes,
    pub container: Container,
    pub settings: RawSettings,
    pub limits: &'a Limits,
    /// IFD0 的 `Orientation`；缺失按方向 1，显式非法值交上层拒绝。
    pub exif_orientation: Option<u16>,
}

/// 显影产物：工作像素 + 诊断。
#[derive(Debug)]
pub struct RawDevelopOutput {
    pub image: WorkingImage,
    pub info: RawAdapterInfo,
    /// 滤镜上**实际生效**的曝光值。与请求值不等时必须能被看见（V09 的复位判据依赖它）。
    pub exposure_applied: f32,
    /// 滤镜上**实际生效**的中性基准。单轴归零时另一轴必须与基准逐位相同。
    pub neutral_applied: RawNeutral,
    /// RAW 的方向应用者恒为适配器：规范化层再转一次就是双转（V07）。
    pub applied_by: AppliedBy,
}

/// RAW 显影后端。macOS 用 Apple 框架，其余平台只有 [`UnsupportedRawDeveloper`]。
pub trait RawDeveloper {
    /// 该平台能否真正显影。为 `false` 时任何请求都必须得到稳定错误。
    fn has_backend(&self) -> bool;

    /// 只建滤镜、不渲染：给出解码器、原生尺寸与中性基准，供 `inspect` 用。
    ///
    /// # Errors
    ///
    /// 无后端、无可靠 UTI、滤镜创建失败、解码器未工作、尺寸非法或超预算。
    fn probe(&self, req: &RawRequest<'_>) -> Result<RawAdapterInfo, IoError>;

    /// 全尺寸显影到工作像素。
    ///
    /// # Errors
    ///
    /// 沿用 [`probe`] 的分类；渲染失败或几何与预期不符同样报 `decode/raw_decode_failed`。
    /// **任何失败都不得返回内嵌预览的像素。**
    fn develop(&self, req: &RawRequest<'_>) -> Result<RawDevelopOutput, IoError>;

    /// 按取样尺度显影（V3-01 适窗预览）：`scale` ∈ (0, 1] 是相对原生尺寸的缩放。
    ///
    /// 与 [`develop`] 用同一显影配方（曝光/白平衡仍参与显影），只是让后端按视口尺度出图，
    /// 避免每次改 EV 都渲染整张传感器。默认实现忽略尺度、退化为全尺寸——不声明支持缩放
    /// 的后端行为不变。产物是**预览专用**：调用方不得写入完整工作图缓存，也不得当作
    /// 出片输入；原图校验（解码器确实工作、原生尺寸合法）不因缩放而放宽。
    ///
    /// # Errors
    ///
    /// 尺度非有限或不在 (0, 1] 报 `param/invalid_value`；其余同 [`develop`]。
    fn develop_scaled(
        &self,
        req: &RawRequest<'_>,
        scale: f32,
    ) -> Result<RawDevelopOutput, IoError> {
        if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
            return Err(IoError::with_note(
                Stage::Param,
                IoErrorCode::InvalidValue,
                "显影尺度必须在 (0, 1]",
            ));
        }
        let _ = scale;
        self.develop(req)
    }

    /// 按方向校正后的全尺寸源网格区域显影（V4-05 100% 交互预览）。
    ///
    /// `region` 为 `(x, y, width, height)`，单位是 `develop` 输出的全尺寸像素；
    /// 产物与 `develop` 同一配方、同一像素值（只是只渲染该区域），不供导出使用。
    /// 默认实现不支持区域显影，调用方回退完整显影。
    ///
    /// # Errors
    ///
    /// 区域越界、非法或后端不支持。
    fn develop_region(
        &self,
        req: &RawRequest<'_>,
        region: (u32, u32, u32, u32),
    ) -> Result<RawDevelopOutput, IoError> {
        let _ = (req, region);
        Err(IoError::new(Stage::Decode, IoErrorCode::UnsupportedFormat))
    }
}

/// 无后端平台的占位实现。在 macOS 上也可用于断言"缺后端"这条错误路径。
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedRawDeveloper;

impl RawDeveloper for UnsupportedRawDeveloper {
    fn has_backend(&self) -> bool {
        false
    }

    fn probe(&self, req: &RawRequest<'_>) -> Result<RawAdapterInfo, IoError> {
        // 先按内容拒掉非 RAW／未知厂商，再谈"这个平台没有后端"：
        // 否则一个 PNG 也会被报成平台问题，V02 的分流就糊了。
        require_uti(req.container)?;
        req.settings.validate()?;
        Err(no_backend())
    }

    fn develop(&self, req: &RawRequest<'_>) -> Result<RawDevelopOutput, IoError> {
        self.probe(req)?;
        Err(no_backend())
    }
}

fn no_backend() -> IoError {
    IoError::with_note(
        Stage::Decode,
        IoErrorCode::UnsupportedFormat,
        "此平台没有 RAW 显影后端",
    )
}

/// 当前平台的后端。
#[cfg(target_os = "macos")]
#[must_use]
pub fn platform_developer() -> impl RawDeveloper {
    apple::AppleRawDeveloper
}

/// 当前平台的后端。
#[cfg(not(target_os = "macos"))]
#[must_use]
pub fn platform_developer() -> impl RawDeveloper {
    UnsupportedRawDeveloper
}

/// 取厂商 RAW UTI。**没有可靠 hint 就报错**：1.4 实测缺失或错误 hint 会静默回退
/// 到内嵌预览，宁可不给也不给一个会让回退悄悄发生的值。
///
/// # Errors
///
/// 非 RAW 容器或厂商未登记 → `open/unsupported_format`。
pub(crate) fn require_uti(container: Container) -> Result<&'static str, IoError> {
    container.ciraw_uti().ok_or_else(|| {
        IoError::with_note(
            Stage::Open,
            IoErrorCode::UnsupportedFormat,
            "内容没有被登记的厂商 RAW UTI",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::grid::Orientation;

    /// 本机 R-A（`_DSC3505.NEF`）实测的解码器中性基准，见 implementation/10 §3.1。
    const RAW_BASE: RawNeutral = RawNeutral {
        temperature: 4766.5396,
        tint: 11.180_282,
    };

    fn request_for(container: Container) -> RawRequest<'static> {
        let input = crate::input::ReadOnlyInput::from_bytes(b"II\x2a\x00\x08\x00\x00\x00".to_vec());
        let verified = VerifiedBytes::establish(input);
        // 测试夹具需要把请求抬到 'static，才好在断言里跨辅助函数使用。
        let bytes: &'static mut VerifiedBytes = Box::leak(Box::new(verified));
        let limits: &'static mut Limits = Box::leak(Box::new(Limits::default()));
        RawRequest {
            bytes,
            container,
            settings: RawSettings::default(),
            limits,
            exif_orientation: Some(1),
        }
    }

    #[test]
    fn missing_uti_is_rejected_before_touching_the_backend() {
        for container in [
            Container::Png,
            Container::Jpeg,
            Container::Tiff,
            Container::Raw(crate::probe::RawFlavor::UnknownRaw),
        ] {
            let e = require_uti(container).unwrap_err();
            assert_eq!(e.stage(), Stage::Open);
            assert_eq!(
                e.code(),
                IoErrorCode::UnsupportedFormat,
                "{container:?} 不得有 hint"
            );
        }
        assert_eq!(
            require_uti(Container::Raw(crate::probe::RawFlavor::Nikon)).unwrap(),
            "com.nikon.raw-image"
        );
    }

    #[test]
    fn no_backend_developer_reports_stable_code() {
        let req = request_for(Container::Raw(crate::probe::RawFlavor::Nikon));
        let dev = UnsupportedRawDeveloper;
        assert!(!dev.has_backend());
        let e = dev.develop(&req).unwrap_err();
        assert_eq!(e.stable_code(), "io.decode.unsupported_format");
        assert!(!e.to_string().contains('/'), "错误文本不得含路径: {e}");
        assert_eq!(dev.probe(&req).unwrap_err().code(), e.code());
    }

    #[test]
    fn non_finite_exposure_is_rejected_not_clamped() {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let e = RawSettings {
                exposure_ev: v,
                ..RawSettings::default()
            }
            .validate()
            .expect_err("非有限值必须报错");
            assert_eq!(e.stage(), Stage::Param);
            assert_eq!(e.code(), IoErrorCode::InvalidValue);
        }
        assert!(
            RawSettings {
                exposure_ev: 9.0,
                ..RawSettings::default()
            }
            .validate()
            .is_ok(),
            "越界归 ParamSpec 拦，适配器只兜非有限与归一化区间"
        );
    }

    #[test]
    fn offsets_outside_the_normalized_range_are_rejected() {
        for (key, value) in [("temperature", 1.000_1f32), ("tint", -1.5)] {
            let settings = if key == "temperature" {
                RawSettings {
                    temperature_offset: value,
                    ..RawSettings::default()
                }
            } else {
                RawSettings {
                    tint_offset: value,
                    develop: None,
                    ..RawSettings::default()
                }
            };
            let e = settings.validate().expect_err("{key} 越界必须报错");
            assert_eq!(e.stage(), Stage::Param);
            assert_eq!(e.code(), IoErrorCode::OutOfRange, "{key}: {e}");
        }
        // 端点本身合法
        assert!(
            RawSettings {
                temperature_offset: -1.0,
                tint_offset: 1.0,
                develop: None,
                ..RawSettings::default()
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn non_finite_offsets_are_rejected_before_any_arithmetic() {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let e = RawSettings {
                temperature_offset: v,
                ..RawSettings::default()
            }
            .validate()
            .unwrap_err();
            assert_eq!(e.code(), IoErrorCode::InvalidValue);
            // 绕过 validate 直接换算也不得产出 NaN
            assert!(
                neutral_targets(
                    RAW_BASE,
                    &RawSettings {
                        temperature_offset: v,
                        ..RawSettings::default()
                    }
                )
                .is_err(),
                "NaN 偏移必须被换算层拒绝"
            );
        }
    }

    #[test]
    fn zero_offsets_return_the_decoder_baseline_exactly() {
        let (k, t) = neutral_targets(RAW_BASE, &RawSettings::default()).unwrap();
        assert_eq!(k, RAW_BASE.temperature, "零调整必须逐位回到基准色温");
        assert_eq!(t, RAW_BASE.tint, "零调整必须逐位回到基准色调");
    }

    #[test]
    fn temperature_sign_and_linearity_follow_the_measured_response() {
        // 实测：neutralTemperature 调高 → 画面变暖。选型 §3 定的"正=暖"必须与之一致。
        let (cool, _) = neutral_targets(
            RAW_BASE,
            &RawSettings {
                temperature_offset: -1.0,
                ..RawSettings::default()
            },
        )
        .unwrap();
        let (zero, _) = neutral_targets(RAW_BASE, &RawSettings::default()).unwrap();
        let (warm, _) = neutral_targets(
            RAW_BASE,
            &RawSettings {
                temperature_offset: 1.0,
                ..RawSettings::default()
            },
        )
        .unwrap();
        assert!(cool < zero && zero < warm, "暖偏移必须抬高开尔文");
        assert!((cool - 3227.9).abs() < 1.0, "冷端约 3228K，实际 {cool}");
        assert!((warm - 9107.8).abs() < 1.0, "暖端约 9108K，实际 {warm}");
        // 全段严格单调，且相邻档不得"无声同值"（选型 §4 的红线）
        let mut prev = f32::NEG_INFINITY;
        for i in 0..=20u8 {
            let off = -1.0 + 2.0 * f32::from(i) / 20.0;
            let (k, _) = neutral_targets(
                RAW_BASE,
                &RawSettings {
                    temperature_offset: off,
                    ..RawSettings::default()
                },
            )
            .unwrap();
            assert!(k > prev + 1.0, "偏移 {off} 与上一档几乎同值：{k} vs {prev}");
            prev = k;
        }
    }

    #[test]
    fn tint_sign_follows_the_measured_response() {
        // 实测：neutralTint 调高 → G−B 下降 → 偏品红。"正=品红"因此是直接相加。
        let (_, green) = neutral_targets(
            RAW_BASE,
            &RawSettings {
                tint_offset: -1.0,
                develop: None,
                ..RawSettings::default()
            },
        )
        .unwrap();
        let (_, magenta) = neutral_targets(
            RAW_BASE,
            &RawSettings {
                tint_offset: 1.0,
                develop: None,
                ..RawSettings::default()
            },
        )
        .unwrap();
        assert!(green < RAW_BASE.tint && magenta > RAW_BASE.tint);
        assert_eq!(magenta - green, 2.0 * TINT_FULL_SWING);
    }

    #[test]
    fn the_two_axes_do_not_reach_into_each_other() {
        // 单轴动、另一轴必须逐位停在基准；组合后单轴归零也要回到"只有那一轴动"的状态
        let (k_only, t_only) = neutral_targets(
            RAW_BASE,
            &RawSettings {
                temperature_offset: 0.7,
                ..RawSettings::default()
            },
        )
        .unwrap();
        assert_eq!(t_only, RAW_BASE.tint, "动色温不得改写色调");
        let (k_both, t_both) = neutral_targets(
            RAW_BASE,
            &RawSettings {
                exposure_ev: 0.0,
                temperature_offset: 0.7,
                tint_offset: -0.4,
                develop: None,
            },
        )
        .unwrap();
        assert_eq!(k_both, k_only, "动色调不得改写色温");
        assert!(t_both < RAW_BASE.tint);
        let reset = RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.7,
            tint_offset: 0.0,
            develop: None,
        };
        let (k_after_reset, t_after_reset) = neutral_targets(RAW_BASE, &reset).unwrap();
        assert_eq!((k_after_reset, t_after_reset), (k_only, t_only));
    }

    #[test]
    fn unusable_neutral_baseline_is_refused() {
        for bad in [0.0, -100.0, f32::NAN, f32::INFINITY] {
            let e = neutral_targets(
                RawNeutral {
                    temperature: bad,
                    tint: 0.0,
                },
                &RawSettings::default(),
            )
            .unwrap_err();
            assert_eq!(
                e.code(),
                IoErrorCode::RawDecodeFailed,
                "基准 {bad} 应被拒绝"
            );
        }
        // 基准高到 mired 容不下满幅暖偏移时也要报错，而不是算出负 mired / 无穷色温
        let e = neutral_targets(
            RawNeutral {
                temperature: 40_000.0,
                tint: 0.0,
            },
            &RawSettings {
                temperature_offset: 1.0,
                ..RawSettings::default()
            },
        )
        .unwrap_err();
        assert_eq!(e.code(), IoErrorCode::RawDecodeFailed);
    }

    #[test]
    fn raw_orientation_owner_is_the_adapter() {
        // 双转的温床：把 RAW 也说成"io 应用"。类型上分开，判据在 normalize 处断言。
        assert_ne!(AppliedBy::Adapter, AppliedBy::IoNormalize);
        assert_ne!(AppliedBy::Adapter, AppliedBy::Pending);
        // 方向 6 会交换宽高：渲染尺寸必须按它换算
        assert_eq!(
            Orientation::Rotate90Clockwise.oriented_size(6000, 4000),
            (4000, 6000)
        );
        assert_eq!(Orientation::Normal.oriented_size(6000, 4000), (6000, 4000));
    }

    /// V3-04/2.3：从 core 的有效值映射到显影旋钮规格；镜头项不混进来。
    #[test]
    fn v304_develop_spec_maps_core_effective() {
        use lumicraft_core::{
            LensCorrectionState, LensManuals, RAW_DEVELOP_SEGMENT_VERSION, RawBaseline,
            RawDevelopSegment, RawOverrides, WhiteBalanceBasis,
        };
        let seg = RawDevelopSegment {
            version: RAW_DEVELOP_SEGMENT_VERSION,
            baseline: RawBaseline {
                version: RAW_DEVELOP_SEGMENT_VERSION,
                decoder_id: "uti|1".into(),
                wb_basis: WhiteBalanceBasis::Estimated,
                neutral_temperature: 5000.0,
                neutral_tint: 10.0,
                highlight_recovery: true,
                luminance_denoise: 25,
                color_denoise: 60,
                sharpen: 35,
                lens_state: LensCorrectionState::NoData,
            },
            overrides: RawOverrides {
                sharpen: Some(0),
                ..RawOverrides::default()
            },
            lens: LensManuals {
                distortion_correction: Some(true),
                ..LensManuals::default()
            },
        };
        let spec = RawDevelopSpec::from_effective(&seg.effective());
        assert!(spec.highlight_recovery);
        assert_eq!(spec.luminance_denoise, 25);
        assert_eq!(spec.color_denoise, 60);
        assert_eq!(spec.sharpen, 0, "显式关闭基础锐化应生效");
        assert!(spec.distortion_correction, "畸变开关应贯通到后端配方");
    }

    #[test]
    fn v304_develop_strength_out_of_range_rejected() {
        let e = RawSettings {
            develop: Some(RawDevelopSpec {
                highlight_recovery: true,
                luminance_denoise: 101,
                color_denoise: 0,
                sharpen: 0,
                ..Default::default()
            }),
            ..RawSettings::default()
        };
        assert_eq!(e.validate().unwrap_err().code(), IoErrorCode::OutOfRange);
    }

    #[test]
    fn v304_amount_to_percent_rounds_and_clamps() {
        assert_eq!(amount_to_percent(0.0), 0);
        assert_eq!(amount_to_percent(0.5), 50);
        // sharp 初值 1.0 → 100（满），不是 0
        assert_eq!(amount_to_percent(1.0), 100);
        assert_eq!(amount_to_percent(0.000_503_8), 0);
        assert_eq!(amount_to_percent(-1.0), 0);
        assert_eq!(amount_to_percent(9.0), 100);
        assert_eq!(amount_to_percent(f32::NAN), 0);
    }

    #[test]
    fn v304_needs_full_frame_postprocess_only_for_vignette_defringe() {
        let none = RawDevelopSpec::default();
        assert!(!none.needs_full_frame_postprocess());
        let knobs_only = RawDevelopSpec {
            luminance_denoise: 100,
            sharpen: 100,
            ..RawDevelopSpec::default()
        };
        assert!(
            !knobs_only.needs_full_frame_postprocess(),
            "纯旋钮仍可走缩放快路径"
        );
        let vignette = RawDevelopSpec {
            vignette: 1,
            ..RawDevelopSpec::default()
        };
        assert!(vignette.needs_full_frame_postprocess());
        let defringe = RawDevelopSpec {
            defringe: 1,
            ..RawDevelopSpec::default()
        };
        assert!(defringe.needs_full_frame_postprocess());
    }
}
