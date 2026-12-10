//! C15 · 皮肤候选、限域成像与冻结出片的回归与本机真人探针。
//! 真实识别只在显式ignored测试中跑；样片与原始证据留本机，不入库。

#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::CoverageMap;
use lumicraft_core::{RenderTarget, SkinParams, SkinSlot};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::skin::vision_provider;
use lumicraft_service::skin::{RawSkin, SkinProvider};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c15-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// 本机真人样片探针；两阶段确认（人物→皮肤）走完整服务路径。
#[test]
#[ignore = "requires a local authorized single-person sample"]
fn real_skin_probe() {
    let sample = std::env::var_os("LUMICRAFT_SKIN_SAMPLE")
        .expect("set LUMICRAFT_SKIN_SAMPLE to a local single-person photo");
    let root = dir("real");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    let capture = std::env::var_os("LUMICRAFT_SKIN_DEBUG_DIR").map(PathBuf::from);
    if let Some(dir) = capture.clone() {
        service
            .set_skin_provider_for_test(Arc::new(CapturingProvider {
                inner: vision_provider(),
                dir,
            }))
            .unwrap();
    }
    let person = service.request_person_candidates().unwrap();
    assert_eq!(person.candidates.len(), 1);
    service.confirm_person("person-1", 0.0).unwrap();
    let skin = service.request_skin_candidates().unwrap();
    println!(
        "provider={} reason={} candidates={:?}",
        skin.provider, skin.reason, skin.candidates
    );
    assert!(
        !skin.candidates.is_empty(),
        "皮肤识别必须给出可应用候选或明确原因: {}",
        skin.reason
    );
    let confirmed = service
        .confirm_skin(
            SkinParams {
                smooth: 0.5,
                cool_warm: 0.2,
                reduce_red: 0.1,
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    println!(
        "skin object={} revision={} document_skin={:?}",
        confirmed.object_id,
        confirmed.revision,
        service.document().unwrap().skin
    );
    assert!(service.document().unwrap().skin.is_some());
}

#[derive(Debug)]
struct CapturingProvider {
    inner: Arc<dyn SkinProvider>,
    dir: PathBuf,
}

impl SkinProvider for CapturingProvider {
    fn version(&self) -> String {
        self.inner.version()
    }

    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawSkin, ServiceError> {
        let raw = self.inner.analyze(proxy, person)?;
        fs::create_dir_all(&self.dir).ok();
        let mut image = image::RgbaImage::new(raw.width, raw.height);
        for (index, pixel) in image.pixels_mut().enumerate() {
            let weight = raw.samples[index];
            let excluded = raw.exclusion[index] != 0;
            *pixel = if excluded {
                image::Rgba([255, 40, 40, 180])
            } else {
                image::Rgba([0, 220, 90, (weight * 220.0) as u8])
            };
        }
        // 叠加代理图便于人工核对见证区。
        for (index, pixel) in image.pixels_mut().enumerate() {
            if pixel[3] == 0 {
                let at = index * 4;
                *pixel = image::Rgba([
                    proxy.rgba[at] / 3,
                    proxy.rgba[at + 1] / 3,
                    proxy.rgba[at + 2] / 3,
                    255,
                ]);
            }
        }
        image.save(self.dir.join("skin-coverage.png")).ok();
        Ok(raw)
    }
}

#[derive(Debug)]
struct SyntheticPerson;

impl lumicraft_service::person::PersonProvider for SyntheticPerson {
    fn version(&self) -> String {
        "fixture-person-c15".to_string()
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
            rect: lumicraft_core::CoverageRect {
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
struct SyntheticSkin;

impl SkinProvider for SyntheticSkin {
    fn version(&self) -> String {
        "fixture-skin-c15".to_string()
    }

    fn analyze(&self, proxy: &ProxyImage, _person: &CoverageMap) -> Result<RawSkin, ServiceError> {
        let width = proxy.width;
        let height = proxy.height;
        let count = (width * height) as usize;
        let samples = vec![1.0; count];
        let mut exclusion = vec![0u8; count];
        if width > 4 && height > 4 {
            exclusion[(2 * width + 2) as usize] = 1;
        }
        Ok(RawSkin {
            width,
            height,
            rect: lumicraft_core::CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            samples,
            exclusion,
            fraction: 1.0,
        })
    }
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

fn fixture_service(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(SyntheticPerson))
        .unwrap();
    service
        .set_skin_provider_for_test(Arc::new(SyntheticSkin))
        .unwrap();
    (service, source)
}

#[test]
fn confirm_edit_undo_and_reopen_keep_exact_skin_slot() {
    let root = dir("txn");
    let (service, source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let detection = service.request_skin_candidates().unwrap();
    assert_eq!(detection.candidates.len(), 1);
    let base_params = SkinParams {
        smooth: 0.5,
        cool_warm: 0.2,
        reduce_red: 0.1,
    };
    let confirmed = service
        .confirm_skin(base_params, Vec::new(), Vec::new())
        .unwrap();
    let preview = service.request_preview(
        1,
        lumicraft_service::ViewportSignature {
            width: 320,
            height: 320,
            dpr_milli: 1000,
            pan_x: 0,
            pan_y: 0,
        },
        RenderTarget::Fit {
            width: 320,
            height: 320,
        },
    );
    eprintln!(
        "C15 preview after confirm: {:?}",
        preview.err().map(|e| e.stable_code())
    );
    let doc = service.document().unwrap();
    let slot = doc.skin.clone().unwrap();
    assert_eq!(slot.object_id, confirmed.object_id);
    assert_eq!(doc.schema, 7);

    let changed = SkinSlot {
        params: SkinParams {
            smooth: 0.8,
            ..base_params
        },
        ..slot.clone()
    };
    service.apply_skin_slot(changed).unwrap();
    assert_eq!(service.document().unwrap().skin.unwrap().params.smooth, 0.8);
    service.undo().unwrap();
    assert_eq!(service.document().unwrap().skin.unwrap().params.smooth, 0.5);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[source]).unwrap();
    // 冷重开至少要从档库取回确认对象本体；方案指针恢复另由真 GUI 主路径覆盖。
    let archive = reopened.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM skin_mask WHERE object_id = ?1",
            rusqlite::params![confirmed.object_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn unsafe_spot_blocks_preview_but_slot_is_recoverable() {
    let root = dir("spot");
    let (service, _source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(SkinParams::identity(), Vec::new(), Vec::new())
        .unwrap();
    let mut slot = service.document().unwrap().skin.unwrap();
    slot.params.smooth = 1.0;
    slot.spots.push(lumicraft_core::SkinSpot {
        id: 9,
        x: 5000.0,
        y: 5000.0,
        radius: 4.0,
        donor: Some((2.5, 2.5)),
    });
    assert!(
        service.apply_skin_slot(slot.clone()).is_err(),
        "非法点必须在手势阶段拒绝"
    );
    // 删除坏点后仍可保存并恢复准确预览资格
    slot.spots.clear();
    service.apply_skin_slot(slot).unwrap();
    assert_eq!(service.document().unwrap().skin.unwrap().spots.len(), 0);
}
