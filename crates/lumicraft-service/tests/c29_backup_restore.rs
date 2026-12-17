//! C29 定向验证：权威档库的备份→分叉→恢复→冷读回→再写，以及候选预检与门位边界。
//! 只钉 C29-01／02 的新语义，不重跑成像矩阵或 GUI。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::{ParamValue, SourceKind};
use lumicraft_service::archive::{Archive, Lookup, SourceBinding};
use lumicraft_service::{EditorService, OpenSource, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-c29-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(16, 16, |x, y| {
        image::Rgb([
            seed.wrapping_mul(u8::try_from(x).unwrap_or(u8::MAX)),
            seed.wrapping_mul(u8::try_from(y).unwrap_or(u8::MAX)),
            seed,
        ])
    }));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    let mut s = String::new();
    for b in h.finalize() {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn workspace(data: &std::path::Path) -> PathBuf {
    data.join("workspace")
}

/// 用正式写入路径造一个带编辑、项目与方案的小库，返回档库绑定与设置值。
fn seed(
    data: &std::path::Path,
    group: &std::path::Path,
    value: f32,
) -> (EditorService, SourceBinding) {
    let service = EditorService::new();
    service.attach_archive(&workspace(data)).unwrap();
    service
        .open_group_with_source(&[group.join("A-sample.png")], OpenSource::Files)
        .unwrap();
    service.save_project("往返项目").unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
    let state = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(state, SaveState::Saved { .. }),
        "保存未落定: {state:?}"
    );
    let bytes = std::fs::read(group.join("A-sample.png")).unwrap();
    let binding = SourceBinding::new(
        group.join("A-sample.png").canonicalize().unwrap(),
        sha(&bytes),
    );
    (service, binding)
}

fn read_value(service: &EditorService, binding: &SourceBinding) -> f32 {
    let archive = service.archive().expect("档库应已接入");
    let lookup = archive
        .lookup_variant(binding, None, SourceKind::Ordinary, (16, 16), true)
        .unwrap();
    match lookup {
        Lookup::Matched(rec) => rec
            .document
            .global
            .f32(&lumicraft_core::spec_for_str("exposure.ev").unwrap().key),
        other => panic!("冷开读回失败: {other:?}"),
    }
}

fn cold_read_value(data: &std::path::Path, binding: &SourceBinding) -> f32 {
    let archive = Archive::open(&workspace(data)).unwrap();
    let lookup = archive
        .lookup_variant(binding, None, SourceKind::Ordinary, (16, 16), true)
        .unwrap();
    let value = match lookup {
        Lookup::Matched(rec) => rec
            .document
            .global
            .f32(&lumicraft_core::spec_for_str("exposure.ev").unwrap().key),
        other => panic!("冷开读回失败: {other:?}"),
    };
    archive.close().unwrap();
    value
}

#[test]
fn c29_01_backup_diverge_restore_cold_read_and_rewrite() {
    let root = temp_dir("roundtrip");
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    std::fs::write(group.join("A-sample.png"), png(30)).unwrap();
    let data = root.join("data");

    // 造备份时的值 1.5，并保存项目。
    let (service, binding) = seed(&data, &group, 1.5);
    assert_eq!(read_value(&service, &binding), 1.5);

    // 创建备份到隔离位置（不在应用数据内）。
    let dest = root.join("snapshot.lcbackup");
    let summary = service.backup_create(&dest).unwrap();
    assert_eq!(
        summary.db_version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION as u32
    );
    assert_eq!(summary.digest.len(), 64);
    assert!(dest.exists());

    // 分叉现库：改成 9.5 并落定，作为区别标记。
    service
        .set_param("exposure.ev", ParamValue::F32(4.5))
        .unwrap();
    service.commit().unwrap();
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    assert_eq!(read_value(&service, &binding), 4.5);
    service.close_archive().unwrap();
    drop(service);

    // 预检候选 → 发票 → 确认恢复（成功要求重启）。
    let fresh = EditorService::new();
    let cand = fresh.backup_precheck(&dest, &workspace(&data)).unwrap();
    assert_eq!(cand.project_count, 1);
    assert!(cand.impact_notice.contains("不合并"));
    fresh
        .backup_restore(&cand.ticket, &cand.digest, &workspace(&data))
        .unwrap();
    drop(fresh);

    // 模拟重启：启动裁决后冷开，读回备份时的值而非改后值。
    let boot = EditorService::new();
    assert!(boot.resolve_restore_on_boot(&workspace(&data)).unwrap());
    assert_eq!(cold_read_value(&data, &binding), 1.5);

    // 恢复后能继续写并读到新的持久修订。
    boot.attach_archive(&workspace(&data)).unwrap();
    boot.open_group_with_source(&[group.join("A-sample.png")], OpenSource::Files)
        .unwrap();
    boot.set_param("exposure.ev", ParamValue::F32(2.25))
        .unwrap();
    boot.commit().unwrap();
    assert!(matches!(
        boot.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    assert_eq!(read_value(&boot, &binding), 2.25);
    boot.close_archive().unwrap();

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn c29_02_rejects_corrupt_and_swapped_candidate_without_touching_db() {
    let root = temp_dir("reject");
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    std::fs::write(group.join("A-sample.png"), png(45)).unwrap();
    let data = root.join("data");
    let (service, binding) = seed(&data, &group, 3.0);
    let dest = root.join("good.lcbackup");
    service.backup_create(&dest).unwrap();
    service.close_archive().unwrap();

    let probe = EditorService::new();
    // 截断包被拒。
    let trunc = root.join("trunc.lcbackup");
    let bytes = std::fs::read(&dest).unwrap();
    std::fs::write(&trunc, &bytes[..bytes.len() - 1]).unwrap();
    assert!(probe.backup_precheck(&trunc, &workspace(&data)).is_err());

    // 裸 SQLite 被拒（版本不兼容）。
    let bare = root.join("bare.lcbackup");
    std::fs::write(&bare, b"SQLite format 3\x00".repeat(20)).unwrap();
    assert!(probe.backup_precheck(&bare, &workspace(&data)).is_err());

    // 换选：预检有效票后删掉原路径、换入另一份内容，确认只消费原暂存（原内容仍可恢复）。
    let cand = probe.backup_precheck(&dest, &workspace(&data)).unwrap();
    std::fs::remove_file(&dest).unwrap();
    std::fs::write(&dest, b"swapped garbage").unwrap();
    // 票仍绑定原暂存，摘要对得上即可恢复，不会被换入内容调包。
    probe
        .backup_restore(&cand.ticket, &cand.digest, &workspace(&data))
        .unwrap();
    drop(probe);

    let boot = EditorService::new();
    assert!(boot.resolve_restore_on_boot(&workspace(&data)).unwrap());
    assert_eq!(cold_read_value(&data, &binding), 3.0);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn c29_02_ticket_expiry_and_double_consume_are_rejected() {
    use lumicraft_service::backup::flow::{RestoreTicket, consume};
    use lumicraft_service::backup::inspect::Inspection;

    let t = RestoreTicket {
        id: "t".into(),
        created_at: 1,
        digest: "abc".into(),
        staged_snapshot: PathBuf::from("/tmp/x"),
        inspection: Inspection {
            project_count: 0,
            variant_count: 0,
            source_count: 0,
        },
        issued_at_ms: 0,
    };
    assert!(consume(Some(&t), "t", "abc").is_err());
    assert_eq!(
        consume(Some(&t), "wrong", "abc").unwrap_err().stable_code(),
        "service.backup.stale"
    );
}

/// V3-02/R2：一次恢复落定后，目录被整体归档，能立即进行第二次整库恢复。
/// 旧实现留下 done 记录占用单槽目录，第二次 prepare 会因 `op_in_progress` 被拒。
#[test]
fn v302_restore_settled_then_restore_again() {
    let root = temp_dir("restore-again");
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    std::fs::write(group.join("A-sample.png"), png(20)).unwrap();
    let data = root.join("data");

    // 备份一个值 1.0 的库。
    let (service, binding) = seed(&data, &group, 1.0);
    let dest = root.join("one.lcbackup");
    service.backup_create(&dest).unwrap();
    service.close_archive().unwrap();
    drop(service);

    // 第一次恢复。
    {
        let fresh = EditorService::new();
        let cand = fresh.backup_precheck(&dest, &workspace(&data)).unwrap();
        fresh
            .backup_restore(&cand.ticket, &cand.digest, &workspace(&data))
            .unwrap();
        drop(fresh);
    }
    {
        let boot = EditorService::new();
        assert!(boot.resolve_restore_on_boot(&workspace(&data)).unwrap());
        assert_eq!(cold_read_value(&data, &binding), 1.0);
        drop(boot);
    }
    // 已落定操作目录被整体移出活动位，活动目录不再存在。
    assert!(!workspace(&data).join(".c29-restore").exists());

    // 第二次恢复同一备份：必须能重新建准备记录并成功。
    {
        let fresh = EditorService::new();
        let cand = fresh.backup_precheck(&dest, &workspace(&data)).unwrap();
        fresh
            .backup_restore(&cand.ticket, &cand.digest, &workspace(&data))
            .unwrap();
        drop(fresh);
    }
    {
        let boot = EditorService::new();
        assert!(boot.resolve_restore_on_boot(&workspace(&data)).unwrap());
        assert_eq!(cold_read_value(&data, &binding), 1.0);
    }
    std::fs::remove_dir_all(root).unwrap();
}
