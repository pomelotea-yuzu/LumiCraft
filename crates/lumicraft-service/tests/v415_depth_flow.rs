//! V4-15/3 · 景深估计按编辑绑定、用途与请求代次隔离：
//! 迟到取消不清新候选、在途取消后不发布、取消景深不影响局部深度、换片/改版后旧结果与旧错误不出现。
#![allow(
    clippy::unwrap_used,
    clippy::field_reassign_with_default,
    clippy::type_complexity,
    clippy::too_many_lines
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    BrushStroke, CorrectionKind, CoverageMode, CoverageRect, DepthOfFieldItem, DepthSource,
    DofCorrection, GradientEnd, LensBlurSlot, ParamValue, PhotoBlurSegment, RenderTarget,
};
use lumicraft_service::depth::{DEPTH_H, DEPTH_W, DepthProvider, RawDepth};
use lumicraft_service::error::ServiceError;
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{
    EditPatch, EditorService, Observation, PhotoBlurAdoptRequest, PhotoBlurCandidateUpdate,
    PreviewDecision, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v415-depth-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn write_png(path: &PathBuf, seed: u8) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        let v = x
            .wrapping_mul(3)
            .wrapping_add(y.wrapping_mul(5))
            .wrapping_add(u32::from(seed));
        image::Rgba([(v % 251) as u8, ((v * 2) % 251) as u8, 120, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
    entered: AtomicUsize,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            open: Mutex::new(false),
            cv: Condvar::new(),
            entered: AtomicUsize::new(0),
        })
    }

    fn enter_and_wait(&self) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.cv.wait(open).unwrap();
        }
    }

    fn release(&self) {
        let mut open = self.open.lock().unwrap();
        *open = true;
        self.cv.notify_all();
    }
}

#[derive(Debug)]
struct SyntheticProvider {
    calls: Arc<AtomicUsize>,
    fail: Arc<Mutex<Option<&'static str>>>,
    gate: Option<Arc<Gate>>,
}

impl DepthProvider for SyntheticProvider {
    fn version(&self) -> String {
        "synthetic.depth.v415".to_string()
    }

    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, ServiceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            gate.enter_and_wait();
        }
        if let Some(code) = *self.fail.lock().unwrap() {
            return Err(ServiceError::Fault(code));
        }
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.5f32; count];
        let mut valid = vec![false; count];
        for y in 0..DEPTH_H as usize {
            for x in 0..DEPTH_W as usize {
                let i = y * DEPTH_W as usize + x;
                // 左侧三分之一视为无有效深度（铺边/无数据），其余有效且分前后景。
                valid[i] = x >= DEPTH_W as usize / 3;
                depth[i] = if x < DEPTH_W as usize / 3 { 0.15 } else { 0.85 };
            }
        }
        Ok(RawDepth {
            depth,
            valid,
            width: DEPTH_W,
            height: DEPTH_H,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: DEPTH_W,
                y1: DEPTH_H,
            },
            p02: 0.15,
            p98: 0.85,
        })
    }
}

fn setup(
    tag: &str,
    gate: Option<Arc<Gate>>,
) -> (
    Arc<EditorService>,
    PathBuf,
    Arc<AtomicUsize>,
    Arc<Mutex<Option<&'static str>>>,
) {
    let d = dir(tag);
    let src = d.join("source.png");
    write_png(&src, 3);
    let service = EditorService::new();
    service.attach_archive(&d.join("workspace")).unwrap();
    service.open(&src).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(Mutex::new(None));
    service
        .set_depth_provider_for_test(Arc::new(SyntheticProvider {
            calls: calls.clone(),
            fail: fail.clone(),
            gate,
        }))
        .unwrap();
    (Arc::new(service), d, calls, fail)
}

#[test]
fn late_cancel_does_not_clear_newer_candidate() {
    let (service, _d, _calls, _fail) = setup("late-cancel", None);
    let first = service.request_photo_blur_depth().unwrap();
    assert_eq!(first.status, "ready");
    assert!(first.request_id > 0);
    let second = service.request_photo_blur_depth().unwrap();
    assert_eq!(second.status, "ready");
    assert!(second.request_id > first.request_id);
    // 迟到取消：只结算原代次，不能清掉更新的候选。
    assert!(
        !service
            .cancel_photo_blur_depth(Some(first.request_id))
            .unwrap()
    );
    assert!(
        service
            .cancel_photo_blur_depth(Some(second.request_id))
            .unwrap()
    );
    // 重复取消同一代次不再生效。
    assert!(
        !service
            .cancel_photo_blur_depth(Some(second.request_id))
            .unwrap()
    );
    // 取消后可重新请求并获得新代次。
    let third = service.request_photo_blur_depth().unwrap();
    assert_eq!(third.status, "ready");
    assert!(third.request_id > second.request_id);
}

#[test]
fn in_flight_cancel_does_not_publish() {
    let gate = Gate::new();
    let (service, _d, _calls, _fail) = setup("in-flight", Some(gate.clone()));
    let worker_service = Arc::clone(&service);
    let handle = std::thread::spawn(move || worker_service.request_photo_blur_depth().unwrap());
    while gate.entered.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    // 在途期间取消当前代次：返回后不得发布候选。
    assert!(service.cancel_photo_blur_depth(None).unwrap());
    gate.release();
    let outcome = handle.join().unwrap();
    assert_eq!(outcome.status, "cancelled", "在途取消后不得发布");
    assert_eq!(outcome.reason, "cancelled");
    // 取消后可以立即发起新请求并拿到新代次。
    let next = service.request_photo_blur_depth().unwrap();
    assert_eq!(next.status, "ready");
    assert!(next.request_id > outcome.request_id);
}

#[test]
fn cancelling_dof_leaves_depth_band_candidate_usable() {
    let (service, _d, _calls, _fail) = setup("purpose", None);
    let band = service.request_depth_band().unwrap();
    assert_eq!(band.status, "ready");
    let sampled = service.sample_depth_point(0.6, 0.5, &band.key).unwrap();
    assert!(
        (sampled - 0.85).abs() < 1e-4,
        "band 取样来自合成深度: {sampled}"
    );
    // 取消景深用途（当前没有景深代次）不得影响局部深度候选。
    assert!(
        !service
            .cancel_photo_blur_depth(Some(band.request_id))
            .unwrap()
    );
    assert_eq!(
        service.sample_depth_point(0.6, 0.5, &band.key).unwrap(),
        sampled
    );
    // 景深请求后取消景深：局部深度可继续独立请求。
    let dof = service.request_photo_blur_depth().unwrap();
    assert_eq!(dof.status, "ready");
    assert!(
        service
            .cancel_photo_blur_depth(Some(dof.request_id))
            .unwrap()
    );
    let band2 = service.request_depth_band().unwrap();
    assert_eq!(band2.status, "ready");
    assert!(band2.request_id > band.request_id);
}

#[test]
fn stale_or_failed_results_do_not_leak_across_activation_and_edits() {
    // 1) 失败结果只在当前代次回报；改版后重试得到新代次结果。
    let (service, _d, _calls, fail) = setup("fail-retry", None);
    *fail.lock().unwrap() = Some("depth.no_result");
    let failed = service.request_photo_blur_depth().unwrap();
    assert_eq!(failed.status, "failed");
    assert!(
        failed.reason.ends_with("depth.no_result"),
        "reason={}",
        failed.reason
    );
    *fail.lock().unwrap() = None;
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let retried = service.request_photo_blur_depth().unwrap();
    assert_eq!(retried.status, "ready");
    assert!(retried.request_id > failed.request_id);

    // 2) 在途时改版：返回 stale，不发布旧结果。
    let gate = Gate::new();
    let (service2, d2, _c2, _fail2) = setup("stale-gate", Some(gate.clone()));
    let worker = Arc::clone(&service2);
    let handle = std::thread::spawn(move || worker.request_photo_blur_depth().unwrap());
    while gate.entered.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    service2
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service2.commit().unwrap();
    gate.release();
    let outcome = handle.join().unwrap();
    assert_eq!(outcome.status, "stale", "改版后旧结果不得出现");

    // 3) 换片：旧激活的结果/错误不出现，新照片可立即估计。
    let other = d2.join("other.png");
    write_png(&other, 9);
    service2.open(&other).unwrap();
    let fresh = service2.request_photo_blur_depth().unwrap();
    assert_eq!(fresh.status, "ready");
    assert!(fresh.request_id > outcome.request_id);
}

#[test]
fn candidate_preview_adopt_is_one_step_and_idempotent() {
    let (service, _d, _calls, _fail) = setup("candidate-adopt", None);
    service.commit().unwrap();
    let revision0 = service.revision().unwrap();
    let ready = service.request_photo_blur_depth().unwrap();
    assert_eq!(ready.status, "ready");
    let mut base = PhotoBlurSegment {
        version: 2,
        depth: Some(DepthOfFieldItem::manual_initial()),
        motion: None,
    };
    {
        let dof = base.depth.as_mut().unwrap();
        dof.enabled = true;
        // 人工修正、手工范围与保护：重估后采用必须原样保留。
        dof.corrections.push(DofCorrection {
            kind: CorrectionKind::Clear,
            stroke: Some(BrushStroke {
                erase: false,
                radius: 6.0,
                feather: 0.4,
                paths: vec![vec![GradientEnd { x: 16.0, y: 16.0 }]],
            }),
            coverage: None,
        });
        dof.range.mode = CoverageMode::Local;
        dof.protection.mode = CoverageMode::Local;
    }
    let ack = service
        .update_photo_blur_candidate(&PhotoBlurCandidateUpdate {
            activation: None,
            request_id: ready.request_id,
            segment: base.clone(),
            focus_x: Some(0.5),
            focus_y: Some(0.5),
        })
        .unwrap();
    assert_eq!(ack.generation, 1);
    assert!(ack.focus_depth > 0.8);

    // 无效落点：保留上次焦点并明确报错。
    let invalid = service
        .update_photo_blur_candidate(&PhotoBlurCandidateUpdate {
            activation: None,
            request_id: ready.request_id,
            segment: base.clone(),
            focus_x: Some(0.05),
            focus_y: Some(0.5),
        })
        .unwrap_err();
    assert!(
        invalid.stable_code().contains("depth.focus_invalid"),
        "code={}",
        invalid.stable_code()
    );

    // 候选预览：正式配方 + 临时深度附件，不写编辑、不进历史。
    let viewport = ViewportSignature {
        width: 240,
        height: 200,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    };
    let published = service.publish_viewport(1, viewport).unwrap();
    let decision = service
        .request_preview_published_scoped_candidate(
            1,
            published,
            RenderTarget::Fit {
                width: 240,
                height: 200,
            },
            Observation::After,
            None,
            true,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    assert!(
        task.photo_blur_depth.is_some(),
        "候选预览随票携带临时深度附件"
    );
    let frame = service.execute_preview(&task).expect("候选预览应成功");
    assert!(frame.pixels.width > 0);
    assert_eq!(service.revision().unwrap(), revision0, "候选预览不写编辑");

    // 错误帧凭据被拒：plan / seq / revision 任一不符都不能采用。
    let wrong_plan = service
        .adopt_photo_blur_candidate(PhotoBlurAdoptRequest {
            activation: None,
            request_id: ready.request_id,
            generation: ack.generation,
            frame_plan_id: "wrong-plan".into(),
            frame_seq: frame.seq,
            frame_revision: revision0,
            frame_edit_generation: None,
        })
        .unwrap_err();
    assert!(wrong_plan.stable_code().contains("blur.adopt_frame"));
    let wrong_rev = service
        .adopt_photo_blur_candidate(PhotoBlurAdoptRequest {
            activation: None,
            request_id: ready.request_id,
            generation: ack.generation,
            frame_plan_id: frame.plan_id.clone(),
            frame_seq: frame.seq,
            frame_revision: revision0 + 5,
            frame_edit_generation: None,
        })
        .unwrap_err();
    assert!(wrong_rev.stable_code().contains("blur.adopt_frame"));

    // 正确凭据采用：一次事务写入深度对象与段（一步历史）。
    let adopt_request = PhotoBlurAdoptRequest {
        activation: None,
        request_id: ready.request_id,
        generation: ack.generation,
        frame_plan_id: frame.plan_id.clone(),
        frame_seq: frame.seq,
        frame_revision: revision0,
        frame_edit_generation: None,
    };
    let settled = service
        .adopt_photo_blur_candidate(adopt_request.clone())
        .unwrap();
    assert_eq!(settled.status, "confirmed");
    assert_eq!(settled.revision, revision0 + 1);
    let doc = service.document().unwrap();
    let dof = doc.photo_blur.as_ref().unwrap().depth.as_ref().unwrap();
    assert_eq!(dof.source, DepthSource::Auto);
    assert!(dof.depth_ref.is_some());
    assert_eq!(dof.focus_x, 0.5);
    assert_eq!(dof.focus_y, 0.5);
    assert_eq!(dof.corrections.len(), 1, "采用保留人工修正");
    assert_eq!(dof.corrections[0].kind, CorrectionKind::Clear);
    assert_eq!(dof.range.mode, CoverageMode::Local, "采用保留作用范围");
    assert_eq!(dof.protection.mode, CoverageMode::Local, "采用保留清晰保护");
    assert!(service.undo_depth() >= 1, "采用一步可撤销");

    // 提交成功丢回执：重复采用/按原事务查询返回同一结算，历史仍只一步。
    let again = service
        .adopt_photo_blur_candidate(adopt_request.clone())
        .unwrap();
    assert_eq!(again.revision, settled.revision);
    assert_eq!(again.object_id, settled.object_id);
    assert_eq!(service.revision().unwrap(), revision0 + 1);
    let queried = service
        .query_photo_blur_adopt(None, ready.request_id, ack.generation, &frame.plan_id)
        .expect("按原事务可查回已写结果");
    assert_eq!(queried.revision, settled.revision);
    assert_eq!(queried.object_id, settled.object_id);

    // 撤销回到原修订与原解释，重做找回采用后的景深。
    let before_undo = service.undo_depth();
    let undone = service.undo().unwrap();
    assert!(undone.document.photo_blur.is_none());
    assert_eq!(service.undo_depth(), before_undo - 1);
    let redone = service.redo().unwrap();
    assert!(redone.document.photo_blur.is_some());
    assert_eq!(
        redone.document.photo_blur.unwrap().depth.unwrap().source,
        DepthSource::Auto
    );

    // V4-15/5：停用模型后仍可在已采用对象上离线换焦（只读 v2 栅格 + 普通编辑事务）。
    service
        .set_depth_provider_for_test(Arc::new(SyntheticProvider {
            calls: Arc::new(AtomicUsize::new(0)),
            fail: Arc::new(Mutex::new(Some("depth.provider_unavailable"))),
            gate: None,
        }))
        .unwrap();
    let adopted_focus = service
        .document()
        .unwrap()
        .photo_blur
        .unwrap()
        .depth
        .unwrap()
        .focus_x;
    let refocused = service.refocus_photo_blur(0.6, 0.5).unwrap();
    assert!(refocused.changed);
    let dof = service
        .document()
        .unwrap()
        .photo_blur
        .unwrap()
        .depth
        .unwrap();
    assert_eq!(dof.focus_x, 0.6);
    assert_eq!(dof.focus_y, 0.5);
    assert!(dof.focus_depth > 0.8, "合法焦点采到近处深度");
    // 无效落点：保留上次合法焦点并明确报错。
    let invalid_focus = service.refocus_photo_blur(0.05, 0.5).unwrap_err();
    assert!(invalid_focus.stable_code().contains("depth.focus_invalid"));
    let dof = service
        .document()
        .unwrap()
        .photo_blur
        .unwrap()
        .depth
        .unwrap();
    assert_eq!(dof.focus_x, 0.6, "无效落点保留上次焦点");
    assert_ne!(adopted_focus, 0.6);

    // V4-15/12：离线重开（清模型、重接档库）仍可读取已采用 v2 对象并换焦。
    let _ = service.flush_saves(Duration::from_secs(5));
    let variant = service.variant_info().expect("采用后有当前版本身份");
    service.close_archive().unwrap();
    let workspace = _d.join("workspace");
    let source_path = _d.join("source.png");
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened
        .open_recent_variant(
            &source_path,
            &variant.variant_id,
            Some(&variant.revision_token),
            None,
        )
        .unwrap();
    reopened
        .set_depth_provider_for_test(Arc::new(SyntheticProvider {
            calls: Arc::new(AtomicUsize::new(0)),
            fail: Arc::new(Mutex::new(Some("depth.provider_unavailable"))),
            gate: None,
        }))
        .unwrap();
    let doc = reopened.document().unwrap();
    let dof = doc
        .photo_blur
        .as_ref()
        .and_then(|seg| seg.depth.as_ref())
        .expect("重开后保留已采用自动景深");
    assert_eq!(dof.source, DepthSource::Auto);
    assert_eq!(dof.focus_x, 0.6);
    assert!(dof.corrections.len() == 1, "重开后保留人工修正与范围/保护");
    assert!(
        reopened.photo_blur_depth_overlay().unwrap().is_some(),
        "重开后可从 v2 深度对象读回清晰区间覆盖"
    );
    let refocused_again = reopened.refocus_photo_blur(0.5, 0.5).unwrap();
    assert!(refocused_again.changed, "重开后离线换焦可用（无需模型）");
}

fn lens_slot() -> LensBlurSlot {
    let mut slot = LensBlurSlot::initial();
    slot.object_id = "lens-old".into();
    slot.enabled = true;
    slot.strength_percent = 50;
    slot
}

fn manual_segment(version: u32) -> PhotoBlurSegment {
    let mut seg = PhotoBlurSegment {
        version,
        depth: Some(DepthOfFieldItem::manual_initial()),
        motion: None,
    };
    let dof = seg.depth.as_mut().unwrap();
    dof.enabled = true;
    dof.corrections.push(DofCorrection {
        kind: CorrectionKind::Foreground,
        stroke: Some(BrushStroke {
            erase: false,
            radius: 6.0,
            feather: 0.4,
            paths: vec![vec![GradientEnd { x: 24.0, y: 24.0 }]],
        }),
        coverage: None,
    });
    seg
}

#[test]
fn corrected_manual_dof_adopts_and_replaces_old_lens_only_when_explicit() {
    let (service, _d, _calls, _fail) = setup("lens-compat", None);
    service.commit().unwrap();
    // 旧镜头虚化槽 + 历史 v1 手工景深共存（历史组合）。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(token, &[EditPatch::LensBlur(Some(lens_slot()))])
        .unwrap();
    service.draft_commit(token).unwrap();
    let mut legacy = manual_segment(1);
    legacy.motion = Some(lumicraft_core::MotionBlurItem::initial());
    legacy.motion.as_mut().unwrap().enabled = true;
    legacy.motion.as_mut().unwrap().length = 200;
    service.set_photo_blur(Some(legacy.clone())).unwrap();
    let doc = service.document().unwrap();
    assert!(
        doc.lens_blur
            .as_ref()
            .is_some_and(LensBlurSlot::is_effective),
        "v1 历史组合保留旧槽"
    );

    // 仅确认拖影变更（段升到 v2，景深手工项内容不变）：保留旧散景 → 拖影，手工段待采用。
    let mut motion_only = legacy.clone();
    motion_only.version = 2;
    motion_only.motion.as_mut().unwrap().length = 350;
    service.set_photo_blur(Some(motion_only)).unwrap();
    let doc = service.document().unwrap();
    assert!(
        doc.lens_blur
            .as_ref()
            .is_some_and(LensBlurSlot::is_effective),
        "只改拖影不替换旧槽"
    );
    assert_eq!(
        doc.photo_blur
            .as_ref()
            .unwrap()
            .depth
            .as_ref()
            .unwrap()
            .corrections
            .len(),
        1,
        "历史手工段保留为待采用"
    );

    // 仅开启空手工范围：保留旧虚化。
    let mut empty_manual = doc.photo_blur.clone().unwrap();
    let dof = empty_manual.depth.as_mut().unwrap();
    dof.corrections.clear();
    dof.range.mode = CoverageMode::Local;
    service.set_photo_blur(Some(empty_manual)).unwrap();
    assert!(
        service
            .document()
            .unwrap()
            .lens_blur
            .as_ref()
            .is_some_and(LensBlurSlot::is_effective),
        "空手工范围不替换旧槽"
    );

    // 明确采用有效的手工景深（改动景深内容）：替换旧槽并保留拖影，可撤销。
    let mut adopt = manual_segment(2);
    adopt.motion = Some(lumicraft_core::MotionBlurItem::initial());
    adopt.motion.as_mut().unwrap().enabled = true;
    adopt.motion.as_mut().unwrap().length = 350;
    service.set_photo_blur(Some(adopt)).unwrap();
    let doc = service.document().unwrap();
    assert!(
        doc.lens_blur
            .as_ref()
            .is_none_or(|slot| !slot.is_effective()),
        "采用有效新版手工景深后替换旧槽"
    );
    assert_eq!(
        doc.photo_blur
            .as_ref()
            .unwrap()
            .motion
            .as_ref()
            .unwrap()
            .length,
        350
    );
    assert_eq!(
        doc.photo_blur
            .as_ref()
            .unwrap()
            .depth
            .as_ref()
            .unwrap()
            .corrections
            .len(),
        1
    );
    let undone = service.undo().unwrap();
    assert!(
        undone
            .document
            .lens_blur
            .as_ref()
            .is_some_and(LensBlurSlot::is_effective),
        "撤销回到旧槽"
    );
}
