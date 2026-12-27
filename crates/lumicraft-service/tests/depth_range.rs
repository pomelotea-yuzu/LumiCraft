//! V3-14 任务 2.4：相对深度区间确认成自动选区覆盖对象（`auto_depth`）。
//!
//! 用合成深度栅格（近 0.8 / 远 0.3）验证：区间软过渡、远近方向、近常量拒绝、
//! 带外/无效域恒零、区间规则不改镜头虚化；无需真机 Core ML。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::implicit_clone,
    clippy::semicolon_if_nothing_returned,
    reason = "服务集成测试，panic 即取证失败；合成夹具为小整数"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{AutoSelectKind, CoverageRect, DepthBandRule, RangeKind};
use lumicraft_service::EditorService;
use lumicraft_service::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use lumicraft_service::error::ServiceError;
use lumicraft_service::person::ProxyImage;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lc-v314-depth-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn source(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(16, 12, |x, y| {
        image::Rgba([40 + x as u8 * 12, 50 + y as u8 * 14, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SynthDepth {
    flat: bool,
}

impl DepthProvider for SynthDepth {
    fn version(&self) -> String {
        "synthetic.depth.range.r1".into()
    }

    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let depth = if self.flat {
            vec![0.5f32; count]
        } else {
            // 左半远 0.3、右半近 0.8，跨度足够区分远近。
            let mut values = vec![0.3f32; count];
            for y in 0..DEPTH_H as usize {
                for x in (DEPTH_W / 2) as usize..DEPTH_W as usize {
                    values[y * DEPTH_W as usize + x] = 0.8;
                }
            }
            values
        };
        Ok(RawDepth {
            depth,
            valid: vec![true; count],
            width: DEPTH_W,
            height: DEPTH_H,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: DEPTH_W,
                y1: DEPTH_H,
            },
            p02: 0.3,
            p98: 0.8,
        })
    }
}

fn service(root: &Path, flat: bool) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    source(&img);
    s.open_group(&[img]).unwrap();
    s.set_depth_provider_for_test(Arc::new(SynthDepth { flat }))
        .unwrap();
    s
}

fn near_rule() -> DepthBandRule {
    // 只取近处：区间 [0.7, 0.9]，软过渡 0.05。
    DepthBandRule {
        low: 0.7,
        high: 0.9,
        soft_low: 0.05,
        soft_high: 0.05,
    }
}

#[test]
fn depth_range_confirm_produces_auto_depth_object() {
    let root = dir("confirm");
    let service = service(&root, false);
    let req = service.request_depth_band().unwrap();
    assert_eq!(req.reason, "", "深度估计应成功");
    assert!((req.p98 - req.p02).abs() > 0.4, "应有可区分的远近跨度");

    let lens_before = service.document().unwrap().lens_blur.clone();
    let confirm = service
        .confirm_depth_range_candidate(near_rule(), Some(&req.key))
        .unwrap();
    assert!(confirm.object_id.starts_with("auto-depth-"));

    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&confirm.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.reference.kind,
        RangeKind::Auto(AutoSelectKind::Depth)
    );
    assert_eq!(stored.samples.len(), (DEPTH_W * DEPTH_H) as usize);
    // 左半远（0.3）权重 0，右半近（0.8）在区间内权重 1。
    assert!(
        stored.samples[..100].iter().all(|&v| v <= 1e-6),
        "远处应被排除"
    );
    assert!(
        stored.samples[stored.samples.len() - 100..]
            .iter()
            .all(|&v| (v - 1.0).abs() < 1e-6),
        "近处应满权重"
    );
    assert!(stored.binding().is_ok(), "对象应能绑定求值");
    // 区间规则不改镜头虚化段。
    assert_eq!(service.document().unwrap().lens_blur, lens_before);
}

#[test]
fn far_rule_selects_opposite_side() {
    let root = dir("far");
    let service = service(&root, false);
    let req = service.request_depth_band().unwrap();
    let far_rule = DepthBandRule {
        low: 0.2,
        high: 0.4,
        soft_low: 0.05,
        soft_high: 0.05,
    };
    let confirm = service
        .confirm_depth_range_candidate(far_rule, Some(&req.key))
        .unwrap();
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&confirm.object_id)
        .unwrap()
        .unwrap();
    assert!(
        stored.samples[..100]
            .iter()
            .all(|&v| (v - 1.0).abs() < 1e-6),
        "远规则应选中远处"
    );
    assert!(
        stored.samples[stored.samples.len() - 100..]
            .iter()
            .all(|&v| v <= 1e-6),
        "远规则应排除近处"
    );
}

#[test]
fn near_constant_depth_is_rejected() {
    let root = dir("flat");
    let service = service(&root, true);
    let req = service.request_depth_band().unwrap();
    assert_eq!(req.reason, "", "供应者返回了常量栅格，估计本身成功");
    let err = service
        .confirm_depth_range_candidate(near_rule(), Some(&req.key))
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Fault("depth_range.flat")),
        "近常量输入须拒绝: {err:?}"
    );
}

#[test]
fn bad_rule_and_stale_seen_are_rejected() {
    let root = dir("guard");
    let service = service(&root, false);
    let req = service.request_depth_band().unwrap();
    // 端点跨度不足的规则无效。
    let bad = DepthBandRule {
        low: 0.5,
        high: 0.505,
        soft_low: 0.01,
        soft_high: 0.01,
    };
    assert!(matches!(
        service.confirm_depth_range_candidate(bad, Some(&req.key)),
        Err(ServiceError::Fault("depth_range.bad_rule"))
    ));
    // 所见不符须拒绝。
    assert!(matches!(
        service.confirm_depth_range_candidate(near_rule(), Some("wrong-seen")),
        Err(ServiceError::Stale(_))
    ));
    // 确认即消费：重复使用同一候选须拒绝。
    service
        .confirm_depth_range_candidate(near_rule(), Some(&req.key))
        .unwrap();
    assert!(matches!(
        service.confirm_depth_range_candidate(near_rule(), Some(&req.key)),
        Err(ServiceError::Stale(_))
    ));
}
