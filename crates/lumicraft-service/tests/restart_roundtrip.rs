//! T31：真实重开与旧版读回（B09）。三条腿，互不替代：
//!
//! 1. **服务层十四项往返**（`real_samples_fourteen_item_roundtrip_and_restart`）：
//!    两类源各自十四项非零向量＋独立裁剪＋局部渐变，落盘后丢掉服务实例重开
//!    （存档是持久化边界；真进程重启由 GUI 支路承担）、A→B→A、改一项再重开；
//!    重开后的导出与**独立重建同状态**的参考导出逐字节一致——其余项完好由字节相等证明。
//! 2. **C04 旧档像素等价**（`real_c04_legacy_pixel_equivalence_then_migrate`）：
//!    新构建只读打开 T02 旧档，同坐标区域像素与 C04 基线 `frame.rgba` 逐字节一致
//!    （普通图区域含半透明锚点，alpha 一并比对）；随后迁移落新标签，副本交旧构建门禁。
//! 3. **GUI 存档根写入**（`write_gui_archive_fourteen_item_states_and_references`）：
//!    把同样的十四项状态写进 GUI 存档根并算出确认状态的参考成片，
//!    供 `tools/t31-gui.py` 的真进程重启支路恢复与比对（GUI 侧以重启前后
//!    自身的导出逐字节一致为判据，避免跨二进制浮点编译差）。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::similar_names,
    clippy::too_many_lines
)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lumicraft_core::{ImagingSnapshot, LocalRegion, ParamValue, PixelRegion, RenderTarget};
use lumicraft_service::{
    ArchiveNote, CropRect, EditDocument, EditPatch, EditorService, ExportSpec, ExportStart,
    GradientEnd, LinearGradient, OutputFormat, PreviewDecision, PreviewEvent, SaveState,
    ViewportSignature,
};

/// 十四项稳定 key（发布后不改名）。
const KEYS: [&str; 14] = [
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

/// 两类源的可区分十四项非零向量（互不相同，范围内）。
const ORDINARY_GLOBALS: [(&str, f64); 14] = [
    ("exposure.ev", 0.8),
    ("color.temperature", 0.3),
    ("color.tint", -0.15),
    ("tone.brightness", 0.2),
    ("tone.highlights", -0.4),
    ("tone.shadows", 0.35),
    ("tone.whites", 0.25),
    ("tone.blacks", -0.3),
    ("tone.contrast", 0.15),
    ("color.vibrance", 0.45),
    ("color.saturation", -0.2),
    ("detail.texture", 0.5),
    ("detail.clarity", -0.35),
    ("detail.dehaze", 0.3),
];
const RAW_GLOBALS: [(&str, f64); 14] = [
    ("exposure.ev", 0.5),
    ("color.temperature", -0.25),
    ("color.tint", 0.2),
    ("tone.brightness", -0.3),
    ("tone.highlights", 0.35),
    ("tone.shadows", -0.4),
    ("tone.whites", 0.15),
    ("tone.blacks", 0.4),
    ("tone.contrast", -0.2),
    ("color.vibrance", 0.3),
    ("color.saturation", 0.25),
    ("detail.texture", -0.3),
    ("detail.clarity", 0.45),
    ("detail.dehaze", -0.25),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(PathBuf::from)
        .expect("repo root")
}

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("missing env {name}")))
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut out = String::new();
    for byte in Sha256::digest(std::fs::read(path).expect("读源").as_slice()) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    use std::sync::atomic::Ordering;
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-t31-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("临时目录");
    dir
}

#[derive(Debug, PartialEq, Clone)]
struct Row {
    revision: i64,
    document: String,
    image_versions: String,
    document_schema: i64,
    source_sha256: String,
}

fn rows(db: &Path) -> Vec<Row> {
    let conn = rusqlite::Connection::open(db).expect("打开存档库");
    let mut stmt = conn
        .prepare(
            "SELECT revision, document, image_versions, document_schema, source_sha256
               FROM photo_edit ORDER BY photo_id",
        )
        .expect("查询存档行");
    stmt.query_map([], |r| {
        Ok(Row {
            revision: r.get(0)?,
            document: r.get(1)?,
            image_versions: r.get(2)?,
            document_schema: r.get(3)?,
            source_sha256: r.get(4)?,
        })
    })
    .expect("读存档行")
    .collect::<Result<Vec<_>, _>>()
    .expect("存档行")
}

/// 单一显式手势原子提交「十四项＋裁剪＋局部」（沿 `pixel_parity` 的双提交口径）。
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
    match gradient {
        Some(gradient) => patches.push(EditPatch::LocalRegion(LocalRegion::linear(
            1,
            gradient.start,
            gradient.end,
            gradient.exposure_ev,
        ))),
        None => patches.push(EditPatch::LocalRemove { id: 1 }),
    }
    let gesture = service.begin_gesture().expect("登记手势");
    service
        .draft_apply(gesture, &patches)
        .expect("状态批应被接纳");
    service.draft_commit(gesture).expect("确认状态批");
    service.commit().expect("提交状态批");
}

fn export_png(service: &EditorService, target: &Path) -> Vec<u8> {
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
    service.run_export(task.id).expect("导出应成功");
    std::fs::read(target).expect("读成片")
}

/// 从文档读一项全局值（缺省视为 0）。
fn global_value(document: &EditDocument, key: &str) -> f32 {
    document
        .global
        .iter()
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| v.as_f32())
        .unwrap_or(0.0)
}

/// 逐项核对十四项恢复值（精确 f32 相等）。
fn assert_globals(document: &EditDocument, globals: &[(&str, f64)], what: &str) {
    assert_eq!(globals.len(), KEYS.len(), "{what}: 十四项必须整组登记");
    for (key, want) in globals {
        let got = global_value(document, key);
        assert_eq!(
            got, *want as f32,
            "{what}: {key} 恢复值 {got} ≠ 确认值 {}",
            *want as f32
        );
    }
}

fn capture(service: &EditorService, seq: u64, region: PixelRegion) -> lumicraft_io::Srgb8 {
    let viewport = ViewportSignature {
        width: region.width,
        height: region.height,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    };
    let decision = service
        .request_preview(seq, viewport, RenderTarget::Region(region))
        .expect("预览应被接纳");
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
        "帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels
}

struct SourcePlan {
    tag: &'static str,
    path: PathBuf,
    globals: &'static [(&'static str, f64)],
    crop: CropRect,
    gradient: LinearGradient,
}

/// 腿 1：十四项往返、A→B→A、改一项再重开，导出与独立参考逐字节一致。
#[test]
#[ignore = "真实样片：需 C05_ORDINARY 与 C05_RAW 指向登记的原片"]
fn real_samples_fourteen_item_roundtrip_and_restart() {
    let ordinary = env_path("C05_ORDINARY");
    let raw = env_path("C05_RAW");
    let plans = [
        SourcePlan {
            tag: "ordinary",
            path: ordinary,
            globals: &ORDINARY_GLOBALS,
            crop: CropRect {
                x: 300,
                y: 500,
                width: 2400,
                height: 1600,
            },
            gradient: LinearGradient {
                start: GradientEnd { x: 400.0, y: 600.0 },
                end: GradientEnd {
                    x: 3000.0,
                    y: 4800.0,
                },
                exposure_ev: -0.8,
            },
        },
        SourcePlan {
            tag: "raw",
            path: raw,
            globals: &RAW_GLOBALS,
            crop: CropRect {
                x: 600,
                y: 400,
                width: 3000,
                height: 2000,
            },
            gradient: LinearGradient {
                start: GradientEnd { x: 800.0, y: 500.0 },
                end: GradientEnd {
                    x: 4200.0,
                    y: 3000.0,
                },
                exposure_ev: -0.6,
            },
        },
    ];

    // 计划里的端点是按 RAW 竖幅写的；先按每张源的有效尺寸等比钳进图内，
    // 方向与过渡比例不变，之后所有腿（写入、断言、独立参考）都用这份钳过的几何。
    let plans: Vec<SourcePlan> = plans
        .into_iter()
        .map(|mut plan| {
            let probe = EditorService::new();
            probe.open(&plan.path).expect("探测源尺寸");
            let (width, height) = probe.open_info().expect("有效尺寸").effective_size;
            let k = ((f64::from(width) - 1.0) / f64::from(plan.gradient.end.x))
                .min((f64::from(height) - 1.0) / f64::from(plan.gradient.end.y))
                .min(1.0);
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "端点坐标远小于 2^24，缩放后落回 u32/f32 精确"
            )]
            let scale = k.max(0.0) as f32;
            plan.gradient = LinearGradient {
                start: GradientEnd {
                    x: plan.gradient.start.x * scale,
                    y: plan.gradient.start.y * scale,
                },
                end: GradientEnd {
                    x: plan.gradient.end.x * scale,
                    y: plan.gradient.end.y * scale,
                },
                exposure_ev: plan.gradient.exposure_ev,
            };
            plan
        })
        .collect();

    let work = workdir("roundtrip");
    let ws = work.join("workspace");
    let db = ws.join("lumicraft.edits.sqlite3");

    // 第一段：同一存档写入两个源的可区分状态。
    let mut committed: Vec<(ImagingSnapshot, EditDocument)> = Vec::new();
    {
        let svc = EditorService::new();
        svc.attach_archive(&ws).expect("接隔离存档");
        for plan in &plans {
            svc.open(&plan.path).expect("打开源");
            apply_state(&svc, plan.globals, Some(plan.crop), Some(plan.gradient));
            let saved = svc.flush_saves(Duration::from_secs(30));
            assert!(
                matches!(saved, SaveState::Saved { .. }),
                "{tag} 状态必须落盘: {saved:?}",
                tag = plan.tag
            );
            println!(
                "T31[{}] 确认落盘 r{} sha={}",
                plan.tag,
                svc.committed().expect("快照").revision,
                &sha256_of(&plan.path)[..12]
            );
            committed.push((
                svc.committed().expect("快照"),
                svc.document().expect("文档"),
            ));
        }
        svc.close_archive().expect("关存档");
    }
    let rows_before = rows(&db);
    assert_eq!(rows_before.len(), 2, "两源各一行");

    // 第二段：丢掉实例重开（服务层「退出进程」），A→B→A。
    let svc = EditorService::new();
    svc.attach_archive(&ws).expect("重接存档");
    let mut first_pass_bytes: Vec<Vec<u8>> = Vec::new();
    for (plan, (snap0, doc0)) in plans.iter().zip(committed.iter()) {
        svc.open(&plan.path).expect("重开源");
        assert!(
            matches!(
                svc.archive_note(),
                Some(ArchiveNote::Restored { revision: 1 })
            ),
            "{tag} 必须按存档恢复 r1: {:?}",
            svc.archive_note(),
            tag = plan.tag
        );
        assert_eq!(svc.undo_depth(), 1, "V3-02 重开保留一步新构建提交历史");
        let doc = svc.document().expect("恢复文档");
        assert_eq!(
            &doc,
            doc0,
            "{tag}: 恢复文档必须与确认文档一致",
            tag = plan.tag
        );
        assert_globals(&doc, plan.globals, plan.tag);
        assert_eq!(
            doc.crop,
            Some(plan.crop),
            "{tag}: 裁剪必须恢复",
            tag = plan.tag
        );
        let region = &doc.local_regions[0];
        assert_eq!(
            region.geometry,
            lumicraft_core::RegionGeometry::Linear {
                start: plan.gradient.start,
                end: plan.gradient.end,
            },
            "{tag}: 局部渐变必须恢复",
            tag = plan.tag
        );
        assert_eq!(region.param("exposure.ev"), plan.gradient.exposure_ev);
        let snap = svc.committed().expect("恢复快照");
        assert_eq!(
            snap.imaging_id(),
            snap0.imaging_id(),
            "{tag}: 内容身份必须保持",
            tag = plan.tag
        );
        let bytes = export_png(&svc, &work.join(format!("restart-{}.png", plan.tag)));
        println!(
            "T31[{}] 重开导出 {} B（r{}）",
            plan.tag,
            bytes.len(),
            snap.revision
        );
        first_pass_bytes.push(bytes);
    }
    // A→B→A：切走再切回，A 的状态与像素都不变。
    svc.open(&plans[0].path).expect("切回 A");
    {
        let doc = svc.document().expect("A 文档");
        assert_eq!(&doc, &committed[0].1, "A→B→A 后 A 文档必须原样");
        assert_globals(&doc, plans[0].globals, "A→B→A");
        let bytes = export_png(&svc, &work.join("roundtrip-back.png"));
        assert_eq!(
            bytes, first_pass_bytes[0],
            "A→B→A 后导出必须逐字节一致（无跨图状态）"
        );
    }

    // 第三段：改一项（A 的 EV +0.1）→ 落盘 → 再重开。
    {
        let token = svc.begin_gesture().expect("手势");
        svc.draft_apply(
            token,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(ORDINARY_GLOBALS[0].1 as f32 + 0.1),
            }],
        )
        .expect("改一项");
        svc.draft_commit(token).expect("确认");
        let saved = svc.flush_saves(Duration::from_secs(30));
        assert!(matches!(saved, SaveState::Saved { .. }), "改项必须落盘");
        svc.close_archive().expect("关存档");
    }
    let rows_after_edit = rows(&db);
    assert_eq!(rows_after_edit[0].revision, rows_before[0].revision + 1);
    assert_eq!(
        rows_after_edit[0].document_schema,
        rows_before[0].document_schema
    );
    assert_eq!(
        rows_after_edit[0].source_sha256,
        rows_before[0].source_sha256
    );
    assert_eq!(rows_after_edit[1], rows_before[1], "未编辑的 B 行不得变化");

    let svc3 = EditorService::new();
    svc3.attach_archive(&ws).expect("三次重接存档");
    svc3.open(&plans[0].path).expect("三次重开 A");
    assert!(matches!(
        svc3.archive_note(),
        Some(ArchiveNote::Restored { revision: 2 })
    ));
    let doc3 = svc3.document().expect("三次恢复文档");
    assert_eq!(
        global_value(&doc3, "exposure.ev"),
        ORDINARY_GLOBALS[0].1 as f32 + 0.1,
        "被改的一项必须恢复新值"
    );
    for (key, want) in ORDINARY_GLOBALS.iter().skip(1) {
        assert_eq!(
            global_value(&doc3, key),
            *want as f32,
            "其余项不得受改项影响: {key}"
        );
    }
    assert_eq!(doc3.crop, Some(plans[0].crop));
    assert_eq!(
        doc3.local_regions[0].geometry,
        lumicraft_core::RegionGeometry::Linear {
            start: plans[0].gradient.start,
            end: plans[0].gradient.end,
        }
    );
    assert_eq!(
        doc3.local_regions[0].param("exposure.ev"),
        plans[0].gradient.exposure_ev
    );
    let bytes_edited = export_png(&svc3, &work.join("edited.png"));

    // 独立参考：无存档服务按期望状态重建同内容并导出，必须与重开导出逐字节一致。
    let svc_ref = EditorService::new();
    svc_ref.open(&plans[0].path).expect("参考服务开源");
    let mut edited_globals: Vec<(&str, f64)> = ORDINARY_GLOBALS.to_vec();
    edited_globals[0].1 += 0.1;
    apply_state(
        &svc_ref,
        &edited_globals,
        Some(plans[0].crop),
        Some(plans[0].gradient),
    );
    let bytes_ref = export_png(&svc_ref, &work.join("reference-edited.png"));
    assert_eq!(
        bytes_edited, bytes_ref,
        "重开＋改一项的导出必须与独立重建同状态的参考逐字节一致"
    );
    println!(
        "T31[ordinary] 改项重开导出 == 独立参考（{} B）",
        bytes_edited.len()
    );
    svc3.close_archive().ok();
    std::fs::remove_dir_all(&work).ok();
}

/// 腿 2：C04 旧档在新构建下的只读像素等价 + 迁移落新标签。
#[test]
#[ignore = "需 C05_LEGACY_DB（T02 旧档）、C05_BASELINE_DIR（基线 frame）与两类源路径"]
fn real_c04_legacy_pixel_equivalence_then_migrate() {
    let legacy = env_path("C05_LEGACY_DB");
    let baseline = env_path("C05_BASELINE_DIR");
    let out = env_path("C05_MIGRATED_OUT");
    let ordinary = env_path("C05_ORDINARY");
    let raw = env_path("C05_RAW");

    let work = workdir("legacy");
    let ws = work.join("workspace");
    std::fs::create_dir_all(&ws).expect("工作区");
    let db = ws.join("lumicraft.edits.sqlite3");
    std::fs::copy(&legacy, &db).expect("复制旧档");

    let cases = [
        ("ordinary", &ordinary, "ordinary-frame"),
        ("raw", &raw, "raw-frame"),
    ];
    for (tag, source, frame_dir) in cases {
        let summary: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(baseline.join(frame_dir).join("summary.json"))
                .expect("读基线 summary"),
        )
        .expect("解析 summary");
        let region_arr = summary["region"].as_array().expect("region");
        let region = PixelRegion {
            x: region_arr[0].as_u64().expect("x") as u32,
            y: region_arr[1].as_u64().expect("y") as u32,
            width: region_arr[2].as_u64().expect("w") as u32,
            height: region_arr[3].as_u64().expect("h") as u32,
        };
        let baseline_rgba =
            std::fs::read(baseline.join(frame_dir).join("frame.rgba")).expect("读基线帧");

        let rows_before = rows(&db);
        let svc = EditorService::new();
        svc.attach_archive(&ws).expect("接旧档");
        svc.open(source).expect("打开旧档源");
        assert!(
            matches!(
                svc.archive_note(),
                Some(ArchiveNote::Restored { revision: 6 })
            ),
            "{tag}: C04 旧档必须恢复 r6: {:?}",
            svc.archive_note(),
            tag = tag
        );
        assert_eq!(svc.undo_depth(), 0, "旧档重开不带历史");

        // 同坐标 100% 区域：新构建像素必须与 C04 基线逐字节一致（含半透明锚点的 alpha）。
        let frame = capture(&svc, 1, region);
        assert_eq!((frame.width, frame.height), (region.width, region.height));
        assert_eq!(
            frame.rgba.as_slice(),
            baseline_rgba.as_slice(),
            "{tag}: 新构建与 C04 基线的同坐标像素必须逐字节一致（含半透明锚点 alpha）"
        );
        println!(
            "T31[{tag}] 区域 ({},{},{}, {}) 与 C04 基线逐字节一致（{} B，含 alpha）",
            region.x,
            region.y,
            region.width,
            region.height,
            baseline_rgba.len()
        );
        // 只读渲染不写库。
        assert_eq!(rows(&db), rows_before, "只读渲染不得写库");

        // 迁移：各改一项 EV，落新标签。
        let ev = global_value(&svc.document().expect("文档"), "exposure.ev");
        let token = svc.begin_gesture().expect("手势");
        svc.draft_apply(
            token,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(ev + 0.05),
            }],
        )
        .expect("迁移批");
        svc.draft_commit(token).expect("确认迁移");
        let saved = svc.flush_saves(Duration::from_secs(30));
        assert!(matches!(saved, SaveState::Saved { .. }), "迁移必须落盘");
        svc.close_archive().expect("关存档");
    }

    let rows_after = rows(&db);
    assert_eq!(rows_after.len(), 2);
    for (row, old) in rows_after.iter().zip(rows(&legacy).iter()) {
        assert_eq!(row.revision, old.revision + 1, "恰推进一版");
        assert!(
            row.image_versions.contains("\"engine\":\"0.4.0\""),
            "迁移后必须写当前标签: {}",
            row.image_versions
        );
        assert_eq!(old.document_schema, 1, "旧记录是 schema 1");
        assert_eq!(row.document_schema, 3, "迁移后落当前文档版本");
        assert_eq!(row.source_sha256, old.source_sha256);
    }
    std::fs::copy(&db, &out).expect("写出迁移副本");
    println!("T31 迁移副本 {}", out.display());
    std::fs::remove_dir_all(&work).ok();
}

/// 腿 3：把同样的十四项状态写进 GUI 存档根，并算出确认状态的参考成片。
/// 运行前必须退出 GUI 应用（存档独占打开）。
#[test]
#[ignore = "写 GUI 存档根：需先退出桌面原型应用"]
fn write_gui_archive_fourteen_item_states_and_references() {
    let photos = repo_root().join("artifacts/c05-verification/t31-photos");
    std::fs::create_dir_all(&photos).expect("照片目录");
    let out = repo_root().join("artifacts/c05-verification/t31");
    std::fs::create_dir_all(&out).expect("输出目录");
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

    let ordinary_src = repo_root().join("datasets/proto-photos/DSC_0055.JPG");
    let raw_src = repo_root().join("datasets/raw-samples/_DSC3073.NEF");
    // 唯一命名：与目录里可能存在的同名 JPEG 孪生（_DSC3073.JPG）彻底区分，
    // 文件面板 type-select 输入全名必中。
    let ordinary = photos.join("T31_ordinary_DSC0055.JPG");
    let raw = photos.join("T31_raw_DSC3073.NEF");
    std::fs::copy(&ordinary_src, &ordinary).expect("复制普通图");
    std::fs::copy(&raw_src, &raw).expect("复制 RAW");

    let plans = [
        (
            "ordinary",
            ordinary,
            &ORDINARY_GLOBALS,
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
        ),
        (
            "raw",
            raw,
            &RAW_GLOBALS,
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
        ),
    ];

    let svc = EditorService::new();
    svc.attach_archive(&gui_workspace).expect("接 GUI 存档根");
    let mut record = serde_json::Map::new();
    for (tag, source, globals, crop, gradient) in plans {
        svc.open(&source).expect("打开源");
        apply_state(&svc, globals, Some(crop), Some(gradient));
        let saved = svc.flush_saves(Duration::from_secs(30));
        assert!(matches!(saved, SaveState::Saved { .. }), "{tag} 必须落盘");
        let snap = svc.committed().expect("快照");
        let target = out.join(format!("service-{tag}.png"));
        let _ = std::fs::remove_file(&target);
        let bytes = export_png(&svc, &target);
        println!(
            "T31[{tag}] GUI 存档根落定 r{}，参考成片 {} B",
            snap.revision,
            bytes.len()
        );
        record.insert(
            tag.to_string(),
            serde_json::json!({
                "source": source.display().to_string(),
                "source_sha256": sha256_of(&source),
                "revision": snap.revision,
                "imaging_id": snap.imaging_id(),
                "crop": [crop.x, crop.y, crop.width, crop.height],
                "gradient": {
                    "start": [gradient.start.x, gradient.start.y],
                    "end": [gradient.end.x, gradient.end.y],
                    "exposure_ev": gradient.exposure_ev,
                },
                "globals": globals,
            }),
        );
    }
    svc.close_archive().expect("关存档");
    let path = out.join("record.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&record).expect("序列化"),
    )
    .expect("写 record.json");
    println!("T31 记录落盘 {}", path.display());
}
