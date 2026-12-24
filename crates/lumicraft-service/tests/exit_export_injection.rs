//! C04 任务 2.3 的注入证据：换图后的旧帧、取消草稿后的旧帧与旧错误、预算拒绝、
//! 导出失败——四者都必须「拦得住、说得清、不写当前照片状态」。
//!
//! 界面侧的对应关系：这些错误码就是错误条上显示的字符串（壳层 `fail()` 只回
//! `stable_code()`），而"不写当前照片状态"就是角标与撤销入口不会因为一次坏帧或
//! 一次失败导出而跳版、倒退或清空。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{
    BandAdjust, BrushStroke, CropRect, CurveChannel, CurvePoint, Extent, FrameGeometry, Framing,
    GradientEnd, HueBand, LocalRegion, ParamValue, RegionGeometry, RenderTarget, ToneCurve,
    fit_crop,
};
use lumicraft_io::Faults;
use lumicraft_service::archive::{Archive, SourceBinding};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::{FaultInjector, FaultPoint};
use lumicraft_service::preview::PreviewTask;
use lumicraft_service::{
    CancelOutcome, CommitOutcome, EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat,
    PreviewDecision, PreviewEvent, SaveState, ServiceError, ViewportSignature,
};
use sha2::{Digest as _, Sha256};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("lumicraft-inject-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn data(dir: &Path) -> PathBuf {
    let d = dir.join("app-data");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn shot(dir: &Path, name: &str, width: u32) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, ramp::ramp_png(width, width / 2, 255)).unwrap();
    path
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

/// 存档主键用的绑定：规范路径 + 已验证字节摘要。
fn binding_for(path: &Path) -> SourceBinding {
    let canonical = path.canonicalize().unwrap();
    let mut hasher = Sha256::new();
    hasher.update(std::fs::read(&canonical).unwrap());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in &digest {
        std::fmt::Write::write_fmt(&mut hex, format_args!("{byte:02x}")).unwrap();
    }
    SourceBinding::new(canonical, hex)
}

/// 走一次真实的调度入口拿票（序号只许前进，不去和栅栏语义纠缠）。
fn ask(service: &EditorService, target: RenderTarget) -> PreviewTask {
    let seq = REQ.fetch_add(1, Ordering::SeqCst) + 1;
    match service
        .request_preview(seq, viewport(), target)
        .expect("请求应被调度")
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

fn painted(events: &[PreviewEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
}

#[test]
fn frames_from_a_replaced_session_cannot_paint_the_new_photo() {
    let dir = workdir("stale-switch");
    let a = shot(&dir, "a.png", 40);
    let b = shot(&dir, "b.png", 24);
    let service = EditorService::new();
    service.open(&a).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let task = ask(
        &service,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    );

    // 用户换图：A 的会话连同它已在途的那张票一起失去上画布的权利
    service.open(&b).unwrap();
    let error = service
        .execute_preview(&task)
        .expect_err("旧会话的票不得再执行");
    assert_eq!(
        error.stable_code(),
        ServiceError::Stale("preview_context").stable_code(),
        "实际 {error}"
    );
    let late = service.complete_preview(task.token, Err(ServiceError::Stale("preview_context")));
    assert!(!painted(&late.events), "旧帧不得被接纳: {:?}", late.events);

    // 拒绝不是粘性的：新会话照常出帧，画布回到当前照片
    let fresh = ask(
        &service,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    );
    let frame = service.execute_preview(&fresh).expect("新会话应能出帧");
    let done = service.complete_preview(fresh.token, Ok(frame.clone()));
    assert!(painted(&done.events), "{:?}", done.events);
    assert_eq!(service.revision(), Some(0), "B 是新的确认基线");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_executed_frame_from_a_replaced_session_cannot_paint_the_new_photo() {
    // FIX04 T05：旧用例交回的是旧票的 Err，不是已经算出来的成功帧。
    // 这里先真实执行并持有 A 的 Ok(frame)，再换会话交回，才是同一条边界的正向证据。
    let dir = workdir("stale-switch-executed-frame");
    let a = shot(&dir, "a.png", 40);
    let b = shot(&dir, "b.png", 24);
    let service = EditorService::new();
    service.open(&a).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let task = ask(
        &service,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    );
    let frame = service.execute_preview(&task).expect("A 的帧应先算出来");

    service.open(&b).unwrap();
    let done = service.complete_preview(task.token, Ok(frame));
    assert!(
        !painted(&done.events),
        "换会话后交回旧的成功帧也不得被接纳: {:?}",
        done.events
    );

    let fresh = ask(
        &service,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    );
    let fresh_frame = service.execute_preview(&fresh).expect("新会话应能出帧");
    let painted_events = service.complete_preview(fresh.token, Ok(fresh_frame));
    assert!(
        painted(&painted_events.events),
        "{:?}",
        painted_events.events
    );
    assert_eq!(service.revision(), Some(0), "B 是新的确认基线");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_cancelled_draft_invalidates_its_frame_and_its_late_error() {
    let dir = workdir("stale-draft");
    let a = shot(&dir, "a.png", 40);
    let service = EditorService::new();
    service.open(&a).unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[EditPatch::Crop(Some(CropRect {
                x: 4,
                y: 2,
                width: 20,
                height: 12,
            }))],
        )
        .unwrap();
    let task = ask(
        &service,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    );
    // 用户按 Esc／pointercancel 丢弃这笔草稿
    service.draft_cancel(gesture).unwrap();

    // 票据冻结的是当时的候选，像素还算得出来——但它已经没有权利上画布
    let frame = service.execute_preview(&task).expect("帧本身仍可执行");
    let done = service.complete_preview(task.token, Ok(frame));
    assert!(!painted(&done.events), "取消后的草稿帧必须作废");
    assert!(
        done.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Discarded {
                reason: lumicraft_service::preview::RejectReason::StaleEdit,
                ..
            }
        )),
        "作废原因要能对上渲染代次: {:?}",
        done.events
    );

    // 同一个票再回一次"失败"：既不能再上报错误，也不能重复作废一次
    let twice = service.complete_preview(task.token, Err(ServiceError::Budget("preview_frame")));
    assert!(
        !twice
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::Failed { .. })),
        "迟到错误不得替已作废的票再报一次: {:?}",
        twice.events
    );
    // 取消没有留下任何编辑痕迹：文档仍是基线，也没有新修订
    assert!(service.document().expect("有文档").crop.is_none());
    assert_eq!(service.revision(), Some(0));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn budget_rejection_explains_itself_without_touching_the_edit() {
    let dir = workdir("budget");
    let db = data(&dir);
    let a = shot(&dir, "a.png", 40);
    // 预览帧预算压到 1 字节：任何一帧都放不下
    let service = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 1,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    service.attach_archive(&db).unwrap();
    service.open(&a).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    let saved = service.save_state();
    let document = service.document().expect("有文档");
    let undo = service.undo_depth();

    let task = ask(
        &service,
        RenderTarget::Fit {
            width: 8,
            height: 6,
        },
    );
    assert_eq!(
        service
            .execute_preview(&task)
            .expect_err("预算不足必须拒")
            .stable_code(),
        ServiceError::BudgetOverLimit("preview_frame").stable_code(),
        "界面要能区分「画不出来」和「图坏了」"
    );
    assert!(service.budget_snapshot().rejects > 0, "拒绝要留下计数");
    assert_eq!(service.document().expect("有文档"), document);
    assert_eq!(service.save_state(), saved, "一次预算拒绝不得动角标");
    assert_eq!(service.revision(), Some(1));
    assert_eq!(service.undo_depth(), undo);

    // 编码预算同理：导出在编码阶段被拒时既不落成片名，也不碰存档那一版
    let tight = EditorService::with_config(
        BudgetConfig {
            max_encode_bytes: 1,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    let other = shot(&dir, "b.png", 24);
    tight.open(&other).unwrap();
    tight.commit().unwrap();
    let out = dir.join("tight.png");
    let started = match tight
        .submit_export(ExportSpec {
            snapshot: tight.committed().expect("已提交快照"),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .expect("接纳应成功")
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    let error = tight.run_export(started.id).expect_err("编码预算必须拒");
    assert!(
        error.stable_code().starts_with("service.budget"),
        "实际 {}",
        error.stable_code()
    );
    assert!(!out.exists(), "被拒的导出不得留下名字");
    assert!(!tight.export_busy(), "拒绝后槽位要归还");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn export_failure_is_attributed_to_the_task_not_to_the_photo() {
    let dir = workdir("export-fault");
    let db = data(&dir);
    let a = shot(&dir, "a.png", 40);
    let service = EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_file_fault(Faults::BeforeWrite),
    );
    service.attach_archive(&db).unwrap();
    service.open(&a).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::Crop(Some(CropRect {
                    x: 6,
                    y: 4,
                    width: 18,
                    height: 12,
                })),
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    GradientEnd { x: 0.0, y: 0.0 },
                    GradientEnd { x: 40.0, y: 0.0 },
                    1.0,
                )),
            ],
        )
        .unwrap();
    assert!(matches!(
        service.draft_commit(gesture).unwrap(),
        CommitOutcome::Committed { .. }
    ));
    let _ = service.flush_saves(Duration::from_secs(5));
    let saved = service.save_state();
    let document = service.document().expect("有文档");
    let revision = service.revision();
    let undo = service.undo_depth();
    assert_eq!(saved, SaveState::Saved { revision: 2 });

    let out = dir.join("shot.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: service.committed().expect("已提交快照"),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .expect("接纳应成功")
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    let error = service
        .run_export(task.id)
        .expect_err("注入的写故障必须失败");
    assert!(
        error.stable_code().starts_with("io."),
        "失败要带可显示的稳定码: {}",
        error.stable_code()
    );
    assert!(!out.exists(), "失败不得占住目标名");
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lumicraft-"),
            "失败不得留下临时文件"
        );
    }
    // 归属任务：照片的修订、文档、撤销历史与保存角标一概不动
    assert_eq!(service.revision(), revision);
    assert_eq!(service.document().expect("有文档"), document);
    assert_eq!(service.save_state(), saved);
    assert_eq!(service.undo_depth(), undo);
    assert!(!service.export_busy());

    // 导出失败也不波及存档：库里仍是完整的第 2 版
    service.close_archive().unwrap();
    let archive = Archive::open(&db).unwrap();
    assert_eq!(archive.stored_revision(&binding_for(&a)).unwrap(), Some(2));
    std::fs::remove_dir_all(&dir).ok();
}

/// C06-04 的负例负载：构图 + 曲线 + 颜色混合同批，供预算拒绝与取消两条分支共用。
fn compose_and_color(service: &EditorService) {
    let framing = Framing {
        quarter_turns: 1,
        angle_tenths: 50,
    };
    let viewer = FrameGeometry::grid_of(Extent::new(40, 20), framing).unwrap();
    let grid = viewer.grid();
    let crop = fit_crop(&viewer, CropRect::full(grid.width, grid.height), None)
        .expect("细转必须有合法内接框");
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[
                EditPatch::Framing(framing),
                EditPatch::Crop(Some(crop)),
                EditPatch::Curve {
                    channel: CurveChannel::Rgb,
                    curve: Some(ToneCurve {
                        interpolation: lumicraft_core::CurveInterpolation::default(),
                        points: vec![
                            CurvePoint { x: 0, y: 0 },
                            CurvePoint { x: 2048, y: 2600 },
                            CurvePoint { x: 4096, y: 4096 },
                        ],
                    }),
                },
                EditPatch::ColorBand {
                    band: HueBand::Blue,
                    adjust: BandAdjust {
                        hue_shift: 10,
                        saturation: 20,
                        lightness: -5,
                    },
                },
            ],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
}

#[test]
fn composition_and_both_colors_reject_and_cancel_without_leasing() {
    let dir = workdir("compose-inject");
    let source = shot(&dir, "a.png", 40);

    // 预算：旋转足迹与成片租约在拒绝后全部归还，文档与修订不被一次坏帧碰到。
    let service = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 1,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    service.open(&source).unwrap();
    compose_and_color(&service);
    service.commit().unwrap();
    let before = service.budget_snapshot();
    let document = service.document().expect("有文档");
    let revision = service.revision();
    let task = ask(&service, RenderTarget::Full);
    let error = service.execute_preview(&task).expect_err("预算不足必须拒");
    assert_eq!(
        error.stable_code(),
        ServiceError::BudgetOverLimit("preview_frame").stable_code()
    );
    let after = service.budget_snapshot();
    assert!(after.rejects > before.rejects, "拒绝要留下计数");
    // work 里留下的是工作图缓存（按设计留住字节），不是临时租约；帧租约必须归还。
    assert_eq!(after.preview_frame, 0, "帧租约必须归还");
    assert_eq!(service.document().expect("有文档"), document);
    assert_eq!(service.revision(), revision);

    // 取消：发布前截止点取消带构图与两组颜色的导出，不留成片、临时文件或租约。
    let delayed = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::from_millis(200)),
    ));
    delayed.open(&source).unwrap();
    compose_and_color(&delayed);
    let snapshot = delayed.commit().unwrap();
    let target = dir.join("cancelled.png");
    let task = match delayed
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
    let worker = {
        let service = Arc::clone(&delayed);
        let id = task.id;
        std::thread::spawn(move || service.run_export(id))
    };
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(delayed.cancel_export(task.id), CancelOutcome::Pending);
    assert_eq!(
        worker.join().unwrap(),
        Err(ServiceError::Cancelled("export"))
    );
    assert!(!target.exists(), "取消不得留下成片");
    assert!(!delayed.export_busy(), "取消后忙状态必须释放");
    let leased = delayed.budget_snapshot();
    assert_eq!(leased.preview_frame, 0, "帧租约必须归还");
    assert_eq!(leased.encode, 0, "编码租约必须归还");
    assert_eq!(leased.export_slot, 0, "导出槽位必须归还");
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lumicraft-"),
            "取消不得留下临时文件"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// C07-04 的负例腿：局部（径向＋出界画笔）与构图同批时，预算拒绝与取消同样不留租约。
#[test]
#[allow(clippy::too_many_lines, reason = "拒绝与取消两条负例腿各占一段")]
fn local_regions_reject_and_cancel_without_leasing() {
    use std::time::Duration as StdDuration;
    let dir = workdir("local-inject");
    let source = shot(&dir, "b.png", 40);

    let service = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 1,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    service.open(&source).unwrap();
    compose_and_color(&service);
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::LocalRegion(LocalRegion {
                id: 1,
                enabled: true,
                geometry: RegionGeometry::Brush {
                    strokes: vec![BrushStroke {
                        erase: false,
                        radius: 6.0,
                        feather: 0.4,
                        paths: vec![
                            vec![
                                GradientEnd { x: -5.0, y: 3.0 },
                                GradientEnd { x: 45.0, y: 6.0 },
                            ],
                            vec![GradientEnd { x: 30.0, y: 15.0 }],
                        ],
                    }],
                },
                params: {
                    let mut params = lumicraft_core::ParamSet::new();
                    params
                        .insert(
                            &lumicraft_core::ParamKey::new(lumicraft_core::Domain::Tone, "shadows"),
                            ParamValue::F32(0.6),
                            lumicraft_core::SourceKind::Ordinary,
                        )
                        .unwrap();
                    params
                },
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    service.commit().unwrap();
    let document = service.document().expect("有文档");
    let revision = service.revision();
    let task = ask(&service, RenderTarget::Full);
    let error = service.execute_preview(&task).expect_err("预算不足必须拒");
    assert_eq!(
        error.stable_code(),
        ServiceError::BudgetOverLimit("preview_frame").stable_code()
    );
    assert_eq!(service.budget_snapshot().preview_frame, 0, "帧租约必须归还");
    assert_eq!(service.document().expect("有文档"), document);
    assert_eq!(service.revision(), revision);

    let delayed = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(FaultPoint::BeforePublish, StdDuration::from_millis(200)),
    ));
    delayed.open(&source).unwrap();
    compose_and_color(&delayed);
    let brush_token = delayed.begin_gesture().unwrap();
    delayed
        .draft_apply(
            brush_token,
            &[EditPatch::LocalRegion(LocalRegion {
                id: 2,
                enabled: true,
                geometry: RegionGeometry::Radial {
                    center: GradientEnd { x: 20.0, y: 10.0 },
                    radius_x: 18.0,
                    radius_y: 9.0,
                    feather: 0.5,
                },
                params: {
                    let mut params = lumicraft_core::ParamSet::new();
                    params
                        .insert(
                            &lumicraft_core::ParamKey::new(
                                lumicraft_core::Domain::Tone,
                                "highlights",
                            ),
                            ParamValue::F32(-0.8),
                            lumicraft_core::SourceKind::Ordinary,
                        )
                        .unwrap();
                    params
                },
            })],
        )
        .unwrap();
    delayed.draft_commit(brush_token).unwrap();
    let snapshot = delayed.commit().unwrap();
    let target = dir.join("cancelled-local.png");
    let task = match delayed
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("导出必须接纳"),
    };
    let handle = {
        let delayed = Arc::clone(&delayed);
        let id = task.id;
        std::thread::spawn(move || delayed.cancel_export(id))
    };
    std::thread::sleep(StdDuration::from_millis(60));
    let outcome = delayed.run_export(task.id);
    let cancel = handle.join().unwrap();
    assert_eq!(cancel, CancelOutcome::Pending, "截止点之前取消命中");
    assert!(outcome.is_err(), "取消后导出必须失败");
    assert!(!target.exists(), "取消不留成片");
    assert_eq!(delayed.budget_snapshot().export_slot, 0, "导出槽位归还");
    assert_eq!(delayed.budget_snapshot().ipc_copy, 0, "IPC 租约归还");
}
