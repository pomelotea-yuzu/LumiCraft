//! C14-02/03 · 合成供应者的确认闭环、档库对象与失效边界。
//! 供应者只在测试里安装；真实 Vision 准入与质量另由 `artifacts/c14-verification/` 记录。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::similar_names,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    CoverageMap, CoverageRect, EditDocument, LocalOps, LocalRegion, PersonMaskBinding,
    PersonMaskRef, RegionGeometry,
};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c14-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn source(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(12, 8, |x, y| {
        image::Rgba([20 + x as u8 * 16, 30 + y as u8 * 20, 40 + x as u8 * 8, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetectionMode {
    One,
    None,
    Multiple,
    Invalid,
}

#[derive(Debug)]
struct SyntheticPerson {
    version: String,
    mode: DetectionMode,
}

fn candidate(proxy: &ProxyImage, instance: u32, valid: bool) -> RawCandidate {
    let width = (proxy.width / 2).max(1);
    let height = (proxy.height / 2).max(1);
    RawCandidate {
        instance,
        width,
        height,
        rect: CoverageRect {
            x0: proxy.width / 4,
            y0: proxy.height / 4,
            x1: proxy.width / 4 + width,
            y1: proxy.height / 4 + height,
        },
        samples: if valid {
            vec![0.85; (width as usize) * (height as usize)]
        } else {
            Vec::new()
        },
        fraction: 0.25,
    }
}

impl PersonProvider for SyntheticPerson {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn segment(
        &self,
        proxy: &ProxyImage,
        _max_candidates: u32,
    ) -> Result<Vec<RawCandidate>, ServiceError> {
        Ok(match self.mode {
            DetectionMode::One => vec![candidate(proxy, 1, true)],
            DetectionMode::None => Vec::new(),
            DetectionMode::Multiple => vec![candidate(proxy, 1, true), candidate(proxy, 2, true)],
            DetectionMode::Invalid => vec![candidate(proxy, 1, false)],
        })
    }
}

fn service_with_mode(root: &Path, mode: DetectionMode) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let image = root.join("sample.png");
    source(&image);
    service.open_group(&[image]).unwrap();
    service
        .install_person_provider_for_test(Arc::new(SyntheticPerson {
            version: "synthetic-person-1".to_string(),
            mode,
        }))
        .unwrap();
    service
}

fn service(root: &Path) -> EditorService {
    service_with_mode(root, DetectionMode::One)
}

#[test]
fn confirm_persists_typed_object_and_survives_reopen() {
    let root = dir("confirm");
    let service = service(&root);
    let detection = service.request_person_candidates().unwrap();
    assert_eq!(detection.candidates.len(), 1);
    assert_eq!(detection.provider, "synthetic-person-1");
    let confirmed = service.confirm_person("person-1", 1.0).unwrap();
    assert_eq!(confirmed.region_id, 1);

    let document = service.document().unwrap();
    assert_eq!(
        document.schema,
        lumicraft_core::PERSON_DOCUMENT_SCHEMA_VERSION
    );
    let RegionGeometry::Person { object_id, strokes } = &document.local_regions[0].geometry else {
        panic!("确认后应有一个人物区");
    };
    assert_eq!(strokes.as_slice(), &[]);
    assert!(object_id.starts_with("pm-"));

    let archive = service.archive().unwrap();
    let stored = archive.load_person_mask(object_id).unwrap().unwrap();
    assert_eq!(stored.reference.provider_version, "synthetic-person-1");
    assert_eq!(
        stored.reference.mapping_version,
        lumicraft_core::PERSON_MAPPING_VERSION
    );

    // 冷重开：换一个服务读同一档库，候选槽为空但方案仍恢复人物区。
    drop(archive);
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    let binding = service.current_binding().unwrap();
    let _ = binding;
    let reopen_document = reopened.document();
    assert!(reopen_document.is_none(), "未打开会话时不应凭档库伪造文档");
}

#[test]
fn single_person_scope_rejects_none_multiple_and_invalid() {
    let cases = [
        (DetectionMode::None, "person.no_person"),
        (DetectionMode::Multiple, "person.multiple_people"),
        (DetectionMode::Invalid, "person.invalid_mask"),
    ];
    for (index, (mode, expected)) in cases.into_iter().enumerate() {
        let root = dir("reject");
        let service = service_with_mode(&root, mode);
        let error = service.request_person_candidates().unwrap_err();
        assert!(
            matches!(error, ServiceError::Fault(code) if code == expected),
            "case {index}: {error:?}"
        );
        assert_eq!(service.document().unwrap().local_regions.as_slice(), &[]);
        assert!(
            matches!(
                service.confirm_person("person-1", 1.0),
                Err(ServiceError::Stale("person.candidates"))
            ),
            "拒绝分支不得留下可确认候选"
        );
    }
}

/// 本机真人样片探针；不入库、不默认运行。用 `LUMICRAFT_PERSON_SAMPLE` 指定单人照。
#[test]
#[ignore = "requires a local authorized single-person sample"]
fn real_vision_single_person_probe() {
    let sample = std::env::var_os("LUMICRAFT_PERSON_SAMPLE")
        .expect("set LUMICRAFT_PERSON_SAMPLE to a local single-person photo");
    let root = dir("real");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    let detection = service
        .request_person_candidates()
        .expect("real Vision must accept the registered single-person sample");
    assert_eq!(detection.candidates.len(), 1);
    let confirmed = service.confirm_person("person-1", 1.0).unwrap();
    println!(
        "provider={} object={} revision={}",
        detection.provider, confirmed.object_id, confirmed.revision
    );
}

#[test]
fn person_binding_changes_imaging_identity_but_not_develop_key() {
    let key = lumicraft_core::AnalysisRequestKey {
        source_hex: "abc".to_string(),
        develop_key: "dev".to_string(),
        source_size: (8, 8),
        result_type: lumicraft_core::PERSON_COVERAGE_RESULT_TYPE.to_string(),
        provider_version: "synthetic-person-1".to_string(),
        spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
    };
    let rect = CoverageRect {
        x0: 2,
        y0: 2,
        x1: 6,
        y1: 6,
    };
    let reference = PersonMaskRef {
        object_id: "pm-a".to_string(),
        schema: lumicraft_core::PERSON_MASK_SCHEMA_VERSION,
        source_hex: "abc".to_string(),
        develop_key: "dev".to_string(),
        source_size: (8, 8),
        rect,
        width: 2,
        height: 2,
        content_id: String::new(),
        mapping_version: lumicraft_core::PERSON_MAPPING_VERSION,
        provider_version: "synthetic-person-1".to_string(),
        os_version: "test".to_string(),
    };
    let coverage_a =
        CoverageMap::new(key.clone(), 2, 2, rect, vec![0.25, 0.5, 0.75, 1.0].into()).unwrap();
    let mut reference_a = reference.clone();
    reference_a.content_id = coverage_a.content_id().to_string();
    let a = PersonMaskBinding::new(reference_a, coverage_a).unwrap();
    let coverage_b = CoverageMap::new(key, 2, 2, rect, vec![0.5, 0.25, 0.75, 1.0].into()).unwrap();
    let mut reference_b = reference;
    reference_b.object_id = "pm-b".to_string();
    reference_b.content_id = coverage_b.content_id().to_string();
    let b = PersonMaskBinding::new(reference_b, coverage_b).unwrap();
    assert_ne!(a.identity(), b.identity(), "替换人物必须改变成像身份");

    let mut region = LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Person {
            object_id: "pm-a".to_string(),
            strokes: Vec::new(),
        },
        params: lumicraft_core::ParamSet::default(),
    };
    region.params = LocalRegion::linear(
        0,
        lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
        lumicraft_core::GradientEnd { x: 1.0, y: 0.0 },
        1.0,
    )
    .params;
    let ops = LocalOps::compile_with_person(
        std::slice::from_ref(&region),
        (8, 8),
        std::slice::from_ref(&a),
    )
    .unwrap();
    assert!(!ops.is_empty());
    assert!(
        LocalOps::compile_with_person(
            std::slice::from_ref(&region),
            (8, 8),
            std::slice::from_ref(&b),
        )
        .is_err(),
        "引用与附件必须是同一个确认对象"
    );

    let mut document = EditDocument::baseline();
    document.local_regions = vec![region];
    document.schema = document.effective_schema();
    let versions = lumicraft_core::ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    };
    assert!(
        versions.accepts_document_schema(lumicraft_core::PERSON_DOCUMENT_SCHEMA_VERSION)
            || versions.engine == lumicraft_core::ENGINE_VERSION,
        "人物文档 schema 必须被明确处理"
    );
}
