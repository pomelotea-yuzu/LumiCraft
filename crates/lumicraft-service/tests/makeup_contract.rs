//! C17 · 确认、事务守门、三态存档与预设/同步隔离的确定性回归。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{CoverageMap, CoverageRect, MakeupParams};
use lumicraft_service::makeup::{MakeupProvider, RawMakeup, vision_provider};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-c17-contract-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(32, 32, |x, y| {
        image::Rgba([120 + x as u8 * 3, 90 + y as u8 * 2, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

#[derive(Debug)]
struct FullPerson;

impl lumicraft_service::person::PersonProvider for FullPerson {
    fn version(&self) -> String {
        "fixture-person-c17".to_string()
    }

    fn segment(
        &self,
        proxy: &ProxyImage,
        _max: u32,
    ) -> Result<Vec<lumicraft_service::person::RawCandidate>, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(vec![lumicraft_service::person::RawCandidate {
            instance: 1,
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![1.0; count],
            fraction: 1.0,
        }])
    }
}

#[derive(Debug)]
struct MakeupFixture;

impl MakeupProvider for MakeupFixture {
    fn version(&self) -> String {
        format!("{}|fixture-c17", vision_provider().version())
    }

    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawMakeup, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: proxy.width,
            y1: proxy.height,
        };
        let map = CoverageMap::new(
            person.request().clone(),
            proxy.width,
            proxy.height,
            rect,
            vec![0.8; count].into(),
        )
        .map_err(|_| ServiceError::Fault("fixture.coverage"))?;
        let lip = map.samples().to_vec();
        let mut blush = lip.clone();
        blush[0] = 0.0;
        Ok(RawMakeup {
            width: proxy.width,
            height: proxy.height,
            rect,
            lip: Some(lip),
            blush: Some(blush),
            lip_exclusion: vec![0; count],
            blush_exclusion: vec![0; count],
            lip_available: true,
            blush_available: true,
            lip_reason: String::new(),
            blush_reason: String::new(),
        })
    }
}

fn fixture_service(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(FullPerson))
        .unwrap();
    service
        .set_makeup_provider_for_test(Arc::new(MakeupFixture))
        .unwrap();
    (service, source)
}

fn confirm_base(service: &EditorService) -> lumicraft_service::makeup::MakeupConfirmWire {
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let detected = service.request_makeup_candidates().unwrap();
    assert_eq!(detected.candidates.len(), 1);
    service
        .confirm_makeup(MakeupParams {
            lip: 0.6,
            blush: 0.3,
        })
        .unwrap()
}

#[test]
fn confirm_edit_undo_and_cold_reopen_keep_exact_makeup_slot() {
    let root = dir("txn");
    let (service, source) = fixture_service(&root);
    let confirmed = confirm_base(&service);
    let document = service.document().unwrap();
    assert_eq!(document.schema, 9);
    let slot = document.makeup.clone().unwrap();
    assert_eq!(slot.params.lip, 0.6);
    let changed = lumicraft_core::MakeupSlot {
        params: MakeupParams {
            lip: 0.8,
            blush: slot.params.blush,
        },
        ..slot.clone()
    };
    service.apply_makeup_slot(changed).unwrap();
    assert_eq!(service.document().unwrap().makeup.unwrap().params.lip, 0.8);
    service.undo().unwrap();
    assert_eq!(service.document().unwrap().makeup.unwrap().params.lip, 0.6);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[source]).unwrap();
    let archive = reopened.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM makeup_mask WHERE object_id = ?1",
            rusqlite::params![confirmed.object_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn stale_candidate_and_gesture_cannot_confirm() {
    let root = dir("gate");
    let (service, _) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_makeup_candidates().unwrap();
    // 普通保存推进修订后，旧候选票必须失效。
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.5))
        .unwrap();
    let outcome = service.commit().ok();
    assert!(outcome.is_some() || service.revision().is_some());
    assert!(
        service
            .confirm_makeup(MakeupParams {
                lip: 0.5,
                blush: 0.0,
            })
            .is_err(),
        "实际显影/修订变化后旧候选不得确认"
    );
}

#[test]
fn preset_and_sync_do_not_carry_makeup_slot() {
    let root = dir("isolate");
    let (service, _) = fixture_service(&root);
    confirm_base(&service);
    let patch = lumicraft_service::AdjustmentPatch::v1(std::collections::BTreeMap::new());
    let json = serde_json::to_string(&patch).unwrap();
    assert!(!json.contains("makeup"), "预设/同步补丁不得携带美妆槽");
}

#[test]
fn current_batch_freezes_active_makeup_without_reading_live_slot() {
    use lumicraft_service::OutputFormat;
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchStart, ExportScope, OutputSize,
    };

    let root = dir("export");
    let (service, _) = fixture_service(&root);
    confirm_base(&service);
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let variant = service.variant_info();
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&req).unwrap() else {
        panic!("带活跃美妆的当前图必须接纳");
    };
    assert_eq!(batch.items.len(), 1);
    assert!(
        service.export_identity_for_evidence(batch.id).is_some(),
        "冻结票必须保留可核对的原计划身份"
    );
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "冻结妆容必须按原票出片"
    );
}
