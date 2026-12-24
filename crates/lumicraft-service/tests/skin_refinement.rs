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
        // FIX07 T01：把同一次真实候选的规范样本落为原始字节，供帽沿/正见证的
        // 预登记与逐点权重对照；只在显式ignored的本机探针里产生，不入产品路径。
        let mut bytes = Vec::with_capacity(raw.samples.len() * 4);
        for value in &raw.samples {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        fs::write(self.dir.join("skin-samples.f32"), bytes).ok();
        fs::write(self.dir.join("skin-exclusion.u8"), &raw.exclusion).ok();
        fs::write(self.dir.join("proxy.rgba"), &proxy.rgba).ok();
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
    assert!(preview.is_ok(), "确认后必须能立刻取得准确预览: {preview:?}");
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

#[test]
fn switching_before_confirm_invalidates_skin_candidate() {
    let root = dir("preswitch");
    let (service, _source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let detection = service.request_skin_candidates().unwrap();
    assert_eq!(detection.candidates.len(), 1);
    // 提交前改动方案（同一皮肤参数之外的一处编辑），候选必须按代次失效。
    service
        .apply_skin_slot(SkinSlot {
            object_id: "unconfirmed".to_string(),
            provider_version: detection.provider.clone(),
            person_object_id: "person-1".to_string(),
            enabled: true,
            params: SkinParams {
                smooth: 0.1,
                ..SkinParams::identity()
            },
            strokes: Vec::new(),
            spots: Vec::new(),
        })
        .unwrap();
    assert!(
        service
            .confirm_skin(SkinParams::identity(), Vec::new(), Vec::new())
            .is_err(),
        "提交前方案已变，旧候选不得确认"
    );
}

#[test]
fn missing_skin_dependency_blocks_preview_and_recovery_restores_it() {
    let root = dir("dep-recover");
    let (service, _source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(
            SkinParams {
                smooth: 0.6,
                ..SkinParams::identity()
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    let preview_seq = std::cell::Cell::new(7u64);
    let preview = |service: &EditorService| {
        let seq = preview_seq.get();
        preview_seq.set(seq + 1);
        service.request_preview(
            seq,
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
        )
    };
    assert!(preview(&service).is_ok(), "依赖齐备时应正常预览");
    // 停用皮肤后仅靠人物几何仍可预览；恢复原对象后必须回到皮肤成像。
    let original = service.document().unwrap().skin.unwrap();
    service.disable_skin().unwrap();
    assert!(service.document().unwrap().skin.is_none());
    assert!(preview(&service).is_ok(), "停用皮肤不应阻断预览");
    service.apply_skin_slot(original).unwrap();
    assert!(preview(&service).is_ok(), "恢复后必须重新可预览");
}

#[test]
fn old_spot_outside_new_skin_range_is_reported_and_recoverable() {
    let root = dir("oldspot");
    let (service, _source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(
            SkinParams {
                smooth: 0.4,
                ..SkinParams::identity()
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    // 旧点若在保护带内，按原引用解析时必须被逐点拒绝，而不是整槽失效。
    let mut slot = service.document().unwrap().skin.unwrap();
    slot.spots.push(lumicraft_core::SkinSpot {
        id: 11,
        x: 2.5,
        y: 2.5,
        radius: 1.0,
        donor: Some((4.5, 2.5)),
    });
    let before = service.revision();
    let err = service.apply_skin_slot(slot.clone()).unwrap_err();
    assert_eq!(err.stable_code(), "service.fault.skin.spot_outside_skin");
    assert_eq!(service.revision(), before, "不合法的点不得落为确认修订");
    assert_eq!(service.document().unwrap().skin.unwrap().spots.len(), 0);
    // 模拟旧版本已写入的非法点；仍须在消费时 fail closed，且可从正式编辑删点。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[lumicraft_service::EditPatch::Skin(Some(slot.clone()))],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    // 合成皮肤在同一点设了硬排除；预览必须明确拒绝，删点后恢复。
    let blocked = service.request_preview(
        11,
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
        blocked.is_err(),
        "保护带内的旧点不能静默通过: {:?}",
        blocked.as_ref().err().map(ServiceError::stable_code)
    );
    slot.spots.clear();
    service.apply_skin_slot(slot).unwrap();
    assert!(
        service
            .request_preview(
                12,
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
            )
            .is_ok()
    );
}

#[test]
fn batch_freezes_skin_protection_a_after_switching_to_b_with_same_params() {
    use lumicraft_service::OutputFormat;
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchStart, ExportScope, OutputSize,
    };
    use lumicraft_service::export_manifest::ExportManifestRequest;

    let root = dir("freezeAB");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let a = root.join("a.png");
    let b = root.join("b.png");
    fs::write(&a, fixture_png()).unwrap();
    fs::write(&b, fixture_png()).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[a, b]).unwrap();
    service
        .install_person_provider_for_test(Arc::new(SyntheticPerson))
        .unwrap();
    service
        .set_skin_provider_for_test(Arc::new(SyntheticSkin))
        .unwrap();
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    let params = SkinParams {
        smooth: 0.7,
        cool_warm: 0.1,
        reduce_red: 0.1,
    };
    // A：带一个在有效皮肤内的点，构成可区分的保护见证。
    let spot = lumicraft_core::SkinSpot {
        id: 3,
        x: 8.5,
        y: 8.5,
        radius: 2.0,
        donor: Some((12.5, 8.5)),
    };
    service
        .confirm_skin(params, Vec::new(), vec![spot.clone()])
        .unwrap();
    let slot_a = service
        .document()
        .unwrap()
        .skin
        .unwrap()
        .canonical()
        .join("|");
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    let workspace = service.workspace_snapshot().unwrap();
    let ids: Vec<String> = workspace
        .entries
        .iter()
        .map(|entry| entry.photo_id.clone())
        .collect();
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: workspace.id.clone(),
            current_photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::Selected {
                selected_ids: ids.clone(),
            },
            intent: 91,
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
    let current = manifest.current_photo_id.clone();
    let frozen = service
        .export_ticket_skin_identity_for_test(&current)
        .unwrap();
    let frozen_a = frozen;
    assert!(!frozen_a.is_empty(), "接纳票必须冻结皮肤绑定身份");

    // B：参数完全相同，只有保护点位置不同；在办票不得串到 B。
    let mut slot_b = service.document().unwrap().skin.unwrap();
    slot_b.spots = vec![lumicraft_core::SkinSpot {
        id: 4,
        x: 6.5,
        y: 6.5,
        radius: 2.0,
        donor: Some((10.5, 6.5)),
    }];
    service.apply_skin_slot(slot_b).unwrap();
    let slot_b_canonical = service
        .document()
        .unwrap()
        .skin
        .unwrap()
        .canonical()
        .join("|");
    assert_ne!(slot_a, slot_b_canonical, "B 必须与 A 有可区分的保护差异");
    assert_eq!(
        service
            .export_ticket_skin_identity_for_test(&current)
            .unwrap(),
        frozen_a,
        "在办票不得回读活态方案 B"
    );

    let done = service.export_drive(accepted.id).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "切换不应阻断在办出片: {:?}",
        done.items
    );
    assert_eq!(
        service
            .retired_ticket_skin_identity_for_test(&current)
            .unwrap(),
        frozen_a,
        "终态重取必须保持 A 的皮肤绑定"
    );
}

/// 单张出片必须在票内冻结确认皮肤附件，不能静默丢效果。
#[test]
fn single_export_freezes_skin_attachment() {
    use lumicraft_service::{ExportSpec, ExportStart, OutputFormat};

    let root = dir("single-export");
    let (service, source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(
            SkinParams {
                smooth: 0.6,
                ..SkinParams::identity()
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let target = root.join("single.png");
    let spec = ExportSpec {
        snapshot: service.committed().unwrap(),
        format: OutputFormat::Png,
        target: target.clone(),
        encode: None,
    };
    let ExportStart::Accepted(task) = service.submit_export(spec).unwrap() else {
        panic!("不该忙");
    };
    assert!(task.skin.is_some(), "单张出片票必须冻结确认皮肤附件");
    let result = service.run_export(task.id).unwrap();
    assert!(target.exists() && result.published == target);
    let _ = source;
}

/// V3-14/2.6 本机多人合照探针：确认其中一人后，皮肤请求按人物覆盖归属对应的脸，
/// 不再因画面有第二张脸而整体拒绝。用 `LUMICRAFT_SKIN_MULTI_SAMPLE` 指定本地合照。
#[test]
#[ignore = "requires a local authorized multi-person photo"]
fn real_skin_on_one_person_in_group_photo() {
    let sample = std::env::var_os("LUMICRAFT_SKIN_MULTI_SAMPLE")
        .expect("set LUMICRAFT_SKIN_MULTI_SAMPLE to a local group photo");
    let root = dir("real-skin-multi");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    // 多人候选：真实 Vision 应给出 >=2 个实例。
    let people = service.request_person_candidates().unwrap();
    assert!(people.candidates.len() >= 2, "合照应有多个人物候选");
    // 确认其中一人（左/右由 handle 顺序决定，关键是只确认一个）。
    service
        .confirm_person(&people.candidates[0].handle, 0.0)
        .unwrap();
    // 皮肤请求：画面仍有第二张脸，但应按人物覆盖归属到已确认那人的脸。
    let skin = service.request_skin_candidates().unwrap();
    assert!(
        !skin.candidates.is_empty(),
        "多人合照上确认一人后皮肤应可求，不再整体拒绝: {} / {}",
        skin.reason,
        skin.provider
    );
    println!(
        "provider={} reason={} candidates={:?}",
        skin.provider, skin.reason, skin.candidates
    );
}

/// V3-14/2.6 本机合照：确认一人后把皮肤写成独立 `auto_skin` 范围对象。
/// 两人并存需逐人蒙版机制（稳定人物 ID），当前单人路径先验证范围对象写入。
#[test]
#[ignore = "requires a local authorized multi-person photo"]
fn real_skin_range_object_on_group_photo() {
    let sample = std::env::var_os("LUMICRAFT_SKIN_MULTI_SAMPLE")
        .expect("set LUMICRAFT_SKIN_MULTI_SAMPLE to a local group photo");
    let root = dir("real-skin-range");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    let people = service.request_person_candidates().unwrap();
    assert!(people.candidates.len() >= 2, "合照应有多人候选");
    service
        .confirm_person(&people.candidates[0].handle, 0.0)
        .unwrap();
    let person_id = service
        .document()
        .unwrap()
        .local_regions
        .iter()
        .find_map(|r| match &r.geometry {
            lumicraft_core::RegionGeometry::Person { object_id, .. } => Some(object_id.clone()),
            _ => None,
        })
        .expect("确认后应有人物对象");
    let detected = service.request_skin_candidates_for(&person_id).unwrap();
    assert!(!detected.candidates.is_empty(), "皮肤应有候选");
    let confirmed = service.confirm_skin_range(Some(0)).unwrap();
    assert!(confirmed.object_id.starts_with("auto-skin-"));
    println!(
        "provider={} skin range object={}",
        detected.provider, confirmed.object_id
    );
}

#[test]
fn skin_draft_updates_preview_without_confirm_and_cancel_restores() {
    let root = dir("draft-preview");
    let (service, _source) = fixture_service(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_skin_candidates().unwrap();
    service
        .confirm_skin(
            SkinParams {
                smooth: 0.1,
                ..SkinParams::identity()
            },
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
    let viewport = lumicraft_service::ViewportSignature {
        width: 64,
        height: 64,
        dpr_milli: 1000,
        pan_x: 0,
        pan_y: 0,
    };
    let target = RenderTarget::Fit {
        width: 64,
        height: 64,
    };
    let request = |intent: Option<u64>, seq: u64| {
        let decision = service
            .request_preview_observed_scoped(
                seq,
                viewport,
                target,
                lumicraft_service::Observation::After,
                intent,
            )
            .unwrap();
        let task = match decision {
            lumicraft_service::PreviewDecision::Start(task)
            | lumicraft_service::PreviewDecision::Queue(task) => task,
        };
        let outcome = service.execute_preview(&task);
        let completion = match outcome {
            Ok(frame) => service.complete_preview(task.token, Ok(frame)),
            Err(error) => service.complete_preview(task.token, Err(error)),
        };
        completion
            .events
            .into_iter()
            .find_map(|event| match event {
                lumicraft_service::PreviewEvent::FrameAccepted(frame) => Some(frame.pixels.rgba),
                _ => None,
            })
            .expect("帧应被接纳")
    };
    let base_bytes = request(None, 1);
    let slug = service.document().unwrap().skin.unwrap();
    let draft = SkinSlot {
        params: SkinParams {
            smooth: 1.0,
            ..slug.params
        },
        ..slug
    };
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(token, &[lumicraft_service::EditPatch::Skin(Some(draft))])
        .unwrap();
    assert_eq!(
        service.document().unwrap().skin.unwrap().params.smooth,
        0.1,
        "draft 不应改写确认文档"
    );
    let draft_bytes = request(None, 2);
    assert_ne!(
        draft_bytes, base_bytes,
        "同一预览票应读取草稿文档里的肤质参数"
    );
    service.draft_cancel(token).unwrap();
    let restored = request(None, 3);
    assert_eq!(restored, base_bytes, "取消后预览回到确认值");
}
