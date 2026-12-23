//! FIX07-01 · 新版后处理只作用于新候选；旧确认与旧槽按原版本解释。
#![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{CoverageMap, CoverageRect, RenderTarget, SkinParams};
use lumicraft_service::EditorService;
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::skin::{RawSkin, SkinProvider, vision_version};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("lumicraft-fix07-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[derive(Debug)]
struct OnePerson;

impl PersonProvider for OnePerson {
    fn version(&self) -> String {
        "fixture-person-fix07".to_string()
    }

    fn segment(
        &self,
        proxy: &ProxyImage,
        _max: u32,
    ) -> Result<Vec<RawCandidate>, lumicraft_service::ServiceError> {
        Ok(vec![RawCandidate {
            instance: 1,
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            fraction: 1.0,
            samples: vec![1.0; (proxy.width * proxy.height) as usize],
        }])
    }
}

#[derive(Debug)]
struct VersionedSkin(String);

impl SkinProvider for VersionedSkin {
    fn version(&self) -> String {
        self.0.clone()
    }

    fn analyze(
        &self,
        proxy: &ProxyImage,
        _person: &CoverageMap,
    ) -> Result<RawSkin, lumicraft_service::ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        let mut samples = vec![1.0; count];
        // 第二版改变非中性区域，能区分新版候选与旧 ready。
        if self.0.contains("edgescreen") {
            samples[0] = 0.5;
        }
        Ok(RawSkin {
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples,
            exclusion: vec![0; count],
            fraction: 1.0,
        })
    }
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba([120 + x as u8 * 3, 90 + y as u8 * 2, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn setup(root: &Path, version: &str) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(OnePerson))
        .unwrap();
    service
        .set_skin_provider_for_test(Arc::new(VersionedSkin(version.to_string())))
        .unwrap();
    (service, source)
}

#[test]
fn new_supplier_version_does_not_reuse_old_ready_in_same_session() {
    let old = "vision.face.rev1";
    let new = "vision.face.rev1|edgescreen.1";
    assert!(
        vision_version().contains("edgescreen.1"),
        "生产供应者必须带新版本段"
    );
    let root = dir("versions");
    let (service, _source) = setup(&root, old);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let first = service.request_skin_candidates().unwrap();
    assert!(first.provider.contains(old));
    let params = SkinParams {
        smooth: 0.6,
        cool_warm: 0.2,
        reduce_red: 0.1,
    };
    // 旧 ready 未确认，换新版后必须重新分析，不能让旧结果被新版本命中。
    service
        .set_skin_provider_for_test(Arc::new(VersionedSkin(new.to_string())))
        .unwrap();
    let second = service.request_skin_candidates().unwrap();
    assert!(second.provider.contains(new), "新候选必须带后处理版本");
    assert_ne!(second.provider, first.provider);
    service
        .confirm_skin(params, Vec::new(), Vec::new())
        .unwrap();
    let slot = service.document().unwrap().skin.clone().unwrap();
    assert!(
        slot.provider_version.contains(new),
        "确认必须消费新版候选，不能命中旧 ready"
    );
    let identity = service.variant_info().expect("首存后必须有权威方案身份");
    assert!(
        !identity.variant_id.is_empty() && !identity.revision_token.is_empty(),
        "首存后方案身份不得留空，否则出片票会被判 stale.variant"
    );
}

#[test]
fn old_confirmation_cold_opens_with_original_version() {
    let old = "vision.face.rev1";
    let new = "vision.face.rev1|edgescreen.1";
    let root = dir("cold");
    let (service, source) = setup(&root, old);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    let confirmed = service
        .confirm_skin(
            SkinParams {
                smooth: 0.6,
                cool_warm: 0.2,
                reduce_red: 0.1,
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    let slot = service.document().unwrap().skin.clone().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();

    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(std::slice::from_ref(&source)).unwrap();
    reopened
        .install_person_provider_for_test(Arc::new(OnePerson))
        .unwrap();
    reopened
        .set_skin_provider_for_test(Arc::new(VersionedSkin(new.to_string())))
        .unwrap();
    let archive = reopened.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    let stored_version: String = conn
        .query_row(
            "SELECT provider_version FROM skin_mask WHERE object_id = ?1",
            rusqlite::params![confirmed.object_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_version, slot.provider_version, "旧槽不得被新版改写");
    assert!(stored_version.contains(old));
    let preview = reopened.request_preview(
        1,
        lumicraft_service::ViewportSignature {
            width: 64,
            height: 64,
            dpr_milli: 1000,
            pan_x: 0,
            pan_y: 0,
        },
        RenderTarget::Fit {
            width: 64,
            height: 64,
        },
    );
    assert!(
        preview.is_ok(),
        "旧确认对象必须在新版下冷开准确成像: {preview:?}"
    );
}

#[test]
fn batch_export_accepts_absent_variant_identity_from_first_save() {
    use lumicraft_service::OutputFormat;
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchStart, ExportScope, ExportVariantChoice, OutputSize,
    };

    let root = dir("empty-identity");
    let (service, _source) = setup(&root, "vision.face.rev1|edgescreen.1");
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(SkinParams::identity(), Vec::new(), Vec::new())
        .unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let workspace = service.workspace_snapshot().unwrap();
    let current = workspace.current.clone().unwrap();
    let request = BatchExportRequest {
        workspace_id: workspace.id.clone(),
        current_photo_id: current.clone(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap(),
        // 开图时前端只有空方案身份：等同未提供，由服务权威状态补齐。
        variant_id: Some(String::new()),
        base_revision_token: Some(String::new()),
        current_confirmation: None,
        target_variants: vec![ExportVariantChoice {
            photo_id: current,
            variant_id: Some(String::new()),
            revision_token: Some(String::new()),
        }],
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out,
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let accepted = match service.export_begin(&request).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不该忙"),
    };
    let done = service.export_drive(accepted.id).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "空身份票应按权威状态发布: {:?}",
        done.items
    );
}
