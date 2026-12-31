//! V3-23 · 排版字形装配：Core Text 布局记录的解析与光栅化接缝。
//!
//! 分工：Core Text（macOS 原生）在设计像素下统一解析字形、字重、回退、度量与
//! 换行，产出可复现的「字形布局记录」（每行字形的索引、位置、实际字体）；本模块
//! 解析这份记录、判缺字、并提供把它光栅化成 `LayoutNodeAsset` 的接缝。
//! 预览与导出消费同一份布局记录，不存在第二套文字排版算法。
//!
//! 记录来源：外部 Core Text 装配器（探针已验证中文回退 PingFangSC、缺字 0）。
//! 本模块不调用系统字体，也不依赖具体的装配器实现，便于测试与跨平台降级。

#![allow(clippy::too_many_lines)]

use serde::{Deserialize, Serialize};

use lumicraft_core::{LayoutNodeAsset, TextContent};

use crate::error::ServiceError;

/// 一个字形的布局记录（Core Text 输出，设计像素）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlyphPlacement {
    /// Core Text 字形索引；0 通常是 `.notdef`（缺字）。
    pub index: u32,
    /// 设计像素位置。
    pub x: f64,
    pub y: f64,
    /// 实际采用的 PostScript 字体名（含回退）。
    pub font: String,
}

/// 一行字形的布局记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlyphLine {
    pub glyphs: Vec<GlyphPlacement>,
}

/// 一份 Core Text 文字布局记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlyphLayout {
    pub text: String,
    pub size: f64,
    pub max_width: f64,
    pub primary_font: String,
    pub line_count: usize,
    /// 缺字（.notdef）计数；>0 时预检应提示替换字体或检查回退。
    pub missing_glyphs: usize,
    pub lines: Vec<GlyphLine>,
}

impl GlyphLayout {
    /// 解析 Core Text 装配器的 JSON 输出；结构非法或缺字段返回稳定错误。
    ///
    /// # Errors
    /// JSON 非法、行数字段与实际不符或坐标非有限时返回稳定错误。
    pub fn from_json(text: &str) -> Result<Self, ServiceError> {
        let layout: Self =
            serde_json::from_str(text).map_err(|_| ServiceError::Fault("layout_glyphs.parse"))?;
        if layout.line_count != layout.lines.len() {
            return Err(ServiceError::Fault("layout_glyphs.line_count"));
        }
        if layout
            .lines
            .iter()
            .flat_map(|l| l.glyphs.iter())
            .any(|g| !g.x.is_finite() || !g.y.is_finite() || g.font.is_empty())
        {
            return Err(ServiceError::Fault("layout_glyphs.glyph"));
        }
        Ok(layout)
    }

    /// 是否有缺字需要提示。
    #[must_use]
    pub fn has_missing(&self) -> bool {
        self.missing_glyphs > 0
    }

    /// 实际用到的字体集合（含回退），供缺字提示 UI 展示。
    #[must_use]
    pub fn fonts_used(&self) -> Vec<String> {
        let mut fonts: Vec<String> = self
            .lines
            .iter()
            .flat_map(|l| l.glyphs.iter().map(|g| g.font.clone()))
            .collect();
        fonts.sort();
        fonts.dedup();
        fonts
    }

    /// 字形总数。
    #[must_use]
    pub fn glyph_count(&self) -> usize {
        self.lines.iter().map(|l| l.glyphs.len()).sum()
    }
}

/// 字形光栅器接缝：产品实现调用 Core Text / CoreGraphics 在目标分辨率绘制，
/// 测试实现用确定性夹具。输入是布局记录与目标采样倍率。
pub trait GlyphRasterizer: std::fmt::Debug + Send + Sync {
    /// 把一份字形布局记录光栅化为节点素材（非预乘线性 RGBA）。
    ///
    /// # Errors
    /// 字形缺件、尺寸溢出或绘制失败时返回稳定错误。
    fn rasterize(
        &self,
        layout: &GlyphLayout,
        node_id: u64,
        target_scale: f64,
    ) -> Result<LayoutNodeAsset, ServiceError>;
}

/// V3-27 · 光栅请求：在目标采样倍率下把一段文字画成覆盖率，供排版整幅出片装配文字素材。
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphRasterRequest {
    pub lines: Vec<String>,
    pub font_family: String,
    pub font_weight: u16,
    pub font_size: u32,
    pub letter_spacing_permille: i32,
    pub line_height_permille: u16,
    pub wrap: bool,
    pub align: lumicraft_core::TextAlign,
    /// 文字节点在设计像素下的框宽／框高。
    pub design_width: u32,
    pub design_height: u32,
    /// 目标像素 / 设计像素。
    pub scale: f64,
}

impl GlyphRasterRequest {
    #[must_use]
    pub fn from_text(
        text: &TextContent,
        design_width: u32,
        design_height: u32,
        scale: f64,
    ) -> Self {
        Self {
            lines: text.lines.clone(),
            font_family: text.font_family.clone(),
            font_weight: text.font_weight,
            font_size: text.font_size,
            letter_spacing_permille: text.letter_spacing_permille,
            line_height_permille: text.line_height_permille,
            wrap: text.wrap,
            align: text.align,
            design_width: design_width.max(1),
            design_height: design_height.max(1),
            scale,
        }
    }
}

/// 光栅结果：目标像素尺寸与 8 位覆盖率（行优先，顶行在前）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphRaster {
    pub width: u32,
    pub height: u32,
    pub coverage: Vec<u8>,
}

/// 解析 Core Text 装配器的光栅输出：首行 `LCGLYPH1 <宽> <高>\n` + 宽×高字节。
///
/// # Errors
/// 头部非法、尺寸越界或像素长度不符时返回稳定错误。
pub fn parse_glyph_raster(bytes: &[u8]) -> Result<GlyphRaster, ServiceError> {
    let newline = bytes
        .iter()
        .position(|b| *b == b'\n')
        .ok_or(ServiceError::Fault("layout_glyphs.raster_header"))?;
    let header = std::str::from_utf8(&bytes[..newline])
        .map_err(|_| ServiceError::Fault("layout_glyphs.raster_header"))?;
    let parts: Vec<&str> = header.split(' ').collect();
    if parts.len() != 3 || parts[0] != "LCGLYPH1" {
        return Err(ServiceError::Fault("layout_glyphs.raster_header"));
    }
    let width: u32 = parts[1]
        .parse()
        .map_err(|_| ServiceError::Fault("layout_glyphs.raster_header"))?;
    let height: u32 = parts[2]
        .parse()
        .map_err(|_| ServiceError::Fault("layout_glyphs.raster_header"))?;
    let expected = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| ServiceError::Fault("layout_glyphs.raster_shape"))?;
    if width == 0 || height == 0 || bytes.len() != newline + 1 + expected {
        return Err(ServiceError::Fault("layout_glyphs.raster_shape"));
    }
    Ok(GlyphRaster {
        width,
        height,
        coverage: bytes[newline + 1..].to_vec(),
    })
}

/// 调用 Core Text 辅助程序的光栅模式；`run` 是可注入执行器（测试用假装配器）。
///
/// # Errors
/// 执行失败、输出缺失或格式非法时返回稳定错误。
pub fn rasterize_glyphs<F>(
    binary: &std::path::Path,
    req: &GlyphRasterRequest,
    raster_path: &std::path::Path,
    run: F,
) -> Result<GlyphRaster, ServiceError>
where
    F: FnOnce(&std::path::Path, &[String]) -> Result<(), ServiceError>,
{
    if let Some(parent) = raster_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|_| ServiceError::Fault("layout_glyphs.raster_dir"))?;
    }
    let _ = std::fs::remove_file(raster_path);
    let args = vec![
        "--raster".to_string(),
        raster_path.to_string_lossy().to_string(),
        "--text".to_string(),
        req.lines.join("\n"),
        "--size".to_string(),
        req.font_size.to_string(),
        "--width".to_string(),
        req.design_width.to_string(),
        "--height".to_string(),
        req.design_height.to_string(),
        "--scale".to_string(),
        format!("{:.6}", req.scale),
        "--family".to_string(),
        req.font_family.clone(),
        "--weight".to_string(),
        req.font_weight.to_string(),
        "--align".to_string(),
        req.align.as_str().to_string(),
        "--line-height".to_string(),
        req.line_height_permille.to_string(),
        "--letter-spacing".to_string(),
        req.letter_spacing_permille.to_string(),
        "--wrap".to_string(),
        if req.wrap { "1" } else { "0" }.to_string(),
    ];
    run(binary, &args)?;
    let bytes = std::fs::read(raster_path)
        .map_err(|_| ServiceError::Fault("layout_glyphs.raster_missing"))?;
    parse_glyph_raster(&bytes)
}

/// 解析随包 Core Text 辅助程序：显式注入优先，其次包内资源，开发目录搜索只在显式开发模式开放。
#[must_use]
pub fn resolve_coretext_binary() -> Option<std::path::PathBuf> {
    if let Some(injected) = std::env::var_os("LUMICRAFT_CORETEXT_BIN") {
        let path = std::path::PathBuf::from(injected);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    let mut candidates = Vec::new();
    if let Some(contents) = exe_dir.parent() {
        candidates.push(contents.join("Resources/resources/glyphs"));
        candidates.push(contents.join("Resources/glyphs"));
    }
    candidates.push(exe_dir.join("glyphs"));
    if std::env::var("LUMICRAFT_DEV").as_deref() == Ok("1") {
        let mut dir = exe_dir;
        for _ in 0..6 {
            let Some(parent) = dir.parent() else { break };
            dir = parent;
            candidates.push(dir.join("apps/desktop/bin/glyphs"));
        }
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// 文字样式 → Core Text 装配请求（供桌面命令构造，不在此调用系统）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlyphAssembleRequest {
    pub lines: Vec<String>,
    pub font_family: String,
    pub font_weight: u16,
    pub font_size: u32,
    pub letter_spacing_permille: i32,
    pub line_height_permille: u16,
    pub wrap: bool,
    /// 设计像素可用宽度（换行用）。
    pub max_width: u32,
}

impl GlyphAssembleRequest {
    /// 从 `TextContent` 构造装配请求，保证样式口径与文档一致。
    #[must_use]
    pub fn from_text(text: &TextContent, max_width: u32) -> Self {
        Self {
            lines: text.lines.clone(),
            font_family: text.font_family.clone(),
            font_weight: text.font_weight,
            font_size: text.font_size,
            letter_spacing_permille: text.letter_spacing_permille,
            line_height_permille: text.line_height_permille,
            wrap: text.wrap,
            max_width,
        }
    }
}

/// Core Text 装配器：可注入命令执行器，便于测试与跨平台降级。
#[derive(Debug, Clone)]
pub struct CoreTextAssembler {
    /// 装配器可执行文件路径（产品构建由宿主注入）。
    pub binary: std::path::PathBuf,
}

impl CoreTextAssembler {
    #[must_use]
    pub fn new(binary: std::path::PathBuf) -> Self {
        Self { binary }
    }

    /// 调用 Core Text 装配器，返回统一解析的布局记录。
    ///
    /// `run` 是可注入的执行器：给定二进制、参数列表，返回 stdout 字节。
    /// 测试可注入假执行器，产品注入 `std::process::Command::output`。
    ///
    /// # Errors
    /// 装配器退出码非 0、输出非法或布局记录校验失败时返回稳定错误。
    pub fn assemble<F>(
        &self,
        req: &GlyphAssembleRequest,
        run: F,
    ) -> Result<GlyphLayout, ServiceError>
    where
        F: FnOnce(&std::path::Path, &[String]) -> Result<Vec<u8>, ServiceError>,
    {
        // 多行文字用 \n 连接；Core Text 按 max_width 换行并记录逐行字形。
        let text = req.lines.join("\n");
        let args = vec![
            "--text".to_string(),
            text,
            "--size".to_string(),
            req.font_size.to_string(),
            "--width".to_string(),
            req.max_width.to_string(),
            "--family".to_string(),
            req.font_family.clone(),
        ];
        let stdout = run(&self.binary, &args)?;
        let json =
            String::from_utf8(stdout).map_err(|_| ServiceError::Fault("layout_glyphs.utf8"))?;
        GlyphLayout::from_json(json.trim())
    }

    /// V4-20：产品路径装配（调用真实 Core Text 辅助程序）。
    ///
    /// # Errors
    /// 装配器不可用、退出码非 0 或输出非法时返回稳定错误。
    pub fn assemble_process(
        &self,
        req: &GlyphAssembleRequest,
    ) -> Result<GlyphLayout, ServiceError> {
        self.assemble(req, |binary, args| {
            let output = std::process::Command::new(binary)
                .args(args)
                .output()
                .map_err(|_| ServiceError::Fault("layout_glyphs.spawn"))?;
            if !output.status.success() {
                return Err(ServiceError::Fault("layout_glyphs.assembler_failed"));
            }
            Ok(output.stdout)
        })
    }

    /// V3-27：按目标采样倍率光栅化同一文字样式；复用包内或注入的辅助程序。
    ///
    /// # Errors
    /// 装配器不可用、退出码非 0 或输出格式非法时返回稳定错误。
    pub fn rasterize(
        &self,
        req: &GlyphRasterRequest,
        raster_path: &std::path::Path,
    ) -> Result<GlyphRaster, ServiceError> {
        rasterize_glyphs(&self.binary, req, raster_path, |binary, args| {
            let output = std::process::Command::new(binary)
                .args(args)
                .output()
                .map_err(|_| ServiceError::Fault("layout_glyphs.spawn"))?;
            if !output.status.success() {
                return Err(ServiceError::Fault("layout_glyphs.assembler_failed"));
            }
            Ok(())
        })
    }
}

/// 稳定字形布局身份：同一文字 + 样式 + 宽度得到同一摘要，供预览/出片复用与冻结。
#[must_use]
pub fn layout_identity(req: &GlyphAssembleRequest) -> String {
    let parts = vec![
        req.lines.join("\n"),
        format!("f:{}", req.font_family),
        format!("w:{}", req.font_weight),
        format!("s:{}", req.font_size),
        format!("ls:{}", req.letter_spacing_permille),
        format!("lh:{}", req.line_height_permille),
        format!("wrap:{}", u8::from(req.wrap)),
        format!("max:{}", req.max_width),
    ];
    lumicraft_core::plan::digest(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 探针真实输出（artifacts/v3-23-verification/coretext-layout.json）的关键内容。
    const PROBE_JSON: &str = r#"{
      "text": "ISO 400 · 机身 中文",
      "size": 24,
      "maxWidth": 300,
      "primaryFont": "Helvetica",
      "lineCount": 1,
      "missingGlyphs": 0,
      "lines": [{ "glyphs": [
        { "index": 31, "x": 0.0, "y": 0.0, "font": "Helvetica" },
        { "index": 42, "x": 13.3, "y": 0.0, "font": "Helvetica" },
        { "index": 2193, "x": 120.5, "y": 0.0, "font": "PingFangSC-Regular" }
      ]}]
    }"#;

    #[test]
    fn parses_real_probe_layout() {
        let layout = GlyphLayout::from_json(PROBE_JSON).unwrap();
        assert_eq!(layout.line_count, 1);
        assert_eq!(layout.glyph_count(), 3);
        assert!(!layout.has_missing());
        let fonts = layout.fonts_used();
        assert!(fonts.contains(&"Helvetica".to_string()));
        assert!(
            fonts.contains(&"PingFangSC-Regular".to_string()),
            "中文回退字体被识别"
        );
    }

    #[test]
    fn detects_missing_glyphs() {
        let mut json: serde_json::Value = serde_json::from_str(PROBE_JSON).unwrap();
        json["missingGlyphs"] = serde_json::json!(1);
        let layout = GlyphLayout::from_json(&json.to_string()).unwrap();
        assert!(layout.has_missing());
    }

    #[test]
    fn rejects_inconsistent_line_count() {
        let mut json: serde_json::Value = serde_json::from_str(PROBE_JSON).unwrap();
        json["lineCount"] = serde_json::json!(2);
        assert_eq!(
            GlyphLayout::from_json(&json.to_string())
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_glyphs.line_count"
        );
    }

    #[test]
    fn rejects_non_finite_position() {
        let mut json: serde_json::Value = serde_json::from_str(PROBE_JSON).unwrap();
        json["lines"][0]["glyphs"][0]["x"] = serde_json::Value::Null;
        assert_eq!(
            GlyphLayout::from_json(&json.to_string())
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_glyphs.parse"
        );
    }

    #[test]
    fn assembler_invokes_runner_and_parses_layout() {
        let assembler = CoreTextAssembler::new(std::path::PathBuf::from("/tmp/lc-v323-coretext"));
        let text = TextContent {
            lines: vec!["ISO 400".to_string(), "机身 中文".to_string()],
            ..TextContent::default()
        };
        let req = GlyphAssembleRequest::from_text(&text, 300);
        let mut seen_args: Vec<String> = Vec::new();
        let layout = assembler
            .assemble(&req, |_binary, args| {
                seen_args = args.to_vec();
                Ok(PROBE_JSON.as_bytes().to_vec())
            })
            .unwrap();
        assert_eq!(layout.glyph_count(), 3);
        assert!(seen_args.contains(&"--text".to_string()));
        assert!(seen_args.contains(&"ISO 400\n机身 中文".to_string()));
        assert!(seen_args.contains(&"300".to_string()));
    }

    #[test]
    fn assembler_propagates_runner_failure() {
        let assembler = CoreTextAssembler::new(std::path::PathBuf::from("/tmp/missing"));
        let req = GlyphAssembleRequest::from_text(&TextContent::default(), 300);
        let err = assembler
            .assemble(&req, |_b, _a| Err(ServiceError::Fault("spawn")))
            .unwrap_err();
        assert_eq!(err.stable_code(), "service.fault.spawn");
    }

    #[test]
    fn parses_raster_and_rejects_bad_shape() {
        let mut bytes = b"LCGLYPH1 2 1\n".to_vec();
        bytes.extend_from_slice(&[0, 255]);
        let raster = parse_glyph_raster(&bytes).unwrap();
        assert_eq!((raster.width, raster.height), (2, 1));
        assert_eq!(raster.coverage, vec![0, 255]);
        assert_eq!(
            parse_glyph_raster(b"LCGLYPH1 2 1\n\x01")
                .unwrap_err()
                .stable_code(),
            "service.fault.layout_glyphs.raster_shape"
        );
        assert_eq!(
            parse_glyph_raster(b"BAD\n").unwrap_err().stable_code(),
            "service.fault.layout_glyphs.raster_header"
        );
    }

    #[test]
    fn rasterize_invokes_runner_with_style_args() {
        let dir = std::env::temp_dir().join(format!("lc-v327-glyph-raster-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("text.raster");
        let text = TextContent {
            lines: vec!["标题 Title".to_string()],
            font_family: "system".to_string(),
            font_size: 24,
            align: lumicraft_core::TextAlign::Center,
            ..TextContent::default()
        };
        let req = GlyphRasterRequest::from_text(&text, 120, 48, 2.0);
        let mut seen = Vec::new();
        let raster = rasterize_glyphs(
            std::path::Path::new("/tmp/lc-fake-glyphs"),
            &req,
            &path,
            |_binary, args| {
                seen = args.to_vec();
                let mut bytes = b"LCGLYPH1 2 2\n".to_vec();
                bytes.extend_from_slice(&[1, 2, 3, 4]);
                std::fs::write(&path, bytes).unwrap();
                Ok(())
            },
        )
        .unwrap();
        assert_eq!((raster.width, raster.height), (2, 2));
        assert!(seen.contains(&"--raster".to_string()));
        assert!(seen.windows(2).any(|w| w == ["--scale", "2.000000"]));
        assert!(seen.windows(2).any(|w| w == ["--align", "center"]));
        assert!(seen.windows(2).any(|w| w == ["--text", "标题 Title"]));
        assert!(seen.windows(2).any(|w| w == ["--height", "48"]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn glyph_request_and_identity_are_stable() {
        let text = TextContent::default();
        let req = GlyphAssembleRequest::from_text(&text, 640);
        assert_eq!(req.font_size, text.font_size);
        assert_eq!(layout_identity(&req), layout_identity(&req.clone()));
        let mut different = req.clone();
        different.font_size += 1;
        assert_ne!(layout_identity(&req), layout_identity(&different));
    }
}
