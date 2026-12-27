#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants,
    clippy::trivially_copy_pass_by_ref
)]

use super::*;
use lumicraft_io::Faults;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

fn png_2x2(rgba: &[u8; 4]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.write_all(&2u32.to_be_bytes()).unwrap();
    ihdr.write_all(&2u32.to_be_bytes()).unwrap();
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0u8);
        raw.extend_from_slice(rgba);
        raw.extend_from_slice(rgba);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &compress(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(body.len() as u32).to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        let crc = crc32(tag, body);
        chunk.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn compress(raw: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    let mut e = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(raw).unwrap();
    e.finish().unwrap()
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut h = 0xFFFF_FFFFu32;
    for b in tag.iter().chain(body.iter()) {
        h ^= u32::from(*b);
        for _ in 0..8 {
            h = (h >> 1) ^ (0xEDB8_8320 & (h & 1).wrapping_neg());
        }
    }
    !h
}

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-service-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn open_service(rgba: &[u8; 4]) -> (PathBuf, EditorService) {
    let d = dir("open");
    let path = d.join("source.png");
    std::fs::write(&path, png_2x2(rgba)).unwrap();
    let service = EditorService::new();
    service.open(&path).unwrap();
    (d, service)
}

#[test]
fn single_open_keeps_a_one_item_workspace_for_export() {
    let (_d, service) = open_service(&[180, 90, 40, 255]);
    let group = service.workspace_snapshot().expect("single workspace");
    assert_eq!(group.entries.len(), 1);
    assert_eq!(
        group.current.as_deref(),
        Some(group.entries[0].photo_id.as_str())
    );
    let wire = group.wire();
    assert_ne!(wire["workspaceId"].as_str().unwrap_or_default(), "");
    assert_ne!(wire["currentPhotoId"].as_str().unwrap_or_default(), "");
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 4,
        height: 4,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn first_frame(service: &EditorService, seq: u64) -> PreviewFrame {
    let decision = service
        .request_preview(
            seq,
            viewport(),
            RenderTarget::Fit {
                width: 4,
                height: 4,
            },
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).unwrap();
    let _ = service.complete_preview(task.token, Ok(frame.clone()));
    frame
}

/// 任意尺寸、每像素不同的 PNG：细转取样要靠它看插值，而不是均匀场。
fn png_rgba(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.write_all(&width.to_be_bytes()).unwrap();
    ihdr.write_all(&height.to_be_bytes()).unwrap();
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut raw = Vec::new();
    for y in 0..height as usize {
        raw.push(0u8);
        for x in 0..width as usize {
            raw.extend_from_slice(&pixels[y * width as usize + x]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &compress(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(body.len() as u32).to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        let crc = crc32(tag, body);
        chunk.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

#[test]
fn fine_rotation_export_matches_preview_and_uses_rgba() {
    // 3×3 每像素不同色；细转 20° 后裁到内接框，预览与导出必须逐像素一致
    let d = dir("rotated");
    let path = d.join("source.png");
    let pixels: Vec<[u8; 4]> = (0..9u8).map(|i| [i * 25, 90, 200 - i * 10, 255]).collect();
    std::fs::write(&path, png_rgba(3, 3, &pixels)).unwrap();
    let service = EditorService::new();
    service.open(&path).unwrap();

    let framing = lumicraft_core::Framing {
        quarter_turns: 0,
        angle_tenths: 200,
    };
    let viewer =
        lumicraft_core::FrameGeometry::grid_of(lumicraft_core::Extent::new(3, 3), framing).unwrap();
    let grid = viewer.grid();
    let crop = lumicraft_core::fit_crop(
        &viewer,
        lumicraft_core::CropRect::full(grid.width, grid.height),
        None,
    )
    .unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Framing(framing), EditPatch::Crop(Some(crop))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let snapshot = service.commit().unwrap();
    assert_eq!(snapshot.framing, framing);
    assert_eq!(snapshot.crop, Some(crop));

    // 预览按同一个快照交付：尺寸就是裁框尺寸
    let frame = first_frame(&service, 1);
    assert_eq!(
        (frame.pixels.width, frame.pixels.height),
        (crop.width, crop.height)
    );

    let target = d.join("rotated.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(t) => t,
        _ => panic!("首个导出必须接纳"),
    };
    service.run_export(task.id).unwrap();
    let bytes = std::fs::read(&target).unwrap();
    // IHDR：8 字节签名 + 4 长度 + 4 类型 + 4 宽 + 4 高 + 1 位深，下一字节是颜色类型
    assert_eq!(bytes[25], 6, "有构图角时 PNG 必须用 RGBA，不能走 RGB 快路");
    let reopened = image::open(&target).unwrap().to_rgba8();
    assert_eq!(
        (reopened.width(), reopened.height()),
        (crop.width, crop.height)
    );
    assert_eq!(
        reopened.as_raw(),
        &frame.pixels.rgba,
        "同一确认快照的预览与导出必须逐像素一致"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn composition_reports_rotated_grid_and_the_crop_per_observation() {
    let (d, service) = open_service(&[64, 96, 128, 255]);
    // 先转 90°：G 与源网格宽高互换，零细转允许缺裁框（O 就等于 G）
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Framing(lumicraft_core::Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let after = service.composition(&Observation::After).unwrap();
    assert_eq!((after.source.width, after.source.height), (2, 2));
    assert_eq!((after.grid.width, after.grid.height), (2, 2));
    assert_eq!((after.output.width, after.output.height), (2, 2));
    assert_eq!(after.framing.quarter_turns, 1);

    // 再加细转与裁框：O 是裁框、G 是 ceil 边界框，工具视图看整个 G
    let framing = lumicraft_core::Framing {
        quarter_turns: 1,
        angle_tenths: 200,
    };
    let viewer =
        lumicraft_core::FrameGeometry::grid_of(lumicraft_core::Extent::new(2, 2), framing).unwrap();
    let grid = viewer.grid();
    let crop = lumicraft_core::fit_crop(
        &viewer,
        lumicraft_core::CropRect::full(grid.width, grid.height),
        None,
    )
    .unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Framing(framing), EditPatch::Crop(Some(crop))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();

    let after = service.composition(&Observation::After).unwrap();
    let crop_view = service.composition(&Observation::CropTool).unwrap();
    assert_eq!(
        (after.output.width, after.output.height),
        (crop.width, crop.height),
        "成片尺寸就是裁框"
    );
    assert_eq!(
        (crop_view.output.width, crop_view.output.height),
        (after.grid.width, after.grid.height),
        "工具视图看的是整个 G"
    );
    assert_eq!(crop_view.crop, None);
    assert_ne!(
        crop_view.composition_id, after.composition_id,
        "不同几何必须有不同的构图身份"
    );
    // 「前」保留构图：几何与「后」一致，只有颜色与局部不同
    let before = service.composition(&Observation::Before).unwrap();
    assert_eq!(before.composition_id, after.composition_id);
    assert_eq!(before.edit_generation, after.edit_generation);
    // 四角是源四边形在 G 里的位置，顺时针且有限
    for corner in after.quad {
        assert!(corner[0].is_finite() && corner[1].is_finite());
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn preview_with_a_stale_composition_is_refused_before_it_renders() {
    let (d, service) = open_service(&[64, 96, 128, 255]);
    let published = service.publish_viewport(1, viewport()).unwrap();
    let geometry = service.composition(&Observation::After).unwrap();
    let target = RenderTarget::Fit {
        width: 4,
        height: 4,
    };
    // 同代几何：接纳
    assert!(matches!(
        service.request_preview_composed(
            1,
            published,
            target,
            Observation::After,
            &geometry.composition_id,
            geometry.edit_generation,
        ),
        Ok(PreviewDecision::Start(_))
    ));
    // 改构图（但还没重新取几何）：旧身份必须被拒，而不是拿旧尺寸钳新视口
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Framing(lumicraft_core::Framing {
                quarter_turns: 1,
                angle_tenths: 0,
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    assert_eq!(
        service.request_preview_composed(
            2,
            published,
            target,
            Observation::After,
            &geometry.composition_id,
            geometry.edit_generation,
        ),
        Err(ServiceError::Stale("composition"))
    );
    // 取到新几何后可以开跑
    let fresh = service.composition(&Observation::After).unwrap();
    // 上一张票仍在飞，新请求进待处理槽也算接纳
    assert!(matches!(
        service.request_preview_composed(
            3,
            published,
            target,
            Observation::After,
            &fresh.composition_id,
            fresh.edit_generation,
        ),
        Ok(PreviewDecision::Start(_) | PreviewDecision::Queue(_))
    ));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn switching_source_invalidates_the_previous_geometry() {
    let (d, service) = open_service(&[64, 96, 128, 255]);
    let published = service.publish_viewport(1, viewport()).unwrap();
    let old = service.composition(&Observation::After).unwrap();
    // 另开一张不同尺寸的图：构图身份与编辑代次都不再属于旧文档
    let other = d.join("other.png");
    let pixels: Vec<[u8; 4]> = (0..12).map(|i| [i * 10, 20, 30, 255]).collect();
    std::fs::write(&other, png_rgba(4, 3, &pixels)).unwrap();
    service.open(&other).unwrap();
    let fresh = service.composition(&Observation::After).unwrap();
    assert_ne!(fresh.composition_id, old.composition_id);
    assert_eq!(
        service.request_preview_composed(
            1,
            published,
            RenderTarget::Fit {
                width: 4,
                height: 4
            },
            Observation::After,
            &old.composition_id,
            old.edit_generation,
        ),
        Err(ServiceError::Stale("composition"))
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn open_preview_commit_export_closed_loop() {
    let (d, service) = open_service(&[64, 96, 128, 255]);
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    let snapshot = service.commit().unwrap();
    let decision = service
        .request_preview(
            1,
            viewport(),
            RenderTarget::Fit {
                width: 4,
                height: 4,
            },
        )
        .unwrap();
    let PreviewDecision::Start(task) = decision else {
        panic!("首个预览请求必须开跑")
    };
    let frame = service.execute_preview(&task).unwrap();
    assert_eq!(
        (frame.pixels.width, frame.pixels.height),
        (2, 2),
        "只缩不放"
    );
    let accepted = service.complete_preview(task.token, Ok(frame));
    assert!(
        accepted
            .events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );

    let target = d.join("out.png");
    let spec = ExportSpec {
        snapshot,
        format: OutputFormat::Png,
        target: target.clone(),
        encode: None,
    };
    let task = match service.submit_export(spec).unwrap() {
        ExportStart::Accepted(t) => t,
        _ => panic!("首个导出必须接纳"),
    };
    let result = service.run_export(task.id).unwrap();
    assert_eq!(result.published, target);
    assert_eq!(result.terminal, TerminalState::Published);
    let reopened = image::open(&target).unwrap().to_rgba8();
    assert_eq!((reopened.width(), reopened.height()), (2, 2));
    let got = reopened.get_pixel(1, 1).0;
    assert_eq!(got[3], 255, "PNG 保留 alpha");
    assert!(got[0] > 64, "+1EV 必须真的变亮");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn export_freezes_committed_snapshot_and_rejects_second() {
    let (d, service) = open_service(&[40, 60, 80, 255]);
    let a = service.commit().unwrap();
    let first = d.join("a.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: a.clone(),
            format: OutputFormat::Png,
            target: first.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(t) => t,
        _ => panic!(),
    };
    assert_eq!(
        service.submit_export(ExportSpec {
            snapshot: a.clone(),
            format: OutputFormat::Png,
            target: d.join("b.png"),
            encode: None,
        }),
        Ok(ExportStart::Busy)
    );
    // 执行前改草稿并提交 B；在途任务仍只能用 A
    service
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    let b = service.commit().unwrap();
    assert_ne!(a.imaging_id(), b.imaging_id());
    service.run_export(task.id).unwrap();
    let second = d.join("c.png");
    let task_b = match service
        .submit_export(ExportSpec {
            snapshot: b,
            format: OutputFormat::Png,
            target: second.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(t) => t,
        _ => panic!(),
    };
    service.run_export(task_b.id).unwrap();
    let a_bytes = std::fs::read(&first).unwrap();
    let b_bytes = std::fs::read(&second).unwrap();
    assert_ne!(a_bytes, b_bytes, "+2EV 的 B 必须与 A 不同");
    let reopened = image::open(&first).unwrap().to_rgba8();
    assert!(
        reopened.get_pixel(0, 0).0[0] < 200,
        "第一次导出的是 A 而非 B"
    );
    assert!(!d.join("b.png").exists(), "忙任务不该产出第二个成片");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn export_reverifies_source_before_execution() {
    let (d, service) = open_service(&[30, 50, 70, 255]);
    let snapshot = service.commit().unwrap();
    let target = d.join("out.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(t) => t,
        _ => panic!(),
    };
    let source = d.join("source.png");
    std::fs::write(&source, png_2x2(&[90, 90, 90, 255])).unwrap();
    let err = service.run_export(task.id).unwrap_err();
    assert_eq!(err.stable_code(), "io.identity.source_changed");
    assert!(!target.exists(), "源变了不得发布成片");
    assert!(!service.export_busy(), "失败后忙状态必须释放");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn cache_hit_eviction_and_version_override() {
    let (_d, service) = open_service(&[11, 22, 33, 255]);
    let snapshot = service.commit().unwrap();
    let a = first_frame(&service, 1).pixels;
    let b = first_frame(&service, 2);
    assert_eq!(a, b.pixels, "驱逐与命中都不能改变像素");
    assert!(service.cache_stats().hits >= 1);
    assert!(
        service.evict_work_cache(&snapshot.develop_key()),
        "显影缓存按键只含上游项"
    );
    let c = first_frame(&service, 3).pixels;
    assert_eq!(a, c, "驱逐后重算必须像素等价");

    let tight = EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_version_override("probe-2"),
    );
    let d2 = dir("version");
    let source = d2.join("s.png");
    std::fs::write(&source, png_2x2(&[10, 20, 30, 255])).unwrap();
    tight.open(&source).unwrap();
    let before = tight.commit().unwrap().imaging_id();
    let after = tight.apply_version_override().unwrap();
    assert_ne!(before, after, "源解释版本切换必须换快照身份");
    std::fs::remove_dir_all(&d2).ok();
}

#[test]
fn stale_viewport_and_edit_generation_are_refused() {
    let (_d, service) = open_service(&[70, 80, 90, 255]);
    service.commit().unwrap();
    let task = match service
        .request_preview(
            1,
            viewport(),
            RenderTarget::Fit {
                width: 4,
                height: 4,
            },
        )
        .unwrap()
    {
        PreviewDecision::Start(t) => t,
        _ => panic!(),
    };
    service.bump_view_generation();
    let done = service.complete_preview(task.token, service.execute_preview(&task));
    assert!(
        done.events.iter().any(|e| matches!(
            e,
            PreviewEvent::Discarded {
                reason: preview::RejectReason::StaleView,
                ..
            }
        )),
        "视图代次变化后旧帧不能上画布"
    );
    assert!(
        matches!(
            service.request_preview(
                2,
                viewport(),
                RenderTarget::Fit {
                    width: 4,
                    height: 4
                }
            ),
            Ok(PreviewDecision::Start(_))
        ),
        "新视图的下一帧仍可正常开跑"
    );
}

#[test]
fn tight_budget_fails_before_allocation_then_recovers() {
    let d = dir("budget");
    let source = d.join("s.png");
    std::fs::write(&source, png_2x2(&[5, 5, 5, 255])).unwrap();
    let tight = BudgetConfig {
        max_frame_bytes: 1,
        ..BudgetConfig::default()
    };
    let service = EditorService::with_config(tight, FaultInjector::none());
    service.open(&source).unwrap();
    service.commit().unwrap();
    let task = match service
        .request_preview(
            1,
            viewport(),
            RenderTarget::Fit {
                width: 4,
                height: 4,
            },
        )
        .unwrap()
    {
        PreviewDecision::Start(t) => t,
        _ => panic!(),
    };
    assert_eq!(
        service.execute_preview(&task).unwrap_err(),
        // 帧峰值 256 B > 上限 1 B：C25 D4 的硬超限分类，不是暂时挤占
        ServiceError::BudgetOverLimit("preview_frame")
    );
    assert_eq!(
        service.budget_snapshot().preview_frame,
        0,
        "归还后不得留占用"
    );
    assert!(service.budget_snapshot().rejects > 0);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn file_faults_leave_no_output_and_next_task_succeeds() {
    for fault in [
        Faults::BeforeWrite,
        Faults::DuringWrite,
        Faults::OnSync,
        Faults::BeforeLink,
    ] {
        let d = dir("fault");
        let source = d.join("s.png");
        std::fs::write(&source, png_2x2(&[20, 40, 60, 255])).unwrap();
        let service = EditorService::with_config(
            BudgetConfig::default(),
            FaultInjector::none().with_file_fault(fault),
        );
        service.open(&source).unwrap();
        let snapshot = service.commit().unwrap();
        let target = d.join("out.png");
        let task = match service
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: target.clone(),
                encode: None,
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!(),
        };
        assert!(service.run_export(task.id).is_err(), "{fault:?} 必须失败");
        assert!(!target.exists(), "{fault:?} 留下了成片名");
        assert!(!service.export_busy());
        let leftovers: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".lumicraft-"))
            .collect();
        assert!(leftovers.is_empty(), "{fault:?} 留下了临时文件");
        std::fs::remove_dir_all(&d).ok();
    }
}

#[test]
fn cancel_before_publish_removes_temp_and_late_cancel_is_too_late() {
    let (d, _ignored) = open_service(&[60, 70, 80, 255]);
    let source = d.join("source.png");
    let delayed = Arc::new(EditorService::with_config(
        BudgetConfig::default(),
        FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::from_millis(200)),
    ));
    delayed.open(&source).unwrap();
    let snapshot = delayed.commit().unwrap();
    let target = d.join("cancelled.png");
    let task = match delayed
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(t) => t,
        _ => panic!(),
    };
    let worker = {
        let service = Arc::clone(&delayed);
        let id = task.id;
        std::thread::spawn(move || service.run_export(id))
    };
    std::thread::sleep(Duration::from_millis(50));
    assert!(!worker.is_finished(), "注入的发布前延迟应仍在等待");
    assert_eq!(delayed.cancel_export(task.id), CancelOutcome::Pending);
    let result = worker.join().unwrap();
    assert_eq!(result, Err(ServiceError::Cancelled("export")));
    assert!(!target.exists(), "截止点之前取消不得留下成片");
    assert!(!delayed.export_busy(), "失败／取消后忙状态必须释放");

    // 发布成功后迟到取消
    let normal = EditorService::new();
    normal.open(&source).unwrap();
    let snapshot = normal.commit().unwrap();
    let target2 = d.join("published.png");
    let t2 = match normal
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target2.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(t) => t,
        _ => panic!(),
    };
    normal.run_export(t2.id).unwrap();
    assert_eq!(normal.cancel_export(t2.id), CancelOutcome::TooLate);
    assert!(target2.exists(), "迟到取消不得回滚成片");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn service_entry_does_not_depend_on_tauri_types() {
    // 编译期事实：本 crate 的依赖只有 core 与 io（见 Cargo.toml）。
    let service = EditorService::new();
    assert!(!service.export_busy());
    assert_eq!(service.open_info(), None);
    assert_eq!(service.committed(), None);
}

#[test]
fn c09_budget_and_busy_errors_are_retryable_not_bad_files() {
    assert!(is_retryable(&ServiceError::Budget("work")));
    assert!(is_retryable(&ServiceError::Busy("workspace.switch")));
    assert!(is_retryable(&ServiceError::Cancelled("workspace.open")));
    assert!(!is_retryable(&ServiceError::Fault("io.decode.corrupt")));
}

// ---- C31 · render_tiled 接线验证 ----

#[cfg(test)]
mod c31_tiled_tests {
    #![allow(clippy::cast_precision_loss, clippy::default_trait_access)]
    use super::*;
    use lumicraft_core::{FrameGeometry, WorkingImage};

    fn synthetic_work() -> WorkingImage {
        let (w, h) = (70u32, 54u32);
        let mut img = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                img.set_pixel(
                    x,
                    y,
                    [
                        ((x * 7 + y * 3) % 256) as f32 / 255.0,
                        ((x * 2 + y * 11) % 256) as f32 / 255.0,
                        ((x * 13 + y * 5) % 256) as f32 / 255.0,
                        1.0,
                    ],
                );
            }
        }
        img
    }

    fn snapshot() -> ImagingSnapshot {
        ImagingSnapshot {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            source: lumicraft_core::SourceIdentity::new("c".repeat(64)),
            source_kind: lumicraft_core::SourceKind::Ordinary,
            params: Default::default(),
            crop: None,
            local_regions: Vec::new(),
            repair_spots: Vec::new(),
            framing: Default::default(),
            curves: Default::default(),
            color_mix: Default::default(),
            external_refs: Vec::new(),
            local_lut: None,
            lut_stack: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: lumicraft_core::ImageVersions {
                engine: lumicraft_core::ENGINE_VERSION.into(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "2".into(),
            },
            revision: 1,
        }
    }

    fn assert_pixels_eq(a: &WorkingImage, b: &WorkingImage) {
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        for y in 0..a.height() {
            for x in 0..a.width() {
                assert_eq!(a.pixel(x, y).unwrap(), b.pixel(x, y).unwrap(), "({x},{y})");
            }
        }
    }

    #[test]
    fn tiled_full_matches_whole_and_warm_hits() {
        let service = EditorService::new();
        let snap = snapshot();
        let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work", synthetic_work())
            .unwrap();

        let whole = lumicraft_core::execute_plan(&plan, &working.image, u64::MAX).unwrap();
        let tiled = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();
        assert_pixels_eq(&whole, &tiled);

        let stats1 = service.block_cache.lock().unwrap().stats();
        assert!(stats1.inserts > 0, "首次调用应写入块缓存");
        // 暖态重复：命中增加，输出仍逐位相等。
        let tiled2 = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();
        assert_pixels_eq(&whole, &tiled2);
        let stats2 = service.block_cache.lock().unwrap().stats();
        assert!(stats2.hits >= stats1.inserts, "暖态应命中已缓存块");
    }

    #[test]
    fn tiled_region_matches_whole_window() {
        let service = EditorService::new();
        let snap = snapshot();
        let region = lumicraft_core::PixelRegion {
            x: 5,
            y: 7,
            width: 33,
            height: 29,
        };
        let plan = RenderPlan::compile(&snap, RenderTarget::Region(region)).unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-region", synthetic_work())
            .unwrap();
        let whole = lumicraft_core::execute_plan(&plan, &working.image, u64::MAX).unwrap();
        let tiled = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();
        assert_pixels_eq(&whole, &tiled);
    }

    #[test]
    fn eviction_forces_recompute_with_identical_pixels() {
        let service = EditorService::new();
        let snap = snapshot();
        let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-evict", synthetic_work())
            .unwrap();
        let first = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();
        let stats_before = service.block_cache.lock().unwrap().stats();
        assert!(stats_before.inserts > 0);
        // 强制驱逐全部驻留块后重算，像素必须一致。
        service.block_cache.lock().unwrap().clear();
        let second = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();
        assert_pixels_eq(&first, &second);
        let stats_after = service.block_cache.lock().unwrap().stats();
        assert!(
            stats_after.inserts > stats_before.inserts,
            "驱逐后应重新写入块"
        );
        assert!(stats_after.misses > stats_before.misses, "驱逐后应重新执行");
    }

    #[test]
    fn changed_recipe_does_not_hit_stale_tiles() {
        use lumicraft_core::{Domain, ParamKey, ParamValue};
        let service = EditorService::new();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-recipe", synthetic_work())
            .unwrap();

        let mut snap_a = snapshot();
        snap_a
            .params
            .insert(
                &ParamKey::new(Domain::Tone, "contrast"),
                ParamValue::F32(0.1),
                lumicraft_core::SourceKind::Ordinary,
            )
            .unwrap();
        let mut snap_b = snapshot();
        snap_b
            .params
            .insert(
                &ParamKey::new(Domain::Tone, "contrast"),
                ParamValue::F32(0.5),
                lumicraft_core::SourceKind::Ordinary,
            )
            .unwrap();
        let plan_a = RenderPlan::compile(&snap_a, RenderTarget::Full).unwrap();
        let plan_b = RenderPlan::compile(&snap_b, RenderTarget::Full).unwrap();
        assert_ne!(plan_a.plan_id, plan_b.plan_id);

        // A 先预热缓存。
        let a_tiled = service
            .render_tiled(&plan_a, &working, None)
            .unwrap()
            .unwrap();
        let stats_a = service.block_cache.lock().unwrap().stats();
        assert!(stats_a.inserts > 0);

        // B 随后渲染：不得命中 A 的块，输出须等于 B 的整图参考。
        let b_whole = lumicraft_core::execute_plan(&plan_b, &working.image, u64::MAX).unwrap();
        let b_tiled = service
            .render_tiled(&plan_b, &working, None)
            .unwrap()
            .unwrap();
        assert_pixels_eq(&b_whole, &b_tiled);
        assert_ne!(
            a_tiled.pixel(3, 3).unwrap(),
            b_tiled.pixel(3, 3).unwrap(),
            "不同配方必须产生不同像素"
        );
        let stats_b = service.block_cache.lock().unwrap().stats();
        assert!(
            stats_b.misses > stats_a.misses,
            "换配方必须未命中旧块并重算"
        );
    }

    #[test]
    fn fit_target_falls_back_to_none() {
        let service = EditorService::new();
        let snap = snapshot();
        let plan = RenderPlan::compile(
            &snap,
            RenderTarget::Fit {
                width: 32,
                height: 24,
            },
        )
        .unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-fit", synthetic_work())
            .unwrap();
        assert!(
            service
                .render_tiled(&plan, &working, None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cancel_before_tiles_returns_cancelled() {
        let service = EditorService::new();
        let snap = snapshot();
        let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-cancel", synthetic_work())
            .unwrap();
        let cancelled = || true;
        assert!(matches!(
            service.render_tiled(&plan, &working, Some(&cancelled)),
            Err(ServiceError::Cancelled("tiles"))
        ));
    }

    // 保持 FrameGeometry 导入被使用（诊断用）。
    #[test]
    fn frame_geometry_available() {
        let _ = FrameGeometry::grid_of(Extent::new(2, 2), Default::default()).is_ok();
    }

    // ---- C31/T09 · 合法缩块与无解诊断 ----

    /// 选块在默认档能装下时保持默认，不驱逐缓存（暖态命中不受影响）。
    #[test]
    fn tile_size_stays_default_when_budget_allows() {
        let service = EditorService::new();
        assert_eq!(
            service.choose_tile_size().unwrap(),
            Some((
                lumicraft_core::tiles::DEFAULT_TILE_WIDTH,
                lumicraft_core::tiles::DEFAULT_TILE_HEIGHT
            ))
        );
    }

    /// 默认档放不下时逐级缩到合法小块；连最小块都放不下返回 None（回退整图）。
    #[test]
    fn tile_size_shrinks_then_falls_back_without_illegal_block() {
        use lumicraft_core::tiles::{MIN_TILE_HEIGHT, MIN_TILE_WIDTH};
        // 满尺寸默认块输出 = 256*256*16 = 1 MiB，需 2 MiB（含 scratch）。给
        // 1.5 MiB：默认档不够，但 128 档（256 KiB×2 = 512 KiB）够——应缩块而非回退。
        let tight = EditorService::with_config(
            BudgetConfig {
                max_work_bytes: 1536 * 1024,
                ..BudgetConfig::default()
            },
            FaultInjector::none(),
        );
        let chosen = tight.choose_tile_size().unwrap().expect("应有合法小块");
        assert!(
            chosen.0 < lumicraft_core::tiles::DEFAULT_TILE_WIDTH,
            "默认档放不下必须缩块"
        );
        assert!(chosen.0 >= MIN_TILE_WIDTH && chosen.1 >= MIN_TILE_HEIGHT);

        // 额度连最小块输出的两倍都放不下：回退整图，不产生非法块尺寸。
        let starved = EditorService::with_config(
            BudgetConfig {
                max_work_bytes: 1024,
                ..BudgetConfig::default()
            },
            FaultInjector::none(),
        );
        assert_eq!(starved.choose_tile_size().unwrap(), None);
    }

    /// C31-R11：同源同显影下换绑两个有效且可辨的确认分析结果，暖块不得回送
    /// 旧蒙版像素——换绑后必须未命中并重算，结果等于 B 的整图参考且区别于 A。
    #[test]
    fn analysis_rebind_invalidates_warm_tiles_and_consumes_new_mask() {
        use lumicraft_core::analysis::{AnalysisRequestKey, COVERAGE_RESULT_TYPE};
        use lumicraft_core::{AnalysisBinding, CoverageMap, CoverageRect};
        use std::sync::Arc as StdArc;

        let service = EditorService::new();
        let base = snapshot();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-analysis", synthetic_work())
            .unwrap();
        let key = AnalysisRequestKey {
            source_hex: base.source.as_hex().to_string(),
            develop_key: base.develop_key(),
            source_size: (70, 54),
            result_type: COVERAGE_RESULT_TYPE.to_string(),
            provider_version: "synthetic-c31".to_string(),
            spec_version: 1,
        };
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 70,
            y1: 54,
        };
        let samples_a: StdArc<[f32]> = (0..70 * 54)
            .map(|i| if i % 70 < 35 { 0.9 } else { 0.1 })
            .collect();
        let samples_b: StdArc<[f32]> = (0..70 * 54)
            .map(|i| if i % 70 < 35 { 0.1 } else { 0.9 })
            .collect();
        let bind_a = AnalysisBinding {
            coverage: CoverageMap::new(key.clone(), 70, 54, rect, samples_a).unwrap(),
            consumer_ev: 1.5,
        };
        let bind_b = AnalysisBinding {
            coverage: CoverageMap::new(key.clone(), 70, 54, rect, samples_b).unwrap(),
            consumer_ev: 1.5,
        };
        let plan_a =
            RenderPlan::compile_with_analysis(&base, RenderTarget::Full, &[], &key, &bind_a)
                .unwrap();
        let plan_b =
            RenderPlan::compile_with_analysis(&base, RenderTarget::Full, &[], &key, &bind_b)
                .unwrap();

        // A 预热：写入自己的块。
        let a_tiled = service
            .render_tiled(&plan_a, &working, None)
            .unwrap()
            .unwrap();
        let stats_a = service.block_cache.lock().unwrap().stats();
        assert!(stats_a.inserts > 0);

        // B 换绑：不得命中 A 的暖块；结果等于 B 整图参考，且区别于 A。
        let b_whole =
            lumicraft_core::execute_plan_with_stages(&plan_b, &working.image, u64::MAX, None)
                .unwrap();
        let b_tiled = service
            .render_tiled(&plan_b, &working, None)
            .unwrap()
            .unwrap();
        assert_pixels_eq(&b_whole, &b_tiled);
        let stats_b = service.block_cache.lock().unwrap().stats();
        assert!(
            stats_b.misses > stats_a.misses,
            "换分析绑定必须未命中旧块并重算"
        );
        let differs = (0..a_tiled.width())
            .flat_map(|x| (0..a_tiled.height()).map(move |y| (x, y)))
            .any(|(x, y)| {
                let a = a_tiled.pixel(x, y).unwrap();
                let b = b_tiled.pixel(x, y).unwrap();
                a.iter()
                    .zip(b.iter())
                    .any(|(av, bv)| (av - bv).abs() > 1e-4)
            });
        assert!(differs, "两个可辨分析结果必须产生不同像素，不得回送旧蒙版");
    }

    /// 缩块后逐块拼接仍与整图逐位相等，且分配前预租与缓存驻留不双重计费。
    #[test]
    fn shrunk_tiles_stitch_equal_and_lease_not_double_counted() {
        use lumicraft_core::tiles::{DEFAULT_TILE_HEIGHT, DEFAULT_TILE_WIDTH};
        // 只够 128 档（64 KiB 输出 ×2 = 128 KiB），默认档 128 KiB 输出 ×2 不够。
        let service = EditorService::with_config(
            BudgetConfig {
                max_work_bytes: 3 * 64 * 1024,
                ..BudgetConfig::default()
            },
            FaultInjector::none(),
        );
        let snap = snapshot();
        let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-shrink", synthetic_work())
            .unwrap();
        // 工作图本身（70*54*16≈59 KiB）已占额度；选块须避开默认档。
        let chosen = service.choose_tile_size().unwrap().expect("应有合法块");
        assert!(
            chosen.0 < DEFAULT_TILE_WIDTH && chosen.1 < DEFAULT_TILE_HEIGHT,
            "应缩到非法定档以下的合法块"
        );
        let whole = lumicraft_core::execute_plan(&plan, &working.image, u64::MAX).unwrap();
        // 记录进入块执行前的 Work 占用（只有工作图），用于核对租约进出平衡。
        let work_before = service.budget.snapshot().work;
        let tiled = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .expect("缩块路径应产出结果");
        assert_pixels_eq(&whole, &tiled);

        // 每块执行预租一次、移交缓存时同一租约不再二次计费：返回后块持有者已退出，
        // Work 占用应回到进入前的值（工作图）；若是"执行租 + 缓存租"两笔，这里会翻倍。
        let work_after = service.budget.snapshot().work;
        assert_eq!(
            work_after, work_before,
            "块租约随最后持有者归还，不能双重计费或泄漏"
        );
    }

    // ---- C31/T07 · 执行重开/同票重试的单一句柄限读接缝 ----

    /// 正常重开：按既定身份核对成功，租约在持有期计入 Source、随字节归还后归零。
    #[test]
    fn reopen_verified_leases_source_until_last_holder() {
        let d = dir("reopen-ok");
        let path = d.join("source.png");
        let bytes = png_2x2(&[30, 50, 70, 255]);
        std::fs::write(&path, &bytes).unwrap();
        let expected = lumicraft_io::ReadOnlyInput::from_bytes(bytes.clone()).identity();
        let service = EditorService::new();
        let before = service.budget.snapshot().source;
        {
            let (_verified, lease) = service.reopen_verified(&path, expected).unwrap();
            assert_eq!(lease.bytes(), bytes.len() as u64);
            assert_eq!(
                service.budget.snapshot().source,
                before + bytes.len() as u64,
                "核验期源字节必须在账上"
            );
        }
        assert_eq!(
            service.budget.snapshot().source,
            before,
            "最后持有者退出后源字节归还一次"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    /// 同长度原地换内容：单一句柄读到的是新字节，身份不符被拒，且失败路径不泄漏租约。
    #[test]
    fn reopen_verified_rejects_same_size_replacement_without_leaking_lease() {
        let d = dir("reopen-swap");
        let path = d.join("source.png");
        std::fs::write(&path, png_2x2(&[30, 50, 70, 255])).unwrap();
        let expected =
            lumicraft_io::ReadOnlyInput::from_bytes(std::fs::read(&path).unwrap()).identity();
        // 同尺寸、同 PNG 结构，仅像素不同（V03 的同长度换源反例）。
        std::fs::write(&path, png_2x2(&[90, 90, 90, 255])).unwrap();
        let service = EditorService::new();
        let before = service.budget.snapshot().source;
        let err = service.reopen_verified(&path, expected).unwrap_err();
        assert_eq!(err.stable_code(), "io.identity.source_changed");
        assert_eq!(
            service.budget.snapshot().source,
            before,
            "核验失败时已租字节必须随错误路径归还"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    /// 低额度：上界超过 Source 硬上限时在读入前拒（BudgetOverLimit），不泄漏租约。
    #[test]
    fn reopen_verified_refuses_over_limit_before_reading() {
        let d = dir("reopen-limit");
        let path = d.join("source.png");
        let bytes = png_2x2(&[30, 50, 70, 255]);
        std::fs::write(&path, &bytes).unwrap();
        let expected = lumicraft_io::ReadOnlyInput::from_bytes(bytes).identity();
        let service = EditorService::with_config(
            BudgetConfig {
                max_source_bytes: 8,
                ..BudgetConfig::default()
            },
            FaultInjector::none(),
        );
        let before = service.budget.snapshot().source;
        let err = service.reopen_verified(&path, expected).unwrap_err();
        assert!(matches!(
            err,
            ServiceError::Io(ref e)
                if e.code() == lumicraft_io::IoErrorCode::MemoryBudget
        ));
        assert_eq!(service.budget.snapshot().source, before, "超限不占账");
        std::fs::remove_dir_all(&d).ok();
    }

    // ---- C31/T09 · C32 接续的工作集/计费/回收诊断接口 ----

    /// `execution_budget` 聚合视图反映真实账本，且是纯只读快照（读取本身不改账本）。
    #[test]
    fn execution_budget_aggregates_live_ledger_without_side_effects() {
        let service = EditorService::new();
        let snap = snapshot();
        let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
        let working = service
            .cache
            .lock()
            .unwrap()
            .insert("test-work-c32", synthetic_work())
            .unwrap();
        // 触发一次块执行，制造真实的命中/驻留统计。
        let _ = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();

        let view = service.execution_budget();
        assert_eq!(view.budget, service.budget_snapshot());
        assert_eq!(view.work_cache, service.cache_stats());
        assert_eq!(view.tile_cache, service.block_cache_stats());
        assert_eq!(view.stages, service.trace_summary());
        assert!(view.tile_cache.inserts > 0, "块执行应留下驻留统计");
        assert!(view.budget.work > 0, "工作图与块驻留应体现在 Work 账");

        // 纯只读：连续两次读取完全一致，不推进任何统计、不释放任何租约。
        let again = service.execution_budget();
        assert_eq!(view, again);
    }

    // ---- C31/T10 · 冻结票换源反例（C31-R06：缓存命中不得绕过票内重验）----

    /// 源在票冻结后同长度换内容：即使块缓存/工作图已预热且缓存可命中，冻结执行
    /// 也必须从句柄重验并拒绝，不发布成片、不改票（票仍是原身份）。
    #[test]
    fn frozen_execution_reverifies_source_even_with_warm_tiles() {
        use std::sync::atomic::AtomicBool;

        let d = dir("frozen-swap");
        let path = d.join("source.png");
        std::fs::write(&path, png_2x2(&[30, 50, 70, 255])).unwrap();
        let service = EditorService::new();
        service.open(&path).unwrap();
        let snapshot = service.commit().unwrap();

        // 冻结票：从会话取源身份和计划身份，目标独立路径。
        let (source, plan_id) = {
            let state = service.state.lock().unwrap();
            let session = state.session.as_ref().expect("有会话");
            let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).expect("计划编译");
            (session.source.clone(), plan.plan_id)
        };
        let frozen = FrozenExport {
            output: None,
            dimensions: None,
            journal_key: None,
            migration_guard: None,
            skin: None,
            warp: None,
            makeup: None,
            auto: None,
            composition: None,
            lens: None,
            photo_blur_depth: None,
            layer_tree: None,
            snapshot: snapshot.clone(),
            inputs: Vec::new(),
            local_lut: Vec::new(),
            person: None,
            source,
            path: path.clone(),
            plan_id: plan_id.clone(),
            format: OutputFormat::Png,
            size: OutputSize::Original,
            target: d.join("frozen-out.png"),
            privacy: crate::export_privacy::PrivacySpec::default(),
        };

        // 预热：先在票的源上渲染一次（制造工作图与块缓存暖态）。
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
        let verified = {
            let state = service.state.lock().unwrap();
            state.session.as_ref().expect("有会话").verified().unwrap()
        };
        let working = service
            .working_for(&frozen.source, &verified, &plan)
            .unwrap();
        let _ = service
            .render_tiled(&plan, &working, None)
            .unwrap()
            .unwrap();
        assert!(service.block_cache_stats().inserts > 0, "块缓存应已预热");

        // 同长度换源（仅像素不同），然后执行冻结票。
        std::fs::write(&path, png_2x2(&[90, 90, 90, 255])).unwrap();
        let cancel = AtomicBool::new(false);
        let err = service.execute_frozen(&frozen, &cancel).unwrap_err();
        assert_eq!(err.stable_code(), "io.identity.source_changed");
        assert!(!frozen.target.exists(), "换源后冻结票不得发布成片");
        assert_eq!(frozen.plan_id, plan_id, "票身份不因执行失败而改变");
        std::fs::remove_dir_all(&d).ok();
    }
}

/// C23 D4 / Q-009：Work 拒绝详情只含受控字段，不写路径、文件名或像素。
#[test]
fn c23_work_reject_detail_is_controlled() {
    let detail = work_reject_detail(
        "develop.work_image",
        330_694_656,
        700_000_000,
        1_100_000_000,
        "service.budget.work",
    );
    assert_eq!(
        detail,
        "site=develop.work_image req=330694656 used=700000000 limit=1100000000 code=service.budget.work"
    );
    assert!(!detail.contains('/'), "拒绝详情不得含路径分隔符");
}

/// C23 D4 / Q-009：显影工作图申请被挤占时，trace 精确记下申请点、申请字节、
/// 当时在用／上限与稳定码；能从原始事件复算，不靠错误码猜根因。
#[test]
fn c23_develop_work_image_reject_records_site() {
    let d = dir("c23-reject");
    let shot = d.join("ramp.png");
    std::fs::write(&shot, png_2x2(&[120, 90, 60, 255])).unwrap();

    // 2×2 普通图：解码样本 32 B，显影工作图 64 B。额度 80 B 让样本成功、
    // 工作图被 squeeze（64 > 80−32），稳定码正是 service.budget.work。
    let service = EditorService::with_config(
        BudgetConfig {
            max_work_bytes: 80,
            ..BudgetConfig::default()
        },
        crate::faults::FaultInjector::none(),
    );
    service.open(&shot).unwrap();
    let (session, snapshot) = {
        let state = lock(&service.state).expect("state");
        let session = Arc::clone(state.session.as_ref().expect("session"));
        let ledger = state.ledger.as_ref().expect("ledger");
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        (session, snapshot)
    };
    let bytes = session.verified().unwrap();
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let error = match service.working_for(&session.source, &bytes, &plan) {
        Ok(_) => panic!("工作图申请应被挤占"),
        Err(error) => error,
    };
    assert_eq!(error.stable_code(), "service.budget.work");

    let rejects: Vec<_> = service
        .trace_events()
        .into_iter()
        .filter(|event| event.stage == "work.reject")
        .collect();
    assert!(!rejects.is_empty(), "拒绝必须留下 trace 申请点");
    let hit = rejects
        .iter()
        .find(|event| event.detail.contains("site=develop.work_image"))
        .expect("显影工作图申请点必须被记录");
    assert!(hit.detail.contains("req=64"), "记下实际申请字节");
    assert!(hit.detail.contains("limit=80"), "记下当轮上限");
    assert!(
        hit.detail.contains("code=service.budget.work"),
        "记下稳定码"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// V3-01/R2：后台慢请求（帧包尚未交给传输层）不得被误判为传输失联而隔离实例；
/// 只有已经登记到 `frame_ledger`、超过窗口仍未 ACK 的帧包才触发隔离。
#[test]
fn v3_01_only_registered_expired_frames_quarantine() {
    use crate::budget::BudgetKind;

    let service = EditorService::new();
    // 没有任何登记：即使探测到期也不隔离（后台排队／计算中的慢请求）。
    assert_eq!(service.expire_stale_frames(Duration::ZERO), 0);
    assert!(!service.frames_quarantined(), "无已登记帧包时不得隔离实例");

    // 登记一份帧包租约（模拟 hold_frame 之后、前端 ACK 之前）。
    let lease = service
        .budget()
        .try_acquire(BudgetKind::PreviewFrame, 64)
        .expect("帧租约");
    service.hold_lease("preview:900".to_string(), lease);
    assert_eq!(service.frame_pending(), 1);

    // 窗口内（用足够大的 timeout）不隔离。
    assert_eq!(service.expire_stale_frames(Duration::from_secs(3600)), 0);
    assert!(!service.frames_quarantined());

    // 到期仍未 ACK：隔离，且一次性（再探不再计数）。
    assert_eq!(service.expire_stale_frames(Duration::ZERO), 1);
    assert!(service.frames_quarantined(), "确已交出且未应答的帧才隔离");
    assert_eq!(
        service.expire_stale_frames(Duration::ZERO),
        0,
        "同一帧只隔离一次"
    );
    // 隔离不退租：真实未应答的租约留给旧进程退出回收（C31 语义）。
    assert_eq!(service.frame_lease_outstanding(), 1);
}

/// V3-01/2.3：临时资源不足使预览失败时，已确认编辑与保存状态不变；释放后可重试，
/// 重试不改编辑修订。乱序/旧帧由 generation 守卫与 frameRejection 处理（见本文件
/// 既有 `expired_view...` 与前端 `frame_gate.test.js`）。
#[test]
fn v3_01_preview_resource_failure_keeps_edit_then_retries() {
    use crate::budget::BudgetKind;

    let d = dir("v3-01-recover");
    let source = d.join("s.png");
    std::fs::write(&source, png_2x2(&[40, 90, 130, 255])).unwrap();
    // 帧预算 32B：2×2 帧需 16B（未硬超限），临时占 20B 后剩 12B → 短暂不足。
    let service = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 32,
            ..BudgetConfig::default()
        },
        crate::faults::FaultInjector::none(),
    );
    service.open(&source).unwrap();
    let _ = service.commit().unwrap();
    let rev_before = service.revision();
    let gen_before = service.render_generation();

    // 临时占用使剩余额度不足一帧，模拟短暂资源不足（非硬超限）。
    let occupant = service
        .budget()
        .try_acquire(BudgetKind::PreviewFrame, 20)
        .expect("占用 20B");
    let task = match service
        .request_preview(
            1,
            viewport(),
            RenderTarget::Fit {
                width: 4,
                height: 4,
            },
        )
        .unwrap()
    {
        PreviewDecision::Start(t) => t,
        PreviewDecision::Queue(_) => panic!("串行用例不该排队"),
    };
    let failed = service.execute_preview(&task).unwrap_err();
    // 失败票也必须归还状态机，否则后续永远排队。
    let _ = service.complete_preview(task.token, Err(failed));
    assert_eq!(service.revision(), rev_before, "预览失败不得改已确认修订");
    assert_eq!(
        service.render_generation(),
        gen_before,
        "预览失败不得推进代次"
    );

    // 释放挤占后重试成功，且不新增修订。
    drop(occupant);
    let task2 = match service
        .request_preview(
            2,
            viewport(),
            RenderTarget::Fit {
                width: 4,
                height: 4,
            },
        )
        .unwrap()
    {
        PreviewDecision::Start(t) => t,
        PreviewDecision::Queue(_) => panic!("恢复后应可开跑"),
    };
    let frame = service.execute_preview(&task2).expect("恢复后重试成功");
    let done = service.complete_preview(task2.token, Ok(frame));
    assert!(
        done.events
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );
    assert_eq!(service.revision(), rev_before, "重试不新增修订");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn v303_export_preview_uses_confirmed_document_and_output_sizes() {
    let (_d, service) = open_service(&[180, 90, 40, 255]);
    // 长边 2048 档：源是 2×2，Fit 不放大，输出保持源尺寸且为 sRGB8 四通道。
    let fit = service.export_preview(false).unwrap();
    assert_eq!((fit.width, fit.height), (2, 2));
    assert_eq!(fit.rgba.len(), 2 * 2 * 4);
    assert_eq!(fit.rgba.len(), fit.rgba.len());

    // 原尺寸档：同样产出像素，走同一成像配方。
    let full = service.export_preview(true).unwrap();
    assert_eq!((full.width, full.height), (2, 2));
    assert_eq!(full.rgba.len(), 2 * 2 * 4);

    // 两档都产出有效像素；尺寸由成片计划决定（Full 按成片网格，Fit 不放大源）。
    assert!(!fit.rgba.is_empty() && !full.rgba.is_empty());

    // 成片预览完成后主画布仍接纳自己的下一张帧票。
    service.publish_viewport(1, viewport()).unwrap();
    let PreviewDecision::Start(task) = service
        .request_preview(1, viewport(), RenderTarget::Full)
        .unwrap()
    else {
        panic!("成片预览不能占用主画布取帧");
    };
    let frame = service.execute_preview(&task).unwrap();
    assert_eq!(frame.pixels.rgba, full.rgba);
}

#[test]
fn v303_export_preview_rejects_unconfirmed_draft() {
    let (_d, service) = open_service(&[180, 90, 40, 255]);
    service.publish_viewport(1, viewport()).unwrap();
    // 建立一个未提交草稿：导出预览必须要求先确认，不拿草稿冒充成片（R2）。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[crate::gesture::EditPatch::Global {
                key: "exposure.ev".into(),
                value: lumicraft_core::ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    let err = service.export_preview(false).unwrap_err();
    assert!(format!("{err:?}").contains("unconfirmed"), "{err:?}");
}

#[test]
fn v303_preview_frame_follows_display_target_and_generation() {
    // 同一浮点工作图、同一请求，P3 与 sRGB 两个送显目标必须给出不同码值，
    // 且帧原样带回发起时冻结的显示代次（V3-03/3.4）。
    let (_d, service) = open_service(&[235, 60, 30, 255]);
    let viewport = viewport();

    let encode = |seq, target, generation| {
        let published = service.publish_viewport(seq, viewport).unwrap();
        let decision = service
            .request_preview_published(seq, published, RenderTarget::Full, Observation::After)
            .unwrap();
        let PreviewDecision::Start(mut task) = decision else {
            panic!("首个预览请求必须开跑")
        };
        task.display_target = target;
        task.display_generation = generation;
        let frame = service.execute_preview(&task).unwrap();
        let _ = service.complete_preview(task.token, Ok(frame.clone()));
        frame
    };

    let srgb = encode(1, DisplayTarget::Srgb, 3);
    let p3 = encode(2, DisplayTarget::DisplayP3, 3);
    assert_eq!(srgb.display_target, DisplayTarget::Srgb);
    assert_eq!(p3.display_target, DisplayTarget::DisplayP3);
    assert_eq!(srgb.display_generation, 3);
    assert_eq!(p3.display_generation, 3);
    assert_eq!(srgb.pixels.rgba.len(), p3.pixels.rgba.len());
    // 饱和红在无 sRGB 钳位的前提下，P3 与 sRGB 末端变换给出不同码值。
    assert_ne!(
        srgb.pixels.rgba, p3.pixels.rgba,
        "广色域与 sRGB 目标必须对同一工作图给出不同送显像素"
    );
}

// ===== V3-04/2.4：畸变切换的落点保护 =====

#[test]
fn v304_position_bound_edits_detected() {
    use lumicraft_core::{GradientEnd, LocalRegion};

    // 空文档：无落点
    assert!(!has_position_bound_edits(&EditDocument::baseline()));

    // 修补点
    let doc = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        repair_spots: vec![lumicraft_core::RepairSpot::new(
            1,
            GradientEnd { x: 5.0, y: 5.0 },
        )],
        ..EditDocument::baseline()
    };
    assert!(has_position_bound_edits(&doc));

    // 局部选区
    let doc = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        local_regions: vec![LocalRegion::linear(
            1,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd { x: 10.0, y: 0.0 },
            0.5,
        )],
        ..EditDocument::baseline()
    };
    assert!(has_position_bound_edits(&doc));

    // 裁框
    let doc = EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        crop: Some(lumicraft_core::CropRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        }),
        ..EditDocument::baseline()
    };
    assert!(has_position_bound_edits(&doc));
}

// ---- V3-05/2.1：浏览清单接纳与分页（不激活、不显影、不写编辑档案） ----

#[test]
fn v305_accept_browse_does_not_create_a_session() {
    let d = dir("browse-no-session");
    for name in ["a.png", "b.png", "c.png"] {
        std::fs::write(d.join(name), png_2x2(&[10, 20, 30, 255])).unwrap();
    }
    let service = EditorService::new();
    let before_activation = service.activation_id();
    let out = service
        .accept_browse(std::slice::from_ref(&d), OpenSource::Directory)
        .expect("接纳浏览清单");
    // 清单已建立
    assert_eq!(out["photoCount"].as_u64(), Some(3));
    assert_eq!(out["fileCount"].as_u64(), Some(3));
    assert!(service.workspace_snapshot().is_some());
    // 但没有会话、没有激活代次推进：浏览不触发正式读片/显影
    assert!(service.open_info().is_none(), "浏览不应产生打开信息");
    assert_eq!(service.activation_id(), before_activation);
}

#[test]
fn v305_browse_page_splits_and_guards_generation() {
    let d = dir("browse-page");
    for i in 0..5 {
        std::fs::write(d.join(format!("img{i}.png")), png_2x2(&[1, 2, 3, 255])).unwrap();
    }
    let service = EditorService::new();
    let out = service.accept_browse(&[d], OpenSource::Directory).unwrap();
    let ws_id = out["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let scan_gen = out["scanGeneration"].as_u64().unwrap();

    let p1 = service.browse_page(&ws_id, scan_gen, 0, 2).unwrap();
    assert_eq!(p1["entries"].as_array().unwrap().len(), 2);
    assert_eq!(p1["total"].as_u64(), Some(5));
    assert_eq!(p1["hasMore"].as_bool(), Some(true));
    let p2 = service.browse_page(&ws_id, scan_gen, 2, 2).unwrap();
    assert_eq!(p2["entries"].as_array().unwrap().len(), 2);
    let p3 = service.browse_page(&ws_id, scan_gen, 4, 2).unwrap();
    assert_eq!(p3["entries"].as_array().unwrap().len(), 1);
    assert_eq!(p3["hasMore"].as_bool(), Some(false));
    // 越界页为空
    assert_eq!(
        service.browse_page(&ws_id, scan_gen, 99, 2).unwrap()["entries"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    // 过期代次被拒
    assert!(service.browse_page(&ws_id, scan_gen + 1, 0, 2).is_err());
    assert!(service.browse_page("other", scan_gen, 0, 2).is_err());
}

#[test]
fn v305_browse_keeps_rejected_item_and_activate_reaches_session() {
    let d = dir("browse-activate");
    std::fs::write(d.join("ok.png"), png_2x2(&[9, 8, 7, 255])).unwrap();
    let service = EditorService::new();
    let out = service.accept_browse(&[d], OpenSource::Directory).unwrap();
    let ws_id = out["workspace"]["workspaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let first = out["workspace"]["entries"][0]["photoId"]
        .as_str()
        .unwrap()
        .to_string();
    // 从清单正式激活 → 产生会话
    let activated = service.activate_photo(&first).expect("从清单进修图");
    assert!(service.open_info().is_some());
    assert_eq!(
        activated["workspace"]["workspaceId"].as_str(),
        Some(ws_id.as_str())
    );
}
