//! C08 T08/T09：修补点的服务级链路——确认后进文档、预览里瑕疵被抹掉、
//! 「前」对比不含修补效果，导出的 PNG 与预览一致。
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "夹具坐标远小于 2^24，u32→f32 精确"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::document::GradientEnd;
use lumicraft_core::{RenderTarget, RepairSpot};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    PreviewTask, ServiceError, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// 夹具尺寸与暗点位置。
const WIDTH: u32 = 40;
const HEIGHT: u32 = 24;
const DOT_X: u32 = 10;
const DOT_Y: u32 = 10;
const DOT_SIDE: u32 = 3;

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c08-repair-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 40,
        height: 24,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    }
}

/// 打开带暗点的夹具并提交一版基线。
fn open(dir: &Path) -> EditorService {
    let shot = dir.join("dot.png");
    std::fs::write(&shot, ramp::dot_png(WIDTH, HEIGHT, DOT_X, DOT_Y, DOT_SIDE)).unwrap();
    let service = EditorService::with_config(BudgetConfig::default(), FaultInjector::none());
    service.open(&shot).unwrap();
    service.commit().unwrap();
    service
}

/// 要一张 1:1 的预览票并执行它，返回帧。
fn preview(
    service: &EditorService,
    seq: u64,
    observation: Observation,
) -> lumicraft_service::PreviewFrame {
    let published = service.publish_viewport(seq, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            seq,
            published,
            RenderTarget::Fit {
                width: WIDTH,
                height: HEIGHT,
            },
            observation,
        )
        .expect("预览请求应被接纳");
    let task: PreviewTask = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).expect("预览应可执行")
}

/// 帧里某点的红通道。
fn red_at(frame: &lumicraft_service::PreviewFrame, x: u32, y: u32) -> u8 {
    let index = ((y * frame.pixels.width + x) * 4) as usize;
    frame.pixels.rgba[index]
}

/// 在暗点上落一个修补点并确认。
fn add_spot(service: &EditorService) {
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::RepairSpot(RepairSpot {
                id: 1,
                // 像素中心口径：暗点中心像素是 (DOT_X, DOT_Y)
                center: GradientEnd {
                    x: DOT_X as f32 + 0.5,
                    y: DOT_Y as f32 + 0.5,
                },
                radius: 6,
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
}

/// 确认修补点后，暗点应在预览里被抹掉；「前」对比必须还原成原来的暗点。
#[test]
fn a_confirmed_spot_removes_the_defect_and_the_before_view_keeps_it() {
    let dir = workdir("flow");
    let service = open(&dir);

    let plain = preview(&service, 1, Observation::After);
    let before_dot = red_at(&plain, DOT_X, DOT_Y);
    assert!(
        before_dot < 60,
        "夹具的暗点本来就该是暗的，实得 {before_dot}"
    );

    add_spot(&service);
    let repaired = preview(&service, 2, Observation::After);
    let after_dot = red_at(&repaired, DOT_X, DOT_Y);
    assert!(
        after_dot > before_dot + 30,
        "修补后暗点应被邻近背景取代：{before_dot} → {after_dot}"
    );

    // 「前」保留确认构图与取景，但没有修补效果：暗点回来。
    let front = preview(&service, 3, Observation::Before);
    let front_dot = red_at(&front, DOT_X, DOT_Y);
    assert_eq!(
        front_dot, before_dot,
        "「前」不得带修补效果：{front_dot} vs {before_dot}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// 导出的 PNG 与预览走同一份成像计划：暗点同样被抹掉。
#[test]
fn the_exported_png_carries_the_same_repair_as_the_preview() {
    let dir = workdir("export");
    let service = open(&dir);
    add_spot(&service);
    let snapshot = service.commit().unwrap();

    let target = dir.join("repaired.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .expect("导出入场")
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    service.run_export(task.id).expect("导出应成功");
    let decoded = image::open(&target).unwrap().to_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (WIDTH, HEIGHT));
    let exported = decoded.get_pixel(DOT_X, DOT_Y).0[0];
    assert!(exported > 60, "导出的成片也要抹掉暗点，实得 {exported}");
    std::fs::remove_dir_all(&dir).ok();
}

/// 修补点确认后进文档：数量、ID 与几何原样保留，撤销后消失、重做后回来。
#[test]
fn a_spot_is_persisted_in_the_document_and_undoable() {
    let dir = workdir("undo");
    let service = open(&dir);
    add_spot(&service);
    let document = service.document().expect("有文档");
    assert_eq!(document.repair_spots.len(), 1);
    assert_eq!(document.repair_spots[0].id, 1);
    assert_eq!(document.repair_spots[0].radius, 6);

    service.undo().expect("撤销");
    let undone = service.document().expect("有文档");
    assert!(undone.repair_spots.is_empty(), "撤销后修补点应消失");
    service.redo().expect("重做");
    let redone = service.document().expect("有文档");
    assert_eq!(redone.repair_spots.len(), 1, "重做后修补点应回来");
    std::fs::remove_dir_all(&dir).ok();
}

/// 越界的修补点被拒：文档不动，且没有部分写入。
#[test]
fn an_out_of_domain_spot_is_refused_without_partial_write() {
    let dir = workdir("reject");
    let service = open(&dir);
    let token = service.begin_gesture().unwrap();
    let error = service
        .draft_apply(
            token,
            &[EditPatch::RepairSpot(RepairSpot {
                id: 1,
                center: GradientEnd { x: 0.0, y: 0.5 },
                radius: 6,
            })],
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            ServiceError::Ledger(lumicraft_service::LedgerError::Document(_))
        ),
        "越界应被文档校验拒：{error:?}"
    );
    let document = service.document().expect("有文档");
    assert!(
        document.repair_spots.is_empty(),
        "被拒的补丁不得留下部分写入"
    );
    std::fs::remove_dir_all(&dir).ok();
}
