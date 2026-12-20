//! V3-11 · LUT 作用范围的三态补丁（审阅 R4）：跳过/复位/设置全图。
//!
//! 蒙版 LUT 跨照片不适用（跳过并保留目标），显式复位清掉目标槽与范围，
//! 全图 LUT 同步时强制整图作用范围；同表同强度换范围也算真实变更。

#![allow(clippy::unwrap_used, reason = "测试夹具，panic 即取证失败")]

use std::collections::BTreeMap;

use lumicraft_core::{EditDocument, LocalLutRef, SourceKind};
use lumicraft_service::patch::{self, AdjustmentPatch, ApplyOutcome, LutPatch, LutPatchSelection};

fn digest() -> String {
    "a".repeat(64)
}

fn full_lut() -> LocalLutRef {
    LocalLutRef::new(digest(), lumicraft_core::LOCAL_LUT_INTERPRETATION, 50).unwrap()
}

fn scoped_lut() -> LocalLutRef {
    full_lut().with_mask(7)
}

fn patch_with(lut: Option<LutPatch>) -> AdjustmentPatch {
    AdjustmentPatch {
        format_version: patch::PATCH_FORMAT_VERSION_V2,
        entries: BTreeMap::new(),
        local_lut: lut,
        film: None,
        light_color: None,
        portrait: None,
        creative_style: None,
    }
}

#[test]
fn capture_has_three_outcomes() {
    // 无槽 → 复位；整图 LUT → 设置；蒙版 LUT → 跳过。
    assert_eq!(
        patch::capture_lut(&EditDocument::default(), LutPatchSelection::FromSource),
        Some(LutPatch::Reset)
    );
    let full = EditDocument::default().with_local_lut(Some(full_lut()));
    assert_eq!(
        patch::capture_lut(&full, LutPatchSelection::FromSource),
        Some(LutPatch::Set(full_lut()))
    );
    let scoped = EditDocument::default().with_local_lut(Some(scoped_lut()));
    assert_eq!(
        patch::capture_lut(&scoped, LutPatchSelection::FromSource),
        Some(LutPatch::Skip)
    );
    // 未选与显式复位分开。
    assert_eq!(
        patch::capture_lut(&scoped, LutPatchSelection::Unselected),
        None
    );
    assert_eq!(
        patch::capture_lut(&scoped, LutPatchSelection::Reset),
        Some(LutPatch::Reset)
    );
}

#[test]
fn skip_preserves_target_slot_and_scope() {
    let target = EditDocument::default().with_local_lut(Some(scoped_lut()));
    let outcome: ApplyOutcome = patch::apply(
        &target,
        &patch_with(Some(LutPatch::Skip)),
        SourceKind::Ordinary,
        (100, 100),
    )
    .unwrap();
    assert_eq!(
        outcome.document.local_lut,
        Some(scoped_lut()),
        "目标槽与蒙版范围保留"
    );
}

#[test]
fn reset_clears_target_slot_and_scope() {
    let target = EditDocument::default().with_local_lut(Some(scoped_lut()));
    let outcome = patch::apply(
        &target,
        &patch_with(Some(LutPatch::Reset)),
        SourceKind::Ordinary,
        (100, 100),
    )
    .unwrap();
    assert!(outcome.document.local_lut.is_none());
}

#[test]
fn set_full_lut_forces_full_scope() {
    // 目标原有蒙版 LUT；设置全图 LUT 时强制清掉范围。
    let target = EditDocument::default().with_local_lut(Some(scoped_lut()));
    let outcome = patch::apply(
        &target,
        &patch_with(Some(LutPatch::Set(scoped_lut()))),
        SourceKind::Ordinary,
        (100, 100),
    )
    .unwrap();
    let applied = outcome.document.local_lut.unwrap();
    assert_eq!(applied.mask_id, None, "跨照片只携带全图 LUT");
    assert_eq!(applied.content_sha256, digest());
    assert_eq!(applied.strength_percent, 50);
}

#[test]
fn same_table_same_strength_scope_change_is_real_change() {
    // 内容身份必须区分蒙版范围：同表同强度换范围产生不同 content_key。
    let full = EditDocument::default().with_local_lut(Some(full_lut()));
    let scoped = EditDocument::default().with_local_lut(Some(scoped_lut()));
    assert_ne!(
        full.content_key(),
        scoped.content_key(),
        "范围变化是真实变更"
    );
    // 成像身份（配方编译后）也应区分：LUT 步骤在配方下游追加范围身份。
    let fs = lumicraft_io::snapshot_with_document(
        &lumicraft_service::placeholder_export_source(),
        &full,
        1,
    );
    let ss = lumicraft_io::snapshot_with_document(
        &lumicraft_service::placeholder_export_source(),
        &scoped,
        1,
    );
    // 快照阶段 LUT 不进身份（设计如此），但带 LUT 的快照需能编译成不同配方。
    // 这里验证快照的 local_lut 字段本身区分范围（内容身份已验证），
    // 配方身份差异由 LocalLutBinding::canonical 的 scope 段保证（单测覆盖）。
    assert_ne!(
        fs.local_lut.as_ref().unwrap().mask_id,
        ss.local_lut.as_ref().unwrap().mask_id
    );
}
