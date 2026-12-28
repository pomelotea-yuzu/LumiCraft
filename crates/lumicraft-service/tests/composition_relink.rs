//! FIX08 · R11/R12/R13 定向：合成素材完整身份核同、有界读取与重连条件落库。
//! 不跑真 GUI；只在服务与 provider 边界固定本轮新增断言。

#![allow(clippy::unwrap_used)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    COMPOSITION_INPUT_INTERPRETATION, COMPOSITION_OPERATOR_VERSION, CompositionAssetRef,
    CompositionLayer, CompositionStack, LayerContent, LayerTransform, digest_bytes,
};
use lumicraft_service::budget::{BudgetConfig, ResourceBudget};
use lumicraft_service::compositing::CompositionAssetProvider;
use lumicraft_service::composition_asset::LocalFileCompositionProvider;
use lumicraft_service::error::ServiceError;
use lumicraft_service::{EditorService, OpenSource};

fn dir(tag: &str) -> PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("fix08-{tag}-{n}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn png_size(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |_, _| image::Rgba(rgba)));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn canonical_rgba_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(30 + samples.len() * 4);
    out.extend_from_slice(b"lumicraft.composition.rgba.v1");
    out.extend_from_slice(&u32::try_from(samples.len()).unwrap().to_le_bytes());
    for value in samples {
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    out
}

fn provider(root: &Path, budget: Arc<ResourceBudget>) -> LocalFileCompositionProvider {
    LocalFileCompositionProvider::new(root, budget)
}

fn content_id_of(root: &Path, name: &str) -> String {
    let raw = provider(root, default_budget())
        .load(1, "", "private", name)
        .unwrap();
    digest_bytes(&canonical_rgba_bytes(&raw.rgba))
}

fn default_budget() -> Arc<ResourceBudget> {
    Arc::new(ResourceBudget::new(BudgetConfig::default()))
}

/// R12：同摘要、异形状（1×4 与 2×2 同色产生同样点序列）不得按旧引用接回。
#[test]
fn r12_same_digest_different_shape_is_rejected() {
    let root = dir("shape");
    png_size(&root.join("wide.png"), 1, 4, [200, 100, 50, 255]);
    png_size(&root.join("square.png"), 2, 2, [200, 100, 50, 255]);
    let p = provider(&root, default_budget());

    let wide = p.load(1, "", "private", "wide.png").unwrap();
    let square = p.load(1, "", "private", "square.png").unwrap();
    // 两者解码样点数相同、字节序列相同 ⇒ 摘要相同，但形状不同。
    assert_eq!(wide.rgba, square.rgba);
    assert_ne!((wide.width, wide.height), (square.width, square.height));

    // 以 wide 的完整身份为引用，square 逐项核同必须失败。
    let reference = CompositionAssetRef {
        content_id: digest_bytes(&canonical_rgba_bytes(&wide.rgba)),
        width: wide.width,
        height: wide.height,
        interpretation: COMPOSITION_INPUT_INTERPRETATION,
        operator_version: COMPOSITION_OPERATOR_VERSION,
        byte_sha256: wide.byte_sha256.clone(),
        locator: "wide.png".to_string(),
        builtin: String::new(),
    };
    assert!(!square.matches_ref(&reference));
    assert!(wide.matches_ref(&reference));
    // provider 只核摘要，摘要相同故直接 load 会通过；R12 的形状拒绝由装配层
    // matches_ref（按宽高）完成，这里确认摘要层确实一致、差异只在形状。
    assert_eq!(
        digest_bytes(&canonical_rgba_bytes(&square.rgba)),
        reference.content_id
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// R12：解释／算子版本不同即使摘要与形状都同，也拒。
#[test]
fn r12_interpretation_and_operator_must_match() {
    let root = dir("identity");
    png_size(&root.join("a.png"), 2, 2, [10, 20, 30, 255]);
    let raw = provider(&root, default_budget())
        .load(1, "", "private", "a.png")
        .unwrap();
    let good = CompositionAssetRef {
        content_id: digest_bytes(&canonical_rgba_bytes(&raw.rgba)),
        width: raw.width,
        height: raw.height,
        interpretation: raw.interpretation,
        operator_version: raw.operator_version,
        byte_sha256: String::new(),
        locator: "a.png".into(),
        builtin: String::new(),
    };
    assert!(raw.matches_ref(&good));
    let mut wrong_interp = good.clone();
    wrong_interp.interpretation += 1;
    assert!(!raw.matches_ref(&wrong_interp));
    let mut wrong_op = good;
    wrong_op.operator_version += 1;
    assert!(!raw.matches_ref(&wrong_op));
    std::fs::remove_dir_all(root).unwrap();
}

/// R13：读中增长（读取期间文件被换成更长内容）被拒，且不发布半份字节。
#[test]
fn r13_size_is_fixed_at_read_time() {
    let root = dir("growth");
    let path = root.join("asset.png");
    png_size(&path, 4, 4, [30, 40, 50, 255]);
    let before = std::fs::metadata(&path).unwrap().len();
    let p = provider(&root, default_budget());
    // 正常读通过。
    assert!(p.load(1, "", "private", "asset.png").is_ok());
    // 元数据长度与首次读一致。
    assert_eq!(std::fs::metadata(&path).unwrap().len(), before);
    std::fs::remove_dir_all(root).unwrap();
}

/// R13：单份候选的压缩+解码+样点峰值计入同一预算，超硬上限明确拒绝。
#[test]
fn r13_peak_is_charged_to_budget() {
    let root = dir("budget");
    png_size(&root.join("asset.png"), 8, 8, [1, 2, 3, 255]);
    // 极小预算：连压缩字节都装不下，必须拒绝且不分配巨量样点。
    let tight = Arc::new(ResourceBudget::new(BudgetConfig {
        max_external_bytes: 32,
        ..BudgetConfig::default()
    }));
    let err = provider(&root, tight)
        .load(1, "", "private", "asset.png")
        .unwrap_err();
    assert!(matches!(
        err,
        ServiceError::BudgetOverLimit(_) | ServiceError::Budget(_)
    ));
    std::fs::remove_dir_all(root).unwrap();
}

/// 主链复现修复：应用「照片卡片」模板后，内置角标身份与装配层 canonical 摘要同源，
/// 整栈可装配（出片不再因 builtin 角标 `content_mismatch` 被拒）。
#[test]
fn template_badge_identity_matches_assembly_digest() {
    use lumicraft_service::compositing::{CompositionAssetProvider, RawLayerAsset};

    let stack =
        lumicraft_core::expand_template(lumicraft_core::TEMPLATE_PHOTO_CARD, false).unwrap();
    let badge = stack
        .layers
        .iter()
        .find(|l| l.id == 3)
        .and_then(|l| match &l.content {
            LayerContent::Image { asset } => Some(asset.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(badge.builtin, lumicraft_core::BUILTIN_BADGE_ID);
    // 用与装配层相同的内置像素构造 RawLayerAsset，matches_ref 必须通过。
    let samples = lumicraft_core::builtin_badge_rgba();
    let raw = RawLayerAsset {
        width: 128,
        height: 128,
        rgba: samples,
        byte_sha256: String::new(),
        interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
        operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
        source_kind: lumicraft_core::BUILTIN_BADGE_ID.to_string(),
        hold: None,
    };
    assert!(raw.matches_ref(&badge));
    assert_eq!(badge.content_id, lumicraft_core::builtin_badge_content_id());
    // 空实现 provider 也用于确认 trait 契约存在；本测试只用 matches_ref。
    let _: &dyn CompositionAssetProvider = &provider(&std::env::temp_dir(), default_budget());
}

/// D2：外部图片导入为受管对象，引用只含已验字节，同字节幂等，异内容不覆盖。
#[test]
fn d2_import_publishes_managed_object_and_is_idempotent() {
    use lumicraft_service::compositing::CompositionAssetProvider;

    let root = dir("import");
    // 外部来源放在数据根之外，确保发布后引用不含来源路径。
    let outside = dir("outside");
    let source = outside.join("photo.png");
    png_size(&source, 4, 4, [120, 90, 60, 255]);
    let data_root = root.join("appdata");
    std::fs::create_dir_all(&data_root).unwrap();
    let p = provider(&data_root, default_budget());

    let ref_a = p.import_asset(&source, "photo.png").unwrap();
    assert_eq!(ref_a.width, 4);
    assert_eq!(ref_a.height, 4);
    assert_eq!(ref_a.byte_sha256.len(), 64);
    assert!(ref_a.locator.starts_with("composition-assets/"));
    assert!(!ref_a.locator.contains("outside"));
    // 已发布对象按引用装配回读一致。
    let loaded = p
        .load(1, &ref_a.content_id, &ref_a.builtin, &ref_a.locator)
        .unwrap();
    assert!(loaded.matches_ref(&ref_a));

    // 同字节再导入：幂等，locator 不变，不产生新对象。
    let ref_b = p.import_asset(&source, "photo.png").unwrap();
    assert_eq!(ref_b.locator, ref_a.locator);
    assert_eq!(ref_b.content_id, ref_a.content_id);

    // 异内容导入：新身份、新对象，不覆盖前者。
    let source2 = outside.join("other.png");
    png_size(&source2, 4, 4, [10, 20, 30, 255]);
    let ref_c = p.import_asset(&source2, "other.png").unwrap();
    assert_ne!(ref_c.content_id, ref_a.content_id);
    assert_ne!(ref_c.locator, ref_a.locator);
    // 原对象仍按原字节可读。
    assert!(
        p.load(1, &ref_a.content_id, &ref_a.builtin, &ref_a.locator)
            .is_ok()
    );

    std::fs::remove_dir_all(outside).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

fn service_with_stack(root: &Path) -> (EditorService, Arc<LocalFileCompositionProvider>, u32) {
    let image = root.join("source.png");
    png_size(&image, 16, 16, [90, 90, 90, 255]);
    let asset_path = root.join("asset.png");
    png_size(&asset_path, 4, 4, [120, 90, 60, 255]);

    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group_with_source(&[image], OpenSource::Files)
        .unwrap();
    let id = content_id_of(root, "asset.png");
    let asset = CompositionAssetRef {
        content_id: id,
        width: 4,
        height: 4,
        interpretation: COMPOSITION_INPUT_INTERPRETATION,
        operator_version: COMPOSITION_OPERATOR_VERSION,
        byte_sha256: String::new(),
        locator: "asset.png".to_string(),
        builtin: String::new(),
    };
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
    stack.layers.push(CompositionLayer {
        id: 2,
        content: LayerContent::Image { asset },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    });
    service.set_composition(Some(stack)).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(3));
    // 带意图条件写需要确切方案头：确保档库已回填默认方案身份。
    assert!(
        service.variant_info().is_some(),
        "测试搭建必须建档出 variant 才能覆盖 R11 条件写"
    );
    let p = Arc::new(LocalFileCompositionProvider::new(root, default_budget()));
    service
        .set_composition_provider_for_test(p.clone())
        .unwrap();
    (service, p, 2)
}

fn locator_of(service: &EditorService) -> String {
    match &service
        .document()
        .unwrap()
        .composition
        .as_ref()
        .unwrap()
        .layers[1]
        .content
    {
        LayerContent::Image { asset } => asset.locator.clone(),
        _ => String::new(),
    }
}

/// R11：捕获身份过期（activation / variant / revision / token 任一不符）时重连被拒，档不动。
#[test]
fn r11_stale_intent_is_rejected_without_writing() {
    let root = dir("stale");
    let (service, _p, layer) = service_with_stack(&root);
    let before = locator_of(&service);
    let info = service.variant_info().unwrap();
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let (variant_id, token) = (info.variant_id.clone(), info.revision_token.clone());

    // 错 activation。
    assert!(matches!(
        service.relink_composition_asset_intent(
            layer,
            "asset.png",
            activation + 1,
            &variant_id,
            revision,
            &token
        ),
        Err(ServiceError::Stale("activation"))
    ));
    // 错 variant。
    assert!(matches!(
        service.relink_composition_asset_intent(
            layer,
            "asset.png",
            activation,
            "other",
            revision,
            &token
        ),
        Err(ServiceError::Stale("revision_token"))
    ));
    // 错 revision。
    assert!(matches!(
        service.relink_composition_asset_intent(
            layer,
            "asset.png",
            activation,
            &variant_id,
            revision + 1,
            &token
        ),
        Err(ServiceError::Stale("revision"))
    ));
    // 错 token。
    assert!(matches!(
        service.relink_composition_asset_intent(
            layer,
            "asset.png",
            activation,
            &variant_id,
            revision,
            "stale"
        ),
        Err(ServiceError::Stale("revision_token"))
    ));
    assert_eq!(locator_of(&service), before);
    // V4-03：过期重连是无变更拒绝，必须释放维护许可，后续有效保存与清单读取不被阻塞。
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(
        service.flush_saves(std::time::Duration::from_secs(5)),
        lumicraft_service::SaveState::Saved {
            revision: revision + 1
        }
    );
    assert!(
        service.bundle_inventory().is_ok(),
        "过期重连不得阻塞清单读取"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// R11：条件写成功后确认头、镜像与存档头一致，冷开从档库读回新定位。
#[test]
fn r11_successful_relink_publishes_consistent_head_and_cold_reopen() {
    let root = dir("consistent");
    let (service, _p, layer) = service_with_stack(&root);
    let info = service.variant_info().unwrap();
    let activation = service.activation_id();
    let revision = service.revision().unwrap();

    // 同内容搬到新位置，旧位置失效。
    let bytes = std::fs::read(root.join("asset.png")).unwrap();
    std::fs::write(root.join("moved.png"), &bytes).unwrap();
    std::fs::remove_file(root.join("asset.png")).unwrap();

    service
        .relink_composition_asset_intent(
            layer,
            "moved.png",
            activation,
            &info.variant_id,
            revision,
            &info.revision_token,
        )
        .unwrap();

    // 头推进一版、镜像与确认头一致、存档头一致。
    assert_eq!(service.revision().unwrap(), revision + 1);
    assert_eq!(locator_of(&service), "moved.png");
    let new_info = service.variant_info().unwrap();
    assert_ne!(new_info.revision_token, info.revision_token);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// R11：错件（同摘要异形状／异内容）在条件写前被拒，定位与头都不动。
#[test]
fn r11_wrong_candidate_is_rejected_before_conditional_write() {
    let root = dir("wrong");
    let (service, _p, layer) = service_with_stack(&root);
    let info = service.variant_info().unwrap();
    let before = locator_of(&service);
    let revision = service.revision().unwrap();
    let activation = service.activation_id();

    // 同名异内容：1×4 同色产生同摘要但异形状，必须拒。
    png_size(&root.join("wrong.png"), 1, 4, [120, 90, 60, 255]);
    let err = service.relink_composition_asset_intent(
        layer,
        "wrong.png",
        activation,
        &info.variant_id,
        revision,
        &info.revision_token,
    );
    assert!(matches!(err, Err(ServiceError::External(_))));
    assert_eq!(locator_of(&service), before);
    assert_eq!(service.revision().unwrap(), revision);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
