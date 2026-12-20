#![allow(clippy::cast_possible_truncation)]

//! T14：9000×5000 RGBA16 冷解码的方向、地标与解码样本租约。
//!
//! 普通图解码在转换期同时持有存储方向 RGBA16（8 B／像素）与唯一方向后浮点图
//! （16 B／像素），9000×5000 合计 1,080,000,000 B；样本释放后缓存只保留浮点图。
//! 夹具在 `artifacts/c05-fixtures/`，默认 `#[ignore]`。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lumicraft_core::{PixelRegion, RenderTarget};
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, PreviewDecision, PreviewEvent,
    ServiceError, ViewportSignature,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).expect("读夹具");
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn landmark_pixels(service: &EditorService, seq: u64, region: PixelRegion) -> lumicraft_io::Srgb8 {
    let decision = service
        .request_preview(seq, viewport(), RenderTarget::Region(region))
        .unwrap_or_else(|e| panic!("请求 {region:?} 应被接纳: {e}"));
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service
        .execute_preview(&task)
        .unwrap_or_else(|e| panic!("执行 {region:?} 应成功: {e}"));
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "{region:?} 的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels
}

fn check_landmarks(service: &EditorService, landmarks: &serde_json::Value, tag: &str) {
    let mut seq = 0u64;
    for landmark in landmarks.as_array().expect("landmarks") {
        seq += 1;
        let rect = landmark["rect"].as_array().expect("rect");
        let region = PixelRegion {
            x: u32::try_from(rect[0].as_u64().unwrap()).unwrap(),
            y: u32::try_from(rect[1].as_u64().unwrap()).unwrap(),
            width: u32::try_from(rect[2].as_u64().unwrap()).unwrap(),
            height: u32::try_from(rect[3].as_u64().unwrap()).unwrap(),
        };
        let expected: Vec<u8> = landmark["rgba8"]
            .as_array()
            .expect("rgba8")
            .iter()
            .map(|v| u8::try_from(v.as_u64().unwrap()).unwrap())
            .collect();
        let frame = landmark_pixels(service, seq, region);
        assert_eq!((frame.width, frame.height), (region.width, region.height));
        // 地标是实心块：检查中心像素与四角，避免只对一处采样
        let points = [
            (0u32, 0u32),
            (region.width - 1, 0),
            (0, region.height - 1),
            (region.width / 2, region.height / 2),
        ];
        for (px, py) in points {
            let index = ((py * region.width + px) * 4) as usize;
            assert_eq!(
                &frame.rgba[index..index + 4],
                expected.as_slice(),
                "{tag} {} 在 ({px},{py}) 不符",
                landmark["id"].as_str().unwrap_or("?")
            );
        }
    }
}

fn open_cold(service: &EditorService, path: &Path) {
    match service.open(path) {
        Ok(_) => {}
        Err(e) => panic!("打开 {} 失败: {e}", path.display()),
    }
}

#[test]
#[ignore = "9000×5000 冷解码：需 artifacts/c05-fixtures 夹具"]
fn cold_9000x5000_decodes_once_with_sample_lease_overlap() {
    let root = repo_root();
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("fixtures/expected/c05_fixture_manifest.json"))
            .expect("读清单"),
    )
    .expect("解析清单");
    let dir = root.join("artifacts/c05-fixtures");
    for key in ["cold_o1", "cold_o6"] {
        let fixture = &manifest["fixtures"][key];
        let name = fixture["file"].as_str().expect("file");
        let path = dir.join(name);
        assert_eq!(
            sha256_of(&path),
            fixture["sha256"].as_str().expect("sha256"),
            "{key} 夹具摘要不符"
        );
        let service = EditorService::new();
        open_cold(&service, &path);
        service.commit().unwrap();
        let info = service.open_info().expect("open info");
        assert_eq!(
            info.effective_size,
            (9000, 5000),
            "{key} 校正后尺寸必须一致"
        );
        check_landmarks(&service, &fixture["landmarks"], key);

        // 转换期样本+浮点图相叠 1.08 GB；样本释放后只留唯一浮点图
        let budget = service.budget_snapshot();
        assert_eq!(
            budget.work, 720_000_000,
            "{key} 样本租约必须已归还，只剩浮点图"
        );
        assert!(
            budget.peak_work >= 1_080_000_000,
            "{key} 峰值 {} 未覆盖样本与浮点图相叠",
            budget.peak_work
        );
        assert!(
            budget.peak_work <= 1_100_000_000,
            "{key} 峰值 {} 超出 Work 上限",
            budget.peak_work
        );
        assert_eq!(budget.rejects, 0, "{key} 正常冷解码不得被预算拒绝");
        let cache = service.cache_stats();
        assert_eq!(cache.bytes, 720_000_000, "{key} 缓存驻留必须等于浮点图");

        check_cold_exports(&service, fixture, key, &path);
    }
}

fn check_cold_exports(
    service: &EditorService,
    fixture: &serde_json::Value,
    key: &str,
    path: &Path,
) {
    for format in [OutputFormat::Png, OutputFormat::Jpeg] {
        let ext = match format {
            OutputFormat::Png => "png",
            OutputFormat::Jpeg => "jpg",
            other => panic!("旧回归只覆盖 PNG/JPEG: {other:?}"),
        };
        let target = repo_root()
            .join("artifacts/c05-verification")
            .join(format!("t14-cold-{key}.{ext}"));
        let _ = std::fs::remove_file(&target);
        let start = service
            .submit_export(ExportSpec {
                snapshot: service.committed().unwrap(),
                format,
                target: target.clone(),
                encode: None,
            })
            .unwrap();
        let ExportStart::Accepted(task) = start else {
            panic!("首个导出必须接纳");
        };
        let started = std::time::Instant::now();
        let result = service.run_export(task.id).unwrap();
        println!(
            "{key} {ext} 成片 {} B, {:?}",
            result.bytes,
            started.elapsed()
        );
        let decoded = image::open(&target).unwrap().to_rgba8();
        assert_eq!((decoded.width(), decoded.height()), (9000, 5000));
        for landmark in fixture["landmarks"].as_array().unwrap() {
            let rect = landmark["rect"].as_array().unwrap();
            let (x, y) = (
                u32::try_from(rect[0].as_u64().unwrap()).unwrap() + 8,
                u32::try_from(rect[1].as_u64().unwrap()).unwrap() + 8,
            );
            let expected: Vec<u8> = landmark["rgba8"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| u8::try_from(v.as_u64().unwrap()).unwrap())
                .collect();
            let got = decoded.get_pixel(x, y).0;
            match format {
                // PNG 无损：逐字节等于清单地标
                OutputFormat::Png => assert_eq!(
                    got,
                    [expected[0], expected[1], expected[2], expected[3]],
                    "{key} PNG 地标 {} 不符",
                    landmark["id"].as_str().unwrap_or("?")
                ),
                // JPEG 固定质量：按线性白展平后的颜色核对（容差 ±12）
                OutputFormat::Jpeg => {
                    let working: Vec<f64> = landmark["working_rgba"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_f64().unwrap())
                        .collect();
                    let alpha = working[3].clamp(0.0, 1.0);
                    for channel in 0..3 {
                        let linear = working[channel] * alpha + (1.0 - alpha);
                        let encoded = if linear <= 0.003_130_8 {
                            12.92 * linear
                        } else {
                            1.055 * linear.powf(1.0 / 2.4) - 0.055
                        };
                        let want = (encoded.clamp(0.0, 1.0) * 255.0).round() as i32;
                        let delta = i32::from(got[channel]) - want;
                        assert!(
                            delta.abs() <= 12,
                            "{key} JPEG 地标 {} ch{channel} 偏 {delta}（期望 {want}）",
                            landmark["id"].as_str().unwrap_or("?")
                        );
                    }
                }
                other => panic!("旧回归只覆盖 PNG/JPEG: {other:?}"),
            }
        }
        if matches!(format, OutputFormat::Jpeg) {
            let bytes = std::fs::read(&target).unwrap();
            assert!(
                bytes.windows(11).any(|w| w == b"ICC_PROFILE"),
                "APP2 ICC 缺失"
            );
        }
        // 原片摘要不变
        assert_eq!(sha256_of(path), fixture["sha256"].as_str().unwrap());
    }
}

#[test]
#[ignore = "9000×5000 冷解码：需 artifacts/c05-fixtures 夹具"]
fn small_work_budget_rejects_before_decode_allocation() {
    let root = repo_root();
    let path = root.join("artifacts/c05-fixtures/c05_cold_9000x5000_o1.png");
    assert!(path.exists(), "缺少夹具 {}", path.display());
    let config = lumicraft_service::budget::BudgetConfig {
        max_work_bytes: 1_000_000_000,
        ..lumicraft_service::budget::BudgetConfig::default()
    };
    let service =
        EditorService::with_config(config, lumicraft_service::faults::FaultInjector::none());
    service.open(&path).unwrap();
    service.commit().unwrap();
    let decision = service
        .request_preview(
            1,
            viewport(),
            RenderTarget::Region(PixelRegion {
                x: 0,
                y: 0,
                width: 64,
                height: 64,
            }),
        )
        .expect("请求登记不分配");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let error = service
        .execute_preview(&task)
        .expect_err("相叠超限必须提前拒绝");
    assert_eq!(error, ServiceError::Budget("work"));
    let budget = service.budget_snapshot();
    assert_eq!(budget.work, 0, "拒绝后不得留占用");
    assert_eq!(
        budget.peak_work, 360_000_000,
        "只发生了样本租约，浮点图租约在分配前被拒"
    );
    assert!(budget.rejects > 0, "拒绝要留计数");
    assert_eq!(service.cache_stats().bytes, 0, "拒绝不得写入缓存");
}
