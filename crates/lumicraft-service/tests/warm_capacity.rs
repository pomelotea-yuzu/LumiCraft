//! T14：三份 5568×3712 暖图的 Full＋Fit 回收与预算回落。
//!
//! 第一次访问各解码一次；之后再访必须命中或按 LRU／预算重新解码，且不得被正常负载拒绝。
//! 默认 `#[ignore]`：样本在 `datasets/proto-photos/`，不入库。

#![allow(clippy::cast_possible_truncation)]

use std::path::{Path, PathBuf};

use lumicraft_core::RenderTarget;
use lumicraft_service::{EditorService, PreviewDecision, PreviewEvent, ViewportSignature};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 1600,
        height: 1000,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn preview(service: &EditorService, seq: u64, target: RenderTarget) -> (u32, u32) {
    let decision = service
        .request_preview(seq, viewport(), target)
        .unwrap_or_else(|e| panic!("请求应被接纳: {e}"));
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service
        .execute_preview(&task)
        .unwrap_or_else(|e| panic!("执行应成功: {e}"));
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "帧必须被接纳: {:?}",
        completion.events
    );
    (frame.pixels.width, frame.pixels.height)
}

#[test]
#[ignore = "三份 20 MP 暖图：需 datasets/proto-photos"]
fn warm_three_images_full_and_fit_reclaim_without_false_release() {
    let dir = repo_root().join("datasets/proto-photos");
    let images = ["_DSC3073.JPG", "DSC_0055.JPG", "_DSC3505.JPG"].map(|name| dir.join(name));
    for path in &images {
        assert!(path.exists(), "缺少样片 {}", path.display());
    }
    let service = EditorService::new();
    let fit = RenderTarget::Fit {
        width: 1600,
        height: 1000,
    };
    let mut seq = 0u64;
    // 第一轮：三张各一张 Fit（冷解码，缓存开始轮转）
    for path in &images {
        service.open(path).unwrap();
        service.commit().unwrap();
        seq += 1;
        let effective = service.open_info().unwrap().effective_size;
        assert_eq!(
            preview(&service, seq, fit),
            lumicraft_core::target_extent(effective, &fit)
        );
        let budget = service.budget_snapshot();
        assert_eq!(
            budget.work,
            service.cache_stats().bytes,
            "预览结束后不得留临时租约"
        );
    }
    let after_cold = service.cache_stats();
    assert!(after_cold.misses >= 3, "三张冷图必须都解码: {after_cold:?}");
    // 解码相叠（工作图 330,694,656 B + 样本 165,347,328 B）必须被记账
    assert!(
        service.budget_snapshot().peak_work >= 496_041_984,
        "峰值 {} 未覆盖解码相叠",
        service.budget_snapshot().peak_work
    );

    // 第二轮：Full＋Fit 交替，触发驱逐与重解码但不得被预算拒绝
    for path in &images {
        service.open(path).unwrap();
        service.commit().unwrap();
        let effective = service.open_info().unwrap().effective_size;
        seq += 1;
        assert_eq!(
            preview(&service, seq, RenderTarget::Full),
            effective,
            "{} 的 Full 尺寸与 open_info 不符",
            path.display()
        );
        seq += 1;
        assert_eq!(
            preview(&service, seq, fit),
            lumicraft_core::target_extent(effective, &fit)
        );
        let budget = service.budget_snapshot();
        assert_eq!(budget.rejects, 0, "正常负载不得预算拒绝");
        assert_eq!(budget.work, service.cache_stats().bytes);
        assert!(budget.peak_work <= 1_100_000_000);
    }
    let stats = service.cache_stats();
    assert!(stats.evictions > 0, "暖图不得无限驻留: {stats:?}");
    assert!(stats.bytes <= 1_100_000_000);
    assert_eq!(service.budget_snapshot().work, stats.bytes);
    println!("warm capacity: {stats:?}");
}
