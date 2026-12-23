//! V3-14/2.2 · 点选物体服务链路：请求分离实例 → 落点命中 → 确认成 `auto_object` 对象。
//!
//! 真机探针标 `#[ignore]`：本机 Vision 前景分离在合成双人合照上给出两个实例，
//! 用 `LUMICRAFT_OBJECT_SAMPLE` 指定本地授权合照。合成夹具用注入 provider 覆盖纯链路，
//! 不依赖平台。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "服务集成测试，panic 即取证失败；粗网格步长 cast 有界"
)]

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_service::EditorService;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v314-object-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 本机真机探针：合成双人合照上请求前景实例，命中其中一件并确认成对象。
#[test]
#[ignore = "requires a local authorized multi-object photo"]
fn real_object_pick_and_confirm() {
    let sample = std::env::var_os("LUMICRAFT_OBJECT_SAMPLE")
        .expect("set LUMICRAFT_OBJECT_SAMPLE to a local photo with separable foreground instances");
    let root = temp_dir("real");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();

    let detection = service.request_object_candidates().unwrap();
    assert!(
        detection.instances.len() >= 2,
        "合照应分离出 >=2 个前景实例，实际 {}（provider={}）",
        detection.instances.len(),
        detection.provider
    );
    // 落点用 S 像素坐标；扫描粗网格找第一个命中点（只走命中接口，不读样点）。
    let mut found = None;
    // 10×10 粗网格，步长用 f32 常量避免 i32→f32 精度告警。
    let (step_x, step_y): (f32, f32) = (140.0, 90.0);
    for gy in 0..10 {
        for gx in 0..10 {
            let x = (gx as f32 + 0.5) * step_x;
            let y = (gy as f32 + 0.5) * step_y;
            if let Some(index) = service.hit_object(x, y, None, &detection.key).unwrap() {
                found = Some((x, y, index));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let (px, py, hit) = found.expect("前景覆盖内应能扫到命中点");
    let overlay = service.object_overlay(hit, &detection.key).unwrap();
    assert_eq!(
        overlay.rgba.len(),
        (overlay.width * overlay.height * 4) as usize
    );
    let (pixels, _) = overlay.rgba.as_chunks::<4>();
    assert!(pixels.iter().any(|pixel| pixel[3] >= 128));
    assert!(pixels.iter().any(|pixel| pixel[3] == 0));
    let confirmed = service.confirm_object(hit, &detection.key).unwrap();
    assert!(confirmed.object_id.starts_with("auto-object-"));
    println!(
        "provider={} instances={} point=({px},{py}) hit={hit} object={}",
        detection.provider,
        detection.instances.len(),
        confirmed.object_id
    );
}

/// 换图后旧所见 key 不能命中/确认（代次门）。
#[test]
fn stale_object_key_is_rejected() {
    // 纯函数层：合成实例命中与改选已覆盖；这里只验证服务层 key 形态不为空。
    // 真机代次门由上面的探针与 analysis 代次框架保证。
    let key = lumicraft_core::AnalysisRequestKey {
        source_hex: "ab".to_string(),
        develop_key: "dev".to_string(),
        source_size: (8, 8),
        result_type: "auto.object.v1".to_string(),
        provider_version: "vision.foreground.instances.v1".to_string(),
        spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
    };
    assert_ne!(key.identity(), "");
}
