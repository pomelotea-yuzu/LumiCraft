//! 本机真实 Core ML 安装、重新打开和工具复核。模型与样片由本机验证入口提供。

#![cfg(target_os = "macos")]

use std::path::PathBuf;

use lumicraft_core::AutoRegionKind;
use lumicraft_service::{EditorService, local_models::catalog_manifest};

#[test]
#[ignore = "需要登记的模型原件和真实天空样片"]
fn verified_model_can_be_installed_and_used_after_reopen() {
    let package = PathBuf::from(std::env::var_os("LUMICRAFT_V313_TEST_PACKAGE").unwrap());
    let photo = PathBuf::from(std::env::var_os("LUMICRAFT_V313_TEST_PHOTO").unwrap());
    let root = PathBuf::from(std::env::var_os("LUMICRAFT_V313_TEST_ROOT").unwrap())
        .join(format!("run-{}", std::process::id()));
    let (manifest, _) = catalog_manifest("sky-seg-small").unwrap();
    let service = EditorService::new();
    service.set_model_root(root.clone());
    let (task, start) = service
        .model_begin(&manifest.resource_id, &manifest.version)
        .unwrap();
    assert!(start);
    assert!(
        !service
            .model_begin(&manifest.resource_id, &manifest.version)
            .unwrap()
            .1
    );
    service.model_execute(task.id, Some(package));
    let outcome = service.model_task().unwrap();
    assert_eq!(outcome.phase, "ready", "{outcome:?}");
    drop(service);

    let service = EditorService::new();
    service.set_model_root(root.clone());
    service.attach_archive(&root.join("archive")).unwrap();
    let directory = service.local_model_catalog();
    assert_eq!(directory["download"]["installedVersion"], manifest.version);
    service.open(&photo).unwrap();
    let detection = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    let candidate = detection
        .candidates
        .first()
        .expect("应从已安装模型得到真实天空候选");
    assert!(detection.provider.contains(&manifest.version));
    assert!(candidate.preview.iter().any(|&value| value > 0));
    let applied = service
        .confirm_seen_auto(AutoRegionKind::Sky, false, &candidate.candidate_id)
        .unwrap();

    let old = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    let old_id = &old.candidates[0].candidate_id;
    service
        .model_remove(&manifest.resource_id, &manifest.version)
        .unwrap();
    assert!(
        service
            .confirm_seen_auto(AutoRegionKind::Sky, true, old_id)
            .is_err()
    );
    let existing = service.auto_region_status().unwrap();
    assert_eq!(existing[0].object_id, applied.object_id);
    assert_eq!(existing[0].reason, "inactive"); // 还没有增加非零局部调整。
    assert!(
        !root
            .join("models")
            .join(&manifest.resource_id)
            .join("active")
            .exists()
    );
}
