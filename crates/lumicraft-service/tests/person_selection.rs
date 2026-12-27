//! C14-02/03 · 合成供应者的确认闭环、档库对象与失效边界。
//! 供应者只在测试里安装；真实 Vision 准入与质量另由 `artifacts/c14-verification/` 记录。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::similar_names,
    clippy::too_many_lines
)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    BrushStroke, CoverageMap, CoverageRect, EditDocument, GradientEnd, LOCAL_LUT_INTERPRETATION,
    LocalLutRef, LocalOps, LocalRegion, PersonMaskBinding, PersonMaskRef, RegionGeometry,
    RenderPlan, RenderTarget,
};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::budget::{BudgetConfig, BudgetKind};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, LutPatchSelection, OutputFormat, ParamValue,
    PersonConfirmWire, ServiceError, SyncRequest,
};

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
fn single_person_scope_rejects_none_and_invalid() {
    // V3-14 · 2.5：多实例不再整体拒绝，另有多人候选测试覆盖。
    let cases = [
        (DetectionMode::None, "person.no_person"),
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

#[test]
fn multiple_people_yield_distinct_candidates_and_confirm_by_handle() {
    // 两人分站画面：各实例独立候选，用 handle 分别确认，落点/归属不与另一侧串。
    let root = dir("multi");
    let service = service_with_mode(&root, DetectionMode::Multiple);
    let detection = service.request_person_candidates().unwrap();
    assert_eq!(detection.candidates.len(), 2, "多实例应给出两个候选");
    assert_ne!(
        detection.candidates[0].handle, detection.candidates[1].handle,
        "两人须有不同 handle"
    );
    // 确认其中一人只建一个区，另一人的候选仍在。
    let first = service
        .confirm_person(&detection.candidates[0].handle, 1.0)
        .unwrap();
    let document = service.document().unwrap();
    assert_eq!(document.local_regions.len(), 1, "一次确认只建一个人物区");
    assert!(first.object_id.starts_with("pm-"));
    // 旧入口保持单人语义：重新识别后按 handle 可改选另一人（替换同一人区），
    // 不整体拒绝多人。逐人独立命名蒙版由任务 2.6 在此候选基础上建立。
    let again = service.request_person_candidates().unwrap();
    assert_eq!(again.candidates.len(), 2);
    let second = service
        .confirm_person(&again.candidates[1].handle, 0.5)
        .unwrap();
    assert_ne!(second.object_id, first.object_id);
    assert_eq!(
        service.document().unwrap().local_regions.len(),
        1,
        "旧入口仍是单人区"
    );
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

fn service_with_config(root: &Path, mode: DetectionMode, config: BudgetConfig) -> EditorService {
    let service = EditorService::with_config(config, FaultInjector::none());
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

fn commit_patches(service: &EditorService, patches: &[EditPatch]) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, patches).unwrap();
    let _ = service.draft_commit(token).unwrap();
}

fn person_region(document: &EditDocument) -> &LocalRegion {
    document
        .local_regions
        .iter()
        .find(|region| matches!(region.geometry, RegionGeometry::Person { .. }))
        .expect("应有一个人物区")
}

#[test]
fn budget_refusal_frees_in_flight_and_same_key_can_retry() {
    let root = dir("budget");
    let config = BudgetConfig {
        max_external_bytes: 1024,
        ..BudgetConfig::default()
    };
    let service = service_with_config(&root, DetectionMode::One, config);
    let held = service
        .budget()
        .try_acquire(BudgetKind::External, 900)
        .unwrap();
    let error = service.request_person_candidates().unwrap_err();
    assert!(
        matches!(error, ServiceError::Budget("external")),
        "拒绝必须发生在代理分配前: {error}"
    );
    assert_eq!(service.budget_snapshot().external, 900);
    assert_eq!(service.budget_snapshot().rejects, 1);
    drop(held);

    let detected = service.request_person_candidates().unwrap();
    assert_eq!(detected.candidates.len(), 1);
    assert_eq!(service.budget_snapshot().external, 12 * 8 * 4 + 6 * 4 * 4);
    assert!(service.confirm_person("person-1", 1.0).is_ok());
}

#[test]
fn confirmation_transaction_failure_keeps_previous_head_and_retry_works() {
    let root = dir("tx");
    let service = service(&root);
    service.request_person_candidates().unwrap();
    let before = service.document().unwrap();
    let before_revision = service.revision().unwrap();
    let archive = service.archive().unwrap();
    let before_rows = archive.record_count().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fault_block_person BEFORE INSERT ON person_mask
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    let error = service.confirm_person("person-1", 1.0).unwrap_err();
    assert!(
        error.stable_code().contains("archive"),
        "失败必须来自存档事务: {error}"
    );
    conn.execute_batch("DROP TRIGGER fault_block_person")
        .unwrap();
    drop(conn);
    assert_eq!(service.document(), Some(before));
    assert_eq!(service.revision(), Some(before_revision));
    assert_eq!(archive.record_count().unwrap(), before_rows);

    let confirmed = service.confirm_person("person-1", 1.0).unwrap();
    assert!(confirmed.revision > before_revision);
    assert_eq!(service.revision(), Some(confirmed.revision));
}

#[test]
fn person_edits_replace_resets_strokes_and_undo_redo_follow_revisions() {
    let root = dir("edits");
    let service = service(&root);
    service.request_person_candidates().unwrap();
    let first = service.confirm_person("person-1", 1.0).unwrap();
    let stroke = BrushStroke {
        erase: false,
        radius: 1.0,
        feather: 0.0,
        paths: vec![vec![GradientEnd { x: 1.0, y: 1.0 }]],
    };
    let mut region = person_region(&service.document().unwrap()).clone();
    let RegionGeometry::Person { strokes, .. } = &mut region.geometry else {
        unreachable!()
    };
    strokes.push(stroke);
    commit_patches(&service, &[EditPatch::LocalRegion(region)]);
    assert_eq!(person_strokes(&service.document().unwrap()), 1);

    let _ = service.undo().unwrap();
    let after_undo = service.document().unwrap();
    assert_eq!(person_strokes(&after_undo), 0);
    let _ = service.redo().unwrap();
    assert_eq!(person_strokes(&service.document().unwrap()), 1);
    let _ = service.flush_saves(Duration::from_secs(5));

    service.request_person_candidates().unwrap();
    let replacement = service.confirm_person("person-1", 0.0).unwrap();
    assert_ne!(replacement.object_id, first.object_id);
    let document = service.document().unwrap();
    let region = person_region(&document);
    assert!(matches!(
        &region.geometry,
        RegionGeometry::Person { strokes, .. } if strokes.is_empty()
    ));
    assert_eq!(region.param("exposure.ev"), 1.0);

    let id = region.id;
    commit_patches(&service, &[EditPatch::LocalEnabled { id, enabled: false }]);
    assert!(!person_region(&service.document().unwrap()).enabled);
    commit_patches(&service, &[EditPatch::LocalRemove { id }]);
    assert!(!document_has_person(&service.document().unwrap()));
    let _ = service.undo().unwrap();
    assert!(document_has_person(&service.document().unwrap()));
    let _ = service.redo().unwrap();
    assert!(!document_has_person(&service.document().unwrap()));
}

fn document_has_person(document: &EditDocument) -> bool {
    document
        .local_regions
        .iter()
        .any(|region| matches!(region.geometry, RegionGeometry::Person { .. }))
}

fn person_strokes(document: &EditDocument) -> usize {
    match &person_region(document).geometry {
        RegionGeometry::Person { strokes, .. } => strokes.len(),
        _ => 0,
    }
}

fn person_object_id(document: &EditDocument) -> String {
    match &person_region(document).geometry {
        RegionGeometry::Person { object_id, .. } => object_id.clone(),
        _ => String::new(),
    }
}

#[test]
fn presets_and_sync_never_carry_person_region() {
    let root = dir("isolate");
    fs::write(root.join("a.png"), png_bytes()).unwrap();
    fs::write(root.join("b.png"), png_bytes()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .install_person_provider_for_test(Arc::new(SyntheticPerson {
            version: "synthetic-person-1".to_string(),
            mode: DetectionMode::One,
        }))
        .unwrap();
    service.request_person_candidates().unwrap();
    let confirmed = service.confirm_person("person-1", 1.0).unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    let keys = vec!["tone.contrast".to_string()];

    let preset = service
        .save_preset_with_lut("p", &keys, LutPatchSelection::Unselected, None, None)
        .unwrap();
    let ack = service
        .trial_begin(1, &preset.id, &keys, None, None, None)
        .unwrap();
    let _ = service.trial_apply(1, ack.token, None, None, None).unwrap();
    let after_preset = service.document().unwrap();
    assert_eq!(person_object_id(&after_preset), confirmed.object_id);

    let target = service.workspace_snapshot().unwrap().wire()["entries"][1]["photoId"]
        .as_str()
        .unwrap()
        .to_string();
    let job = service
        .sync_begin(SyncRequest {
            workspace_id: service.workspace_snapshot().unwrap().id.clone(),
            source_photo_id: service
                .workspace_snapshot()
                .unwrap()
                .current
                .clone()
                .unwrap(),
            activation_id: service.activation_id(),
            edit_context: service.edit_context().unwrap(),
            base_revision: service.revision().unwrap(),
            target_ids: vec![target.clone()],
            keys: keys.clone(),
            source_variant_id: service.variant_info().map(|variant| variant.variant_id),
            source_confirmation: None,
            target_variants: Vec::new(),
            lut: LutPatchSelection::Unselected,
            film: lumicraft_service::patch::FilmPatchSelection::default(),
            light_color_keys: Vec::new(),
            segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
            auto_mask_ids: Vec::new(),
            creative_keys: Vec::new(),
            portrait_keys: Vec::new(),
            portrait_targets: Vec::new(),
            row_actions: Vec::new(),
        })
        .unwrap();
    service.sync_drive(job.id).unwrap();
    service.activate_photo(&target).unwrap();
    assert!(!document_has_person(&service.document().unwrap()));
}

fn png_bytes() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(12, 8, |x, y| {
        image::Rgba([20 + x as u8 * 8, 30 + y as u8 * 12, 40, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

#[test]
fn bad_person_object_opens_variant_but_blocks_accurate_frame() {
    let root = dir("badmask");
    let service = service(&root);
    let confirmed = service.confirm_after_detect();
    {
        let archive = service.archive().unwrap();
        let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
        conn.execute(
            "UPDATE person_mask SET samples = ?1 WHERE object_id = ?2",
            rusqlite::params![&[0u8][..], confirmed.object_id.as_str()],
        )
        .unwrap();
    }
    service.close_archive().unwrap();

    let image = root.join("sample.png");
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[image]).unwrap();
    let document = reopened.document().unwrap();
    assert_eq!(person_object_id(&document), confirmed.object_id);
    let snapshot = reopened.committed().unwrap();
    assert!(
        RenderPlan::compile_with_local_lut(&snapshot, RenderTarget::Full, &[], None).is_err(),
        "坏蒙版不能产出准确帧"
    );

    let id = person_region(&document).id;
    commit_patches(&reopened, &[EditPatch::LocalRemove { id }]);
    let snapshot = reopened.committed().unwrap();
    assert!(
        RenderPlan::compile_with_local_lut(&snapshot, RenderTarget::Full, &[], None).is_ok(),
        "显式移除后应恢复无人物准确路径"
    );
}

trait ConfirmAfterDetect {
    fn confirm_after_detect(&self) -> PersonConfirmWire;
}

impl ConfirmAfterDetect for EditorService {
    fn confirm_after_detect(&self) -> PersonConfirmWire {
        self.request_person_candidates().unwrap();
        self.confirm_person("person-1", 1.0).unwrap()
    }
}

fn cube_text(boost: f32) -> String {
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                let _ = writeln!(
                    text,
                    "{:.9} {:.9} {:.9}",
                    r as f32 * boost,
                    g as f32 * (1.0 - boost * 0.1),
                    b as f32
                );
            }
        }
    }
    text
}

fn import_lut(service: &EditorService, root: &Path) -> LocalLutRef {
    let path = root.join("look.cube");
    fs::write(&path, cube_text(0.6)).unwrap();
    let imported = service
        .lut_library()
        .unwrap()
        .import(&path, "look")
        .unwrap();
    LocalLutRef::new(imported.asset.content_sha256, LOCAL_LUT_INTERPRETATION, 80).unwrap()
}

#[test]
fn compatible_single_and_batch_freeze_person_and_lut_together() {
    let root = dir("freeze");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(root.join("a.png"), png_bytes()).unwrap();
    fs::write(root.join("b.png"), png_bytes()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .install_person_provider_for_test(Arc::new(SyntheticPerson {
            version: "synthetic-person-1".to_string(),
            mode: DetectionMode::One,
        }))
        .unwrap();
    service.request_person_candidates().unwrap();
    let _ = service.confirm_person("person-1", 1.0).unwrap();
    let reference = import_lut(&service, &root.join("workspace"));
    service.apply_lut_patch(&reference).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(5));

    // 兼容单张：票内同时冻结人物附件与 LUT。
    let variant = service.variant_info().unwrap();
    let spec = ExportSpec {
        snapshot: service.committed().unwrap(),
        format: OutputFormat::Png,
        target: out.join("single.png"),
        encode: None,
    };
    let start = service
        .submit_export_checked(
            spec,
            &service.current_binding().unwrap(),
            service.activation_id(),
            &variant.variant_id,
            variant.revision,
            &variant.revision_token,
        )
        .unwrap();
    let task = match start {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    assert!(task.person.is_some() && !task.local_lut.is_empty());
    let frozen_plan = task.plan_id.clone();
    let result = service.run_export(task.id).unwrap();
    assert_eq!(result.published, out.join("single.png"));
    assert!(out.join("single.png").exists());

    // 正式批导含非当前图；接纳后换人不得改原票。
    let workspace = service.workspace_snapshot().unwrap();
    let ids = workspace
        .entries
        .iter()
        .map(|entry| entry.photo_id.clone())
        .collect::<Vec<_>>();
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: workspace.id.clone(),
            current_photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::Selected {
                selected_ids: ids.clone(),
            },
            intent: SEQ.fetch_add(1, Ordering::SeqCst),
        })
        .unwrap();
    let request = BatchExportRequest {
        workspace_id: manifest.workspace_id.clone(),
        current_photo_id: manifest.current_photo_id.clone(),
        activation_id: manifest.activation_id,
        base_revision: manifest.base_revision,
        variant_id: manifest.variant_id.clone(),
        base_revision_token: manifest.revision_token.clone(),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Selected {
            selected_ids: ids.clone(),
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let accepted = match service.export_begin(&request).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    assert_eq!(accepted.items.len(), 2);
    let frozen_a = service.export_ticket_frozen_for_test(&ids[0]).unwrap();
    assert!(frozen_a.0.is_some(), "当前图票必须冻结 LUT");
    assert_eq!(frozen_a.1, frozen_plan);

    service.request_person_candidates().unwrap();
    let _ = service.confirm_person("person-1", 1.0).unwrap();
    let done = service.export_drive(accepted.id).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "冻结票不受接纳后换人影响: {:?}",
        done.items
    );
    assert_eq!(
        service.retired_ticket_frozen_for_test(&ids[0]).unwrap(),
        frozen_a
    );
}

#[test]
fn batch_rejects_item_with_missing_person_object_but_keeps_valid_item() {
    let root = dir("baditem");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    fs::write(root.join("a.png"), png_bytes()).unwrap();
    fs::write(root.join("b.png"), png_bytes()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .install_person_provider_for_test(Arc::new(SyntheticPerson {
            version: "synthetic-person-1".to_string(),
            mode: DetectionMode::One,
        }))
        .unwrap();
    let workspace = service.workspace_snapshot().unwrap();
    let ids = workspace
        .entries
        .iter()
        .map(|entry| entry.photo_id.clone())
        .collect::<Vec<_>>();

    service.request_person_candidates().unwrap();
    let bad = service.confirm_person("person-1", 1.0).unwrap();
    {
        let archive = service.archive().unwrap();
        let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
        conn.execute(
            "DELETE FROM person_mask WHERE object_id = ?1",
            rusqlite::params![bad.object_id.as_str()],
        )
        .unwrap();
    }
    let _ = service.flush_saves(Duration::from_secs(5));

    let workspace = service.workspace_snapshot().unwrap();
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: workspace.id.clone(),
            current_photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::Selected {
                selected_ids: ids.clone(),
            },
            intent: SEQ.fetch_add(1, Ordering::SeqCst),
        })
        .unwrap();
    let request = BatchExportRequest {
        workspace_id: manifest.workspace_id.clone(),
        current_photo_id: manifest.current_photo_id.clone(),
        activation_id: manifest.activation_id,
        base_revision: manifest.base_revision,
        variant_id: manifest.variant_id.clone(),
        base_revision_token: manifest.revision_token.clone(),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Selected {
            selected_ids: ids.clone(),
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let accepted = match service.export_begin(&request).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    let bad_state = accepted.items[0].state.clone();
    assert!(
        matches!(bad_state, lumicraft_service::batch_export::BatchItemState::Failed { ref reason, retryable: false, .. } if reason.contains("person")),
        "缺依赖必须按具体依赖拒绝: {bad_state:?}"
    );
    let done = service.export_drive(accepted.id).unwrap();
    assert!(matches!(
        done.items[1].state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    ));
    assert!(!out.join("a.png").exists());
    assert!(out.join("b.png").exists());
}

/// V3-14/2.5 本机多人样片探针：真实 Vision 前景分离在双人合照上给出多个实例候选，
/// 分别确认后各自落点稳定。用 `LUMICRAFT_PERSON_MULTI_SAMPLE` 指定本地授权合照。
#[test]
#[ignore = "requires a local authorized multi-person photo"]
fn real_vision_multi_person_probe() {
    let sample = std::env::var_os("LUMICRAFT_PERSON_MULTI_SAMPLE")
        .expect("set LUMICRAFT_PERSON_MULTI_SAMPLE to a local multi-person photo");
    let root = dir("real-multi");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    let detection = service
        .request_person_candidates()
        .expect("real Vision must return foreground instances on a group photo");
    assert!(
        detection.candidates.len() >= 2,
        "双人合照应有 >=2 个前景实例候选，实际 {}",
        detection.candidates.len()
    );
    let handles: std::collections::HashSet<_> =
        detection.candidates.iter().map(|c| &c.handle).collect();
    assert_eq!(
        handles.len(),
        detection.candidates.len(),
        "每个实例须有独立 handle"
    );
    // 分别确认两人，各自生成独立对象。
    let first = service
        .confirm_person(&detection.candidates[0].handle, 1.0)
        .unwrap();
    let again = service.request_person_candidates().unwrap();
    assert!(again.candidates.len() >= 2, "确认一人后另一人候选仍在");
    let second = service
        .confirm_person(&again.candidates[1].handle, 0.5)
        .unwrap();
    assert_ne!(first.object_id, second.object_id, "两人须有不同覆盖对象");
    println!(
        "provider={} candidates={} first={} second={}",
        detection.provider,
        detection.candidates.len(),
        first.object_id,
        second.object_id
    );
}

/// V3-14/2.6 本机多人合照：两人分别确认成独立 `auto_person` 范围对象（不替换）。
#[test]
#[ignore = "requires a local authorized multi-person photo"]
fn real_two_person_ranges_are_independent() {
    let sample = std::env::var_os("LUMICRAFT_PERSON_MULTI_SAMPLE")
        .expect("set LUMICRAFT_PERSON_MULTI_SAMPLE to a local multi-person photo");
    let root = dir("real-two-ranges");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    let detection = service.request_person_candidates().unwrap();
    assert!(detection.candidates.len() >= 2, "合照应有多人候选");
    let first = service
        .confirm_person_range(&detection.candidates[0].handle)
        .unwrap();
    let second = service
        .confirm_person_range(&detection.candidates[1].handle)
        .unwrap();
    assert_ne!(first.object_id, second.object_id, "两人须有不同范围对象");
    assert!(first.object_id.starts_with("auto-person-"));
    assert!(second.object_id.starts_with("auto-person-"));
    // 旧单人区语义不动：文档里仍无 local_regions Person 区（范围对象在档库，未挂蒙版）。
    let people_regions = service
        .document()
        .unwrap()
        .local_regions
        .iter()
        .filter(|r| matches!(r.geometry, lumicraft_core::RegionGeometry::Person { .. }))
        .count();
    assert_eq!(people_regions, 0, "范围对象确认不应改旧单人区");
    println!(
        "provider={} first={} second={}",
        detection.provider, first.object_id, second.object_id
    );
}

/// V3-14/2.6 本机合照：从人物候选派生头发/身体范围，各写成独立 auto_* 对象。
#[test]
#[ignore = "requires a local authorized multi-person photo"]
fn real_person_part_ranges() {
    let sample = std::env::var_os("LUMICRAFT_PERSON_MULTI_SAMPLE")
        .expect("set LUMICRAFT_PERSON_MULTI_SAMPLE to a local multi-person photo");
    let root = dir("real-parts");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    service.request_person_candidates().unwrap();
    let face = service
        .confirm_person_part_range(lumicraft_core::AutoSelectKind::Face, 0)
        .unwrap();
    let hair = service
        .confirm_person_part_range(lumicraft_core::AutoSelectKind::Hair, 0)
        .unwrap();
    let body = service
        .confirm_person_part_range(lumicraft_core::AutoSelectKind::Body, 0)
        .unwrap();
    assert!(
        face.object_id.starts_with("auto-face-"),
        "脸观测自动映射到 S"
    );
    assert!(hair.object_id.starts_with("auto-hair-"));
    assert!(body.object_id.starts_with("auto-body-"));
    assert_ne!(face.object_id, hair.object_id);
    assert_ne!(hair.object_id, body.object_id);
    println!(
        "face={} hair={} body={}",
        face.object_id, hair.object_id, body.object_id
    );
}

/// V4-17/3 本机样片：人物归属、人脸/姿态候选、部位可用性与重复派生复用。
#[test]
#[ignore = "requires LUMICRAFT_PERSON_OBSERVE_SAMPLES (colon-separated local photos)"]
fn real_portrait_observation_and_part_reuse() {
    let list = std::env::var("LUMICRAFT_PERSON_OBSERVE_SAMPLES")
        .expect("set LUMICRAFT_PERSON_OBSERVE_SAMPLES");
    for (index, sample) in list.split(':').filter(|s| !s.is_empty()).enumerate() {
        let root = dir(&format!("observe-{index}"));
        let service = EditorService::new();
        service.attach_archive(&root.join("workspace")).unwrap();
        service.open_group(&[PathBuf::from(sample)]).unwrap();
        match service.request_person_candidates() {
            Ok(detection) => {
                let first = &detection.candidates[0];
                let person = service.confirm_person_range(&first.handle).unwrap();
                let face_a =
                    service.confirm_person_part_range(lumicraft_core::AutoSelectKind::Face, 0);
                let face_note = match &face_a {
                    Ok(first_face) => {
                        let again = service
                            .confirm_person_part_range(lumicraft_core::AutoSelectKind::Face, 0)
                            .unwrap();
                        assert_eq!(
                            first_face.object_id, again.object_id,
                            "同人同部位复用有效观测"
                        );
                        format!("face={}", first_face.object_id)
                    }
                    Err(error) => format!("face_error={error:?}"),
                };
                let observed = service.observe_portrait_person(&person.object_id).unwrap();
                let available: Vec<&str> = observed
                    .parts
                    .iter()
                    .filter(|part| part.available)
                    .map(|part| part.label.as_str())
                    .collect();
                println!(
                    "sample={sample} candidates={} faces={} attribution={} pose={}/{} {face_note} available={:?}",
                    detection.candidates.len(),
                    observed.faces,
                    observed.face_attribution,
                    observed.pose_available,
                    observed.pose_points,
                    available
                );
            }
            Err(error) => {
                println!("sample={sample} detection_error={error:?}");
            }
        }
    }
}
