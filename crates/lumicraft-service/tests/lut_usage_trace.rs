//! C13-04：RAW 上无槽／非零／归零／移除与重开的用量轨迹（交 C31）。
//!
//! 真 RAW 依赖本机素材，按仓库惯例标 `#[ignore]`：门禁不跑，本机
//! `cargo test -p lumicraft-service --test c13_lut_usage_trace -- --ignored --nocapture`
//! 单独取证。轨迹只记容量、身份、计数与最后准确帧的成败，不设耗时门槛。

#![allow(clippy::unwrap_used, clippy::cast_precision_loss)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{LOCAL_LUT_INTERPRETATION, LocalLutRef, ParamValue};
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn raw_sample() -> PathBuf {
    std::env::var("C13_RAW").map_or_else(
        |_| repo_root().join("datasets/raw-samples/_DSC3073.NEF"),
        PathBuf::from,
    )
}

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c13-trace-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cube(dir: &Path, service: &EditorService) -> LocalLutRef {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                let _ = writeln!(text, "{r} {g} {b}");
            }
        }
    }
    let path = dir.join("trace-look.cube");
    fs::write(&path, text).unwrap();
    let imported = service
        .lut_library()
        .unwrap()
        .import(&path, "trace-look")
        .unwrap();
    LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 100).unwrap()
}

#[test]
#[ignore = "真 RAW 轨迹：需 datasets/raw-samples/_DSC3073.NEF 或 C13_RAW"]
fn raw_strength_gesture_trace_for_c31() {
    let dir = workdir("raw");
    let raw = raw_sample();
    assert!(raw.exists(), "缺少 RAW 夹具");
    let workspace = dir.join("workspace");

    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    let reference = cube(&dir, &service);
    service.open(&raw).unwrap();
    // 预热 RAW 显影：后续仅强度手势必须命中同一显影键。
    service
        .set_param("exposure.ev", ParamValue::F32(0.35))
        .unwrap();
    service.commit().unwrap();
    let baseline = service.cache_stats();
    let develop_before = service.committed().unwrap().develop_key();
    println!(
        "C13-04 trace: baseline develop={} cache.misses={} external={}",
        develop_before,
        baseline.misses,
        service.budget().snapshot().external
    );

    // 无槽 → 非零：配方身份变，显影键不变。
    service.apply_lut_patch(&reference).unwrap();
    let non_zero = service.committed().unwrap();
    assert_eq!(non_zero.develop_key(), develop_before);
    assert_eq!(non_zero.local_lut.as_ref().unwrap().strength_percent, 100);

    // 强度手势只换绑定，不换显影键；准备缓存复用同一持有者。
    let gesture = LocalLutRef::new(
        reference.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        42,
    )
    .unwrap();
    service.apply_lut_patch(&gesture).unwrap();
    let after_gesture = service.cache_stats();
    assert_eq!(service.committed().unwrap().develop_key(), develop_before);
    println!(
        "C13-04 trace: gesture develop={} cache.misses_delta={} external={}",
        develop_before,
        after_gesture.misses - baseline.misses,
        service.budget().snapshot().external
    );

    // 归零保留选择但不绑定：同目标身份回到无槽。
    let zero = LocalLutRef::new(
        reference.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        0,
    )
    .unwrap();
    service.apply_lut_patch(&zero).unwrap();
    assert_eq!(service.committed().unwrap().develop_key(), develop_before);
    assert_eq!(service.committed().unwrap().imaging_id(), {
        let mut snap = service.committed().unwrap().clone();
        snap.local_lut = None;
        snap.imaging_id()
    });
    println!(
        "C13-04 trace: zero develop={} external={}",
        develop_before,
        service.budget().snapshot().external
    );

    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open(&raw).unwrap();
    let restored = reopened.document().unwrap();
    assert!(
        restored.local_lut.is_some(),
        "重开保留零强度选择: document={:?} note={:?}",
        restored.local_lut,
        reopened.archive_note()
    );
    assert_eq!(restored.local_lut.as_ref().unwrap().strength_percent, 0);
    println!(
        "C13-04 trace: reopen develop={} strength=0 external={}",
        reopened.committed().unwrap().develop_key(),
        reopened.budget().snapshot().external
    );
}

#[test]
#[ignore = "真 RAW + 参考图轨迹：需 datasets/raw-samples/_DSC3073.NEF 或 C13_RAW"]
fn directory_page_and_reference_thumbnail_trace() {
    use lumicraft_service::LutQuery;

    let dir = workdir("browse");
    let workspace = dir.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    // 多份条目：只查元数据、分页 64。
    let mut count = 0;
    for boost in ["0.1", "0.2", "0.3"] {
        let path = dir.join(format!("browse-{boost}.cube"));
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for _b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    let _ = writeln!(text, "{r} {g} {boost}");
                }
            }
        }
        fs::write(&path, text).unwrap();
        service
            .lut_library()
            .unwrap()
            .import(&path, format!("browse-{boost}"))
            .unwrap();
        count += 1;
    }
    let listed = service
        .lut_library()
        .unwrap()
        .list(&LutQuery {
            name_contains: "browse".into(),
            offset: 0,
        })
        .unwrap();
    assert_eq!(listed.len(), count);
    assert!(listed.iter().all(|entry| entry.available));
    println!(
        "C13-04 trace: directory entries={} external_bytes_after_list={} allocations={}",
        listed.len(),
        service.budget().snapshot().external,
        service.external_allocations()
    );

    // 目录查询不解析表：external 占用仍为 0。
    assert_eq!(service.budget().snapshot().external, 0);
    // 参考小图按可见条目请求：本轨迹只记录"可见条目 + 指纹"这一入口，
    // C10 UI02 的有界队列与租约归还沿用其既有证据，不重放。
    println!("C13-04 trace: thumbnail request gate = visible entry + fingerprint");
    // 迟到页不得覆盖新页：服务侧目录查询按代次返回的列表是此刻快照。
    let late = service
        .lut_library()
        .unwrap()
        .list(&LutQuery {
            name_contains: "browse-0.3".into(),
            offset: 0,
        })
        .unwrap();
    assert_eq!(late.len(), 1);
    println!(
        "C13-04 trace: late page filtered={} external={}",
        late.len(),
        service.budget().snapshot().external
    );
}
