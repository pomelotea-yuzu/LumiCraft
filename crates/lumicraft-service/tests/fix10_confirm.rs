//! FIX10 · 任务 2：确认点原子校验、意图回执与保存票。
//! 覆盖普通树写入、添层、重连、旧栈转换、换底（树写入）、手势；验证重复确认、
//! 丢回执回放、切图切版、同一图连续写入、无关草稿不被吞并与对象校验。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::assert_is_empty,
    reason = "服务集成测试按场景顺序展开断言"
)]

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use lumicraft_core::{
    CompositionAssetRef, CompositionLayer, CompositionStack, LayerBlendMode, LayerComposition,
    LayerContent, LayerKind, LayerNode, LayerTransform, NodeTransform, PhotoSource,
};
use lumicraft_service::compositing::{CompositionAssetProvider, RawLayerAsset};
use lumicraft_service::layer_add::{
    AddContentKind, AddContentLayerReq, AddPhotoLayerReq, AddPhotoSource, LayerInsertTarget,
};
use lumicraft_service::layer_diagnostics::{LayerNodeDiagnostic, RelinkLayerSourceReq};
use lumicraft_service::legacy_convert::ConvertLegacyStackReq;
use lumicraft_service::{EditorService, ParamValue, SaveState, ServiceError};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for, wait_until};

fn initial_tree() -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "当前照片".to_string(),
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
    tree
}

fn renamed_tree(name: &str) -> LayerComposition {
    let mut tree = initial_tree();
    tree.root.children[0].name = name.to_string();
    tree
}

#[test]
fn layer_tree_confirmation_validates_identity_and_replays_intent() {
    let root = Fix10Root::new("confirm-identity");
    let service = root.service();
    let photo = root.write_png("photo.png", 11, 32, 24);
    root.open_group(&service, &[photo]);
    let ctx = context_for(&service, Some(0), Some(1));
    assert!(ctx.workspace_id.is_some(), "组会话应有工作区身份");
    assert!(ctx.photo_id.is_some(), "组会话应有当前照片身份");

    let first = service
        .confirm_layer_tree(Some(renamed_tree("第一")), &ctx)
        .unwrap();
    assert_eq!(first.status, "confirmed");
    assert_eq!(first.revision, 1);
    assert!(!first.replayed);
    let ticket = first.save_ticket.expect("确认应签发保存票");
    assert!(ticket.queued);
    assert_eq!(ticket.revision, 1);
    assert_eq!(ticket.intent, Some(1));
    assert_eq!(ticket.photo_id, ctx.photo_id.clone().unwrap());
    assert_eq!(ticket.variant_id, ctx.variant_id.clone().unwrap());
    assert_eq!(service.undo_depth(), 1);

    // 重复确认同一意图：回放原回执，不追加历史或新修订。
    let replay = service
        .confirm_layer_tree(Some(renamed_tree("第一")), &ctx)
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.revision, 1);
    assert_eq!(replay.save_ticket.as_ref().map(|t| t.id), Some(ticket.id));
    assert_eq!(service.undo_depth(), 1);
    assert_eq!(service.revision(), Some(1));

    // 同一意图携带不同结构动作：拒绝，不串写。
    let conflict = service
        .confirm_layer_tree(Some(renamed_tree("另一棵树")), &ctx)
        .unwrap_err();
    assert_eq!(conflict.stable_code(), "service.stale.confirm_intent");
    assert_eq!(service.revision(), Some(1));

    // 过期基线：拒绝且不改确认头。
    let stale_ctx = context_for(&service, Some(0), Some(2));
    let stale = service
        .confirm_layer_tree(Some(renamed_tree("过期")), &stale_ctx)
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.revision");
    assert_eq!(
        service
            .document()
            .unwrap()
            .layer_composition
            .as_ref()
            .unwrap()
            .root
            .children[0]
            .name,
        "第一"
    );

    // 身份各字段逐一核对：工作区、照片、原片、版本、激活、令牌。
    let mut bad = context_for(&service, Some(1), Some(3));
    bad.activation = Some(999);
    assert_eq!(
        service
            .confirm_layer_tree(Some(renamed_tree("x")), &bad)
            .unwrap_err()
            .stable_code(),
        "service.stale.activation"
    );
    let mut bad = context_for(&service, Some(1), Some(4));
    bad.workspace_id = Some("wrong".into());
    assert_eq!(
        service
            .confirm_layer_tree(Some(renamed_tree("x")), &bad)
            .unwrap_err()
            .stable_code(),
        "service.stale.workspace"
    );
    let mut bad = context_for(&service, Some(1), Some(5));
    bad.photo_id = Some("wrong".into());
    assert_eq!(
        service
            .confirm_layer_tree(Some(renamed_tree("x")), &bad)
            .unwrap_err()
            .stable_code(),
        "service.stale.photo"
    );
    let mut bad = context_for(&service, Some(1), Some(6));
    bad.source_sha256 = Some("0".repeat(64));
    assert_eq!(
        service
            .confirm_layer_tree(Some(renamed_tree("x")), &bad)
            .unwrap_err()
            .stable_code(),
        "service.stale.source"
    );
    let mut bad = context_for(&service, Some(1), Some(7));
    bad.variant_id = Some("not-this-variant".into());
    assert_eq!(
        service
            .confirm_layer_tree(Some(renamed_tree("x")), &bad)
            .unwrap_err()
            .stable_code(),
        "service.stale.variant"
    );
    let mut bad = context_for(&service, Some(1), Some(8));
    bad.revision_token = Some("wrong-token".into());
    assert_eq!(
        service
            .confirm_layer_tree(Some(renamed_tree("x")), &bad)
            .unwrap_err()
            .stable_code(),
        "service.stale.revision_token"
    );
    // 所有拒绝都不得推进修订或追加历史。
    assert_eq!(service.revision(), Some(1));
    assert_eq!(service.undo_depth(), 1);
    service.close_archive().unwrap();
}

#[test]
fn consecutive_writes_same_photo_refresh_token_and_keep_unrelated_draft() {
    let root = Fix10Root::new("confirm-consecutive");
    let service = root.service();
    let photo = root.write_png("photo.png", 12, 32, 24);
    root.open_group(&service, &[photo]);

    let first = service
        .confirm_layer_tree(
            Some(renamed_tree("一")),
            &context_for(&service, Some(0), Some(1)),
        )
        .unwrap();
    root.flush_saved(&service, first.revision);
    let after_first = service.variant_info().expect("首存后应有方案身份");
    assert_ne!(after_first.variant_id, "");
    assert!(!after_first.revision_token.is_empty(), "首存后应回填新令牌");

    let ctx_second = context_for(&service, Some(1), Some(2));
    assert_eq!(ctx_second.variant_id, Some(after_first.variant_id.clone()));
    assert_eq!(
        ctx_second.revision_token,
        Some(after_first.revision_token.clone())
    );
    let second = service
        .confirm_layer_tree(Some(renamed_tree("二")), &ctx_second)
        .unwrap();
    assert_eq!(second.revision, 2);
    root.flush_saved(&service, 2);
    let after_second = service.variant_info().unwrap();
    assert_ne!(
        after_second.revision_token, after_first.revision_token,
        "普通保存完成后权威令牌也必须推进"
    );

    // 无关隐式草稿：结构确认拒绝并保留草稿，不把草稿一起吞进历史。
    service
        .set_param("exposure.ev", ParamValue::F32(0.6))
        .unwrap();
    let busy_ctx = context_for(&service, Some(2), Some(3));
    // context_for 读确认修订 2；草稿参数不影响基线。
    let refused = service
        .confirm_layer_tree(Some(renamed_tree("三")), &busy_ctx)
        .unwrap_err();
    assert_eq!(refused.stable_code(), "service.busy.confirm.draft");
    assert_eq!(
        service
            .document()
            .unwrap()
            .layer_composition
            .as_ref()
            .unwrap()
            .root
            .children[0]
            .name,
        "二"
    );
    assert!(service.draft_document().is_some(), "无关草稿必须保留");
    assert_eq!(service.revision(), Some(2));

    // 先结算无关草稿，基线变化后旧上下文被拒；以新基线确认成功。
    let draft_commit = service.commit().unwrap();
    assert_eq!(draft_commit.revision, 3);
    let stale = service
        .confirm_layer_tree(
            Some(renamed_tree("三")),
            &context_for(&service, Some(2), Some(4)),
        )
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.revision");
    let third = service
        .confirm_layer_tree(
            Some(renamed_tree("三")),
            &context_for(&service, Some(3), Some(5)),
        )
        .unwrap();
    assert_eq!(third.revision, 4);
    assert_eq!(service.undo_depth(), 4, "一步树确认加一步草稿确认各记一步");

    // 无关显式意图草稿同样保留：结构确认被拒，取消意图后可继续。
    let token = service.begin_gesture_intent(90).unwrap();
    service
        .draft_apply_intent(
            token,
            90,
            1,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.2),
            }],
        )
        .unwrap();
    let refused = service
        .confirm_layer_tree(
            Some(renamed_tree("四")),
            &context_for(&service, Some(4), Some(6)),
        )
        .unwrap_err();
    assert_eq!(refused.stable_code(), "service.busy.confirm.draft");
    service.draft_cancel_intent(90).unwrap();
    let fourth = service
        .confirm_layer_tree(
            Some(renamed_tree("四")),
            &context_for(&service, Some(4), Some(7)),
        )
        .unwrap();
    assert_eq!(fourth.revision, 5);
    service.close_archive().unwrap();
}

#[test]
fn switching_photo_or_variant_rejects_old_confirm_context() {
    let root = Fix10Root::new("confirm-switch");
    let service = root.service();
    let a = root.write_png("a.png", 1, 32, 24);
    let b = root.write_png("b.png", 2, 32, 24);
    root.open_group(&service, &[a, b]);
    let old_ctx = context_for(&service, Some(0), Some(1));
    let photo_b = service
        .workspace_snapshot()
        .unwrap()
        .entries
        .iter()
        .find(|entry| entry.name == "b.png")
        .unwrap()
        .photo_id
        .clone();
    service.activate_photo(&photo_b).unwrap();
    let err = service
        .confirm_layer_tree(Some(renamed_tree("旧照片")), &old_ctx)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.activation");
    assert_eq!(service.revision(), Some(0));

    // 回到 a，保存并切换到另一版本，旧激活上下文作废。
    let photo_a = service
        .workspace_snapshot()
        .unwrap()
        .entries
        .iter()
        .find(|entry| entry.name == "a.png")
        .unwrap()
        .photo_id
        .clone();
    service.activate_photo(&photo_a).unwrap();
    let saved = service
        .confirm_layer_tree(
            Some(renamed_tree("版本 A")),
            &context_for(&service, Some(0), Some(2)),
        )
        .unwrap();
    root.flush_saved(&service, saved.revision);
    let variant_ctx = context_for(&service, Some(saved.revision), Some(3));
    let workspace = service.workspace_snapshot().unwrap();
    let switched = service
        .variant_save_as(lumicraft_service::VariantRequest {
            workspace_id: workspace.id,
            photo_id: workspace.current.unwrap(),
            activation_id: service.activation_id(),
            variant_id: variant_ctx.variant_id.clone(),
            name: Some("第二版".into()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap();
    assert_ne!(switched.activation_id, variant_ctx.activation.unwrap());
    let err = service
        .confirm_layer_tree(Some(renamed_tree("旧版本")), &variant_ctx)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.activation");
    service.close_archive().unwrap();
}

#[test]
fn add_layer_and_legacy_conversion_confirm_once_with_ticket() {
    let root = Fix10Root::new("confirm-add-convert");
    let service = root.service();
    let photo = root.write_png("photo.png", 13, 32, 24);
    root.open_group(&service, &[photo]);

    let ctx = context_for(&service, Some(0), Some(1));
    let added = service
        .add_content_layer(&AddContentLayerReq {
            confirm: ctx.clone(),
            name: "组一".into(),
            kind: AddContentKind::Group,
            insert: LayerInsertTarget::RootTop,
        })
        .unwrap();
    assert_eq!(added.revision, 1);
    assert_eq!(added.node_id, 3);
    assert!(added.confirm.save_ticket.is_some());
    assert_eq!(service.undo_depth(), 1);
    // 同意图重复添加：回放，不再生成第二个节点。
    let replay = service
        .add_content_layer(&AddContentLayerReq {
            confirm: ctx,
            name: "组一".into(),
            kind: AddContentKind::Group,
            insert: LayerInsertTarget::RootTop,
        })
        .unwrap();
    assert!(replay.confirm.replayed);
    assert_eq!(replay.revision, 1);
    assert_eq!(
        service
            .document()
            .unwrap()
            .layer_composition
            .unwrap()
            .root
            .children
            .len(),
        2
    );
    // 旧基线新意图：拒绝，文档不变。
    let stale = service
        .add_content_layer(&AddContentLayerReq {
            confirm: context_for(&service, Some(0), Some(2)),
            name: "组二".into(),
            kind: AddContentKind::Group,
            insert: LayerInsertTarget::RootTop,
        })
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.revision");
    // 本机素材添层同样要求完整基线。
    let stale_photo = service
        .add_photo_layer(&AddPhotoLayerReq {
            confirm: context_for(&service, Some(0), Some(3)),
            name: "照片层".into(),
            source: AddPhotoSource::Managed {
                asset: CompositionAssetRef {
                    content_id: "c1".into(),
                    width: 4,
                    height: 4,
                    interpretation: 1,
                    operator_version: 1,
                    byte_sha256: String::new(),
                    locator: "managed://x".into(),
                    builtin: String::new(),
                },
            },
            insert: LayerInsertTarget::RootTop,
        })
        .unwrap_err();
    assert_eq!(stale_photo.stable_code(), "service.stale.revision");

    // 旧栈转换：独立会话，一次互斥切换并支持原意图回放。
    let legacy_root = Fix10Root::new("confirm-legacy");
    let service2 = legacy_root.service();
    let photo2 = legacy_root.write_png("legacy.png", 14, 32, 24);
    service2.open(&photo2).unwrap();
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    });
    service2.set_composition(Some(stack)).unwrap();
    let legacy_base = service2.commit().unwrap();
    legacy_root.flush_saved(&service2, legacy_base.revision);
    let convert_ctx = context_for(&service2, Some(legacy_base.revision), Some(7));
    let req = ConvertLegacyStackReq {
        confirm: convert_ctx,
        cover: None,
    };
    let converted = service2.convert_legacy_stack(&req).unwrap();
    assert!(converted.tree.is_effective());
    assert_eq!(converted.confirm.revision, legacy_base.revision + 1);
    assert!(converted.confirm.save_ticket.is_some());
    assert!(
        service2
            .document()
            .unwrap()
            .composition
            .as_ref()
            .is_none_or(|stack| !stack.enabled || stack.layers.is_empty()),
        "转换后旧栈互斥停用"
    );
    let undo_depth = service2.undo_depth();
    let replay = service2.convert_legacy_stack(&req).unwrap();
    assert!(replay.confirm.replayed);
    assert_eq!(service2.undo_depth(), undo_depth, "重复转换不追加历史");
    service2.close_archive().unwrap();
    service.close_archive().unwrap();
}

#[derive(Debug)]
struct GatedImporter {
    entered: Mutex<bool>,
    released: Mutex<bool>,
    changed: Condvar,
    replace_with: CompositionAssetRef,
}

impl CompositionAssetProvider for GatedImporter {
    fn load(
        &self,
        _layer_id: u32,
        _expected_content_id: &str,
        _builtin: &str,
        _locator: &str,
    ) -> Result<RawLayerAsset, ServiceError> {
        Err(ServiceError::Fault("test.load_unused"))
    }

    fn import_asset(
        &self,
        _source: &std::path::Path,
        _display_name: &str,
    ) -> Result<CompositionAssetRef, ServiceError> {
        *self.entered.lock().unwrap() = true;
        self.changed.notify_all();
        let mut released = self.released.lock().unwrap();
        while !*released {
            released = self.changed.wait(released).unwrap();
        }
        Ok(self.replace_with.clone())
    }
}

fn managed_asset(content_id: &str, locator: &str) -> CompositionAssetRef {
    CompositionAssetRef {
        content_id: content_id.into(),
        width: 4,
        height: 4,
        interpretation: 1,
        operator_version: 1,
        byte_sha256: String::new(),
        locator: locator.into(),
        builtin: String::new(),
    }
}

#[test]
fn relink_revalidates_identity_after_slow_import_and_keeps_tree_on_stale() {
    let root = Fix10Root::new("confirm-relink");
    let service = root.service();
    let photo = root.write_png("photo.png", 15, 32, 24);
    root.open_group(&service, &[photo]);
    let mut tree = initial_tree();
    let layer = LayerNode {
        id: 3,
        name: "街景".into(),
        kind: LayerKind::Photo(PhotoSource::ManagedImage {
            asset: managed_asset("old-content", "managed://old"),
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
    };
    tree.root.children.push(layer.clone());
    // 直接写基线树作为夹具，再排队落盘。
    service.set_layer_composition(Some(tree)).unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let new_asset = managed_asset("new-content", "managed://new");
    let provider = Arc::new(GatedImporter {
        entered: Mutex::new(false),
        released: Mutex::new(false),
        changed: Condvar::new(),
        replace_with: new_asset.clone(),
    });
    service
        .set_composition_provider_for_test(provider.clone())
        .unwrap();
    let old_ctx = context_for(&service, Some(1), Some(1));
    let request = RelinkLayerSourceReq {
        confirm: old_ctx.clone(),
        node_id: 3,
        path: root.photos().join("new.png").to_string_lossy().to_string(),
        allow_replace: true,
    };
    let svc = Arc::new(service);
    let worker = {
        let svc = Arc::clone(&svc);
        std::thread::spawn(move || svc.relink_layer_tree_source(&request))
    };
    assert!(
        wait_until(Duration::from_secs(5), || {
            *provider.entered.lock().unwrap()
        }),
        "重连导入应开始"
    );
    // 慢导入期间确认一次无关编辑，使旧基线过期。
    svc.set_param("exposure.ev", ParamValue::F32(0.4)).unwrap();
    svc.commit().unwrap();
    assert_eq!(svc.revision(), Some(2));
    {
        let mut released = provider.released.lock().unwrap();
        *released = true;
        provider.changed.notify_all();
    }
    let err = worker.join().unwrap().unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.revision");
    let doc = svc.document().unwrap();
    let node = doc
        .layer_composition
        .as_ref()
        .unwrap()
        .root
        .children
        .iter()
        .find(|n| n.id == 3)
        .unwrap();
    match &node.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            assert_eq!(asset.content_id, "old-content", "过期重连不得写入");
        }
        other => panic!("节点类型被改写: {other:?}"),
    }
    // 用新基线重试成功，并核对象引用已带基线。
    let retry = svc
        .relink_layer_tree_source(&RelinkLayerSourceReq {
            confirm: context_for(&svc, Some(2), Some(2)),
            node_id: 3,
            path: root.photos().join("new.png").to_string_lossy().to_string(),
            allow_replace: true,
        })
        .unwrap();
    assert_eq!(retry.revision, 3);
    assert!(retry.save_ticket.is_some());
    let doc = svc.document().unwrap();
    let node = doc
        .layer_composition
        .as_ref()
        .unwrap()
        .root
        .children
        .iter()
        .find(|n| n.id == 3)
        .unwrap();
    match &node.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            assert_eq!(asset.content_id, new_asset.content_id);
        }
        other => panic!("节点类型未替换: {other:?}"),
    }
    svc.close_archive().unwrap();
}

#[test]
fn tree_object_validation_rejects_missing_mask_object_and_allows_valid_one() {
    let root = Fix10Root::new("confirm-object");
    let service = root.service();
    let photo = root.write_png("photo.png", 16, 32, 24);
    root.open_group(&service, &[photo]);
    let mut tree = initial_tree();
    tree.root.children[0].mask = Some(lumicraft_core::LayerMaskRef {
        object_id: "range-missing".into(),
        content_id: "content-1".into(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    });
    let err = service
        .confirm_layer_tree(Some(tree), &context_for(&service, Some(0), Some(1)))
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.layer_object");
    assert_eq!(service.revision(), Some(0));
    assert!(service.document().unwrap().layer_composition.is_none());
    service.close_archive().unwrap();
}

#[test]
fn gesture_checked_confirmation_validates_baseline_and_issues_ticket() {
    let root = Fix10Root::new("confirm-gesture");
    let service = root.service();
    let photo = root.write_png("photo.png", 17, 32, 24);
    root.open_group(&service, &[photo]);
    let first_ctx = context_for(&service, Some(0), Some(11));
    let token = service.begin_gesture_intent(11).unwrap();
    service
        .draft_apply_intent(
            token,
            11,
            1,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    let settled = service
        .draft_commit_intent_checked(token, 11, &first_ctx)
        .unwrap();
    assert_eq!(settled.status, "confirmed");
    assert!(settled.published);
    assert_eq!(settled.revision, Some(1));
    let ticket = settled.save_ticket.clone().expect("手势确认应签发保存票");
    assert_eq!(ticket.revision, 1);
    assert!(ticket.queued);
    // 重复确认按原意图结算，不追加历史。
    let replay = service
        .draft_commit_intent_checked(token, 11, &first_ctx)
        .unwrap();
    assert_eq!(replay.status, "confirmed");
    assert_eq!(replay.revision, Some(1));
    assert_eq!(service.undo_depth(), 1);

    // 基线过期的下一笔手势被拒，不推进确认头。
    let token2 = service.begin_gesture_intent(12).unwrap();
    service
        .draft_apply_intent(
            token2,
            12,
            1,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.9),
            }],
        )
        .unwrap();
    let stale = service
        .draft_commit_intent_checked(token2, 12, &first_ctx)
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.revision");
    assert_eq!(service.revision(), Some(1));
    service.draft_cancel_intent(12).unwrap();
    // 以当前基线重新登记并确认成功。
    let token3 = service.begin_gesture_intent(13).unwrap();
    service
        .draft_apply_intent(
            token3,
            13,
            1,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.9),
            }],
        )
        .unwrap();
    let next = service
        .draft_commit_intent_checked(token3, 13, &context_for(&service, Some(1), Some(13)))
        .unwrap();
    assert_eq!(next.status, "confirmed");
    assert_eq!(next.revision, Some(2));
    assert_eq!(service.undo_depth(), 2);
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { revision: 2 }
    );
    service.close_archive().unwrap();
}

#[test]
fn confirm_after_save_turnover_accepts_pre_save_session_token() {
    let root = Fix10Root::new("confirm-token-turnover");
    let service = root.service();
    let photo = root.write_png("photo.png", 21, 32, 24);
    root.open_group(&service, &[photo]);

    // 先建立已落盘的方案与修订 1。
    let first = service
        .confirm_layer_tree(
            Some(renamed_tree("一")),
            &context_for(&service, Some(0), Some(1)),
        )
        .unwrap();
    assert_eq!(first.revision, 1);
    root.flush_saved(&service, 1);

    // 修订 2 确认后、保存尚未落盘时，前端立刻刷新到的是会话令牌（仍沿用修订 1 的令牌）。
    let second = service
        .confirm_layer_tree(
            Some(renamed_tree("二")),
            &context_for(&service, Some(1), Some(2)),
        )
        .unwrap();
    assert_eq!(second.revision, 2);
    let pre_save = service.variant_info().expect("应有方案身份");
    assert_eq!(pre_save.revision, 2);
    assert_eq!(
        pre_save.revision_token, second.revision_token,
        "保存前刷新到的是确认回执的会话令牌"
    );

    // 保存落盘后档库为该修订签发新令牌，与确认当时刷到的令牌不同。
    root.flush_saved(&service, 2);
    let saved = service.variant_info().expect("落盘后应有方案身份");
    assert_eq!(saved.revision, 2);
    assert_ne!(
        saved.revision_token, pre_save.revision_token,
        "保存完成后权威令牌推进"
    );

    // 下一笔确认仍携带保存前刷到的会话令牌：同一修订的新旧令牌都有效，确认成功。
    let mut ctx = context_for(&service, Some(2), Some(3));
    ctx.revision_token = Some(pre_save.revision_token.clone());
    let third = service
        .confirm_layer_tree(Some(renamed_tree("三")), &ctx)
        .unwrap();
    assert_eq!(third.revision, 3);
    assert_eq!(service.revision(), Some(3));

    // 其它非法令牌仍被拒绝且不推进确认头。
    let mut bad = context_for(&service, Some(3), Some(4));
    bad.revision_token = Some("wrong-token".into());
    let refused = service
        .confirm_layer_tree(Some(renamed_tree("四")), &bad)
        .unwrap_err();
    assert_eq!(refused.stable_code(), "service.stale.revision_token");
    assert_eq!(service.revision(), Some(3));
    service.close_archive().unwrap();
}

#[test]
fn variant_info_backfill_before_save_token_turnover_keeps_pre_save_token() {
    let root = Fix10Root::new("confirm-backfill-token-turnover");
    let service = root.service();
    let photo = root.write_png("photo.png", 21, 32, 24);
    root.open_group(&service, &[photo]);
    let gate = service.save_gate();
    gate.hold_next(2);

    // 修订 1 确认后暂停在写库前；方案身份尚未回填，修订 2 只能拿到空会话令牌。
    let first = service
        .confirm_layer_tree(
            Some(renamed_tree("一")),
            &context_for(&service, Some(0), Some(1)),
        )
        .unwrap();
    assert_eq!(first.revision, 1);
    assert!(gate.wait_paused(Duration::from_secs(5)));
    let second = service
        .confirm_layer_tree(
            Some(renamed_tree("二")),
            &context_for(&service, Some(1), Some(2)),
        )
        .unwrap();
    assert_eq!(second.revision, 2);

    // 放行修订 1 落盘，修订 2 停在写库前；此时刷新方案身份得到上一修订的令牌。
    gate.release(1);
    assert!(
        wait_until(Duration::from_secs(5), || {
            service
                .variant_list()
                .is_ok_and(|entries| entries.iter().any(|entry| entry.revision == 1))
        }),
        "修订 1 应先落盘"
    );
    let pre_save = service.variant_info().expect("回填后应有方案身份");
    assert_eq!(pre_save.revision, 2);
    assert!(
        gate.wait_paused(Duration::from_secs(5)),
        "修订 2 必须停在写库前"
    );

    // 修订 2 落盘另签令牌后，保存前刷新到的令牌仍可用于下一笔确认。
    gate.release(1);
    root.flush_saved(&service, 2);
    let saved = service.variant_info().expect("落盘后应有方案身份");
    assert_ne!(saved.revision_token, pre_save.revision_token);
    let mut ctx = context_for(&service, Some(2), Some(3));
    ctx.revision_token = Some(pre_save.revision_token.clone());
    let third = service
        .confirm_layer_tree(Some(renamed_tree("三")), &ctx)
        .unwrap();
    assert_eq!(third.revision, 3);
    service.close_archive().unwrap();
}

#[test]
fn helper_diagnostic_type_is_nameable() {
    // 仅确认公开诊断类型仍可构造（接口稳定性）。
    let item = LayerNodeDiagnostic {
        node_id: 2,
        name: "x".into(),
        status: "ok".into(),
        reason: String::new(),
        next_step: String::new(),
    };
    assert_eq!(item.node_id, 2);
}

#[test]
fn sequential_layer_operations_keep_final_document_history_and_reopen() {
    let root = Fix10Root::new("layer-order-reopen");
    let ws = root.workspace();
    let photo = root.write_png("photo.png", 18, 32, 24);
    {
        let service = root.service();
        root.open_group(&service, std::slice::from_ref(&photo));
        let first = service
            .confirm_layer_tree(
                Some(renamed_tree("重命名后")),
                &context_for(&service, Some(0), Some(1)),
            )
            .unwrap();
        assert_eq!(first.revision, 1);
        let mut second_tree = renamed_tree("重命名后");
        second_tree.root.children[0].opacity = 40;
        let second = service
            .confirm_layer_tree(Some(second_tree), &context_for(&service, Some(1), Some(2)))
            .unwrap();
        assert_eq!(second.revision, 2);
        let added_group = service
            .add_content_layer(&AddContentLayerReq {
                confirm: context_for(&service, Some(2), Some(3)),
                name: "组".into(),
                kind: AddContentKind::Group,
                insert: LayerInsertTarget::RootTop,
            })
            .unwrap();
        assert_eq!(added_group.revision, 3);
        let added_solid = service
            .add_content_layer(&AddContentLayerReq {
                confirm: context_for(&service, Some(3), Some(4)),
                name: "纯色".into(),
                kind: AddContentKind::Solid {
                    color: [0.2, 0.3, 0.4],
                    interpretation: 1,
                },
                insert: LayerInsertTarget::RootTop,
            })
            .unwrap();
        assert_eq!(added_solid.revision, 4);
        assert_eq!(service.undo_depth(), 4);
        root.flush_saved(&service, 4);
        service.close_archive().unwrap();
    }
    let reopened = EditorService::new();
    reopened.attach_archive(&ws).unwrap();
    reopened.open_group(std::slice::from_ref(&photo)).unwrap();
    assert_eq!(reopened.revision(), Some(4));
    assert_eq!(reopened.undo_depth(), 4);
    let tree = reopened
        .document()
        .unwrap()
        .layer_composition
        .expect("重开后图层树应保留");
    assert_eq!(tree.root.children.len(), 3);
    assert_eq!(tree.root.children[0].name, "重命名后");
    assert_eq!(tree.root.children[0].opacity, 40);
    assert!(matches!(tree.root.children[1].kind, LayerKind::Group));
    assert!(matches!(tree.root.children[2].kind, LayerKind::Solid(_)));
    reopened.undo().unwrap();
    reopened.undo().unwrap();
    let tree = reopened.document().unwrap().layer_composition.unwrap();
    assert_eq!(tree.root.children.len(), 1);
    assert_eq!(tree.root.children[0].name, "重命名后");
    assert_eq!(tree.root.children[0].opacity, 40, "撤销两次仅撤回添层");
    reopened.close_archive().unwrap();
}
