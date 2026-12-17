//! V3-09 T2：显影预设夹具的端到端读入与转换。
//! 从仓库最小复现夹具读入，验证文件级归属判定与字段级转换报告分离。

use lumicraft_io::develop_preset::{PresetError, parse_preset};
use lumicraft_service::preset_convert::{Compatibility, convert};

fn fixture(name: &str) -> Vec<u8> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/develop-presets/"
    );
    std::fs::read(format!("{path}{name}")).unwrap_or_else(|e| panic!("读取夹具 {name} 失败: {e}"))
}

#[test]
fn xmp_preset_imports_direct_approximate_and_unsupported_fields() {
    let parsed = parse_preset(&fixture("warm-develop.xmp"), "warm-develop.xmp").unwrap();
    assert_eq!(parsed.process_version.as_deref(), Some("11"));
    let converted = convert(&parsed);
    assert!(converted.has_usable());
    let exposure = converted
        .reports
        .iter()
        .find(|r| r.source_key == "Exposure2012")
        .unwrap();
    assert_eq!(exposure.compatibility, Compatibility::Direct);
    assert!(exposure.selected_by_default);
    assert_eq!(exposure.target_key.as_deref(), Some("exposure.ev"));
    let contrast = converted
        .reports
        .iter()
        .find(|r| r.source_key == "Contrast2012")
        .unwrap();
    assert_eq!(contrast.compatibility, Compatibility::Approximate);
    assert!(!contrast.selected_by_default);
    let profile = converted
        .reports
        .iter()
        .find(|r| r.source_key == "CameraProfile")
        .unwrap();
    assert_eq!(profile.compatibility, Compatibility::Unsupported);
    // 直接补丁只含曝光；完整补丁含三项可用字段。
    assert_eq!(converted.direct_patch.entries.len(), 1);
    assert_eq!(converted.full_patch.entries.len(), 3);
}

#[test]
fn lrtemplate_preset_imports_same_field_shape() {
    let parsed = parse_preset(
        &fixture("warm-develop.lrtemplate"),
        "warm-develop.lrtemplate",
    )
    .unwrap();
    assert_eq!(parsed.title, "Warm Look");
    let converted = convert(&parsed);
    assert_eq!(converted.full_patch.entries.len(), 3);
    assert_eq!(converted.rule_version, 1);
}

#[test]
fn per_photo_xmp_rejected_at_file_level() {
    // 文件级归属判定：即便含相同显影字段，逐片 XMP 整份拒绝。
    let result = parse_preset(&fixture("per-photo.xmp"), "per-photo.xmp");
    assert_eq!(result.err(), Some(PresetError::PerPhotoBinding));
}

#[test]
fn missing_process_version_allows_only_bilateral_fields() {
    let parsed = parse_preset(&fixture("no-version.xmp"), "no-version.xmp").unwrap();
    assert!(parsed.process_version.is_none());
    let converted = convert(&parsed);
    let vibrance = converted
        .reports
        .iter()
        .find(|r| r.source_key == "Vibrance")
        .unwrap();
    assert_eq!(vibrance.compatibility, Compatibility::Approximate);
    for key in ["Exposure2012", "Contrast2012"] {
        let row = converted
            .reports
            .iter()
            .find(|r| r.source_key == key)
            .unwrap();
        assert_eq!(row.compatibility, Compatibility::Unsupported);
        assert_eq!(row.reason, Some("convert.process_version_unknown"));
    }
}
