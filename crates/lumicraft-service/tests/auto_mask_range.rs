//! V3-14 · 2.3：把现有天空／主体推理接入命名蒙版的自动组成区。
//!
//! 复用 auto 候选槽，把确认覆盖写成 `range_object`（自动种类），挂到
//! `ComponentGeometry::Automatic`，经正常提交落库；冷重开后范围对象仍可解析与求值，
//! 文档派生 schema v19 / engine 0.20.0。乱序／切图回执不能误写。合成 provider，无需真机。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::assert_is_empty,
    clippy::implicit_clone,
    clippy::semicolon_if_nothing_returned
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    AUTO_SELECT_DOCUMENT_SCHEMA_VERSION, AUTO_SELECT_ENGINE_VERSION, AutoRegionKind,
    AutoSelectKind, BlendOp, ComponentGeometry, CoverageRect, EdgeAdjust, ManualMask,
    ManualMaskSegment, MaskComponent, ParamSet,
};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lc-v314-amr-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn source(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(16, 12, |x, y| {
        image::Rgba([40 + x as u8 * 12, 50 + y as u8 * 14, 70 + x as u8 * 4, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticAuto {
    version: String,
    subject_value: f32,
}

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let width = (proxy.width / 2).max(2);
        let height = (proxy.height / 2).max(2);
        let value = if kind == AutoRegionKind::Subject {
            self.subject_value
        } else {
            0.1
        };
        Ok(RawAuto {
            kind,
            width,
            height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            fraction: value,
            samples: vec![value; (width * height) as usize],
        })
    }
}

fn service(root: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let image = root.join("sample.png");
    source(&image);
    service.open_group(&[image]).unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto {
            version: "synthetic-auto-1".into(),
            subject_value: 0.9,
        }))
        .unwrap();
    service
}

fn service_with_subject(root: &Path, subject_value: f32) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let image = root.join("sample.png");
    source(&image);
    service.open_group(&[image]).unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto {
            version: "synthetic-auto-1".into(),
            subject_value,
        }))
        .unwrap();
    service
}

fn automatic_segment(
    object_id: &str,
    prefix: &str,
    selection: AutoSelectKind,
) -> ManualMaskSegment {
    let component = MaskComponent {
        id: 2,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Automatic {
            object_id: object_id.to_string(),
            develop_prefix: prefix.to_string(),
            selection,
            person_id: String::new(),
            rule: "auto-v1".to_string(),
            rule_version: lumicraft_core::AUTO_REGION_RULE_VERSION,
        },
    };
    ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "天空".to_string(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }])
}

#[test]
fn sky_candidate_confirmed_into_automatic_component_survives_reopen() {
    let root = dir("sky-reopen");
    let (object_id, imaging_id) = {
        let service = service(&root);
        let detected = service
            .request_auto_candidates(AutoRegionKind::Sky)
            .unwrap();
        assert_eq!(detected.candidates.len(), 1);
        let seen = detected.candidates[0].candidate_id.clone();
        let revision_before = service.revision().unwrap();

        // 确认成自动选区覆盖对象（新路径，不改文档）。
        let confirmed = service
            .confirm_auto_range_candidate(AutoSelectKind::Sky, Some(&seen))
            .unwrap();
        assert!(confirmed.object_id.starts_with("auto-range-"));
        // content_id 是新种类重建的摘要（与候选 key 不同），只要求非空且与读回一致。
        assert!(!confirmed.content_id.is_empty());
        assert_eq!(
            service.revision().unwrap(),
            revision_before,
            "确认对象不改文档修订"
        );

        // 调用方把引用挂到 Automatic 组件并提交。
        service
            .set_manual_masks(Some(automatic_segment(
                &confirmed.object_id,
                &confirmed.develop_prefix,
                AutoSelectKind::Sky,
            )))
            .unwrap();
        let snap = service.commit().unwrap();
        let document = service.document().unwrap();
        assert_eq!(document.schema, AUTO_SELECT_DOCUMENT_SCHEMA_VERSION);
        let versions = document_schema_versions(&service, &document);
        assert_eq!(versions, AUTO_SELECT_ENGINE_VERSION);
        let result = (confirmed.object_id, snap.imaging_id().to_string());
        service.close_archive().unwrap();
        result
    };

    // 冷重开：范围对象仍在、自动组成区引用保持、成像身份一致。
    {
        let service = service(&root);
        let document = service.document().unwrap();
        assert_eq!(document.schema, AUTO_SELECT_DOCUMENT_SCHEMA_VERSION);
        let geometry = &document.manual_masks.as_ref().unwrap().masks[0].components[0].geometry;
        match geometry {
            ComponentGeometry::Automatic { object_id: id, .. } => {
                assert_eq!(id, &object_id, "重开后自动覆盖引用保持")
            }
            other => panic!("应为自动组成区，实际 {other:?}"),
        }
        let snap = service.commit().unwrap();
        assert_eq!(snap.imaging_id(), imaging_id, "冷重开成像身份一致");
    }
}

fn document_schema_versions(
    service: &EditorService,
    document: &lumicraft_core::EditDocument,
) -> String {
    let _ = service;
    let base = lumicraft_core::ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: None,
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.to_string(),
    };
    base.for_document(document).engine
}

#[test]
fn recompute_previews_final_inverted_coverage_without_saving() {
    let root = dir("recompute-comparison");
    let service = service(&root);
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let first = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    let mut original = automatic_segment(
        &first.object_id,
        &first.develop_prefix,
        AutoSelectKind::Subject,
    );
    original.masks[0].inverted = true;
    service.set_manual_masks(Some(original)).unwrap();
    service.commit().unwrap();
    let revision = service.revision().unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto {
            version: "synthetic-auto-2".into(),
            subject_value: 0.55,
        }))
        .unwrap();
    let detected = service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let seen = &detected.candidates[0].candidate_id;
    let mut proposed = service.document().unwrap().manual_masks.unwrap();
    if let ComponentGeometry::Automatic { object_id, .. } =
        &mut proposed.masks[0].components[0].geometry
    {
        "preview-auto-range".clone_into(object_id);
    }
    let comparison = service
        .preview_auto_mask_composition(
            AutoSelectKind::Subject,
            seen,
            proposed.masks[0].clone(),
            service.activation_id(),
            revision,
        )
        .unwrap();
    assert_eq!(service.revision(), Some(revision));
    assert_eq!(
        comparison.before.rgba,
        service.mask_overlay("gray", Some(0)).unwrap().rgba
    );
    assert_ne!(comparison.before.rgba, comparison.after.rgba);
    let adopted = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, Some(seen))
        .unwrap();
    if let ComponentGeometry::Automatic {
        object_id,
        develop_prefix,
        ..
    } = &mut proposed.masks[0].components[0].geometry
    {
        *object_id = adopted.object_id;
        *develop_prefix = adopted.develop_prefix;
    }
    service.set_manual_masks(Some(proposed)).unwrap();
    service.commit().unwrap();
    assert_eq!(
        comparison.after.rgba,
        service.mask_overlay("gray", Some(0)).unwrap().rgba
    );
}

#[test]
fn stale_seen_candidate_cannot_be_confirmed() {
    let root = dir("stale-seen");
    let service = service(&root);
    service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    let err = service
        .confirm_auto_range_candidate(AutoSelectKind::Sky, Some("wrong-seen"))
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Stale(_)),
        "所见不符须拒绝: {err:?}"
    );
}

#[test]
fn background_confirm_is_soft_complement_of_subject() {
    let root = dir("background");
    let service = service(&root);
    // 合成 provider 对主体给出 0.9 → 背景应为 0.1（软补集），不是全图 1.0。
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let confirm = service
        .confirm_auto_range_candidate(AutoSelectKind::Background, None)
        .unwrap();
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&confirm.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.reference.kind,
        lumicraft_core::RangeKind::Auto(AutoSelectKind::Background)
    );
    assert!(
        stored.samples.iter().all(|&v| (v - 0.1).abs() < 1e-6),
        "背景应是主体的软补集 0.1，实际 {:?}",
        &stored.samples[..stored.samples.len().min(4)]
    );
    assert!(
        stored.samples.iter().all(|&v| (0.0..=1.0).contains(&v)),
        "背景权重须在 [0,1]"
    );
}

#[test]
fn near_empty_subject_cannot_become_full_background() {
    let root = dir("bg-guard");
    let service = service_with_subject(&root, 0.05);
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let err = service
        .confirm_auto_range_candidate(AutoSelectKind::Background, None)
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Fault("auto_range.no_subject")),
        "主体几乎为空时不能得到整张背景: {err:?}"
    );
}

#[test]
fn cancel_invalidates_candidate_and_late_seen_cannot_confirm() {
    let root = dir("cancel");
    let service = service(&root);
    let detected = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    let seen = detected.candidates[0].candidate_id.clone();
    assert!(
        service.cancel_auto_analysis().unwrap(),
        "取消前应有候选被清"
    );
    assert!(
        !service.cancel_auto_analysis().unwrap(),
        "重复取消无候选可清"
    );
    // 取消后旧的所见候选不能再确认（代次已推进）。
    let err = service
        .confirm_auto_range_candidate(AutoSelectKind::Sky, Some(&seen))
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Stale(_)),
        "取消后确认须拒绝: {err:?}"
    );
    // 取消后可重新识别，得到新候选。
    let again = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    assert_ne!(again.candidates[0].candidate_id, seen, "重识别须给新候选");
}

#[test]
fn develop_change_invalidates_seen_candidate_before_confirm() {
    let root = dir("develop-change");
    let service = service(&root);
    let seen = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap()
        .candidates[0]
        .candidate_id
        .clone();
    // 改显影输入并提交：请求键绑定已确认 develop_key，提交后代次推进，旧所见候选不能确认。
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.75))
        .unwrap();
    service.commit().unwrap();
    let err = service
        .confirm_auto_range_candidate(AutoSelectKind::Sky, Some(&seen))
        .unwrap_err();
    assert!(
        matches!(err, ServiceError::Stale(_)),
        "换版本后旧候选须拒绝: {err:?}"
    );
}

#[test]
fn subject_and_sky_confirm_into_distinct_range_objects() {
    let root = dir("two-kinds");
    let service = service(&root);
    let mut ids = Vec::new();
    for (old, new) in [
        (AutoRegionKind::Subject, AutoSelectKind::Subject),
        (AutoRegionKind::Sky, AutoSelectKind::Sky),
    ] {
        service.request_auto_candidates(old).unwrap();
        let confirmed = service.confirm_auto_range_candidate(new, None).unwrap();
        ids.push(confirmed.object_id);
    }
    assert_ne!(ids[0], ids[1], "主体与天空应生成不同对象");
    service.close_archive().unwrap();
    drop(service);
    // 两种种类都能从档库读回（auto_* kind 解析）。
    let archive = lumicraft_service::archive::Archive::open(&root.join("workspace")).unwrap();
    for id in ids {
        assert!(archive.load_range_object(&id).unwrap().is_some());
    }
}
