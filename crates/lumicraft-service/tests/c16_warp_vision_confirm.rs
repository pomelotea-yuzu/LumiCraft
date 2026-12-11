//! C16 · 真实 Vision 供应者 + 服务层完整确认闭环（本机样片，不入仓）。
//!
//! 区分「服务层 confirm 失败」与「GUI 前端未派发」：用真实照片源和真实
//! VisionWarpProvider 走 person→候选→confirm→preview，断言档库 document 带 warp。
//! 用 `LUMICRAFT_C16_WAIST_SAMPLE` 指定授权照片并以 `-- --ignored --nocapture` 单跑；
//! 默认仓库门禁不依赖私有输入。人物覆盖仍是夹具，不代签归属或 GUI 画质。

#![allow(
    clippy::unwrap_used,
    clippy::assertions_on_constants,
    clippy::assert_is_empty,
    clippy::doc_markdown,
    clippy::match_wildcard_for_single_variants
)]

use std::sync::Arc;

use lumicraft_core::{CoverageRect, RenderTarget};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::preview::{PreviewDecision, ViewportSignature};
use lumicraft_service::warp_analysis::{VisionWarpProvider, vision_available};
use lumicraft_service::{EditorService, ServiceError};

#[derive(Debug)]
struct WholePerson;
impl PersonProvider for WholePerson {
    fn version(&self) -> String {
        "vision-confirm-person".to_string()
    }
    fn segment(&self, proxy: &ProxyImage, _max: u32) -> Result<Vec<RawCandidate>, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(vec![RawCandidate {
            instance: 1,
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![1.0; count],
            fraction: 1.0,
        }])
    }
}

#[test]
#[ignore = "本机 macOS Vision + LUMICRAFT_C16_WAIST_SAMPLE 指定的授权原片"]
fn real_vision_candidate_confirms_and_travels_with_preview() {
    assert!(vision_available(), "本机 Vision 不可用");
    let root = std::env::temp_dir().join(format!("lc-c16-vision-confirm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let source = std::path::PathBuf::from(
        std::env::var_os("LUMICRAFT_C16_WAIST_SAMPLE").expect("指定本次授权样片"),
    );

    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(WholePerson))
        .unwrap();
    service.set_warp_provider_for_test(Arc::new(VisionWarpProvider));

    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let detection = service.request_warp_candidates().unwrap();
    eprintln!(
        "candidates={} anchors={} reason={}",
        detection.candidates.len(),
        detection.candidates.first().map_or(0, |c| c.anchors.len()),
        detection.reason,
    );
    assert_eq!(
        detection.candidates.len(),
        1,
        "真实 Vision 应给唯一形变候选"
    );

    let mut controls = [0.0f64; 5];
    controls[4] = 40.0; // 腰身宽非零，确保形变实际生效
    let confirmed = service.confirm_warp(true, controls, Vec::new()).unwrap();
    assert!(
        confirmed.document.warp.is_some(),
        "确认后 document 必须带 warp 槽"
    );
    assert!(confirmed.object_id.starts_with("warp-"));
    eprintln!(
        "confirmed revision={} object={}",
        confirmed.revision, confirmed.object_id
    );

    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let reopened = service.document().unwrap();
    assert!(reopened.warp.is_some(), "重读 document 必须保留 warp");

    // 确认后续改：滑杆 controls 与手动笔迹都走 apply_warp_slot 手势事务。
    let mut slot = reopened.warp.clone().unwrap();
    // 只改有可信锚点的部位（腰身正例确定有 waist anchor）；无锚点部位非零会被
    // WarpObject::compile 正确拒绝，不能用来测「正常提交落档」。
    slot.controls[4] = 60.0; // 腰身宽正向
    slot.strokes.push(lumicraft_core::LiquifyStroke {
        radius: 24.0,
        strength: 0.5,
        points: vec![
            lumicraft_core::Point { x: 300.0, y: 400.0 },
            lumicraft_core::Point { x: 330.0, y: 440.0 },
        ],
    });
    let edited = service.apply_warp_slot(slot).unwrap();
    let after_edit = service.document().unwrap();
    let ws = after_edit.warp.as_ref().unwrap();
    assert_eq!(ws.controls[4], 60.0, "腰身宽改动必须落档");
    assert_eq!(ws.strokes.len(), 1, "手推笔迹必须落档");
    eprintln!(
        "apply_warp_slot committed rev={} controls={:?} strokes={}",
        edited.revision(),
        ws.controls,
        ws.strokes.len()
    );

    // 形变预览票必须携带形变附件。预览在「仅确认、编辑值中性」时验证；
    // 编辑后的笔迹需满足 WarpObject 的 Lipschitz/边界约束才能预览，构造的测试笔迹
    // 不代表用户真实手势，这里不拿它走预览。实际执行在真实大图上可能触发分配前预算
    // 硬拒绝（C16-05 / C25 D4 合规语义，额度边界归 C23）。
    let mut preview_slot = service.document().unwrap().warp.clone().unwrap();
    preview_slot.strokes.clear(); // 去掉构造笔迹，只留合法腰身控制值
    let _ = service.apply_warp_slot(preview_slot).unwrap();
    let vp = ViewportSignature {
        width: 96,
        height: 64,
        pan_x: 0,
        pan_y: 0,
        dpr_milli: 1000,
    };
    let task = match service.request_preview(1, vp, RenderTarget::Full).unwrap() {
        PreviewDecision::Start(t) => t,
        other => panic!("unexpected preview decision {other:?}"),
    };
    assert!(task.warp.is_some(), "预览票必须带形变附件");
    match service.execute_preview(&task) {
        Ok(frame) => {
            eprintln!(
                "real vision warp preview executed OK, plan={}",
                frame.plan_id
            );
        }
        Err(ServiceError::BudgetOverLimit(kind)) => {
            eprintln!(
                "real vision warp preview refused before allocation: {kind} (C23 budget boundary)"
            );
        }
        Err(other) => panic!("unexpected preview execution error: {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&root);
}
