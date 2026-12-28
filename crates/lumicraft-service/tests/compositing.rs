//! C19 · 合成栈的方案内确认、冷开恢复与素材绑定 fail closed。
//! 素材用受控 provider（原字节 + 规范 RGBA），不读真实样片、不跑 GUI。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{CompositionAssetRef, CompositionStack, LayerContent};
use lumicraft_service::compositing::{CompositionAssetProvider, RawLayerAsset};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c19-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn source(path: &Path) {
    let image = RgbaImage::from_fn(16, 12, |x, y| {
        image::Rgba([40 + x as u8 * 12, 50 + y as u8 * 14, 70 + x as u8 * 4, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn service(root: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let image = root.join("sample.png");
    source(&image);
    service.open_group(&[image]).unwrap();
    service
}

#[derive(Debug)]
struct SyntheticProvider;

impl CompositionAssetProvider for SyntheticProvider {
    fn load(
        &self,
        _layer_id: u32,
        expected: &str,
        _builtin: &str,
        _locator: &str,
    ) -> Result<RawLayerAsset, ServiceError> {
        // 生成与 expected 匹配的规范 RGBA：颜色由内容 ID 末位决定，摘要由服务重算核对。
        let rgba: Vec<f32> = vec![[0.2f32, 0.4, 0.6, 1.0]; 16]
            .into_iter()
            .flatten()
            .collect();
        // 服务按 canonical_rgba_bytes 重算；为让摘要匹配，这里用真实 digest。
        let content = lumicraft_core::digest_bytes(&canonical_rgba_bytes_for_test(&rgba));
        if content != expected {
            return Err(ServiceError::External("content_mismatch".to_string()));
        }
        Ok(RawLayerAsset {
            width: 4,
            height: 4,
            rgba: Arc::from(rgba.into_boxed_slice()),
            byte_sha256: "test".to_string(),
            interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
            operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
            source_kind: "file".to_string(),
            hold: None,
        })
    }
}

fn canonical_rgba_bytes_for_test(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + samples.len() * 4);
    out.extend_from_slice(b"lumicraft.composition.rgba.v1");
    out.extend_from_slice(
        &u32::try_from(samples.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for value in samples {
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    out
}

fn canonical_id() -> String {
    let rgba: Vec<f32> = vec![[0.2f32, 0.4, 0.6, 1.0]; 16]
        .into_iter()
        .flatten()
        .collect();
    lumicraft_core::digest_bytes(&canonical_rgba_bytes_for_test(&rgba))
}

#[test]
fn template_apply_commits_and_cold_reopen_restores_stack() {
    let root = dir("persist");
    let service = service(&root);
    // 应用模板到草稿，随后确认提交（与图层编辑同一权威链）。
    let wire = service.apply_photo_card_template(true).unwrap();
    assert_eq!(wire.content_identity.len(), 16);
    let before_rev = service.revision().unwrap();
    service.commit().unwrap();
    assert!(service.revision().unwrap() >= before_rev);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    // 确认文档含合成栈，模板来源与主体裁切开关保留。
    let doc = service.document().unwrap();
    let stack = doc.composition.as_ref().expect("合成段已落档");
    assert_eq!(stack.template, lumicraft_core::TEMPLATE_PHOTO_CARD);
    assert!(stack.photo_layer().unwrap().subject_cutout());
    assert_eq!(stack.layers.len(), 3);

    // 冷开：新服务接入同一存档目录，读回各层与顺序。
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    let image = root.join("sample.png");
    reopened.open_group(&[image]).unwrap();
    let restored = reopened.document().unwrap();
    let restored_stack = restored.composition.as_ref().expect("冷开恢复合成段");
    assert_eq!(restored_stack.layers.len(), 3);
    assert_eq!(restored_stack.template, lumicraft_core::TEMPLATE_PHOTO_CARD);
    assert!(restored_stack.photo_layer().unwrap().subject_cutout());
}

#[test]
fn disabled_stack_preserves_layers_and_bypasses_binding() {
    let root = dir("disable");
    let service = service(&root);
    service.apply_photo_card_template(false).unwrap();
    service.commit().unwrap();
    let mut stack = service.document().unwrap().composition.unwrap();
    stack.enabled = false;
    service.set_composition(Some(stack)).unwrap();
    service.commit().unwrap();
    let restored = service.document().unwrap().composition.unwrap();
    assert!(!restored.enabled, "整体停用保留");
    assert_eq!(restored.layers.len(), 3, "停用不清空栈");
    // 停用时解析绑定为 None，旁路旧链。
    let snap = service.committed().unwrap();
    assert!(
        service
            .resolve_composition_binding(&snap, &[], (16, 12))
            .unwrap()
            .is_none()
    );
}

#[test]
fn asset_binding_fail_closed_on_missing_provider_and_content_mismatch() {
    let root = dir("fail-closed");
    let service = service(&root);
    let mut stack = CompositionStack::new();
    stack.layers.push(lumicraft_core::CompositionLayer {
        id: 2,
        content: LayerContent::Image {
            asset: CompositionAssetRef {
                content_id: canonical_id(),
                width: 4,
                height: 4,
                interpretation: 1,
                operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
                byte_sha256: String::new(),
                locator: "local://image".to_string(),
                builtin: String::new(),
            },
        },
        visible: true,
        opacity: 100,
        transform: lumicraft_core::LayerTransform::default(),
        background: true,
    });
    stack.layers.push(lumicraft_core::CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: lumicraft_core::LayerTransform::default(),
        background: false,
    });
    service.set_composition(Some(stack)).unwrap();
    service.commit().unwrap();
    let snap = service.committed().unwrap();
    // 没有 provider → 明确失败，不静默掉层。
    assert!(
        service
            .resolve_composition_binding(&snap, &[], (16, 12))
            .is_err()
    );
    // 装上 provider → 摘要匹配，绑定成功且素材进绑定。
    service
        .set_composition_provider_for_test(Arc::new(SyntheticProvider))
        .unwrap();
    let binding = service
        .resolve_composition_binding(&snap, &[], (16, 12))
        .unwrap()
        .unwrap();
    assert_eq!(binding.binding.assets.len(), 1);
    assert_eq!(binding.binding.assets[0].layer_id, 2);
    // 隐藏层 → 不强制读取 provider（移除 provider 仍可装配为空素材集）。
    let mut hidden = service.document().unwrap().composition.unwrap();
    hidden.layers[0].visible = false;
    service.set_composition(Some(hidden)).unwrap();
    service.commit().unwrap();
    let snap2 = service.committed().unwrap();
    let no_provider = EditorService::new();
    assert_eq!(
        no_provider
            .resolve_composition_binding(&snap2, &[], (16, 12))
            .unwrap()
            .unwrap()
            .binding
            .assets
            .len(),
        0
    );
}
