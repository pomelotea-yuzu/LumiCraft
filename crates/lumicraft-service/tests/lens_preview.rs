//! C21-01 · 确认深度后冷开，正式预览必须带同一份深度附件执行。
//! 回归：预览票曾只把 auto/lens 挂进 gate 内部副本，执行端缺 lens 重编出
//! 不同计划报 service.stale.plan（真 GUI 冷开黑屏）。

#![allow(unsafe_code, clippy::unwrap_used, clippy::cast_possible_truncation)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::RenderTarget;
use lumicraft_service::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{
    EditorService, Observation, PreviewDecision, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-c21probe-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn source(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(64, 48, |x, _y| {
        let v = if x % 2 == 0 { 230u8 } else { 25u8 };
        image::Rgba([v, v, v, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticDepth;

impl DepthProvider for SyntheticDepth {
    fn version(&self) -> String {
        "synthetic.depth.preview.r1".into()
    }

    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.3f32; count];
        let rect = lumicraft_core::CoverageRect {
            x0: 0,
            y0: 0,
            x1: DEPTH_W,
            y1: DEPTH_H,
        };
        for y in 100..300usize {
            for x in 160..360usize {
                depth[y * DEPTH_W as usize + x] = 0.8;
            }
        }
        Ok(RawDepth {
            depth,
            valid: vec![true; count],
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.3,
            p98: 0.8,
        })
    }
}

fn service(root: &Path, with_provider: bool) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    if !img.exists() {
        source(&img);
    }
    s.open_group(&[img]).unwrap();
    if with_provider {
        s.set_depth_provider_for_test(Arc::new(SyntheticDepth))
            .unwrap();
    }
    s
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 32,
        height: 24,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

#[test]
fn cold_reopen_with_confirmed_lens_previews() {
    let root = dir("cold");
    let s = service(&root, true);
    let req = s.request_depth().unwrap();
    assert_eq!(req.reason, "");
    s.confirm_depth(0.5, 0.5, 50, false).unwrap();
    assert!(s.document().unwrap().lens_blur.is_some());
    s.close_archive().unwrap();

    let reopened = service(&root, false);
    assert!(reopened.document().unwrap().lens_blur.is_some());
    let published = reopened.publish_viewport(1, viewport()).unwrap();
    let decision = reopened
        .request_preview_published(
            1,
            published,
            RenderTarget::Fit {
                width: 64,
                height: 48,
            },
            Observation::After,
        )
        .expect("preview request accepted");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    match reopened.execute_preview(&task) {
        Ok(_) => println!("preview ok"),
        Err(error) => panic!("preview failed: {error:?}"),
    }
}

/// C33 T07 · 生效散景的准确 Fit 预览必须经统一散景生产者（核心求值见证 >=1），
/// 不得被形变 Fit／块快路绕过。见证只在测试线程显式开启，不影响产品路径。
#[test]
fn c33_confirmed_lens_fit_preview_uses_shared_producer() {
    let root = dir("c33-fit");
    let s = service(&root, true);
    let _req = s.request_depth().unwrap();
    s.confirm_depth(0.5, 0.5, 50, false).unwrap();
    let published = s.publish_viewport(1, viewport()).unwrap();
    let decision = s
        .request_preview_published(
            1,
            published,
            RenderTarget::Fit {
                width: 64,
                height: 48,
            },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    lumicraft_core::lens_metrics_enable();
    lumicraft_core::lens_metrics_reset();
    s.execute_preview(&task)
        .expect("fit preview with lens must succeed");
    let m = lumicraft_core::lens_metrics_snapshot();
    lumicraft_core::lens_metrics_disable();
    assert!(
        m.core_evaluations >= 1,
        "lens+Fit 必须走统一散景生产者，核心求值见证={m:?}"
    );
    assert_eq!(m.full_recompute, 0, "准确预览不得走逐带完整重算回退");
}
