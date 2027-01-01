//! V4-23 任务 3.2–3.3：冻结身份、共享发布保护与目录替换阻断。

#![allow(clippy::unwrap_used, reason = "发布保护契约测试按逐项结果断言")]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_service::cli_archive::{ArchiveIdentity, ReadOnlyArchive};
use lumicraft_service::cli_export::{
    CliExportRequest, CliInputItem, CliInputSource, RowState, execute_rows, plan_rows,
};
use lumicraft_service::export::OutputFormat;

#[path = "support/ramp.rs"]
mod ramp;

fn workdir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v423-publish-{tag}-{nanos}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn request(out_dir: &Path, inputs: &[PathBuf]) -> CliExportRequest {
    CliExportRequest {
        out_dir: out_dir.to_path_buf(),
        format: OutputFormat::Png,
        long_edge: None,
        preset: None,
        external_lut: None,
        set: BTreeMap::new(),
        sources: BTreeMap::new(),
        items: inputs
            .iter()
            .map(|path| CliInputItem {
                selector: path.to_string_lossy().to_string(),
                source: CliInputSource::File(path.clone()),
            })
            .collect(),
        archive: None,
    }
}

#[test]
fn directory_replacement_after_plan_blocks_publish_without_touching_replacement() {
    let root = workdir("dirswap");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let png = root.join("source.png");
    fs::write(&png, ramp::ramp_png(24, 16, 255)).unwrap();

    let req = request(&out, std::slice::from_ref(&png));
    let prepared = plan_rows(&req).unwrap();
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].plan.state, RowState::Ready);

    // 预检之后替换目标目录：新目录与原 DirHandle 指向不同 inode。
    fs::rename(&out, root.join("out-old")).unwrap();
    fs::create_dir_all(&out).unwrap();

    let batch = execute_rows(&req, prepared).unwrap();
    assert_eq!(batch.summary.published, 0);
    assert_eq!(batch.summary.not_attempted, 1);
    assert_eq!(batch.summary.failed, 0);
    assert_eq!(
        batch.global_error.as_ref().unwrap().code,
        "output.dir_changed"
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0, "不得向替代目录写出");
    for entry in fs::read_dir(root.join("out-old")).unwrap().flatten() {
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".lumicraft-"),
            "不得残留暂存文件"
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn source_change_after_plan_fails_only_that_row() {
    let root = workdir("srcchange");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let a = root.join("a.png");
    let b = root.join("b.png");
    fs::write(&a, ramp::ramp_png(24, 16, 255)).unwrap();
    fs::write(&b, ramp::ramp_png(24, 16, 255)).unwrap();

    let req = request(&out, &[a.clone(), b.clone()]);
    let prepared = plan_rows(&req).unwrap();
    fs::write(&a, ramp::ramp_png(24, 16, 128)).unwrap();

    let batch = execute_rows(&req, prepared).unwrap();
    assert_eq!(batch.summary.published, 1);
    assert_eq!(batch.summary.failed, 1);
    assert_eq!(
        batch.outcomes[0].reason.as_ref().unwrap().code,
        "source.changed"
    );
    assert_eq!(batch.outcomes[1].state, RowState::Published);
    assert!(out.join("b.png").exists());
    assert!(!out.join("a.png").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn parallel_publish_to_same_target_keeps_exactly_one_original() {
    let root = workdir("parallel");
    let out = Arc::new(root.join("out"));
    fs::create_dir_all(out.as_ref()).unwrap();
    let png = root.join("source.png");
    fs::write(&png, ramp::ramp_png(24, 16, 255)).unwrap();
    let req = Arc::new(request(&out, std::slice::from_ref(&png)));

    let handles: Vec<_> = (0..4)
        .map(|_| {
            let req = Arc::clone(&req);
            let out = Arc::clone(&out);
            thread::spawn(move || {
                let prepared = plan_rows(&req).unwrap();
                let batch = execute_rows(&req, prepared).unwrap();
                (
                    batch.summary.published,
                    fs::read_dir(out.as_ref()).unwrap().count(),
                )
            })
        })
        .collect();
    let mut published = 0;
    for handle in handles {
        let (p, files) = handle.join().unwrap();
        published += p;
        assert_eq!(files, 1);
    }
    assert_eq!(published, 1, "同一目标并行发布只能成功一次");
    assert!(out.join("source.png").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn directory_replacement_after_staging_still_never_writes_to_replacement() {
    let root = workdir("stageswap");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let handle = Arc::new(lumicraft_io::dir_fs::DirHandle::open(&out).unwrap());
    let mut staged =
        lumicraft_io::Staged::stage_in_handle(Arc::clone(&handle), "成片.png", "cli").unwrap();
    staged
        .write(b"encoded", &lumicraft_io::Faults::None)
        .unwrap();

    fs::rename(&out, root.join("out-old")).unwrap();
    fs::create_dir_all(&out).unwrap();

    let mut journal = lumicraft_io::OutcomeJournal::new();
    let bytes = staged
        .publish(&lumicraft_io::Faults::None, &mut journal)
        .unwrap();
    assert_eq!(bytes, 7);
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        0,
        "替代目录不得出现成片或临时文件"
    );
    assert_eq!(fs::read(root.join("out-old/成片.png")).unwrap(), b"encoded");
    assert!(!handle.still_resolves(), "原句柄应识别目录路径已变化");

    // 发布前放弃：暂存文件清理干净，不认领已有目标。
    let out2 = root.join("out2");
    fs::create_dir_all(&out2).unwrap();
    let handle2 = Arc::new(lumicraft_io::dir_fs::DirHandle::open(&out2).unwrap());
    let mut staged2 = lumicraft_io::Staged::stage_in_handle(handle2, "成片.png", "cli").unwrap();
    staged2
        .write(b"encoded", &lumicraft_io::Faults::None)
        .unwrap();
    assert!(
        staged2
            .publish(&lumicraft_io::Faults::BeforeLink, &mut journal)
            .is_err()
    );
    assert_eq!(fs::read_dir(&out2).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn archive_instance_identity_binding_detects_full_replacement() {
    let root = workdir("archiveid");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let created = lumicraft_service::archive::Archive::open(&workspace).unwrap();
    drop(created);
    let first = ReadOnlyArchive::open(&workspace).unwrap();
    let id: ArchiveIdentity = first.identity().clone();
    assert_ne!(id.generation, "");
    assert_ne!(id.file_identity, "");
    drop(first);
    fs::remove_dir_all(&workspace).unwrap();
    fs::create_dir_all(&workspace).unwrap();
    let created = lumicraft_service::archive::Archive::open(&workspace).unwrap();
    drop(created);
    let second = ReadOnlyArchive::open(&workspace).unwrap();
    assert_ne!(*second.identity(), id, "整库替换必须改变档库实例身份");
    fs::remove_dir_all(root).unwrap();
}
