//! Output-only processing shared by export preview and the frozen encoder.

use lumicraft_core::WorkingImage;
use lumicraft_io::{EncodeSpec, OutputColor, WatermarkCorner, WatermarkSpec};
use serde::{Deserialize, Serialize};

use crate::diagnostics::{DiagnosticMask, DiagnosticSelection};
use crate::{OutputFormat, ServiceError};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputOptions {
    pub encode: EncodeSpec,
    #[serde(default)]
    pub sharpen: bool,
    #[serde(default)]
    pub watermark: Option<WatermarkSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FrozenOutput {
    version: String,
    pub(crate) encode: EncodeSpec,
    pub(crate) sharpen: bool,
    watermark: Option<FrozenWatermark>,
    #[serde(default)]
    pub(crate) hdr_mapping: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FrozenWatermark {
    glyphs: Vec<[u8; 5]>,
    corner: WatermarkCorner,
    size: u32,
    opacity: u8,
}

struct WatermarkLayout {
    x: u32,
    y: u32,
    scale: u32,
    height: u32,
}

impl FrozenOutput {
    pub(crate) fn freeze(
        options: &OutputOptions,
        format: OutputFormat,
    ) -> Result<Self, ServiceError> {
        let watermark = options
            .watermark
            .as_ref()
            .map(|spec| {
                let glyphs = lumicraft_io::watermark::freeze_glyphs(&spec.text)
                    .ok_or(ServiceError::Fault("export.watermark.text"))?;
                Ok::<_, ServiceError>(FrozenWatermark {
                    glyphs,
                    corner: spec.corner,
                    size: spec.relative_size_permille,
                    opacity: spec.opacity,
                })
            })
            .transpose()?;
        let output = Self {
            version: lumicraft_io::OUTPUT_RULE_VERSION.into(),
            encode: options.encode,
            sharpen: options.sharpen,
            watermark,
            hdr_mapping: true,
        };
        output.validate(format)?;
        Ok(output)
    }

    pub(crate) fn validate(&self, format: OutputFormat) -> Result<(), ServiceError> {
        if self.version != lumicraft_io::OUTPUT_RULE_VERSION
            || self.encode.format != format.encode_format()
        {
            return Err(ServiceError::Fault("export.output.version_or_format"));
        }
        if !lumicraft_io::output_spec::encoder_available(self.encode.format) {
            return Err(ServiceError::Fault("export.codec.unavailable"));
        }
        lumicraft_io::output_spec::validate(&self.encode)
            .map_err(|_| ServiceError::Fault("export.output.combination"))?;
        if let Some(mark) = &self.watermark
            && (mark.glyphs.is_empty()
                || mark.glyphs.len() > 96
                || mark.glyphs.iter().flatten().any(|bits| *bits > 7)
                || !(5..=500).contains(&mark.size))
        {
            return Err(ServiceError::Fault("export.watermark.invalid"));
        }
        Ok(())
    }

    pub(crate) fn validate_extent(&self, extent: (u32, u32)) -> Result<(), ServiceError> {
        if let Some(mark) = &self.watermark {
            mark.layout(extent)?;
        }
        Ok(())
    }

    /// Process a row band. Include one row above and below it for sharpening.
    pub(crate) fn finish(
        &self,
        image: &mut WorkingImage,
        full: (u32, u32),
        origin_y: u32,
        hdr: Option<lumicraft_io::HdrOutput>,
    ) -> Result<(), ServiceError> {
        self.finish_diagnosed(
            image,
            full,
            origin_y,
            hdr,
            None,
            DiagnosticSelection::default(),
            None,
        )
        .map(|_| ())
    }

    /// V4-12/10：与 `finish` 同一处理顺序；在锐化之后、目标亮度映射/色域收敛/水印之前
    /// 按需取得导出目标曝光/色域诊断。
    #[allow(
        clippy::too_many_arguments,
        reason = "与 finish 共用参数并追加按需诊断输入"
    )]
    pub(crate) fn finish_diagnosed(
        &self,
        image: &mut WorkingImage,
        full: (u32, u32),
        origin_y: u32,
        hdr: Option<lumicraft_io::HdrOutput>,
        spec: Option<&EncodeSpec>,
        selection: DiagnosticSelection,
        region: Option<[u32; 4]>,
    ) -> Result<Option<DiagnosticMask>, ServiceError> {
        if self.sharpen {
            sharpen(image);
        }
        let diagnostics = if selection.any() {
            spec.map(|spec| {
                crate::diagnostics::diagnose_export_target(
                    image,
                    hdr,
                    spec.color,
                    spec.background,
                    selection,
                    region,
                )
            })
        } else {
            None
        };
        if let Some(target) = hdr {
            lumicraft_io::map_hdr_output(image, target);
        }
        if let Some(mark) = &self.watermark {
            mark.apply(image, full, origin_y)?;
        }
        Ok(diagnostics)
    }
}

pub(crate) fn hdr_target(format: OutputFormat, color: OutputColor) -> lumicraft_io::HdrOutput {
    if format.is_hdr() {
        lumicraft_io::HdrOutput::Pq
    } else {
        lumicraft_io::HdrOutput::Sdr(color)
    }
}

impl FrozenWatermark {
    fn layout(&self, (width, height): (u32, u32)) -> Result<WatermarkLayout, ServiceError> {
        let columns = u32::try_from(self.glyphs.len()).unwrap_or(96) * 4 - 1;
        let short = width.min(height);
        let wanted = short.saturating_mul(self.size) / 5000;
        let scale = wanted.max(1).min(width / (columns + 2)).min(height / 7);
        if scale == 0 {
            return Err(ServiceError::Fault("export.watermark.size"));
        }
        let left = matches!(
            self.corner,
            WatermarkCorner::TopLeft | WatermarkCorner::BottomLeft
        );
        let top = matches!(
            self.corner,
            WatermarkCorner::TopLeft | WatermarkCorner::TopRight
        );
        let mark_height = 5 * scale;
        Ok(WatermarkLayout {
            x: if left {
                scale
            } else {
                width - (columns + 1) * scale
            },
            y: if top {
                scale
            } else {
                height - mark_height - scale
            },
            scale,
            height: mark_height,
        })
    }

    fn apply(
        &self,
        image: &mut WorkingImage,
        full: (u32, u32),
        origin_y: u32,
    ) -> Result<(), ServiceError> {
        let mark = self.layout(full)?;
        let y0 = mark.y.max(origin_y);
        let y1 = (mark.y + mark.height).min(origin_y + image.height());
        let opacity = f32::from(self.opacity) / 255.0;
        for y in y0..y1 {
            let row = ((y - mark.y) / mark.scale) as usize;
            for (i, glyph) in self.glyphs.iter().enumerate() {
                for column in 0..3u32 {
                    if glyph[row] & (4 >> column) == 0 {
                        continue;
                    }
                    let x0 = mark.x + (u32::try_from(i).unwrap_or(96) * 4 + column) * mark.scale;
                    for x in x0..x0 + mark.scale {
                        if let Some(mut px) = image.pixel(x, y - origin_y) {
                            let prior = px[3].clamp(0.0, 1.0) * (1.0 - opacity);
                            let alpha = prior + opacity;
                            if alpha > 0.0 {
                                for channel in &mut px[..3] {
                                    *channel = (*channel * prior + opacity) / alpha;
                                }
                                px[3] = alpha;
                                image.set_pixel(x, y - origin_y, px);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn sharpen(image: &mut WorkingImage) {
    let stride = image.stride();
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut previous = vec![0.0; stride];
    let mut current = vec![0.0; stride];
    let mut next = vec![0.0; stride];
    let samples = image.as_slice_mut();
    current.copy_from_slice(&samples[..stride]);
    previous.copy_from_slice(&current);
    for y in 0..height {
        let next_start = (y + 1).min(height - 1) * stride;
        next.copy_from_slice(if y + 1 == height {
            &current
        } else {
            &samples[next_start..next_start + stride]
        });
        let output = &mut samples[y * stride..(y + 1) * stride];
        for x in 0..width {
            let offset = x * 4;
            if current[offset + 3] == 0.0 {
                continue;
            }
            let neighbors = [
                (&current, x.saturating_sub(1) * 4),
                (&current, (x + 1).min(width - 1) * 4),
                (&previous, offset),
                (&next, offset),
            ];
            // Alpha weights avoid pulling color from fully transparent neighbors.
            let weight: f32 = neighbors
                .iter()
                .map(|(line, i)| line[i + 3].clamp(0.0, 1.0))
                .sum();
            if weight == 0.0 {
                continue;
            }
            for rgb in 0..3 {
                let blur: f32 = neighbors
                    .iter()
                    .map(|(line, i)| line[i + rgb] * line[i + 3].clamp(0.0, 1.0))
                    .sum::<f32>()
                    / weight;
                output[offset + rgb] =
                    current[offset + rgb] + 0.25 * (current[offset + rgb] - blur);
            }
        }
        std::mem::swap(&mut previous, &mut current);
        std::mem::swap(&mut current, &mut next);
    }
}

pub(crate) fn mark_clipping(
    image: &WorkingImage,
    spec: EncodeSpec,
    pixels: &mut lumicraft_io::Srgb8,
) {
    let white = spec.background == lumicraft_io::Background::LinearWhite;
    let width = image.width() as usize;
    for (y, row) in image.as_slice().chunks_exact(image.stride()).enumerate() {
        for (x, src) in row[..width * 4].as_chunks::<4>().0.iter().enumerate() {
            let alpha = src[3].clamp(0.0, 1.0);
            if alpha == 0.0 {
                continue;
            }
            let mut rgb = [src[0], src[1], src[2]];
            if white {
                rgb = rgb.map(|value| value * alpha + (1.0 - alpha));
            }
            if spec.color == OutputColor::DisplayP3 {
                rgb = lumicraft_io::icc::linear_srgb_to_linear_p3(rgb);
            }
            if rgb
                .iter()
                .any(|value| !(-0.000_01..=1.000_01).contains(value))
            {
                let index = (y * width + x) * 4;
                pixels.rgba[index..index + 3].copy_from_slice(&[255, 32, 160]);
            }
        }
    }
}
