//! V3-25 · 发送包构建（纯逻辑）：从当前作品提取、裁区缩放、去元数据编码、
//! 生成发送蒙版并冻结摘要。冻结后内容只读，任何输入改动都生成新包与新确认。
//!
//! 去元数据：图像只由已渲染的 SDR 像素重新编码为 PNG，不携带 EXIF、文件名、
//! 路径、档库位置或其他图层素材；文字描述按白名单字段进入提示词。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "发送包映射与编码的尺寸换算受尺寸与预算检查约束"
)]

use std::fmt::Write as _;
use std::io::Cursor;

use base64::Engine as _;
use image::imageops::{self, FilterType};
use image::{DynamicImage, GrayImage, ImageFormat, RgbaImage};
use lumicraft_io::Srgb8;
use sha2::{Digest, Sha256};

use crate::generative::{
    ExpansionPixels, GENERATIVE_MODEL_DEFAULT, GENERATIVE_PROVIDER, GENERATIVE_QUALITY,
    GENERATIVE_REQUEST_SIZES, GenerativeOperation, GenerativeReply, GenerativeSubmitOutcome,
    MAX_BLEND_RADIUS, MAX_DESCRIPTION_CHARS, MAX_FINAL_PIXELS, MAX_INNER_SEAM,
    MAX_REQUEST_IMAGE_BYTES, MAX_REQUEST_MASK_BYTES, SendCostEstimate, SendPackageSummary,
    SendRect, SubmissionPhase,
};

const BILLING_SUBJECT: &str = "用户自己的 OpenAI API 账户（按量计费）";
const DATA_USE: &str = "OpenAI API 数据默认不用于训练；输入与输出所有权归用户。";
const RETENTION: &str =
    "滥用监控日志通常留存不超过 30 天；符合条件的账户可申请零数据留存，以账号条款为准。";
const PROVENANCE: &str = "服务返回图像携带 C2PA 内容凭证与 SynthID 水印；本机保存生成对象记录，重新编码后的成片不能保留原签名容器。";
const COST_NOTE: &str = "已被服务处理的失败请求也可能计费；估算只含输出部分，实际以服务账单为准。";

/// 解码后的本机遮罩（原画幅 O 网格，0=保留，255=目标／保护）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalMaskData {
    pub width: u32,
    pub height: u32,
    pub values: Vec<u8>,
}

/// 冻结的发送包：编码字节、摘要与后续融合所需的本机映射依据。
#[derive(Debug, Clone)]
#[allow(dead_code, reason = "本机融合、放置与继续编辑依据在后续任务接入")]
pub struct PreparedSendPackage {
    pub prompt: String,
    pub image_png: Option<Vec<u8>>,
    pub mask_png: Option<Vec<u8>>,
    pub summary: SendPackageSummary,
    pub original_size: (u32, u32),
    pub final_size: (u32, u32),
    pub original_offset: (i32, i32),
    pub request_size: (u32, u32),
    pub sent_rect_on_original: Option<SendRect>,
    /// 精确目标覆盖（O 网格）；扩图与背景为 None。
    pub target_mask: Option<LocalMaskData>,
    /// 保护覆盖（O 网格）；未提供为 None。
    pub protect_mask: Option<LocalMaskData>,
    pub blend_radius: u32,
    pub expand: ExpansionPixels,
    pub inner_seam: u32,
}

/// 一次会话中仅有的当前草稿；确认令牌一次消费，任何变化都替换草稿。
#[derive(Debug)]
#[allow(dead_code, reason = "背景主体与蒙版引用在后续任务接入")]
pub struct DraftRuntime {
    pub id: u64,
    pub activation: u64,
    pub variant_id: String,
    pub baseline_revision: u64,
    pub epoch: u64,
    pub operation: GenerativeOperation,
    pub description: String,
    pub package: PreparedSendPackage,
    pub confirmation: Option<u64>,
    pub confirmed: bool,
    pub subject_node_id: Option<u64>,
    pub mask_object_id: Option<String>,
    /// 采用时记录的放置依据：原片身份、O 尺寸、映射与图层摘要。
    pub basis: lumicraft_core::PlacementBasis,
    pub submission: SubmissionPhase,
    pub attempt_seq: u64,
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub candidate_bytes: Option<Vec<u8>>,
    pub request_id: String,
    /// 候选/修边代次：每次新候选或修边递增，采用必须核对实际呈现的代次。
    pub candidate_revision: u64,
    /// 候选修边：补片边缘羽化半径（0 表示不羽化）。
    pub edge_feather: u32,
    /// 准备草稿时的档库实例代次：换库后旧草稿与确认不得被接纳。
    pub archive_epoch: u64,
    /// 首次确认时登记的已接纳任务号（0 表示尚未确认提交）。
    pub task_id: u64,
    /// 准备草稿时的原片内容摘要（来源身份；任务槽的跨来源判定依据）。
    pub source_hex: String,
}

impl DraftRuntime {
    /// 应用一次已通过当前身份校验的后台提交结果。
    /// 已取消的本机等待只接收远端取消确认；迟到的候选按已放弃的尝试释放。
    pub(crate) fn apply_outcome(&mut self, attempt: u64, outcome: GenerativeSubmitOutcome) {
        if !matches!(
            self.submission,
            SubmissionPhase::Submitting { attempt: current } if current == attempt
        ) {
            if let (
                SubmissionPhase::Cancelled {
                    remote_cancelled, ..
                },
                GenerativeSubmitOutcome::Cancelled {
                    remote_cancelled: true,
                },
            ) = (&mut self.submission, &outcome)
            {
                *remote_cancelled = true;
            }
            return;
        }
        self.cancel = None;
        match outcome {
            GenerativeSubmitOutcome::Ready(reply) => {
                self.request_id.clone_from(&reply.request_id);
                self.candidate_bytes = Some(reply.image_bytes);
                self.candidate_revision = self.candidate_revision.wrapping_add(1).max(1);
                self.submission = SubmissionPhase::Candidate {
                    request_id: reply.request_id,
                };
            }
            GenerativeSubmitOutcome::Rejected { code } => {
                self.submission = SubmissionPhase::Failed {
                    code,
                    request_id: self.request_id.clone(),
                };
            }
            GenerativeSubmitOutcome::Unknown { code, request_id } => {
                let can_query = !request_id.is_empty();
                self.request_id.clone_from(&request_id);
                self.submission = SubmissionPhase::Unknown {
                    attempt,
                    code,
                    request_id,
                    can_query,
                };
            }
            GenerativeSubmitOutcome::Cancelled { remote_cancelled } => {
                self.submission = SubmissionPhase::Cancelled {
                    request_id: self.request_id.clone(),
                    remote_cancelled,
                };
            }
        }
    }

    pub(crate) fn apply_query_ready(&mut self, reply: GenerativeReply) {
        self.request_id.clone_from(&reply.request_id);
        self.candidate_bytes = Some(reply.image_bytes);
        self.candidate_revision = self.candidate_revision.wrapping_add(1).max(1);
        self.submission = SubmissionPhase::Candidate {
            request_id: reply.request_id,
        };
    }
}

/// 构建发送包的输入；`work` 仅背景生成为 None（纯文本请求不读取作品像素）。
pub struct PackageInput<'a> {
    pub operation: GenerativeOperation,
    pub description: &'a str,
    pub work: Option<&'a Srgb8>,
    pub work_size: (u32, u32),
    pub target_mask: Option<LocalMaskData>,
    pub protect_mask: Option<LocalMaskData>,
    pub blend_radius: u32,
    pub expand: ExpansionPixels,
    pub inner_seam: u32,
}

/// 解码 base64 PNG 遮罩并按 `luma * alpha` 得到目标强度；要求尺寸等于当前 O 画幅。
///
/// # Errors
///
/// base64 非法、图像不可解码或尺寸不符时返回稳定原因码。
pub fn decode_mask_png_base64(
    encoded: &str,
    expected: (u32, u32),
) -> Result<LocalMaskData, &'static str> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| "mask_encode")?;
    let decoded = image::load_from_memory(&bytes).map_err(|_| "mask_decode")?;
    if (decoded.width(), decoded.height()) != expected {
        return Err("mask_size");
    }
    let luma_alpha = decoded.to_luma_alpha8();
    let values = luma_alpha
        .pixels()
        .map(|pixel| {
            let combined = (u16::from(pixel[0]) * u16::from(pixel[1]) + 127) / 255;
            u8::try_from(combined).unwrap_or(255)
        })
        .collect();
    Ok(LocalMaskData {
        width: expected.0,
        height: expected.1,
        values,
    })
}

/// 构建冻结发送包。成功后不再修改任何字段；失败返回稳定原因码。
///
/// # Errors
///
/// 描述、蒙版、扩图尺寸、分配预算或编码失败。
#[allow(
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    reason = "发送包映射与编码集中在此纯逻辑模块"
)]
pub fn prepare_send_package(input: PackageInput<'_>) -> Result<PreparedSendPackage, &'static str> {
    let description = normalize_description(input.description)?;
    match input.operation {
        GenerativeOperation::Background => prepare_background(&description, &input),
        GenerativeOperation::Erase | GenerativeOperation::Replace => {
            prepare_patch(input.operation, &description, &input)
        }
        GenerativeOperation::Outpaint => prepare_outpaint(&description, &input),
    }
}

fn normalize_description(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err("description_too_long");
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("description_characters");
    }
    Ok(trimmed.to_string())
}

fn patch_prompt(operation: GenerativeOperation, description: &str) -> Result<String, &'static str> {
    match operation {
        GenerativeOperation::Erase => {
            let mut prompt = "Remove the content in the transparent mask area and reconstruct the surrounding image naturally. Preserve all content outside the transparent mask exactly.".to_string();
            if !description.is_empty() {
                prompt.push_str(" Additional instruction: ");
                prompt.push_str(description);
            }
            Ok(prompt)
        }
        GenerativeOperation::Replace => {
            if description.is_empty() {
                return Err("description_required");
            }
            Ok(format!(
                "Replace the content in the transparent mask area with: {description}. Preserve all content outside the transparent mask unchanged."
            ))
        }
        GenerativeOperation::Background | GenerativeOperation::Outpaint => {
            Err("operation_mismatch")
        }
    }
}

fn outpaint_prompt(description: &str) -> String {
    let mut prompt = "Extend the image naturally into the transparent mask area. Continue existing lines, perspective and textures seamlessly. Preserve all content outside the transparent mask unchanged.".to_string();
    if !description.is_empty() {
        prompt.push_str(" Additional instruction: ");
        prompt.push_str(description);
    }
    prompt
}

fn choose_request_size(width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return GENERATIVE_REQUEST_SIZES[0];
    }
    if u64::from(width) * 100 >= u64::from(height) * 115 {
        (1536, 1024)
    } else if u64::from(height) * 100 >= u64::from(width) * 115 {
        (1024, 1536)
    } else {
        (1024, 1024)
    }
}

fn fit_rect_to_aspect(rect: SendRect, request: (u32, u32), bounds: (u32, u32)) -> SendRect {
    let aspect = f64::from(request.0) / f64::from(request.1);
    let mut width = f64::from(rect.width);
    let mut height = f64::from(rect.height);
    let current = width / height;
    if current < aspect {
        width = (height * aspect).ceil();
    } else if current > aspect {
        height = (width / aspect).ceil();
    }
    let width = (width as u64).min(u64::from(bounds.0)).max(1) as u32;
    let height = (height as u64).min(u64::from(bounds.1)).max(1) as u32;
    let center_x = i64::from(rect.x) + i64::from(rect.width / 2);
    let center_y = i64::from(rect.y) + i64::from(rect.height / 2);
    let max_x = i64::from(bounds.0.saturating_sub(width));
    let max_y = i64::from(bounds.1.saturating_sub(height));
    let x = (center_x - i64::from(width / 2)).clamp(0, max_x) as u32;
    let y = (center_y - i64::from(height / 2)).clamp(0, max_y) as u32;
    SendRect {
        x,
        y,
        width,
        height,
    }
}

fn mask_bbox(mask: &LocalMaskData) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0;
    let mut max_y = 0;
    let mut found = false;
    for y in 0..mask.height {
        let row = (y * mask.width) as usize;
        for x in 0..mask.width {
            if mask.values[row + x as usize] > 0 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    found.then(|| (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
}

fn validate_mask_dims(mask: &LocalMaskData, width: u32, height: u32) -> Result<(), &'static str> {
    if mask.width != width
        || mask.height != height
        || mask.values.len() != (width as usize) * (height as usize)
    {
        return Err("mask_shape");
    }
    Ok(())
}

fn combined_mask(target: &LocalMaskData, protect: Option<&LocalMaskData>) -> Vec<u8> {
    match protect {
        None => target.values.clone(),
        Some(protect) => target
            .values
            .iter()
            .zip(&protect.values)
            .map(|(target_value, protect_value)| {
                let keep = 255 - u16::from(*protect_value);
                ((u16::from(*target_value) * keep + 127) / 255)
                    .try_into()
                    .unwrap_or(255)
            })
            .collect(),
    }
}

fn check_work(work: Option<&Srgb8>, size: (u32, u32)) -> Result<&Srgb8, &'static str> {
    if size.0 == 0 || size.1 == 0 {
        return Err("work_empty");
    }
    let work = work.ok_or("work_missing")?;
    if work.width != size.0
        || work.height != size.1
        || work.rgba.len() != (size.0 as usize) * (size.1 as usize) * 4
    {
        return Err("work_shape");
    }
    Ok(work)
}

fn crop_rgba(work: &Srgb8, rect: SendRect) -> Result<RgbaImage, &'static str> {
    let mut pixels = Vec::with_capacity((rect.width as usize) * (rect.height as usize) * 4);
    for y in rect.y..rect.y + rect.height {
        let start = ((y * work.width + rect.x) as usize) * 4;
        let len = (rect.width as usize) * 4;
        let Some(row) = work.rgba.get(start..start + len) else {
            return Err("work_shape");
        };
        pixels.extend_from_slice(row);
    }
    RgbaImage::from_raw(rect.width, rect.height, pixels).ok_or("work_shape")
}

fn crop_luma(mask: &LocalMaskData, rect: SendRect) -> Result<GrayImage, &'static str> {
    let mut pixels = Vec::with_capacity((rect.width as usize) * (rect.height as usize));
    for y in rect.y..rect.y + rect.height {
        let start = (y * mask.width + rect.x) as usize;
        let len = rect.width as usize;
        let Some(row) = mask.values.get(start..start + len) else {
            return Err("mask_shape");
        };
        pixels.extend_from_slice(row);
    }
    GrayImage::from_raw(rect.width, rect.height, pixels).ok_or("mask_shape")
}

fn encode_rgba_png(image: &RgbaImage) -> Result<Vec<u8>, &'static str> {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .map_err(|_| "encode_image")?;
    Ok(cursor.into_inner())
}

fn sha256_hex(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"lumicraft.generative.send.v1\0");
    for part in parts {
        hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(part);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn estimate_cost(has_image: bool, width: u32, height: u32) -> SendCostEstimate {
    let megapixels = f64::from(width) * f64::from(height) / 1_048_576.0;
    let low_usd = (196.0 * megapixels / 1_000_000.0) * 30.0;
    let high_usd = (7024.0 * megapixels / 1_000_000.0) * 30.0;
    let summary = if has_image {
        format!(
            "输出约 ${low_usd:.2}–${high_usd:.2}（按公开费率与输出 token 区间估算；图像输入另按 $8/百万 token 计费）"
        )
    } else {
        format!(
            "输出约 ${low_usd:.2}–${high_usd:.2}（按公开费率与输出 token 区间估算；文本输入按 $5/百万 token 计费）"
        )
    };
    SendCostEstimate {
        currency: "USD",
        low_usd,
        high_usd,
        summary,
        note: COST_NOTE,
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_package(
    operation: GenerativeOperation,
    prompt: String,
    image_png: Option<Vec<u8>>,
    mask_png: Option<Vec<u8>>,
    mut summary: SendPackageSummary,
    original_size: (u32, u32),
    final_size: (u32, u32),
    original_offset: (i32, i32),
    request_size: (u32, u32),
    sent_rect_on_original: Option<SendRect>,
    target_mask: Option<LocalMaskData>,
    protect_mask: Option<LocalMaskData>,
    blend_radius: u32,
    expand: ExpansionPixels,
    inner_seam: u32,
) -> PreparedSendPackage {
    let image_digest = image_png
        .as_ref()
        .map_or_else(String::new, |bytes| sha256_hex(&[bytes]));
    let mask_digest = mask_png
        .as_ref()
        .map_or_else(String::new, |bytes| sha256_hex(&[bytes]));
    let rect_bytes = sent_rect_on_original.map(|rect| {
        format!("{}, {}, {}, {}", rect.x, rect.y, rect.width, rect.height).into_bytes()
    });
    let mut digest_parts: Vec<&[u8]> = vec![
        b"lumicraft.generative.package.v1",
        operation.id().as_bytes(),
        GENERATIVE_PROVIDER.as_bytes(),
        GENERATIVE_MODEL_DEFAULT.as_bytes(),
        GENERATIVE_QUALITY.as_bytes(),
        prompt.as_bytes(),
        image_digest.as_bytes(),
        mask_digest.as_bytes(),
    ];
    if let Some(bytes) = rect_bytes.as_deref() {
        digest_parts.push(bytes);
    }
    let size_bytes = format!("{}x{}", request_size.0, request_size.1).into_bytes();
    digest_parts.push(&size_bytes);
    let package_digest = sha256_hex(&digest_parts);
    summary.prompt.clone_from(&prompt);
    summary.image_digest = image_digest;
    summary.mask_digest = mask_digest;
    summary.package_digest = package_digest;
    PreparedSendPackage {
        prompt,
        image_png,
        mask_png,
        summary,
        original_size,
        final_size,
        original_offset,
        request_size,
        sent_rect_on_original,
        target_mask,
        protect_mask,
        blend_radius,
        expand,
        inner_seam,
    }
}

fn prepare_background(
    description: &str,
    input: &PackageInput<'_>,
) -> Result<PreparedSendPackage, &'static str> {
    if description.is_empty() {
        return Err("description_required");
    }
    let (width, height) = input.work_size;
    if width == 0 || height == 0 {
        return Err("work_empty");
    }
    let request_size = choose_request_size(width, height);
    let cost = estimate_cost(false, request_size.0, request_size.1);
    let prompt = description.to_string();
    let summary = SendPackageSummary {
        request_kind: "text_only",
        scope_kind: "text_only",
        purpose: input.operation.purpose(),
        scope_note: format!(
            "只发送文字描述与输出规格（{}×{}）；不发送照片、蒙版或 EXIF。",
            request_size.0, request_size.1
        ),
        prompt: String::new(),
        provider: GENERATIVE_PROVIDER,
        model: GENERATIVE_MODEL_DEFAULT,
        quality: GENERATIVE_QUALITY,
        size: format!("{}x{}", request_size.0, request_size.1),
        image_width: request_size.0,
        image_height: request_size.1,
        mask_width: 0,
        mask_height: 0,
        has_image: false,
        has_mask: false,
        original_width: width,
        original_height: height,
        final_width: width,
        final_height: height,
        original_offset_x: 0,
        original_offset_y: 0,
        sent_rect_on_original: None,
        context_note: format!(
            "外发上下文：只发送背景描述与输出规格 {}×{}，不发送照片像素、蒙版或 EXIF。",
            request_size.0, request_size.1
        ),
        editable_note: "可编辑范围：无外发图像可编辑区域；生成结果作为新的背景层由本机合成主体。"
            .to_string(),
        editable_rect_on_original: None,
        sent_pixel_fraction: 0.0,
        image_digest: String::new(),
        mask_digest: String::new(),
        package_digest: String::new(),
        cost,
        billing_subject: BILLING_SUBJECT,
        data_use: DATA_USE,
        retention: RETENTION,
        provenance: PROVENANCE,
    };
    Ok(finish_package(
        input.operation,
        prompt,
        None,
        None,
        summary,
        (width, height),
        (width, height),
        (0, 0),
        request_size,
        None,
        None,
        None,
        0,
        ExpansionPixels::default(),
        0,
    ))
}

#[allow(clippy::too_many_lines)]
fn prepare_patch(
    operation: GenerativeOperation,
    description: &str,
    input: &PackageInput<'_>,
) -> Result<PreparedSendPackage, &'static str> {
    let (width, height) = input.work_size;
    let work = check_work(input.work, input.work_size)?;
    let target = input.target_mask.as_ref().ok_or("mask_required")?;
    validate_mask_dims(target, width, height)?;
    if let Some(protect) = input.protect_mask.as_ref() {
        validate_mask_dims(protect, width, height)?;
    }
    // V4-24/1.2：先在扣除保护后的本机有效目标上判空与取范围；目标全被保护覆盖时
    // 单独报告（留在草稿并提示调整选区或保护）。
    let effective = LocalMaskData {
        width,
        height,
        values: combined_mask(target, input.protect_mask.as_ref()),
    };
    let raw_bbox = mask_bbox(target);
    let bbox = match mask_bbox(&effective) {
        Some(bbox) => bbox,
        None if raw_bbox.is_some() => return Err("mask_empty_protected"),
        None => return Err("mask_empty"),
    };
    if input.blend_radius > MAX_BLEND_RADIUS {
        return Err("blend_radius_range");
    }
    let blend = input.blend_radius;
    let base = SendRect {
        x: bbox.0,
        y: bbox.1,
        width: bbox.2,
        height: bbox.3,
    };
    let margin = (base.width.max(base.height) / 2)
        .clamp(64, 512)
        .saturating_add(blend);
    let x0 = base.x.saturating_sub(margin);
    let y0 = base.y.saturating_sub(margin);
    let x1 = base
        .x
        .saturating_add(base.width)
        .saturating_add(margin)
        .min(width)
        .max(base.x.saturating_add(base.width));
    let y1 = base
        .y
        .saturating_add(base.height)
        .saturating_add(margin)
        .min(height)
        .max(base.y.saturating_add(base.height));
    let context = SendRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    };
    let request_size = choose_request_size(context.width, context.height);
    let fitted = fit_rect_to_aspect(context, request_size, (width, height));
    let crop = crop_rgba(work, fitted)?;
    let resized = imageops::resize(&crop, request_size.0, request_size.1, FilterType::Triangle);
    let image_png = encode_rgba_png(&resized)?;
    if image_png.len() > MAX_REQUEST_IMAGE_BYTES {
        return Err("image_too_large");
    }

    let mask_crop = crop_luma(&effective, fitted)?;
    let mask_resized = imageops::resize(
        &mask_crop,
        request_size.0,
        request_size.1,
        FilterType::Triangle,
    );
    // 缩放编码后的发送蒙版必须仍有可编辑像素；成空时留在草稿并提示放大选区。
    if !mask_resized.pixels().any(|pixel| pixel[0] > 0) {
        return Err("mask_empty_scaled");
    }
    let mut mask_rgba = RgbaImage::new(request_size.0, request_size.1);
    for (x, y, pixel) in mask_resized.enumerate_pixels() {
        mask_rgba.put_pixel(x, y, image::Rgba([255, 255, 255, 255 - pixel[0]]));
    }
    let mask_png = encode_rgba_png(&mask_rgba)?;
    if mask_png.len() > MAX_REQUEST_MASK_BYTES {
        return Err("mask_too_large");
    }

    let prompt = patch_prompt(operation, description)?;
    let full = fitted
        == SendRect {
            x: 0,
            y: 0,
            width,
            height,
        };
    let scope_kind = if full { "full" } else { "crop" };
    let fraction = (u64::from(fitted.width) * u64::from(fitted.height)) as f64
        / (u64::from(width) * u64::from(height)) as f64;
    let scope_note = if full {
        format!(
            "整幅画面 {width}×{height}，缩放发送至 {}×{}",
            request_size.0, request_size.1
        )
    } else {
        format!(
            "局部区域 {}×{}（位于原画幅 ({}, {})），缩放到 {}×{} 发送；占原画幅 {:.1}%",
            fitted.width,
            fitted.height,
            fitted.x,
            fitted.y,
            request_size.0,
            request_size.1,
            fraction * 100.0
        )
    };
    let cost = estimate_cost(true, request_size.0, request_size.1);
    let summary = SendPackageSummary {
        request_kind: "image_edit",
        scope_kind,
        purpose: operation.purpose(),
        scope_note,
        prompt: String::new(),
        provider: GENERATIVE_PROVIDER,
        model: GENERATIVE_MODEL_DEFAULT,
        quality: GENERATIVE_QUALITY,
        size: format!("{}x{}", request_size.0, request_size.1),
        image_width: request_size.0,
        image_height: request_size.1,
        mask_width: request_size.0,
        mask_height: request_size.1,
        has_image: true,
        has_mask: true,
        original_width: width,
        original_height: height,
        final_width: width,
        final_height: height,
        original_offset_x: 0,
        original_offset_y: 0,
        sent_rect_on_original: Some(fitted),
        context_note: if full {
            format!(
                "外发上下文：整幅画面 {width}×{height} 缩放到 {}×{}；画面中的受保护或非目标像素也会一并发送",
                request_size.0, request_size.1
            )
        } else {
            format!(
                "外发上下文：原画幅 ({}, {}) 处 {}×{} 局部裁区，缩放到 {}×{}；裁区内受保护像素也会作为上下文发送",
                fitted.x, fitted.y, fitted.width, fitted.height, request_size.0, request_size.1
            )
        },
        editable_note: format!(
            "可编辑范围：原画幅 ({}, {}) 处 {}×{}（已扣除保护；发送蒙版透明处为可编辑像素）",
            bbox.0, bbox.1, bbox.2, bbox.3
        ),
        editable_rect_on_original: Some(SendRect {
            x: bbox.0,
            y: bbox.1,
            width: bbox.2,
            height: bbox.3,
        }),
        sent_pixel_fraction: fraction,
        image_digest: String::new(),
        mask_digest: String::new(),
        package_digest: String::new(),
        cost,
        billing_subject: BILLING_SUBJECT,
        data_use: DATA_USE,
        retention: RETENTION,
        provenance: PROVENANCE,
    };
    Ok(finish_package(
        operation,
        prompt,
        Some(image_png),
        Some(mask_png),
        summary,
        (width, height),
        (width, height),
        (0, 0),
        request_size,
        Some(fitted),
        Some(target.clone()),
        input.protect_mask.clone(),
        blend,
        ExpansionPixels::default(),
        0,
    ))
}

#[allow(clippy::too_many_lines)]
fn prepare_outpaint(
    description: &str,
    input: &PackageInput<'_>,
) -> Result<PreparedSendPackage, &'static str> {
    let (width, height) = input.work_size;
    let work = check_work(input.work, input.work_size)?;
    let expand = input.expand;
    if expand.is_empty() {
        return Err("expand_empty");
    }
    if input.inner_seam > MAX_INNER_SEAM {
        return Err("inner_seam_range");
    }
    let final_width = width
        .checked_add(expand.left)
        .and_then(|value| value.checked_add(expand.right))
        .ok_or("expand_overflow")?;
    let final_height = height
        .checked_add(expand.top)
        .and_then(|value| value.checked_add(expand.bottom))
        .ok_or("expand_overflow")?;
    let final_pixels = u64::from(final_width)
        .checked_mul(u64::from(final_height))
        .ok_or("expand_overflow")?;
    if final_pixels > MAX_FINAL_PIXELS {
        return Err("expand_too_large");
    }
    let request_size = choose_request_size(final_width, final_height);
    let scale_x = f64::from(request_size.0) / f64::from(final_width);
    let scale_y = f64::from(request_size.1) / f64::from(final_height);
    let ox = ((f64::from(expand.left) * scale_x).round() as u32).min(request_size.0 - 1);
    let oy = ((f64::from(expand.top) * scale_y).round() as u32).min(request_size.1 - 1);
    let box_w = (((f64::from(width) * scale_x).round() as u32).max(1)).min(request_size.0 - ox);
    let box_h = (((f64::from(height) * scale_y).round() as u32).max(1)).min(request_size.1 - oy);

    let original = RgbaImage::from_raw(width, height, work.rgba.clone()).ok_or("work_shape")?;
    let small = imageops::resize(&original, box_w, box_h, FilterType::Triangle);
    let mut canvas = RgbaImage::new(request_size.0, request_size.1);
    for y in 0..request_size.1 {
        for x in 0..request_size.0 {
            let inside = x >= ox && x < ox + box_w && y >= oy && y < oy + box_h;
            let (sx, sy) = if inside {
                (x - ox, y - oy)
            } else {
                (
                    x.clamp(ox, ox + box_w - 1) - ox,
                    y.clamp(oy, oy + box_h - 1) - oy,
                )
            };
            canvas.put_pixel(x, y, *small.get_pixel(sx, sy));
        }
    }
    let image_png = encode_rgba_png(&canvas)?;
    if image_png.len() > MAX_REQUEST_IMAGE_BYTES {
        return Err("image_too_large");
    }

    let seam_x = (f64::from(input.inner_seam) * scale_x).round() as u32;
    let seam_y = (f64::from(input.inner_seam) * scale_y).round() as u32;
    let mut mask_rgba = RgbaImage::new(request_size.0, request_size.1);
    for y in 0..request_size.1 {
        for x in 0..request_size.0 {
            let inside = x >= ox && x < ox + box_w && y >= oy && y < oy + box_h;
            let seam = inside
                && (x - ox < seam_x
                    || ox + box_w - 1 - x < seam_x
                    || y - oy < seam_y
                    || oy + box_h - 1 - y < seam_y);
            let alpha = if inside && !seam { 255 } else { 0 };
            mask_rgba.put_pixel(x, y, image::Rgba([255, 255, 255, alpha]));
        }
    }
    let mask_png = encode_rgba_png(&mask_rgba)?;
    if mask_png.len() > MAX_REQUEST_MASK_BYTES {
        return Err("mask_too_large");
    }

    let offset_x = i32::try_from(expand.left).map_err(|_| "expand_overflow")?;
    let offset_y = i32::try_from(expand.top).map_err(|_| "expand_overflow")?;
    let prompt = outpaint_prompt(description);
    let scope_note = format!(
        "新画幅 {final_width}×{final_height}（原画面 {width}×{height} 位于偏移 ({offset_x}, {offset_y})；四侧新增 左{} 上{} 右{} 下{}），缩放发送至 {}×{}",
        expand.left, expand.top, expand.right, expand.bottom, request_size.0, request_size.1
    );
    let cost = estimate_cost(true, request_size.0, request_size.1);
    let summary = SendPackageSummary {
        request_kind: "image_edit",
        scope_kind: "expanded_canvas",
        purpose: input.operation.purpose(),
        scope_note,
        prompt: String::new(),
        provider: GENERATIVE_PROVIDER,
        model: GENERATIVE_MODEL_DEFAULT,
        quality: GENERATIVE_QUALITY,
        size: format!("{}x{}", request_size.0, request_size.1),
        image_width: request_size.0,
        image_height: request_size.1,
        mask_width: request_size.0,
        mask_height: request_size.1,
        has_image: true,
        has_mask: true,
        original_width: width,
        original_height: height,
        final_width,
        final_height,
        original_offset_x: offset_x,
        original_offset_y: offset_y,
        sent_rect_on_original: None,
        context_note: format!(
            "外发上下文：扩展后新画幅 {final_width}×{final_height}（原画面 {width}×{height} 位于偏移 ({offset_x}, {offset_y})），缩放到 {}×{}",
            request_size.0, request_size.1
        ),
        editable_note: format!(
            "可编辑范围：四侧新增区域 左{} 上{} 右{} 下{} 与内侧接缝 {} 像素；原画面默认保留",
            expand.left, expand.top, expand.right, expand.bottom, input.inner_seam
        ),
        editable_rect_on_original: None,
        sent_pixel_fraction: 1.0,
        image_digest: String::new(),
        mask_digest: String::new(),
        package_digest: String::new(),
        cost,
        billing_subject: BILLING_SUBJECT,
        data_use: DATA_USE,
        retention: RETENTION,
        provenance: PROVENANCE,
    };
    Ok(finish_package(
        input.operation,
        prompt,
        Some(image_png),
        Some(mask_png),
        summary,
        (width, height),
        (final_width, final_height),
        (offset_x, offset_y),
        request_size,
        None,
        None,
        None,
        input.blend_radius.min(MAX_BLEND_RADIUS),
        expand,
        input.inner_seam,
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::generative::DEFAULT_BLEND_RADIUS;

    fn solid_work(width: u32, height: u32, color: [u8; 4]) -> Srgb8 {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            rgba.extend_from_slice(&color);
        }
        Srgb8 {
            width,
            height,
            rgba,
            opaque: color[3] == 255,
        }
    }

    fn mask_with_rect(width: u32, height: u32, rect: SendRect) -> LocalMaskData {
        let mut values = vec![0_u8; (width * height) as usize];
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                values[(y * width + x) as usize] = 255;
            }
        }
        LocalMaskData {
            width,
            height,
            values,
        }
    }

    #[test]
    fn patch_package_encodes_crop_and_translucent_mask_without_metadata() {
        let width = 400;
        let height = 300;
        let work = solid_work(width, height, [120, 80, 40, 255]);
        let target = mask_with_rect(
            width,
            height,
            SendRect {
                x: 180,
                y: 120,
                width: 40,
                height: 30,
            },
        );
        let package = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign",
            work: Some(&work),
            work_size: (width, height),
            target_mask: Some(target),
            protect_mask: None,
            blend_radius: DEFAULT_BLEND_RADIUS,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap();
        assert_eq!(package.summary.request_kind, "image_edit");
        assert_eq!(package.summary.scope_kind, "crop");
        assert!(package.summary.has_image && package.summary.has_mask);
        assert!(package.summary.sent_pixel_fraction < 1.0);
        assert!(package.summary.scope_note.contains("局部区域"));
        let rect = package.summary.sent_rect_on_original.unwrap();
        assert!(rect.x <= 180 && rect.y <= 120);
        assert!(rect.x + rect.width >= 220 && rect.y + rect.height >= 150);
        let request = (package.summary.image_width, package.summary.image_height);
        assert!(GENERATIVE_REQUEST_SIZES.contains(&request));
        let image = image::load_from_memory(package.image_png.as_ref().unwrap()).unwrap();
        assert_eq!((image.width(), image.height()), request);
        assert_eq!(&image.to_rgba8().get_pixel(10, 10).0[..3], &[120, 80, 40]);
        let mask = image::load_from_memory(package.mask_png.as_ref().unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!((mask.width(), mask.height()), request);
        let map_x = |ox: u32| {
            ((f64::from(ox - rect.x) / f64::from(rect.width)) * f64::from(request.0)).round() as u32
        };
        let map_y = |oy: u32| {
            ((f64::from(oy - rect.y) / f64::from(rect.height)) * f64::from(request.1)).round()
                as u32
        };
        let center = mask.get_pixel(map_x(200).min(request.0 - 1), map_y(135).min(request.1 - 1));
        assert!(center[3] < 128, "目标区域应透明：{center:?}");
        let corner = mask.get_pixel(
            map_x(rect.x).min(request.0 - 1),
            map_y(rect.y).min(request.1 - 1),
        );
        assert!(corner[3] > 200, "保留区域应不透明：{corner:?}");
        // 不带 EXIF / 文本元数据块
        let png = package.image_png.as_ref().unwrap();
        for chunk in [b"eXIf", b"tEXt", b"iTXt", b"zTXt"] {
            assert!(!png.windows(4).any(|window| window == chunk));
        }
        assert!(!package.prompt.contains("sk-proj"));
        assert!(package.summary.cost.note.contains("失败"));
        assert_eq!(package.summary.image_digest.len(), 64);
        assert_eq!(package.summary.package_digest.len(), 64);
    }

    #[test]
    fn protection_mask_removes_editable_pixels_in_request_mask() {
        let width = 256;
        let height = 256;
        let work = solid_work(width, height, [30, 30, 30, 255]);
        let target = mask_with_rect(
            width,
            height,
            SendRect {
                x: 64,
                y: 64,
                width: 128,
                height: 128,
            },
        );
        let protect = mask_with_rect(
            width,
            height,
            SendRect {
                x: 120,
                y: 120,
                width: 16,
                height: 16,
            },
        );
        let package = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Replace,
            description: "a red apple",
            work: Some(&work),
            work_size: (width, height),
            target_mask: Some(target),
            protect_mask: Some(protect),
            blend_radius: 4,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap();
        let rect = package.summary.sent_rect_on_original.unwrap();
        let request = (package.summary.image_width, package.summary.image_height);
        let mask = image::load_from_memory(package.mask_png.as_ref().unwrap())
            .unwrap()
            .to_rgba8();
        let map_x = |ox: u32| {
            ((f64::from(ox - rect.x) / f64::from(rect.width)) * f64::from(request.0)).floor() as u32
        };
        let map_y = |oy: u32| {
            ((f64::from(oy - rect.y) / f64::from(rect.height)) * f64::from(request.1)).floor()
                as u32
        };
        let protected =
            mask.get_pixel(map_x(128).min(request.0 - 1), map_y(128).min(request.1 - 1));
        assert!(protected[3] > 200, "保护区域应保持不透明：{protected:?}");
        let editable = mask.get_pixel(map_x(80).min(request.0 - 1), map_y(80).min(request.1 - 1));
        assert!(editable[3] < 128, "目标区域应可编辑：{editable:?}");
    }

    #[test]
    fn full_frame_selection_reports_full_scope() {
        let width = 300;
        let height = 200;
        let work = solid_work(width, height, [10, 20, 30, 255]);
        let target = mask_with_rect(
            width,
            height,
            SendRect {
                x: 0,
                y: 0,
                width,
                height,
            },
        );
        let package = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Erase,
            description: "",
            work: Some(&work),
            work_size: (width, height),
            target_mask: Some(target),
            protect_mask: None,
            blend_radius: DEFAULT_BLEND_RADIUS,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap();
        assert_eq!(package.summary.scope_kind, "full");
        assert!(package.summary.scope_note.contains("整幅画面"));
        assert!((package.summary.sent_pixel_fraction - 1.0).abs() < 1e-9);
    }

    #[test]
    fn background_package_is_text_only_and_requires_description() {
        let error = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Background,
            description: "   ",
            work: None,
            work_size: (400, 300),
            target_mask: None,
            protect_mask: None,
            blend_radius: 0,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap_err();
        assert_eq!(error, "description_required");

        let package = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Background,
            description: "a quiet beach at dusk",
            work: None,
            work_size: (400, 300),
            target_mask: None,
            protect_mask: None,
            blend_radius: 0,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap();
        assert_eq!(package.summary.request_kind, "text_only");
        assert_eq!(package.summary.scope_kind, "text_only");
        assert!(!package.summary.has_image && !package.summary.has_mask);
        assert!(package.image_png.is_none() && package.mask_png.is_none());
        assert_eq!(
            package.summary.purpose,
            GenerativeOperation::Background.purpose()
        );
        assert_eq!(package.summary.size, "1536x1024");
        assert!(package.summary.scope_note.contains("不发送照片"));
        assert_eq!(package.summary.sent_pixel_fraction, 0.0);
    }

    #[test]
    fn outpaint_package_expands_canvas_and_marks_new_area_transparent() {
        let width = 240;
        let height = 160;
        let work = solid_work(width, height, [90, 120, 150, 255]);
        let expansion = ExpansionPixels {
            left: 120,
            top: 40,
            right: 0,
            bottom: 0,
        };
        let package = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Outpaint,
            description: "continue the sky",
            work: Some(&work),
            work_size: (width, height),
            target_mask: None,
            protect_mask: None,
            blend_radius: DEFAULT_BLEND_RADIUS,
            expand: expansion,
            inner_seam: 0,
        })
        .unwrap();
        assert_eq!(package.summary.scope_kind, "expanded_canvas");
        assert_eq!(package.summary.final_width, 360);
        assert_eq!(package.summary.final_height, 200);
        assert_eq!(package.summary.original_offset_x, 120);
        assert_eq!(package.summary.original_offset_y, 40);
        assert_eq!(
            (package.original_size, package.final_size),
            ((240, 160), (360, 200))
        );
        let request = (package.summary.image_width, package.summary.image_height);
        assert_eq!(request.0, 1536);
        assert_eq!(request.1, 1024);
        let mask = image::load_from_memory(package.mask_png.as_ref().unwrap())
            .unwrap()
            .to_rgba8();
        // 左侧新增区域的中心透明（可生成）；原画面中心不透明（保留）。
        let ox = ((120.0 * f64::from(request.0) / 360.0).round()) as u32;
        let oy = ((40.0 * f64::from(request.1) / 200.0).round()) as u32;
        let bw = ((240.0 * f64::from(request.0) / 360.0).round()) as u32;
        let bh = ((160.0 * f64::from(request.1) / 200.0).round()) as u32;
        assert!(mask.get_pixel(ox / 2, request.1 / 2)[3] < 16);
        assert_eq!(mask.get_pixel(ox + bw / 2, oy + bh / 2)[3], 255);
        // 原画面像素出现在请求画布原画幅位置。
        let image = image::load_from_memory(package.image_png.as_ref().unwrap())
            .unwrap()
            .to_rgba8();
        let inside = image.get_pixel(ox + bw / 2, oy + bh / 2);
        assert_eq!(&inside.0[..3], &[90, 120, 150]);
        // 边缘延伸填充：左上角不透明且为原画面边界色。
        assert_eq!(image.get_pixel(0, 0)[3], 255);
    }

    #[test]
    fn outpaint_rejects_empty_or_excessive_expansion() {
        let work = solid_work(64, 64, [1, 2, 3, 255]);
        let empty = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Outpaint,
            description: "",
            work: Some(&work),
            work_size: (64, 64),
            target_mask: None,
            protect_mask: None,
            blend_radius: 0,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap_err();
        assert_eq!(empty, "expand_empty");
        let huge = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Outpaint,
            description: "",
            work: Some(&work),
            work_size: (64, 64),
            target_mask: None,
            protect_mask: None,
            blend_radius: 0,
            expand: ExpansionPixels {
                left: 9000,
                top: 9000,
                right: 0,
                bottom: 0,
            },
            inner_seam: 0,
        })
        .unwrap_err();
        assert_eq!(huge, "expand_too_large");
    }

    #[test]
    fn empty_mask_and_bad_sizes_are_rejected() {
        let work = solid_work(32, 32, [5, 5, 5, 255]);
        let empty = LocalMaskData {
            width: 32,
            height: 32,
            values: vec![0; 32 * 32],
        };
        let error = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Erase,
            description: "",
            work: Some(&work),
            work_size: (32, 32),
            target_mask: Some(empty),
            protect_mask: None,
            blend_radius: 0,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap_err();
        assert_eq!(error, "mask_empty");
        let wrong = LocalMaskData {
            width: 16,
            height: 16,
            values: vec![255; 16 * 16],
        };
        let error = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Replace,
            description: "x",
            work: Some(&work),
            work_size: (32, 32),
            target_mask: Some(wrong),
            protect_mask: None,
            blend_radius: 0,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap_err();
        assert_eq!(error, "mask_shape");
    }

    #[test]
    fn description_changes_package_digest_and_validates_length() {
        let work = solid_work(64, 64, [8, 9, 10, 255]);
        let target = mask_with_rect(
            64,
            64,
            SendRect {
                x: 20,
                y: 20,
                width: 10,
                height: 10,
            },
        );
        let build = |description: &str| {
            prepare_send_package(PackageInput {
                operation: GenerativeOperation::Replace,
                description,
                work: Some(&work),
                work_size: (64, 64),
                target_mask: Some(target.clone()),
                protect_mask: None,
                blend_radius: 2,
                expand: ExpansionPixels::default(),
                inner_seam: 0,
            })
        };
        let first = build("a red apple").unwrap();
        let second = build("a green pear").unwrap();
        assert_ne!(first.summary.package_digest, second.summary.package_digest);
        assert_ne!(first.prompt, second.prompt);
        let too_long = "a".repeat(MAX_DESCRIPTION_CHARS + 1);
        assert_eq!(build(&too_long).unwrap_err(), "description_too_long");
        assert_eq!(build("").unwrap_err(), "description_required");
    }

    #[test]
    fn protected_target_reports_empty_protected_and_empty_target_stays_mask_empty() {
        let width = 128;
        let height = 128;
        let work = solid_work(width, height, [10, 20, 30, 255]);
        let target = mask_with_rect(
            width,
            height,
            SendRect {
                x: 40,
                y: 40,
                width: 40,
                height: 40,
            },
        );
        let full_protect = mask_with_rect(
            width,
            height,
            SendRect {
                x: 0,
                y: 0,
                width,
                height,
            },
        );
        let build = |target: LocalMaskData, protect: Option<LocalMaskData>| {
            prepare_send_package(PackageInput {
                operation: GenerativeOperation::Erase,
                description: "remove",
                work: Some(&work),
                work_size: (width, height),
                target_mask: Some(target),
                protect_mask: protect,
                blend_radius: DEFAULT_BLEND_RADIUS,
                expand: ExpansionPixels::default(),
                inner_seam: 0,
            })
        };
        assert_eq!(
            build(target.clone(), Some(full_protect)).unwrap_err(),
            "mask_empty_protected"
        );
        let empty = LocalMaskData {
            width,
            height,
            values: vec![0; (width * height) as usize],
        };
        assert_eq!(build(empty, None).unwrap_err(), "mask_empty");
    }

    #[test]
    fn scaled_mask_without_editable_pixels_is_reported() {
        // 2800×2800 全幅目标被稀疏保护扣到只剩 1/255 的孤立像素，缩小到 1024×1024 后归零。
        let width = 2800;
        let height = 2800;
        let work = solid_work(width, height, [10, 20, 30, 255]);
        let target = mask_with_rect(
            width,
            height,
            SendRect {
                x: 0,
                y: 0,
                width,
                height,
            },
        );
        let mut protect = vec![255_u8; (width * height) as usize];
        for y in (0..height).step_by(2) {
            for x in (0..width).step_by(2) {
                protect[(y * width + x) as usize] = 254;
            }
        }
        let err = prepare_send_package(PackageInput {
            operation: GenerativeOperation::Erase,
            description: "remove",
            work: Some(&work),
            work_size: (width, height),
            target_mask: Some(target),
            protect_mask: Some(LocalMaskData {
                width,
                height,
                values: protect,
            }),
            blend_radius: DEFAULT_BLEND_RADIUS,
            expand: ExpansionPixels::default(),
            inner_seam: 0,
        })
        .unwrap_err();
        assert_eq!(err, "mask_empty_scaled");
    }
}
