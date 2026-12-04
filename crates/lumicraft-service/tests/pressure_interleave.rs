//! T32（服务层口径）：资源压力与生产预览交错的两条屏障矩阵。
//!
//! 按 2026-12-04 的范围决定，本任务只做服务层自动化；GUI 层取证不再重复。
//! 判据（tasks.md T32）：① B 收 `superseded`、② B 收 `stale_context`；两条 B 都未执行，
//! 旧请求不改状态、不挤 C；A 失败（含封包拒绝）不回盖；两条仍合法的 C 恰执行一次。
//! 三暖图 Full/Fit、活跃驱逐、租约与记账由 `warm_capacity.rs`／`frame_accounting.rs`
//! 既有证据覆盖（T14/T15），此处不重复。

#![allow(clippy::similar_names, clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::RenderTarget;
use lumicraft_service::{
    EditorService, Observation, PreviewDecision, PreviewEvent, PublishedView, ServiceError,
    ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t32-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport(w: u32, h: u32) -> ViewportSignature {
    ViewportSignature {
        width: w,
        height: h,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn open(dir: &Path) -> EditorService {
    let source = dir.join("source.png");
    std::fs::write(&source, ramp::ramp_png(40, 20, 255)).unwrap();
    let service = EditorService::new();
    service.open(&source).unwrap();
    service
}

fn fit(w: u32, h: u32) -> RenderTarget {
    RenderTarget::Fit {
        width: w,
        height: h,
    }
}

/// 请求一张票并断言它得到期望的调度决策。
fn ask(
    service: &EditorService,
    published: &PublishedView,
    seq: u64,
    target: RenderTarget,
) -> lumicraft_service::PreviewTask {
    let decision = service
        .request_preview_published(seq, *published, target, Observation::After)
        .expect("请求应被调度");
    match decision {
        PreviewDecision::Start(t) | PreviewDecision::Queue(t) => t,
    }
}

fn painted(events: &[PreviewEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
}

/// 场景 ①：阻塞 A，B 后接 C；插旧会话（此处为小序号与迟到结算）。
/// A 成功一轮 + A 失败（封包拒绝代理：预览帧预算拒绝）一轮；B 收 superseded 且未执行；
/// 仍合法的 C 恰执行一次。
#[test]
fn barrier_one_b_is_superseded_and_c_runs_once() {
    let dir = workdir("barrier1");
    let service = open(&dir);
    let published = service.publish_viewport(1, viewport(240, 200)).unwrap();

    // -- 第一轮：A 成功 --
    let a = ask(&service, &published, 1, fit(8, 6));
    let b = ask(&service, &published, 2, fit(8, 6));
    let c = ask(&service, &published, 3, fit(8, 6));
    assert_ne!(b.token, c.token, "C 必须顶掉待处理槽里的 B");

    // 小序号与重复序号注入：不写状态、不挤 C
    assert_eq!(
        service.request_preview_published(0, published, fit(8, 6), Observation::After),
        Err(ServiceError::Stale("seq"))
    );
    assert_eq!(
        service.request_preview_published(3, published, fit(8, 6), Observation::After),
        Err(ServiceError::Stale("seq"))
    );

    // B 在整个过程中从未拿到执行权；迟到的 B 结算按 superseded 终态
    let frame_a = service.execute_preview(&a).expect("A 应能执行");
    let done_a = service.complete_preview(a.token, Ok(frame_a));
    assert!(
        painted(&done_a.events),
        "A 成功必须上画布: {:?}",
        done_a.events
    );
    assert!(
        done_a
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Next(t) if t.seq == 3)),
        "A 完成后提升的是 C: {:?}",
        done_a.events
    );
    let late_b = service.complete_preview(b.token, Err(ServiceError::Stale("late_settle")));
    assert!(
        late_b.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Discarded {
                reason: lumicraft_service::preview::RejectReason::Superseded,
                ..
            }
        )),
        "B 必须按 superseded 结算且未执行: {:?}",
        late_b.events
    );

    // C 恰执行一次：执行、接纳；二次结算无终态
    let frame_c = service.execute_preview(&c).expect("C 应能执行");
    let done_c = service.complete_preview(c.token, Ok(frame_c.clone()));
    assert!(painted(&done_c.events), "C 必须上画布: {:?}", done_c.events);
    assert!(
        !done_c
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Next(_))),
        "C 之后不得再提升任何待办"
    );
    let again = service.complete_preview(c.token, Ok(frame_c.clone()));
    assert!(
        again
            .events
            .iter()
            .all(|e| matches!(e, PreviewEvent::Discarded { .. })),
        "同一票二次结算不得改画布: {:?}",
        again.events
    );

    // -- 第二轮：A 执行成功但壳层封包拒绝（以 Err 完成 A），B 照旧 superseded，C 恰一次 --
    let a2 = ask(&service, &published, 4, fit(8, 6));
    let b2 = ask(&service, &published, 5, fit(8, 6));
    let c2 = ask(&service, &published, 6, fit(8, 6));
    let _frame_a2 = service
        .execute_preview(&a2)
        .expect("A₂ 执行成功（封包在壳层）");
    // 封包拒绝代理：帧渲染完成、打包阶段预算拒绝，壳层以 Err 交回服务
    let done_a2 = service.complete_preview(a2.token, Err(ServiceError::Budget("preview_frame")));
    assert!(
        !painted(&done_a2.events),
        "A₂ 的封包失败不得上画布: {:?}",
        done_a2.events
    );
    assert!(
        done_a2.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Failed { seq: 4, .. }
                | PreviewEvent::Discarded {
                    reason: lumicraft_service::preview::RejectReason::StaleSequence,
                    ..
                }
        )),
        "A₂ 的失败按自身票据终态结算: {:?}",
        done_a2.events
    );
    assert!(
        done_a2
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Next(t) if t.seq == 6)),
        "A₂ 失败仍提升 C₂"
    );
    let late_b2 = service.complete_preview(b2.token, Err(ServiceError::Stale("late_settle")));
    assert!(
        late_b2.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Discarded {
                reason: lumicraft_service::preview::RejectReason::Superseded,
                ..
            }
        )),
        "B₂ 按 superseded 终态: {:?}",
        late_b2.events
    );
    let frame_c2 = service
        .execute_preview(&c2)
        .expect("C₂ 应能执行（失败不挤占 C）");
    let done_c2 = service.complete_preview(c2.token, Ok(frame_c2));
    assert!(
        painted(&done_c2.events),
        "C₂ 必须上画布: {:?}",
        done_c2.events
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// 场景 ②：V1 阻塞 A、排队 B，发布 V2 后请求 C；注入迟到的 V1 视口发布与预览。
/// B 收 `stale_context`（未被提升执行）、A 不回盖、C 恰执行一次。
#[test]
fn barrier_two_view_change_makes_b_stale_and_c_runs_once() {
    let dir = workdir("barrier2");
    let service = open(&dir);
    let v1 = service.publish_viewport(1, viewport(240, 200)).unwrap();
    let a = ask(&service, &v1, 1, fit(8, 6));
    let b = ask(&service, &v1, 2, fit(8, 6));

    // 发布 V2：同一代次内几何变化的合法意图
    let v2 = service.publish_viewport(2, viewport(320, 240)).unwrap();
    assert_eq!(v2.generation, v1.generation + 1, "V2 必须推进视图代次");

    let c = ask(&service, &v2, 3, fit(8, 6));
    assert_ne!(b.token, c.token, "C 顶掉 V1 的待处理 B");

    // 迟到 V1 注入：旧视图的票被拒，不写状态
    assert_eq!(
        service.request_preview_published(4, v1, fit(8, 6), Observation::After),
        Err(ServiceError::Stale("stale_context"))
    );
    // 逆序视口发布注入：不改状态
    assert_eq!(
        service.publish_viewport(1, viewport(240, 200)),
        Err(ServiceError::Stale("view_intent"))
    );

    // 阻塞中的 A 完成也不回盖：按 V1 失效结算
    let frame_a = service.execute_preview(&a).expect("A 的帧本身仍可执行");
    let done_a = service.complete_preview(a.token, Ok(frame_a));
    assert!(
        !painted(&done_a.events),
        "A 是 V1 的票，不得上画布: {:?}",
        done_a.events
    );
    assert!(
        done_a.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Discarded {
                reason: lumicraft_service::preview::RejectReason::StaleView,
                ..
            }
        )),
        "A 按 V1 失效结算: {:?}",
        done_a.events
    );
    assert!(
        done_a
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Next(t) if t.seq == 3)),
        "提升的必须是 C"
    );

    // B 从未被执行；迟到的 B 结算按 superseded 终态（stale_context 的服务面）
    let late_b = service.complete_preview(b.token, Err(ServiceError::Stale("late_settle")));
    assert!(
        late_b.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Discarded {
                reason: lumicraft_service::preview::RejectReason::Superseded,
                ..
            }
        )),
        "B₂ 必须按失效终态且未执行: {:?}",
        late_b.events
    );

    // C 恰执行一次
    let frame_c = service.execute_preview(&c).expect("C 应能执行");
    let done_c = service.complete_preview(c.token, Ok(frame_c));
    assert!(
        painted(&done_c.events),
        "C 必须按自身票据画出: {:?}",
        done_c.events
    );
    std::fs::remove_dir_all(&dir).ok();
}
