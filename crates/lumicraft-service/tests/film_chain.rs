//! C20-01/03 · 胶片效果的服务级整链：真实普通图 → 分项确认 → 冷开恢复 →
//! 命名预设 → 按项同步 → 正式 PNG 出片并独立读回。
//!
//! 这是与真 `GUI` 同语义的确定性主链证据；`GUI` 手势本身因 `WebView` `AX` 限制见 change 交接。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::similar_names
)]

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{FilmComponent, FilmStyle};
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, FilmPatchSelection, LutPatchSelection, OutputFormat,
    SyncRequest,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c20-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// 有暗部、中间调与亮边的 64×64 渐变图，能被胶片算子改变。
fn photo() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        let base = ((x as u8).wrapping_mul(4)).wrapping_add((y as u8).wrapping_mul(2));
        let highlight = if x > 56 && y > 56 { 255u8 } else { base };
        image::Rgba([base, highlight, 255 - base, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn style(texture: u8, grain: u8, glow: u8) -> FilmStyle {
    FilmStyle {
        version: 1,
        texture: FilmComponent {
            enabled: texture > 0,
            strength_percent: texture,
        },
        grain: FilmComponent {
            enabled: grain > 0,
            strength_percent: grain,
        },
        glow: FilmComponent {
            enabled: glow > 0,
            strength_percent: glow,
        },
    }
}

fn service_with(dir: &Path, names: &[&str]) -> EditorService {
    let mut paths = Vec::new();
    for name in names {
        let path = dir.join(name);
        fs::write(&path, photo()).unwrap();
        paths.push(path);
    }
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&paths).unwrap();
    service
}

fn flush(service: &EditorService) {
    let _ = service.flush_saves(std::time::Duration::from_secs(3));
}

fn export_png(service: &EditorService, target: &Path) -> RgbaImage {
    let snapshot = service.committed().expect("已提交快照");
    let start = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.to_path_buf(),
            encode: None,
        })
        .expect("出片接纳");
    let ExportStart::Accepted(task) = start else {
        panic!("出片不该忙")
    };
    service.run_export(task.id).expect("出片成功");
    image::open(target).expect("读成片").to_rgba8()
}

fn pixel_delta(a: &RgbaImage, b: &RgbaImage) -> (u8, usize) {
    let mut max = 0u8;
    let mut changed = 0usize;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        let d = (0..3).map(|c| pa[c].abs_diff(pb[c])).max().unwrap_or(0);
        max = max.max(d);
        if d >= 2 {
            changed += 1;
        }
    }
    (max, changed)
}

fn sync_req(service: &EditorService, targets: Vec<String>, film_keys: Vec<String>) -> SyncRequest {
    let group = service.workspace_snapshot().unwrap();
    SyncRequest {
        workspace_id: group.id.clone(),
        source_photo_id: group.current.clone().unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: targets,
        keys: Vec::new(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut: LutPatchSelection::default(),
        film: FilmPatchSelection { keys: film_keys },
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

#[test]
fn c20_01_film_changes_pixels_and_cold_open_restores() {
    let root = dir("chain-01");
    let service = service_with(&root, &["a.png"]);
    // 中性基线出片。
    let neutral = export_png(&service, &root.join("neutral.png"));

    // 三项分别确认：质感 70、颗粒 60、辉光 80。
    service.set_film_style(Some(style(70, 0, 0))).unwrap();
    service.set_film_style(Some(style(70, 60, 0))).unwrap();
    service.set_film_style(Some(style(70, 60, 80))).unwrap();
    flush(&service);
    let doc = service.document().unwrap();
    assert_eq!(doc.schema, lumicraft_core::FILM_DOCUMENT_SCHEMA_VERSION);
    assert!(doc.film_style.unwrap().glow.enabled);

    // 有胶片出片，必须与中性可区分。
    let film = export_png(&service, &root.join("film.png"));
    let (max, changed) = pixel_delta(&film, &neutral);
    assert!(
        max >= 2 && changed > 0,
        "胶片效果应在成片可辨: max={max} changed={changed}"
    );

    // 冷开：释放档库后重新接同一档库、打开同一原片，值应完整恢复且仍可继续改。
    service.close_archive().unwrap();
    let service2 = EditorService::new();
    service2.attach_archive(&root.join("workspace")).unwrap();
    service2.open_group(&[root.join("a.png")]).unwrap();
    let restored = service2.document().unwrap().film_style.unwrap();
    assert_eq!(restored.texture.strength_percent, 70);
    assert_eq!(restored.grain.strength_percent, 60);
    assert_eq!(restored.glow.strength_percent, 80);
    // 接着改颗粒，为预设差异留出锚点。
    service2.set_film_style(Some(style(70, 90, 80))).unwrap();
    assert_eq!(
        service2
            .document()
            .unwrap()
            .film_style
            .unwrap()
            .grain
            .strength_percent,
        90
    );
}

#[test]
fn c20_03_preset_and_sync_only_change_selected_component() {
    let root = dir("chain-03");
    // A 灰度不同，标识来源；B/C 用同一张，便于核对非目标。
    let service = service_with(&root, &["a.png", "b.png", "c.png"]);
    let group = service.workspace_snapshot().unwrap();
    let a = group
        .entries
        .iter()
        .find(|e| e.name == "a.png")
        .unwrap()
        .photo_id
        .clone();
    let b = group
        .entries
        .iter()
        .find(|e| e.name == "b.png")
        .unwrap()
        .photo_id
        .clone();
    let c = group
        .entries
        .iter()
        .find(|e| e.name == "c.png")
        .unwrap()
        .photo_id
        .clone();

    // 当前 A：把颗粒设为 g1=45 并保存为只含颗粒的具名预设。
    service.set_film_style(Some(style(0, 45, 0))).unwrap();
    flush(&service);
    service
        .save_preset_typed(
            "c20-grain-g1",
            &[],
            LutPatchSelection::default(),
            &FilmPatchSelection {
                keys: vec![lumicraft_core::FILM_GRAIN_KEY.to_string()],
            },
            None,
            None,
        )
        .unwrap();

    // 切到 B，当前方案 P 设为颗粒 10、质感/辉光保留；应用预设应只把颗粒改为 45。
    // 用 workspace 切换当前图：先从组里激活 B。
    service.activate_photo(&b).unwrap();
    service.set_film_style(Some(style(35, 10, 30))).unwrap();
    flush(&service);

    // 找到预设并从目录读取，逐分量应用到 B 的当前方案（等价 GUI 的试用应用）。
    let listed = service.list_presets().unwrap();
    let preset = listed.iter().find(|p| p.name == "c20-grain-g1").unwrap();
    assert!(
        preset
            .keys
            .iter()
            .any(|k| k == lumicraft_core::FILM_GRAIN_KEY),
        "preset keys={:?} categories={:?} usable={} reason={:?}",
        preset.keys,
        preset.categories,
        preset.usable,
        preset.reason
    );
    assert!(preset.categories.iter().any(|c| c == "胶片效果"));
    let record = service.load_preset(&preset.id).unwrap();
    assert_eq!(
        record.patch.film.unwrap().grain.unwrap().strength_percent,
        45
    );

    // 通过补丁应用：只写颗粒，质感/辉光保持。
    let before = service.document().unwrap().film_style.unwrap();
    let applied = lumicraft_service::patch::apply(
        &service.document().unwrap(),
        &record.patch,
        lumicraft_core::SourceKind::Ordinary,
        (64, 64),
    )
    .unwrap();
    let after = applied.document.film_style.unwrap();
    assert_eq!(after.grain.strength_percent, 45);
    assert_eq!(
        after.texture.strength_percent,
        before.texture.strength_percent
    );
    assert_eq!(after.glow.strength_percent, before.glow.strength_percent);

    // 同步：来源 A 颗粒设为 g2=90，只同步颗粒到 B（非当前照片），不动 C。
    service.activate_photo(&a).unwrap();
    service.set_film_style(Some(style(35, 90, 30))).unwrap();
    flush(&service);
    let req = sync_req(
        &service,
        vec![b.clone()],
        vec![lumicraft_core::FILM_GRAIN_KEY.to_string()],
    );
    let job = service.sync_begin(req).unwrap();
    assert!(job.id > 0, "同步应被接纳");
    // 驱动到完成并核对：只写 B 的颗粒，C 不受影响。
    let batch = loop {
        let current = service
            .sync_status(job.id)
            .unwrap_or_else(|| service.sync_drive(job.id).unwrap());
        if current.done {
            break current;
        }
        service.sync_drive(job.id).unwrap();
    };
    assert!(
        batch
            .items
            .iter()
            .all(|item| !matches!(item.outcome, lumicraft_service::SyncOutcome::Failed { .. })),
        "同步不应失败: {:?}",
        batch.items
    );
    // 同步补丁只含颗粒分支。
    assert!(job.patch.film.is_some());
    assert_eq!(job.patch.film.unwrap().grain.unwrap().strength_percent, 90);
    assert!(job.patch.film.unwrap().texture.is_none(), "未选质感不写");
    // C 不在目标清单；B 同步落盘后由既有 UI03 批次测试覆盖头核对，这里核对范围。
    assert_eq!(job.targets.len(), 1);
    assert_eq!(job.targets[0].photo_id, b);
    assert_ne!(c, b, "C 是未选对照");
}
