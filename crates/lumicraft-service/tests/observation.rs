//! 观察配方与草稿帧栅栏（任务 2.2 的 W02／W07 服务侧证据）。
//!
//! 「前」、「整图工具视图」和正常编辑是**同一个文档的三种看法**：它们既不写修订、
//! 也不写存档、更不能影响导出（设计 §1／§3）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{CropRect, GradientEnd, LinearGradient, ParamValue, RenderTarget};
use lumicraft_service::archive::Archive;
use lumicraft_service::{
    CommitOutcome, EditorService, ExportSpec, ExportStart, Observation, OutputFormat,
    PreviewDecision, PreviewEvent, SaveState, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-observation-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 240,
        height: 200,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn crop() -> CropRect {
    CropRect {
        x: 6,
        y: 4,
        width: 18,
        height: 12,
    }
}

fn gradient() -> LinearGradient {
    LinearGradient {
        start: GradientEnd { x: 0.0, y: 0.0 },
        end: GradientEnd { x: 40.0, y: 0.0 },
        exposure_ev: 1.0,
    }
}

fn open_edited(dir: &Path) -> (EditorService, PathBuf) {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(40, 24, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                lumicraft_service::EditPatch::Crop(Some(crop())),
                lumicraft_service::EditPatch::Gradient(Some(gradient())),
            ],
        )
        .unwrap();
    let out = service.draft_commit(gesture).unwrap();
    assert!(matches!(out, CommitOutcome::Committed { .. }));
    (service, shot)
}

static REQ_SEQ: AtomicU64 = AtomicU64::new(0);

fn render(service: &EditorService, observation: Observation, target: RenderTarget) -> Vec<u8> {
    // 序号只许前进：每次渲染各取一个，不与栅栏语义纠缠
    let seq = REQ_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let decision = service
        .request_preview_observed(seq, viewport(), target, observation)
        .expect("请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).unwrap();
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_))),
        "同上下文的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels.rgba
}

#[test]
fn before_keeps_composition_and_writes_nothing() {
    let dir = workdir("before");
    let (service, _shot) = open_edited(&dir);
    let doc_before = service.document().unwrap();
    let revision = service.revision().unwrap();
    let depth_before = service.undo_depth();

    let after = render(&service, Observation::After, RenderTarget::Full);
    let before = render(&service, Observation::Before, RenderTarget::Full);
    // 同构图：尺寸一致（裁剪保留），只有画面不同
    let committed = service.committed().unwrap();
    let (cw, ch) = (
        committed.crop.unwrap().width,
        committed.crop.unwrap().height,
    );
    assert_eq!(after.len(), (cw * ch * 4) as usize);
    assert_eq!(
        before.len(),
        (cw * ch * 4) as usize,
        "「前」必须保持同一构图"
    );
    assert_ne!(after, before, "「前」至少要显示默认全局与无局部");

    // 对比不改文档、不改修订、不写存档
    assert_eq!(service.document().unwrap(), doc_before, "对比不得写档");
    assert_eq!(service.revision().unwrap(), revision);
    assert_eq!(
        service.undo_depth(),
        depth_before,
        "对比既不写修订也不产生撤销项"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn compare_freezes_edits_and_resume_restores_them() {
    let dir = workdir("freeze");
    let (service, _shot) = open_edited(&dir);
    // 进入「前」：活跃草稿被取消，编辑被禁
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[lumicraft_service::EditPatch::Crop(Some(CropRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            }))],
        )
        .unwrap();
    let revision = service.revision().unwrap();
    let frozen = service.enter_compare().unwrap();
    assert_eq!(
        frozen.content_key(),
        service.document().unwrap().content_key()
    );
    assert!(
        service.begin_gesture().is_err(),
        "「前」对比下不得开始新手势"
    );
    assert!(service.draft_apply(gesture, &[]).is_err(), "旧令牌一并作废");
    assert_eq!(service.revision().unwrap(), revision, "取消草稿不产生修订");
    // 退出对比后恢复编辑
    service.exit_compare().unwrap();
    let back = service.begin_gesture().unwrap();
    service
        .draft_apply(
            back,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(1.0),
            }],
        )
        .unwrap();
    assert!(matches!(
        service.draft_commit(back).unwrap(),
        CommitOutcome::Committed { .. }
    ));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn crop_tool_view_shows_uncropped_frame_with_effects_applied() {
    let dir = workdir("cropview");
    let (service, _shot) = open_edited(&dir);
    let committed = service.committed().unwrap();
    let source = service.open_info().unwrap().effective_size;
    let after = render(&service, Observation::After, RenderTarget::Full);
    let tool = render(&service, Observation::CropTool, RenderTarget::Full);
    assert_eq!(
        after.len(),
        (committed.crop.unwrap().width * committed.crop.unwrap().height * 4) as usize,
        "正常视图交付裁后画面"
    );
    assert_eq!(
        tool.len(),
        usize::try_from(source.0 * source.1 * 4).unwrap(),
        "整图工具视图交付未裁剪全图"
    );
    // 工具视图仍带全局与局部效果：与"什么效果都没有"的原始像素必然不同
    let plain = {
        let fresh = EditorService::new();
        let shot = dir.join("plain.png");
        std::fs::write(&shot, ramp::ramp_png(40, 24, 255)).unwrap();
        fresh.open(&shot).unwrap();
        let snap = fresh.committed().unwrap();
        assert_eq!(snap.crop, None);
        render(&fresh, Observation::After, RenderTarget::Full)
    };
    assert_ne!(tool, plain, "工具视图必须仍显示当前效果");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn observation_never_changes_export_content() {
    // 在「前」与整图工具视图之间来回切，导出的仍是已确认修订（含裁剪）
    let dir = workdir("export");
    let (service, _shot) = open_edited(&dir);
    let snapshot = service.committed().unwrap();
    render(&service, Observation::Before, RenderTarget::Full);
    render(&service, Observation::CropTool, RenderTarget::Full);
    let out = dir.join("after.png");
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: out.clone(),
        })
        .unwrap()
    else {
        panic!("首个导出必须接纳")
    };
    service.run_export(task.id).unwrap();
    let decoded = image::open(&out).unwrap().to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (crop().width, crop().height),
        "观察配方不得改变成片尺寸"
    );
    // 成片像素与 After 视图逐位一致（同一份成像描述）
    let after = render(&service, Observation::After, RenderTarget::Full);
    let mut worst = 0u8;
    for y in 0..crop().height {
        for x in 0..crop().width {
            let i = usize::try_from((y * crop().width + x) * 4).unwrap();
            let src = decoded.get_pixel(x, y).0;
            for channel in 0..4 {
                worst = worst.max(after[i + channel].abs_diff(src[channel]));
            }
        }
    }
    assert_eq!(worst, 0, "导出的成片必须与 After 视图逐通道一致");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn draft_frames_are_invalidated_by_the_next_state_change() {
    // W07 的服务侧判据：草稿预览的帧在提交／取消之后不得再上画布
    let dir = workdir("stale");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(30, 20, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let gen_at_open = service.render_generation().unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(2.0),
            }],
        )
        .unwrap();
    assert!(
        service.render_generation().unwrap() > gen_at_open,
        "草稿也必须推进渲染代次"
    );
    let draft_ticket = match service
        .request_preview(
            1,
            viewport(),
            RenderTarget::Fit {
                width: 8,
                height: 8,
            },
        )
        .unwrap()
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&draft_ticket).unwrap();
    // 提交后再交回这张草稿帧：身份已不符，必须被丢弃
    service.draft_commit(gesture).unwrap();
    let completion = service.complete_preview(draft_ticket.token, Ok(frame));
    assert!(
        completion
            .events
            .iter()
            .all(|e| !matches!(e, PreviewEvent::FrameAccepted(_))),
        "已提交草稿的旧帧不得再上画布: {:?}",
        completion.events
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cancelled_draft_leaves_no_archive_record() {
    let dir = workdir("cancel");
    let db = dir.join("data");
    std::fs::create_dir_all(&db).unwrap();
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(24, 18, 255)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[lumicraft_service::EditPatch::Crop(Some(CropRect {
                x: 1,
                y: 1,
                width: 12,
                height: 9,
            }))],
        )
        .unwrap();
    service.draft_cancel(gesture).unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    assert_eq!(service.save_state(), SaveState::Saved { revision: 0 });
    service.close_archive().unwrap();
    drop(service);
    assert_eq!(Archive::open(&db).unwrap().record_count().unwrap(), 0);
    std::fs::remove_dir_all(&dir).ok();
}
