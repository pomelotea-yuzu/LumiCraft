//! 端到端回归入口（任务 4.6）。
//!
//! 一条命令走完整闭环并把可对账的东西全列出来：
//! 同一源 → `inspect` → 快照 → 两份计划（全尺寸成片 + 100% 裁片）→ 执行 →
//! 输出变换 → 编码 → 原子发布 → **独立重读成品** → 角／边／中差分。
//!
//! 关键在于最后一步的对照对象：比对发生在"已发布文件的独立解码结果"与"100% 帧"之间，
//! 不是两个内部缓冲互比。否则编码丢通道、写错标签、导出后二次旋转这类问题全都照不出来。

use std::path::{Path, PathBuf};

use lumicraft_core::{
    Domain, ImagingSnapshot, ParamKey, ParamSet, ParamValue, PixelRegion, RenderPlan, RenderTarget,
    execute,
};

use crate::declarations::{jpeg_declarations, png_declarations};
use crate::error::{IoError, Stage};
use crate::input::{DEFAULT_MAX_SOURCE_BYTES, ReadOnlyInput};
use crate::output::{AlphaHandling, encode_jpeg, encode_png, to_srgb8};
use crate::{
    CODEC_POLICY_VERSION, Limits, exposure_plan, inspect, snapshot_for, verify,
    working_with_exposure,
};

/// 一个对照点及其偏差。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorDiff {
    pub label: &'static str,
    pub x: u32,
    pub y: u32,
    pub max_channel: u32,
    pub published: [u8; 4],
    pub frame: [u8; 4],
}

/// 一次闭环的全部可对账字段。
#[derive(Debug, Clone)]
pub struct Report {
    pub source_label: String,
    pub container: &'static str,
    pub effective_size: (u32, u32),
    pub imaging_id: String,
    pub full_plan_id: String,
    pub region_plan_id: String,
    pub stages: Vec<&'static str>,
    pub published: PathBuf,
    pub published_bytes: usize,
    pub redecoded_size: (u32, u32),
    pub color_declaration: String,
    pub orientation_tag: Option<u16>,
    pub anchors: Vec<AnchorDiff>,
    pub max_code_diff: u32,
    pub alpha_exact: bool,
}

impl Report {
    /// 人读形式，供 CLI 与 7.x 报告直接引用。
    #[must_use]
    pub fn text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "source            {}", self.source_label);
        let _ = writeln!(out, "container         {}", self.container);
        let _ = writeln!(
            out,
            "effective size    {}x{}",
            self.effective_size.0, self.effective_size.1
        );
        let _ = writeln!(out, "imaging id        {}", self.imaging_id);
        let _ = writeln!(out, "full plan id      {}", self.full_plan_id);
        let _ = writeln!(out, "region plan id    {}", self.region_plan_id);
        let _ = writeln!(out, "stages            {}", self.stages.join(" → "));
        let _ = writeln!(out, "published         {}", self.published.display());
        let _ = writeln!(out, "published bytes   {}", self.published_bytes);
        let _ = writeln!(
            out,
            "redecoded size    {}x{}",
            self.redecoded_size.0, self.redecoded_size.1
        );
        let _ = writeln!(out, "color declaration {}", self.color_declaration);
        let _ = writeln!(
            out,
            "orientation tag   {}",
            self.orientation_tag
                .map_or("无".to_string(), |v| v.to_string())
        );
        let _ = writeln!(out, "max code diff     {}", self.max_code_diff);
        let _ = writeln!(out, "alpha exact       {}", self.alpha_exact);
        for a in &self.anchors {
            let _ = writeln!(
                out,
                "  {:<6} ({:>4},{:>4}) max={} published={:?} frame={:?}",
                a.label, a.x, a.y, a.max_channel, a.published, a.frame
            );
        }
        out
    }
}

/// 本次回归实际发布的事实。即使后续独立回读或对照失败也保留，供脚本对账。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publication {
    pub path: PathBuf,
    pub bytes: usize,
    pub dir_identity: Option<String>,
}

/// 回归运行结果：始终保留已发生的发布事实。
#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub publication: Option<Publication>,
    pub result: Result<Report, IoError>,
}

/// 走一遍闭环并返回报告。
///
/// # Errors
///
/// 任一环节（打开、显影、执行、编码、发布）失败都沿用该阶段的稳定错误码。
///
/// # Panics
///
/// 仅当"同一快照在不同目标下得到不同成像身份"这一内部不变量被破坏时 panic——
/// 那是类型层面的回归，不该被伪装成用户错误。
pub fn run_one(
    source: &Path,
    out_dir: &Path,
    ev: f32,
    keep_alpha: bool,
) -> Result<Report, IoError> {
    run_one_detailed(source, out_dir, ev, keep_alpha).result
}

/// 与 [`run_one`] 同流程，但区分"发布前失败"和"发布后回读/对照失败"：
/// 发布成功后即记录路径、字节数与目录身份，后续失败仍可在 [`RunOutcome::publication`] 查到。
#[must_use]
pub fn run_one_detailed(source: &Path, out_dir: &Path, ev: f32, keep_alpha: bool) -> RunOutcome {
    match run_inner(source, out_dir, ev, keep_alpha, ReadbackFault::None) {
        Ok((report, publication)) => RunOutcome {
            publication: Some(publication),
            result: Ok(report),
        },
        Err(RunError { error, publication }) => RunOutcome {
            publication,
            result: Err(error),
        },
    }
}

struct RunError {
    error: IoError,
    publication: Option<Publication>,
}

impl From<IoError> for RunError {
    fn from(error: IoError) -> Self {
        Self {
            error,
            publication: None,
        }
    }
}

type Step<T> = Result<T, RunError>;

/// 仅测试使用的发布后故障注入点。
#[allow(dead_code, reason = "仅单元测试构造发布后回读失败")]
#[derive(Debug, Clone, Copy, Default)]
enum ReadbackFault {
    #[default]
    None,
    CorruptPublished,
}

#[allow(
    clippy::too_many_lines,
    reason = "闭环回归按既有阶段顺序展开，不合并读回对照"
)]
fn run_inner(
    source: &Path,
    out_dir: &Path,
    ev: f32,
    keep_alpha: bool,
    fault: ReadbackFault,
) -> Step<(Report, Publication)> {
    let input = ReadOnlyInput::open(source, DEFAULT_MAX_SOURCE_BYTES)?;
    let bytes = verify::VerifiedBytes::establish(input);
    let limits = Limits::default();
    let src = inspect(&bytes, &limits)?;

    let mut params = ParamSet::new();
    if ev != 0.0 {
        params
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(ev),
                src.source_kind(),
            )
            .map_err(|e| crate::error::param_error(&e))?;
    }
    let snapshot: ImagingSnapshot = snapshot_for(&src, params.clone(), 1);
    let full = RenderPlan::compile(&snapshot, RenderTarget::Full).map_err(|_| {
        IoError::with_note(
            Stage::Param,
            crate::IoErrorCode::InvalidValue,
            "计划编译失败",
        )
    })?;
    let (w, h) = src.effective_size;
    // 一个刻意不对称的 100% 裁片：错位、二次旋转或坐标换算反了都会在这里露出来
    let rw = w.clamp(1, 64);
    let rh = h.clamp(1, 48);
    let region = PixelRegion {
        x: (w / 3).clamp(0, w.saturating_sub(rw)),
        y: (h / 4).clamp(0, h.saturating_sub(rh)),
        width: rw,
        height: rh,
    };
    let cropped = RenderPlan::compile(&snapshot, RenderTarget::Region(region)).map_err(|_| {
        IoError::with_note(
            Stage::Param,
            crate::IoErrorCode::InvalidValue,
            "计划编译失败",
        )
    })?;
    // V11 的前提：换目标不动成像身份
    assert_eq!(
        full.imaging_id, cropped.imaging_id,
        "同一快照在不同目标下换了成像身份"
    );
    assert_ne!(full.plan_id, cropped.plan_id);

    // 执行仍走 3.5 的曝光接缝；RenderPlan 在这里提供的是身份与阶段序列。
    let exposure = exposure_plan(&src, ev)?;
    let working = working_with_exposure(&src, &bytes, &limits, &exposure)?;
    let delivered = execute(&working, &RenderTarget::Full, limits.max_pixels)
        .map_err(|_| IoError::new(Stage::Geometry, crate::IoErrorCode::InvalidRegion))?;
    let frame = execute(&working, &RenderTarget::Region(region), limits.max_pixels)
        .map_err(|_| IoError::new(Stage::Geometry, crate::IoErrorCode::InvalidRegion))?;

    let alpha = if keep_alpha {
        AlphaHandling::Keep
    } else {
        AlphaHandling::FlattenOnLinearWhite
    };
    let dir_identity = crate::dir_fs::DirHandle::open(out_dir)
        .ok()
        .map(|handle| handle.identity().as_string());
    let (target, written) = publish_output(source, out_dir, &delivered, &frame, alpha, keep_alpha)?;
    let publication = Publication {
        path: target.clone(),
        bytes: written,
        dir_identity,
    };
    // 发布已发生：此后任何回读/标签失败都带上本次发布事实。
    let with_published = |error: IoError| RunError {
        error,
        publication: Some(publication.clone()),
    };

    if matches!(fault, ReadbackFault::CorruptPublished) {
        let _ = std::fs::write(&target, b"corrupted-after-publish");
    }

    // —— 从这里开始是独立读取路径：不复用上面任何缓冲 ——
    let redecoded = image::open(&target)
        .map_err(|_| {
            IoError::with_note(
                Stage::Encode,
                crate::IoErrorCode::EncodeFailed,
                "成品无法独立重读",
            )
        })
        .map_err(with_published)?
        .to_rgba8();
    let anchors = compare_with_frame(&redecoded, &to_srgb8(&frame, alpha), region);
    let max_code_diff = anchors.iter().map(|a| a.max_channel).max().unwrap_or(0);
    let alpha_exact = anchors.iter().all(|a| a.published[3] == a.frame[3]);
    let (color_declaration, orientation_tag, file_len) =
        read_back_labels(&target, keep_alpha).map_err(with_published)?;

    let stages = full.stages();
    let full_plan_id = full.plan_id.clone();
    let region_plan_id = cropped.plan_id.clone();
    let imaging_id = full.imaging_id.clone();
    let report = Report {
        source_label: src.log_label(),
        container: match src.container {
            crate::Container::Png => "png",
            crate::Container::Jpeg => "jpeg",
            crate::Container::WebP => "webp",
            crate::Container::Heic => "heic",
            crate::Container::Avif => "avif",
            crate::Container::Raw(_) => "raw",
            crate::Container::Tiff => "tiff",
            crate::Container::Unknown => "unknown",
        },
        effective_size: src.effective_size,
        imaging_id,
        full_plan_id,
        region_plan_id,
        stages,
        published: target,
        published_bytes: file_len,
        redecoded_size: (redecoded.width(), redecoded.height()),
        color_declaration,
        orientation_tag,
        anchors,
        max_code_diff,
        alpha_exact,
    };
    Ok((report, publication))
}

/// 把成片当"别人的文件"重读一次：色彩声明与方向标签都从盘上的字节里取。
fn read_back_labels(
    target: &Path,
    keep_alpha: bool,
) -> Result<(String, Option<u16>, usize), IoError> {
    let file_bytes = std::fs::read(target).map_err(|_| {
        IoError::with_note(Stage::Publish, crate::IoErrorCode::CommitFailed, "读回失败")
    })?;
    let len = file_bytes.len();
    let (declaration, orientation) = if keep_alpha {
        let chunks = png_chunk_list(&file_bytes);
        let (_, verdict) = png_declarations(&chunks);
        let orientation = chunks
            .iter()
            .find(|(t, _)| t == b"eXIf")
            .and_then(|(_, data)| crate::tiff::parse_tiff(data))
            .and_then(|m| m.orientation);
        (format!("{verdict:?}"), orientation)
    } else {
        let (_, verdict) = jpeg_declarations(&file_bytes);
        let orientation = crate::tiff::jpeg_exif_meta(&file_bytes).and_then(|m| m.orientation);
        (format!("{verdict:?}"), orientation)
    };
    Ok((declaration, orientation, len))
}

/// 输出变换 → 编码 → 独占临时文件 → 原子发布。返回成片路径与写入字节数。
fn publish_output(
    source: &Path,
    out_dir: &Path,
    delivered: &lumicraft_core::WorkingImage,
    frame: &lumicraft_core::WorkingImage,
    alpha: AlphaHandling,
    keep_alpha: bool,
) -> Result<(PathBuf, usize), IoError> {
    let _ = frame;
    let pixels = to_srgb8(delivered, alpha);
    let encoded = if keep_alpha {
        encode_png(&pixels)?
    } else {
        encode_jpeg(&pixels)?
    };
    let ext = if keep_alpha { "png" } else { "jpg" };
    let stem = source
        .file_stem()
        .map_or_else(|| "out".to_string(), |st| st.to_string_lossy().to_string());
    let target = out_dir.join(format!("{stem}-full.{ext}"));
    let mut journal = crate::OutcomeJournal::new();
    let mut staged = crate::Staged::stage(&target, "regress")?;
    staged.write(&encoded, &crate::Faults::None)?;
    let written = staged.publish(&crate::Faults::None, &mut journal)?;
    let bytes = usize::try_from(written).unwrap_or(encoded.len());
    Ok((target, bytes))
}

/// 用**已发布文件的独立解码结果**对照 100% 帧样本。
///
/// 这就是 4.6 要的形状：不是拿两个内部缓冲互比，而是把成品当别人的文件读回来，
/// 再按裁片坐标逐点核对。坐标换算反了、方向被二次应用、编码丢通道都会在这里差出去。
fn compare_with_frame(
    published: &image::RgbaImage,
    frame: &crate::output::Srgb8,
    region: PixelRegion,
) -> Vec<AnchorDiff> {
    let mut anchors = Vec::new();
    for (label, ax, ay) in anchor_set(region) {
        let published_px = published.get_pixel(ax, ay).0;
        // 全图坐标 → 裁片内坐标
        let fx = ax - region.x;
        let fy = ay - region.y;
        let i = ((fy as usize) * frame.width as usize + fx as usize) * 4;
        let frame_px: [u8; 4] = frame.rgba[i..i + 4].try_into().unwrap_or([0; 4]);
        let max_channel = (0..4)
            .map(|c| u32::from(published_px[c]).abs_diff(u32::from(frame_px[c])))
            .max()
            .unwrap_or(0);
        anchors.push(AnchorDiff {
            label,
            x: ax,
            y: ay,
            max_channel,
            published: published_px,
            frame: frame_px,
        });
    }
    anchors
}

/// 四角、四边中点与中心。刻意不含"整块均匀"的位置，边角才是最容易错的地方。
fn anchor_set(region: PixelRegion) -> Vec<(&'static str, u32, u32)> {
    let x0 = region.x;
    let y0 = region.y;
    let x1 = region.x + region.width - 1;
    let y1 = region.y + region.height - 1;
    let mx = x0 + region.width / 2;
    let my = y0 + region.height / 2;
    vec![
        ("左上", x0, y0),
        ("右上", x1, y0),
        ("左下", x0, y1),
        ("右下", x1, y1),
        ("上边", mx, y0),
        ("下边", mx, y1),
        ("左边", x0, my),
        ("右边", x1, my),
        ("中心", mx, my),
    ]
}

fn png_chunk_list(bytes: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return out;
    }
    let mut off = 8usize;
    while off + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
            as usize;
        let tag = bytes[off + 4..off + 8].to_vec();
        let end = off + 8 + len;
        if end + 4 > bytes.len() {
            break;
        }
        out.push((tag, bytes[off + 8..end].to_vec()));
        off = end + 4;
    }
    out
}

/// 报告里带上编码政策版本，便于 7.x 追溯"这份成品是哪套设置写出来的"。
#[must_use]
pub const fn codec_policy() -> &'static str {
    CODEC_POLICY_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(path: &Path) {
        let pixels = crate::Srgb8 {
            width: 16,
            height: 12,
            rgba: vec![128; 16 * 12 * 4],
            opaque: true,
        };
        std::fs::write(path, crate::encode_png(&pixels).unwrap()).unwrap();
    }

    #[test]
    fn publication_fact_survives_post_publish_readback_failure() {
        let dir = std::env::temp_dir().join(format!(
            "lumicraft-regress-pub-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("sample.png");
        sample_png(&source);

        let outcome = run_inner(&source, &dir, 0.0, true, ReadbackFault::CorruptPublished)
            .expect_err("发布后成品损坏应使回读失败");
        assert_eq!(outcome.error.stage(), Stage::Encode);
        let published = outcome.publication.expect("已发布事实不得丢失");
        assert_eq!(published.path, dir.join("sample-full.png"));
        assert!(published.bytes > 0);
        assert!(published.dir_identity.is_some());

        std::fs::remove_dir_all(dir).unwrap();
    }
}
