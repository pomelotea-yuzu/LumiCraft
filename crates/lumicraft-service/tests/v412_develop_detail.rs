//! V4-12/3–5 · 逐片显影摘要与镜头依据的真样片核对。
//!
//! 依赖本机 RAW 样片，按仓库惯例标 `#[ignore]`：
//! `cargo test -p lumicraft-service --test v412_develop_detail -- --ignored --nocapture`

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, reason = "真机诊断测试，panic 即取证失败")]

use std::path::{Path, PathBuf};

use lumicraft_core::{LensCorrectionState, WhiteBalanceBasis};
use lumicraft_service::EditorService;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

#[test]
#[ignore = "需要本机 RAW 样片（datasets/raw-samples/*）"]
fn develop_summary_fields_match_verified_sample_evidence() {
    for name in ["_DSC3073.NEF", "飞飞海南酒吧内景.DNG"] {
        let path = repo_root().join("datasets/raw-samples").join(name);
        let service = EditorService::new();
        service.open(&path).expect("打开真 RAW");
        let info = service.open_info().unwrap();
        let dev = info.develop_info.expect("RAW 应带显影能力回执");
        println!(
            "{name}: decoder={} wb={:?} temp={}K camera={:?} lens={:?} shooting={:?} basis={:?} lens_supported={} highlight_default={}",
            dev.decoder,
            dev.wb_basis,
            dev.neutral_temperature_k,
            dev.camera,
            dev.lens_model,
            dev.shooting,
            dev.lens_correction_state,
            dev.lens_correction_supported,
            dev.highlight_recovery_default,
        );
        // 这两张样片均无有效拍摄白点记录（无 DNG AsShotWhiteXY），只能按估算值开场。
        assert_eq!(
            dev.wb_basis,
            WhiteBalanceBasis::Estimated,
            "{name} 白平衡依据"
        );
        assert!(
            dev.decoder.contains("nikon") || dev.decoder.contains("raw-image"),
            "{name} 技术解码器标识应可见: {}",
            dev.decoder
        );
        assert!(dev.neutral_temperature_k > 0);
        assert!(dev.camera.is_some(), "{name} 应读到机身信息");
        // V4-12：Apple 能力位只证实开关是否受支持；不能据此推断独立/联动/已处理。
        assert_eq!(
            dev.lens_correction_state,
            LensCorrectionState::Unknown,
            "{name}"
        );
        assert!(!dev.lateral_ca_supported, "当前无独立横向色差算子");
        assert!(
            dev.shooting.exposure_time.is_some()
                || dev.shooting.f_number.is_some()
                || dev.shooting.iso.is_some()
                || dev.shooting.focal_length.is_some(),
            "{name} 应读到至少一项拍摄数据"
        );
    }
}
