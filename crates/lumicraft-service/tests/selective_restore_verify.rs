//! V4-22/任务 5 · 逐项核验与重连：原片离线/同名错件/缺字体/旧包缺摘要/仅前景覆盖失效。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{
    AutoRegionKind, Caption, CaptionStyle, EditDocument, ForegroundContent, FrameBorder,
    FrameFraming, FrameTransform, LOCAL_LUT_INTERPRETATION, LayoutDocument, LayoutMaskRef,
    LayoutNode, LayoutNodeKind, LocalLutRef, LocalRegion, ParamSet, PhotoBinding, RegionGeometry,
};
use lumicraft_service::backup::selective::{
    DependencyAvailability, DependencyKind, SelectiveReconnect, SelectiveVerification,
    SelectiveVerifyReq,
};
use lumicraft_service::{EditorService, ParamValue, SaveState};
use rusqlite::{Connection, params};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-verify-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let img = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn cube_text() -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    for r in 0..2u8 {
        for g in 0..2u8 {
            for b in 0..2u8 {
                let _ = writeln!(
                    out,
                    "{:.4} {:.4} {:.4}",
                    f32::from(r) * 0.5 + 0.1,
                    f32::from(g) * 0.4 + 0.2,
                    f32::from(b) * 0.3 + 0.15
                );
            }
        }
    }
    out
}

fn write_probe(dir: &Path, name: &str, always_fallback: bool) -> PathBuf {
    let path = dir.join(name);
    let used = if always_fallback {
        "used=\"Helvetica\"".to_string()
    } else {
        "used=\"$family\"".to_string()
    };
    let script = format!(
        "#!/bin/sh\nfamily=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    --family) shift; family=\"$1\";;\n  esac\n  shift\ndone\n{used}\nprintf '{{\"text\":\"x\",\"size\":32,\"maxWidth\":400,\"primaryFont\":\"%s\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{{\"glyphs\":[{{\"index\":1,\"x\":0,\"y\":0,\"font\":\"%s\"}}]}}]}}' \"$used\" \"$used\"\n"
    );
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn flush_saved(service: &EditorService) -> u64 {
    match service.flush_saves(Duration::from_secs(15)) {
        SaveState::Saved { revision } => revision,
        other => panic!("保存未落定: {other:?}"),
    }
}

struct Fixture {
    dir: PathBuf,
    service: EditorService,
    shot: PathBuf,
    shot_bytes: Vec<u8>,
    shot_sha: String,
    other_sha: String,
    lut_sha: String,
    layout_id: String,
    font_family: String,
}

impl Fixture {
    fn new(tag: &str, font_family: &str, foreground: bool, omit_auto_mask: bool) -> Self {
        let dir = workdir(tag);
        let data_root = dir.join("data");
        let workspace = data_root.join("workspace");
        let service = EditorService::new();
        service.boot_and_attach(&data_root).unwrap();

        let shot = dir.join("photo.png");
        let shot_bytes = png(24, 16, [40, 60, 80]);
        fs::write(&shot, &shot_bytes).unwrap();
        let shot_sha = lumicraft_service::backup::file_sha256_from_bytes(&shot_bytes);
        service.open(&shot).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(0.5))
            .unwrap();
        service.commit().unwrap();
        flush_saved(&service);
        let old_binding = service.layout_freeze_current_source().unwrap();

        let lut_path = dir.join("look.cube");
        fs::write(&lut_path, cube_text()).unwrap();
        let imported = service
            .lut_library()
            .unwrap()
            .import(&lut_path, "核验LUT")
            .unwrap();
        let lut_ref = LocalLutRef::new(
            imported.asset.content_sha256.clone(),
            LOCAL_LUT_INTERPRETATION,
            80,
        )
        .unwrap();
        service.apply_lut_patch(&lut_ref).unwrap();
        flush_saved(&service);
        let current_binding = service.layout_freeze_current_source().unwrap();
        if foreground {
            inject_auto_region(&workspace, &shot_sha, &current_binding, omit_auto_mask).unwrap();
        }

        let other = dir.join("other.png");
        let other_bytes = png(24, 16, [10, 20, 30]);
        fs::write(&other, &other_bytes).unwrap();
        let other_sha = lumicraft_service::backup::file_sha256_from_bytes(&other_bytes);
        service.open(&other).unwrap();
        service
            .set_param("exposure.ev", ParamValue::F32(-0.5))
            .unwrap();
        service.commit().unwrap();
        flush_saved(&service);

        let created = service.layout_create_blank(320, 180, "核验作品").unwrap();
        let mut doc = LayoutDocument::blank(320, 180);
        let mut children = vec![
            frame_node(10, "当前修法框", current_binding.clone(), true),
            frame_node(12, "题签来源隐藏框", old_binding.clone(), false),
            node(
                13,
                "题签",
                LayoutNodeKind::Caption(Caption {
                    source_frame_id: 12,
                    fields: Caption::default_fields(),
                    style: CaptionStyle {
                        font_family: font_family.to_string(),
                        ..CaptionStyle::default()
                    },
                    missing: lumicraft_core::CaptionMissingPolicy::Omit,
                }),
                true,
            ),
        ];
        if foreground {
            children.push(node(
                14,
                "跨格前景",
                LayoutNodeKind::Foreground(ForegroundContent {
                    source_frame_id: 10,
                    binding: Some(current_binding),
                    mask: LayoutMaskRef {
                        object_id: "auto-subject-1".to_string(),
                        content_id: "fgmask-content-1".to_string(),
                        enabled: true,
                        inset: 0,
                        feather: 0,
                    },
                    framing: FrameFraming::default(),
                    inner_pad_permille: 0,
                    shadow: None,
                }),
                true,
            ));
        }
        doc.root.children = children;
        doc.validate().unwrap();
        service
            .layout_commit_step(&created.asset_id, 1, "核验作品", &doc, "")
            .unwrap();

        Self {
            dir,
            service,
            shot,
            shot_bytes,
            shot_sha,
            other_sha,
            lut_sha: imported.asset.content_sha256.clone(),
            layout_id: created.asset_id,
            font_family: font_family.to_string(),
        }
    }

    fn publish(&self, name: &str, include_originals: bool) -> PathBuf {
        let bundle = self.dir.join("exports").join(name);
        fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        self.service
            .bundle_publish(&bundle, include_originals, &BTreeMap::new())
            .unwrap();
        bundle
    }

    fn open(&self, bundle: &Path) -> String {
        self.service
            .selective_restore_open(bundle, "bundle")
            .unwrap()
            .candidate_id
    }

    fn items(&self, candidate_id: &str) -> ItemIds {
        let page = self
            .service
            .selective_restore_catalog(Some(candidate_id), "", 0, 50)
            .unwrap();
        let photo_shot = page
            .items
            .iter()
            .find(|item| item.item_kind == "photo" && item.source_name == "photo.png")
            .unwrap()
            .item_id
            .clone();
        let photo_other = page
            .items
            .iter()
            .find(|item| item.item_kind == "photo" && item.source_name == "other.png")
            .unwrap()
            .item_id
            .clone();
        let layout = page
            .items
            .iter()
            .find(|item| item.item_kind == "layout")
            .unwrap()
            .item_id
            .clone();
        assert_eq!(layout, format!("layout:{}", self.layout_id));
        ItemIds {
            photo_shot,
            photo_other,
            layout,
        }
    }

    fn finish(self) {
        self.service.selective_restore_close(None);
        self.service.close_archive().unwrap();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct ItemIds {
    photo_shot: String,
    photo_other: String,
    layout: String,
}

fn node(node_id: u64, name: &str, kind: LayoutNodeKind, visible: bool) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind,
        transform: FrameTransform::default(),
        visible,
        locked: false,
        children: Vec::new(),
    }
}

fn frame_node(id: u64, name: &str, binding: PhotoBinding, visible: bool) -> LayoutNode {
    node(
        id,
        name,
        LayoutNodeKind::Frame {
            framing: FrameFraming::default(),
            border: FrameBorder::default(),
            binding: Some(binding),
            mask: None,
        },
        visible,
    )
}

fn inject_auto_region(
    workspace: &Path,
    shot_sha: &str,
    binding: &PhotoBinding,
    omit_auto_mask: bool,
) -> Result<(), rusqlite::Error> {
    let db = workspace.join("lumicraft.edits.sqlite3");
    let conn = Connection::open(&db)?;
    let text: String = conn.query_row(
        "SELECT document FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
        params![shot_sha],
        |row| row.get(0),
    )?;
    let mut document: EditDocument = serde_json::from_str(&text).unwrap();
    document.local_regions.push(LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Auto {
            auto_kind: AutoRegionKind::Subject,
            object_id: "auto-subject-1".to_string(),
            inverted: false,
            strokes: Vec::new(),
        },
        params: ParamSet::new(),
    });
    document.schema = document.effective_schema();
    let updated = serde_json::to_string(&document).unwrap();
    let versions_text: String = conn.query_row(
        "SELECT image_versions FROM photo_edit WHERE source_sha256 = ?1 COLLATE NOCASE",
        params![shot_sha],
        |row| row.get(0),
    )?;
    let mut versions: serde_json::Value = serde_json::from_str(&versions_text).unwrap();
    versions["engine"] =
        serde_json::Value::String(lumicraft_core::AUTO_MASK_ENGINE_VERSION.to_string());
    let updated_versions = serde_json::to_string(&versions).unwrap();
    conn.execute(
        "UPDATE photo_edit SET document = ?1, document_schema = ?2, image_versions = ?3
          WHERE source_sha256 = ?4 COLLATE NOCASE",
        params![
            updated,
            i64::from(document.schema),
            updated_versions,
            shot_sha
        ],
    )?;
    conn.execute(
        "UPDATE layout_confirmed_document SET document = ?1, document_schema = ?2
          WHERE content_id = ?3 COLLATE NOCASE AND variant_id = ?4 AND revision = ?5",
        params![
            updated,
            i64::from(document.schema),
            binding.content_id,
            binding.variant_id,
            i64::try_from(binding.revision).unwrap()
        ],
    )?;
    if !omit_auto_mask {
        let rect = serde_json::to_string(&lumicraft_core::CoverageRect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        })
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO auto_mask
             (object_id, kind, schema, source_hex, develop_key, source_w, source_h, rect,
              width, height, content_id, mapping_version, result_version, provider_version,
              os_version, samples, created_at)
             VALUES ('auto-subject-1', 'subject', 1, ?1, 'dev-1', 2, 2, ?2,
                     2, 2, 'fgmask-content-1', 1, 1, 'prov-1', 'os-1', ?3, 0)",
            params![shot_sha, rect, vec![0_u8; 16]],
        )?;
    }
    Ok(())
}

fn verify(
    service: &EditorService,
    candidate_id: &str,
    selected: &[&str],
    reconnects: Vec<SelectiveReconnect>,
) -> SelectiveVerification {
    service
        .selective_restore_verify(&SelectiveVerifyReq {
            candidate_id: Some(candidate_id.to_string()),
            selected_item_ids: selected.iter().map(|id| (*id).to_string()).collect(),
            reconnects,
        })
        .unwrap()
}

fn dependency<'a>(
    result: &'a SelectiveVerification,
    kind: DependencyKind,
    identity: &str,
) -> &'a lumicraft_service::backup::selective::ResolvedDependency {
    result
        .dependencies
        .iter()
        .find(|dep| dep.kind == kind && dep.identity == identity)
        .unwrap_or_else(|| panic!("missing dependency {kind:?} {identity}"))
}

fn item<'a>(
    result: &'a SelectiveVerification,
    item_id: &str,
) -> &'a lumicraft_service::backup::selective::ItemVerificationStatus {
    result
        .items
        .iter()
        .find(|item| item.item_id == item_id)
        .unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[test]
fn offline_original_reconnect_and_removing_blocked_items_keep_rest_recoverable() {
    let fx = Fixture::new("offline", "Text Sans", false, false);
    let bundle = fx.publish("bundle-offline", false);
    let ok_probe = write_probe(&fx.dir, "probe-ok.sh", false);
    fx.service.set_coretext_binary(Some(ok_probe));

    fs::remove_file(&fx.shot).unwrap();
    let candidate_id = fx.open(&bundle);
    let items = fx.items(&candidate_id);

    let first = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout, &items.photo_other],
        Vec::new(),
    );
    assert_eq!(first.ready_item_ids, vec![items.photo_other.clone()]);
    assert!(first.blocked_item_ids.contains(&items.photo_shot));
    assert!(first.blocked_item_ids.contains(&items.layout));
    assert_eq!(item(&first, &items.photo_other).blockers.len(), 0);
    let offline = item(&first, &items.photo_shot);
    assert!(offline.blockers.iter().any(|blocker| {
        blocker.code == "original_offline"
            && blocker.dependency_kind == Some(DependencyKind::Original)
            && blocker.identity.as_deref() == Some(fx.shot_sha.as_str())
            && blocker.component == "photo"
            && blocker.verification_scope.as_deref() == Some("file_sha256")
    }));
    let layout_offline = item(&first, &items.layout);
    assert!(layout_offline.blockers.iter().any(|blocker| {
        blocker.code == "original_offline"
            && blocker.identity.as_deref() == Some(fx.shot_sha.as_str())
    }));
    assert!(
        layout_offline
            .blockers
            .iter()
            .all(|blocker| blocker.dependency_kind != Some(DependencyKind::Font))
    );
    let shot_original = dependency(&first, DependencyKind::Original, &fx.shot_sha);
    assert_eq!(
        shot_original.availability,
        DependencyAvailability::NeedsReconnect
    );
    assert_eq!(shot_original.reason.as_deref(), Some("original_offline"));
    assert_eq!(
        shot_original.verification_basis.as_deref(),
        Some("file_sha256")
    );
    // 其它照片的原片仍按原位置核验可用。
    let other_original = dependency(&first, DependencyKind::Original, &fx.other_sha);
    assert_eq!(
        other_original.availability,
        DependencyAvailability::Verified
    );
    assert_eq!(
        other_original.verification_basis.as_deref(),
        Some("file_sha256")
    );
    assert!(other_original.verified_path.is_some());

    // 移除受阻项后其余项目可继续。
    let only_other = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_other],
        Vec::new(),
    );
    assert_eq!(only_other.ready_item_ids, vec![items.photo_other.clone()]);
    assert_eq!(only_other.blocked_item_ids.len(), 0);

    // 重连选中同名错件：仍受阻，原因变为内容不匹配。
    let wrong = fx.dir.join("wrong/photo.png");
    fs::create_dir_all(wrong.parent().unwrap()).unwrap();
    fs::write(&wrong, png(24, 16, [1, 2, 3])).unwrap();
    let wrong_result = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot],
        vec![SelectiveReconnect {
            kind: DependencyKind::Original,
            identity: fx.shot_sha.clone(),
            path: Some(wrong.to_string_lossy().to_string()),
        }],
    );
    assert_eq!(wrong_result.ready_item_ids.len(), 0);
    let wrong_blockers = item(&wrong_result, &items.photo_shot);
    assert!(
        wrong_blockers
            .blockers
            .iter()
            .any(|blocker| blocker.code == "original_mismatch")
    );
    let wrong_dep = dependency(&wrong_result, DependencyKind::Original, &fx.shot_sha);
    assert_eq!(
        wrong_dep.availability,
        DependencyAvailability::NeedsReconnect
    );
    assert_eq!(wrong_dep.reason.as_deref(), Some("original_mismatch"));

    // 重连正确文件：核验通过并按补件结果刷新，所有所选项目恢复可继续。
    let good = fx.dir.join("restored/good/photo.png");
    fs::create_dir_all(good.parent().unwrap()).unwrap();
    fs::write(&good, &fx.shot_bytes).unwrap();
    let good_result = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout, &items.photo_other],
        vec![SelectiveReconnect {
            kind: DependencyKind::Original,
            identity: fx.shot_sha.clone(),
            path: Some(good.to_string_lossy().to_string()),
        }],
    );
    assert_eq!(good_result.ready_item_ids.len(), 3);
    assert_eq!(good_result.blocked_item_ids.len(), 0);
    let good_dep = dependency(&good_result, DependencyKind::Original, &fx.shot_sha);
    assert_eq!(good_dep.availability, DependencyAvailability::Verified);
    assert_eq!(
        good_dep.verification_basis.as_deref(),
        Some("reconnect_sha256")
    );
    assert_eq!(
        good_dep.verified_path.as_deref(),
        Some(fs::canonicalize(&good).unwrap().to_string_lossy().as_ref())
    );
    let layout_good = item(&good_result, &items.layout);
    assert_eq!(layout_good.blockers.len(), 0);
    let font = dependency(&good_result, DependencyKind::Font, &fx.font_family);
    assert_eq!(font.availability, DependencyAvailability::Verified);
    assert_eq!(
        font.verification_basis.as_deref(),
        Some("font_family_probe")
    );
    fx.finish();
}

#[test]
fn missing_font_blocks_only_affected_layout_and_install_refreshes_verification() {
    let fx = Fixture::new("font", "Missing Serif", false, false);
    let bundle = fx.publish("bundle-font", true);
    let candidate_id = fx.open(&bundle);
    let items = fx.items(&candidate_id);

    // 探针不可用：必要字体只能标待核验，不冒充已核验。
    fx.service
        .set_coretext_binary(Some(fx.dir.join("no-such-probe")));
    let unverifiable = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(unverifiable.ready_item_ids, vec![items.photo_shot.clone()]);
    assert_eq!(unverifiable.blocked_item_ids, vec![items.layout.clone()]);
    let font_unverifiable = item(&unverifiable, &items.layout);
    assert!(font_unverifiable.blockers.iter().any(|blocker| {
        blocker.code == "font_unverifiable"
            && blocker.dependency_kind == Some(DependencyKind::Font)
            && blocker.availability == Some(DependencyAvailability::PendingVerification)
            && blocker.verification_scope.as_deref() == Some("font_probe_unavailable")
    }));

    // 本机没有请求字体：按已保存字体族与样式范围核对，只阻塞使用该字体的作品。
    let fallback_probe = write_probe(&fx.dir, "probe-fallback.sh", true);
    fx.service.set_coretext_binary(Some(fallback_probe));
    let missing = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(missing.ready_item_ids, vec![items.photo_shot.clone()]);
    assert_eq!(missing.blocked_item_ids, vec![items.layout.clone()]);
    let layout_missing = item(&missing, &items.layout);
    assert!(layout_missing.blockers.iter().any(|blocker| {
        blocker.code == "font_missing"
            && blocker.dependency_kind == Some(DependencyKind::Font)
            && blocker.identity.as_deref() == Some("Missing Serif")
            && blocker.component == "caption:13"
            && blocker.role.as_deref() == Some("caption_font")
            && blocker.verification_scope.as_deref() == Some("font_family_probe")
    }));
    assert!(
        layout_missing
            .blockers
            .iter()
            .all(|blocker| blocker.dependency_kind == Some(DependencyKind::Font))
    );
    let font_dep = dependency(&missing, DependencyKind::Font, "Missing Serif");
    assert_eq!(
        font_dep.availability,
        DependencyAvailability::NeedsReconnect
    );
    assert_eq!(font_dep.reason.as_deref(), Some("font_missing"));
    // 照片项不带该字体，保持可恢复。
    assert_eq!(item(&missing, &items.photo_shot).blockers.len(), 0);

    // 安装/补回字体后再次核验：依赖刷新为已核验，作品可继续。
    let ok_probe = write_probe(&fx.dir, "probe-ok.sh", false);
    fx.service.set_coretext_binary(Some(ok_probe));
    let fixed = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(fixed.ready_item_ids.len(), 2);
    assert_eq!(fixed.blocked_item_ids.len(), 0);
    let fixed_font = dependency(&fixed, DependencyKind::Font, "Missing Serif");
    assert_eq!(fixed_font.availability, DependencyAvailability::Verified);
    assert_eq!(
        fixed_font.verification_basis.as_deref(),
        Some("font_family_probe")
    );
    fx.finish();
}

#[test]
fn old_bundle_without_payload_digest_recomputes_identity_and_blocks_tampering() {
    let fx = Fixture::new("oldbundle", "Text Sans", false, false);
    let source_bundle = fx.publish("bundle-new", false);
    let old_bundle = fx.dir.join("exports/bundle-old");
    copy_dir(&source_bundle, &old_bundle);
    // 模拟旧包：载荷条目缺有效摘要（sha 为空），仅保留路径与长度。
    let manifest_path = old_bundle.join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let payload = manifest["payload"].as_array_mut().unwrap();
    let lut_entry = payload
        .iter_mut()
        .find(|entry| {
            entry["path"]
                .as_str()
                .is_some_and(|path| path.starts_with("payload/lut-"))
        })
        .unwrap();
    let lut_payload_path = old_bundle.join(lut_entry["path"].as_str().unwrap());
    lut_entry["sha256"] = serde_json::Value::String(String::new());
    fs::write(&manifest_path, serde_json::to_string(&manifest).unwrap()).unwrap();

    let ok_probe = write_probe(&fx.dir, "probe-ok.sh", false);
    fx.service.set_coretext_binary(Some(ok_probe));
    let candidate_id = fx.open(&old_bundle);
    let items = fx.items(&candidate_id);

    // 旧包虽缺清单摘要，但内容身份仍可重算核对：标明验证依据为 computed_sha256。
    let verified = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(verified.ready_item_ids.len(), 2);
    assert_eq!(verified.blocked_item_ids.len(), 0);
    let lut = dependency(&verified, DependencyKind::Lut, &fx.lut_sha);
    assert_eq!(lut.availability, DependencyAvailability::Verified);
    assert_eq!(lut.verification_basis.as_deref(), Some("computed_sha256"));
    assert!(lut.required);

    // 旧包载荷字节被改（仍同长度）：内容身份核对失败，依赖必要该载荷的项阻塞。
    let original_payload = fs::read(&lut_payload_path).unwrap();
    let mut corrupted = original_payload.clone();
    corrupted[0] ^= 0xff;
    fs::write(&lut_payload_path, &corrupted).unwrap();
    let tampered = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(tampered.ready_item_ids.len(), 0);
    assert!(tampered.blocked_item_ids.contains(&items.photo_shot));
    assert!(tampered.blocked_item_ids.contains(&items.layout));
    let tampered_dep = dependency(&tampered, DependencyKind::Lut, &fx.lut_sha);
    assert_eq!(tampered_dep.availability, DependencyAvailability::Damaged);
    assert_eq!(tampered_dep.reason.as_deref(), Some("payload_changed"));
    let photo_blockers = item(&tampered, &items.photo_shot);
    assert!(photo_blockers.blockers.iter().any(|blocker| {
        blocker.code == "payload_changed"
            && blocker.dependency_kind == Some(DependencyKind::Lut)
            && blocker.identity.as_deref() == Some(fx.lut_sha.as_str())
            && blocker.component == "photo"
            && blocker.verification_scope.as_deref() == Some("content_identity")
    }));

    // 补回正确载荷后刷新核验恢复可恢复。
    fs::write(&lut_payload_path, &original_payload).unwrap();
    let restored = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(restored.ready_item_ids.len(), 2);
    assert_eq!(restored.blocked_item_ids.len(), 0);
    let restored_lut = dependency(&restored, DependencyKind::Lut, &fx.lut_sha);
    assert_eq!(restored_lut.availability, DependencyAvailability::Verified);
    assert_eq!(
        restored_lut.verification_basis.as_deref(),
        Some("computed_sha256")
    );
    fx.finish();
}

#[test]
fn only_foreground_coverage_failure_blocks_layout_and_keeps_photo_recoverable() {
    let fx = Fixture::new("foreground", "Text Sans", true, true);
    let bundle = fx.publish("bundle-foreground", true);
    let ok_probe = write_probe(&fx.dir, "probe-ok.sh", false);
    fx.service.set_coretext_binary(Some(ok_probe));
    let candidate_id = fx.open(&bundle);
    let items = fx.items(&candidate_id);

    let result = verify(
        &fx.service,
        &candidate_id,
        &[&items.photo_shot, &items.layout],
        Vec::new(),
    );
    assert_eq!(result.ready_item_ids, vec![items.photo_shot.clone()]);
    assert_eq!(result.blocked_item_ids, vec![items.layout.clone()]);
    let layout = item(&result, &items.layout);
    assert!(layout.blockers.iter().any(|blocker| {
        blocker.code == "foreground_mask_missing"
            && blocker.dependency_kind == Some(DependencyKind::AutoMask)
            && blocker.identity.as_deref() == Some("auto-subject-1")
            && blocker.availability == Some(DependencyAvailability::Damaged)
            && blocker.verification_scope.as_deref() == Some("sqlite_object")
            && blocker.component == "foreground:14"
            && blocker.role.as_deref() == Some("foreground_mask")
    }));
    let mask = dependency(&result, DependencyKind::AutoMask, "auto-subject-1");
    assert_eq!(mask.availability, DependencyAvailability::Damaged);
    assert_eq!(mask.reason.as_deref(), Some("foreground_mask_missing"));

    // 照片自身只把该对象当作重新启用才会使用的可选依赖：保留缺件提示但不阻塞。
    let photo = item(&result, &items.photo_shot);
    assert_eq!(photo.blockers.len(), 0);
    assert!(photo.warnings.iter().any(|warning| {
        warning.code == "foreground_mask_missing"
            && warning.dependency_kind == Some(DependencyKind::AutoMask)
            && !warning.required
    }));

    // 只选照片仍可继续；只选作品仍受阻；移除受阻项后不受影响。
    let photo_only = verify(&fx.service, &candidate_id, &[&items.photo_shot], Vec::new());
    assert_eq!(photo_only.ready_item_ids, vec![items.photo_shot.clone()]);
    assert_eq!(photo_only.blocked_item_ids.len(), 0);
    let layout_only = verify(&fx.service, &candidate_id, &[&items.layout], Vec::new());
    assert_eq!(layout_only.ready_item_ids.len(), 0);
    assert_eq!(layout_only.blocked_item_ids, vec![items.layout.clone()]);
    fx.finish();
}
