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

/// 当前平台的 RAW 显影参数映射表版本（选型 §7）。
///
/// 它随映射表一起发布：任何一轴的符号、比例或可用区间变化都要 bump，
/// 缓存身份必须能区分前后两版。3.1 只落曝光一条轴，故为 `0`；3.4 定案两轴后填实际值。
pub const RAW_MAPPING_VERSION: &str = "0";

/// 交给显影后端的用户设置。
///
/// 3.1 只承接曝光：`exposure.ev` 的口径已经定死为"直接进 `CIRAWFilter.exposure`，
/// 不再追加同一增益 op"（选型 §4）。色温／色调两轴的映射表要由 3.4 的正负探针定案，
/// 在此之前不在本结构里出现，免得按猜好的比例先上屏、再回头改判据。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawSettings {
    pub exposure_ev: f32,
}

impl Default for RawSettings {
    fn default() -> Self {
        Self { exposure_ev: 0.0 }
    }
}

impl RawSettings {
    /// 分配前的取值校验：非有限值一律拒绝，越界交计划编译层（3.3）按 `ParamSpec` 报错。
    ///
    /// # Errors
    ///
    /// NaN／±inf 报 `param/invalid_value`。
    pub fn validate(&self) -> Result<(), IoError> {
        if !self.exposure_ev.is_finite() {
            return Err(IoError::with_note(
                Stage::Param,
                IoErrorCode::InvalidValue,
                "曝光值非有限",
            ));
        }
        Ok(())
    }
}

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
            let e = RawSettings { exposure_ev: v }
                .validate()
                .expect_err("非有限值必须报错");
            assert_eq!(e.stage(), Stage::Param);
            assert_eq!(e.code(), IoErrorCode::InvalidValue);
        }
        assert!(RawSettings { exposure_ev: 9.0 }.validate().is_ok());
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
}
