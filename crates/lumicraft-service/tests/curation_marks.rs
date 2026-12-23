//! V4-04/1.2 · 选片标记事务、配对共享与竞争裁决的服务级回归（真实临时文件，不跑 GUI）。
//!
//! 覆盖：两张独立文件各自落盘、相同内容文件互不合并、纯配对批次两侧只推进一次、
//! 单侧在场仍共享并可按工作区共享目标改标、来源/代次过期拒绝、撤回与换目录/重连裁决。

#![allow(
    clippy::doc_markdown,
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat};
use lumicraft_core::ParamValue;
use lumicraft_service::archive::SharedFlag;
use lumicraft_service::curation_flow::{MarkRequest, MarkRequestItem};
use lumicraft_service::{EditorService, OpenSource, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-v404-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(8, 8, |x, y| {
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

fn service_with_archive(data: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(data).unwrap();
    service
}

fn browse(service: &EditorService, paths: &[PathBuf], source: OpenSource) -> (String, u64) {
    let opened = service.accept_browse(paths, source).unwrap();
    let ws = &opened["workspace"];
    let id = ws["workspaceId"].as_str().unwrap().to_string();
    let generation = ws["bindingGeneration"].as_u64().unwrap_or(0);
    (id, generation)
}

fn entry_ids(service: &EditorService) -> Vec<String> {
    service
        .workspace_snapshot()
        .unwrap()
        .entries
        .iter()
        .map(|e| e.photo_id.clone())
        .collect()
}

fn entry_id_named(service: &EditorService, name: &str) -> String {
    service
        .workspace_snapshot()
        .unwrap()
        .entries
        .iter()
        .find(|e| e.name == name)
        .unwrap()
        .photo_id
        .clone()
}

fn file_item(photo_id: &str, expected_revision: u64, flag: SharedFlag) -> MarkRequestItem {
    MarkRequestItem::File {
        photo_id: photo_id.to_string(),
        expected_revision,
        flag,
    }
}

fn pair_item(pair_id: &str, expected_revision: u64, flag: SharedFlag) -> MarkRequestItem {
    MarkRequestItem::Pair {
        pair_id: pair_id.to_string(),
        expected_revision,
        flag,
    }
}

#[test]
fn two_independent_jpegs_both_persist_after_one_batch() {
    let root = temp_dir("two-jpeg");
    let portrait = root.join("portrait.jpg");
    let cat = root.join("cat.jpg");
    std::fs::write(&portrait, png(11)).unwrap();
    std::fs::write(&cat, png(47)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let ids = entry_ids(&service);
    assert_eq!(ids.len(), 2);
    let applied = service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![
                file_item(&ids[0], 0, SharedFlag::Picked),
                file_item(&ids[1], 0, SharedFlag::Picked),
            ],
        })
        .unwrap();
    assert_eq!(applied["applied"], 2);
    let marks = service.curation_marks(&scope).unwrap();
    for id in &ids {
        assert_eq!(marks["flags"][id], 1, "两张独立 JPEG 都应落盘为初选");
        assert_eq!(marks["revisions"][id], 1);
    }
    assert_eq!(marks["pairs"].as_array().unwrap().len(), 0);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn identical_content_files_stay_independent_targets() {
    let root = temp_dir("same-content");
    let a = root.join("dup-a.jpg");
    let b = root.join("dup-b.jpg");
    let bytes = png(33);
    std::fs::write(&a, &bytes).unwrap();
    std::fs::write(&b, &bytes).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let ids = entry_ids(&service);
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![
                file_item(&ids[0], 0, SharedFlag::Selected),
                file_item(&ids[1], 0, SharedFlag::Rejected),
            ],
        })
        .unwrap();
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["flags"][&ids[0]], 2);
    assert_eq!(
        marks["flags"][&ids[1]], 3,
        "相同内容的两份文件按各自路径与目标保存"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn confirmed_pair_updates_once_and_shares_when_only_one_side_present() {
    let root = temp_dir("pair-share");
    let raw = root.join("shot.NEF");
    let jpeg = root.join("shot.JPG");
    std::fs::write(&raw, png(5)).unwrap();
    std::fs::write(&jpeg, png(9)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let raw_id = entry_id_named(&service, "shot.NEF");
    let jpeg_id = entry_id_named(&service, "shot.JPG");
    let confirmed = service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![MarkRequestItem::ConfirmPair {
                raw_id: raw_id.clone(),
                jpeg_id: jpeg_id.clone(),
                expected_raw_revision: 0,
                expected_jpeg_revision: 0,
                flag: SharedFlag::Picked,
            }],
        })
        .unwrap();
    assert_eq!(confirmed["applied"], 1);
    let marks = service.curation_marks(&scope).unwrap();
    let pairs = marks["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 1);
    let pair_id = pairs[0]["pairId"].as_str().unwrap().to_string();
    assert_eq!(pairs[0]["rawId"], raw_id.as_str());
    assert_eq!(pairs[0]["jpegId"], jpeg_id.as_str());
    assert_eq!(pairs[0]["revision"], 1);
    assert_eq!(marks["flags"][&raw_id], 1);
    assert_eq!(marks["flags"][&jpeg_id], 1);

    // 纯配对批次：两侧只推进一次修订（1→2），不是两侧各加一次。
    let applied = service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![pair_item(&pair_id, 1, SharedFlag::Selected)],
        })
        .unwrap();
    assert_eq!(applied["applied"], 1);
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["pairs"][0]["revision"], 2);
    assert_eq!(marks["flags"][&raw_id], 2);
    assert_eq!(marks["flags"][&jpeg_id], 2);

    // 仅 JPEG 在场的新清单：仍返回共享目标与修订，按 pairId 改标。
    let (only_scope, only_gen) = browse(&service, std::slice::from_ref(&jpeg), OpenSource::Single);
    let only_ids = entry_ids(&service);
    let marks = service.curation_marks(&only_scope).unwrap();
    assert_eq!(marks["flags"][&only_ids[0]], 2);
    assert_eq!(marks["revisions"][&only_ids[0]], 2);
    let pairs = marks["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 1, "单侧在场仍投影已确认配对");
    assert!(pairs[0]["rawId"].is_null());
    assert_eq!(pairs[0]["jpegId"], only_ids[0].as_str());
    assert_eq!(pairs[0]["revision"], 2);
    let applied = service
        .curation_apply_marks(&MarkRequest {
            scope: only_scope.clone(),
            binding_generation: only_gen,
            items: vec![pair_item(&pair_id, 2, SharedFlag::Rejected)],
        })
        .unwrap();
    assert_eq!(applied["applied"], 1);
    let marks = service.curation_marks(&only_scope).unwrap();
    assert_eq!(marks["pairs"][0]["revision"], 3);
    assert_eq!(marks["flags"][&only_ids[0]], 3);

    // 原清单再读也是共享值；两侧继续各自修图互不影响（共享标记在 pair 上）。
    let (again_scope, _) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let marks = service.curation_marks(&again_scope).unwrap();
    assert_eq!(marks["pairs"][0]["revision"], 3);
    for id in entry_ids(&service) {
        assert_eq!(marks["flags"][&id], 3);
    }
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_source_or_generation_rejects_mark_and_undo_whole() {
    let root = temp_dir("stale-source");
    let dir1 = root.join("one");
    let dir2 = root.join("two");
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::create_dir_all(&dir2).unwrap();
    let a = dir1.join("a.jpg");
    let b = dir2.join("b.jpg");
    std::fs::write(&a, png(12)).unwrap();
    std::fs::write(&b, png(24)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&dir1), OpenSource::Directory);
    let ids = entry_ids(&service);
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![file_item(&ids[0], 0, SharedFlag::Picked)],
        })
        .unwrap();

    // 绑定代次不符：整笔过期，不落盘。
    let wrong_gen = service.curation_apply_marks(&MarkRequest {
        scope: scope.clone(),
        binding_generation: generation + 1,
        items: vec![file_item(&ids[0], 1, SharedFlag::Rejected)],
    });
    assert!(matches!(wrong_gen, Err(ServiceError::Stale("workspace"))));

    // 换目录后旧来源申请过期；撤回同样过期。
    let (scope2, gen2) = browse(&service, std::slice::from_ref(&dir2), OpenSource::Directory);
    let ids2 = entry_ids(&service);
    let old_apply = service.curation_apply_marks(&MarkRequest {
        scope: scope.clone(),
        binding_generation: generation,
        items: vec![file_item(&ids[0], 1, SharedFlag::Rejected)],
    });
    assert!(matches!(old_apply, Err(ServiceError::Stale("workspace"))));
    assert!(matches!(
        service.curation_undo_marks(&scope, Some(generation)),
        Err(ServiceError::Stale("workspace"))
    ));
    // 新来源可独立提交与读回。
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope2.clone(),
            binding_generation: gen2,
            items: vec![file_item(&ids2[0], 0, SharedFlag::Selected)],
        })
        .unwrap();
    let undo_wrong = service.curation_undo_marks(&scope2, Some(gen2 + 7));
    assert!(matches!(undo_wrong, Err(ServiceError::Stale("workspace"))));
    // 新来源打开时撤回：恢复其自身最近一次提交。
    let undone = service.curation_undo_marks(&scope2, Some(gen2)).unwrap();
    assert_eq!(undone["undone"], true);
    assert_eq!(undone["outcome"], "undone");
    let none = service.curation_undo_marks(&scope2, Some(gen2)).unwrap();
    assert_eq!(none["outcome"], "none");
    // 原来源重新打开：先前成功值仍在，过期申请未写入。
    let (reopened, _) = browse(&service, std::slice::from_ref(&dir1), OpenSource::Directory);
    let marks = service.curation_marks(&reopened).unwrap();
    let reopened_ids = entry_ids(&service);
    assert_eq!(marks["flags"][&reopened_ids[0]], 1);
    assert_eq!(marks["revisions"][&reopened_ids[0]], 1);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn relocation_bumps_generation_and_old_requests_go_stale() {
    let root = temp_dir("relocate");
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let a = group.join("A.png");
    let b = group.join("B.png");
    std::fs::write(&a, png(21)).unwrap();
    std::fs::write(&b, png(63)).unwrap();
    let service = service_with_archive(&root.join("data"));
    service
        .open_group_with_source(&[a.clone(), b.clone()], OpenSource::Files)
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let a_id = ws.entries[0].photo_id.clone();
    let generation = ws.binding_generation;
    let scope = ws.id.clone();
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![file_item(&a_id, 0, SharedFlag::Picked)],
        })
        .unwrap();
    // 给 A 落一条已提交编辑，使项目绑定可被重连核对。
    service.activate_photo(&a_id).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let saved = service.save_project("迁移").unwrap();
    let project_id = saved.project_id.clone();
    service.close_archive().unwrap();
    drop(service);

    let moved = root.join("moved");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::copy(&a, moved.join("A.png")).unwrap();
    std::fs::copy(&b, moved.join("B.png")).unwrap();
    let service2 = service_with_archive(&root.join("data"));
    let opened = service2.open_project(&project_id).unwrap();
    let ws = service2.workspace_snapshot().unwrap();
    let scope_after = ws.id.clone();
    let generation_before = ws.binding_generation;
    assert_eq!(opened["workspace"]["projectId"], project_id.as_str());
    // 记录迁移前的标记修订，迁移后按新代次提交。
    let marks = service2.curation_marks(&scope_after).unwrap();
    let a_after = ws
        .entries
        .iter()
        .find(|e| e.name == "A.png")
        .unwrap()
        .photo_id
        .clone();
    assert_eq!(marks["flags"][&a_after], 1);
    let detail = service2.project_detail(&project_id).unwrap();
    let member_ids: Vec<String> = detail.members.iter().map(|m| m.member_id.clone()).collect();
    let committed = service2
        .commit_directory_relocation(&project_id, &moved, &member_ids)
        .unwrap();
    let generation_after = committed["bindingGeneration"].as_u64().unwrap();
    assert!(generation_after > generation_before);
    let ws = service2.workspace_snapshot().unwrap();
    assert_eq!(ws.binding_generation, generation_after);
    let a_now = ws
        .entries
        .iter()
        .find(|e| e.name == "A.png")
        .unwrap()
        .photo_id
        .clone();
    // 旧代次的改标与撤回都过期；新代次提交落到迁移后的绑定。
    let stale = service2.curation_apply_marks(&MarkRequest {
        scope: scope_after.clone(),
        binding_generation: generation_before,
        items: vec![file_item(&a_now, 1, SharedFlag::Rejected)],
    });
    assert!(matches!(stale, Err(ServiceError::Stale("workspace"))));
    assert!(matches!(
        service2.curation_undo_marks(&scope_after, Some(generation_before)),
        Err(ServiceError::Stale("workspace"))
    ));
    let fresh = service2
        .curation_apply_marks(&MarkRequest {
            scope: scope_after.clone(),
            binding_generation: generation_after,
            items: vec![file_item(&a_now, 1, SharedFlag::Selected)],
        })
        .unwrap();
    assert_eq!(fresh["applied"], 1);
    let marks = service2.curation_marks(&scope_after).unwrap();
    assert_eq!(marks["flags"][&a_now], 2);
    service2.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn confirm_pair_checks_side_revisions_through_service() {
    let root = temp_dir("confirm");
    let raw = root.join("r.NEF");
    let jpeg = root.join("r.JPG");
    let extra = root.join("solo.jpg");
    std::fs::write(&raw, png(7)).unwrap();
    std::fs::write(&jpeg, png(15)).unwrap();
    std::fs::write(&extra, png(29)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let raw_id = entry_id_named(&service, "r.NEF");
    let jpeg_id = entry_id_named(&service, "r.JPG");
    // JPEG 已有一份独立标记（修订 1）；另有一份无关文件的普通改标留下最近撤回记录。
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![file_item(&jpeg_id, 0, SharedFlag::Picked)],
        })
        .unwrap();
    let extra_id = entry_id_named(&service, "solo.jpg");
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![file_item(&extra_id, 0, SharedFlag::Picked)],
        })
        .unwrap();
    // 旧修订确认整笔退回，不产生关系。
    let stale = service.curation_apply_marks(&MarkRequest {
        scope: scope.clone(),
        binding_generation: generation,
        items: vec![MarkRequestItem::ConfirmPair {
            raw_id: raw_id.clone(),
            jpeg_id: jpeg_id.clone(),
            expected_raw_revision: 0,
            expected_jpeg_revision: 0,
            flag: SharedFlag::Picked,
        }],
    });
    assert!(stale.is_err());
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["pairs"].as_array().unwrap().len(), 0);
    // 带最新修订确认成功，且不覆盖先前无关普通改标的撤回记录。
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![MarkRequestItem::ConfirmPair {
                raw_id: raw_id.clone(),
                jpeg_id: jpeg_id.clone(),
                expected_raw_revision: 0,
                expected_jpeg_revision: 1,
                flag: SharedFlag::Selected,
            }],
        })
        .unwrap();
    let undone = service
        .curation_undo_marks(&scope, Some(generation))
        .unwrap();
    assert_eq!(undone["outcome"], "undone");
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["flags"][&extra_id], 0, "撤回恢复无关的普通改标");
    assert_eq!(marks["pairs"][0]["revision"], 1);
    assert_eq!(
        marks["pairs"][0]["sharedFlag"], 2,
        "撤回普通改标不改配对共享值"
    );
    // 再撤回无记录。
    let none = service
        .curation_undo_marks(&scope, Some(generation))
        .unwrap();
    assert_eq!(none["outcome"], "none");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn concurrent_switch_and_mark_adjudicate_to_success_or_stale() {
    use std::sync::Arc;
    let root = temp_dir("race");
    let dir1 = root.join("one");
    let dir2 = root.join("two");
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::create_dir_all(&dir2).unwrap();
    std::fs::write(dir1.join("a.jpg"), png(31)).unwrap();
    std::fs::write(dir2.join("b.jpg"), png(64)).unwrap();
    let service = Arc::new(service_with_archive(&root.join("data")));
    let (scope, generation) = browse(&service, std::slice::from_ref(&dir1), OpenSource::Directory);
    let ids = entry_ids(&service);
    let switcher = {
        let service = Arc::clone(&service);
        let dir1 = dir1.clone();
        let dir2 = dir2.clone();
        std::thread::spawn(move || {
            for round in 0..12 {
                let dir = if round % 2 == 0 { &dir2 } else { &dir1 };
                let _ = service.accept_browse(std::slice::from_ref(dir), OpenSource::Directory);
            }
        })
    };
    let mut outcomes = Vec::new();
    for round in 0..12 {
        let result = service.curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![file_item(&ids[0], 0, SharedFlag::Picked)],
        });
        outcomes.push(match result {
            Ok(_) => "ok",
            Err(ServiceError::Stale(_)) => "stale",
            Err(error) => panic!(
                "提交与换源竞争只应成功或过期，实际：{}",
                error.stable_code()
            ),
        });
        if round == 6 {
            let _ = service.curation_undo_marks(&scope, Some(generation));
        }
    }
    switcher.join().unwrap();
    assert_eq!(outcomes.len(), 12);
    assert!(
        outcomes
            .iter()
            .all(|outcome| *outcome == "ok" || *outcome == "stale")
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn confirmed_pair_keeps_independent_editing_on_both_sides() {
    let root = temp_dir("pair-edit");
    let raw = root.join("twin.NEF");
    let jpeg = root.join("twin.JPG");
    std::fs::write(&raw, png(17)).unwrap();
    std::fs::write(&jpeg, png(41)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let raw_id = entry_id_named(&service, "twin.NEF");
    let jpeg_id = entry_id_named(&service, "twin.JPG");
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![MarkRequestItem::ConfirmPair {
                raw_id: raw_id.clone(),
                jpeg_id: jpeg_id.clone(),
                expected_raw_revision: 0,
                expected_jpeg_revision: 0,
                flag: SharedFlag::Selected,
            }],
        })
        .unwrap();
    // 两侧各自续修：给 RAW 落一步编辑，JPEG 仍是独立起点；共享标记不随编辑改变。
    service.activate_photo(&raw_id).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.32))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    assert_eq!(service.revision(), Some(1));
    service.activate_photo(&jpeg_id).unwrap();
    assert_eq!(
        service.workspace_snapshot().unwrap().current.as_deref(),
        Some(jpeg_id.as_str())
    );
    assert_eq!(
        service.revision(),
        Some(0),
        "JPEG 有独立起点，不带 RAW 的修法"
    );
    service
        .set_param("tone.contrast", ParamValue::F32(0.66))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    assert_eq!(service.revision(), Some(1));
    service.activate_photo(&raw_id).unwrap();
    assert_eq!(service.revision(), Some(1), "回 RAW 仍回到自己的已存修订");
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["pairs"][0]["sharedFlag"], 2);
    assert_eq!(marks["pairs"][0]["editSource"], "", "确认配对不改续修来源");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn recording_edit_source_keeps_shared_flag_and_mark_undo() {
    let root = temp_dir("edit-source");
    let raw = root.join("twin.NEF");
    let jpeg = root.join("twin.JPG");
    std::fs::write(&raw, png(13)).unwrap();
    std::fs::write(&jpeg, png(51)).unwrap();
    let service = service_with_archive(&root.join("data"));
    let (scope, generation) = browse(&service, std::slice::from_ref(&root), OpenSource::Directory);
    let raw_id = entry_id_named(&service, "twin.NEF");
    let jpeg_id = entry_id_named(&service, "twin.JPG");
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![MarkRequestItem::ConfirmPair {
                raw_id: raw_id.clone(),
                jpeg_id: jpeg_id.clone(),
                expected_raw_revision: 0,
                expected_jpeg_revision: 0,
                flag: SharedFlag::Selected,
            }],
        })
        .unwrap();
    let marks = service.curation_marks(&scope).unwrap();
    let pair_id = marks["pairs"][0]["pairId"].as_str().unwrap().to_string();
    service
        .curation_apply_marks(&MarkRequest {
            scope: scope.clone(),
            binding_generation: generation,
            items: vec![pair_item(&pair_id, 1, SharedFlag::Picked)],
        })
        .unwrap();
    // 显式切侧记录续修侧：不推进配对修订，不改变共享标记。
    let recorded = service
        .curation_record_edit_source(&scope, &jpeg_id)
        .unwrap();
    assert_eq!(recorded["recorded"], true);
    assert_eq!(recorded["editSource"], "jpeg");
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["pairs"][0]["revision"], 2, "记录续修侧不推进共享修订");
    assert_eq!(marks["pairs"][0]["sharedFlag"], 1);
    assert_eq!(marks["pairs"][0]["editSource"], "jpeg");
    // 换侧保留共享标记及其撤回资格：撤回仍有效，恢复旧共享值且续修侧保留。
    let undone = service
        .curation_undo_marks(&scope, Some(generation))
        .unwrap();
    assert_eq!(undone["outcome"], "undone");
    let marks = service.curation_marks(&scope).unwrap();
    assert_eq!(marks["pairs"][0]["sharedFlag"], 2);
    assert_eq!(marks["pairs"][0]["editSource"], "jpeg");
    // 独立文件记录不报错也不建立配对。
    let solo = root.join("solo.jpg");
    std::fs::write(&solo, png(99)).unwrap();
    let (solo_scope, _) = browse(&service, std::slice::from_ref(&solo), OpenSource::Single);
    let solo_id = entry_id_named(&service, "solo.jpg");
    let none = service
        .curation_record_edit_source(&solo_scope, &solo_id)
        .unwrap();
    assert_eq!(none["recorded"], false);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clearing_mark_with_d_keeps_edit_star_and_original_bytes() {
    let root = temp_dir("clear-d");
    let photo = root.join("keep.jpg");
    let original = png(23);
    std::fs::write(&photo, &original).unwrap();
    let service = service_with_archive(&root.join("data"));
    // 显式多选来源按入组条目打星。
    service
        .open_group_with_source(std::slice::from_ref(&photo), OpenSource::Files)
        .unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let photo_id = ws.entries[0].photo_id.clone();
    assert!(ws.is_starred(&photo_id), "入组即有星标收藏");
    // 标精选并落一步编辑。
    service
        .curation_apply_marks(&MarkRequest {
            scope: ws.id.clone(),
            binding_generation: ws.binding_generation,
            items: vec![file_item(&photo_id, 0, SharedFlag::Selected)],
        })
        .unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.45))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    assert_eq!(service.revision(), Some(1));
    // 按 D 清除选片标记：只恢复标记，原片、编辑版本与收藏保留。
    service
        .curation_apply_marks(&MarkRequest {
            scope: ws.id.clone(),
            binding_generation: ws.binding_generation,
            items: vec![file_item(&photo_id, 1, SharedFlag::None)],
        })
        .unwrap();
    let marks = service.curation_marks(&ws.id).unwrap();
    assert_eq!(marks["flags"][&photo_id], 0);
    assert_eq!(marks["revisions"][&photo_id], 2);
    assert_eq!(service.revision(), Some(1), "编辑版本不被清除标记影响");
    assert!(
        service.workspace_snapshot().unwrap().is_starred(&photo_id),
        "收藏星标保留"
    );
    assert_eq!(std::fs::read(&photo).unwrap(), original, "原片字节未变");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
