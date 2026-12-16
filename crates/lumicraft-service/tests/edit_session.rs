//! 单张工作区的编辑与存档端到端（任务 1.2／1.3 的 W02–W04 单元侧证据）。
//!
//! 这里跑的是**真实服务入口 + 真实 SQLite 文件**：合成 PNG 夹具、临时数据目录、
//! 真实的第二次进程内会话。跨进程强杀与第二进程拒绝在 [`archive_crash`] 里取证。

use sha2::{Digest as _, Sha256};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_service::archive::{Archive, Lookup, SourceBinding};
use lumicraft_service::{
    ArchiveNote, CommitOutcome, CropRect, Domain, EditDocument, EditPatch, EditorService,
    LeaveStatus, ParamKey, ParamValue, SaveState, SourceKind,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-workspace-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    // 每行一个 filter 字节 0（None），后接 RGBA8 像素
    let mut row = vec![0u8];
    row.extend_from_slice(&rgba.repeat(width as usize));
    let mut raw = Vec::new();
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &zlib(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut chunk = Vec::new();
        let len = u32::try_from(body.len()).expect("夹具远小于 4 GiB");
        chunk.extend_from_slice(&len.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn zlib(raw: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    let mut e = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(raw).unwrap();
    e.finish().unwrap()
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut h = 0xFFFF_FFFFu32;
    for b in tag.iter().chain(body.iter()) {
        h ^= u32::from(*b);
        for _ in 0..8 {
            h = (h >> 1) ^ (0xEDB8_8320 & (h & 1).wrapping_neg());
        }
    }
    !h
}

fn source(dir: &Path, name: &str, rgba: [u8; 4]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, png(8, 6, rgba)).unwrap();
    path
}

fn data(dir: &Path) -> PathBuf {
    let d = dir.join("app-data");
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 补丁别名：让测试读起来像用户动作。
mod patches {
    use lumicraft_core::{CropRect, GradientEnd, LocalRegion};
    use lumicraft_service::EditPatch;

    pub fn crop(x: u32, y: u32, width: u32, height: u32) -> EditPatch {
        EditPatch::Crop(Some(CropRect {
            x,
            y,
            width,
            height,
        }))
    }

    pub fn gradient() -> EditPatch {
        EditPatch::LocalRegion(LocalRegion::linear(
            1,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd { x: 8.0, y: 0.0 },
            -1.0,
        ))
    }
}

#[test]
fn continuous_drag_yields_one_revision_and_cancel_writes_nothing() {
    let dir = workdir("drag");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [30, 40, 50, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let token = service.begin_gesture().unwrap();
    for value in [0.2, 0.7, 1.1, 1.4] {
        service
            .draft_apply(
                token,
                &[lumicraft_service::EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(value),
                }],
            )
            .unwrap();
        // 草稿期间存档里没有任何东西
        assert_eq!(service.revision(), Some(0));
    }
    assert_eq!(
        service
            .draft_document()
            .unwrap()
            .global
            .f32(&lumicraft_core::ParamKey::new(Domain::Exposure, "ev")),
        1.4
    );
    service.draft_commit(token).unwrap();
    assert_eq!(service.revision(), Some(1), "连续拖动只产生一次修订");
    assert_eq!(service.undo_depth(), 1);
    // 取消第二个手势：显示恢复原状，且不落库
    let second = service.begin_gesture().unwrap();
    service
        .draft_apply(
            second,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(4.0),
            }],
        )
        .unwrap();
    let restored = service.draft_cancel(second).unwrap();
    assert_eq!(
        restored.content_key(),
        service.document().unwrap().content_key()
    );
    // 迟到确认必须无效
    assert!(service.draft_commit(second).is_err());
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);
    let binding = binding_for(&shot);
    {
        let archive = Archive::open(&db).unwrap();
        assert_eq!(archive.record_count().unwrap(), 1);
        let Lookup::Matched(record) = archive
            .lookup(&binding, SourceKind::Ordinary, (1000, 1000))
            .unwrap()
        else {
            panic!("应命中刚保存的记录")
        };
        assert_eq!(record.revision, 1);
        assert_eq!(ev_of(&record.document), 1.4, "取消的第 4.0 不得进存档");
    }
    std::fs::remove_dir_all(&dir).ok();
}

fn ev_of(doc: &EditDocument) -> f32 {
    doc.global
        .f32(&lumicraft_core::ParamKey::new(Domain::Exposure, "ev"))
}

#[test]
fn open_edit_save_reopen_restores_the_saved_revision() {
    let dir = workdir("roundtrip");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [40, 80, 120, 255]);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    // 打开本身即建立可预览的确认基线，且无档时不写库
    assert_eq!(service.archive_note(), Some(ArchiveNote::Fresh));
    assert_eq!(service.revision(), Some(0));
    assert_eq!(service.undo_depth(), 0, "打开不建撤销项");
    assert_eq!(service.save_state(), SaveState::Saved { revision: 0 });
    service.close_archive().unwrap();
    drop(service);
    assert_eq!(Archive::open(&db).unwrap().record_count().unwrap(), 0);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.5))
        .unwrap();
    service.commit().unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(service.revision(), Some(2));
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 },
        "两次提交合并成一次落库"
    );
    service.close_archive().unwrap();
    drop(service);

    // 重开：命中之前的修订与两步历史（V3-02），从该修订继续递增
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::Restored { revision: 2 })
    );
    assert_eq!(service.revision(), Some(2));
    assert_eq!(ev_of(&service.document().unwrap()), 2.0);
    assert_eq!(service.undo_depth(), 2, "V3-02 重开保留两步撤销历史");
    assert_eq!(service.redo_depth(), 0);
    assert_eq!(
        service.save_state(),
        SaveState::Saved { revision: 2 },
        "刚恢复的版本天然已保存"
    );
    // 恢复后继续编辑三类内容互不影响
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(service.revision(), Some(3), "从持久化修订继续递增");
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(token, &[patches::crop(1, 1, 6, 4), patches::gradient()])
        .unwrap();
    service.draft_commit(token).unwrap();
    let doc = service.document().unwrap();
    assert_eq!(ev_of(&doc), 0.5);
    assert_eq!(
        doc.crop,
        Some(CropRect {
            x: 1,
            y: 1,
            width: 6,
            height: 4
        })
    );
    assert_ne!(doc.local_regions, Vec::new());
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let restored = service.document().unwrap();
    assert_eq!(
        restored.content_key(),
        doc.content_key(),
        "三类内容一起回读"
    );
    assert_eq!(service.revision(), Some(4));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn undo_redo_are_new_revisions_and_persist() {
    let dir = workdir("undo");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [20, 30, 40, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let with_crop = service.begin_gesture().unwrap();
    service
        .draft_apply(with_crop, &[patches::crop(0, 0, 4, 4)])
        .unwrap();
    service.draft_commit(with_crop).unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    assert_eq!(service.save_state(), SaveState::Saved { revision: 2 });

    let back = service.undo().unwrap();
    assert_eq!(back.revision, 3, "撤销是新修订");
    assert!(back.document.crop.is_none());
    assert_eq!(ev_of(&service.document().unwrap()), 1.0);
    let _ = service.flush_saves(Duration::from_secs(5));
    assert_eq!(service.save_state(), SaveState::Saved { revision: 3 });
    service.close_archive().unwrap();
    drop(service);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(service.revision(), Some(3));
    assert!(service.document().unwrap().crop.is_none());
    // 重开后没有历史，但存档内容就是撤销后的那一份
    assert_eq!(ev_of(&service.document().unwrap()), 1.0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn replaced_source_is_reported_and_old_record_survives() {
    let dir = workdir("replace");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [10, 20, 30, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    // 同路径换内容（同尺寸、同时间戳也不行：判定只看摘要）
    let second_bytes = png(8, 6, [200, 210, 220, 255]);
    std::fs::write(&shot, &second_bytes).unwrap();
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::SourceChanged { records: 1 }),
        "必须提示原片已变化"
    );
    assert_eq!(service.revision(), Some(0), "旧记录的修订不得套用");
    assert!(service.document().unwrap().is_baseline(), "不得加载旧编辑");
    assert!(!service.has_unsaved_edits());
    // 新内容自己编辑一版，旧记录仍完整保留
    service
        .set_param("exposure.ev", ParamValue::F32(3.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    {
        // 句柄必须在这一段结束时释放，否则工作区锁会把下一个打开者挡在外面
        let archive = Archive::open(&db).unwrap();
        assert_eq!(
            archive.record_count().unwrap(),
            2,
            "两条记录并存，旧记录未被覆盖"
        );
    }
    // 原字节放回原位仍能精确命中当初的编辑
    std::fs::write(&shot, png(8, 6, [10, 20, 30, 255])).unwrap();
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::Restored { revision: 1 })
    );
    assert_eq!(ev_of(&service.document().unwrap()), 1.0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn switching_photos_keeps_states_isolated() {
    let dir = workdir("switch");
    let db = data(&dir);
    let a = source(&dir, "a.png", [10, 10, 10, 255]);
    let b = source(&dir, "b.png", [90, 90, 90, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();

    service.open(&a).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));

    service.open(&b).unwrap();
    assert_eq!(service.archive_note(), Some(ArchiveNote::Fresh));
    assert!(
        service.document().unwrap().is_baseline(),
        "B 不该继承 A 的编辑"
    );
    service
        .set_param("exposure.ev", ParamValue::F32(-2.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));

    service.open(&a).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::Restored { revision: 1 })
    );
    assert_eq!(ev_of(&service.document().unwrap()), 1.0);
    assert_eq!(service.undo_depth(), 1, "V3-02 重开保留一步提交历史");
    service.close_archive().unwrap();
    drop(service);

    let (ra, rb) = {
        let archive = Archive::open(&db).unwrap();
        let ra = archive
            .lookup(&binding_for(&a), SourceKind::Ordinary, (1000, 1000))
            .unwrap();
        let rb = archive
            .lookup(&binding_for(&b), SourceKind::Ordinary, (1000, 1000))
            .unwrap();
        (ra, rb)
    };
    let (Lookup::Matched(a_rec), Lookup::Matched(b_rec)) = (ra, rb) else {
        panic!("两张图各自命中自己的记录")
    };
    assert_eq!(ev_of(&a_rec.document), 1.0);
    assert_eq!(ev_of(&b_rec.document), -2.0);
    assert_eq!(a_rec.photo_id, b_rec.photo_id - 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn write_failure_leaves_page_dirty_and_retry_recovers() {
    let dir = workdir("fault");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [33, 44, 55, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    assert_eq!(service.save_state(), SaveState::Saved { revision: 1 });

    // 注入一次写失败：状态必须是失败而不是"已保存"，且允许重试
    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    service.commit().unwrap();
    let state = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(state, SaveState::Failed { revision: 2, .. }),
        "写失败必须显式报告: {state:?}"
    );
    assert!(service.has_unsaved_edits());
    // 离页被挡住：失败时留在当前页
    assert!(
        matches!(service.request_leave(), LeaveStatus::Blocked { .. }),
        "保存失败时不得放行离页"
    );
    service.cancel_leave().unwrap();
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    service.retry_save().unwrap();
    let state = service.flush_saves(Duration::from_secs(5));
    assert_eq!(state, SaveState::Saved { revision: 2 }, "重试必须落同一版");
    assert!(!service.has_unsaved_edits());
    assert_eq!(
        service.request_leave(),
        LeaveStatus::Free,
        "落定后可以直接离开"
    );
    service.close_archive().unwrap();
    drop(service);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn abandoned_leave_stays_granted_until_the_user_stays() {
    // 设计 §1：明确放弃＝移除未开写的待办后必须走得掉。若放弃后仍回 Blocked，
    // 前端"放弃并退出"就会被自己的判定第二次拦下，用户关不掉窗口。
    let dir = workdir("giveup-leave");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [21, 22, 23, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.5))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    assert_eq!(service.save_state(), SaveState::Saved { revision: 1 });
    // 注入的触发器只挡 UPDATE：第 1 版先落库，第 2 版才谈得上"写失败"
    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(2.5))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    let first = service.request_leave();
    assert!(
        matches!(first, LeaveStatus::Blocked { .. }),
        "写失败时必须拦住退出: {first:?} / {:?}",
        service.save_state()
    );
    let _ = service.give_up_and_leave();
    assert_eq!(
        service.request_leave(),
        LeaveStatus::Free,
        "放弃后不得再次拦住"
    );
    assert!(
        service.leave_frozen(),
        "放弃并不解除冻结：会话仍是只读离场态"
    );
    // 留下继续编辑 ⇒ 豁免收回，第 2 版仍未落库，不得放行离页
    // （放弃把待办清空了，此时判定是"等待"而不是"失败"：两者都留在当前页）
    service.cancel_leave().unwrap();
    assert!(!service.leave_frozen());
    service
        .set_param("exposure.ev", ParamValue::F32(2.5))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    let again = service.request_leave();
    assert!(
        !matches!(again, LeaveStatus::Free | LeaveStatus::NoSession),
        "取消离页后未落定的编辑仍须拦住退出: {again:?}"
    );
    service.close_archive().unwrap();
    drop(service);
    // 放弃只丢没写成的那一版：库里仍是完整的第 1 版，没被改成半截内容
    let archive = Archive::open(&db).unwrap();
    assert_eq!(
        archive.stored_revision(&binding_for(&shot)).unwrap(),
        Some(1),
        "放弃不得改写已保存版本"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn retry_after_give_up_requeues_the_unsaved_revision() {
    // 「待保存／失败提示」的闭环：放弃把待办与失败记录都清空了，此时角标仍是「未保存」，
    // 若重试只会得到 nothing_to_retry，用户就再也没有把这一版写进去的入口（设计 §2）。
    let dir = workdir("retry-after-giveup");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [41, 42, 43, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(2.0))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(
        service.save_state(),
        SaveState::Failed { revision: 2, .. }
    ));
    // 用户选择放弃并留下：待办与失败记录都被清空，但第 2 版仍未落库
    let _ = service.give_up_and_leave();
    service.cancel_leave().unwrap();
    assert_eq!(service.save_state(), SaveState::Unsaved { revision: 2 });
    // 没解除故障就重试：必须真的再排一次并再次显式失败，而不是"无处可重试"
    service.retry_save().unwrap();
    let state = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(state, SaveState::Failed { revision: 2, .. }),
        "重试必须重新入队同一版: {state:?}"
    );
    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    service.retry_save().unwrap();
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 },
        "解除故障后重试应落同一版"
    );
    service.close_archive().unwrap();
    drop(service);
    let archive = Archive::open(&db).unwrap();
    assert_eq!(
        archive.stored_revision(&binding_for(&shot)).unwrap(),
        Some(2)
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn detached_session_never_traps_the_user_on_leave() {
    // 拿不到工作区锁（第二个进程）时只影响持久化：有未保存编辑也必须能直接退出。
    let dir = workdir("detached-leave");
    let shot = source(&dir, "a.png", [31, 32, 33, 255]);
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(service.save_state(), SaveState::Detached);
    assert_eq!(
        service.request_leave(),
        LeaveStatus::Free,
        "没有存档可等，不该把用户困住"
    );
    assert!(service.leave_frozen(), "离页仍然冻结新提交");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unattached_service_still_edits_and_exports_without_persisting() {
    // 没接存档（诊断入口）：编辑可用、状态是 Detached、不产生任何数据库文件
    let dir = workdir("detached");
    let shot = source(&dir, "a.png", [15, 25, 35, 255]);
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(service.save_state(), SaveState::Detached);
    assert_eq!(service.revision(), Some(1));
    assert_eq!(ev_of(&service.document().unwrap()), 1.0);
    assert!(!dir.join("app-data").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unreadable_path_is_an_open_failure_not_a_missing_archive() {
    let dir = workdir("missing");
    let db = data(&dir);
    let shot = source(&dir, "a.png", [15, 25, 35, 255]);
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let err = service
        .open(&dir.join("does-not-exist.png"))
        .expect_err("路径不存在必须报错");
    assert_eq!(err.stable_code(), "io.open.not_found");
    // 打开失败不改会话：仍是原来那张图、修订仍是 0、没有写任何记录
    let before = service.open_info().unwrap();
    service
        .open(&dir.join("does-not-exist.png"))
        .expect_err("路径不存在必须报错");
    assert_eq!(service.open_info().unwrap().identity, before.identity);
    assert_eq!(service.revision(), Some(0));
    service.close_archive().unwrap();
    drop(service);
    assert_eq!(Archive::open(&db).unwrap().record_count().unwrap(), 0);
    std::fs::remove_dir_all(&dir).ok();
}

fn binding_for(path: &Path) -> SourceBinding {
    let canonical = path.canonicalize().unwrap();
    let bytes = std::fs::read(&canonical).unwrap();
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in &digest {
        write!(hex, "{byte:02x}").expect("写进 String 不会失败");
    }
    SourceBinding::new(canonical, hex)
}

/// C05 T04：失败批不改修订、代次、历史、保存状态或确认文档；下一批可继续。
#[test]
fn failed_batch_keeps_revision_history_generation_and_save_state() {
    let dir = workdir("atomic-batch");
    let shot = dir.join("plain.png");
    std::fs::write(&shot, png(8, 6, [120, 80, 40, 255])).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();

    let token = service.begin_gesture().unwrap();
    let revision = service.revision();
    let generation = service.render_generation();
    let undo = service.undo_depth();
    let save = service.save_state();
    let committed = service.document().unwrap();

    let patches = [
        EditPatch::Global {
            key: "exposure.ev".into(),
            value: ParamValue::F32(0.5),
        },
        EditPatch::Global {
            key: "tone.brightness".into(),
            value: ParamValue::F32(2.0),
        },
    ];
    let err = service.draft_apply(token, &patches).unwrap_err();
    assert_eq!(err.to_string(), "service.document.invalid");
    assert_eq!(service.revision(), revision);
    assert_eq!(service.render_generation(), generation);
    assert_eq!(service.undo_depth(), undo);
    assert_eq!(service.save_state(), save);
    assert_eq!(service.document().unwrap(), committed);
    assert_eq!(
        service.draft_document().unwrap(),
        committed,
        "失败批不得留下草稿"
    );

    // 同一令牌的下一批合法补丁继续，确认恰一修订
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    assert!(matches!(
        service.draft_commit(token).unwrap(),
        CommitOutcome::Committed { .. }
    ));
    assert_eq!(service.revision(), Some(revision.unwrap_or(0) + 1));
    assert_eq!(service.undo_depth(), undo + 1);
    std::fs::remove_dir_all(&dir).ok();
}

fn legacy_image_versions(ordinary: bool) -> lumicraft_core::ImageVersions {
    lumicraft_core::ImageVersions {
        engine: lumicraft_core::LEGACY_ENGINE_VERSION.into(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.into(),
        raw_mapping: if ordinary { None } else { Some("1".into()) },
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.into(),
    }
}

struct StoredRow {
    revision: i64,
    document: String,
    image_versions: String,
    document_schema: i64,
}

fn read_row(dir: &Path, sha: &str) -> StoredRow {
    let conn = rusqlite::Connection::open(dir.join("lumicraft.edits.sqlite3")).unwrap();
    conn.query_row(
        "SELECT revision, document, image_versions, document_schema
           FROM photo_edit WHERE source_sha256 = ?1",
        [sha],
        |row| {
            Ok(StoredRow {
                revision: row.get(0)?,
                document: row.get(1)?,
                image_versions: row.get(2)?,
                document_schema: row.get(3)?,
            })
        },
    )
    .unwrap()
}

/// C05 写出的文档形态：schema 1、只有全局／裁剪／渐变。
fn legacy_document() -> lumicraft_core::LegacyDocument {
    lumicraft_core::LegacyDocument {
        schema: lumicraft_core::LEGACY_DOCUMENT_SCHEMA_VERSION,
        global: lumicraft_core::ParamSet::new(),
        crop: None,
        gradient: None,
    }
}

/// 直接写一行"旧构建当年写的"记录：服务层 `save` 只接受当前版本组合。
fn insert_legacy_row(
    db: &Path,
    binding: &SourceBinding,
    revision: i64,
    versions: &lumicraft_core::ImageVersions,
    document: &lumicraft_core::LegacyDocument,
) {
    use std::os::unix::ffi::OsStrExt as _;
    // 先让应用建库建表（真实旧档也是先有库再写记录），再按旧格式补一行。
    let archive = Archive::open(db).unwrap();
    let path = archive.db_path().to_path_buf();
    drop(archive);
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute(
        "INSERT INTO photo_edit (source_path, source_sha256, revision, document_schema,
                                 image_versions, document, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
        rusqlite::params![
            binding.canonical_path.as_os_str().as_bytes(),
            binding.sha256,
            revision,
            i64::from(document.schema),
            serde_json::to_string(versions).unwrap(),
            document.to_json().unwrap()
        ],
    )
    .unwrap();
}

fn previous_image_versions(ordinary: bool) -> lumicraft_core::ImageVersions {
    lumicraft_core::ImageVersions {
        engine: lumicraft_core::C05_ENGINE_VERSION.into(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.into(),
        raw_mapping: if ordinary { None } else { Some("1".into()) },
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.into(),
    }
}

/// C06/T03：合法 v1（C05）记录先按旧规则校验再迁读；打开不写库，下一次确认落新版。
#[test]
fn legacy_archive_opens_without_write_and_migrates_on_next_commit() {
    let dir = workdir("legacy-migrate");
    let shot = source(&dir, "photo.png", [90, 120, 150, 255]);
    let db = data(&dir);
    let binding = binding_for(&shot);
    let mut legacy = legacy_document();
    legacy
        .global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(1.0),
            SourceKind::Ordinary,
        )
        .unwrap();
    legacy.crop = Some(CropRect {
        x: 1,
        y: 1,
        width: 4,
        height: 3,
    });
    insert_legacy_row(&db, &binding, 4, &previous_image_versions(true), &legacy);
    let before = read_row(&db, &binding.sha256);
    assert_eq!(before.document_schema, 1, "盘上仍是 C05 记录");

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::Restored { revision: 4 })
    );
    assert_eq!(service.undo_depth(), 0, "重开不带历史");
    // 迁读后就是当前文档：零构图、中性曲线与颜色，旧框与旧值原样
    let restored = service.document().unwrap().clone();
    assert_eq!(restored.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);
    assert_eq!(restored.framing, lumicraft_core::Framing::NEUTRAL);
    assert!(restored.curves.is_neutral());
    assert!(restored.color_mix.is_neutral());
    assert_eq!(restored.crop, legacy.crop, "旧框原样保留");
    assert_eq!(
        restored.global.f32(&ParamKey::new(Domain::Exposure, "ev")),
        1.0
    );
    let after_open = read_row(&db, &binding.sha256);
    assert_eq!(after_open.revision, before.revision, "打开不得写库");
    assert_eq!(after_open.document, before.document);
    assert_eq!(after_open.image_versions, before.image_versions);
    assert_eq!(after_open.document_schema, 1);

    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(1.3),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    let migrated = read_row(&db, &binding.sha256);
    assert_eq!(migrated.revision, 5, "确认恰好推进一版");
    assert_eq!(migrated.document_schema, 4, "下一次有效确认落新版");
    assert!(
        migrated.image_versions.contains("\"engine\":\"0.5.0\""),
        "迁移后必须写当前标签: {}",
        migrated.image_versions
    );
    assert!(migrated.document.contains("\"schema\":4"));
    assert!(migrated.document.contains("\"f32\":1.3"));

    // 接续：再开一次直接读回刚落的 v2 记录
    let again = EditorService::new();
    again.attach_archive(&db).unwrap();
    again.open(&shot).unwrap();
    assert_eq!(
        again.archive_note(),
        Some(ArchiveNote::Restored { revision: 5 })
    );
    assert_eq!(
        again
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(Domain::Exposure, "ev")),
        1.3
    );
    assert_eq!(again.document().unwrap().crop, legacy.crop);
    again.close_archive().unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

/// T06：不兼容旧档在整个会话内拒绝保存与重试，行内容一条不写。
#[test]
fn incompatible_legacy_record_seals_session_and_never_overwrites() {
    let dir = workdir("legacy-sealed");
    let shot = source(&dir, "photo.png", [30, 60, 90, 255]);
    let db = data(&dir);
    let binding = binding_for(&shot);
    let mut legacy = legacy_document();
    legacy
        .global
        .insert(
            &ParamKey::new(Domain::Tone, "brightness"),
            ParamValue::F32(0.0),
            SourceKind::Ordinary,
        )
        .unwrap();
    insert_legacy_row(&db, &binding, 4, &legacy_image_versions(true), &legacy);
    let before = read_row(&db, &binding.sha256);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::Incompatible(
            lumicraft_service::IncompatibleReason::LegacyKey
        ))
    );
    // 连续确认把会话修订推过原存档的 4，重试也不能写
    for value in [0.1f32, 0.2, 0.3, 0.4, 0.5, 0.6] {
        let token = service.begin_gesture().unwrap();
        service
            .draft_apply(
                token,
                &[EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(value),
                }],
            )
            .unwrap();
        service.draft_commit(token).unwrap();
    }
    assert!(service.revision().unwrap_or(0) > 4);
    let _ = service.retry_save();
    let _ = service.flush_saves(Duration::from_secs(2));
    service.close_archive().unwrap();
    drop(service);

    let after = read_row(&db, &binding.sha256);
    assert_eq!(after.revision, before.revision, "行修订不得被覆盖");
    assert_eq!(after.document, before.document, "行文档不得被覆盖");
    assert_eq!(after.image_versions, before.image_versions);
    std::fs::remove_dir_all(&dir).ok();
}

/// C07-05：三类选区随原片恢复、断笔不误连、草稿不落档、重开可继续编辑。
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "三类选区的恢复、续编与草稿不落档各占一段"
)]
fn local_regions_survive_reopen_with_breaks_and_continue_editing() {
    use lumicraft_core::{BrushStroke, Domain, GradientEnd, RegionGeometry};
    let dir = workdir("local-reopen");
    let shot = source(&dir, "photo.png", [90, 120, 150, 255]);
    let db = data(&dir);

    let stroke = BrushStroke {
        erase: false,
        radius: 3.0,
        feather: 0.5,
        paths: vec![
            // 一条笔迹出界再进入：存档必须保留断点，重开不误连
            vec![
                GradientEnd { x: -2.0, y: 3.0 },
                GradientEnd { x: 4.0, y: 3.0 },
            ],
            vec![
                GradientEnd { x: 6.0, y: 4.0 },
                GradientEnd { x: 9.5, y: 5.5 },
            ],
        ],
    };
    let regions = [
        lumicraft_core::LocalRegion::linear(
            1,
            GradientEnd { x: 0.0, y: 0.0 },
            GradientEnd { x: 8.0, y: 6.0 },
            1.25,
        ),
        lumicraft_core::LocalRegion {
            id: 2,
            enabled: false,
            geometry: RegionGeometry::Radial {
                center: GradientEnd { x: 4.0, y: 3.0 },
                radius_x: 3.0,
                radius_y: 2.0,
                feather: 0.5,
            },
            params: {
                let mut params = lumicraft_core::ParamSet::new();
                params
                    .insert(
                        &ParamKey::new(Domain::Tone, "highlights"),
                        ParamValue::F32(-0.6),
                        SourceKind::Ordinary,
                    )
                    .unwrap();
                params
            },
        },
        lumicraft_core::LocalRegion {
            id: 3,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: vec![stroke.clone()],
            },
            params: {
                let mut params = lumicraft_core::ParamSet::new();
                params
                    .insert(
                        &ParamKey::new(Domain::Tone, "shadows"),
                        ParamValue::F32(0.9),
                        SourceKind::Ordinary,
                    )
                    .unwrap();
                params
            },
        },
    ];

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let token = service.begin_gesture().unwrap();
    let patches: Vec<EditPatch> = regions
        .iter()
        .map(|region| EditPatch::LocalRegion(region.clone()))
        .collect();
    service.draft_apply(token, &patches).unwrap();
    service.draft_commit(token).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    assert_eq!(
        service.archive_note(),
        Some(ArchiveNote::Restored { revision: 1 })
    );
    let restored = service.document().unwrap().clone();
    assert_eq!(restored.local_regions.len(), 3);
    for (index, region) in restored.local_regions.iter().enumerate() {
        assert_eq!(region.id, regions[index].id);
        assert_eq!(region.enabled, regions[index].enabled);
        assert_eq!(region.geometry, regions[index].geometry, "几何逐字节恢复");
        assert_eq!(
            region.params.iter().count(),
            regions[index].params.iter().count()
        );
    }
    // 断笔：两条子路径仍是两条，没有被并成一条
    let brush = &restored.local_regions[2];
    let lumicraft_core::RegionGeometry::Brush { strokes } = &brush.geometry else {
        panic!("第三区必须是画笔");
    };
    assert_eq!(strokes[0].paths.len(), 2, "断点必须保留");

    // 重开可继续编辑：改 1 号的曝光再确认，修订恰好推进一版
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::LocalParam {
                id: 1,
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);

    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let doc = service.document().unwrap().clone();
    assert_eq!(
        doc.local_regions[0].param("exposure.ev"),
        0.5,
        "续编结果随原片恢复"
    );
    // 未确认手势不落档：登记意图后直接重开，草稿消失
    let _ = service.begin_gesture_intent(100).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(5));
    service.close_archive().unwrap();
    drop(service);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let service = EditorService::new();
    service.attach_archive(&db).unwrap();
    service.open(&shot).unwrap();
    let after = service.document().unwrap().clone();
    assert_eq!(after.local_regions, doc.local_regions, "草稿不得持久化");
    assert_eq!(after.local_regions[0].param("exposure.ev"), 0.5);
    std::fs::remove_dir_all(&dir).ok();
}
