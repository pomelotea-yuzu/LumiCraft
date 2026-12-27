//! V4-13 任务 2–3：风格批量导入作业与逐文件报告。
#![allow(clippy::unwrap_used, clippy::float_cmp)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lumicraft_service::{EditorService, StyleImportStatus};

fn temp_root(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-style-import-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn cube_text(seed: u8) -> String {
    let mut text = String::from(
        "# 自制夹具\nTITLE \"Fixture\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n",
    );
    let _ = std::fmt::Write::write_fmt(&mut text, format_args!("0.{seed} 0.0 0.0\n"));
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                if r == 0 && g == 0 && b == 0 {
                    continue;
                }
                let _ = std::fmt::Write::write_fmt(&mut text, format_args!("{r}.0 {g}.0 {b}.0\n"));
            }
        }
    }
    text
}

fn utf16_le(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn wait_done(service: &EditorService, job_id: u64) -> StyleImportStatus {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = service.style_import_status(Some(job_id)).unwrap();
        if status.phase == "done" || status.phase == "stopped" {
            return status;
        }
        assert!(Instant::now() < deadline, "导入作业超时: {status:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn row<'a>(status: &'a StyleImportStatus, label: &str) -> &'a lumicraft_service::StyleImportRow {
    status
        .rows
        .iter()
        .find(|row| row.label == label)
        .unwrap_or_else(|| panic!("缺少行 {label}: {:?}", status.rows))
}

#[test]
fn batch_import_reports_good_bad_duplicate_and_skipped_files() {
    let root = temp_root("batch");
    let data = root.join("data");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let cubes = root.join("Cubes");
    write(&cubes.join("looks/warm.cube"), cube_text(1).as_bytes());
    write(&cubes.join("looks/copy.cube"), cube_text(1).as_bytes());
    write(&cubes.join("other/warm.cube"), cube_text(2).as_bytes());
    write(
        &cubes.join("bad/binary.cube"),
        b"LUT0\x01\x00\x00\x00\x10\x80\x0d\x00",
    );
    write(&cubes.join("bad/utf16.cube"), &utf16_le("LUT_3D_SIZE 2\n"));
    let short: String = cube_text(3).lines().take(8).collect::<Vec<_>>().join("\n");
    write(&cubes.join("bad/short.cube"), short.as_bytes());
    write(&cubes.join("bad/one-d.cube"), b"LUT_1D_SIZE 4\n0 0 0\n");
    write(
        &cubes.join("bad/sample.cube"),
        cube_text(4).replace("0.4 0.0 0.0", "0 x 0").as_bytes(),
    );
    write(&cubes.join(".hidden/secret.cube"), cube_text(5).as_bytes());
    write(&cubes.join("notes.txt"), b"not a lut");

    let started = service
        .start_style_import(std::slice::from_ref(&cubes))
        .unwrap();
    let status = wait_done(&service, started.job_id);
    assert_eq!(status.phase, "done");
    assert_eq!(status.warnings.len(), 0);
    assert_eq!(status.processed, status.total);

    let warm = row(&status, "Cubes/looks/warm.cube");
    let copy = row(&status, "Cubes/looks/copy.cube");
    let other = row(&status, "Cubes/other/warm.cube");
    assert_eq!(warm.status, "imported");
    assert!(warm.usable);
    assert_eq!(copy.status, "duplicate");
    assert_eq!(copy.resource_id, warm.resource_id, "重复行定位已有资源");
    assert_eq!(other.status, "imported");
    assert_ne!(other.resource_id, warm.resource_id, "同名异表各有身份");
    assert_eq!(other.display_name, warm.display_name);
    assert_ne!(other.short_digest, warm.short_digest);

    assert_eq!(
        row(&status, "Cubes/bad/binary.cube").reason,
        "cube.binary_content"
    );
    assert_eq!(
        row(&status, "Cubes/bad/utf16.cube").reason,
        "cube.invalid_encoding"
    );
    assert_eq!(
        row(&status, "Cubes/bad/short.cube").reason,
        "cube.sample_count_mismatch"
    );
    assert_eq!(
        row(&status, "Cubes/bad/one-d.cube").reason,
        "cube.unsupported_table"
    );
    assert_eq!(
        row(&status, "Cubes/bad/sample.cube").reason,
        "cube.invalid_sample"
    );
    assert!(status.rows.iter().all(|row| !row.label.contains("secret")));
    assert!(status.rows.iter().all(|row| !row.label.contains("notes")));

    // 已提交条目可重开。
    let entries = service
        .lut_library()
        .unwrap()
        .list(&lumicraft_service::LutQuery::default())
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(service.style_import_status(None).unwrap().phase, "done");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn preset_reports_keep_converted_values_and_default_selection() {
    let root = temp_root("presets");
    let data = root.join("data");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let inputs = prepare_preset_inputs(&root);
    let started = service
        .start_style_import(&[
            inputs.join("warm.xmp"),
            inputs.join("per-photo.xmp"),
            inputs.join("only-unsupported.xmp"),
            inputs.join("approx-only.xmp"),
        ])
        .unwrap();
    let status = wait_done(&service, started.job_id);
    assert_eq!(status.phase, "done");

    let warm_row = row(&status, "warm.xmp");
    assert_eq!(warm_row.status, "partial");
    assert!(warm_row.usable);
    let exposure = warm_row
        .reports
        .iter()
        .find(|report| report.source_key == "Exposure2012")
        .unwrap();
    assert!(exposure.selected_by_default);
    assert_eq!(exposure.value, Some(0.5));
    let contrast = warm_row
        .reports
        .iter()
        .find(|report| report.source_key == "Contrast2012")
        .unwrap();
    assert!(!contrast.selected_by_default);
    assert_eq!(contrast.value, Some(0.25), "近似转换值随报告持久化");
    let vibrance = warm_row
        .reports
        .iter()
        .find(|report| report.source_key == "Vibrance")
        .unwrap();
    assert!((vibrance.value.unwrap() - 0.4).abs() < 1e-6);

    assert_eq!(row(&status, "per-photo.xmp").reason, "preset.per_photo");
    let unsupported = row(&status, "only-unsupported.xmp");
    assert_eq!(unsupported.status, "failed");
    assert_eq!(unsupported.reason, "preset.no_usable_items");
    assert!(!unsupported.reports.is_empty(), "无可用项仍可排查原因");
    assert_eq!(row(&status, "approx-only.xmp").status, "imported");

    // 重开档库仍保留全部可用值、默认选择与报告。
    let archive = service.archive().unwrap();
    let entries = archive.list_presets().unwrap();
    assert_eq!(entries.len(), 2);
    let warm_id = &warm_row.resource_id;
    let record = archive.load_preset(warm_id).unwrap();
    assert_eq!(record.patch.entries.len(), 3, "直接与近似转换值一起保存");
    assert_eq!(
        record.default_keys,
        Some(vec!["exposure.ev".to_string()]),
        "默认只选直接兼容项"
    );
    let meta = archive
        .style_meta(lumicraft_service::archive::StyleKind::Preset, warm_id)
        .unwrap();
    assert!(meta.import_report.contains("selectedByDefault"));
    assert!(meta.import_report.contains("0.25"));

    let _ = std::fs::remove_dir_all(&root);
}

fn prepare_preset_inputs(root: &Path) -> PathBuf {
    let inputs = root.join("inputs");
    let warm = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/develop-presets/warm-develop.xmp"
    ))
    .unwrap();
    write(&inputs.join("warm.xmp"), &warm);
    let per_photo = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/develop-presets/per-photo.xmp"
    ))
    .unwrap();
    write(&inputs.join("per-photo.xmp"), &per_photo);
    let only_unsupported = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/develop-presets/warm-develop.xmp"
    ))
    .unwrap()
    .lines()
    .filter(|line| {
        !line.contains("Exposure2012")
            && !line.contains("Contrast2012")
            && !line.contains("Vibrance")
    })
    .collect::<Vec<_>>()
    .join("\n");
    write(
        &inputs.join("only-unsupported.xmp"),
        only_unsupported.as_bytes(),
    );
    let approx_only = only_unsupported.replace(
        "CameraProfile=\"Linear\"",
        "Contrast2012=\"+25\"\n    crs:Vibrance=\"+40\"",
    );
    write(&inputs.join("approx-only.xmp"), approx_only.as_bytes());
    inputs
}

#[test]
fn preset_retry_and_duplicate_flow() {
    let root = temp_root("preset-retry");
    let data = root.join("data");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let inputs = prepare_preset_inputs(&root);
    let started = service
        .start_style_import(&[
            inputs.join("warm.xmp"),
            inputs.join("per-photo.xmp"),
            inputs.join("only-unsupported.xmp"),
            inputs.join("approx-only.xmp"),
        ])
        .unwrap();
    let status = wait_done(&service, started.job_id);
    let warm_id = row(&status, "warm.xmp").resource_id.clone();
    // 重跑原选择：已提交项按重复安全返回；失败项仍单独可重试。
    let all_retry = service.retry_style_import(status.job_id, "all").unwrap();
    let all_status = wait_done(&service, all_retry.job_id);
    assert_eq!(all_status.total, 4);
    assert_eq!(row(&all_status, "warm.xmp").status, "duplicate");
    assert_eq!(row(&all_status, "approx-only.xmp").status, "duplicate");
    assert_eq!(row(&all_status, "per-photo.xmp").status, "failed");
    let failed_retry = service
        .retry_style_import(all_status.job_id, "failed")
        .unwrap();
    let failed_status = wait_done(&service, failed_retry.job_id);
    assert_eq!(failed_status.total, 2);
    assert_eq!(row(&failed_status, "per-photo.xmp").status, "failed");
    assert_eq!(row(&failed_status, "only-unsupported.xmp").status, "failed");

    // 再次导入同一预设仍按重复返回。
    let again = service
        .start_style_import(&[inputs.join("warm.xmp")])
        .unwrap();
    let repeat = wait_done(&service, again.job_id);
    assert_eq!(row(&repeat, "warm.xmp").status, "duplicate");
    assert_eq!(row(&repeat, "warm.xmp").resource_id, warm_id);
}

#[test]
fn stop_and_retry_scopes_and_unreadable_directory_warning() {
    let root = temp_root("stop");
    let data = root.join("data");
    let service = EditorService::new();
    service.attach_archive(&data).unwrap();
    let dir = root.join("mixed");
    write(&dir.join("good.cube"), cube_text(7).as_bytes());
    write(&dir.join("bad.cube"), b"LUT0\x01\x00\x00\x00");
    #[cfg(unix)]
    let locked = dir.join("locked");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    }

    let started = service
        .start_style_import(std::slice::from_ref(&dir))
        .unwrap();
    assert!(
        !service.stop_style_import(started.job_id + 1000),
        "不匹配的作业不能停"
    );
    let status = wait_done(&service, started.job_id);
    assert_eq!(status.phase, "done");
    #[cfg(unix)]
    {
        // root 容器读权限不生效时跳过不可读子目录断言。
        let readable = std::fs::read_dir(&locked).is_ok();
        if !readable {
            assert!(
                status
                    .warnings
                    .iter()
                    .any(|warn| warn.reason == "style.import.unreadable_dir"),
                "不可读子目录应记告警: {:?}",
                status.warnings
            );
        }
    }
    // 停止标志对已完成作业可直接收尾重试失败项。
    assert!(service.stop_style_import(started.job_id));
    let retry = service
        .retry_style_import(started.job_id, "failed")
        .unwrap();
    let retry_status = wait_done(&service, retry.job_id);
    assert_eq!(retry_status.total, 1);
    assert_eq!(retry_status.rows[0].label, "bad.cube");
    assert_eq!(retry_status.rows[0].status, "failed");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
    }
    let _ = std::fs::remove_dir_all(&root);
}
