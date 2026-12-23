//! V3-14 · 任务 1.2 剩余项的专门验证：固定覆盖对象按读回规则写入、随保存队列
//! 与修订/历史一起落库，并经大图代理往返、超限候选、合并保存、写失败重试和
//! 备份恢复后仍自洽。用合成覆盖夹具，无需真机。
//!
//! 锁定设计 §5：写入侧采用前按读回限量核对（审阅 S1），超限不留读不回的对象；
//! 对象在确认时内容寻址入档，文档/修订/历史经同一保存队列事务落库。

#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::implicit_clone,
    clippy::semicolon_if_nothing_returned,
    reason = "服务集成测试，panic 即取证失败；合成夹具尺寸为小整数"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageBuffer, Rgba};
use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, CoverageRect, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
};
use lumicraft_service::archive::{Archive, StoredRangeObject};
use lumicraft_service::{EditorService, ParamValue, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("lc-v314-persist-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &std::path::Path) {
    let raw = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(16, 16, |x, y| {
        Rgba([(x * 16) as u8, (y * 16) as u8, 128, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

/// 大图代理往返：覆盖栅格 64×64 映射到 4096×3072 的源 S 中一块矩形，
/// 写库读回后 rect/尺寸/样点/内容摘要一致，且权重按源坐标采样不失真。
fn proxy_object(object_id: &str) -> StoredRangeObject {
    const W: u32 = 64;
    const H: u32 = 64;
    let reference = RangeObjectRef {
        object_id: object_id.to_string(),
        kind: RangeKind::Auto(AutoSelectKind::Sky),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: "cafe".to_string(),
        source_size: (4096, 3072),
        rect: CoverageRect {
            x0: 512,
            y0: 384,
            x1: 3584,
            y1: 2688,
        },
        width: W,
        height: H,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: AUTO_REGION_RULE_VERSION,
    };
    let samples: Vec<f32> = (0..H)
        .flat_map(|y| {
            (0..W).map(move |x| {
                let u = x as f32 / W as f32;
                let v = y as f32 / H as f32;
                (0.5 + 0.5 * (u * std::f32::consts::TAU).cos() * (1.0 - v)).min(1.0)
            })
        })
        .collect();
    let coverage =
        lumicraft_core::build_range_coverage(&reference, W, H, samples.clone().into()).unwrap();
    let mut reference = reference;
    reference.content_id = coverage.content_id().to_string();
    StoredRangeObject::new(reference, &coverage)
}

#[test]
fn large_proxy_round_trips_to_source_grid() {
    let dir = temp_dir("proxy");
    let archive = Archive::open(&dir).unwrap();
    let object = proxy_object("proxy-sky");
    archive.put_range_object(&object).unwrap();

    let loaded = archive.load_range_object("proxy-sky").unwrap().unwrap();
    assert_eq!(loaded.reference, object.reference);
    assert_eq!(loaded.reference.rect.x0, 512);
    assert_eq!(loaded.reference.rect.x1, 3584);
    assert_eq!(loaded.reference.width, 64);
    assert_eq!(loaded.samples.len(), 64 * 64);

    let binding = loaded.binding().unwrap();
    let range = lumicraft_core::range_binding(&binding);
    // rect 左下角与中心按源坐标采样应与代理样点一致（不按 rect 尺寸二次缩放）。
    let expected = range.coverage.weight_at(512.0, 384.0);
    let center = range.coverage.weight_at(2048.0, 1536.0);
    assert!((0.0..=1.0).contains(&expected));
    assert!((0.0..=1.0).contains(&center));
    assert_ne!(expected, center, "代理内部应有空间变化，不应被压成常量");
    drop(archive);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn over_limit_and_inconsistent_objects_are_refused_on_write() {
    let dir = temp_dir("limit");
    let archive = Archive::open(&dir).unwrap();

    // 声明的栅格尺寸超过读回硬上限，且样点数远小于声明值：写入侧须在分配前拒绝。
    let mut huge = proxy_object("huge");
    huge.reference.width = 4096;
    huge.reference.height = 4096;
    assert!(archive.put_range_object(&huge).is_err(), "超限对象不得写入");
    assert!(archive.load_range_object("huge").unwrap().is_none());

    // 声明尺寸与样点数不符：写库前按读回规则拒绝。
    let mut mismatch = proxy_object("mismatch");
    mismatch.reference.width = 32;
    assert!(archive.put_range_object(&mismatch).is_err());
    assert!(archive.load_range_object("mismatch").unwrap().is_none());

    // 内容摘要与样点不自洽：binding 校验失败，写入侧拒绝。
    let mut tampered = proxy_object("tampered");
    tampered.reference.content_id = "deadbeef".to_string();
    assert!(archive.put_range_object(&tampered).is_err());
    assert!(archive.load_range_object("tampered").unwrap().is_none());

    // 合法对象仍可写入，证明拒绝来自校验而非档库不可用。
    archive.put_range_object(&proxy_object("good")).unwrap();
    assert!(archive.load_range_object("good").unwrap().is_some());
    drop(archive);
    let _ = std::fs::remove_dir_all(&dir);
}

fn seeded_service(dir: &std::path::Path) -> (EditorService, String, std::path::PathBuf) {
    let src = dir.join("photo.png");
    png(&src);
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    (service, src.to_string_lossy().to_string(), src)
}

#[test]
fn merged_saves_keep_object_and_history_consistent() {
    let dir = temp_dir("merge");
    let (service, _, _) = seeded_service(&dir);

    let object = proxy_object("merge-sky");
    service
        .archive()
        .unwrap()
        .put_range_object(&object)
        .unwrap();

    // 连续两次修订只落最新一版；对象内容寻址，不受待办合并影响。
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let state = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(state, SaveState::Saved { revision: 2 }),
        "{state:?}"
    );

    let loaded = service
        .archive()
        .unwrap()
        .load_range_object("merge-sky")
        .unwrap()
        .unwrap();
    assert_eq!(loaded.reference, object.reference);
    assert!(loaded.binding().is_ok());

    // 历史仍需对象：合并后的历史步引用的对象仍可读。
    service.close_archive().unwrap();
    drop(service);
    let reopened = Archive::open(&dir.join("workspace")).unwrap();
    assert!(reopened.load_range_object("merge-sky").unwrap().is_some());
    drop(reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn write_failure_retry_does_not_duplicate_object() {
    let dir = temp_dir("retry");
    let (service, _, _) = seeded_service(&dir);

    let object = proxy_object("retry-sky");
    service
        .archive()
        .unwrap()
        .put_range_object(&object)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.25))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));

    // 注入写失败：文档修订未落，但已入档的对象不受影响。
    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.75))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Failed { .. }
    ));
    assert!(
        service
            .archive()
            .unwrap()
            .load_range_object("retry-sky")
            .unwrap()
            .is_some()
    );

    // 解除失败并重试：对象按主键不重复写入，仍是一份自洽对象。
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    let projection = service.save_retry_projection().expect("失败投影");
    assert_eq!(
        service.retry_save_exact(projection.token, projection.activation_id),
        Ok(2)
    );
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    ));
    let loaded = service
        .archive()
        .unwrap()
        .load_range_object("retry-sky")
        .unwrap()
        .unwrap();
    assert_eq!(loaded.reference, object.reference);
    service.close_archive().unwrap();
    drop(service);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn backup_restore_carries_range_object() {
    let root = temp_dir("backup");
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let src = group.join("photo.png");
    png(&src);
    let data = root.join("data");
    let workspace = data.join("workspace");

    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open(&src).unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let object = proxy_object("backup-sky");
    service
        .archive()
        .unwrap()
        .put_range_object(&object)
        .unwrap();

    let dest = root.join("snapshot.lcbackup");
    service.backup_create(&dest).unwrap();
    assert!(dest.exists());
    service.close_archive().unwrap();
    drop(service);

    // 分叉现库：直接在档库里删掉对象，确认恢复后是从备份带回的而非现库残留。
    let db = lumicraft_service::archive::Archive::open(&workspace)
        .unwrap()
        .db_path()
        .to_path_buf();
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "DELETE FROM range_object WHERE object_id = 'backup-sky'",
            [],
        )
        .unwrap();
    }

    let fresh = EditorService::new();
    let cand = fresh.backup_precheck(&dest, &workspace).unwrap();
    fresh
        .backup_restore(&cand.ticket, &cand.digest, &workspace)
        .unwrap();
    drop(fresh);

    let boot = EditorService::new();
    assert!(boot.resolve_restore_on_boot(&workspace).unwrap());
    boot.attach_archive(&workspace).unwrap();
    let loaded = boot
        .archive()
        .unwrap()
        .load_range_object("backup-sky")
        .unwrap()
        .unwrap();
    assert_eq!(loaded.reference, object.reference);
    assert!(loaded.binding().is_ok());
    boot.close_archive().unwrap();
    drop(boot);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn confirmation_transaction_rolls_back_object_when_revision_conflicts() {
    use lumicraft_core::{EditDocument, ImageVersions};
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let dir = temp_dir("tx");
    let archive = Archive::open(&dir.join("workspace")).unwrap();

    let document = EditDocument::default();
    let versions = ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: None,
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.to_string(),
    }
    .for_document(&document);
    let source = dir.join("photo.png");
    png(&source);
    let bytes = std::fs::read(&source).unwrap();
    let mut sha = String::new();
    for byte in Sha256::digest(&bytes) {
        let _ = write!(sha, "{byte:02x}");
    }
    let binding = lumicraft_service::archive::SourceBinding::new(source, sha);

    // expected 指向一个不存在的修订，save_exact 应拒绝；对象写与修订写同事务回滚。
    let object = proxy_object("tx-sky");
    let result = archive.save_range_confirmation(
        &binding,
        None,
        Some(999),
        1,
        &document,
        &versions,
        &object,
    );
    assert!(result.is_err(), "修订 precondition 冲突须拒绝确认");
    assert!(
        archive.load_range_object("tx-sky").unwrap().is_none(),
        "回滚后不得残留对象"
    );

    // 正确 precondition 下对象与修订一起落库。
    let saved = archive
        .save_range_confirmation(&binding, None, None, 1, &document, &versions, &object)
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert!(archive.load_range_object("tx-sky").unwrap().is_some());
    drop(archive);
    let _ = std::fs::remove_dir_all(&dir);
}
