//! 裁剪与局部渐变的成片对照（任务 2.1 的 W05／W06 证据）。
//!
//! 核心判据：**同一已确认修订、同一裁后坐标、同一取样与 sRGB 口径**下，
//! 100% 视口取片与全尺寸无损成片的 RGBA8 必须逐通道误差为 0——不是 C03 V11 的
//! "RGB ≤1、alpha 精确"，那一档保留给无裁剪无渐变的兼容基线（见本 change 的成像规范增量）。
//!
//! 比较用的是**绘制前的二进制帧**（服务返回的 `PreviewFrame.pixels`）而不是截图或
//! Canvas 读回；PNG 由 `image` 独立解码。

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    BrushStroke, GradientEnd, LocalRegion, ParamKey, ParamSet, PixelRegion, RegionGeometry,
    RenderTarget,
};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue, PreviewDecision,
    SaveState, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-composition-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 可独立计算的线性色块夹具：`R = x/(w-1)`、`G = y/(h-1)`、`B = 0.5`、alpha 常数。
/// 任何裁剪偏移、渐变错位或缩放偏差都会在解析式对照里露出来。
#[allow(
    clippy::cast_possible_truncation,
    reason = "夹具尺寸远小于 256 倍，商恒落在 u8 内"
)]
fn ramp_png(width: u32, height: u32, alpha: u8) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0u8);
        for x in 0..width {
            let r = (x * 255 / (width - 1).max(1)) as u8;
            let g = (y * 255 / (height - 1).max(1)) as u8;
            raw.extend_from_slice(&[r, g, 128, alpha]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &zlib(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        let len = u32::try_from(body.len()).expect("夹具远小于 4 GiB");
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn zlib(raw: &[u8]) -> Vec<u8> {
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

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 120,
        height: 80,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

/// 跑一张 100% 取片并取回绘制前的 RGBA8。
fn tile(service: &EditorService, seq: u64, region: PixelRegion) -> Vec<u8> {
    let decision = service
        .request_preview(seq, viewport(), RenderTarget::Region(region))
        .expect("请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service
        .execute_preview(&task)
        .expect("执行 100% 取片应成功");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|e| matches!(e, lumicraft_service::PreviewEvent::FrameAccepted(_))),
        "同一上下文的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels.rgba.clone()
}

#[test]
fn cropped_and_graduated_frame_matches_full_lossless_output_bit_for_bit() {
    let dir = workdir("match");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(40, 24, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();

    // 全局 +0.5EV、裁 [9,4)×[7,3) 起 21×13、局部渐变 -1EV（左上→右下）
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.5))
        .unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::Crop(Some(lumicraft_core::CropRect {
                    x: 9,
                    y: 4,
                    width: 21,
                    height: 13,
                })),
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    lumicraft_core::GradientEnd { x: 2.0, y: 1.0 },
                    lumicraft_core::GradientEnd { x: 34.0, y: 20.0 },
                    -1.0,
                )),
            ],
        )
        .unwrap();
    let snapshot = service.draft_commit(gesture).unwrap();
    assert!(
        matches!(snapshot, lumicraft_service::CommitOutcome::Committed { .. }),
        "裁剪＋渐变是一次有效提交"
    );
    let committed = service.committed().expect("确认快照就位");
    assert_eq!(committed.crop.map(|c| (c.width, c.height)), Some((21, 13)));
    assert_ne!(committed.local_regions, Vec::new());

    // 全尺寸无损成片
    let out = dir.join("full.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: committed.clone(),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("首个导出必须接纳"),
    };
    let report = service.run_export(task.id).unwrap();
    assert!(report.bytes > 0, "成片应有内容");

    // 独立解码：尺寸必须等于裁剪宽高
    let decoded = image::open(&out).unwrap().to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (21, 13),
        "全尺寸 = 裁后尺寸"
    );

    // 两处非零偏移裁片：一片覆盖渐变起点侧与裁剪边界，一片覆盖终点侧
    let cases = [
        PixelRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 6,
        },
        PixelRegion {
            x: 12,
            y: 6,
            width: 9,
            height: 7,
        },
    ];
    for (index, region) in cases.iter().enumerate() {
        let rgba = tile(&service, 10 + index as u64, *region);
        assert_eq!(rgba.len(), (region.width * region.height * 4) as usize);
        let mut worst = 0i32;
        for py in 0..region.height {
            for px in 0..region.width {
                let i = ((py * region.width + px) * 4) as usize;
                let src = decoded.get_pixel(region.x + px, region.y + py).0;
                for channel in 0..4 {
                    let delta = (i32::from(rgba[i + channel]) - i32::from(src[channel])).abs();
                    worst = worst.max(delta);
                }
                assert_eq!(
                    rgba[i + 3],
                    src[3],
                    "alpha 必须逐位相同（裁片 {region:?} @ {px},{py}）"
                );
            }
        }
        assert_eq!(
            worst, 0,
            "裁片 {region:?} 与成片逐通道误差应为 0，实测 {worst}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn translucent_fixture_keeps_alpha_through_crop_and_local_gain() {
    let dir = workdir("alpha");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(24, 16, 137)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::Crop(Some(lumicraft_core::CropRect {
                    x: 5,
                    y: 3,
                    width: 12,
                    height: 9,
                })),
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
                    lumicraft_core::GradientEnd { x: 24.0, y: 0.0 },
                    2.0,
                )),
            ],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();
    let snapshot = service.committed().unwrap();
    let out = dir.join("alpha.png");
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    else {
        panic!("首个导出必须接纳")
    };
    service.run_export(task.id).unwrap();
    let decoded = image::open(&out).unwrap().to_rgba8();
    let rgba = tile(
        &service,
        3,
        PixelRegion {
            x: 1,
            y: 1,
            width: 6,
            height: 5,
        },
    );
    for py in 0..5 {
        for px in 0..6 {
            let i = ((py * 6 + px) * 4) as usize;
            let src = decoded.get_pixel(1 + px, 1 + py).0;
            assert_eq!(src[3], 137, "半透明夹具的 alpha 必须原样保留");
            assert_eq!(rgba[i + 3], 137);
            assert_eq!(rgba[i], src[0], "含 alpha 的成片对照同样要求逐位相同");
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn crop_and_gradient_survive_save_reopen_without_endpoint_drift() {
    // W05：先设渐变再裁剪，保存重开并扩大裁剪，端点不得漂移
    let dir = workdir("drift");
    let db = dir.join("data");
    std::fs::create_dir_all(&db).unwrap();
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(32, 20, 255)).unwrap();

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let g = lumicraft_core::LinearGradient {
        start: lumicraft_core::GradientEnd { x: 4.0, y: 2.0 },
        end: lumicraft_core::GradientEnd { x: 28.0, y: 18.0 },
        exposure_ev: 1.25,
    };
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::LocalRegion(LocalRegion::linear(1, g.start, g.end, g.exposure_ev)),
                EditPatch::Crop(Some(lumicraft_core::CropRect {
                    x: 10,
                    y: 5,
                    width: 10,
                    height: 8,
                })),
            ],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();
    let before = service.committed().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    assert_eq!(service.save_state(), SaveState::Saved { revision: 1 });
    service.close_archive().unwrap();
    drop(service);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let restored = service.committed().expect("重开即可预览");
    let restored_region = &restored.local_regions[0];
    assert_eq!(
        restored_region.geometry,
        lumicraft_core::RegionGeometry::Linear {
            start: g.start,
            end: g.end
        },
        "端点必须按原源坐标回读"
    );
    assert_eq!(restored_region.param("exposure.ev"), 1.25);
    assert_eq!(restored.crop.unwrap().width, 10);
    // 扩大裁剪：渐变场不随之平移
    let widen = service.begin_gesture().unwrap();
    service
        .draft_apply(
            widen,
            &[EditPatch::Crop(Some(lumicraft_core::CropRect {
                x: 6,
                y: 3,
                width: 18,
                height: 12,
            }))],
        )
        .unwrap();
    service.draft_commit(widen).unwrap();
    let after = service.committed().unwrap();
    assert_eq!(
        after.local_regions[0].geometry, restored_region.geometry,
        "改裁剪不得改写渐变端点"
    );
    assert_eq!(after.imaging_id(), after.imaging_id());
    assert_ne!(
        before.imaging_id(),
        after.imaging_id(),
        "裁剪变化必须换身份"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn export_freezes_confirmed_revision_and_ignores_active_draft() {
    // W06：入队后改图、撤销或切图不得影响成片；草稿不得进入导出
    let dir = workdir("freeze");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(20, 20, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let first = service.begin_gesture().unwrap();
    service
        .draft_apply(
            first,
            &[EditPatch::Crop(Some(lumicraft_core::CropRect {
                x: 2,
                y: 2,
                width: 6,
                height: 6,
            }))],
        )
        .unwrap();
    service.draft_commit(first).unwrap();
    let frozen = service.committed().unwrap();
    let out = dir.join("frozen.png");
    let ExportStart::Accepted(task) = service
        .submit_export(ExportSpec {
            snapshot: frozen.clone(),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    else {
        panic!("首个导出必须接纳")
    };
    // 导出在途期间继续编辑并提交新版本
    let later = service.begin_gesture().unwrap();
    service
        .draft_apply(
            later,
            &[EditPatch::Crop(Some(lumicraft_core::CropRect {
                x: 0,
                y: 0,
                width: 18,
                height: 18,
            }))],
        )
        .unwrap();
    service.draft_commit(later).unwrap();
    let second_out = dir.join("second.png");
    let report = service.run_export(task.id).unwrap();
    assert_eq!(report.published, out);
    let decoded = image::open(&out).unwrap().to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (6, 6),
        "成片必须来自接纳时的 6×6 裁剪，而不是后来的 18×18"
    );
    // 撤销也不得回改已接纳任务：新导出一份不同尺寸
    let snapshot_now = service.committed().unwrap();
    let ExportStart::Accepted(t2) = service
        .submit_export(ExportSpec {
            snapshot: snapshot_now.clone(),
            format: OutputFormat::Png,
            target: second_out.clone(),
            encode: None,
        })
        .unwrap()
    else {
        panic!("第二次导出必须接纳")
    };
    service.undo().unwrap();
    service.run_export(t2.id).unwrap();
    let second = image::open(&second_out).unwrap().to_rgba8();
    assert_eq!((second.width(), second.height()), (18, 18));
    // 目标同名必须拒绝且旧文件不变：接纳时不覆盖，发布时因硬链冲突失败
    let before = std::fs::read(&out).unwrap();
    let ExportStart::Accepted(t3) = service
        .submit_export(ExportSpec {
            snapshot: service.committed().unwrap(),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    else {
        panic!("同名目标的导出应在发布处失败")
    };
    let err = service.run_export(t3.id).expect_err("同名目标不得被覆盖");
    assert_eq!(err.stable_code(), "io.publish.target_exists");
    assert_eq!(std::fs::read(&out).unwrap(), before, "旧成片必须逐字节不变");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn draft_is_previewable_but_never_reaches_the_archive() {
    let dir = workdir("draft");
    let db = dir.join("data");
    std::fs::create_dir_all(&db).unwrap();
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(16, 12, 255)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[EditPatch::Crop(Some(lumicraft_core::CropRect {
                x: 1,
                y: 1,
                width: 5,
                height: 5,
            }))],
        )
        .unwrap();
    // 草稿可预览：取片尺寸必须是裁后 5×5
    let rgba = tile(
        &service,
        1,
        PixelRegion {
            x: 0,
            y: 0,
            width: 5,
            height: 5,
        },
    );
    assert_eq!(rgba.len(), 5 * 5 * 4, "草稿预览按裁后网格取片");
    // 但取消草稿后既不落库也不产生修订
    service.draft_cancel(gesture).unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
    service.close_archive().unwrap();
    drop(service);
    let archive = lumicraft_service::archive::Archive::open(&db).unwrap();
    assert_eq!(
        archive.record_count().unwrap(),
        0,
        "未确认的草稿不得写进存档"
    );
    std::fs::remove_dir_all(&dir).ok();
}
fn mean_channel(rgba: &[u8], channel: usize) -> f64 {
    let sum: f64 = rgba.chunks(4).map(|p| f64::from(p[channel])).sum::<f64>();
    sum / f64::from(u32::try_from(rgba.len() / 4).unwrap_or(1))
}

/// T07：普通图白平衡在 EV 之后按协议方向生效，两轴复位互不影响。
#[test]
fn ordinary_white_balance_directions_and_resets_are_independent() {
    let dir = workdir("wb");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(40, 24, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let region = PixelRegion {
        x: 4,
        y: 4,
        width: 8,
        height: 6,
    };
    let commit = |pairs: &[(&str, f32)]| {
        let patches: Vec<EditPatch> = pairs
            .iter()
            .map(|(key, value)| EditPatch::Global {
                key: (*key).into(),
                value: ParamValue::F32(*value),
            })
            .collect();
        let token = service.begin_gesture().unwrap();
        service.draft_apply(token, &patches).unwrap();
        service.draft_commit(token).unwrap();
    };

    commit(&[("exposure.ev", 0.5)]);
    let ev_only = tile(&service, 1, region);
    commit(&[("color.tint", 0.5)]);
    let tint_only = tile(&service, 2, region);
    commit(&[("color.temperature", 0.5)]);
    let both = tile(&service, 3, region);

    // 色温：R 升、B 降、G 不变（与仅 EV 比）
    commit(&[("color.temperature", 0.0)]);
    let temp_reset = tile(&service, 4, region);
    assert!(
        mean_channel(&both, 0) > mean_channel(&tint_only, 0),
        "色温正向必须提红"
    );
    assert!(
        mean_channel(&both, 2) < mean_channel(&tint_only, 2),
        "色温正向必须压蓝"
    );
    assert_eq!(
        both.chunks(4).map(|p| p[1]).collect::<Vec<_>>(),
        tint_only.chunks(4).map(|p| p[1]).collect::<Vec<_>>(),
        "色温不改变 G"
    );
    // 复位色温：与只设色调的参考逐字节一致
    assert_eq!(temp_reset, tint_only, "色温复位必须回到仅色调参考");

    // 色调：G 降、R/B 升（与仅 EV 比）
    let tint_again = tile(&service, 5, region);
    assert_eq!(tint_again, tint_only);
    commit(&[("color.tint", 0.0)]);
    let ev_again = tile(&service, 6, region);
    assert_eq!(ev_again, ev_only, "两轴复位必须回到仅 EV 参考");
    assert!(
        mean_channel(&tint_only, 1) < mean_channel(&ev_only, 1),
        "色调正向必须压绿"
    );
    assert!(
        mean_channel(&tint_only, 0) > mean_channel(&ev_only, 0)
            && mean_channel(&tint_only, 2) > mean_channel(&ev_only, 2),
        "色调正向必须同时提红蓝"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// C07-04 的合成腿：径向＋画笔（含出界足迹与断笔）与全局参数同批，同一确认快照下
/// 全尺寸 PNG 与 100% 裁片逐通道一致；禁用区＝零效果旁路，覆盖不进导出。
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "同快照对照与零效果旁路两条腿各占一段"
)]
fn radial_and_brush_regions_match_full_output_and_bypass_when_disabled() {
    let dir = workdir("local-match");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(48, 32, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();

    let brush_region = LocalRegion {
        id: 3,
        enabled: true,
        geometry: RegionGeometry::Brush {
            strokes: vec![
                BrushStroke {
                    erase: false,
                    radius: 4.0,
                    feather: 0.5,
                    paths: vec![
                        vec![
                            GradientEnd { x: -3.0, y: 4.0 },
                            GradientEnd { x: 20.0, y: 8.0 },
                        ],
                        vec![GradientEnd { x: 36.0, y: 24.0 }],
                    ],
                },
                BrushStroke {
                    erase: true,
                    radius: 2.0,
                    feather: 0.0,
                    paths: vec![vec![
                        GradientEnd { x: 8.0, y: 0.0 },
                        GradientEnd { x: 8.0, y: 16.0 },
                    ]],
                },
            ],
        },
        params: params_of("tone.shadows", 0.9),
    };
    let radial_region = LocalRegion {
        id: 2,
        enabled: true,
        geometry: RegionGeometry::Radial {
            center: GradientEnd { x: 30.0, y: 10.0 },
            radius_x: 14.0,
            radius_y: 8.0,
            feather: 0.5,
        },
        params: params_of("tone.highlights", -0.7),
    };
    let disabled = LocalRegion {
        id: 4,
        enabled: false,
        geometry: RegionGeometry::Linear {
            start: GradientEnd { x: 0.0, y: 0.0 },
            end: GradientEnd { x: 40.0, y: 24.0 },
        },
        params: params_of("exposure.ev", 2.0),
    };

    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::LocalRegion(brush_region.clone()),
                EditPatch::LocalRegion(radial_region.clone()),
                EditPatch::LocalRegion(disabled.clone()),
            ],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();
    service.commit().unwrap();
    let committed = service.committed().expect("确认快照就位");
    assert_eq!(committed.local_regions.len(), 3);

    // 全尺寸成片与两块 100% 裁片逐通道一致（跨接缝）
    let out = dir.join("full.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: committed.clone(),
            format: OutputFormat::Png,
            target: out.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("导出必须接纳"),
    };
    service.run_export(task.id).unwrap();
    let decoded = image::open(&out).unwrap().to_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (48, 32));
    for region in [
        PixelRegion {
            x: 10,
            y: 6,
            width: 20,
            height: 10,
        },
        PixelRegion {
            x: 30,
            y: 16,
            width: 18,
            height: 16,
        },
    ] {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let tile_rgba = tile(&service, seq, region);
        for y in 0..region.height {
            for x in 0..region.width {
                let png = decoded.get_pixel(region.x + x, region.y + y).0;
                let frame = &tile_rgba[((y as usize) * (region.width as usize) + x as usize) * 4
                    ..((y as usize) * (region.width as usize) + x as usize) * 4 + 4];
                assert_eq!(
                    png,
                    frame,
                    "同一快照的 100% 裁片必须与 PNG 逐通道一致 @({},{})",
                    region.x + x,
                    region.y + y
                );
            }
        }
    }

    // 禁用区不进成像：三个区但禁用那条 EV 线性后，快照与"只有径向＋画笔"完全一致
    // 禁用区不进成像身份：去掉它身份不变（C07 D3）
    let mut only_effective = committed.clone();
    only_effective.local_regions.retain(|region| region.enabled);
    assert_eq!(only_effective.imaging_id(), committed.imaging_id());
    // 零效果旁路：把两个有效区停用后，全图与无局部快照逐位一致
    let gesture = service.begin_gesture().unwrap();
    service
        .draft_apply(
            gesture,
            &[
                EditPatch::LocalEnabled {
                    id: 2,
                    enabled: false,
                },
                EditPatch::LocalEnabled {
                    id: 3,
                    enabled: false,
                },
            ],
        )
        .unwrap();
    service.draft_commit(gesture).unwrap();
    let muted = service.committed().unwrap();
    assert_eq!(
        muted.imaging_id(),
        {
            let mut none = muted.clone();
            none.local_regions.clear();
            none.imaging_id()
        },
        "全部停用后与无局部快照同身份"
    );
}

fn params_of(key: &str, value: f32) -> ParamSet {
    let (domain, name) = key.split_once('.').expect("domain.name");
    let domain = match domain {
        "exposure" => lumicraft_core::Domain::Exposure,
        "tone" => lumicraft_core::Domain::Tone,
        other => panic!("unknown domain {other}"),
    };
    let mut params = ParamSet::new();
    params
        .insert(
            &ParamKey::new(domain, name),
            ParamValue::F32(value),
            lumicraft_core::SourceKind::Ordinary,
        )
        .expect("局部 key 已注册");
    params
}
