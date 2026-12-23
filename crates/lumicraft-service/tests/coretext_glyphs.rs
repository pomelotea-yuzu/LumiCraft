//! V3-23 · Core Text 字形装配的真机取证（默认 `#[ignore]`）。
//!
//! 探针二进制由仓库 `artifacts/v3-23-verification/probe/coretext_probe.swift` 编译：
//!   swiftc artifacts/v3-23-verification/probe/coretext_probe.swift -o /tmp/lc-v323-coretext
//!   LUMICRAFT_CORETEXT_BIN=/tmp/lc-v323-coretext cargo test -p lumicraft-service \
//!     --test `v323_coretext_glyphs` -- --ignored
//!
//! 验证中英混排统一解析、字体回退与缺字提示、同一文字布局稳定可复现。

use lumicraft_core::TextContent;
use lumicraft_service::{CoreTextAssembler, GlyphAssembleRequest};
use std::path::PathBuf;

fn assembler() -> CoreTextAssembler {
    let path = std::env::var_os("LUMICRAFT_CORETEXT_BIN")
        .map(PathBuf::from)
        .expect("设置 LUMICRAFT_CORETEXT_BIN 指向编译好的探针二进制");
    CoreTextAssembler::new(path)
}

fn run(
    binary: &std::path::Path,
    args: &[String],
) -> Result<Vec<u8>, lumicraft_service::ServiceError> {
    use lumicraft_service::ServiceError;
    let output = std::process::Command::new(binary)
        .args(args)
        .output()
        .map_err(|_| ServiceError::Fault("spawn"))?;
    assert!(
        output.status.success(),
        "装配器失败: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

#[test]
#[ignore = "真机 Core Text 探针，需要 LUMICRAFT_CORETEXT_BIN"]
fn mixed_cjk_ascii_layout_has_no_missing_glyphs_and_reports_fallback() {
    let text = TextContent {
        lines: vec!["ISO 400 · 机身 中文".to_string()],
        font_size: 24,
        ..TextContent::default()
    };
    let req = GlyphAssembleRequest::from_text(&text, 300);
    let layout = assembler().assemble(&req, run).unwrap();
    assert_eq!(layout.line_count, layout.lines.len());
    assert!(layout.glyph_count() > 0, "应有字形输出");
    assert_eq!(layout.missing_glyphs, 0, "中英混排不应缺字");
    let fonts = layout.fonts_used();
    assert!(
        fonts
            .iter()
            .any(|f| f.to_ascii_lowercase().contains("pingfang"))
            || fonts.len() > 1,
        "中文应触发回退字体或至少多种字体参与: {fonts:?}"
    );
}

#[test]
#[ignore = "真机 Core Text 探针，需要 LUMICRAFT_CORETEXT_BIN"]
fn same_request_yields_identical_layout() {
    let text = TextContent {
        lines: vec!["f/2.8  1/250s  ISO 100".to_string()],
        font_size: 20,
        ..TextContent::default()
    };
    let req = GlyphAssembleRequest::from_text(&text, 400);
    let a = assembler().assemble(&req, run).unwrap();
    let b = assembler().assemble(&req, run).unwrap();
    assert_eq!(a, b, "同一文字布局可复现，预览与出片同源");
}

#[test]
#[ignore = "真机 Core Text 探针，需要 LUMICRAFT_CORETEXT_BIN"]
fn long_text_wraps_into_multiple_lines() {
    let text = TextContent {
        lines: vec![
            "这是一段较长的中文拍摄说明文字用于验证自动换行行为是否按可用宽度正确断行".to_string(),
        ],
        font_size: 18,
        ..TextContent::default()
    };
    let req = GlyphAssembleRequest::from_text(&text, 120);
    let layout = assembler().assemble(&req, run).unwrap();
    assert!(
        layout.line_count >= 2,
        "窄宽度应产生多行: {}",
        layout.line_count
    );
    assert_eq!(layout.missing_glyphs, 0);
}
