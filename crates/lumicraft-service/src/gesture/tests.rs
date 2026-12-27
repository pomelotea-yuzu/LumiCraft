#![allow(clippy::unwrap_used, clippy::float_cmp)]

use super::{
    CommitOutcome, EditLedger, EditPatch, FreezeReason, GestureToken, LedgerError, MAX_UNDO_HISTORY,
};
use lumicraft_core::{
    BandAdjust, BrushStroke, ColorMix, CropRect, CurveChannel, DocumentError, Domain, EditDocument,
    Framing, GradientEnd, HueBand, LocalRegion, MAX_STROKE_POINTS, ParamKey, ParamSet, ParamValue,
    RegionGeometry, RepairSpot, SourceKind,
};

const EXTENT: (u32, u32) = (200, 100);

fn ledger() -> EditLedger {
    EditLedger::new(EditDocument::baseline(), 0, SourceKind::Raw, EXTENT, 1)
}

fn ev(v: f32) -> EditPatch {
    EditPatch::Global {
        key: "exposure.ev".into(),
        value: ParamValue::F32(v),
    }
}

fn crop(x: u32, y: u32, w: u32, h: u32) -> EditPatch {
    EditPatch::Crop(Some(CropRect {
        x,
        y,
        width: w,
        height: h,
    }))
}

fn local(ev_local: f32) -> LocalRegion {
    LocalRegion::linear(
        1,
        GradientEnd { x: 0.0, y: 0.0 },
        GradientEnd { x: 100.0, y: 0.0 },
        ev_local,
    )
}

fn grad(ev_local: f32) -> EditPatch {
    EditPatch::LocalRegion(local(ev_local))
}

fn local_ev(doc: &EditDocument) -> f32 {
    doc.local_regions
        .first()
        .map_or(0.0, |region| region.param("exposure.ev"))
}

fn linear_region(id: u32, ev: f32) -> LocalRegion {
    LocalRegion::linear(
        id,
        GradientEnd { x: 0.0, y: 0.0 },
        GradientEnd { x: 100.0, y: 0.0 },
        ev,
    )
}

fn region_count(doc: &EditDocument) -> usize {
    doc.local_regions.len()
}

fn drag(ledger: &mut EditLedger, values: &[f32]) -> CommitOutcome {
    let token = ledger.begin_gesture().unwrap();
    for value in values {
        ledger.apply(token, &[ev(*value)]).unwrap();
    }
    ledger.commit(token).unwrap()
}

/// 一个合法的修补点（源坐标、像素中心口径）。
fn spot(id: u32, x: f32, y: f32, radius: u32) -> RepairSpot {
    RepairSpot {
        id,
        center: GradientEnd { x, y },
        radius,
    }
}

fn draft_of(ledger: &EditLedger) -> EditDocument {
    ledger
        .draft()
        .cloned()
        .unwrap_or_else(EditDocument::baseline)
}

/// C08 T01/T08：修补点按 ID 新增、替换（不改顺序）与删除；整批原子失败。
#[test]
fn repair_spots_are_added_replaced_and_removed_by_id() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::RepairSpot(spot(1, 10.5, 20.5, 12))])
        .unwrap();
    l.apply(token, &[EditPatch::RepairSpot(spot(2, 40.5, 30.5, 8))])
        .unwrap();
    let draft = draft_of(&l);
    assert_eq!(draft.repair_spots.len(), 2);
    assert_eq!(draft.repair_spots[0].id, 1);
    assert_eq!(draft.repair_spots[1].id, 2);
    assert_eq!(draft.repair_spots[1].radius, 8);

    // 替换按 ID 定位，顺序不变
    l.apply(token, &[EditPatch::RepairSpot(spot(1, 11.5, 21.5, 20))])
        .unwrap();
    let draft = draft_of(&l);
    assert_eq!(draft.repair_spots.len(), 2);
    assert_eq!(draft.repair_spots[0].id, 1);
    assert_eq!(draft.repair_spots[0].radius, 20);
    assert_eq!(draft.repair_spots[0].center.x, 11.5);
    assert_eq!(draft.repair_spots[1].id, 2, "替换不得改顺序");

    // 删除后整表为空
    l.apply(token, &[EditPatch::RepairRemove { id: 1 }])
        .unwrap();
    l.apply(token, &[EditPatch::RepairRemove { id: 2 }])
        .unwrap();
    assert_eq!(draft_of(&l).repair_spots.len(), 0);
}

/// C08 T01：越界、非法半径与超限补丁整批失败，不留下部分写入。
#[test]
fn invalid_repair_spots_leave_no_partial_write() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::RepairSpot(spot(1, 10.5, 20.5, 12))])
        .unwrap();

    // 中心落在源图外
    assert_eq!(
        l.apply(token, &[EditPatch::RepairSpot(spot(2, 0.0, 20.5, 12))]),
        Err(LedgerError::Document(DocumentError::RepairOutOfBounds))
    );
    // 半径超范围
    assert_eq!(
        l.apply(token, &[EditPatch::RepairSpot(spot(2, 10.5, 20.5, 2))]),
        Err(LedgerError::Document(DocumentError::RepairRadius))
    );
    // 同批里一个非法点：整批不落
    assert!(
        l.apply(
            token,
            &[
                EditPatch::RepairSpot(spot(3, 30.5, 30.5, 12)),
                EditPatch::RepairSpot(spot(4, 999.0, 30.5, 12)),
            ],
        )
        .is_err()
    );
    let draft = draft_of(&l);
    assert_eq!(draft.repair_spots.len(), 1, "非法批次不得留下部分写入");
    assert_eq!(draft.repair_spots[0].id, 1);
}

/// C08 T01：删除不存在的点被拒，不动已有修补。
#[test]
fn removing_an_unknown_spot_is_refused() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::RepairSpot(spot(1, 10.5, 20.5, 12))])
        .unwrap();
    assert_eq!(
        l.apply(token, &[EditPatch::RepairRemove { id: 7 }]),
        Err(LedgerError::Document(DocumentError::RepairSpotMissing))
    );
    assert_eq!(draft_of(&l).repair_spots.len(), 1);
}

#[test]
fn one_gesture_many_previews_yields_exactly_one_revision() {
    // W02 的第一条：连续拖动只产生一次撤销项
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    for value in [0.1, 0.4, 0.9, 1.2] {
        let preview = l.apply(token, &[ev(value)]).unwrap();
        assert_eq!(ev_of(&preview), value, "预览必须实时反映草稿");
        assert_eq!(l.revision(), 0, "预览不得递增修订");
        assert_eq!(l.undo_depth(), 0, "预览不得进历史");
    }
    let out = l.commit(token).unwrap();
    assert!(matches!(out, CommitOutcome::Committed { revision: 1, .. }));
    assert_eq!(l.undo_depth(), 1);
    assert_eq!(l.redo_depth(), 0);
    assert_eq!(l.revision(), 1);
}

#[test]
fn same_value_and_empty_commit_produce_no_revision() {
    let mut l = ledger();
    // 空提交：没有草稿
    let token = l.begin_gesture().unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));
    assert_eq!(l.revision(), 0);
    assert_eq!(l.undo_depth(), 0, "同值提交不得污染撤销栈");

    // 重复同值
    drag(&mut l, &[1.0]);
    let before = l.revision();
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[ev(1.0)]).unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { revision, .. } if revision == before
    ));
    assert_eq!(l.revision(), before);
    assert_eq!(l.undo_depth(), 1);

    // 把 +1.0 拖回 0.0 相对"当前确认内容"仍是新变化（存档里可能还留着 +1.0），
    // 但它归一后与基线同内容：不产生编辑负担
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[ev(0.0)]).unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision, .. } if revision == before + 1
    ));
    assert!(
        l.confirmed().is_unmodified(EXTENT),
        "回到默认值的内容就是基线"
    );
    // 同值再提交一次才是不产生修订
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[ev(0.0)]).unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { .. }
    ));
}

#[test]
fn full_frame_crop_and_untouched_defaults_stay_unmodified() {
    let mut l = ledger();
    drag(&mut l, &[0.0]);
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[crop(0, 0, EXTENT.0, EXTENT.1)]).unwrap();
    // 覆盖全图的裁剪被归一成 None：与基线同内容
    assert_eq!(draft_of(&l).crop, None);
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { .. }
    ));
    assert!(!l.has_user_edit(), "显式全图裁剪不算用户编辑");
    // 真裁一刀就是编辑
    drag(&mut l, &[0.5]);
    assert!(l.has_user_edit());
}

#[test]
fn cancel_restores_confirmed_state_and_blocks_late_commit() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    let before = l.confirmed().clone();
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[ev(4.0)]).unwrap();
    let restored = l.cancel(token).unwrap();
    assert_eq!(restored, before, "取消必须回到已确认显示");
    assert_eq!(l.revision(), 1, "取消不产生修订");
    assert!(!l.has_draft());
    // 迟到确认：令牌已失效
    assert_eq!(l.commit(token), Err(LedgerError::NoGesture));
    assert_eq!(l.apply(token, &[ev(4.0)]), Err(LedgerError::NoGesture));
    assert_eq!(l.revision(), 1, "取消后的迟到确认不得提交");
    // 手势期间产生的草稿不会留在下一次手势里
    let next = l.begin_gesture().unwrap();
    assert_eq!(draft_of(&l), before);
    assert_ne!(next, token);
}

#[test]
fn stale_tokens_from_other_session_or_older_gesture_are_refused() {
    let mut l = ledger();
    let old_session = GestureToken {
        session: 99,
        gesture: 1,
    };
    let token = l.begin_gesture().unwrap();
    assert_eq!(
        l.apply(old_session, &[ev(2.0)]),
        Err(LedgerError::StaleSession)
    );
    assert_eq!(l.commit(old_session), Err(LedgerError::StaleSession));
    assert_eq!(l.cancel(old_session), Err(LedgerError::StaleSession));
    // 同会话内被更新的令牌取代（未完成的手势不会溜进下一张图）
    let second = l.begin_gesture().unwrap();
    // 同会话里被更新的令牌取代：旧令牌的补丁必须报"过期手势"
    assert_eq!(l.apply(token, &[ev(2.0)]), Err(LedgerError::StaleGesture));
    assert_eq!(l.commit(token), Err(LedgerError::StaleGesture));
    assert_eq!(l.cancel(token), Err(LedgerError::StaleGesture));
    // 新令牌仍然可用
    l.apply(second, &[ev(2.0)]).unwrap();
    assert!(matches!(
        l.commit(second).unwrap(),
        CommitOutcome::Committed { revision: 1, .. }
    ));
}

#[test]
fn local_patches_are_located_by_id_and_whitelist_their_params() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    // 新建：按 ID 插入；局部白名单外的 key 整批拒绝
    l.apply(token, &[EditPatch::LocalRegion(linear_region(3, 1.0))])
        .unwrap();
    assert_eq!(region_count(l.candidate()), 1);
    l.apply(
        token,
        &[EditPatch::LocalParam {
            id: 3,
            key: "tone.highlights".into(),
            value: ParamValue::F32(-0.5),
        }],
    )
    .unwrap();
    let region = l
        .candidate()
        .local_regions
        .iter()
        .find(|region| region.id == 3)
        .expect("选区仍在");
    assert_eq!(region.param("tone.highlights"), -0.5);
    assert!(matches!(
        l.apply(
            token,
            &[EditPatch::LocalParam {
                id: 3,
                key: "color.saturation".into(),
                value: ParamValue::F32(1.0),
            }]
        ),
        Err(LedgerError::Document(DocumentError::LocalParamKey(_)))
    ));
    // 编辑一个区不写别区；停用与删除都按 ID 定位
    l.apply(token, &[EditPatch::LocalRegion(linear_region(4, 0.25))])
        .unwrap();
    l.apply(
        token,
        &[EditPatch::LocalParam {
            id: 3,
            key: "exposure.ev".into(),
            value: ParamValue::F32(2.0),
        }],
    )
    .unwrap();
    let candidate = l.candidate();
    assert_eq!(region_count(candidate), 2);
    assert_eq!(
        candidate
            .local_regions
            .iter()
            .find(|region| region.id == 4)
            .unwrap()
            .param("exposure.ev"),
        0.25,
        "编辑 3 号不得串到 4 号"
    );
    l.apply(
        token,
        &[EditPatch::LocalEnabled {
            id: 4,
            enabled: false,
        }],
    )
    .unwrap();
    assert!(
        !l.candidate()
            .local_regions
            .iter()
            .find(|region| region.id == 4)
            .unwrap()
            .enabled
    );
    l.apply(token, &[EditPatch::LocalRemove { id: 3 }]).unwrap();
    assert_eq!(region_count(l.candidate()), 1);
    assert!(matches!(
        l.apply(token, &[EditPatch::LocalRemove { id: 3 }]),
        Err(LedgerError::Document(DocumentError::LocalRegionMissing))
    ));
    l.commit(token).unwrap();
}

#[test]
fn ninth_local_region_is_refused_as_a_whole() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    let patches: Vec<EditPatch> = (1..=9)
        .map(|index| EditPatch::LocalRegion(linear_region(index, 0.5)))
        .collect();
    assert!(matches!(
        l.apply(token, &patches),
        Err(LedgerError::Document(DocumentError::LocalRegionCount))
    ));
    // 整批拒绝：一个选区都不落地
    assert_eq!(region_count(l.candidate()), 0);
}

#[test]
fn context_invalidation_rejects_late_apply_and_gives_controlled_commit() {
    let mut l = ledger();
    let intent = 7u64;
    let token = l.begin_intent(intent).unwrap();
    l.invalidate_context();
    // 失效后草稿与登记意图都已取消：补丁与确认都被拒
    assert!(l.apply_intent(token, intent, 1, &[grad(1.0)]).is_err());
    // 迟到确认：受控回执，不建修订、不复活草稿，也不再堵住新意图
    let outcome = l.commit_intent(token, intent).unwrap();
    assert!(matches!(outcome, CommitOutcome::Unchanged { .. }));
    let fresh = l.begin_intent(intent + 1).unwrap();
    l.apply_intent(fresh, intent + 1, 1, &[grad(2.0)]).unwrap();
    l.commit_intent(fresh, intent + 1).unwrap();
    assert!(matches!(
        l.confirmed().local_regions.first(),
        Some(region) if region.param("exposure.ev") == 2.0
    ));
}

#[test]
fn brush_limits_are_enforced_by_the_ledger_not_truncated() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    // 超点数：整批拒绝，一个点都不落地
    let over = LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Brush {
            strokes: vec![BrushStroke {
                erase: false,
                radius: 4.0,
                feather: 0.0,
                paths: vec![vec![GradientEnd { x: 0.0, y: 0.0 }; MAX_STROKE_POINTS + 1]],
            }],
        },
        params: ParamSet::new(),
    };
    assert!(matches!(
        l.apply(token, &[EditPatch::LocalRegion(over)]),
        Err(LedgerError::Document(DocumentError::LocalBrushLimits))
    ));
    assert_eq!(region_count(l.candidate()), 0, "超限整次拒绝");
    // 合法边界：恰好 512 点可接纳
    let edge = LocalRegion {
        id: 2,
        enabled: true,
        geometry: RegionGeometry::Brush {
            strokes: vec![BrushStroke {
                erase: false,
                radius: 4.0,
                feather: 0.0,
                paths: vec![vec![GradientEnd { x: 0.0, y: 0.0 }; MAX_STROKE_POINTS]],
            }],
        },
        params: ParamSet::new(),
    };
    l.apply(token, &[EditPatch::LocalRegion(edge)]).unwrap();
    assert_eq!(region_count(l.candidate()), 1, "合法边界可接纳");
}

#[test]
fn toggling_and_overwriting_the_same_values_produce_no_revision() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::LocalRegion(linear_region(1, 1.0))])
        .unwrap();
    l.commit(token).unwrap();
    let revision = l.revision();
    // 停用产生一个修订；再启用（回到同内容）不产生新修订
    let token = l.begin_gesture().unwrap();
    l.apply(
        token,
        &[EditPatch::LocalEnabled {
            id: 1,
            enabled: false,
        }],
    )
    .unwrap();
    l.commit(token).unwrap();
    assert_eq!(l.revision(), revision + 1);
    let token = l.begin_gesture().unwrap();
    l.apply(
        token,
        &[EditPatch::LocalEnabled {
            id: 1,
            enabled: true,
        }],
    )
    .unwrap();
    l.commit(token).unwrap();
    assert_eq!(l.revision(), revision + 2);
    // 同值重复提交：修订与渲染代次都不动
    let token = l.begin_gesture().unwrap();
    l.apply(
        token,
        &[EditPatch::LocalEnabled {
            id: 1,
            enabled: true,
        }],
    )
    .unwrap();
    let outcome = l.commit(token).unwrap();
    assert!(matches!(outcome, CommitOutcome::Unchanged { .. }));
    assert_eq!(l.revision(), revision + 2, "同值提交不产生修订");
    // 删除再撤销：整区恢复，含参数
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::LocalRemove { id: 1 }]).unwrap();
    l.commit(token).unwrap();
    assert_eq!(region_count(l.confirmed()), 0);
    l.undo().unwrap();
    let back = l.confirmed();
    assert_eq!(region_count(back), 1);
    assert_eq!(back.local_regions[0].param("exposure.ev"), 1.0);
}

#[test]
fn undo_and_redo_issue_new_revisions_and_restore_full_document() {
    let mut l = ledger();
    drag(&mut l, &[1.0]); // rev1: 全局 +1
    let after_grad = {
        let token = l.begin_gesture().unwrap();
        l.apply(token, &[grad(2.0)]).unwrap();
        l.apply(token, &[crop(10, 10, 50, 40)]).unwrap();
        l.commit(token).unwrap()
    };
    let CommitOutcome::Committed { document, .. } = after_grad else {
        panic!("第二次手势必须产生新修订")
    };
    let committed_key = document.content_key();
    // 撤销一次＝回到第二次手势之前：裁剪与渐变一起消失，全局仍是 +1
    let back = l.undo().unwrap();
    assert_eq!(back.revision, 3, "撤销产生新修订");
    assert!(back.revision > 2, "修订必须单调递增");
    assert_eq!(ev_of(&back.document), 1.0);
    assert!(back.document.crop.is_none());
    assert_eq!(back.document.local_regions.len(), 0, "撤销后选区整条消失");
    assert_eq!(l.confirmed(), &back.document);
    // 撤销两次才回到第一次手势之前的完整基线
    let to_base = l.undo().unwrap();
    assert_eq!(to_base.revision, 4);
    assert_eq!(ev_of(&to_base.document), 0.0);
    assert!(to_base.document.is_baseline());
    // 撤销栈与重做栈各就各位
    assert_eq!(l.undo_depth(), 0);
    assert_eq!(l.redo_depth(), 2);
    l.redo().unwrap();
    let again = l.redo().unwrap();
    assert_eq!(again.revision, 6);
    assert_eq!(ev_of(&again.document), 1.0);
    assert!(again.document.crop.is_some());
    assert_ne!(again.document.local_regions, Vec::new());
    // 重做回到的是"撤销前那份内容"，内容身份必须逐字节相同
    assert_eq!(again.document.content_key(), committed_key);
    assert_eq!(l.undo_depth(), 2);
}

#[test]
fn undo_restores_each_field_independently_without_cross_scope_leak() {
    // 全局与局部互不串用：撤销渐变不能顺手改掉全局曝光
    let mut l = ledger();
    drag(&mut l, &[1.5]);
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[grad(-2.0)]).unwrap();
    l.commit(token).unwrap();
    let with_local = l.confirmed().clone();
    assert_eq!(ev_of(&with_local), 1.5);
    assert_eq!(local_ev(&with_local), -2.0);
    l.undo().unwrap();
    let only_global = l.confirmed();
    assert_eq!(ev_of(only_global), 1.5, "撤销局部不影响全局");
    assert_eq!(only_global.local_regions.len(), 0);
    // 先 redo 把局部带回来，再改全局：改全局不得动局部
    l.redo().unwrap();
    assert_eq!(local_ev(l.confirmed()), -2.0);
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[ev(-1.0)]).unwrap();
    l.commit(token).unwrap();
    let both = l.confirmed();
    assert_eq!(ev_of(both), -1.0);
    assert_eq!(local_ev(both), -2.0);
    // 撤销回到"只改全局之前"：局部仍在，全局回到 +1.5
    l.undo().unwrap();
    assert_eq!(ev_of(l.confirmed()), 1.5);
    assert_eq!(local_ev(l.confirmed()), -2.0);
}

#[test]
fn commit_after_undo_forks_and_clears_redo() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    drag(&mut l, &[2.0]);
    drag(&mut l, &[3.0]);
    assert_eq!(l.revision(), 3);
    l.undo().unwrap();
    assert_eq!(ev_of(l.confirmed()), 2.0);
    assert_eq!(l.redo_depth(), 1);
    // 分叉：撤销后新提交清空 redo
    drag(&mut l, &[-4.0]);
    assert_eq!(l.redo_depth(), 0, "分叉提交必须清空重做栈");
    assert_eq!(l.revision(), 5, "3 → 撤销 4 → 新提交 5");
    assert_eq!(l.redo(), Err(LedgerError::HistoryEmpty));
    assert_eq!(ev_of(l.confirmed()), -4.0);
    // 撤销仍可用
    assert_eq!(ev_of(&l.undo().unwrap().document), 2.0);
}

#[test]
#[allow(clippy::cast_precision_loss, reason = "循环下标远小于 2^24")]
fn history_is_bounded_and_oldest_entries_fall_off() {
    let mut l = ledger();
    for i in 0..(MAX_UNDO_HISTORY + 25) {
        let value = 0.001 * (i as f32 + 1.0);
        if value > 5.0 {
            break;
        }
        drag(&mut l, &[value]);
    }
    assert_eq!(l.undo_depth(), MAX_UNDO_HISTORY, "历史上限必须生效");
    // 每次提交都是不同的曝光值，内容身份因此各不相同
    let latest = l.confirmed().content_key();
    let mut back = 0;
    while l.undo().is_ok() {
        back += 1;
    }
    assert_eq!(back, MAX_UNDO_HISTORY);
    assert_eq!(l.undo(), Err(LedgerError::HistoryEmpty));
    assert_eq!(l.redo_depth(), MAX_UNDO_HISTORY);
    // 栈底是"还够得着的最旧内容"：更早的提交已被挤出历史
    let oldest = l.confirmed().content_key();
    assert_ne!(oldest, latest, "历史上限之外的内容回不来");
    let before_redo = l.revision();
    for _ in 0..MAX_UNDO_HISTORY {
        l.redo().unwrap();
    }
    assert_eq!(
        l.revision(),
        before_redo + MAX_UNDO_HISTORY as u64,
        "重做逐次推进修订"
    );
    assert_eq!(
        l.confirmed().content_key(),
        latest,
        "重做必须一路回到最新内容"
    );
    assert_eq!(l.redo(), Err(LedgerError::HistoryEmpty));
}

#[test]
fn freeze_cancels_draft_and_refuses_new_work_until_unfrozen() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[ev(3.0)]).unwrap();
    let pinned = l.freeze(FreezeReason::Leave);
    assert_eq!(ev_of(&pinned), 1.0, "离页只认最新确认修订");
    assert!(!l.has_draft());
    // 冻结优先于令牌核对：离页窗口里任何提交命令都被拒
    assert_eq!(l.commit(token), Err(LedgerError::Frozen));
    // 冻结时草稿已被取消，因此这里报的是"没有手势"而不是"令牌过期"
    assert_eq!(l.apply(token, &[ev(2.0)]), Err(LedgerError::NoGesture));
    assert_eq!(l.begin_gesture(), Err(LedgerError::Frozen));
    let rev = l.revision();
    l.unfreeze(FreezeReason::Leave);
    drag(&mut l, &[2.5]);
    assert_eq!(l.revision(), rev + 1, "取消离页后恢复编辑");
}

/// B04：「前」对比期间撤销／重做也是编辑入口，必须被 Rust 拒绝且不动历史。
#[test]
fn compare_freeze_refuses_undo_and_redo_without_touching_history() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    drag(&mut l, &[2.0]);
    let depth = l.undo_depth();
    l.undo().unwrap();
    assert_eq!(l.undo_depth(), depth - 1, "「后」的撤销照常走历史");
    let after_undo = l.revision();
    l.freeze(FreezeReason::Compare);
    assert_eq!(l.undo(), Err(LedgerError::Frozen));
    assert_eq!(l.redo(), Err(LedgerError::Frozen));
    assert_eq!(l.revision(), after_undo, "被拒的撤销不得偷偷推进修订");
    assert_eq!(l.undo_depth(), depth - 1, "被拒的撤销不得消耗历史");
    assert_eq!(l.redo_depth(), 1, "被拒的重做不得改写重做栈");
    l.unfreeze(FreezeReason::Compare);
    assert_eq!(
        l.redo().unwrap().revision,
        after_undo + 1,
        "退出对比后历史原样可用"
    );
    assert_eq!(l.revision(), after_undo + 1, "重做同样作为新修订发布");
}

/// 设计 §2：比较和离页是不同的禁编辑原因，解除任一原因不解除另一原因。
#[test]
fn leaving_page_cancel_does_not_thaw_the_compare_freeze() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    l.freeze(FreezeReason::Compare);
    // 在「前」里尝试换图／关闭 ⇒ 第二个成因叠加
    let pinned = l.freeze(FreezeReason::Leave);
    assert_eq!(ev_of(&pinned), 1.0);
    assert!(l.is_frozen_by(FreezeReason::Compare));
    // 点「留下」只解除离页成因
    l.unfreeze(FreezeReason::Leave);
    assert!(!l.is_frozen_by(FreezeReason::Leave));
    assert!(l.is_frozen(), "画面还在「前」，编辑必须仍然被禁");
    assert_eq!(l.begin_gesture(), Err(LedgerError::Frozen));
    assert_eq!(l.undo(), Err(LedgerError::Frozen));
    // 退出对比才真正恢复
    l.unfreeze(FreezeReason::Compare);
    assert!(!l.is_frozen());
    drag(&mut l, &[2.0]);
    assert_eq!(l.revision(), 2);
}

#[test]
fn invalid_patches_leave_document_untouched() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    let token = l.begin_gesture().unwrap();
    // 越界裁剪
    assert!(matches!(
        l.apply(token, &[crop(190, 0, 50, 50)]),
        Err(LedgerError::Document(_))
    ));
    // 退化渐变（端点距离 < 1 源像素）
    assert!(matches!(
        l.apply(
            token,
            &[EditPatch::LocalRegion(LocalRegion::linear(
                2,
                GradientEnd { x: 0.0, y: 0.0 },
                GradientEnd { x: 0.5, y: 0.0 },
                1.0,
            ))]
        ),
        Err(LedgerError::Document(_))
    ));
    // 非有限端点
    assert!(matches!(
        l.apply(
            token,
            &[EditPatch::LocalRegion(LocalRegion::linear(
                2,
                GradientEnd {
                    x: f32::NAN,
                    y: 0.0,
                },
                GradientEnd { x: 10.0, y: 0.0 },
                1.0,
            ))]
        ),
        Err(LedgerError::Document(_))
    ));
    // 越界曝光
    assert!(matches!(
        l.apply(token, &[ev(5.5)]),
        Err(LedgerError::Document(_))
    ));
    // 局部 key 不能走全局通道
    assert_eq!(
        l.apply(
            token,
            &[EditPatch::Global {
                key: "local.exposure.ev".into(),
                value: ParamValue::F32(0.5),
            }]
        ),
        Err(LedgerError::ScopeMismatch {
            key: "local.exposure.ev".into(),
            scope: "global"
        })
    );
    // 一批补丁里有一个非法 → 整批不落地
    l.apply(token, &[crop(0, 0, 10, 10)]).unwrap();
    assert!(l.apply(token, &[crop(0, 0, 5, 5), ev(99.0)]).is_err());
    assert_eq!(
        draft_of(&l).crop,
        Some(CropRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10
        })
    );
    assert_eq!(ev_of(&draft_of(&l)), 1.0);
    // 会话代次不同 ⇒ 一切作废
    let mut other = EditLedger::new(EditDocument::baseline(), 0, SourceKind::Raw, EXTENT, 2);
    assert_eq!(
        other.apply(token, &[ev(2.0)]).err(),
        Some(LedgerError::StaleSession),
        "会话代次不同的令牌一律作废：未完成的手势不会溜进另一张图"
    );
    other.begin_gesture().unwrap();
    assert_eq!(other.undo(), Err(LedgerError::HistoryEmpty));
    assert_eq!(other.redo(), Err(LedgerError::HistoryEmpty));
    // 稳定码不带用户数值
    for case in [
        LedgerError::Frozen,
        LedgerError::HistoryEmpty,
        LedgerError::StaleSession,
        LedgerError::ScopeMismatch {
            key: "exposure.ev".into(),
            scope: "global",
        },
    ] {
        assert!(case.stable_code().starts_with("service."));
        assert!(case.to_string().starts_with("service."));
    }
}

#[test]
fn loaded_revision_continues_without_fake_commit() {
    // 有档打开：从存档修订继续递增，不补一次"确认默认值"的提交
    let mut doc = EditDocument::baseline();
    doc.global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(2.0),
            SourceKind::Raw,
        )
        .unwrap();
    let mut l = EditLedger::new(doc.clone(), 7, SourceKind::Raw, EXTENT, 3);
    assert_eq!(l.revision(), 7);
    assert_eq!(l.undo_depth(), 0, "重开不带历史");
    assert_eq!(l.redo_depth(), 0);
    assert_eq!(l.confirmed(), &doc);
    assert!(l.has_user_edit(), "存档内容本身就是编辑");
    drag(&mut l, &[2.5]);
    assert_eq!(l.revision(), 8, "从持久化修订继续递增");
    assert_eq!(l.undo_depth(), 1);
    assert_eq!(l.baseline_revision(), 7);
}

/// 测试辅助：读全局曝光，避免每处都拼一遍 key。
fn ev_of(doc: &EditDocument) -> f32 {
    doc.global.f32(&ParamKey::new(Domain::Exposure, "ev"))
}

fn patch(key: &str, value: f32) -> EditPatch {
    EditPatch::Global {
        key: key.into(),
        value: ParamValue::F32(value),
    }
}

fn global_of(doc: &EditDocument, key: &str) -> f32 {
    let (domain, name) = key.split_once('.').unwrap();
    let domain = match domain {
        "exposure" => Domain::Exposure,
        "color" => Domain::Color,
        "tone" => Domain::Tone,
        _ => Domain::Detail,
    };
    doc.global.f32(&ParamKey::new(domain, name))
}

#[test]
fn failed_batch_is_atomic_and_first_batch_leaves_no_draft() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    assert!(!l.has_draft(), "begin 只注册令牌，不动草稿");
    let generation = l.render_generation();
    let err = l
        .apply(
            token,
            &[patch("exposure.ev", 0.5), patch("tone.brightness", 2.0)],
        )
        .unwrap_err();
    assert!(matches!(err, LedgerError::Document(_)));
    assert_eq!(ev_of(&draft_of(&l)), 0.0, "第一项合法也不得留下");
    assert_eq!(l.render_generation(), generation, "失败批不推进代次");
    assert!(!l.has_draft());
    assert_eq!(l.revision(), 0);
    assert_eq!(l.undo_depth(), 0);
    // 下一批合法可以继续
    l.apply(token, &[patch("exposure.ev", 0.5)]).unwrap();
    assert!(l.has_draft());
    assert_eq!(ev_of(&draft_of(&l)), 0.5);
}

#[test]
fn middle_invalid_batch_keeps_previous_candidate_and_non_targets() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    l.apply(
        token,
        &[patch("exposure.ev", 1.0), crop(10, 10, 50, 40), grad(1.5)],
    )
    .unwrap();
    l.commit(token).unwrap();
    let confirmed = l.confirmed().clone();

    let token = l.begin_gesture().unwrap();
    l.apply(token, &[patch("tone.brightness", 0.3)]).unwrap();
    let generation = l.render_generation();
    let err = l
        .apply(
            token,
            &[patch("tone.contrast", 0.2), patch("tone.brightness", 2.0)],
        )
        .unwrap_err();
    assert!(matches!(err, LedgerError::Document(_)));
    let draft = draft_of(&l);
    assert_eq!(global_of(&draft, "tone.brightness"), 0.3);
    assert_eq!(global_of(&draft, "tone.contrast"), 0.0);
    assert_eq!(ev_of(&draft), 1.0);
    assert_eq!(draft.crop, confirmed.crop);
    assert_eq!(draft.local_regions, confirmed.local_regions);
    assert_eq!(l.render_generation(), generation);
    assert_eq!(l.revision(), 1);
    assert_eq!(l.undo_depth(), 1);
    // 后续合法批从上一候选继续
    l.apply(token, &[patch("tone.contrast", 0.2)]).unwrap();
    let draft = draft_of(&l);
    assert_eq!(global_of(&draft, "tone.brightness"), 0.3);
    assert_eq!(global_of(&draft, "tone.contrast"), 0.2);
}

#[test]
fn zero_empty_and_repeat_batches_do_not_advance_generation() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    let generation = l.render_generation();
    for value in [0.0f32, -0.0, 0.0] {
        l.apply(token, &[patch("tone.brightness", value)]).unwrap();
    }
    l.apply(token, &[]).unwrap();
    assert_eq!(l.render_generation(), generation, "±0/空批不推进代次");
    assert!(!l.has_draft());
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));

    let token = l.begin_gesture().unwrap();
    l.apply(token, &[patch("tone.brightness", 0.4)]).unwrap();
    let generation = l.render_generation();
    l.apply(token, &[patch("tone.brightness", 0.4)]).unwrap();
    assert_eq!(l.render_generation(), generation, "重复同值不推进");
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 1, .. }
    ));
    assert_eq!(l.undo_depth(), 1);
}

#[test]
fn zeroing_one_key_removes_only_that_key_and_order_keeps_identity() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    let committed = l
        .apply(
            token,
            &[
                patch("tone.brightness", 0.3),
                patch("tone.contrast", 0.4),
                patch("exposure.ev", 0.5),
            ],
        )
        .unwrap();
    let original_key = committed.content_key();
    l.commit(token).unwrap();

    let token = l.begin_gesture().unwrap();
    let draft = l.apply(token, &[patch("tone.brightness", 0.0)]).unwrap();
    assert_eq!(global_of(&draft, "tone.brightness"), 0.0);
    assert_eq!(draft.global.iter().count(), 2, "归零只删目标项");
    assert_eq!(global_of(&draft, "tone.contrast"), 0.4);
    assert_eq!(ev_of(&draft), 0.5);
    assert_ne!(draft.content_key(), original_key);
    l.cancel(token).unwrap();

    // 同组值不同写入顺序 ⇒ 同一内容身份
    let mut a = ledger();
    let token = a.begin_gesture().unwrap();
    let first = a
        .apply(
            token,
            &[patch("tone.brightness", 0.3), patch("tone.contrast", 0.4)],
        )
        .unwrap();
    let mut b = ledger();
    let token = b.begin_gesture().unwrap();
    let second = b
        .apply(
            token,
            &[patch("tone.contrast", 0.4), patch("tone.brightness", 0.3)],
        )
        .unwrap();
    assert_eq!(first.content_key(), second.content_key());
}

#[test]
fn intent_gesture_commits_latest_complete_target_as_one_revision() {
    let mut l = ledger();
    let token = l.begin_intent(1).unwrap();
    assert!(l.draft().is_none(), "begin 阶段不得建草稿");
    // A：+1 EV、+0.20 色温
    l.apply_intent(
        token,
        1,
        1,
        &[patch("exposure.ev", 1.0), patch("color.temperature", 0.2)],
    )
    .unwrap();
    // C：最新完整目标 +0.30 色温、EV 回 0
    let candidate = l
        .apply_intent(token, 1, 2, &[patch("color.temperature", 0.3), ev(0.0)])
        .unwrap();
    assert_eq!(global_of(&candidate, "color.temperature"), 0.3);
    assert_eq!(ev_of(&candidate), 0.0);
    assert_eq!(
        l.confirmed().content_key(),
        EditDocument::baseline().content_key()
    );
    assert_eq!(l.revision(), 0, "确认前修订不动");
    let outcome = l.commit_intent(token, 1).unwrap();
    assert!(matches!(
        outcome,
        CommitOutcome::Committed { revision: 1, .. }
    ));
    assert_eq!(l.undo_depth(), 1, "恰一修订");
    assert_eq!(global_of(l.confirmed(), "color.temperature"), 0.3);
    // 重复结束：受控回执，不复活草稿
    assert!(matches!(
        l.commit_intent(token, 1).unwrap(),
        CommitOutcome::Unchanged { revision: 1, .. }
    ));
}

#[test]
fn final_target_returning_to_start_commits_zero_revisions() {
    let mut l = ledger();
    let token = l.begin_intent(1).unwrap();
    l.apply_intent(
        token,
        1,
        1,
        &[patch("exposure.ev", 1.0), patch("color.temperature", 0.2)],
    )
    .unwrap();
    l.apply_intent(
        token,
        1,
        2,
        &[patch("exposure.ev", 0.0), patch("color.temperature", 0.0)],
    )
    .unwrap();
    assert!(matches!(
        l.commit_intent(token, 1).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));
    assert_eq!(l.revision(), 0);
    assert_eq!(l.undo_depth(), 0);
    assert!(!l.has_draft());
}

#[test]
fn first_batch_invalid_leaves_no_draft_and_settles_the_intent() {
    let mut l = ledger();
    let token = l.begin_intent(1).unwrap();
    assert!(matches!(
        l.apply_intent(token, 1, 1, &[patch("exposure.ev", 99.0)]),
        Err(LedgerError::Document(_))
    ));
    assert!(l.draft().is_none(), "首批非法不得留草稿");
    assert_eq!(l.revision(), 0);
    // 迟到的确认不复活旧候选
    assert!(matches!(
        l.commit_intent(token, 1).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));
    // 该意图已结算：迟到 begin 与复用都被拒
    assert_eq!(l.begin_intent(1), Err(LedgerError::StaleGesture));
    assert!(l.begin_intent(2).is_ok());
}

#[test]
fn invalid_middle_batch_keeps_candidate_and_does_not_advance_seq() {
    let mut l = ledger();
    let token = l.begin_intent(1).unwrap();
    l.apply_intent(token, 1, 1, &[patch("exposure.ev", 1.0)])
        .unwrap();
    let before = l.draft().cloned().unwrap();
    assert!(matches!(
        l.apply_intent(token, 1, 2, &[patch("exposure.ev", 99.0)]),
        Err(LedgerError::Document(_))
    ));
    assert_eq!(l.draft(), Some(&before), "中间批失败保留上一候选");
    // 同一个序号可以重发合法批
    l.apply_intent(token, 1, 2, &[patch("exposure.ev", 2.0)])
        .unwrap();
    assert_eq!(ev_of(l.draft().unwrap()), 2.0);
    // 乱序序号被拒
    assert_eq!(
        l.apply_intent(token, 1, 2, &[patch("exposure.ev", 1.0)]),
        Err(LedgerError::StaleGesture)
    );
}

#[test]
fn invalid_final_batch_cancels_without_committing_the_old_candidate() {
    let mut l = ledger();
    let token = l.begin_intent(1).unwrap();
    l.apply_intent(token, 1, 1, &[patch("exposure.ev", 1.0)])
        .unwrap();
    assert!(matches!(
        l.apply_intent(token, 1, 2, &[patch("color.temperature", 9.0)]),
        Err(LedgerError::Document(_))
    ));
    let restored = l.cancel_intent(1);
    assert_eq!(
        restored.content_key(),
        EditDocument::baseline().content_key()
    );
    assert_eq!(l.revision(), 0, "失败不得确认旧候选");
    assert!(!l.has_draft());
}

#[test]
fn cancel_before_begin_blocks_the_late_intent_and_duplicate_cancel_is_calm() {
    let mut l = ledger();
    l.cancel_intent(7);
    assert_eq!(l.begin_intent(7), Err(LedgerError::StaleGesture));
    assert!(l.begin_intent(8).is_ok());
    // 重复取消不报错、不改状态
    let restored = l.cancel_intent(8);
    assert_eq!(
        restored.content_key(),
        EditDocument::baseline().content_key()
    );
    assert_eq!(
        l.cancel_intent(8).content_key(),
        EditDocument::baseline().content_key()
    );
}

#[test]
fn slow_begin_commits_without_a_draft_and_old_entries_cannot_take_the_token() {
    let mut l = ledger();
    let token = l.begin_intent(1).unwrap();
    // 慢 begin：第一批还没来就结束，受控回执且不产生修订
    assert!(matches!(
        l.commit_intent(token, 1).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));
    // 旧入口不能接管显式意图
    let _token = l.begin_intent(2).unwrap();
    assert_eq!(
        l.apply_implicit(&[patch("exposure.ev", 1.0)]),
        Err(LedgerError::GestureOwned)
    );
    assert_eq!(l.commit_current(), Err(LedgerError::GestureOwned));
    assert_eq!(l.begin_gesture(), Err(LedgerError::GestureOwned));
    let bogus = GestureToken {
        session: l.session_generation(),
        gesture: 99,
    };
    assert_eq!(
        l.apply(bogus, &[patch("exposure.ev", 1.0)]),
        Err(LedgerError::NoGesture)
    );
    // 显式意图取消后，旧入口恢复可用
    l.cancel_intent(2);
    let legacy = l.begin_gesture().unwrap();
    l.apply(legacy, &[patch("exposure.ev", 0.5)]).unwrap();
    assert!(matches!(
        l.commit(legacy).unwrap(),
        CommitOutcome::Committed { revision: 1, .. }
    ));
}

fn framing(quarter_turns: u8, angle_tenths: i16) -> EditPatch {
    EditPatch::Framing(Framing {
        quarter_turns,
        angle_tenths,
    })
}

fn curve_patch(points: &[(u16, u16)]) -> EditPatch {
    EditPatch::Curve {
        channel: CurveChannel::Rgb,
        curve: Some(lumicraft_core::ToneCurve {
            interpolation: lumicraft_core::CurveInterpolation::default(),
            points: points
                .iter()
                .map(|&(x, y)| lumicraft_core::CurvePoint { x, y })
                .collect(),
        }),
    }
}

fn band(band: HueBand, hue: i16, saturation: i16, lightness: i16) -> EditPatch {
    EditPatch::ColorBand {
        band,
        adjust: BandAdjust {
            hue_shift: hue,
            saturation,
            lightness,
        },
    }
}

#[test]
fn framing_and_crop_land_in_the_same_batch_and_atomically() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    // 细转 + 收回的裁框同批：整批合法才落地
    let draft = l
        .apply(token, &[framing(0, 15), crop(5, 5, 40, 30), framing(0, 20)])
        .unwrap();
    assert_eq!(draft.framing.angle_tenths, 20);
    assert_eq!(draft.crop.map(|c| c.width), Some(40));

    // 同批里只给角度不给裁框：整批拒绝，草稿保持上一候选
    let rejected = l.apply(token, &[EditPatch::Crop(None), framing(0, 20)]);
    assert_eq!(
        rejected,
        Err(LedgerError::Document(DocumentError::CropRequiredForAngle))
    );
    assert_eq!(
        draft_of(&l).crop.map(|c| c.width),
        Some(40),
        "失败批不留半个字段"
    );
    assert_eq!(draft_of(&l).framing.angle_tenths, 20);

    // 90° 转与整幅（交换宽高后的）裁框也按同批校验
    let turned = l
        .apply(token, &[framing(1, 0), EditPatch::Crop(None)])
        .unwrap();
    assert_eq!(turned.crop, None, "零细转允许省略裁框");
    assert_eq!(turned.framing.quarter_turns, 1);
    // 按转前的源尺寸写一个过宽的框：越出 G，必须拒
    assert!(matches!(
        l.apply(token, &[crop(0, 0, EXTENT.0, EXTENT.1)]),
        Err(LedgerError::Document(DocumentError::CropOutOfBounds { .. }))
    ));
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 1, .. }
    ));
    assert_eq!(l.confirmed().framing.quarter_turns, 1);
}

#[test]
fn curves_and_color_bands_only_touch_their_own_slice() {
    let mut l = ledger();
    drag(&mut l, &[1.0]);
    let token = l.begin_gesture().unwrap();
    let doc = l
        .apply(
            token,
            &[
                curve_patch(&[(0, 0), (2048, 2600), (4096, 4096)]),
                band(HueBand::Blue, -10, 15, -5),
            ],
        )
        .unwrap();
    assert!(doc.curves.get(CurveChannel::Rgb).is_some());
    assert_eq!(doc.color_mix.get(HueBand::Blue).hue_shift, -10);
    assert_eq!(doc.color_mix.get(HueBand::Red), BandAdjust::NEUTRAL);
    // 全局参数与构图不被这两类补丁改写
    assert_eq!(doc.framing, Framing::NEUTRAL);
    assert!(doc.crop.is_none());
    assert_eq!(
        doc.global
            .iter()
            .find(|(k, _)| *k == "exposure.ev")
            .and_then(|(_, v)| v.as_f32()),
        Some(1.0)
    );
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 2, .. }
    ));

    // 单色域重置：只回零这一个色域
    let token = l.begin_gesture().unwrap();
    let reset_one = l.apply(token, &[band(HueBand::Blue, 0, 0, 0)]).unwrap();
    assert!(reset_one.color_mix.get(HueBand::Blue).is_neutral());
    assert!(
        reset_one.curves.get(CurveChannel::Rgb).is_some(),
        "重置色域不动曲线"
    );
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 3, .. }
    ));

    // 整组重置：曲线与全局仍然保留
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[band(HueBand::Orange, 5, 10, 0)]).unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 4, .. }
    ));
    let token = l.begin_gesture().unwrap();
    let reset_all = l
        .apply(token, &[EditPatch::ColorMix(ColorMix::default())])
        .unwrap();
    assert!(reset_all.color_mix.is_neutral());
    assert!(reset_all.curves.get(CurveChannel::Rgb).is_some());
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 5, .. }
    ));

    // 曲线重置成单位线 = 归一成"没有曲线"：撤销回上一确认仍可用
    let token = l.begin_gesture().unwrap();
    let unit = l
        .apply(
            token,
            &[curve_patch(&[
                (0, 0),
                (lumicraft_core::CURVE_TICKS, lumicraft_core::CURVE_TICKS),
            ])],
        )
        .unwrap();
    assert!(unit.curves.is_neutral(), "显式单位线归一成不设置");
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 6, .. }
    ));
    l.undo().unwrap();
    assert!(l.confirmed().curves.get(CurveChannel::Rgb).is_some());
}

#[test]
fn invalid_new_patches_are_refused_without_leaving_a_draft() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    // 越界角度、越界色域、非法曲线：各自单独拒，且整批不留痕。
    // 四分之一转不在此列：补丁按等价转数归一到 0…3，没有"越界"可报。
    assert!(matches!(
        l.apply(token, &[framing(0, 451)]),
        Err(LedgerError::Document(DocumentError::FineAngleOutOfRange))
    ));
    assert!(matches!(
        l.apply(token, &[band(HueBand::Cyan, 0, 0, 101)]),
        Err(LedgerError::Document(DocumentError::ColorMixRange))
    ));
    assert!(matches!(
        l.apply(token, &[curve_patch(&[(0, 0)])]),
        Err(LedgerError::Document(DocumentError::CurveLength))
    ));
    assert!(!l.has_draft());
    // 合法批里夹一个非法：整批不落地
    assert!(
        l.apply(
            token,
            &[
                curve_patch(&[(0, 0), (2048, 2600), (4096, 4096)]),
                band(HueBand::Cyan, 31, 0, 0),
            ],
        )
        .is_err()
    );
    assert!(!l.has_draft(), "同批拒绝不得留下前半批");
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));
}

#[test]
fn crop_outside_the_source_quad_is_refused_as_a_whole() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    // 30° 细转 + 伸进 G 左上角的框：角落没有像素，批内顺序再合法也不行
    assert_eq!(
        l.apply(token, &[framing(0, 300), crop(0, 0, 20, 20)]),
        Err(LedgerError::Document(DocumentError::CropOutsideSource))
    );
    assert!(!l.has_draft(), "被拒的批不得留下草稿");
    // 同一角度、居中的内接框同批通过
    let ok = l
        .apply(token, &[framing(0, 300), crop(90, 40, 20, 20)])
        .unwrap();
    assert_eq!(ok.crop.map(|c| c.width), Some(20));
    assert_eq!(ok.framing.angle_tenths, 300);
}

#[test]
fn equivalent_composition_forms_do_not_create_revisions() {
    let mut l = ledger();
    let token = l.begin_gesture().unwrap();
    // 4 次四分之一转与 0 次同义：归一后草稿等于确认内容
    let same = l
        .apply(token, &[framing(4, 0), EditPatch::Crop(None)])
        .unwrap();
    assert_eq!(same.framing, Framing::NEUTRAL);
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { revision: 0, .. }
    ));
    // 90° + 整幅裁框：裁框被归一掉，但旋转本身是编辑
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[framing(1, 0), crop(0, 0, EXTENT.1, EXTENT.0)])
        .unwrap();
    assert_eq!(draft_of(&l).crop, None, "整幅裁框归一成不裁");
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Committed { revision: 1, .. }
    ));
    assert_eq!(l.confirmed().framing.quarter_turns, 1);
}

// ===== V3-03/3.2 审阅 R1：每步携带自己的版本组 =====

fn versions_tag(tag: &str) -> lumicraft_core::ImageVersions {
    lumicraft_core::ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: tag.to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

#[test]
fn r1_each_history_step_keeps_its_own_versions() {
    // 旧步用 "1" 解释，改解释策略到 "2" 后再确认一步；落盘时各自保留，不被当前覆盖。
    let mut l = ledger();
    assert_eq!(l.versions().source_interpretation, "1");
    drag(&mut l, &[0.5]); // s0(基线,"1") -> s1(0.5EV,"1")
    l.set_versions(versions_tag("2")); // 指定输入配置，解释策略升到 "2"
    drag(&mut l, &[1.0]); // s1 -> s2(1.0EV,"2")

    let steps = l.history_all_steps();
    // 当前步 s2 用新解释
    assert_eq!(steps[0].versions.source_interpretation, "2");
    // 历史步 s1 仍是旧解释，未被当前版本组覆盖（R1 核心）
    let s1 = steps
        .iter()
        .find(|s| s.step_id == "s1")
        .expect("s1 应在历史中");
    assert_eq!(
        s1.versions.source_interpretation, "1",
        "旧步必须保留归档时的解释策略，不能被当前 '2' 覆盖"
    );
}

#[test]
fn r1_undo_restore_carries_target_step_versions_back() {
    let mut l = ledger();
    drag(&mut l, &[0.5]); // s1, 版本组 "1"
    l.set_versions(versions_tag("2"));
    drag(&mut l, &[1.0]); // s2, 版本组 "2"
    assert_eq!(l.versions().source_interpretation, "2");

    // 撤销回到 s1：当前版本组应回到 s1 的 "1"，而不是停在 "2"
    let restored = l.undo().unwrap();
    assert_eq!(restored.versions.source_interpretation, "1");
    assert_eq!(l.versions().source_interpretation, "1");

    // 重做回到 s2：版本组回到 "2"
    let redone = l.redo().unwrap();
    assert_eq!(redone.versions.source_interpretation, "2");
    assert_eq!(l.versions().source_interpretation, "2");
}

#[test]
fn r1_restore_roundtrip_preserves_per_step_versions() {
    use super::RestoredStep;

    // 构造：当前步 "2"，撤销栈一步 "1"，各自版本组不同
    let current_doc = EditDocument::baseline();
    let mut seed = ledger();
    drag(&mut seed, &[0.5]);
    let undo_doc = seed.confirmed().clone();
    let ledger = EditLedger::restore(
        current_doc,
        7,
        SourceKind::Raw,
        EXTENT,
        9,
        "s2".to_string(),
        versions(2),
        vec![RestoredStep {
            step_id: "s1".into(),
            revision: 6,
            document: undo_doc,
            versions: versions(1),
        }],
        Vec::new(),
        3,
    );
    // 当前步与历史步版本组各自保留
    assert_eq!(ledger.versions().source_interpretation, "2");
    let steps = ledger.history_all_steps();
    let hist = steps.iter().find(|s| s.step_id == "s1").unwrap();
    assert_eq!(hist.versions.source_interpretation, "1");
}

fn versions(n: u32) -> lumicraft_core::ImageVersions {
    versions_tag(&n.to_string())
}

// ===== V3-03/3.2：输入配置补丁经账本落步 =====

#[test]
fn v303_input_profile_patch_creates_one_revision_and_restores() {
    use lumicraft_core::InputProfile;

    let mut l = ledger();
    let auto_key = l.confirmed().content_key();
    assert_eq!(l.confirmed().input_profile, None);

    // 指定 P3：一次提交产生一步，内容身份改变
    let token = l.begin_gesture().unwrap();
    l.apply(
        token,
        &[super::EditPatch::InputProfile(Some(
            InputProfile::DisplayP3,
        ))],
    )
    .unwrap();
    let out = l.commit(token).unwrap();
    assert!(matches!(out, CommitOutcome::Committed { .. }));
    assert_eq!(l.confirmed().input_profile, Some(InputProfile::DisplayP3));
    assert_ne!(l.confirmed().content_key(), auto_key);
    let p3_key = l.confirmed().content_key();

    // 同值再提交一次：不产生新修订（恢复自动前的幂等性）
    let token = l.begin_gesture().unwrap();
    l.apply(
        token,
        &[super::EditPatch::InputProfile(Some(
            InputProfile::DisplayP3,
        ))],
    )
    .unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { .. }
    ));

    // 恢复自动：回到自动身份，内容身份与最初一致
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[super::EditPatch::InputProfile(None)])
        .unwrap();
    l.commit(token).unwrap();
    assert_eq!(l.confirmed().input_profile, None);
    assert_eq!(l.confirmed().content_key(), auto_key);
    assert_ne!(l.confirmed().content_key(), p3_key);

    // 撤销回到 P3 步时，配置也随之恢复
    let restored = l.undo().unwrap();
    assert_eq!(
        restored.document.input_profile,
        Some(InputProfile::DisplayP3)
    );
}

// ===== V3-04：RAW 显影段补丁经账本落步 =====

fn raw_seg(color_denoise: u8) -> lumicraft_core::RawDevelopSegment {
    use lumicraft_core::{LensCorrectionState, RawOverrides, WhiteBalanceBasis};
    let mut seg = lumicraft_core::RawDevelopSegment::baseline_for(
        "com.nikon.raw-image|4.5.0",
        WhiteBalanceBasis::AsShot,
        5000.0,
        11.0,
        true,
        30,
        40,
        20,
        LensCorrectionState::NoData,
    );
    if color_denoise != 40 {
        seg.overrides = RawOverrides {
            color_denoise: Some(color_denoise),
            ..RawOverrides::default()
        };
    }
    seg
}

#[test]
fn v304_raw_develop_patch_commits_and_restores() {
    use super::EditPatch;
    let mut l = ledger();
    let base_key = l.confirmed().content_key();
    assert!(l.confirmed().raw_develop.is_none());

    // 首次建段：一次提交产生一步，内容身份改变
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::RawDevelop(Some(raw_seg(0)))])
        .unwrap();
    let out = l.commit(token).unwrap();
    assert!(matches!(out, CommitOutcome::Committed { .. }));
    let seg = l.confirmed().raw_develop.clone().unwrap();
    assert_eq!(seg.effective().color_denoise, 0, "显式关闭基础彩色降噪");
    assert_eq!(seg.effective().luminance_denoise, 30, "其余继承初值");
    assert_ne!(l.confirmed().content_key(), base_key);

    // V3-04/2.2：文档带 RAW 段（schema v14）时，步骤版本组一起切到 engine 0.15.0，
    // 否则重开读档 accepts_document_schema(14) 会因 engine 不匹配被拒。
    assert_eq!(
        l.confirmed_record().versions.engine,
        lumicraft_core::RAW_DEVELOP_ENGINE_VERSION,
        "RAW 显影步的版本组必须随文档切换"
    );
    assert!(
        l.confirmed_record()
            .versions
            .accepts_document_schema(l.confirmed().schema)
    );

    // 同值再提交：归一后不产生新修订
    let token = l.begin_gesture().unwrap();
    l.apply(token, &[EditPatch::RawDevelop(Some(raw_seg(0)))])
        .unwrap();
    assert!(matches!(
        l.commit(token).unwrap(),
        CommitOutcome::Unchanged { .. }
    ));

    // 撤销：回到无段基线，版本组也回到该步自己的（engine 0.5.0）
    let restored = l.undo().unwrap();
    assert!(restored.document.raw_develop.is_none());
    assert_eq!(restored.document.content_key(), base_key);
    assert_eq!(restored.versions.engine, lumicraft_core::ENGINE_VERSION);
    assert_eq!(
        l.versions().engine,
        lumicraft_core::ENGINE_VERSION,
        "撤销后当前版本组也回到目标步"
    );
}

#[test]
fn v304_raw_develop_patch_rejects_bad_segment() {
    use super::EditPatch;
    let mut l = ledger();
    let mut bad = raw_seg(0);
    bad.version = 99; // 未知段版本
    let token = l.begin_gesture().unwrap();
    assert!(l.apply(token, &[EditPatch::RawDevelop(Some(bad))]).is_err());
    l.cancel(token).unwrap();
    assert!(l.confirmed().raw_develop.is_none());
}

#[test]
fn v308_light_color_patch_applies_and_rejects_bad_segment() {
    use super::EditPatch;
    use lumicraft_core::{ColorGrading, GradeBand, LightColorSegment};

    let mut l = ledger();
    let grading = ColorGrading {
        shadows: GradeBand {
            hue_shift: 15,
            saturation: 20,
            lightness: 0,
        },
        ..ColorGrading::default()
    };
    let segment = LightColorSegment {
        grading: Some(grading),
        ..LightColorSegment::default()
    };
    let doc = l
        .apply_implicit(&[EditPatch::LightColor(Some(segment.clone()))])
        .unwrap();
    assert_eq!(doc.light_color, Some(segment));
    assert_eq!(
        doc.schema,
        lumicraft_core::LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION
    );

    // 中性段落地后被归一为缺段。
    let doc2 = l
        .apply_implicit(&[EditPatch::LightColor(Some(LightColorSegment::default()))])
        .unwrap();
    assert!(doc2.light_color.is_none());
    assert_eq!(doc2.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);

    // 未知版本坏段拒绝，已确认文档不变。
    let bad = LightColorSegment {
        version: 99,
        ..LightColorSegment::default()
    };
    let token = l.begin_gesture().unwrap();
    assert!(l.apply(token, &[EditPatch::LightColor(Some(bad))]).is_err());
    l.cancel(token).unwrap();
    assert!(l.confirmed().light_color.is_none());
}

#[test]
fn hdr_patch_keeps_frozen_interpretation_and_rejects_bad_input() {
    use lumicraft_core::{HdrBranch, HdrPatchParts, SdrBase};

    // 带 HDR 冻结段的账本：非 HDR 源没有段，补丁必须拒绝。
    let mut plain = ledger();
    let token = plain.begin_gesture().unwrap();
    assert!(
        plain
            .apply(
                token,
                &[EditPatch::Hdr(HdrPatchParts {
                    highlight_ev: Some(50),
                    enabled: None
                })]
            )
            .is_err()
    );
    plain.cancel(token).unwrap();

    let doc = EditDocument::baseline_for_hdr(HdrBranch::AppleGainMap, SdrBase::Verified);
    let frozen = doc.hdr.clone().unwrap();
    let mut l = EditLedger::new(doc, 0, SourceKind::Ordinary, EXTENT, 1);

    // 高光意图合并：EV 落地，冻结解释/版本/开关原样保留。
    let out = l
        .apply_implicit(&[EditPatch::Hdr(HdrPatchParts {
            highlight_ev: Some(125),
            enabled: None,
        })])
        .unwrap();
    let seg = out.hdr.as_ref().unwrap();
    assert!((seg.highlight_ev - 1.25).abs() < 1e-6);
    assert_eq!(seg.input, frozen.input);
    assert_eq!(seg.version, frozen.version);
    assert_eq!(seg.enabled, frozen.enabled);
    assert_eq!(seg.blocked, frozen.blocked);
    assert_eq!(out.schema, lumicraft_core::HDR_DOCUMENT_SCHEMA_VERSION);

    // 越界 EV 在落地前被拒，已确认文档不变。
    let token = l.begin_gesture().unwrap();
    assert!(
        l.apply(
            token,
            &[EditPatch::Hdr(HdrPatchParts {
                highlight_ev: Some(9999),
                enabled: None
            })]
        )
        .is_err()
    );
    l.cancel(token).unwrap();
    assert!((l.confirmed().hdr.as_ref().unwrap().highlight_ev - 0.0).abs() < 1e-6);

    // 开关关闭保留 EV 与解释；纯开关改动走同一账本。
    let off = l
        .apply_implicit(&[EditPatch::Hdr(HdrPatchParts {
            highlight_ev: None,
            enabled: Some(false),
        })])
        .unwrap();
    let seg = off.hdr.as_ref().unwrap();
    assert!(!seg.enabled);
    assert_eq!(seg.input, frozen.input);
}

#[test]
fn creative_style_patch_applies_and_rejects_bad_segment() {
    use lumicraft_core::{
        ColorGrade, CreativeStyleSegment, EffectStack, FadeEffect, GradientMap, STYLE_TICKS,
        StyleComponent, StyleRange, StyleStop,
    };

    let mut l = ledger();
    let valid = CreativeStyleSegment {
        color: Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 70,
                },
                range: StyleRange::whole_image(),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [0, 0, 0],
                    },
                    StyleStop {
                        position: STYLE_TICKS,
                        color: [255, 255, 255],
                    },
                ],
            }),
            ..ColorGrade::default()
        }),
        effects: Some(EffectStack {
            fade: Some(FadeEffect {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 40,
                },
                range: StyleRange::whole_image(),
            }),
            ..EffectStack::default()
        }),
        ..CreativeStyleSegment::default()
    };

    let out = l
        .apply_implicit(&[EditPatch::CreativeStyle(Some(Box::new(valid.clone())))])
        .unwrap();
    assert_eq!(out.creative_style, Some(valid.clone()));
    assert_eq!(
        out.schema,
        lumicraft_core::CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION
    );

    // 非法顺序在落地前被拒，确认文档不变。
    let mut bad = valid.clone();
    bad.color_order.pop();
    let token = l.begin_gesture().unwrap();
    assert!(
        l.apply(token, &[EditPatch::CreativeStyle(Some(Box::new(bad)))])
            .is_err()
    );
    l.cancel(token).unwrap();

    // clear 移除整段回落到旧 schema。
    let cleared = l.apply_implicit(&[EditPatch::CreativeStyle(None)]).unwrap();
    assert!(cleared.creative_style.is_none());
    assert_eq!(cleared.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);
}

// ===== V3-22 / 5.1：图层树补丁进历史，可撤销重做与 JSON 往返 =====

#[test]
fn v322_layer_tree_patch_undo_redo_and_json_roundtrip() {
    use lumicraft_core::{
        LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    };
    let mut l = ledger();
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "人物".into(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    let doc = l
        .apply_implicit(&[EditPatch::LayerComposition(Some(tree.clone()))])
        .unwrap();
    assert_eq!(doc.layer_composition, Some(tree.clone()));
    assert_eq!(
        doc.schema,
        lumicraft_core::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION
    );
    l.commit_current().unwrap(); // 关闭隐式手势，形成一次确认步
    assert!(l.undo_depth() >= 1);

    // 撤销回到无树，重做回到有树。
    l.undo().unwrap();
    assert!(l.confirmed().layer_composition.is_none());
    l.redo().unwrap();
    assert_eq!(l.confirmed().layer_composition, Some(tree.clone()));

    // 存档 JSON 往返：树随文档保存，schema v26 与引擎版本配对可读。
    let json = l.confirmed().to_json().unwrap();
    let back = EditDocument::from_json(&json).unwrap();
    assert_eq!(back, l.confirmed().clone());
    assert_eq!(
        back.schema,
        lumicraft_core::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION
    );
}
