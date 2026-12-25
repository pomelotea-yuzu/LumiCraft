//! V4-10/8 · 拆分同步预查、逐行候选与按需备图。
//! 验证当前/邻近帧按需加载与回收、候选租约与帧租约分离、慢行不阻塞取消/其它行，
//! 以及失败重试、备图失败与明确提交已准备子集。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{AutoRegionKind, AutoSelectKind, CoverageRect, spec_for_str};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ParamValue, ServiceError, SyncOutcome, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v410-incremental-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(path: &Path, base: u8) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([base + x as u8, 40 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn basic_request(
    service: &EditorService,
    source: &str,
    targets: &[String],
    keys: &[&str],
    auto_mask_ids: Vec<u32>,
) -> SyncRequest {
    SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id.clone(),
        source_photo_id: source.to_string(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: targets.to_vec(),
        keys: keys.iter().map(|key| (*key).to_string()).collect(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids,
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn auto_ok(proxy: &ProxyImage, kind: AutoRegionKind) -> RawAuto {
    let (w, h) = ((proxy.width / 2).max(2), (proxy.height / 2).max(2));
    RawAuto {
        kind,
        width: w,
        height: h,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        },
        fraction: 0.9,
        samples: vec![0.9; (w * h) as usize],
    }
}

#[derive(Debug)]
struct SyntheticAuto;

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        "synthetic-sync-auto-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        Ok(auto_ok(proxy, kind))
    }
}

#[derive(Debug)]
struct FlakyAuto {
    calls: AtomicUsize,
}

impl AutoProvider for FlakyAuto {
    fn version(&self) -> String {
        "flaky-sync-auto-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 1 {
            return Err(ServiceError::Fault("auto.transient"));
        }
        Ok(auto_ok(proxy, kind))
    }
}

#[derive(Debug)]
struct GatedAuto {
    slow: Arc<AtomicBool>,
    entered: Arc<Mutex<Option<Sender<()>>>>,
}

impl AutoProvider for GatedAuto {
    fn version(&self) -> String {
        "gated-sync-auto-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        if self.slow.load(Ordering::SeqCst) {
            if let Ok(mut slot) = self.entered.lock()
                && let Some(tx) = slot.take()
            {
                let _ = tx.send(());
            }
            std::thread::sleep(Duration::from_millis(350));
        }
        Ok(auto_ok(proxy, kind))
    }
}

fn attach_subject(service: &EditorService, exposure: f32) {
    use lumicraft_core::{
        BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, MaskComponent, ParamSet, ParamValue,
        SourceKind,
    };
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let reference = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    let mut params = ParamSet::new();
    params
        .insert(
            &spec_for_str("exposure.ev").unwrap().key,
            ParamValue::F32(exposure),
            SourceKind::Ordinary,
        )
        .unwrap();
    let mask = ManualMask {
        id: 1,
        name: "人物".into(),
        enabled: true,
        components: vec![MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Automatic {
                object_id: reference.object_id.clone(),
                develop_prefix: reference.develop_prefix.clone(),
                selection: AutoSelectKind::Subject,
                person_id: String::new(),
                rule: String::new(),
                rule_version: 1,
            },
        }],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params,
        boundary: None,
        protection: None,
    };
    service
        .set_manual_masks(Some(lumicraft_core::ManualMaskSegment::new(vec![mask])))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
}

fn set_exposure(service: &EditorService, value: f32) {
    service
        .set_param("exposure.ev", ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
}

fn saved_exposure(service: &EditorService, photo: &str) -> f32 {
    service.activate_photo(photo).unwrap();
    let key = spec_for_str("exposure.ev").unwrap().key.clone();
    service.document().unwrap().global.f32(&key)
}

#[test]
fn incremental_preview_loads_current_neighbors_and_commits_prepared_subset() {
    let root = dir("frames");
    let names = ["a", "b", "c", "d", "e", "f"];
    let paths: Vec<PathBuf> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let path = root.join(format!("{name}.png"));
            png(&path, 20 + (index as u8) * 20);
            path
        })
        .collect();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&paths).unwrap();
    let source = photo_id(&service, 0);
    set_exposure(&service, 0.45);
    let targets: Vec<String> = (1..6).map(|index| photo_id(&service, index)).collect();
    let req = basic_request(&service, &source, &targets, &["exposure.ev"], Vec::new());

    let preview = service.sync_preview_open(&req, &[]).unwrap();
    let token = preview.token;
    let initial = serde_json::to_value(&preview).unwrap();
    let rows = initial["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter().all(|row| row["state"] == "pending"
            && row["beforePng"].is_null()
            && row["afterPng"].is_null()),
        "打开会话只返回待准备元数据行"
    );
    assert!(
        service.sync_preview_frames(token, &[0]).is_err(),
        "未准备的行不能直接取前后帧"
    );

    for row_id in [1_usize, 2, 3] {
        let row = service.sync_preview_row(token, row_id).unwrap();
        let value = serde_json::to_value(&row).unwrap();
        assert_eq!(value["state"], "ready");
        assert_eq!(value["changed"], true);
        assert!(value["beforePng"].is_null(), "准备候选不生成前后帧");
        assert!(value["afterPng"].is_null());
    }
    let frames = service.sync_preview_frames(token, &[1, 2, 3]).unwrap();
    assert_eq!(frames.rows.len(), 3);
    assert!(
        frames
            .rows
            .iter()
            .all(|row| row.before_png.is_some() && row.after_png.is_some())
    );
    assert_eq!(frames.cached_rows, vec![1, 2, 3]);

    let snapshot = service.sync_preview_row(token, 4).unwrap();
    assert_eq!(serde_json::to_value(&snapshot).unwrap()["changed"], true);
    let switched = service.sync_preview_frames(token, &[3, 4]).unwrap();
    assert_eq!(switched.cached_rows, vec![2, 3, 4], "新窗口回收最旧的帧");
    assert!(switched.rows.iter().all(|row| row.reason.is_none()));

    let job = service
        .sync_begin_preview_subset(token, Some(&[1, 2, 3, 4]))
        .unwrap();
    assert_eq!(job.targets.len(), 4, "子集只携带明确确认的行");
    let batch = service.sync_drive(job.id).unwrap();
    assert_eq!(batch.items.len(), 4);
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );
    assert!(
        !batch.items.iter().any(|item| item.photo_id == targets[0]),
        "未准备的首行留在本批之外"
    );
    for target in &targets[1..] {
        assert!(
            (saved_exposure(&service, target) - 0.45).abs() < 1e-5,
            "已确认子集写入成功"
        );
    }
    let _ = service.activate_photo(&source).unwrap();
    assert!(
        (saved_exposure(&service, &targets[0]) - 0.45).abs() > 0.01,
        "未确认行保持原值"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn incremental_begin_without_subset_requires_every_row_prepared() {
    let root = dir("subset");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 90);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png"), root.join("c.png")])
        .unwrap();
    let source = photo_id(&service, 0);
    set_exposure(&service, 0.3);
    let targets = vec![photo_id(&service, 1), photo_id(&service, 2)];
    let req = basic_request(&service, &source, &targets, &["exposure.ev"], Vec::new());
    let preview = service.sync_preview_open(&req, &[]).unwrap();
    let token = preview.token;
    service.sync_preview_row(token, 0).unwrap();
    assert!(
        service.sync_begin_preview(token).is_err(),
        "已有未准备行时不能整批确认"
    );
    assert!(
        service
            .sync_begin_preview_subset(token, Some(&[1]))
            .is_err(),
        "未准备行不能进入子集"
    );
    assert!(
        service.sync_begin_preview_subset(token, Some(&[])).is_err(),
        "空子集不能确认"
    );
    let job = service
        .sync_begin_preview_subset(token, Some(&[0]))
        .unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].photo_id, targets[0]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn frame_cache_leases_evict_independently_from_candidate_leases() {
    let root = dir("leases");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 100);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png"), root.join("c.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    let source = photo_id(&service, 0);
    attach_subject(&service, 0.4);
    let targets = vec![photo_id(&service, 1), photo_id(&service, 2)];
    let req = basic_request(&service, &source, &targets, &[], vec![1]);
    let baseline = service.budget_snapshot();

    let preview = service.sync_preview_open(&req, &[]).unwrap();
    let token = preview.token;
    let first = service.sync_preview_row(token, 0).unwrap();
    assert_eq!(serde_json::to_value(&first).unwrap()["changed"], true);
    service.sync_preview_row(token, 1).unwrap();
    let prepared = service.budget_snapshot();
    assert!(
        prepared.external > baseline.external,
        "候选覆盖样本持有独立预算租约"
    );
    assert_eq!(prepared.encode, baseline.encode);

    let frames = service.sync_preview_frames(token, &[0, 1]).unwrap();
    assert_eq!(frames.cached_rows, vec![0, 1]);
    let with_frames = service.budget_snapshot();
    assert!(with_frames.encode > baseline.encode, "帧缓存另持编码租约");
    assert_eq!(
        with_frames.external, prepared.external,
        "加载/回收图像不改候选租约"
    );

    service.sync_preview_row(token, 1).unwrap();
    let row = service.sync_preview_row(token, 0).unwrap();
    assert_eq!(
        serde_json::to_value(&row).unwrap()["masks"][0]["action"],
        "add"
    );
    let after = service.budget_snapshot();
    assert_eq!(after.external, prepared.external);
    assert_eq!(after.encode, with_frames.encode);

    service.sync_discard_preview(token);
    let released = service.budget_snapshot();
    assert_eq!(released.external, baseline.external, "取消释放候选租约");
    assert_eq!(released.encode, baseline.encode, "取消释放帧缓存租约");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn slow_row_preparation_does_not_block_other_rows_frames_or_cancel() {
    let root = dir("slow");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 100);
    let service = Arc::new(EditorService::new());
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png"), root.join("c.png")])
        .unwrap();
    let slow = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    service
        .set_auto_provider_for_test(Arc::new(GatedAuto {
            slow: Arc::clone(&slow),
            entered: Arc::new(Mutex::new(Some(tx))),
        }))
        .unwrap();
    let source = photo_id(&service, 0);
    attach_subject(&service, 0.35);
    let targets = vec![photo_id(&service, 1), photo_id(&service, 2)];
    let req = basic_request(&service, &source, &targets, &[], vec![1]);
    let preview = service.sync_preview_open(&req, &[]).unwrap();
    let token = preview.token;

    slow.store(true, Ordering::SeqCst);
    let worker = Arc::clone(&service);
    let handle = std::thread::spawn(move || worker.sync_preview_row(token, 0));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("慢行应进入 provider");
    slow.store(false, Ordering::SeqCst);
    let started = Instant::now();
    let second = service.sync_preview_row(token, 1).unwrap();
    assert_eq!(serde_json::to_value(&second).unwrap()["changed"], true);
    let frames = service.sync_preview_frames(token, &[1]).unwrap();
    assert!(frames.rows[0].before_png.is_some() && frames.rows[0].after_png.is_some());
    service.sync_discard_preview(token);
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "慢行在途时切行、备图与取消仍可立即完成"
    );
    let slow_result = handle.join().unwrap();
    assert_eq!(
        slow_result.unwrap_err().stable_code(),
        "service.stale.sync.preview",
        "取消后迟到的慢行候选不得回填"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_row_preparation_and_frame_budget_can_be_retried_or_excluded() {
    let root = dir("retry");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 100);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png"), root.join("c.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(FlakyAuto {
            calls: AtomicUsize::new(0),
        }))
        .unwrap();
    let source = photo_id(&service, 0);
    attach_subject(&service, 0.3);
    let targets = vec![photo_id(&service, 1), photo_id(&service, 2)];
    let req = basic_request(&service, &source, &targets, &[], vec![1]);
    let preview = service.sync_preview_open(&req, &[]).unwrap();
    let token = preview.token;

    let failed = serde_json::to_value(service.sync_preview_row(token, 0).unwrap()).unwrap();
    assert_eq!(failed["changed"], false);
    assert_eq!(failed["masks"][0]["action"], "failed");
    assert_eq!(failed["masks"][0]["reason"], "service.fault.auto.transient");
    let retried = serde_json::to_value(service.sync_preview_row(token, 0).unwrap()).unwrap();
    assert_eq!(retried["changed"], true, "同一行失败后可重试准备");
    assert_eq!(retried["masks"][0]["action"], "add");
    service.sync_discard_preview(token);

    let tight = EditorService::with_config(
        BudgetConfig {
            max_frame_bytes: 16,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    let tight_root = dir("frame-budget");
    png(&tight_root.join("a.png"), 20);
    png(&tight_root.join("b.png"), 60);
    png(&tight_root.join("c.png"), 100);
    tight.attach_archive(&tight_root.join("workspace")).unwrap();
    tight
        .open_group(&[
            tight_root.join("a.png"),
            tight_root.join("b.png"),
            tight_root.join("c.png"),
        ])
        .unwrap();
    let tight_source = photo_id(&tight, 0);
    set_exposure(&tight, 0.25);
    let tight_targets = vec![photo_id(&tight, 1), photo_id(&tight, 2)];
    let tight_req = basic_request(
        &tight,
        &tight_source,
        &tight_targets,
        &["exposure.ev"],
        Vec::new(),
    );
    let preview = tight.sync_preview_open(&tight_req, &[]).unwrap();
    let token = preview.token;
    tight.sync_preview_row(token, 0).unwrap();
    tight.sync_preview_row(token, 1).unwrap();
    let frames = tight.sync_preview_frames(token, &[0]).unwrap();
    assert!(frames.rows[0].before_png.is_none());
    assert!(
        frames.rows[0]
            .reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with("service.budget.")),
        "低预算下备图失败给出稳定原因"
    );
    let retry = tight.sync_preview_frames(token, &[0]).unwrap();
    assert!(retry.rows[0].before_png.is_none(), "备图失败可再次重试");
    let job = tight.sync_begin_preview_subset(token, Some(&[1])).unwrap();
    let batch = tight.sync_drive(job.id).unwrap();
    assert_eq!(batch.items.len(), 1, "排除备图失败行后提交已确认子集");
    assert_eq!(batch.items[0].photo_id, tight_targets[1]);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(tight_root).unwrap();
}
