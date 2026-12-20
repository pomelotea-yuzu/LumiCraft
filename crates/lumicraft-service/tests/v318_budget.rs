//! V3-18 · 新格式整帧编码的资源约束：低编码预算下拒绝分配且不写出成片。
//!
//! ```text
//! cargo test -p lumicraft-service --test v318_budget
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{Rgba, RgbaImage};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn fixture_dir() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "lumicraft-v318-budget-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn shot(dir: &Path) -> PathBuf {
    let img = RgbaImage::from_pixel(24, 16, Rgba([120, 80, 40, 255]));
    let path = dir.join("shot.png");
    img.save(&path).unwrap();
    path
}

fn service(shot: &Path, config: BudgetConfig) -> EditorService {
    let s = EditorService::with_config(config, FaultInjector::none());
    s.open(shot).expect("open");
    s.commit().expect("commit");
    s
}

#[test]
fn low_encode_budget_rejects_full_frame_format() {
    let dir = fixture_dir();
    let path = shot(&dir);
    let s = service(
        &path,
        BudgetConfig {
            max_encode_bytes: 1024,
            ..BudgetConfig::default()
        },
    );
    let snapshot = s.committed().unwrap();
    let out = dir.join("out.tiff");
    let ExportStart::Accepted(task) = s
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Tiff,
            target: out.clone(),
            encode: None,
        })
        .expect("submit")
    else {
        panic!("接纳失败")
    };
    let err = s.run_export(task.id).unwrap_err();
    assert!(
        matches!(
            err,
            ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_)
        ),
        "低编码预算应拒绝整帧新格式: {err}"
    );
    assert!(!out.exists(), "被拒时不应留下成片");
}

#[test]
fn normal_budget_exports_new_format() {
    let dir = fixture_dir();
    let path = shot(&dir);
    let s = service(&path, BudgetConfig::default());
    let snapshot = s.committed().unwrap();
    let out = dir.join("out.tiff");
    let ExportStart::Accepted(task) = s
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Tiff,
            target: out.clone(),
            encode: None,
        })
        .expect("submit")
    else {
        panic!("接纳失败")
    };
    s.run_export(task.id).expect("正常预算应出片成功");
    assert!(out.exists());
}
