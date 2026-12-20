//! T29：100% 与无损 PNG 像素对照（B08）。
//!
//! 三条腿，互不替代：
//! 1. **两类源**（普通图＋真 RAW）：确认「盘值＋质感项＋非零裁剪＋局部」后，
//!    用服务层生产预览票据取两块非零偏移的 100% 区域（内部源块界＋裁剪边缘），
//!    与独立解码的确认导出 PNG 对应处逐通道最大差 0；成片尺寸＝裁剪；
//!    `imaging_id` 跨目标恒定、`plan_id` 随目标变；草稿不影响导出、
//!    源变化按 `source_changed` 拒绝；效果锚点非零差。
//! 2. **合成半透明夹具**：同一对照另验精确 alpha（含分数 alpha）。
//! 3. **真 GUI（另一脚本）**：确认状态写入 GUI 存档根，真 GUI 重开同图恢复同状态
//!    后导出的 PNG 与服务导出逐字节一致——不用截图、Canvas 回读或状态栏补像素。
//!
//! 真 GUI 支路：确认状态落进 `~/Library/Application Support/app.lumicraft.prototype/
//! workspace`（GUI 应用的存档根），运行 GUI 前必须先退出应用（存档独占打开）。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{LocalRegion, ParamValue, PixelRegion, RenderPlan, RenderTarget};
use lumicraft_service::{
    CropRect, EditPatch, EditorService, ExportSpec, ExportStart, GradientEnd, LinearGradient,
    OutputFormat, PreviewDecision, PreviewEvent, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// 十四项全局参数（归零用）。
const ALL_KEYS: [&str; 14] = [
    "exposure.ev",
    "color.temperature",
    "color.tint",
    "tone.brightness",
    "tone.highlights",
    "tone.shadows",
    "tone.whites",
    "tone.blacks",
    "tone.contrast",
    "color.vibrance",
    "color.saturation",
    "detail.texture",
    "detail.clarity",
    "detail.dehaze",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let bytes = std::fs::read(path).expect("读样片");
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(&bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn out_dir() -> PathBuf {
    let dir = repo_root().join("artifacts/c05-verification/t29");
    std::fs::create_dir_all(&dir).expect("输出目录");
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 64,
        height: 48,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

/// 请求并执行一张 100% 预览票，完成接纳后返回绘制前 RGBA8。
fn capture(service: &EditorService, seq: u64, region: PixelRegion) -> lumicraft_io::Srgb8 {
    let decision = service
        .request_preview(seq, viewport(), RenderTarget::Region(region))
        .expect("请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("执行应成功");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "同一上下文的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels
}

fn set_params(service: &EditorService, pairs: &[(&str, f64)]) {
    for (key, value) in pairs {
        service
            .set_param(key, ParamValue::F32(*value as f32))
            .unwrap_or_else(|e| panic!("参数 {key} 应被接纳: {e}"));
    }
}

/// 单一显式手势原子提交「盘值＋裁剪＋局部」：手势草稿从确认文档起步，
/// 隐式 `set_param` 草稿会被新手势取代，不能混用两条写入路径。
fn apply_state(
    service: &EditorService,
    globals: &[(&str, f64)],
    crop: Option<CropRect>,
    gradient: Option<LinearGradient>,
) {
    let mut patches: Vec<EditPatch> = globals
        .iter()
        .map(|(key, value)| EditPatch::Global {
            key: (*key).to_string(),
            value: ParamValue::F32(*value as f32),
        })
        .collect();
    patches.push(EditPatch::Crop(crop));
    if let Some(gradient) = gradient {
        patches.push(EditPatch::LocalRegion(LocalRegion::linear(
            1,
            gradient.start,
            gradient.end,
            gradient.exposure_ev,
        )));
    }
    let gesture = service.begin_gesture().expect("登记手势");
    service
        .draft_apply(gesture, &patches)
        .expect("状态批应被接纳");
    service.draft_commit(gesture).expect("确认状态批");
    service.commit().expect("提交状态批");
}

fn export_png(service: &EditorService, target: &Path) -> (Vec<u8>, String) {
    let snapshot = service.committed().expect("已提交快照");
    let start = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .expect("导出入场");
    let ExportStart::Accepted(task) = start else {
        panic!("首个导出必须接纳");
    };
    let result = service.run_export(task.id).expect("导出应成功");
    (std::fs::read(target).expect("读成片"), result.plan_id)
}

/// 票据帧与独立解码成片的对应区域逐通道最大差（含 alpha）。
fn max_channel_diff(
    frame: &lumicraft_io::Srgb8,
    decoded: &image::RgbaImage,
    region: PixelRegion,
) -> u32 {
    let mut worst = 0u32;
    for y in 0..region.height {
        for x in 0..region.width {
            let i = ((y * region.width + x) * 4) as usize;
            let png = decoded.get_pixel(region.x + x, region.y + y).0;
            for (ch, expected) in png.iter().enumerate() {
                let d = i32::from(frame.rgba[i + ch]).abs_diff(i32::from(*expected));
                worst = worst.max(d);
            }
        }
    }
    worst
}

fn save_frame(frame: &lumicraft_io::Srgb8, path: &Path) {
    let img = image::RgbaImage::from_fn(frame.width, frame.height, |x, y| {
        let i = ((y * frame.width + x) * 4) as usize;
        image::Rgba([
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ])
    });
    img.save(path).expect("写票据帧");
}

fn frames_differ(a: &lumicraft_io::Srgb8, decoded: &image::RgbaImage, region: PixelRegion) -> bool {
    for y in 0..region.height {
        for x in 0..region.width {
            let i = ((y * region.width + x) * 4) as usize;
            let png = decoded.get_pixel(region.x + x, region.y + y).0;
            if a.rgba[i..i + 4] != png {
                return true;
            }
        }
    }
    false
}

/// 单个源 的完整对照：状态 → 两块 100% 票据 → 确认导出 → 逐通道差 0 →
/// 草稿不影响导出 → 效果锚点非零差 → 恢复确认状态（GUI 恢复支路的落点）。
#[allow(clippy::too_many_arguments)]
fn run_source_parity(
    service: &EditorService,
    tag: &str,
    source: &Path,
    globals: &[(&str, f64)],
    crop: CropRect,
    gradient: LinearGradient,
    regions: [PixelRegion; 2],
    record: &mut serde_json::Map<String, serde_json::Value>,
) {
    let dir = out_dir();
    println!(
        "T29[{tag}] sha256={} path={}",
        sha256_of(source),
        source.display()
    );
    service.open(source).expect("打开源");
    let restored = service.committed().expect("已提交快照").revision;

    apply_state(service, globals, Some(crop), Some(gradient));
    let snap = service.committed().expect("已提交快照");
    println!(
        "T29[{tag}] 确认 r{} dev={} img={}",
        snap.revision,
        &snap.develop_key()[..12],
        &snap.imaging_id()[..12]
    );

    // 两块非零偏移 100% 票据（内部源块界＋裁剪边缘）。
    let mut region_records = Vec::new();
    let mut frames = Vec::new();
    for (i, region) in regions.iter().enumerate() {
        let frame = capture(service, (i + 1) as u64, *region);
        let plan = RenderPlan::compile(&snap, RenderTarget::Region(*region)).expect("编译");
        let full_plan = RenderPlan::compile(&snap, RenderTarget::Full).expect("编译");
        assert_ne!(plan.plan_id, full_plan.plan_id, "换目标必须换计划身份");
        let name = format!("{tag}-r{i}.png");
        save_frame(&frame, &dir.join(&name));
        frames.push(frame);
        region_records.push(serde_json::json!({
            "name": if i == 0 { "内部源块界" } else { "裁剪边缘" },
            "crop_space": [region.x, region.y, region.width, region.height],
            "source_space": [
                crop.x + region.x,
                crop.y + region.y,
                region.width,
                region.height
            ],
            "seq": i + 1,
            "plan_id": plan.plan_id,
            "frame": format!("t29/{name}"),
        }));
    }

    // 确认导出 → 独立解码 → 两块区域逐通道最大差 0；成片尺寸＝裁剪。
    let export_path = dir.join(format!("service-{tag}.png"));
    let (export_bytes, export_plan) = export_png(service, &export_path);
    let decoded = image::load_from_memory(&export_bytes)
        .expect("独立解码成片")
        .to_rgba8();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (crop.width, crop.height),
        "成片尺寸必须等于裁剪"
    );
    for (i, region) in regions.iter().enumerate() {
        let worst = max_channel_diff(&frames[i], &decoded, *region);
        assert_eq!(worst, 0, "{tag} 区域 {i} 与独立解码成片最大通道差必须为 0");
    }
    println!(
        "T29[{tag}] 两块 100% 票据 vs 独立解码导出逐通道差 0，成片 {}×{}",
        decoded.width(),
        decoded.height()
    );

    // 源变化拒绝：改写同路径文件后导出必须报 source_changed（临时副本，不动原片）。
    // （在真片上只做只读导出；改写用例放在合成腿，见 run_alpha_parity。）

    // 草稿不影响导出：活跃草稿下导出仍是确认修订的像素。
    service
        .set_param("exposure.ev", ParamValue::F32(3.0))
        .expect("草稿应被接纳");
    let draft_target = dir.join(format!("service-{tag}-draft.png"));
    let (draft_bytes, _) = export_png(service, &draft_target);
    assert_eq!(draft_bytes, export_bytes, "活跃草稿不得影响导出像素");
    let _ = std::fs::remove_file(&draft_target);
    let back = globals
        .iter()
        .find(|(key, _)| *key == "exposure.ev")
        .map_or(0.0, |(_, v)| *v);
    set_params(service, &[("exposure.ev", back)]);
    service.commit().expect("回到确认值");

    // 效果锚点非零差：零值版导出与确认版在同一区域必须有差异（保留裁剪）。
    let zeros = ALL_KEYS.map(|key| (key, 0.0));
    apply_state(service, zeros.as_slice(), Some(crop), None);
    let neutral_path = dir.join(format!("service-{tag}-neutral.png"));
    let (neutral_bytes, _) = export_png(service, &neutral_path);
    let neutral_decoded = image::load_from_memory(&neutral_bytes)
        .expect("独立解码零值成片")
        .to_rgba8();
    assert_eq!(
        (neutral_decoded.width(), neutral_decoded.height()),
        (crop.width, crop.height)
    );
    assert!(
        frames.iter().enumerate().any(|(i, frame)| frames_differ(
            frame,
            &neutral_decoded,
            regions[i]
        )),
        "{tag} 效果锚点必须非零差"
    );
    println!("T29[{tag}] 零值锚点导出存在非零差（效果真实参与对照）");

    // 恢复确认状态：GUI 支路从这里恢复（同值同身份，不重复显影）。
    apply_state(service, globals, Some(crop), Some(gradient));
    let restored_snap = service.committed().expect("已提交快照");
    assert_eq!(
        restored_snap.imaging_id(),
        snap.imaging_id(),
        "恢复后内容身份必须与确认状态一致"
    );
    let saved_state = service.flush_saves(Duration::from_secs(30));
    println!("T29 flush={saved_state:?}");
    let saved = service.committed().expect("已提交快照").revision;
    println!("T29[{tag}] 存档落定 r{saved}（GUI 支路恢复此状态）");

    record.insert(
        tag.to_string(),
        serde_json::json!({
            "source_sha256": sha256_of(source),
            "restored_revision": restored,
            "committed_revision": snap.revision,
            "final_revision": saved,
            "imaging_id": snap.imaging_id(),
            "develop_key": snap.develop_key(),
            "crop": [crop.x, crop.y, crop.width, crop.height],
            "gradient": {
                "start": [gradient.start.x, gradient.start.y],
                "end": [gradient.end.x, gradient.end.y],
                "exposure_ev": gradient.exposure_ev,
            },
            "globals": globals,
            "regions": region_records,
            "export": {
                "adjusted": format!("t29/service-{tag}.png"),
                "neutral": format!("t29/service-{tag}-neutral.png"),
                "plan_id": export_plan,
                "size": [crop.width, crop.height],
            },
        }),
    );
}

/// 合成半透明夹具：同一对照另验精确 alpha 与源变化拒绝（用临时副本与隔离存档）。
#[allow(clippy::too_many_lines)]
fn run_alpha_parity(record: &mut serde_json::Map<String, serde_json::Value>) {
    let dir = out_dir();
    let source = repo_root().join("artifacts/c05-fixtures/c05_alpha_canonical_o6.png");
    assert!(source.exists(), "缺少半透明夹具: {}", source.display());
    let work = workdir("alpha");
    let copy = work.join("alpha_o6.png");
    std::fs::copy(&source, &copy).expect("复制夹具");
    let service = EditorService::new();
    service
        .attach_archive(&work.join("workspace"))
        .expect("接隔离存档");
    service.open(&copy).expect("打开夹具");
    let (ew, eh) = service.open_info().expect("已打开会话").effective_size;
    println!("T29[alpha] sha256={} 显示 {}×{}", sha256_of(&copy), ew, eh);

    set_params(&service, &[("exposure.ev", 0.3), ("detail.texture", 0.4)]);
    let gesture = service.begin_gesture().expect("登记手势");
    service
        .draft_apply(
            gesture,
            &[EditPatch::LocalRegion(LocalRegion::linear(
                1,
                GradientEnd {
                    x: ew as f32 * 0.1,
                    y: eh as f32 * 0.1,
                },
                GradientEnd {
                    x: ew as f32 * 0.9,
                    y: eh as f32 * 0.9,
                },
                -0.5,
            ))],
        )
        .expect("局部应被接纳");
    service.draft_commit(gesture).expect("确认局部");
    let snap = service.commit().expect("提交夹具状态");

    let regions = [
        PixelRegion {
            x: ew / 8,
            y: eh / 8,
            width: 160,
            height: 120,
        },
        // 覆盖 semi_anchor(260,124)、edge_alpha1e5(290,130)、transparent_hidden(304,130)。
        PixelRegion {
            x: 180,
            y: 64,
            width: 140,
            height: 120,
        },
    ];
    let mut frames = Vec::new();
    for (i, region) in regions.iter().enumerate() {
        let frame = capture(&service, (i + 1) as u64, *region);
        save_frame(&frame, &dir.join(format!("alpha-r{i}.png")));
        frames.push(frame);
    }
    let export_path = dir.join("service-alpha.png");
    let (export_bytes, export_plan) = export_png(&service, &export_path);
    let decoded = image::load_from_memory(&export_bytes)
        .expect("独立解码成片")
        .to_rgba8();
    assert_eq!((decoded.width(), decoded.height()), (ew, eh));
    for (i, region) in regions.iter().enumerate() {
        let worst = max_channel_diff(&frames[i], &decoded, *region);
        assert_eq!(
            worst, 0,
            "alpha 区域 {i} 最大通道差必须为 0（含精确 alpha）"
        );
    }
    // 分数 alpha 确实参与对照：区域内存在非 0/255 的 alpha 码值。
    let fractional = frames.iter().any(|frame| {
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| (1..=254).contains(&px[3]))
    });
    assert!(fractional, "半透明夹具必须有分数 alpha 参与对照");

    // manifest 锚点的精确 alpha：semi_anchor 32896/65535 → 128，transparent_hidden → A=0 且 RGB=0。
    let fixtures = serde_json::from_str::<serde_json::Value>(
        &std::fs::read_to_string(repo_root().join("fixtures/expected/c05_fixture_manifest.json"))
            .expect("读 manifest"),
    )
    .expect("解析 manifest");
    let frame = &frames[1];
    for landmark in fixtures["fixtures"]["alpha_canonical_o6"]["landmarks"]
        .as_array()
        .expect("landmarks")
    {
        let (lx, ly) = (
            landmark["display_xy"][0].as_u64().expect("x") as u32,
            landmark["display_xy"][1].as_u64().expect("y") as u32,
        );
        if lx < regions[1].x
            || ly < regions[1].y
            || lx >= regions[1].x + regions[1].width
            || ly >= regions[1].y + regions[1].height
        {
            continue;
        }
        let a16 = landmark["codes_rgba16"][3].as_u64().expect("a16") as u32;
        let expected_a8 = ((a16 * 255 + 32767) / 65535) as u8;
        let i = (((ly - regions[1].y) * regions[1].width + (lx - regions[1].x)) * 4) as usize;
        assert_eq!(
            frame.rgba[i + 3],
            expected_a8,
            "{} 的输出 alpha 必须精确",
            landmark["id"].as_str().expect("id")
        );
        if a16 == 0 {
            assert!(
                frame.rgba[i] == 0 && frame.rgba[i + 1] == 0 && frame.rgba[i + 2] == 0,
                "transparent_hidden 的 RGB 必须恒零"
            );
        }
        println!(
            "T29[alpha] 锚点 {} a8={}（期望 {expected_a8}）",
            landmark["id"].as_str().expect("id"),
            frame.rgba[i + 3]
        );
    }

    // 源变化拒绝：改写临时副本后导出必须报 source_changed（入场或执行期拒都算）。
    std::fs::write(&copy, b"not an image anymore").expect("改写副本");
    let snapshot = service.committed().expect("已提交快照");
    let reject_code = match service.submit_export(ExportSpec {
        snapshot,
        format: OutputFormat::Png,
        target: work.join("should-not-exist.png"),
        encode: None,
    }) {
        Err(e) => Some(e.stable_code()),
        Ok(ExportStart::Accepted(task)) => {
            service.run_export(task.id).err().map(|e| e.stable_code())
        }
        Ok(_) => panic!("第二个导出不该 Busy"),
    };
    let rejected = reject_code
        .as_deref()
        .is_some_and(|code| code.contains("source_changed"));
    assert!(rejected, "源变化必须被拒绝: {reject_code:?}");
    println!("T29[alpha] 源变化导出被拒（source_changed）");

    let _ = service.flush_saves(Duration::from_secs(10));
    record.insert(
        "alpha".to_string(),
        serde_json::json!({
            "source_sha256": sha256_of(&copy),
            "display_size": [ew, eh],
            "committed_revision": snap.revision,
            "imaging_id": snap.imaging_id(),
            "regions": regions.iter().map(|r| serde_json::json!([r.x, r.y, r.width, r.height])).collect::<Vec<_>>(),
            "export": { "plan_id": export_plan, "size": [ew, eh] },
        }),
    );
    std::fs::remove_dir_all(&work).ok();
}

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t29-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("临时目录");
    dir
}

#[test]
#[ignore = "真实样片＋GUI 存档根：需 datasets 两张原片与 c05 半透明夹具；运行前退出 GUI 应用"]
#[allow(clippy::too_many_lines)]
fn pixel_parity_tickets_exports_and_gui_archive() {
    let _ = std::fs::remove_dir_all(out_dir());
    let mut record = serde_json::Map::new();
    let gui_workspace = std::env::var("HOME")
        .map(|home| {
            Path::new(&home).join("Library/Application Support/app.lumicraft.prototype/workspace")
        })
        .expect("HOME");
    assert!(
        gui_workspace.exists(),
        "缺少 GUI 存档根 {}（先运行过桌面原型）",
        gui_workspace.display()
    );

    // 普通图（3712×5568 显示，方向 6）：盘值＋质感＋非零裁剪＋局部。
    let ordinary = repo_root().join("datasets/proto-photos/DSC_0055.JPG");
    assert!(ordinary.exists(), "缺少普通图: {}", ordinary.display());
    let service = EditorService::new();
    service
        .attach_archive(&gui_workspace)
        .expect("接 GUI 存档根（GUI 应用必须未运行）");
    run_source_parity(
        &service,
        "ordinary",
        &ordinary,
        &[
            ("exposure.ev", 0.8),
            ("color.temperature", 0.3),
            ("tone.contrast", 0.25),
            ("color.vibrance", 0.3),
            ("detail.texture", 0.5),
        ],
        CropRect {
            x: 300,
            y: 500,
            width: 2400,
            height: 1600,
        },
        LinearGradient {
            start: GradientEnd { x: 400.0, y: 600.0 },
            end: GradientEnd {
                x: 3000.0,
                y: 4800.0,
            },
            exposure_ev: -0.8,
        },
        [
            // (180,100)→源 (480,600)：跨 x=512 源块界。
            PixelRegion {
                x: 180,
                y: 100,
                width: 128,
                height: 96,
            },
            // 贴裁剪右缘。
            PixelRegion {
                x: 2336,
                y: 700,
                width: 64,
                height: 96,
            },
        ],
        &mut record,
    );

    // 真 RAW（5568×3712 显示，方向 1）。GUI 支路的文件面板默认落在
    // proto-photos（上一张图的目录），故用同内容副本路径，让面板 type-select 可达。
    let raw_registered = repo_root().join("datasets/raw-samples/_DSC3073.NEF");
    assert!(
        raw_registered.exists(),
        "缺少 RAW: {}",
        raw_registered.display()
    );
    let raw = repo_root().join("datasets/proto-photos/_DSC3073.NEF");
    std::fs::copy(&raw_registered, &raw).expect("复制 RAW 到面板目录");
    run_source_parity(
        &service,
        "raw",
        &raw,
        &[
            ("exposure.ev", 0.5),
            ("color.temperature", -0.2),
            ("color.vibrance", 0.25),
            ("detail.clarity", 0.4),
        ],
        CropRect {
            x: 600,
            y: 400,
            width: 3000,
            height: 2000,
        },
        LinearGradient {
            start: GradientEnd { x: 800.0, y: 500.0 },
            end: GradientEnd {
                x: 4200.0,
                y: 3000.0,
            },
            exposure_ev: -0.6,
        },
        [
            // (350,150)→源 (950,550)：跨 x=1024 源块界。
            PixelRegion {
                x: 350,
                y: 150,
                width: 128,
                height: 96,
            },
            // 贴裁剪右缘。
            PixelRegion {
                x: 2936,
                y: 900,
                width: 64,
                height: 96,
            },
        ],
        &mut record,
    );

    // 合成半透明夹具（隔离存档＋临时副本）。
    run_alpha_parity(&mut record);

    let path = out_dir().join("record.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&record).expect("序列化"),
    )
    .expect("写记录");
    println!("T29 记录落盘 {}", path.display());
}
