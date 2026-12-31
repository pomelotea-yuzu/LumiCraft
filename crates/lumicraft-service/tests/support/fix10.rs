//! FIX10 · 可控时序与故障夹具（仅在集成测试构建里使用）。
//!
//! 统一提供隔离数据根、确定性样片、正式服务装配、保存闸门、写失败/发布故障与排版夹具；
//! 测试只经正式服务入口驱动，不绕过确认、保存、导出或发布路径。

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::unused_self,
    reason = "集成测试夹具：panic 即取证失败，参数按测试可读性展开"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use lumicraft_core::ParamValue;
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{ConfirmContext, EditorService, OpenSource, OutputFormat, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// 隔离数据根：输入样片、应用数据根、工作区和输出目录全部落在同一临时目录。
pub struct Fix10Root {
    root: PathBuf,
    data_root: PathBuf,
    photos: PathBuf,
    out: PathBuf,
}

impl Fix10Root {
    #[must_use]
    pub fn new(tag: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "lumicraft-fix10-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let data_root = root.join("data");
        let photos = root.join("photos");
        let out = root.join("out");
        for dir in [&data_root, &photos, &out] {
            std::fs::create_dir_all(dir).unwrap();
        }
        Self {
            root,
            data_root,
            photos,
            out,
        }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    #[must_use]
    pub fn workspace(&self) -> PathBuf {
        self.data_root.join("workspace")
    }

    #[must_use]
    pub fn photos(&self) -> &Path {
        &self.photos
    }

    #[must_use]
    pub fn out(&self) -> &Path {
        &self.out
    }

    /// 写一张确定性 RGB PNG 样片（真实文件、真实解码，不用内存图冒充）。
    pub fn write_png(&self, name: &str, seed: u8, width: u32, height: u32) -> PathBuf {
        let img = RgbImage::from_fn(width, height, |x, y| {
            Rgb([
                seed.wrapping_add(u8::try_from(x % 251).unwrap_or(0)),
                seed.wrapping_mul(3)
                    .wrapping_add(u8::try_from(y % 241).unwrap_or(0)),
                seed.wrapping_mul(7),
            ])
        });
        let path = self.photos.join(name);
        write_image(&path, ImageFormat::Png, DynamicImage::ImageRgb8(img));
        path
    }

    /// 写一张确定性不透明 JPEG 样片（用于透明输出与通用解码路径）。
    pub fn write_jpeg(&self, name: &str, seed: u8, width: u32, height: u32) -> PathBuf {
        let img = RgbImage::from_fn(width, height, |x, y| {
            Rgb([
                seed.wrapping_add(u8::try_from(x % 251).unwrap_or(0)),
                seed.wrapping_mul(5)
                    .wrapping_add(u8::try_from(y % 241).unwrap_or(0)),
                seed.wrapping_mul(11),
            ])
        });
        let path = self.photos.join(name);
        write_image(&path, ImageFormat::Jpeg, DynamicImage::ImageRgb8(img));
        path
    }

    /// 写一张带透明通道的 PNG 样片。
    pub fn write_rgba(
        &self,
        name: &str,
        width: u32,
        height: u32,
        pixel: impl Fn(u32, u32) -> [u8; 4],
    ) -> PathBuf {
        let img = RgbaImage::from_fn(width, height, |x, y| Rgba(pixel(x, y)));
        let path = self.photos.join(name);
        write_image(&path, ImageFormat::Png, DynamicImage::ImageRgba8(img));
        path
    }

    /// 写两份字节完全相同的独立照片（不同路径、同一摘要）。
    pub fn write_twins(&self, a: &str, b: &str) -> (PathBuf, PathBuf) {
        let first = self.write_png(a, 9, 48, 32);
        let second = self.photos.join(b);
        std::fs::copy(&first, &second).unwrap();
        (first, second)
    }

    /// 把服务挂到本夹具的隔离工作区；不改变任何正式装配路径。
    pub fn attach(&self, service: &EditorService) {
        service.attach_archive(&self.workspace()).unwrap();
    }

    /// 正式服务 + 隔离工作区。
    #[must_use]
    pub fn service(&self) -> EditorService {
        let service = EditorService::new();
        self.attach(&service);
        service
    }

    /// 带文件故障注入的正式服务 + 隔离工作区。
    #[must_use]
    pub fn service_with_faults(&self, faults: FaultInjector) -> EditorService {
        let service = EditorService::with_config(BudgetConfig::default(), faults);
        self.attach(&service);
        service
    }

    /// 打开一组照片，仍走正式 `open_group_with_source` 装配。
    pub fn open_group(&self, service: &EditorService, paths: &[PathBuf]) {
        service
            .open_group_with_source(paths, OpenSource::Files)
            .unwrap();
    }

    /// 等待保存落定并断言成功到指定修订。
    pub fn flush_saved(&self, service: &EditorService, revision: u64) {
        let state = service.flush_saves(Duration::from_secs(10));
        assert_eq!(state, SaveState::Saved { revision }, "保存未按预期落定");
    }

    /// 直接读档库执行断言或故障布置（仅当服务已关闭或使用只读查询时）。
    pub fn sqlite(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.workspace().join("lumicraft.edits.sqlite3")).unwrap()
    }

    /// 在真实档库上执行 SQL（构造历史损坏、外部依赖或旧档夹具）。
    pub fn sqlite_exec(&self, sql: &str) {
        self.sqlite().execute_batch(sql).unwrap();
    }
}

impl Drop for Fix10Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn write_image(path: &Path, format: ImageFormat, image: DynamicImage) {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

/// 轮询等待条件成立；集成测试里只用于跨线程/跨进程的可观察事实。
pub fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

/// 从服务权威只读投影捕获一份完整确认上下文（测试替身只用于固定请求身份）。
#[must_use]
pub fn context_for(
    service: &EditorService,
    revision: Option<u64>,
    intent: Option<u64>,
) -> ConfirmContext {
    let variant = service.variant_info();
    let workspace = service.workspace_snapshot();
    ConfirmContext {
        activation: Some(service.activation_id()),
        workspace_id: workspace.as_ref().map(|ws| ws.id.clone()),
        photo_id: workspace.and_then(|ws| ws.current),
        source_id: service.open_info().map(|info| info.source_id),
        source_sha256: service.current_binding().map(|binding| binding.sha256),
        variant_id: variant.as_ref().map(|entry| entry.variant_id.clone()),
        revision: revision.or_else(|| service.revision()),
        revision_token: variant.as_ref().map(|entry| entry.revision_token.clone()),
        intent,
    }
}

/// 真实排版入口的夹具：一张照片、一个空白作品、一个带来源绑定的画框。
pub struct SeededLayout {
    pub asset_id: String,
    pub frame_id: u64,
    pub out_dir: PathBuf,
}

pub fn seed_layout(root: &Fix10Root, service: &EditorService, title: &str) -> SeededLayout {
    let photo = root.write_png(&format!("{title}.png"), 7, 64, 48);
    service
        .open_group_with_source(&[photo], OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(service, 1);
    service.set_coretext_binary(Some(fake_glyphs(root.root())));
    let created = service.layout_create_blank(160, 120, title).unwrap();
    let binding = service.layout_freeze_current_source().unwrap();
    let (_revision, frame_id) = service
        .layout_add_frame(&created.asset_id, 1, binding, title)
        .unwrap();
    SeededLayout {
        asset_id: created.asset_id,
        frame_id,
        out_dir: root.out().to_path_buf(),
    }
}

/// 假 Core Text 装配器：只验证排版接线与固定覆盖率；真实字形由正式候选在 Apple 平台验证。
pub fn fake_glyphs(root: &Path) -> PathBuf {
    let path = root.join("fake-glyphs.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// 走正式预检与批次接纳的导出请求。
pub fn batch_request(
    service: &EditorService,
    target_dir: &Path,
    scope: ExportScope,
) -> BatchExportRequest {
    let ws = service.workspace_snapshot().unwrap();
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: scope.clone(),
            intent: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        })
        .unwrap();
    let variant = service.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: service.activation_id(),
        base_revision: service.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope,
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: target_dir.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    }
}
