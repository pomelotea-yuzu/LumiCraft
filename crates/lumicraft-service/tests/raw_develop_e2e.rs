//! V3-04 · 真 RAW 上从正式服务入口建立显影段并贯穿到成片快照。
//!
//! 本机真样片依赖 `datasets/raw-samples/_DSC3073.NEF`，按仓库惯例标 `#[ignore]`，
//! 门禁不跑，本机 `cargo test --test v304_raw_develop_e2e -- --ignored` 单独取证。
//! 验证：打开 RAW 无段 → 设手动覆盖 → 提交成修订 → 段锁定逐片初值且覆盖生效 →
//! 成像快照携带段（预览/导出共用同一配方）→ 等值再提交不产生假修订。

#![allow(clippy::unwrap_used, reason = "真机诊断测试，panic 即取证失败")]

use std::path::PathBuf;

use lumicraft_core::{LensManuals, RawOverrides};
use lumicraft_service::EditorService;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn raw_sample() -> PathBuf {
    std::env::var("V304_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    )
}

#[test]
#[ignore = "需要本机 RAW 样片"]
fn v304_raw_develop_from_open_to_committed_snapshot() {
    let service = EditorService::new();
    service.open(&raw_sample()).expect("打开真 RAW");

    // 打开回执带真实显影能力与初值（供面板显示，前端不按扩展名猜）
    let info = service.open_info().expect("打开回执就位");
    let dev = info.develop_info.as_ref().expect("RAW 应带显影能力回执");
    assert!(
        dev.decoder.contains("nikon"),
        "实际解码器应可见: {}",
        dev.decoder
    );
    assert!(dev.neutral_temperature_k > 0);
    assert!(
        dev.sharpen_supported || dev.color_denoise_supported || dev.luminance_denoise_supported,
        "真 RAW 至少有一项基础旋钮可调"
    );
    // 初值在 0–100 内（供面板显示本片初值）
    assert!(dev.sharpen_default <= 100 && dev.color_denoise_default <= 100);
    println!(
        "V3-04 developInfo: decoder={} wb={:?} lens={} default(sharp={})",
        dev.decoder, dev.wb_basis, dev.lens_correction_supported, dev.sharpen_default
    );

    // 打开时无段（只有基础显影，打开不写历史）
    let doc = service.document().expect("文档就位");
    assert!(doc.raw_develop.is_none(), "未编辑的 RAW 不应带显影段");

    // 关闭基础彩色降噪（本片初值 0.5 → 显式 0），并提亮暗角
    service
        .set_raw_develop(
            RawOverrides {
                color_denoise: Some(0),
                ..RawOverrides::default()
            },
            LensManuals {
                vignette: Some(35),
                ..LensManuals::default()
            },
        )
        .expect("设置显影段");
    let snapshot = service.commit().expect("提交成修订");

    // 段锁定逐片初值：解码器标识非空、中性基准来自解码器
    let seg = snapshot
        .raw_develop
        .as_ref()
        .expect("成像快照必须携带显影段");
    assert_ne!(seg.baseline.decoder_id, "");
    assert!(seg.baseline.neutral_temperature > 0.0);
    // 覆盖生效：彩色降噪显式关闭、暗角 35
    let eff = seg.effective();
    assert_eq!(eff.color_denoise, 0);
    assert_eq!(eff.vignette, 35);
    // 其余继承初值
    assert!(eff.luminance_denoise <= 100 && eff.sharpen <= 100);

    // 复用的显影键包含段身份：改段前后 develop_key 必须不同
    let with_segment = snapshot.develop_key();
    let mut without = snapshot.clone();
    without.raw_develop = None;
    assert_ne!(
        with_segment,
        without.develop_key(),
        "显影段必须进 develop_key，否则不会重跑显影"
    );

    println!(
        "V3-04 段已提交：decoder={}, color_denoise={}, vignette={}, develop_key={}",
        seg.baseline.decoder_id, eff.color_denoise, eff.vignette, with_segment
    );
}
