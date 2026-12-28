// FIX10 · 任务29：出片分带读取、分带编码与整帧写出。
#[cfg(test)]
use super::export_probe::ExportProbePoint;
use super::{
    BudgetKind, EditorService, LensSharedFrame, OutputFormat, RenderPlan, RenderTarget,
    ServiceError, SourceStages, Staged, band_from_lens_frame, execute_full_band_with_stages,
};
use crate::lens::LensResultWork;
use lumicraft_core::WorkingImage;
use lumicraft_io::Faults;

pub(crate) struct PublishedOutcome {
    pub(crate) bytes: u64,
    pub(crate) receipt_pending: bool,
}

pub(crate) struct LeasedLensFrame {
    // Drop pixels before their grant. The row allowance lives until the
    // encoder has returned, including failures on the write path.
    pub(crate) frame: LensSharedFrame,
    pub(crate) _grant: LensResultWork,
}

/// V3-21：是否需要完整 O 格共享帧（C21 散景或 V3-21 景深/动态模糊）。
/// 两者都要求先一次生产完整成片帧，再逐带取行，保证预览/出片同源。
pub(crate) fn needs_shared_frame(plan: &RenderPlan) -> bool {
    plan.has_lens() || plan.has_photo_blur()
}

/// FIX10：有生效图层树且不走上列共享生产者时，分带编码同样复用一次完整求值结果。
pub(crate) fn has_effective_layer_tree(plan: &RenderPlan) -> bool {
    plan.has_effective_layer_tree()
}

/// Encoding reads either lazily produced original rows or a fully materialized lens frame.
/// The second variant cannot borrow the developed source or its source-stage auxiliaries.
pub(crate) enum ExportBands<'a> {
    Source {
        plan: &'a RenderPlan,
        image: &'a WorkingImage,
        stages: Option<&'a SourceStages<'a>>,
    },
    Frame(&'a WorkingImage),
    /// FIX10：一次图层树完整求值后的整幅成片，逐带只裁行不重算。
    TreeFrame(&'a WorkingImage),
    Lens {
        frame: &'a LensSharedFrame,
        opaque: bool,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct BandFinish<'a> {
    pub(crate) output: Option<&'a crate::export_finish::FrozenOutput>,
    pub(crate) hdr: Option<lumicraft_io::HdrOutput>,
}

impl ExportBands<'_> {
    pub(crate) fn check_size(&self, width: u32, height: u32) -> Result<(), ServiceError> {
        if let Self::Lens { frame, .. } = self
            && (frame.width() != width || frame.height() != height)
        {
            return Err(ServiceError::Fault("lens_frame_size"));
        }
        Ok(())
    }

    pub(crate) fn finished(
        &self,
        y: u32,
        rows: u32,
        extent: (u32, u32),
        finish: BandFinish<'_>,
    ) -> Result<WorkingImage, ServiceError> {
        let Some(output) = finish.output else {
            let mut image = self.read(y, rows)?;
            if let Some(target) = finish.hdr {
                lumicraft_io::map_hdr_output(&mut image, target);
            }
            return Ok(image);
        };
        let halo = u32::from(output.sharpen);
        let first = y.saturating_sub(halo);
        let end = (y + rows + halo).min(extent.1);
        let mut image = self.read(first, end - first)?;
        output.finish(&mut image, extent, first, finish.hdr)?;
        if first == y && end == y + rows {
            return Ok(image);
        }
        Ok(lumicraft_core::execute(
            &image,
            &RenderTarget::Region(lumicraft_core::PixelRegion {
                x: 0,
                y: y - first,
                width: extent.0,
                height: rows,
            }),
            u64::MAX,
        )?)
    }

    pub(crate) fn read(&self, row: u32, rows: u32) -> Result<WorkingImage, ServiceError> {
        Ok(match self {
            Self::Source {
                plan,
                image,
                stages,
            } => execute_full_band_with_stages(plan, image, row, rows, *stages)?,
            Self::Lens { frame, .. } => band_from_lens_frame(frame, row, rows)?,
            Self::Frame(frame) => lumicraft_core::execute(
                frame,
                &RenderTarget::Region(lumicraft_core::PixelRegion {
                    x: 0,
                    y: row,
                    width: frame.width(),
                    height: rows,
                }),
                u64::MAX,
            )?,
            Self::TreeFrame(frame) => {
                lumicraft_core::lens_metrics_tree_band();
                lumicraft_core::execute(
                    frame,
                    &RenderTarget::Region(lumicraft_core::PixelRegion {
                        x: 0,
                        y: row,
                        width: frame.width(),
                        height: rows,
                    }),
                    u64::MAX,
                )?
            }
        })
    }
}

/// T12 子进程中断钩子。只在显式设置内部环境变量 `LUMICRAFT_C32_CRASH_POINT` 时
/// abort，用于受控子进程验证发布交界；正常路径（含产品运行）不设该变量即为空操作。
/// 不能放进 `#[cfg(test)]`：集成测试链接的是非 test 的库，cfg(test) 代码不可见。
pub(crate) fn maybe_crash(point: &str) {
    use std::io::Write;
    if std::env::var("LUMICRAFT_C32_CRASH_POINT").as_deref() == Ok(point) {
        let _ = std::io::stdout().flush();
        std::process::abort();
    }
}

/// V3-18：按冻结格式编码 8 位成片像素，走 IO 层唯一分派入口。
///
/// 现阶段的既有票沿用默认规格（sRGB、JPEG 质量 92、PNG zlib 6），与旧行为逐字节一致；
/// 新格式（TIFF/HEIC/WebP/AVIF）由此接入。带规格的完整路径在后续接线任务中冻结。
pub(crate) fn encode_frozen_fmt(
    pixels: &lumicraft_io::Srgb8,
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
) -> Result<Vec<u8>, ServiceError> {
    use lumicraft_io::{Background, ColorDepth, EncodeSpec, OutputColor};
    let default_spec = || EncodeSpec {
        format: format.encode_format(),
        depth: ColorDepth::Eight,
        color: OutputColor::Srgb,
        background: if format.alpha() == lumicraft_io::AlphaHandling::Keep {
            Background::KeepAlpha
        } else {
            Background::LinearWhite
        },
        quality: lumicraft_io::JPEG_QUALITY,
        compression: lumicraft_io::PNG_ZLIB_LEVEL,
    };
    let spec = selected.copied().unwrap_or_else(default_spec);
    lumicraft_io::encode_8bit(pixels, &spec).map_err(ServiceError::Io)
}

/// V3-18：新格式（TIFF/HEIC/AVIF/WebP）不支持分带写入，按成片像素格拼出整帧后一次编码。
///
/// 复用已有的逐带读取，保证与 PNG/JPEG 分带路径取同一像素相位与邻域；额外整帧缓冲由
/// 调用方在整帧路径已申领的 Encode 预算覆盖，与其余导出互斥时按行说明限制。
/// V3-18：按冻结规格把工作图量化到 8 位成片像素。色域与背景都取自规格，
/// 未指定时沿用旧格式默认（sRGB + 格式 alpha 规则），保证旧票逐字节不变。
pub(crate) fn quantize_8bit(
    image: &lumicraft_core::WorkingImage,
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
) -> lumicraft_io::Srgb8 {
    use lumicraft_io::OutputColor;
    let alpha = selected.map_or_else(|| format.alpha(), |s| s.background.alpha());
    match selected.map(|s| s.color) {
        Some(OutputColor::DisplayP3) => lumicraft_io::to_display_p3_8(image, alpha),
        _ => lumicraft_io::to_srgb8(image, alpha),
    }
}

pub(crate) fn quantize_16bit(
    image: &WorkingImage,
    spec: lumicraft_io::EncodeSpec,
) -> lumicraft_io::Rgba16 {
    let alpha = spec.background.alpha();
    match spec.color {
        lumicraft_io::OutputColor::Srgb => lumicraft_io::to_rgba16_srgb(image, alpha),
        lumicraft_io::OutputColor::DisplayP3 => lumicraft_io::to_rgba16_p3(image, alpha),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "V3-18 整帧路径显式接收预算与编码规格，避免隐藏状态"
)]
pub(crate) fn write_full_export(
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
    source: &ExportBands<'_>,
    size: (u32, u32, u32),
    target_file: &mut Staged,
    faults: Faults,
    service: &EditorService,
    finish: BandFinish<'_>,
    cancel: &dyn Fn() -> bool,
) -> Result<u64, ServiceError> {
    use lumicraft_core::WorkingImage;
    let budget = &service.budget;
    let (width, height, band_rows) = size;
    source.check_size(width, height)?;
    // 整帧工作缓冲属工作内存（不是编码输出），按 Work 预算申领：真实大图 f32 RGBA
    // 约 300 MiB，Encode 预算（默认 256 MiB）容不下。与已有工作图叠加仍在 Work 上限内。
    let full_bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(16))
        .ok_or(ServiceError::Budget("encode_overflow"))?;
    let _full_lease = budget.try_acquire(BudgetKind::Work, full_bytes)?;
    let mut full =
        WorkingImage::zeros(width, height).map_err(|_| ServiceError::Budget("encode_overflow"))?;
    let band = band_rows.max(1);
    let mut y = 0u32;
    while y < height {
        let rows = band.min(height - y);
        if cancel() {
            return Err(ServiceError::Cancelled("export"));
        }
        let strip = source.finished(y, rows, (width, height), finish)?;
        for by in 0..rows {
            for bx in 0..width {
                let px = strip
                    .pixel(bx, by)
                    .ok_or(ServiceError::Fault("band_pixel"))?;
                if !full.set_pixel(bx, y + by, px) {
                    return Err(ServiceError::Fault("full_pixel"));
                }
            }
        }
        y += rows;
    }
    let sample_bytes =
        if selected.is_some_and(|spec| spec.depth == lumicraft_io::ColorDepth::Sixteen) {
            8
        } else {
            4
        };
    let _pixels = budget.try_acquire(
        BudgetKind::Encode,
        u64::from(width) * u64::from(height) * sample_bytes,
    )?;
    #[cfg(test)]
    service.probe_wait(ExportProbePoint::OutputBeforeFullEncode);
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    let encoded = if let Some(spec) = selected
        && spec.depth == lumicraft_io::ColorDepth::Sixteen
    {
        lumicraft_io::encode_tiff_16(&quantize_16bit(&full, *spec), spec.color)?
    } else {
        encode_frozen_fmt(&quantize_8bit(&full, format, selected), format, selected)?
    };
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    let len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
    let _encoded_lease = budget.try_acquire(BudgetKind::Encode, len)?;
    target_file.write(&encoded, &faults)?;
    Ok(len)
}

/// V3-19：HDR 成片（HEIF10）走扩展线性浮点编码，量化前不钳位。
/// 白底/白水印在目标线性空间以参考白 1.0 合成（复用 `output.finish`）；
/// 整帧工作缓冲按 Work 预算申领，与 SDR 的 `write_full_export` 同一份装配路径。
#[allow(
    clippy::too_many_arguments,
    reason = "与 SDR 的 write_full_export 同一份参数契约"
)]
pub(crate) fn write_hdr_export(
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
    source: &ExportBands<'_>,
    size: (u32, u32, u32),
    target_file: &mut Staged,
    faults: Faults,
    service: &EditorService,
    finish: BandFinish<'_>,
    cancel: &dyn Fn() -> bool,
) -> Result<u64, ServiceError> {
    let budget = &service.budget;
    let (width, height, band_rows) = size;
    source.check_size(width, height)?;
    let pixels = u64::from(width) * u64::from(height);
    let full_bytes = pixels
        .checked_mul(16)
        .ok_or(ServiceError::Budget("encode_overflow"))?;
    let _full_lease = budget.try_acquire(BudgetKind::Work, full_bytes)?;
    let _bridge_lease = budget.try_acquire(BudgetKind::Work, full_bytes)?;
    let _encoder_lease = budget.try_acquire(
        BudgetKind::Encode,
        pixels
            .checked_mul(4)
            .ok_or(ServiceError::Budget("encode_overflow"))?,
    )?;
    let mut full =
        WorkingImage::zeros(width, height).map_err(|_| ServiceError::Budget("encode_overflow"))?;
    let band = band_rows.max(1);
    let mut y = 0u32;
    while y < height {
        let rows = band.min(height - y);
        if cancel() {
            return Err(ServiceError::Cancelled("export"));
        }
        let strip = source.finished(y, rows, (width, height), finish)?;
        for by in 0..rows {
            for bx in 0..width {
                let px = strip
                    .pixel(bx, by)
                    .ok_or(ServiceError::Fault("band_pixel"))?;
                if !full.set_pixel(bx, y + by, px) {
                    return Err(ServiceError::Fault("full_pixel"));
                }
            }
        }
        y += rows;
    }
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    // HDR 目标强制白底（首轮仅白底、移除来源元数据）。
    let hdr_spec = selected
        .copied()
        .unwrap_or_else(|| lumicraft_io::EncodeSpec {
            format: format.encode_format(),
            depth: lumicraft_io::ColorDepth::Eight,
            color: lumicraft_io::OutputColor::Srgb,
            background: lumicraft_io::Background::LinearWhite,
            quality: 90,
            compression: 0,
        });
    let encoded = lumicraft_io::encode_hdr(&full, &hdr_spec)?;
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    let len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
    let _encoded_lease = budget.try_acquire(BudgetKind::Encode, len)?;
    target_file.write(&encoded, &faults)?;
    Ok(len)
}
