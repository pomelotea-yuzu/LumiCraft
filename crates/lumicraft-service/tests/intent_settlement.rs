//! V4-05 · 显式意图结算：确认/无变化/取消/拒绝/未明各自可判别，原身份核对与安全重试。
//!
//! 对应设计「手势确认与切换的先后」第 3 条与任务 2.2：回执丢失先按身份查结算；
//! 账本已推进但快照未发布时补齐发布，不重新提交成一步历史。

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::{EditPatch, EditorService, GestureToken, ParamValue};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn png() -> Vec<u8> {
    let img = DynamicImage::new_rgb8(8, 8);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn temp_dir() -> PathBuf {
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-settle-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn exposure(value: f32) -> EditPatch {
    EditPatch::Global {
        key: "exposure.ev".into(),
        value: ParamValue::F32(value),
    }
}

fn open_one(tag: &str) -> (EditorService, PathBuf) {
    let dir = temp_dir();
    let shot = dir.join(format!("{tag}.png"));
    std::fs::write(&shot, png()).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    (service, dir)
}

#[test]
fn confirmed_commit_is_retryable_by_identity_without_extra_history() {
    let (service, dir) = open_one("confirmed");
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[exposure(1.25)])
        .unwrap();
    let first = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(first.status, "confirmed");
    assert!(first.published, "确认快照已发布并登记保存");
    assert_eq!(first.revision, Some(1));
    assert_eq!(service.undo_depth(), 1);

    // 回执丢失后的同身份重试：复用原结算，不把重试再记成一步历史。
    let retry = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(retry.status, "confirmed");
    assert_eq!(retry.revision, Some(1));
    assert_eq!(service.undo_depth(), 1, "重试不增加历史");
    assert_eq!(service.revision(), Some(1));

    // 按身份查询同一结果。
    let queried = service.intent_settlement(Some(token), 1, None);
    assert_eq!(queried.status, "confirmed");
    assert_eq!(queried.revision, Some(1));
    assert!(queried.published);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unchanged_commit_has_its_own_outcome() {
    let (service, dir) = open_one("unchanged");
    let token = service.begin_gesture_intent(1).unwrap();
    // 拖回起点（与基线同值）：不建草稿、不产生修订。
    service
        .draft_apply_intent(token, 1, 1, &[exposure(0.0)])
        .unwrap();
    let settlement = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(settlement.status, "unchanged");
    assert!(!settlement.published);
    assert_eq!(settlement.revision, Some(0));
    assert_eq!(service.undo_depth(), 0, "无变化不新增撤销步骤");
    let retry = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(retry.status, "unchanged");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cancel_settles_as_cancelled_even_for_late_commit() {
    let (service, dir) = open_one("cancelled");
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[exposure(0.8)])
        .unwrap();
    service.draft_cancel_intent(1).unwrap();
    let queried = service.intent_settlement(Some(token), 1, None);
    assert_eq!(queried.status, "cancelled");
    let late = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(late.status, "cancelled", "迟到确认按原结算判为取消");
    assert_eq!(service.undo_depth(), 0);
    assert_eq!(service.revision(), Some(0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rejected_first_batch_is_recorded_and_not_reported_unchanged() {
    let (service, dir) = open_one("rejected");
    let token = service.begin_gesture_intent(1).unwrap();
    let error = service
        .draft_apply_intent(
            token,
            1,
            1,
            &[EditPatch::Global {
                key: "no.such.param".into(),
                value: ParamValue::F32(1.0),
            }],
        )
        .unwrap_err();
    assert!(error.stable_code().contains("document") || error.stable_code().contains("scope"));
    let settlement = service.intent_settlement(Some(token), 1, None);
    assert_eq!(settlement.status, "rejected");
    assert!(settlement.reason.is_some());
    // 迟到的确认不得被通用 unchanged 掩盖。
    let late = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(late.status, "rejected");
    assert_eq!(service.undo_depth(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ledger_advanced_but_publish_failed_recovers_without_second_history_step() {
    let (service, dir) = open_one("unsettled");
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[exposure(1.5)])
        .unwrap();
    service.inject_settle_publish_failure_for_test(1);
    let first = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(first.status, "unsettled");
    assert!(!first.published);
    assert_eq!(first.revision, Some(1), "账本已推进到修订 1");
    assert_eq!(service.revision(), Some(1));
    assert_eq!(service.undo_depth(), 1);
    assert_eq!(
        service.committed().map(|snapshot| snapshot.revision),
        Some(0),
        "确认快照尚未发布，仍是上一修订，不能当作成功回执"
    );

    // 同身份重试：只补齐发布，不再写历史。
    let recovered = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(recovered.status, "confirmed");
    assert!(recovered.published);
    assert_eq!(recovered.revision, Some(1));
    assert_eq!(service.undo_depth(), 1, "补齐发布不新增历史");
    assert_eq!(
        service.committed().map(|snapshot| snapshot.revision),
        Some(1)
    );
    assert_eq!(service.revision(), Some(1));

    // 再查仍是同一结算。
    let queried = service.intent_settlement(Some(token), 1, None);
    assert_eq!(queried.status, "confirmed");
    assert_eq!(queried.revision, Some(1));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn repeated_publish_failure_stays_unsettled_and_history_unchanged() {
    let (service, dir) = open_one("unsettled2");
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[exposure(0.5)])
        .unwrap();
    service.inject_settle_publish_failure_for_test(2);
    let first = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(first.status, "unsettled");
    let second = service.intent_settlement(Some(token), 1, None);
    assert_eq!(second.status, "unsettled", "发布仍失败时维持不可判别");
    assert!(!second.published);
    assert_eq!(service.undo_depth(), 1);
    let third = service.intent_settlement(Some(token), 1, None);
    assert_eq!(third.status, "confirmed");
    assert!(third.published);
    assert_eq!(service.undo_depth(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unknown_identity_and_activation_mismatch_are_reported_unknown() {
    let dir = temp_dir();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, png()).unwrap();
    std::fs::write(&b, png()).unwrap();
    let service = EditorService::new();
    service.open_group(std::slice::from_ref(&dir)).unwrap();
    let activation = service.activation_id();

    // 从未登记过的意图：未明，而不是通用 unchanged。
    let unknown = service.intent_settlement(
        Some(GestureToken {
            session: 1,
            gesture: 99,
        }),
        42,
        Some(activation),
    );
    assert_eq!(unknown.status, "unknown");
    assert_eq!(unknown.reason.as_deref(), Some("no_settlement"));

    // 换片后原激活的结算无法归属当前视图：未明。
    let after = service.intent_settlement(
        Some(GestureToken {
            session: 1,
            gesture: 1,
        }),
        1,
        Some(activation + 99),
    );
    assert_eq!(after.status, "unknown");
    assert_eq!(after.reason.as_deref(), Some("activation"));
    let _ = std::fs::remove_dir_all(dir);
}
