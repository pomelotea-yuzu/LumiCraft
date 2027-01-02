use super::edit::{FrameExtrasWireReq, PatchReq, WirePoint, to_patch};
use super::export::{ExportReq, export_session_guard, resolve_export_target};
use super::preview::{ComposeReq, WireCrop, WireFraming, compose_next};
use super::workspace::open_json;
use super::*;

#[test]
fn archive_attach_failure_is_visible_not_silent() {
    let base = std::env::temp_dir().join(format!("lumicraft-c12-archive-{}", std::process::id()));
    let logs = base.join("logs");
    let exports = base.join("exports");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&exports).unwrap();
    let state = ProdState::new(logs, exports);
    state.ensure_archive();
    assert_eq!(
        state.archive_attach_error().as_deref(),
        Some("archive.data_dir_unavailable")
    );
    let out = open_json(&state, Path::new("/not-a-real-source"));
    assert_eq!(out["workspaceId"], json!(""));
    assert_eq!(out["currentPhotoId"], json!(""));
    assert_eq!(out["archive"]["attached"], json!(false));
    assert_eq!(
        out["archive"]["attachError"],
        json!("archive.data_dir_unavailable")
    );
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn panel_specs_generate_four_four_three_three_and_no_discs_for_both_sources() {
    for source in [SourceKind::Ordinary, SourceKind::Raw] {
        let spec = panel_specs(source);
        let groups = spec["groups"].as_array().expect("groups");
        let counts: Vec<usize> = groups
            .iter()
            .map(|g| g["items"].as_array().expect("items").len())
            .collect();
        assert_eq!(
            counts,
            vec![4, 4, 3, 3, 2],
            "{source:?} 分组必须是 4/4/3/3/2"
        );
        let keys: Vec<String> = groups
            .iter()
            .flat_map(|g| g["items"].as_array().unwrap().iter())
            .map(|item| item["key"].as_str().unwrap().to_string())
            .collect();
        // 基础十四项顺序不变，画质两项独立成组（C08 D1）。
        assert_eq!(
            &keys[..lumicraft_core::C05_KEYS.len()],
            lumicraft_core::C05_KEYS.to_vec(),
            "基础十四项顺序即面板顺序"
        );
        assert_eq!(
            &keys[lumicraft_core::C05_KEYS.len()..],
            vec!["detail.sharpen".to_string(), "detail.denoise".to_string()],
            "画质两项独立成组"
        );
        for item in groups
            .iter()
            .flat_map(|g| g["items"].as_array().unwrap().iter())
        {
            let key = item["key"].as_str().unwrap();
            let core = lumicraft_core::spec_for_str(key).expect("已注册");
            assert_eq!(
                item["min"].as_f64().unwrap(),
                f64::from(core.min),
                "{key} min"
            );
            assert_eq!(
                item["max"].as_f64().unwrap(),
                f64::from(core.max),
                "{key} max"
            );
            assert_eq!(
                item["step"].as_f64().unwrap(),
                f64::from(core.step),
                "{key} step"
            );
            assert!(
                !item["label"].as_str().unwrap().is_empty(),
                "{key} 必须有名称"
            );
            assert_eq!(item["applicable"], true, "{key} 两类源都适用");
        }
        // UI05/3.1：圆盘已移除，六个参数仍在上面的 groups 滑杆中。
        let discs = spec["discs"].as_array().expect("discs");
        assert!(discs.is_empty(), "{source:?} 不得下发任何圆盘");
        for key in [
            "color.temperature",
            "exposure.ev",
            "tone.highlights",
            "tone.shadows",
            "color.vibrance",
            "tone.contrast",
        ] {
            assert!(
                keys.iter().any(|k| k == key),
                "{key} 必须仍作为独立滑杆存在"
            );
        }
        // V3-14/3.1：命名蒙版六项光色单独下发，key 顺序与 core 白名单一致，
        // 与旧选区三项无关；名称、范围和单位仍由同一份规格派生。
        let mask_params = spec["maskParams"].as_array().expect("maskParams");
        let mask_keys: Vec<&str> = mask_params
            .iter()
            .map(|item| item["key"].as_str().expect("mask key"))
            .collect();
        assert_eq!(
            mask_keys,
            lumicraft_core::MANUAL_MASK_PARAM_KEYS.to_vec(),
            "{source:?} 蒙版六项顺序与白名单一致"
        );
        for item in mask_params {
            let key = item["key"].as_str().unwrap();
            let core = lumicraft_core::spec_for_str(key).expect("已注册");
            assert!(!item["label"].as_str().unwrap().is_empty(), "{key} 名称");
            assert_eq!(
                item["min"].as_f64().unwrap(),
                f64::from(core.min),
                "{key} min"
            );
            assert_eq!(
                item["max"].as_f64().unwrap(),
                f64::from(core.max),
                "{key} max"
            );
            assert_eq!(
                item["step"].as_f64().unwrap(),
                f64::from(core.step),
                "{key} step"
            );
        }
        assert_eq!(
            spec["sourceKind"],
            match source {
                SourceKind::Ordinary => "ordinary",
                SourceKind::Raw => "raw",
            },
            "源语义由 Rust 返回，不由 UI 推导"
        );
    }
}

#[test]
fn protocol_stage_names_are_fixed() {
    // 固定口径：6.3 报告按这些阶段汇总，改名等于换协议。
    assert_eq!(
        ServiceError::Busy("export").stable_code(),
        "service.busy.export"
    );
    let meta = FrameMeta {
        version: lumicraft_service::FRAME_VERSION,
        source_id: "sha256:abc#png".to_string(),
        view_generation: 1,
        viewport: ViewportSignature {
            width: 2,
            height: 2,
            dpr_milli: 2000,
            pan_x: 0,
            pan_y: 0,
        },
        edit_generation: 1,
        seq: 1,
        plan_id: "p".to_string(),
        width: 2,
        height: 2,
        color_space: "srgb".to_string(),
        accepted: true,
        render_us: 1,
        composition: lumicraft_service::CompositionWire::neutral((2, 2), 1),
        kind: lumicraft_service::FRAME_KIND_COMPOSITE.to_string(),
        activation: 0,
        revision: 1,
        has_layer_transform: false,
        display_generation: 0,
        histogram: None,
        gesture_intent: None,
        gesture_patch_seq: None,
    };
    let bytes = lumicraft_service::frame::encode(&meta, &[0; 16]).unwrap();
    let decoded = lumicraft_service::frame::decode(&bytes).unwrap();
    assert!(decoded.meta.accepted);
    assert_eq!(decoded.meta.color_space, "srgb");
}

#[test]
fn only_a_settled_leave_verdict_allows_the_window_to_close() {
    // 关闭拦截的判定表：等待与失败都必须把窗口留在当前页（W03）。
    assert_eq!(close_action(&LeaveStatus::Free), CloseAction::Allow);
    assert_eq!(close_action(&LeaveStatus::NoSession), CloseAction::Allow);
    assert_eq!(
        close_action(&LeaveStatus::Waiting { revision: 2 }),
        CloseAction::Prevent
    );
    assert_eq!(
        close_action(&LeaveStatus::Blocked {
            revision: 2,
            code: "service.archive.write",
        }),
        CloseAction::Prevent
    );
    // 前端按 status 字符串分支，这里改名等于改协议。
    assert_eq!(
        leave_json(&LeaveStatus::Waiting { revision: 3 })["status"],
        "waiting"
    );
    assert_eq!(
        leave_json(&LeaveStatus::Blocked {
            revision: 3,
            code: "service.archive.write",
        })["code"],
        "service.archive.write"
    );
}

#[test]
fn leave_poll_never_reports_free_while_dirty() {
    // 未落定 ⇒ 绝不能回 free，否则前端会在写入在途时关窗（旧回执放行）。
    let failed = SaveState::Failed {
        revision: 4,
        code: "service.archive.write",
    };
    assert_eq!(
        leave_poll_json(&failed, true, true, Some(4), false, false)["status"],
        "blocked"
    );
    assert_eq!(
        leave_poll_json(
            &SaveState::Saving { revision: 4 },
            true,
            true,
            Some(4),
            false,
            true
        )["status"],
        "waiting"
    );
    assert_eq!(
        leave_poll_json(
            &SaveState::Unsaved { revision: 4 },
            true,
            true,
            Some(4),
            true,
            false
        )["status"],
        "waiting",
        "已排队但 worker 尚未取件仍须等待"
    );
    // 仅未保存、没有待办或在途：保留原恢复选项，不把它当成"有写入可等"。
    assert_eq!(
        leave_poll_json(
            &SaveState::Unsaved { revision: 4 },
            true,
            true,
            Some(4),
            false,
            false
        )["status"],
        "blocked"
    );
    assert_eq!(
        leave_poll_json(
            &SaveState::Saved { revision: 4 },
            false,
            true,
            Some(4),
            false,
            false
        )["status"],
        "free"
    );
    // 未接入存档：没有东西可等，直接可走
    assert_eq!(
        leave_poll_json(&SaveState::Detached, false, true, Some(4), false, false)["status"],
        "free"
    );
}

fn export_req(name: &str, path: Option<&str>, format: &str) -> ExportReq {
    ExportReq {
        output_name: name.to_string(),
        format: format.to_string(),
        session: "b".repeat(64),
        expected_binding: "b".repeat(64),
        activation: 17,
        variant_id: "v-test".to_string(),
        revision: 1,
        revision_token: "r-test".to_string(),
        target_path: path.map(str::to_string),
    }
}

#[test]
fn stale_export_dialog_is_rejected_by_its_own_session() {
    // T30「旧对话框按会话拒绝」的壳层面：令牌在打开对话框前记下，
    // 对话框回来时会话已换图 ⇒ 拒；没有会话 ⇒ 拒；令牌相符 ⇒ 放行。
    let current = "17";
    assert!(export_session_guard(Some(current), current).is_ok());
    assert_eq!(
        export_session_guard(Some("18"), current)
            .unwrap_err()
            .stable_code(),
        "service.stale.export_session",
        "迟到对话框不得替另一张照片接纳"
    );
    assert_eq!(
        export_session_guard(None, current)
            .unwrap_err()
            .stable_code(),
        "service.session.none"
    );
}

#[test]
fn export_target_must_be_absolute_and_match_the_chosen_format() {
    let dir = PathBuf::from("/tmp/lumicraft-export");
    // 没走原生对话框（自动化复跑路径）：落进默认导出目录
    assert_eq!(
        resolve_export_target(&export_req("shot-1", None, "png"), OutputFormat::Png, &dir).unwrap(),
        dir.join("shot-1.png")
    );
    // 对话框给的绝对路径按原样使用（含中文名）
    assert_eq!(
        resolve_export_target(
            &export_req("ignored", Some("/Users/me/Desktop/成片.png"), "png"),
            OutputFormat::Png,
            &dir,
        )
        .unwrap(),
        PathBuf::from("/Users/me/Desktop/成片.png")
    );
    // 用户在对话框里改名改掉扩展名 ⇒ 拒；相对路径（无法定位到用户选的目录）⇒ 拒
    assert_eq!(
        resolve_export_target(
            &export_req("x", Some("/tmp/a.jpg"), "png"),
            OutputFormat::Png,
            &dir
        )
        .unwrap_err()
        .stable_code(),
        "service.fault.target_format_mismatch"
    );
    assert_eq!(
        resolve_export_target(
            &export_req("x", Some("a.png"), "png"),
            OutputFormat::Png,
            &dir
        )
        .unwrap_err()
        .stable_code(),
        "service.fault.target_not_absolute"
    );
    // jpg 与 jpeg 都算 JPEG，不能因为浏览器风格的后缀名差异误拒
    assert!(
        resolve_export_target(
            &export_req("x", Some("/tmp/a.jpeg"), "jpeg"),
            OutputFormat::Jpeg,
            &dir,
        )
        .is_ok()
    );
}

// ---- C06 T08：构图工具的一次操作 ----

fn compose_req(op: &str) -> ComposeReq {
    ComposeReq {
        op: op.to_string(),
        framing: WireFraming {
            quarter_turns: 0,
            angle_tenths: 0,
        },
        crop: None,
        clockwise: true,
        tenths: None,
        from: None,
        to: None,
        aspect: None,
        frame_extras: None,
        p_milli: None,
        q_milli: None,
        zoom_milli: None,
        aspect_milli: None,
        offset_x_milli: None,
        offset_y_milli: None,
        blank: None,
    }
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> WireCrop {
    WireCrop {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn rotate_turns_the_frame_and_carries_the_crop_as_integers() {
    let source = lumicraft_core::Extent::new(400, 300);
    let mut req = compose_req("rotate");
    req.crop = Some(rect(10, 20, 100, 60));
    let (framing, crop, _extras) = compose_next(source, req).unwrap();
    assert_eq!(framing.quarter_turns, 1);
    let crop = crop.expect("有裁框时旋转后仍是裁框");
    // 顺时针：x' = 旧 G 高 − y − h，y' = x，宽高互换
    assert_eq!((crop.x, crop.y), (300 - 20 - 60, 10));
    assert_eq!((crop.width, crop.height), (60, 100));

    // 连续四次回到同一构图与同一裁框
    let mut framing_now = lumicraft_core::Framing::NEUTRAL;
    let mut crop_now = Some(CropRect {
        x: 10,
        y: 20,
        width: 100,
        height: 60,
    });
    for _ in 0..4 {
        let mut req = compose_req("rotate");
        req.framing = WireFraming {
            quarter_turns: framing_now.quarter_turns,
            angle_tenths: framing_now.angle_tenths,
        };
        req.crop = crop_now.map(|c| rect(c.x, c.y, c.width, c.height));
        let (next, next_crop, _extras) = compose_next(source, req).unwrap();
        framing_now = next;
        crop_now = next_crop;
    }
    assert_eq!(framing_now, lumicraft_core::Framing::NEUTRAL);
    assert_eq!(
        crop_now.map(|c| (c.x, c.y, c.width, c.height)),
        Some((10, 20, 100, 60))
    );
}

#[test]
fn angle_changes_reframe_the_crop_and_return_to_zero() {
    let source = lumicraft_core::Extent::new(400, 300);
    let mut req = compose_req("angle");
    req.tenths = Some(200);
    req.crop = Some(rect(10, 10, 380, 280));
    let (framing, crop, _extras) = compose_next(source, req).unwrap();
    assert_eq!(framing.angle_tenths, 200);
    let crop = crop.expect("细转必须有内接裁框");
    // 新裁框必须落在新 G 的源四边形内
    let geometry = lumicraft_core::FrameGeometry::new(source, framing, Some(crop)).unwrap();
    assert!(geometry.contains_crop(crop));
    assert!(crop.width >= 1 && crop.height >= 1);

    // 角度回 0：裁框保留且合法，不强制清空
    let mut back = compose_req("angle");
    back.framing = WireFraming {
        quarter_turns: 0,
        angle_tenths: 200,
    };
    back.tenths = Some(0);
    back.crop = Some(rect(crop.x, crop.y, crop.width, crop.height));
    let (framing, crop, _extras) = compose_next(source, back).unwrap();
    assert_eq!(framing, lumicraft_core::Framing::NEUTRAL);
    assert!(crop.is_some(), "回零不该把用户框丢掉");
}

#[test]
fn level_cancels_the_drawn_slope_and_ignores_direction() {
    let source = lumicraft_core::Extent::new(400, 300);
    let mut req = compose_req("level");
    req.framing = WireFraming {
        quarter_turns: 0,
        angle_tenths: 100,
    };
    // 画一条向右下 5° 的线：当前 +10° 应被抵消到 +5°
    let dx = 100.0f32;
    let dy = dx * 5.0f32.to_radians().tan();
    req.from = Some(WirePoint { x: 50.0, y: 50.0 });
    req.to = Some(WirePoint {
        x: 50.0 + dx,
        y: 50.0 + dy,
    });
    let (framing, _, _extras) = compose_next(source, req).unwrap();
    assert_eq!(framing.angle_tenths, 50);

    // 反向画同一条线结果相同
    let mut reverse = compose_req("level");
    reverse.framing = WireFraming {
        quarter_turns: 0,
        angle_tenths: 100,
    };
    reverse.from = Some(WirePoint {
        x: 150.0,
        y: 50.0 + dy,
    });
    reverse.to = Some(WirePoint { x: 50.0, y: 50.0 });
    let (framing_rev, _, _extras) = compose_next(source, reverse).unwrap();
    assert_eq!(framing_rev.angle_tenths, 50);

    // 退化线段：明确拒绝而不是猜一个角度
    let mut degenerate = compose_req("level");
    degenerate.from = Some(WirePoint { x: 10.0, y: 10.0 });
    degenerate.to = Some(WirePoint { x: 10.0, y: 10.0 });
    assert_eq!(
        compose_next(source, degenerate),
        Err("compose.invalid_line")
    );
}

#[test]
fn aspect_refits_the_current_box_without_growing_it() {
    let source = lumicraft_core::Extent::new(400, 300);
    let mut req = compose_req("aspect");
    req.crop = Some(rect(0, 0, 400, 300));
    req.aspect = Some("16:9".to_string());
    let (framing, crop, _extras) = compose_next(source, req).unwrap();
    assert_eq!(framing, lumicraft_core::Framing::NEUTRAL);
    let crop = crop.unwrap();
    assert_eq!(
        (crop.width, crop.height),
        (400, 225),
        "只缩不放，落最简整数比"
    );
    assert!(crop.x == 0 && crop.y == (300 - 225) / 2, "在框内居中");

    // 当前候选仍是比例锁内的框时原样保留
    let mut again = compose_req("aspect");
    again.crop = Some(rect(crop.x, crop.y, crop.width, crop.height));
    again.aspect = Some("16:9".to_string());
    let (_, same, _extras) = compose_next(source, again).unwrap();
    assert_eq!(
        same.map(|c| (c.x, c.y, c.width, c.height)),
        Some((crop.x, crop.y, 400, 225))
    );
}

#[test]
fn reset_returns_to_the_neutral_full_frame() {
    let source = lumicraft_core::Extent::new(400, 300);
    let mut req = compose_req("reset");
    req.framing = WireFraming {
        quarter_turns: 2,
        angle_tenths: -150,
    };
    req.crop = Some(rect(10, 10, 50, 40));
    let (framing, crop, _extras) = compose_next(source, req).unwrap();
    assert_eq!(framing, lumicraft_core::Framing::NEUTRAL);
    assert_eq!(crop, None);
    // 未知操作明确报错，不静默返回原值
    assert_eq!(
        compose_next(source, compose_req("magnify")),
        Err("compose.unknown_op")
    );
}

#[test]
fn geometry_transform_on_uncropped_frame_fits_and_resets_cleanly() {
    let source = lumicraft_core::Extent::new(1260, 1890);
    let mut req = compose_req("perspective");
    req.p_milli = Some(100);
    req.q_milli = Some(0);
    let (framing, crop, extras) = compose_next(source, req).unwrap();
    let extras = extras.expect("透视扩展段");
    let crop = crop.expect("无裁框的透视应收进有效四边形");
    assert!(
        lumicraft_core::FrameGeometry::new_extras(
            source,
            framing,
            Some(crop),
            Some(extras.clone())
        )
        .is_ok(),
        "自动收进的裁框必须通过文档几何校验"
    );
    assert!(
        crop.width < source.width,
        "透视后整幅网格需要收窄才能无空白"
    );

    // 单项复位回到中性时，一并撤回自动补出的裁框，恢复整幅无框。
    let mut reset = compose_req("perspective");
    reset.framing = WireFraming {
        quarter_turns: framing.quarter_turns,
        angle_tenths: framing.angle_tenths,
    };
    reset.crop = Some(rect(crop.x, crop.y, crop.width, crop.height));
    reset.frame_extras = Some(FrameExtrasWireReq {
        version: Some(extras.version),
        flip_h: extras.flip_h,
        flip_v: extras.flip_v,
        perspective_p_milli: extras.perspective_p_milli,
        perspective_q_milli: extras.perspective_q_milli,
        aspect_milli: extras.aspect_milli,
        zoom_milli: extras.zoom_milli,
        offset_x_milli: extras.offset_x_milli,
        offset_y_milli: extras.offset_y_milli,
        blank: Some("crop".to_string()),
    });
    reset.p_milli = Some(0);
    reset.q_milli = Some(0);
    let (_, reset_crop, reset_extras) = compose_next(source, reset).unwrap();
    assert_eq!(reset_crop, None, "复位后裁框应回到整幅无框");
    assert!(reset_extras.is_none_or(|extras| extras.is_neutral()));

    // 缩小时同样收进有效画面，不能直接写满整幅网格。
    let mut zoom = compose_req("zoom");
    zoom.zoom_milli = Some(700);
    let (framing, crop, extras) = compose_next(source, zoom).unwrap();
    let extras = extras.expect("缩放扩展段");
    let crop = crop.expect("缩小后的有效画面内应收出裁框");
    assert!(crop.width < source.width && crop.height < source.height);
    assert!(
        lumicraft_core::FrameGeometry::new_extras(source, framing, Some(crop), Some(extras))
            .is_ok()
    );
}

#[test]
fn compose_request_accepts_camel_case_milli_fields() {
    let req: ComposeReq = serde_json::from_value(json!({
        "op": "perspective",
        "framing": { "quarterTurns": 0, "angleTenths": 0 },
        "crop": null,
        "pMilli": 120,
        "qMilli": -40,
        "zoomMilli": 1300,
        "aspectMilli": 1100,
        "offsetXMilli": 20,
        "offsetYMilli": -30
    }))
    .unwrap();
    assert_eq!(req.p_milli, Some(120));
    assert_eq!(req.q_milli, Some(-40));
    assert_eq!(req.zoom_milli, Some(1300));
    assert_eq!(req.aspect_milli, Some(1100));
    assert_eq!(req.offset_x_milli, Some(20));
    assert_eq!(req.offset_y_milli, Some(-30));
}

// ---- C06 T09：曲线的线上补丁 ----

#[test]
fn curve_patches_map_the_channel_and_reset_to_null() {
    let req: PatchReq = serde_json::from_value(json!({
        "kind": "curve",
        "channel": "blue",
        "curve": { "points": [
            { "x": 0, "y": 0 },
            { "x": 2048, "y": 2600 },
            { "x": 4096, "y": 4096 }
        ] }
    }))
    .unwrap();
    match to_patch(req).unwrap() {
        EditPatch::Curve { channel, curve } => {
            assert_eq!(channel, lumicraft_core::CurveChannel::Blue);
            let points = curve.expect("带上点才是修改").points;
            assert_eq!(points.len(), 3);
            assert_eq!((points[1].x, points[1].y), (2048, 2600));
        }
        other => panic!("必须是曲线补丁：{other:?}"),
    }
    // null 点集 = 重置该通道（与"不设置"同义）
    let reset: PatchReq = serde_json::from_value(json!({
        "kind": "curve",
        "channel": "rgb",
        "curve": null
    }))
    .unwrap();
    assert!(matches!(
        to_patch(reset).unwrap(),
        EditPatch::Curve {
            channel: lumicraft_core::CurveChannel::Rgb,
            curve: None
        }
    ));
    // 未知通道明确拒绝，不猜成 rgb
    let bad: PatchReq = serde_json::from_value(json!({
        "kind": "curve",
        "channel": "magenta",
        "curve": null
    }))
    .unwrap();
    assert_eq!(to_patch(bad), Err("curve patch needs a known channel"));
}

// ---- C06 T10：颜色混合的线上补丁 ----

#[test]
fn mix_patches_map_the_band_and_reset_to_neutral() {
    let req: PatchReq = serde_json::from_value(json!({
        "kind": "mix",
        "band": "blue",
        "adjust": { "hueShift": -12, "saturation": 20, "lightness": -5 }
    }))
    .unwrap();
    match to_patch(req).unwrap() {
        EditPatch::ColorBand { band, adjust } => {
            assert_eq!(band, lumicraft_core::HueBand::Blue);
            assert_eq!(adjust.hue_shift, -12);
            assert_eq!(adjust.saturation, 20);
            assert_eq!(adjust.lightness, -5);
        }
        other => panic!("必须是单色域补丁：{other:?}"),
    }
    // null = 重置该色域；与三轴全零同义，且只改这一域
    let reset: PatchReq = serde_json::from_value(json!({
        "kind": "mix",
        "band": "magenta",
        "adjust": null
    }))
    .unwrap();
    assert_eq!(
        to_patch(reset).unwrap(),
        EditPatch::ColorBand {
            band: lumicraft_core::HueBand::Magenta,
            adjust: lumicraft_core::BandAdjust::NEUTRAL,
        }
    );
}

#[test]
fn mix_patches_reject_unknown_bands_and_out_of_range_axes() {
    let bad: PatchReq = serde_json::from_value(json!({
        "kind": "mix",
        "band": "teal",
        "adjust": null
    }))
    .unwrap();
    assert_eq!(to_patch(bad), Err("mix patch needs a known band"));
    // 协议层早拒越界，不让坏值进账本再等文档校验
    let wide: PatchReq = serde_json::from_value(json!({
        "kind": "mix",
        "band": "red",
        "adjust": { "hueShift": 31, "saturation": 0, "lightness": 0 }
    }))
    .unwrap();
    assert_eq!(to_patch(wide), Err("mix patch axes out of range"));
    let wide: PatchReq = serde_json::from_value(json!({
        "kind": "mix",
        "band": "red",
        "adjust": { "hueShift": 0, "saturation": 101, "lightness": 0 }
    }))
    .unwrap();
    assert_eq!(to_patch(wide), Err("mix patch axes out of range"));
}
#[test]
fn local_patches_map_ids_geometry_and_params() {
    let region: PatchReq = serde_json::from_value(json!({
        "kind": "localRegion",
        "id": 5,
        "enabled": false,
        "geometry": { "kind": "radial", "center": { "x": 20.0, "y": 10.0 },
                      "radius_x": 8.0, "radius_y": 4.0, "feather": 0.5 },
        "params": { "exposure.ev": 0.75, "tone.highlights": -0.5 }
    }))
    .unwrap();
    match to_patch(region).unwrap() {
        EditPatch::LocalRegion(region) => {
            assert_eq!(region.id, 5);
            assert!(!region.enabled);
            match region.geometry {
                lumicraft_core::RegionGeometry::Radial {
                    center,
                    radius_x,
                    radius_y,
                    feather,
                } => {
                    assert_eq!((center.x, center.y), (20.0, 10.0));
                    assert_eq!((radius_x, radius_y, feather), (8.0, 4.0, 0.5));
                }
                other => panic!("必须是径向几何：{other:?}"),
            }
            assert_eq!(region.param("exposure.ev"), 0.75);
            assert_eq!(region.param("tone.highlights"), -0.5);
        }
        other => panic!("必须是选区补丁：{other:?}"),
    }
    let stroke: PatchReq = serde_json::from_value(json!({
        "kind": "localRegion",
        "id": 6,
        "geometry": { "kind": "brush", "strokes": [
            { "erase": false, "radius": 12.0, "feather": 0.5,
              "paths": [ [ { "x": -2.0, "y": 3.0 }, { "x": 9.0, "y": 4.0 } ],
                         [ { "x": 8.0, "y": 1.0 } ] ] }
        ] }
    }))
    .unwrap();
    match to_patch(stroke).unwrap() {
        EditPatch::LocalRegion(region) => {
            assert!(region.enabled, "缺省即启用");
            let lumicraft_core::RegionGeometry::Brush { strokes } = &region.geometry else {
                panic!("必须是画笔几何");
            };
            assert_eq!(strokes[0].paths.len(), 2, "断笔必须保留为两条子路径");
            assert_eq!(
                strokes[0].paths[0][0].x, -2.0,
                "出界点原样上交，由 core 校验"
            );
        }
        other => panic!("必须是选区补丁：{other:?}"),
    }
}

#[test]
fn local_scalar_patches_map_to_param_enable_and_remove() {
    let param: PatchReq = serde_json::from_value(json!({
        "kind": "localParam", "id": 3, "key": "tone.shadows", "value": 0.5
    }))
    .unwrap();
    assert_eq!(
        to_patch(param).unwrap(),
        EditPatch::LocalParam {
            id: 3,
            key: "tone.shadows".into(),
            value: ParamValue::F32(0.5),
        }
    );
    let enable: PatchReq = serde_json::from_value(json!({
        "kind": "localEnabled", "id": 3, "enabled": true
    }))
    .unwrap();
    assert_eq!(
        to_patch(enable).unwrap(),
        EditPatch::LocalEnabled {
            id: 3,
            enabled: true
        }
    );
    let remove: PatchReq = serde_json::from_value(json!({
        "kind": "localRemove", "id": 3
    }))
    .unwrap();
    assert_eq!(to_patch(remove).unwrap(), EditPatch::LocalRemove { id: 3 });
}

#[test]
fn local_patches_reject_bad_keys_and_missing_fields() {
    let bad_key: PatchReq = serde_json::from_value(json!({
        "kind": "localParam", "id": 3, "key": "color.saturation", "value": 1.0
    }))
    .unwrap();
    // 协议层只查形状；白名单在账本层拒绝（value 仍按 f32 带上）
    match to_patch(bad_key).unwrap() {
        EditPatch::LocalParam { key, .. } => assert_eq!(key, "color.saturation"),
        other => panic!("必须是局部参数补丁：{other:?}"),
    }
    let no_id: PatchReq = serde_json::from_value(json!({ "kind": "localRemove" })).unwrap();
    assert_eq!(to_patch(no_id), Err("localRemove patch needs id"));
    let no_geometry: PatchReq =
        serde_json::from_value(json!({ "kind": "localRegion", "id": 1 })).unwrap();
    assert_eq!(
        to_patch(no_geometry),
        Err("localRegion patch needs geometry")
    );
    let non_finite = serde_json::from_value::<PatchReq>(json!({
        "kind": "localParam", "id": 3, "key": "exposure.ev", "value": "NaN"
    }))
    .expect_err("非数值 value 必须在解析层被拒");
    assert!(
        non_finite.to_string().contains("invalid type"),
        "非数值 value 必须在解析层被拒: {non_finite}"
    );
    let unknown_geometry = serde_json::from_value::<PatchReq>(json!({
        "kind": "localRegion", "id": 1, "geometry": { "kind": "magic" }
    }))
    .expect_err("未知几何必须被拒");
    assert!(
        unknown_geometry.to_string().contains("unknown variant"),
        "未知几何必须被拒: {unknown_geometry}"
    );
}

#[test]
fn boot_gate_blocks_attach_after_failed_upgrade_and_preserves_old_library() {
    let base = std::env::temp_dir().join(format!(
        "lumicraft-v327-boot-gate-upgrade-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let workspace = data.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let logs = base.join("logs");
    let exports = base.join("exports");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&exports).unwrap();
    // 不可解释的旧档库：启动升级被拒，必须保留原字节且不新建空库。
    let db = workspace.join(lumicraft_service::archive::DB_FILE_NAME);
    std::fs::write(&db, b"not-a-valid-old-library").unwrap();
    let state = ProdState::new(logs, exports);
    state.set_data_dir(data.clone());
    let gate = state.run_boot_checks(&data).expect("升级失败应设启动门槛");
    assert_eq!(gate.stage, "upgrade");
    assert!(gate.code.contains("backup.rejected"), "{}", gate.code);
    // 从正式入口继续尝试接库：不得迁移、替换或新建库。
    state.ensure_archive();
    assert!(!state.service.archive_attached());
    assert_eq!(
        state.archive_attach_error().as_deref(),
        Some(gate.code.as_str())
    );
    assert_eq!(std::fs::read(&db).unwrap(), b"not-a-valid-old-library");
    assert!(!workspace.join(".c29-restore").exists());
    let out = open_json(&state, Path::new("/not-a-real-source"));
    assert_eq!(out["archive"]["attached"], json!(false));
    assert_eq!(out["archive"]["attachError"], json!(gate.code));
    // 重试仍受阻：原因不变，库文件不动。
    let again = state.run_boot_checks(&data).expect("仍未恢复时保持受阻");
    assert_eq!(again.code, gate.code);
    state.ensure_archive();
    assert_eq!(std::fs::read(&db).unwrap(), b"not-a-valid-old-library");
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn boot_gate_blocks_undecidable_restore_and_retry_after_repair() {
    let base = std::env::temp_dir().join(format!(
        "lumicraft-v327-boot-gate-restore-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let workspace = data.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let logs = base.join("logs");
    let exports = base.join("exports");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&exports).unwrap();
    // 先造一份有效的当前结构库，再留下损坏的切换记录（归属未决）。
    drop(lumicraft_service::archive::Archive::open(&workspace).unwrap());
    let db = workspace.join(lumicraft_service::archive::DB_FILE_NAME);
    let before = std::fs::read(&db).unwrap();
    let restore_dir = workspace.join(".c29-restore");
    std::fs::create_dir_all(&restore_dir).unwrap();
    std::fs::write(restore_dir.join("prepare.json"), b"{broken").unwrap();
    let state = ProdState::new(logs, exports);
    state.set_data_dir(data.clone());
    let gate = state.run_boot_checks(&data).expect("不可裁决应设启动门槛");
    assert_eq!(gate.stage, "restore");
    assert!(gate.code.contains("undecidable"), "{}", gate.code);
    state.ensure_archive();
    assert!(!state.service.archive_attached());
    assert_eq!(
        state.archive_attach_error().as_deref(),
        Some(gate.code.as_str())
    );
    assert_eq!(
        std::fs::read(&db).unwrap(),
        before,
        "原库不得被替换或初始化"
    );
    // 修复记录后从正式入口重试：门槛解除并可正常接库。
    std::fs::remove_dir_all(&restore_dir).unwrap();
    assert!(state.run_boot_checks(&data).is_none());
    assert!(state.archive_attach_error().is_none());
    state.ensure_archive();
    assert!(state.service.archive_attached());
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn boot_resolves_prepared_switch_before_attach() {
    use lumicraft_service::backup::switch::{SwitchHooks, SwitchPlan, install, prepare};
    let base = std::env::temp_dir().join(format!(
        "lumicraft-v327-boot-prepared-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let workspace = data.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let logs = base.join("logs");
    let exports = base.join("exports");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&exports).unwrap();
    drop(lumicraft_service::archive::Archive::open(&workspace).unwrap());
    let db = workspace.join(lumicraft_service::archive::DB_FILE_NAME);
    let old_bytes = std::fs::read(&db).unwrap();
    // 模拟“已安装候选、提交记录发布前中断”：安装后删掉提交记录。
    let candidate = data.join("candidate.sqlite3");
    std::fs::write(&candidate, b"candidate-before-commit").unwrap();
    let plan = SwitchPlan {
        op_id: "upg-prepared".to_string(),
        workspace_dir: workspace.clone(),
        staged_snapshot: candidate,
        candidate_sha: lumicraft_service::backup::file_sha256(&data.join("candidate.sqlite3"))
            .unwrap(),
        had_original: true,
        original_sha: Some(lumicraft_service::backup::file_sha256(&db).unwrap()),
        checkpoint_verified: true,
    };
    prepare(&plan).unwrap();
    install(&plan, &SwitchHooks::default()).unwrap();
    std::fs::remove_file(workspace.join(".c29-restore/commit.json")).unwrap();
    assert_eq!(std::fs::read(&db).unwrap(), b"candidate-before-commit");
    let state = ProdState::new(logs, exports);
    state.set_data_dir(data.clone());
    // 启动裁决自动回退到旧库并解出门槛，之后可正常接库。
    assert!(state.run_boot_checks(&data).is_none());
    assert_eq!(std::fs::read(&db).unwrap(), old_bytes);
    state.ensure_archive();
    assert!(state.service.archive_attached());
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn preview_scheduler_owns_slot_replaces_pending_and_hands_off_latest() {
    use std::collections::HashMap;
    use std::sync::{Arc, Condvar, Mutex};

    struct Gate {
        open: Mutex<bool>,
        cv: Condvar,
    }
    impl Gate {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                open: Mutex::new(false),
                cv: Condvar::new(),
            })
        }
        fn wait(&self) {
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.cv.wait(open).unwrap();
            }
        }
        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }
    let gates: Arc<Mutex<HashMap<u64, Arc<Gate>>>> = Arc::new(Mutex::new(HashMap::new()));
    let calls: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let g = Arc::clone(&gates);
    let c = Arc::clone(&calls);
    let scheduler = Arc::new(super::preview::PreviewScheduler::with_runner(Box::new(
        move |req: super::preview::PreviewReq, _request_us| {
            let seq = req.seq;
            c.lock().unwrap().push(seq);
            let gate = {
                let mut map = g.lock().unwrap();
                map.entry(seq).or_insert_with(Gate::new).clone()
            };
            gate.wait();
            Err(ServiceError::Fault("test.done"))
        },
    )));
    let req = |seq: u64| super::preview::PreviewReq {
        seq,
        view_generation: 1,
        viewport: super::preview::WireViewport {
            width: 8,
            height: 8,
            dpr_milli: 1000,
            pan_x: 0,
            pan_y: 0,
        },
        mode: "fit".to_string(),
        region_width: 0,
        region_height: 0,
        observe: "after".to_string(),
        x: 0,
        y: 0,
        width: 8,
        height: 8,
        composition_id: "c".to_string(),
        edit_generation: 1,
        activation: None,
        display_target: "srgb".to_string(),
        display_generation: 0,
        edr_headroom: None,
        gesture_intent: None,
        diagnose_exposure: false,
        diagnose_gamut: false,
        blur_candidate: false,
        background_candidate: false,
        background_candidate_generation: 0,
        generative_candidate_generation: 0,
    };
    let wait_calls = |target: usize| {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while Instant::now() < deadline {
            if calls.lock().unwrap().len() >= target {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("worker did not start in time: {calls:?}");
    };

    // 旧命令占住执行槽（可跨过界面截止继续运行）。
    let rx1 = scheduler.submit(req(1), None);
    wait_calls(1);
    // 占用时提交 B：只登记待办，不开始准备/执行。
    let mut rx2 = scheduler.submit(req(2), None);
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(
        *calls.lock().unwrap(),
        vec![1],
        "执行槽占用时不并行执行待办"
    );
    assert!(rx2.try_recv().is_err(), "待办 B 等待执行槽");
    // 提交 C 替换待办 B：B 立即收到受控作废结果，不会随后执行。
    let mut rx3 = scheduler.submit(req(3), None);
    assert!(
        matches!(
            rx2.try_recv(),
            Ok(Err(ServiceError::Stale("preview_superseded")))
        ),
        "被替换的待办应立即回传作废结果"
    );
    assert!(rx3.try_recv().is_err(), "最新待办 C 仍等待执行槽");
    // 旧命令 1 完成：回传其结果，并由同一调度消费最新待办 3（不执行 2）。
    gates.lock().unwrap().get(&1).unwrap().open();
    assert!(
        matches!(
            rx1.blocking_recv(),
            Ok(Err(ServiceError::Fault("test.done")))
        ),
        "旧命令应正常结算"
    );
    wait_calls(2);
    assert_eq!(*calls.lock().unwrap(), vec![1, 3], "只有最新待办随后执行");
    gates.lock().unwrap().get(&3).unwrap().open();
    assert!(
        matches!(
            rx3.blocking_recv(),
            Ok(Err(ServiceError::Fault("test.done")))
        ),
        "最新待办应正常结算"
    );
    // 槽释放后新请求可再次占用。
    let rx4 = scheduler.submit(req(4), None);
    wait_calls(3);
    assert_eq!(*calls.lock().unwrap(), vec![1, 3, 4]);
    gates.lock().unwrap().get(&4).unwrap().open();
    assert!(matches!(
        rx4.blocking_recv(),
        Ok(Err(ServiceError::Fault("test.done")))
    ));
}

#[test]
fn mock_generative_transport_returns_decodable_png_and_no_query() {
    use lumicraft_service::generative::{GenerativeOperation, GenerativeTransport};

    let transport = generative::MockGenerativeTransport::new();
    for (operation, expected) in [
        (GenerativeOperation::Erase, [220, 70, 60]),
        (GenerativeOperation::Replace, [70, 180, 220]),
        (GenerativeOperation::Background, [90, 200, 110]),
        (GenerativeOperation::Outpaint, [220, 180, 60]),
    ] {
        let request = lumicraft_service::generative::GenerativeRequest {
            operation,
            prompt: "mock".to_string(),
            model: "gpt-image-2.5-sunburst".to_string(),
            quality: "low".to_string(),
            size: "32x24".to_string(),
            image_png: None,
            mask_png: None,
            api_key: String::new(),
        };
        let outcome = transport.submit(&request, &|| false);
        let lumicraft_service::generative::GenerativeSubmitOutcome::Ready(reply) = outcome else {
            panic!("模拟传输应返回确定性图像");
        };
        let decoded = image::load_from_memory(&reply.image_bytes)
            .unwrap()
            .to_rgba8();
        assert_eq!((decoded.width(), decoded.height()), (32, 24));
        let pixel = decoded.get_pixel(4, 4).0;
        assert_eq!([pixel[0], pixel[1], pixel[2]], expected);
        assert!(reply.request_id.starts_with("mock-req-"));
    }
    assert!(matches!(
        transport.query("mock-req-1", &|| false),
        lumicraft_service::generative::GenerativeQueryOutcome::Pending
    ));
}
