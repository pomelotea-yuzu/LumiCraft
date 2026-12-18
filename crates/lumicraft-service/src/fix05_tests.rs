//! FIX05 · 定向验证：清单准入、严格查档、冻结截止点与原子安装。
//! 复用两图／两方案夹具，不重跑历史发布／重试矩阵；相位握手只在测试构建存在。

use std::io::Cursor;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};

use super::*;
use crate::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, ExportVariantChoice, OutputSize,
};
use crate::export_manifest::{ExportManifestRequest, digest_bounded};
use crate::export_probe::{ExportProbe, ExportProbePoint};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-fix05-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let raw = RgbaImage::from_fn(24, 24, |_, _| image::Rgba([r, g, b, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

struct Fixture {
    service: Arc<EditorService>,
    dir: PathBuf,
    current: String,
    other: String,
    variant_a: String,
    token_a: String,
    variant_b: String,
}

fn variant_request(service: &EditorService) -> VariantRequest {
    let group = service.workspace_snapshot().unwrap();
    VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.clone().unwrap(),
        activation_id: service.activation_id(),
        variant_id: service.variant_info().map(|v| v.variant_id),
        name: None,
        abandon: false,
        target_variant_id: None,
    }
}

fn set_ev(service: &EditorService, value: f32) {
    service
        .set_param("exposure.ev", ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));
}

fn fixture(tag: &str) -> Fixture {
    let dir = temp_dir(tag);
    std::fs::write(dir.join("a.png"), png(200, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(30, 200, 40)).unwrap();
    let service = Arc::new(EditorService::new());
    service.attach_archive(&dir.join("workspace")).unwrap();
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png")])
        .unwrap();
    let entries = service.workspace_snapshot().unwrap().wire()["entries"].clone();
    let other = entries[1]["photoId"].as_str().unwrap().to_string();

    service.activate_photo(&other).unwrap();
    set_ev(&service, 0.8);
    let mut save_a = variant_request(&service);
    save_a.name = Some("A 高曝光".into());
    let created_a = service.variant_save_as(save_a).unwrap();
    set_ev(&service, -0.8);
    let mut save_b = variant_request(&service);
    save_b.variant_id = Some(created_a.variant.variant_id.clone());
    save_b.name = Some("B 低曝光".into());
    let created_b = service.variant_save_as(save_b).unwrap();
    set_ev(&service, -0.8);
    let mut back = variant_request(&service);
    back.variant_id = Some(created_b.variant.variant_id.clone());
    back.target_variant_id = Some(created_a.variant.variant_id.clone());
    service.variant_switch(back).unwrap();
    let _ = service.flush_saves(Duration::from_secs(2));

    // A/B 数字修订相同，只有完整身份与像素可区分。
    let conn = rusqlite::Connection::open(dir.join("workspace/lumicraft.edits.sqlite3")).unwrap();
    conn.execute(
        "UPDATE photo_edit SET revision = 7 WHERE variant_id IN (?1, ?2)",
        rusqlite::params![created_a.variant.variant_id, created_b.variant.variant_id],
    )
    .unwrap();
    let token_a: String = conn
        .query_row(
            "SELECT revision_token FROM photo_edit WHERE variant_id = ?1",
            rusqlite::params![created_a.variant.variant_id],
            |row| row.get(0),
        )
        .unwrap();
    drop(conn);
    service
        .open_group(&[dir.join("a.png"), dir.join("b.png")])
        .unwrap();
    let final_entries = service.workspace_snapshot().unwrap().wire()["entries"].clone();
    let find = |name: &str| {
        final_entries
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"].as_str() == Some(name))
            .unwrap()["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let current = find("a.png");
    let other = find("b.png");

    Fixture {
        service,
        dir,
        current,
        other,
        variant_a: created_a.variant.variant_id,
        token_a,
        variant_b: created_b.variant.variant_id,
    }
}

impl Fixture {
    fn manifest_request(&self, intent: u64, ids: Vec<String>) -> ExportManifestRequest {
        let group = self.service.workspace_snapshot().unwrap();
        ExportManifestRequest {
            workspace_id: group.id,
            current_photo_id: self.current.clone(),
            activation_id: self.service.activation_id(),
            scope: ExportScope::Selected { selected_ids: ids },
            intent,
        }
    }

    fn request(&self, manifest_id: u64, ids: Vec<String>, out: &Path) -> BatchExportRequest {
        let group = self.service.workspace_snapshot().unwrap();
        let (variant_id, token) = {
            let state = lock(&self.service.state).unwrap();
            (
                state.variant.as_ref().map(|v| v.variant_id.clone()),
                state.variant.as_ref().map(|v| v.revision_token.clone()),
            )
        };
        BatchExportRequest {
            workspace_id: group.id,
            current_photo_id: self.current.clone(),
            activation_id: self.service.activation_id(),
            base_revision: self.service.revision().unwrap_or(0),
            variant_id,
            base_revision_token: token,
            current_confirmation: None,
            target_variants: ids
                .iter()
                .map(|photo_id| ExportVariantChoice {
                    photo_id: photo_id.clone(),
                    variant_id: None,
                    revision_token: None,
                })
                .collect(),
            scope: ExportScope::Selected { selected_ids: ids },
            format: OutputFormat::Png,
            size: OutputSize::Original,
            target_dir: out.to_path_buf(),
            target_file: None,
            manifest_id: Some(manifest_id),
            naming: None,
            privacy: None,
        }
    }

    /// 不换甲会话，只改乙的存档当前指针；模拟面板确认后切方案。
    fn switch_other_to_b(&self) {
        let archive = self.service.archive_handle().unwrap();
        let (canonical, sha) = digest_bounded(
            &self.dir.join("b.png"),
            self.service.budget().config().max_source_bytes,
            &|| true,
        )
        .unwrap();
        let binding = SourceBinding::new(canonical, sha);
        archive
            .switch_variant(&binding, &self.variant_b, SourceKind::Ordinary, (24, 24))
            .unwrap();
    }
}

fn out_dir(f: &Fixture, tag: &str) -> PathBuf {
    let out = f.dir.join(tag);
    std::fs::create_dir_all(&out).unwrap();
    out
}

fn png_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
        .collect()
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    reason = "测试夹具的平均亮度只需比较量级"
)]
fn mean_luma(path: &Path) -> f64 {
    let image = image::open(path).unwrap().to_rgba8();
    let sum: u64 = image
        .pixels()
        .map(|pixel| u64::from(pixel[0]) + u64::from(pixel[1]) + u64::from(pixel[2]))
        .sum();
    sum as f64 / (image.width() * image.height() * 3) as f64
}

#[test]
fn fix05_01_manifest_gates_legacy_scope_and_cancelled_submissions() {
    let f = fixture("gate");
    let out = out_dir(&f, "out");
    let mut req = f.request(0, vec![f.other.clone()], &out);
    req.manifest_id = None;
    assert_eq!(
        f.service.export_begin(&req).unwrap_err().stable_code(),
        "service.stale.manifest.none"
    );
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(1, vec![f.other.clone()]))
        .unwrap();
    let row = manifest.row(&f.other).unwrap();
    assert_eq!(row.kind, "archiveConfirmed");
    assert_eq!(row.variant_id.as_deref(), Some(f.variant_a.as_str()));
    assert_eq!(row.revision_token.as_deref(), Some(f.token_a.as_str()));
    assert_eq!(row.revision, 7);

    let mut wrong_scope = f.request(manifest.manifest_id, vec![f.current.clone()], &out);
    wrong_scope.manifest_id = Some(manifest.manifest_id);
    assert_eq!(
        f.service
            .export_begin(&wrong_scope)
            .unwrap_err()
            .stable_code(),
        "service.stale.manifest.scope"
    );
    let mut wrong_current = f.request(manifest.manifest_id, vec![f.other.clone()], &out);
    wrong_current.current_photo_id = f.other.clone();
    assert_eq!(
        f.service
            .export_begin(&wrong_current)
            .unwrap_err()
            .stable_code(),
        "service.stale.manifest.header"
    );

    f.service.cancel_export_manifest(1);
    assert_eq!(
        f.service
            .export_begin(&f.request(manifest.manifest_id, vec![f.other.clone()], &out))
            .unwrap_err()
            .stable_code(),
        "service.stale.manifest.none"
    );
    assert_eq!(png_files(&out).len(), 0, "失效清单不得出片");
}

#[test]
fn fix05_02_snapshot_before_change_rejects_only_the_stale_item() {
    let f = fixture("before-change");
    let out = out_dir(&f, "out");
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(1, vec![f.current.clone(), f.other.clone()]))
        .unwrap();
    f.switch_other_to_b();
    let BatchStart::Accepted(batch) = f
        .service
        .export_begin(&f.request(
            manifest.manifest_id,
            vec![f.current.clone(), f.other.clone()],
            &out,
        ))
        .unwrap()
    else {
        panic!("有效项应照常接纳");
    };
    let stale = batch
        .items
        .iter()
        .find(|item| item.photo_id == f.other)
        .unwrap();
    let BatchItemState::Failed {
        reason, retryable, ..
    } = &stale.state
    else {
        panic!("乙必须在读快照前失配: {:?}", stale.state);
    };
    assert_eq!(reason, "variant.stale");
    assert!(!retryable);
    let done = f.service.export_drive(batch.id).unwrap();
    assert_eq!(done.items.len(), 2);
    assert_eq!(png_files(&out).len(), 1, "只有甲出片");
}

#[test]
fn fix05_03_frozen_after_change_still_exports_original_variant() {
    let f = fixture("after-change");
    let reference_out = out_dir(&f, "reference");
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(1, vec![f.other.clone()]))
        .unwrap();
    let BatchStart::Accepted(reference) = f
        .service
        .export_begin(&f.request(manifest.manifest_id, vec![f.other.clone()], &reference_out))
        .unwrap()
    else {
        panic!("A 票应被接纳");
    };
    f.service.export_drive(reference.id).unwrap();
    let reference_file = png_files(&reference_out)[0].clone();

    let out = out_dir(&f, "out");
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(2, vec![f.other.clone()]))
        .unwrap();
    let BatchStart::Accepted(batch) = f
        .service
        .export_begin(&f.request(manifest.manifest_id, vec![f.other.clone()], &out))
        .unwrap()
    else {
        panic!("原票应被接纳");
    };
    // 读快照已建立但批位未装：此时切乙不得进入原票。
    f.switch_other_to_b();
    let done = f.service.export_drive(batch.id).unwrap();
    assert!(
        matches!(done.items[0].state, BatchItemState::Published { .. }),
        "原票仍应发布: {:?}",
        done.items[0].state
    );
    let files = png_files(&out);
    assert_eq!(files.len(), 1);
    let delta = (mean_luma(&files[0]) - mean_luma(&reference_file)).abs();
    assert!(delta < 1.0, "读回应与 A 参考一致，差 {delta:.2}");
}

#[test]
fn fix05_03_final_context_loss_rejects_the_whole_batch() {
    let f = fixture("final-context");
    let out = out_dir(&f, "out");
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(1, vec![f.other.clone()]))
        .unwrap();
    let probe = Arc::new(ExportProbe::new([
        ExportProbePoint::ManifestFrozenBeforeInstall,
    ]));
    let _ = f.service.install_export_probe_for_test(Arc::clone(&probe));
    let runner = {
        let service = Arc::clone(&f.service);
        let req = f.request(manifest.manifest_id, vec![f.other.clone()], &out);
        thread::spawn(move || service.export_begin(&req))
    };
    assert!(
        probe.await_arrival(ExportProbePoint::ManifestFrozenBeforeInstall),
        "必须停在冻结后、安装前"
    );
    set_ev(&f.service, 0.5);
    let duplicate =
        f.service
            .export_begin(&f.request(manifest.manifest_id, vec![f.other.clone()], &out));
    assert_eq!(
        duplicate.unwrap_err().stable_code(),
        "service.stale.manifest.verifying"
    );
    probe.release(ExportProbePoint::ManifestFrozenBeforeInstall);
    let result = runner.join().unwrap();
    assert_eq!(
        result.unwrap_err().stable_code(),
        "service.stale.manifest.context"
    );
    assert_eq!(png_files(&out).len(), 0);
}

#[test]
fn fix05_02_changed_source_rejects_only_its_item() {
    let f = fixture("source-change");
    let out = out_dir(&f, "out");
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(1, vec![f.current.clone(), f.other.clone()]))
        .unwrap();
    // 只换乙的内容，甲保持原样；清单中两项都展示过。
    std::fs::write(f.dir.join("b.png"), png(90, 90, 90)).unwrap();
    let BatchStart::Accepted(batch) = f
        .service
        .export_begin(&f.request(
            manifest.manifest_id,
            vec![f.current.clone(), f.other.clone()],
            &out,
        ))
        .unwrap()
    else {
        panic!("有效项应照常接纳");
    };
    let failed = batch
        .items
        .iter()
        .find(|item| item.photo_id == f.other)
        .unwrap();
    assert!(
        matches!(&failed.state, BatchItemState::Failed { reason, .. } if reason == "source.changed"),
        "换源的乙必须逐项失败: {:?}",
        failed.state
    );
    assert!(matches!(batch.items[0].state, BatchItemState::Pending));
    let done = f.service.export_drive(batch.id).unwrap();
    assert_eq!(png_files(&out).len(), 1, "只出未换源的甲");
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
}

#[test]
fn c22_05_stop_after_claim_before_execute_never_publishes() {
    let f = fixture("c22-stop-after-claim");
    let out = out_dir(&f, "out");
    let manifest = f
        .service
        .prepare_export_manifest(&f.manifest_request(1, vec![f.other.clone()]))
        .unwrap();
    let probe = Arc::new(ExportProbe::new([
        ExportProbePoint::TicketClaimedBeforeExecute,
    ]));
    let _ = f.service.install_export_probe_for_test(Arc::clone(&probe));
    let BatchStart::Accepted(batch) = f
        .service
        .export_begin(&f.request(manifest.manifest_id, vec![f.other.clone()], &out))
        .unwrap()
    else {
        panic!("有效清单应接纳");
    };
    let runner = {
        let service = Arc::clone(&f.service);
        thread::spawn(move || service.export_drive(batch.id))
    };
    assert!(
        probe.await_arrival(ExportProbePoint::TicketClaimedBeforeExecute),
        "必须停在已领取、执行前"
    );
    // 停止在领取之后到达：不得被清掉，也不得越过发布门。
    assert!(f.service.export_stop(batch.id));
    probe.release(ExportProbePoint::TicketClaimedBeforeExecute);
    let done = runner.join().unwrap().unwrap();
    assert_eq!(png_files(&out).len(), 0, "领取后停止不得留下成片");
    assert!(
        matches!(
            done.items[0].state,
            BatchItemState::Cancelled { .. } | BatchItemState::NotRun
        ),
        "已领取项应标为取消/未运行，不报成功: {:?}",
        done.items[0].state
    );
    assert!(!f.service.batch_busy(), "终态后批位归还");
}
