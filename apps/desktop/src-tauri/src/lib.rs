// 验证原型命令层：Rust 持有源图、修订与像素处理；WebView 只发小参数。
// 二进制帧 = 4 字节 LE 元数据长度 + JSON 元数据 + 紧凑 RGBA8 像素。

mod fixtures;
mod imaging;
mod production;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use serde::Deserialize;
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;

use imaging::{Photo, RenderMode, render, render_full_rgb8};

/// 导出并发基线：串行。
pub const EXPORT_CONCURRENCY: usize = 1;

static EXPORT_SEM: Semaphore = Semaphore::const_new(EXPORT_CONCURRENCY);
static TASK_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct AppState {
    photos: Mutex<HashMap<String, Arc<Photo>>>,
    log_dir: PathBuf,
    export_dir: PathBuf,
}

impl AppState {
    fn photo(&self, id: &str) -> Result<Arc<Photo>, String> {
        self.photos
            .lock()
            .expect("photos lock")
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown photo id: {id}"))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewReq {
    photo_id: String,
    epoch: u64,
    revision: u64,
    seq: u64,
    exposure: f32,
    /// "fit" | "full100"
    mode: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameMeta {
    photo_id: String,
    epoch: u64,
    revision: u64,
    seq: u64,
    width: u32,
    height: u32,
    mode: String,
    exposure: f32,
    render_us: u64,
}

fn encode_frame(meta: &FrameMeta, pixels: &[u8]) -> Vec<u8> {
    let meta_bytes = serde_json::to_vec(meta).expect("meta serializes");
    let mut out = Vec::with_capacity(4 + meta_bytes.len() + pixels.len());
    out.extend_from_slice(&(meta_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    out.extend_from_slice(pixels);
    out
}

#[tauri::command]
fn list_photos(state: State<'_, AppState>) -> Vec<serde_json::Value> {
    let photos = state.photos.lock().expect("photos lock");
    let mut ids: Vec<&String> = photos.keys().collect();
    ids.sort();
    ids.into_iter()
        .map(|id| {
            let p = &photos[id];
            serde_json::json!({
                "id": p.id,
                "width": p.width,
                "height": p.height,
                "revision": p.revision,
                "file": p.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            })
        })
        .collect()
}

#[tauri::command]
fn preview(state: State<'_, AppState>, req: PreviewReq) -> Result<Response, String> {
    if req.width == 0 || req.height == 0 || req.width > 16384 || req.height > 16384 {
        return Err("invalid preview request".into());
    }
    let photo = state.photo(&req.photo_id)?;
    let t0 = Instant::now();
    let mode = match req.mode.as_str() {
        "fit" => RenderMode::Fit {
            tw: req.width as usize,
            th: req.height as usize,
        },
        "full100" => RenderMode::Crop {
            x: req.x as usize,
            y: req.y as usize,
            w: req.width as usize,
            h: req.height as usize,
        },
        other => return Err(format!("unknown mode: {other}")),
    };
    let (rw, rh, pixels) = render(&photo, &mode, req.exposure);
    let meta = FrameMeta {
        photo_id: req.photo_id,
        epoch: req.epoch,
        revision: req.revision,
        seq: req.seq,
        width: rw as u32,
        height: rh as u32,
        mode: req.mode,
        exposure: req.exposure,
        render_us: t0.elapsed().as_micros() as u64,
    };
    Ok(Response::new(encode_frame(&meta, &pixels)))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportItem {
    photo_id: String,
    output_name: String,
    exposure: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportReq {
    items: Vec<ExportItem>,
    /// 注入第 index 项失败（试验用），None 为正常批次。
    fail_item: Option<usize>,
}

/// 只保留文件名安全字符，禁止任何路径成分改写原片的可能。
pub(crate) fn sanitize_name(raw: &str) -> String {
    let stem = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let stem = stem.trim_matches('_');
    if stem.is_empty() {
        "export".to_string()
    } else {
        stem.to_string()
    }
}

/// 单个导出项：成像复用预览同一入口（render_full_rgb8），再无损写盘。
async fn run_export_item(photo: Arc<Photo>, item: ExportItem, out: PathBuf) -> Result<u64, String> {
    let _permit = EXPORT_SEM.acquire().await.map_err(|e| e.to_string())?;
    let render_started = Instant::now();
    let rgb = render_full_rgb8(&photo, item.exposure);
    let render_ms = render_started.elapsed().as_millis() as u64;
    let img = image::RgbImage::from_raw(photo.width, photo.height, rgb)
        .ok_or_else(|| "buffer size mismatch".to_string())?;
    if let Err(e) = img.save_with_format(&out, image::ImageFormat::Png) {
        return Err(format!("write failed: {e}"));
    }
    Ok(render_ms)
}

#[tauri::command]
fn export_batch(app: AppHandle, state: State<'_, AppState>, req: ExportReq) -> Result<u64, String> {
    if req.items.is_empty() {
        return Err("empty export batch".into());
    }
    // 入队快照：固定源图身份与编辑参数，之后的滑杆改动不影响本批输出。
    let mut snapshots = Vec::with_capacity(req.items.len());
    for (i, item) in req.items.iter().enumerate() {
        let photo = state.photo(&item.photo_id)?;
        let stem = sanitize_name(&item.output_name);
        let mut out = state.export_dir.join(format!("{stem}.png"));
        let mut n = 1;
        while out.exists() {
            out = state.export_dir.join(format!("{stem}-{n}.png"));
            n += 1;
        }
        snapshots.push((i, photo, out, item.clone()));
    }
    let fail_item = req.fail_item;
    let task_id = TASK_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let app_for_task = app.clone();
    let log_dir = state.log_dir.clone();
    tauri::async_runtime::spawn(async move {
        for (index, photo, out, item) in snapshots {
            let payload = serde_json::json!({
                "taskId": task_id,
                "index": index,
                "photoId": item.photo_id,
                "exposure": item.exposure,
                "output": out.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            });
            if fail_item == Some(index) {
                let _ = append_line(
                    &log_dir,
                    "export.jsonl",
                    &serde_json::json!({"event":"export-item","task":task_id,"index":index,"result":"injected-failure"}).to_string(),
                );
                let _ = app_for_task.emit("export-item", serde_json::json!({
                    "status": "failed", "error": "injected failure", "ms": 0, "payload": payload,
                }));
                continue;
            }
            let _ = app_for_task.emit(
                "export-item",
                serde_json::json!({
                    "status": "running", "payload": payload,
                }),
            );
            let started = Instant::now();
            let result = run_export_item(Arc::clone(&photo), item, out.clone()).await;
            let ms = started.elapsed().as_millis() as u64;
            let _ = append_line(
                &log_dir,
                "export.jsonl",
                &serde_json::json!({
                    "event": "export-item", "task": task_id, "index": index,
                    "photo": photo.id, "totalMs": ms, "result": result,
                })
                .to_string(),
            );
            match result {
                Ok(render_ms) => {
                    let _ = app_for_task.emit(
                        "export-item",
                        serde_json::json!({
                            "status": "done", "ms": ms, "renderMs": render_ms, "payload": payload,
                        }),
                    );
                }
                Err(err) => {
                    let _ = app_for_task.emit(
                        "export-item",
                        serde_json::json!({
                            "status": "failed", "error": err, "ms": ms, "payload": payload,
                        }),
                    );
                }
            }
        }
        let _ = app_for_task.emit(
            "export-batch",
            serde_json::json!({
                "taskId": task_id, "status": "batch-done",
            }),
        );
    });
    Ok(task_id)
}

#[tauri::command]
fn autotest_config() -> Option<String> {
    std::env::var("LUMICRAFT_AUTOTEST")
        .ok()
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompareReq {
    photo_id: String,
    exposure: f32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    export_name: String,
}

/// 100% 预览裁片 vs 全尺寸无损导出重解码同坐标裁片。
/// 判据：逐通道最大绝对误差 ≤ 1 个 8-bit 码值（与 R 线统一口径）。
#[tauri::command]
fn compare_crop(state: State<'_, AppState>, req: CompareReq) -> Result<serde_json::Value, String> {
    let photo = state.photo(&req.photo_id)?;
    let mode = RenderMode::Crop {
        x: req.x as usize,
        y: req.y as usize,
        w: req.width as usize,
        h: req.height as usize,
    };
    let (rw, rh, preview) = render(&photo, &mode, req.exposure);
    if rw != req.width as usize || rh != req.height as usize {
        return Err(format!(
            "geometry mismatch: preview {rw}x{rh}, requested {}x{}",
            req.width, req.height
        ));
    }
    let path = state.export_dir.join(&req.export_name);
    let reference = image::open(&path)
        .map_err(|e| format!("open export {}: {e}", path.display()))?
        .to_rgb8();
    let (rw_u, rh_u) = (rw as u32, rh as u32);
    if req.x + rw_u > reference.width() || req.y + rh_u > reference.height() {
        return Err("crop outside reference bounds".into());
    }
    let ref_w = reference.width();
    let ref_rgb = reference.into_raw();
    let ref_stride = ref_w as usize * 3;
    let mut max_err = 0u32;
    let mut sum: u64 = 0;
    let mut n: u64 = 0;
    for yy in 0..rh_u {
        for xx in 0..rw_u {
            let pi = ((yy as usize * rw) + xx as usize) * 4;
            let ri = ((req.y + yy) as usize * ref_stride) + (req.x + xx) as usize * 3;
            for ch in 0..3 {
                let d = preview[pi + ch] as i32 - ref_rgb[ri + ch] as i32;
                let d = d.unsigned_abs();
                if d > max_err {
                    max_err = d;
                }
                sum += u64::from(d);
                n += 1;
            }
        }
    }
    Ok(serde_json::json!({
        "photoId": req.photo_id,
        "x": req.x, "y": req.y, "width": rw, "height": rh,
        "maxErr": max_err,
        "meanErr": (sum as f64 / n as f64),
        "pass": max_err <= 1,
    }))
}

#[tauri::command]
fn report_samples(state: State<'_, AppState>, line: String) -> Result<(), String> {
    if line.len() > 64 * 1024 || !line.starts_with('{') || !line.ends_with('}') {
        return Err("sample line must be a JSON object".into());
    }
    append_line(&state.log_dir, "js-samples.jsonl", &line)
}

pub(crate) fn append_line(dir: &Path, file: &str, line: &str) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(file))
        .map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

fn now_stamp() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn exif_orientation(path: &Path) -> image::metadata::Orientation {
    use image::metadata::Orientation;
    let Ok(file) = std::fs::File::open(path) else {
        return Orientation::NoTransforms;
    };
    let mut reader = std::io::BufReader::new(file);
    let Ok(exif) = exif::Reader::new().read_from_container(&mut reader) else {
        return Orientation::NoTransforms;
    };
    let Some(field) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY) else {
        return Orientation::NoTransforms;
    };
    Orientation::from_exif(field.value.get_uint(0).unwrap_or(1) as u8)
        .unwrap_or(Orientation::NoTransforms)
}

fn orient(dynamic: image::DynamicImage, path: &Path) -> image::RgbImage {
    // EXIF 方向在登记时统一应用，后续所有裁片/导出坐标都基于定向后源图。
    let orientation = exif_orientation(path);
    let img = match orientation {
        image::metadata::Orientation::NoTransforms => dynamic,
        image::metadata::Orientation::Rotate180 => dynamic.rotate180(),
        image::metadata::Orientation::Rotate90 => dynamic.rotate90(),
        image::metadata::Orientation::Rotate270 => dynamic.rotate270(),
        image::metadata::Orientation::FlipHorizontal => dynamic.fliph(),
        image::metadata::Orientation::FlipVertical => dynamic.flipv(),
        image::metadata::Orientation::Rotate90FlipH => dynamic.rotate90().fliph(),
        image::metadata::Orientation::Rotate270FlipH => dynamic.rotate270().fliph(),
    };
    img.into_rgb8()
}

/// R 线整链：调用本机 rawdev（CIRAWFilter 桥）把真实 NEF 显影为源图并登记。
/// 显影 JSON 证据（decoderVersion / previewProbe / RawMetadata）写 logs/。
fn register_raw_samples(
    root: &Path,
    logs: &Path,
    fixture_dir: &Path,
    map: &mut HashMap<String, Arc<Photo>>,
) {
    let dev_bin = root.join("apps/desktop/bin/rawdev");
    if !dev_bin.exists() {
        println!("rawdev 未构建（npm run rawdev），跳过 NEF 登记");
        return;
    }
    let dir = root.join("datasets/raw-samples");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nef")))
        .collect();
    files.sort();
    for (i, nef) in files.iter().take(2).enumerate() {
        let stem = nef
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let out = fixture_dir.join(format!("nef-{stem}.png"));
        let probe = std::process::Command::new(&dev_bin)
            .args([
                "dev",
                &nef.to_string_lossy(),
                "--out",
                &out.to_string_lossy(),
                "--probe",
            ])
            .output();
        match probe {
            Ok(o) if o.status.success() => {
                let _ = std::fs::write(logs.join(format!("nef-dev-{stem}.json")), &o.stdout);
                if let Ok(img) = image::open(&out).map(|d| orient(d, &out)) {
                    let id = format!("nef-{}", i + 1);
                    println!("photo registered: {id} (NEF {stem} 经 CIRAWFilter 显影)");
                    map.insert(id.clone(), Arc::new(Photo::new(id, out, img)));
                }
            }
            Ok(o) => eprintln!(
                "rawdev failed for {stem}: {}",
                String::from_utf8_lossy(&o.stdout)
            ),
            Err(e) => eprintln!("rawdev spawn failed: {e}"),
        }
    }
}

fn load_photos(fixture_dir: &Path, user_dir: &Path) -> HashMap<String, Arc<Photo>> {
    let mut map = HashMap::new();
    for fixture in fixtures::ensure_fixtures(fixture_dir, user_dir) {
        match image::open(&fixture.path).map(|d| orient(d, &fixture.path)) {
            Ok(img) => {
                let (w, h) = img.dimensions();
                let id = fixture.id.clone();
                let path = fixture.path.clone();
                println!("photo registered: {id} {w}x{h} from {}", path.display());
                map.insert(id.clone(), Arc::new(Photo::new(id, path, img)));
            }
            Err(e) => eprintln!("fixture {} load failed: {e}", fixture.path.display()),
        }
    }
    map
}

fn workspace_root() -> PathBuf {
    // apps/desktop/src-tauri -> 仓库根；只在显式开发入口使用。
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// 原型夹具与取证入口只在显式开发开关下加载；正式包默认没有这个开关。
pub fn dev_mode() -> bool {
    std::env::var("LUMICRAFT_DEV").as_deref() == Ok("1")
}

fn dev_photos() -> HashMap<String, Arc<Photo>> {
    let root = workspace_root();
    let fixture_dir = root.join("artifacts/tauri-editing-pipeline/fixtures");
    let log_dir = root.join("artifacts/tauri-editing-pipeline/logs");
    for dir in [&fixture_dir, &log_dir] {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut photos = load_photos(&fixture_dir, &root.join("datasets/proto-photos"));
    register_raw_samples(&root, &log_dir, &fixture_dir, &mut photos);
    photos
}

pub fn run() {
    let dev = dev_mode();
    let photos = if dev { dev_photos() } else { HashMap::new() };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // C12：数据、日志与导出都在系统应用数据域。拿不到目录就启动失败，
        // 不回退到编译期工作树，也不把原型夹具塞进正式会话。
        .setup(move |app| {
            use tauri::Manager;
            let data_dir = app.path().app_data_dir().map_err(|e| {
                std::io::Error::other(format!("app data directory unavailable: {e}"))
            })?;
            // V4-01/2.6：隔离自动化在启动裁决和创建日志之前核对 Tauri 实际解析的
            // app_data_dir；不在本次声明的测试专用数据根内即退出（EX_CONFIG=78），
            // 不触碰档库、日志或导出目录。普通运行不设此变量，行为不变。
            if let Ok(root) = std::env::var("LUMICRAFT_TEST_DATA_ROOT") {
                let root = std::path::PathBuf::from(root);
                if !data_dir.starts_with(&root) {
                    eprintln!(
                        "LUMICRAFT_TEST_DATA_ROOT mismatch: app_data_dir={} expected_under={}",
                        data_dir.display(),
                        root.display()
                    );
                    std::process::exit(78);
                }
                println!("LUMICRAFT_TEST_DATA_ROOT verified: {}", data_dir.display());
            }
            let log_dir = data_dir.join("logs");
            let export_dir = data_dir.join("exports");
            for dir in [&log_dir, &export_dir] {
                std::fs::create_dir_all(dir)?;
            }
            app.manage(production::ProdState::new(
                log_dir.clone(),
                export_dir.clone(),
            ));
            // C33：正式进程声明散景默认走 Metal；装成功记录身份，装失败显式记可见错误，
            // 不静默回退 CPU（D3）。测试进程不走此 setup，保持可移植 CPU 参照。
            let lens_startup = app
                .state::<production::ProdState>()
                .service
                .install_default_lens_backend();
            let lens_event = match &lens_startup {
                Ok(info) => serde_json::json!({
                    "event": "lens-backend", "status": "metal",
                    "identity": info.identity, "device": info.device,
                    "maxThreads": info.max_threads,
                }),
                Err(err) => serde_json::json!({
                    "event": "lens-backend", "status": "unavailable",
                    "code": err.to_string(),
                }),
            };
            let _ = append_line(&log_dir, "session.jsonl", &lens_event.to_string());
            // C04：存档在首次开图时接入；第二个进程会在锁上被拒并显式呈现。
            app.state::<production::ProdState>()
                .set_data_dir(data_dir.clone());
            // V3-27：先裁决未结束的恢复切换，再判定是否需要升级；受阻时写入启动门槛，
            // 所有正式入口共享这一结果，不再直接接库／迁移或新建空库。
            let _ = app
                .state::<production::ProdState>()
                .run_boot_checks(&data_dir);
            let photo_ids: Vec<String> = photos.keys().cloned().collect();
            app.manage(AppState {
                photos: Mutex::new(photos),
                log_dir: log_dir.clone(),
                export_dir,
            });
            let _ = append_line(
                &log_dir,
                "session.jsonl",
                &serde_json::json!({
                    "event": "session-start",
                    "ts": now_stamp(),
                    "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
                    "appVersion": env!("CARGO_PKG_VERSION"),
                    "engineVersion": lumicraft_core::ENGINE_VERSION,
                    "devEntry": dev,
                    "dataDirKind": "app_data_dir",
                    "photos": photo_ids,
                    "exportConcurrency": EXPORT_CONCURRENCY,
                })
                .to_string(),
            );
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_photos,
            preview,
            export_batch,
            report_samples,
            autotest_config,
            compare_crop,
            production::workspace::prod_open,
            production::workspace::prod_workspace_open,
            production::workspace::prod_browse_open,
            production::workspace::prod_browse_page,
            production::workspace::prod_browse_pairs,
            production::workspace::prod_workspace_star,
            production::workspace::prod_workspace_activate,
            production::workspace::prod_workspace_activate_verified,
            production::workspace::prod_workspace_thumbnail,
            production::culling::prod_curation_compare_frame,
            production::culling::prod_culling_alloc_intent,
            production::culling::prod_culling_start,
            production::culling::prod_culling_status,
            production::culling::prod_culling_review,
            production::culling::prod_culling_cancel,
            production::culling::prod_culling_view,
            production::culling::prod_culling_authorize,
            production::culling::prod_culling_page,
            production::culling::prod_culling_page_visible,
            production::culling::prod_culling_page_ack,
            production::culling::prod_culling_revalidate,
            production::culling::prod_culling_capabilities,
            production::culling::prod_local_model_catalog,
            production::generative::prod_generative_preferences,
            production::generative::prod_generative_set_enabled,
            production::generative::prod_generative_set_credential,
            production::generative::prod_generative_remove_credential,
            production::generative::prod_generative_draft_prepare,
            production::generative::prod_generative_draft_view,
            production::generative::prod_generative_draft_cancel_confirmation,
            production::generative::prod_generative_placement_conflicts,
            production::generative::prod_generative_placement_conflicts_for_change,
            production::generative::prod_generative_adopted_update,
            production::generative::prod_generative_commit_spatial_change,
            production::generative::prod_generative_draft_trim,
            production::generative::prod_generative_draft_discard,
            production::generative::prod_generative_send_confirm,
            production::generative::prod_generative_draft_rearm_confirmation,
            production::generative::prod_generative_request_cancel,
            production::generative::prod_generative_request_query,
            production::generative::prod_generative_adopt_patch_checked,
            production::generative::prod_generative_adopt_background_checked,
            production::generative::prod_generative_adopt_expansion_checked,
            production::generative::prod_generative_task_view,
            production::generative::prod_generative_task_discard,
            production::generative::prod_generative_task_cancel,
            production::generative::prod_generative_task_query,
            production::generative::prod_generative_candidate_present,
            production::generative::prod_generative_task_candidate_image,
            production::generative::prod_generative_candidate_image,
            production::generative::prod_generative_preview_image,
            production::generative::prod_generative_preview_mask,
            production::culling::prod_local_model_status,
            production::culling::prod_local_model_stop,
            production::culling::prod_local_model_prepare,
            production::culling::prod_local_model_remove,
            production::curation::prod_curation_marks,
            production::curation::prod_curation_metadata,
            production::curation::prod_curation_apply_marks,
            production::curation::prod_curation_undo_marks,
            production::curation::prod_curation_record_edit_source,
            production::curation::prod_photo_set_create,
            production::curation::prod_photo_set_list,
            production::curation::prod_photo_set_detail,
            production::curation::prod_photo_set_rewrite,
            production::curation::prod_photo_set_delete,
            production::curation::prod_photo_set_new_member_id,
            production::curation::prod_photo_set_member_edit,
            production::curation::prod_photo_set_prepare_workspace_candidates,
            production::curation::prod_photo_set_prepare_file_candidates,
            production::curation::prod_photo_set_member_versions,
            production::curation::prod_photo_set_preview_frame,
            production::curation::prod_photo_set_update_position,
            production::curation::prod_photo_set_ref_versions,
            production::curation::prod_photo_set_relink_plan,
            production::curation::prod_photo_set_relink_commit,
            production::curation::prod_photo_set_cancel_open,
            production::curation::prod_photo_set_member_open,
            production::curation::prod_photo_set_layout_plan,
            production::curation::prod_photo_set_layout_commit,
            production::project::prod_project_default_name,
            production::project::prod_project_save,
            production::project::prod_project_list,
            production::project::prod_project_detail,
            production::project::prod_project_open,
            production::project::prod_project_state,
            production::project::prod_project_relocate_plan,
            production::project::prod_project_relocate_commit,
            production::project::prod_project_relocate_member,
            production::project::prod_project_known_sources,
            production::project::prod_project_reconnect,
            production::project::prod_project_open_source,
            production::backup::prod_backup_default_name,
            production::backup::prod_backup_create,
            production::backup::prod_backup_precheck,
            production::backup::prod_backup_confirm,
            production::backup::prod_backup_cancel,
            production::backup::prod_auto_backup_list,
            production::backup::prod_auto_backup_now,
            production::backup::prod_auto_backup_status,
            production::backup::prod_edit_copy_save,
            production::backup::prod_edit_copy_inspect,
            production::backup::prod_edit_copy_import,
            production::bundle::prod_bundle_inventory,
            production::bundle::prod_bundle_create_preflight,
            production::bundle::prod_bundle_reconcile_creations,
            production::bundle::prod_bundle_publish,
            production::bundle::prod_bundle_publish_with_groups,
            production::bundle::prod_bundle_precheck,
            production::bundle::prod_bundle_preferences_apply,
            production::bundle::prod_bundle_preferences_cancel,
            production::bundle::prod_bundle_confirm,
            production::bundle::prod_bundle_cancel,
            production::bundle::prod_bundle_default_name,
            production::selective::prod_selective_restore_open,
            production::selective::prod_selective_restore_close,
            production::selective::prod_selective_restore_catalog,
            production::selective::prod_selective_restore_preview,
            production::selective::prod_selective_restore_plan,
            production::selective::prod_selective_restore_confirm,
            production::selective::prod_selective_restore_results,
            production::selective::prod_selective_restore_open_result,
            production::bundle::prod_bundle_migration_status,
            production::bundle::prod_bundle_migration_confirm,
            production::bundle::prod_bundle_migration_reconcile,
            production::bundle::prod_bundle_migration_verify_inputs,
            production::bundle::prod_bundle_migration_save_as_plan,
            production::bundle::prod_bundle_migration_save_as_confirm,
            production::bundle::prod_bundle_migration_plan_target,
            production::bundle::prod_bundle_migration_confirm_target,
            production::share::prod_share_default_name,
            production::prod_panel_specs,
            production::presets::prod_preset_candidates,
            production::presets::prod_preset_save,
            production::presets::prod_style_import_preset,
            production::presets::prod_style_import_batch,
            production::presets::prod_style_import_status,
            production::presets::prod_style_import_stop,
            production::presets::prod_style_import_retry,
            production::presets::prod_style_catalog,
            production::presets::prod_style_catalog_detail,
            production::presets::prod_style_item_favorite,
            production::presets::prod_style_item_rename,
            production::resources::prod_resource_catalog,
            production::resources::prod_resource_set_favorite,
            production::resources::prod_resource_set_hidden,
            production::resources::prod_resource_rename,
            production::resources::prod_resource_watermarks,
            production::resources::prod_resource_save_watermark,
            production::resources::prod_resource_delete_watermark,
            production::resources::prod_resource_preview,
            production::resources::prod_resource_verify,
            production::resources::prod_resource_reconnect,
            production::resources::prod_share_items,
            production::resources::prod_share_derive_v2,
            production::resources::prod_share_publish_v2,
            production::resources::prod_share_publish_result,
            production::resources::prod_share_import_precheck,
            production::resources::prod_share_import_confirm,
            production::resources::prod_resource_references,
            production::resources::prod_resource_reclaim,
            production::resources::prod_resource_reclaim_history,
            production::resources::prod_prefs_view,
            production::resources::prod_prefs_commit,
            production::resources::prod_prefs_reset_groups,
            production::resources::prod_prefs_stage_candidate,
            production::resources::prod_prefs_apply_candidate,
            production::resources::prod_prefs_cancel_candidate,
            production::resources::prod_storage_inventory,
            production::resources::prod_storage_cache_set_limit,
            production::resources::prod_storage_cache_switch_location,
            production::resources::prod_storage_cache_clean,
            production::presets::prod_style_thumbnail,
            production::presets::prod_style_thumb_release,
            production::presets::prod_style_candidate_settle,
            production::presets::prod_style_save_candidates,
            production::presets::prod_style_favorite,
            production::presets::prod_style_rename,
            production::presets::prod_preset_list,
            production::presets::prod_preset_thumbnail,
            production::presets::prod_preset_thumb_release,
            production::presets::prod_sync_precheck,
            production::presets::prod_sync_thumbnail,
            production::presets::prod_sync_candidates,
            production::presets::prod_sync_saved_source,
            production::presets::prod_sync_photo_set,
            production::presets::prod_sync_begin,
            production::presets::prod_sync_confirm,
            production::presets::prod_sync_confirm_state,
            production::presets::prod_sync_cancel_confirmation,
            production::presets::prod_sync_preview,
            production::presets::prod_sync_preview_open,
            production::presets::prod_sync_preview_row,
            production::presets::prod_sync_preview_frames,
            production::presets::prod_sync_discard_preview,
            production::presets::prod_sync_pending_undo,
            production::presets::prod_sync_status,
            production::presets::prod_sync_stop,
            production::presets::prod_sync_undo,
            production::presets::prod_sync_undo_preview,
            production::presets::prod_sync_undo_execute,
            production::presets::prod_sync_retry_preview,
            production::presets::prod_preset_trial,
            production::presets::prod_preset_trial_cancel,
            production::presets::prod_preset_apply,
            production::presets::prod_preset_trial_invalidate,
            production::lut::prod_lut_import,
            production::lut::prod_lut_list,
            production::lut::prod_lut_rebind,
            production::lut::prod_lut_recovery_status,
            production::lut::prod_lut_reconnect,
            production::lut::prod_lut_trial,
            production::lut::prod_lut_apply,
            production::lut::prod_lut_trial_cancel,
            production::lut::prod_lut_remove,
            production::lut::prod_lut_stack_view,
            production::lut::prod_lut_stack_set,
            production::lut::prod_lut_stack_gesture_begin,
            production::lut::prod_lut_stack_gesture_draft,
            production::lut::prod_lut_stack_gesture_commit,
            production::lut::prod_lut_stack_gesture_cancel,
            production::lut::prod_lut_stack_trial,
            production::lut::prod_lut_stack_trial_apply,
            production::person::prod_person_detect,
            production::person::prod_person_confirm,
            production::person::prod_person_range,
            production::person::prod_person_part_range,
            production::person::prod_person_capabilities,
            production::auto_mask::prod_auto_detect,
            production::auto_mask::prod_auto_confirm,
            production::auto_mask::prod_auto_range_confirm,
            production::auto_mask::prod_auto_range_preview,
            production::auto_mask::prod_auto_cancel,
            production::auto_mask::prod_auto_depth_range,
            production::auto_mask::prod_auto_depth_preview,
            production::auto_mask::prod_depth_band_estimate,
            production::auto_mask::prod_depth_band_cancel,
            production::auto_mask::prod_depth_sample_point,
            production::auto_mask::prod_auto_face_range,
            production::auto_mask::prod_auto_object_detect,
            production::auto_mask::prod_auto_object_hit,
            production::auto_mask::prod_auto_object_overlay,
            production::auto_mask::prod_auto_object_confirm,
            production::auto_mask::prod_auto_capabilities,
            production::auto_mask::prod_auto_status,
            production::composition::prod_composition_template,
            production::composition::prod_composition_apply_template,
            production::composition::prod_composition_status,
            production::composition::prod_composition_relink,
            production::composition::prod_composition_set_stack,
            production::composition::prod_composition_import,
            production::layer_tree::prod_layer_tree_set,
            production::layer_tree::prod_layer_thumbnails,
            production::layer_tree::prod_layer_add_photo,
            production::layer_tree::prod_layer_add_content,
            production::layer_tree::prod_layer_convert_legacy_stack,
            production::layer_tree::prod_layer_source_diagnostics,
            production::layer_tree::prod_layer_tree_relink_source,
            production::layer_tree::prod_layer_background_candidate_update,
            production::layer_tree::prod_layer_background_candidate_cancel,
            production::layer_tree::prod_layer_background_commit,
            production::layer_tree::prod_layer_background_match_estimate,
            production::layer_tree::prod_layer_project_adjustment_mask,
            production::layer_tree::prod_layer_copy_manual_mask,
            production::layer_tree::prod_layer_render_version_snapshot,
            production::layout::prod_layout_create_blank,
            production::layout::prod_layout_create_from_template,
            production::layout::prod_layout_builtin_templates,
            production::layout::prod_layout_create_builtin,
            production::layout::prod_layout_pending_resolution,
            production::layout::prod_layout_frame_resolution,
            production::layout::prod_layout_relink_source,
            production::layout::prod_layout_replace_pending,
            production::layout::prod_layout_place_auto,
            production::layout::prod_layout_replace_frame_from_pending,
            production::layout::prod_layout_edit_text,
            production::layout::prod_layout_edit_shape,
            production::layout::prod_layout_add_shape,
            production::layout::prod_layout_add_caption,
            production::layout::prod_layout_edit_caption,
            production::layout::prod_layout_list,
            production::layout::prod_layout_open,
            production::layout::prod_layout_commit,
            production::layout::prod_layout_add_frame,
            production::layout::prod_layout_add_pending,
            production::layout::prod_layout_add_pending_batch,
            production::layout::prod_layout_curation_candidates,
            production::layout::prod_layout_caption_receipts,
            production::layout::prod_layout_caption_resolve,
            production::layout::prod_layout_place_pending_by_content,
            production::layout::prod_layout_add_empty_frame,
            production::layout::prod_layout_edit_frame,
            production::layout::prod_layout_replace_binding,
            production::layout::prod_layout_place_pending,
            production::layout::prod_layout_freeze_current,
            production::layout::prod_layout_accept_ticket,
            production::layout::prod_layout_tickets,
            production::layout::prod_layout_advance_ticket,
            production::layout::prod_layout_set_slices,
            production::layout::prod_layout_set_slice_order,
            production::layout::prod_layout_slice_plan,
            production::layout::prod_layout_set_slice_settings,
            production::layout::prod_layout_slice_preflight,
            production::layout::prod_layout_inspect_frame,
            production::layout::prod_layout_foreground_candidates,
            production::layout::prod_layout_adopt_foreground,
            production::layout::prod_layout_foreground_diagnostics,
            production::layout::prod_layout_foreground_overlays,
            production::layout::prod_layout_edit_foreground,
            production::layout::prod_layout_build_grid,
            production::layout::prod_layout_build_grid_from_source,
            production::layout::prod_layout_rearrange,
            production::layout::prod_layout_navigate,
            production::layout::prod_layout_touch_view,
            production::layout::prod_layout_delete,
            production::layout::prod_layout_save_template,
            production::layout::prod_layout_preview_template_cleanup,
            production::layout::prod_layout_clean_template,
            production::layout::prod_layout_import_badge,
            production::layout::prod_layout_badge_resolution,
            production::layout::prod_layout_restore_badge,
            production::layout::prod_layout_edit_badge,
            production::layout::prod_layout_rename_template,
            production::layout::prod_layout_template_thumbnail,
            production::layout::prod_layout_batch_create,
            production::layout::prod_layout_batch_open,
            production::layout::prod_layout_batch_list,
            production::layout::prod_layout_batch_save,
            production::layout::prod_layout_batch_delete,
            production::layout::prod_layout_batch_edit_row,
            production::layout::prod_layout_batch_retry_row,
            production::layout::prod_layout_batch_relink_row,
            production::layout::prod_layout_batch_row_preview,
            production::layout::prod_layout_batch_confirm,
            production::layout::prod_layout_batch_withdraw,
            production::layout::prod_layout_preview_template,
            production::layout::prod_layout_caption_preflight,
            production::layout::prod_layout_glyphs,
            production::layout::prod_layout_export_precheck,
            production::layout::prod_layout_batch_export_preflight,
            production::layout::prod_layout_batch_export_start,
            production::layout::prod_layout_export_start,
            production::layout::prod_layout_export_continue,
            production::layout::prod_layout_export_stop,
            production::layout::prod_layout_export_status,
            production::layout::prod_layout_export_reconcile,
            production::layout::prod_layout_export_resume,
            production::skin::prod_skin_detect,
            production::skin::prod_skin_confirm,
            production::skin::prod_skin_detect_for,
            production::skin::prod_skin_range,
            production::skin::prod_skin_edit,
            production::skin::prod_skin_gesture_begin,
            production::skin::prod_skin_gesture_draft,
            production::skin::prod_skin_gesture_commit,
            production::skin::prod_skin_gesture_cancel,
            production::lens::prod_lens_gesture_begin,
            production::lens::prod_lens_gesture_draft,
            production::lens::prod_lens_gesture_commit,
            production::lens::prod_lens_gesture_cancel,
            production::photo_blur::prod_photo_blur_gesture_begin,
            production::photo_blur::prod_photo_blur_gesture_draft,
            production::photo_blur::prod_photo_blur_gesture_commit,
            production::photo_blur::prod_photo_blur_gesture_cancel,
            production::edit::prod_raw_develop_gesture_begin,
            production::edit::prod_raw_develop_gesture_draft,
            production::edit::prod_raw_develop_gesture_commit,
            production::edit::prod_raw_develop_gesture_cancel,
            production::skin::prod_skin_disable,
            production::skin::prod_skin_capabilities,
            production::portrait::prod_portrait_apply,
            production::portrait::prod_portrait_bind_range,
            production::portrait::prod_portrait_paint_cover,
            production::portrait::prod_portrait_overlay,
            production::portrait::prod_portrait_blemish_suggest,
            production::portrait::prod_portrait_observe,
            production::portrait::prod_portrait_stage_person,
            production::portrait::prod_portrait_stage_part,
            production::portrait::prod_portrait_stage_skin,
            production::portrait::prod_portrait_stage_paint,
            production::portrait::prod_portrait_adopt_range,
            production::portrait::prod_portrait_adopt_query,
            production::portrait::prod_portrait_stage_cancel,
            production::portrait::prod_portrait_stage_overlay,
            production::portrait::prod_portrait_effective_overlay,
            production::portrait::prod_portrait_overlay_view,
            production::portrait::prod_portrait_paint_range,
            production::portrait::prod_portrait_recompute_stage,
            production::portrait::prod_portrait_recompute_preview,
            production::portrait::prod_blemish_repair_preview,
            production::portrait::prod_blemish_repair_adopt,
            production::portrait::prod_blemish_repair_resample,
            production::portrait::prod_blemish_repair_remove,
            production::portrait::prod_blemish_repair_enabled,
            production::portrait::prod_feature_paint_range,
            production::portrait::prod_quick_retouch_apply,
            production::portrait::prod_quick_retouch_query,
            production::portrait::prod_skin_protection_set,
            production::portrait::prod_portrait_shared_adjust,
            production::portrait::prod_portrait_gesture_begin,
            production::portrait::prod_portrait_gesture_draft,
            production::portrait::prod_portrait_gesture_commit,
            production::portrait::prod_portrait_gesture_cancel,
            production::portrait::prod_feature_bind_range,
            production::portrait::prod_feature_overlay,
            production::portrait::prod_feature_diagnostics,
            production::portrait::prod_feature_suggest,
            production::portrait::prod_feature_makeup_conflict,
            production::portrait::prod_feature_adopt_makeup,
            production::makeup::prod_makeup_detect,
            production::makeup::prod_makeup_confirm,
            production::makeup::prod_makeup_edit,
            production::makeup::prod_makeup_disable,
            production::makeup::prod_makeup_capabilities,
            production::makeup::prod_makeup_gesture_begin,
            production::makeup::prod_makeup_gesture_draft,
            production::makeup::prod_makeup_gesture_commit,
            production::makeup::prod_makeup_gesture_cancel,
            production::film::prod_film_style,
            production::film::prod_film_set,
            production::film::prod_film_gesture_begin,
            production::film::prod_film_gesture_draft,
            production::film::prod_film_gesture_commit,
            production::film::prod_film_gesture_cancel,
            production::creative_style::prod_creative_range_options,
            production::creative_style::prod_creative_style_get,
            production::creative_style::prod_creative_style_set,
            production::creative_style::prod_creative_style_gesture_begin,
            production::creative_style::prod_creative_style_gesture_draft,
            production::creative_style::prod_creative_style_gesture_commit,
            production::creative_style::prod_creative_style_gesture_cancel,
            production::reference::prod_reference_prepare,
            production::reference::prod_reference_accept,
            production::reference::prod_reference_discard,
            production::reference::prod_reference_open,
            production::reference::prod_reference_close,
            production::reference::prod_reference_active,
            production::reference::prod_reference_frame,
            production::reference::prod_reference_sample,
            production::reference::prod_reference_match_analyze,
            production::lens::prod_lens_status,
            production::lens::prod_lens_estimate,
            production::lens::prod_lens_confirm,
            production::lens::prod_lens_set,
            production::photo_blur::prod_photo_blur_status,
            production::photo_blur::prod_photo_blur_estimate,
            production::photo_blur::prod_photo_blur_confirm,
            production::photo_blur::prod_photo_blur_cancel,
            production::photo_blur::prod_photo_blur_set,
            production::photo_blur::prod_photo_blur_candidate_update,
            production::photo_blur::prod_photo_blur_candidate_leave,
            production::photo_blur::prod_photo_blur_adopt,
            production::photo_blur::prod_photo_blur_adopt_query,
            production::photo_blur::prod_photo_blur_refocus,
            production::photo_blur::prod_photo_blur_depth_overlay,
            production::lens::prod_lens_cancel,
            production::warp::prod_warp_detect,
            production::warp::prod_warp_confirm,
            production::warp::prod_warp_edit,
            production::warp::prod_warp_gesture_begin,
            production::warp::prod_warp_gesture_draft,
            production::warp::prod_warp_gesture_commit,
            production::warp::prod_warp_gesture_cancel,
            production::warp::prod_warp_disable,
            production::warp::prod_warp_capabilities,
            production::warp::prod_warp_parts,
            production::warp::prod_warp_project,
            production::refine::prod_refine_get,
            production::refine::prod_refine_suggest,
            production::refine::prod_refine_diagnostics,
            production::refine::prod_refine_apply,
            production::refine::prod_refine_set_liquify,
            production::refine::prod_refine_set_shaping,
            production::refine::prod_refine_set_part,
            production::refine::prod_refine_reset_part,
            production::refine::prod_refine_project,
            production::refine::prod_shaping_calibrate,
            production::refine::prod_shaping_adjust,
            production::refine::prod_shaping_adjust_preview,
            production::refine::prod_shaping_paint,
            production::refine::prod_shaping_effective_overlay,
            production::refine::prod_shaping_overlay_view,
            production::edit::prod_set_params,
            production::edit::prod_set_manual_masks,
            production::edit::prod_unbind_luts_for_mask,
            production::edit::prod_request_range_candidate,
            production::edit::prod_confirm_range_candidate,
            production::edit::prod_sample_range_color,
            production::edit::prod_cancel_range_candidate,
            production::edit::prod_query_range_adopt,
            production::repair::prod_repair_find_source,
            production::repair::prod_repair_bake_protection,
            production::repair::prod_repair_convert_legacy_source,
            production::edit::prod_set_raw_develop,
            production::edit::prod_commit,
            production::preview::prod_preview,
            production::preview::prod_preview_diagnostics,
            production::edr::prod_edr_capabilities,
            production::edr::prod_edr_claim,
            production::edr::prod_edr_present,
            production::edr::prod_edr_hide,
            production::edr::prod_display_environment,
            production::prod_frame_ack,
            production::prod_frame_probe,
            production::prod_frame_quarantine,
            production::prod_frame_gate_status,
            production::preview::prod_viewport_publish,
            production::preview::prod_geometry,
            production::preview::prod_compose,
            production::export::prod_export,
            production::export::prod_cancel_export,
            production::export::prod_export_manifest,
            production::export::prod_export_manifest_cancel,
            production::export::prod_export_begin,
            production::export::prod_export_accept_state,
            production::export::prod_export_task,
            production::export::prod_export_reveal_row,
            production::export::prod_export_retry_target_check,
            production::export::prod_export_directory_default,
            production::export::prod_export_directory_confirm,
            production::export::prod_export_preflight,
            production::export::prod_export_capabilities,
            production::export::prod_export_row_preview,
            production::export::prod_export_diagnostics,
            production::export::prod_export_preview,
            production::export::prod_export_status,
            production::export::prod_export_unfinished,
            production::export::prod_export_continue,
            production::export::prod_publish_reconcile,
            production::export::prod_export_stop,
            production::export::prod_export_retry,
            production::variant::prod_variant_list,
            production::variant::prod_variant_identity,
            production::variant::prod_variant_receipt,
            production::variant::prod_variant_save_as,
            production::variant::prod_variant_switch,
            production::history::prod_history_view,
            production::history::prod_save_point_create,
            production::history::prod_save_point_delete,
            production::history::prod_history_goto,
            production::history::prod_history_gc,
            production::history::prod_history_preview,
            production::variant::prod_variant_from_step,
            production::variant::prod_recent_saved,
            production::variant::prod_recent_open_variant,
            production::recent::prod_recent_record,
            production::recent::prod_recent_record_work,
            production::recent::prod_recent_work,
            production::recent::prod_recent_thumbnail,
            production::recent::prod_recent_browse_state,
            production::recent::prod_recent_update_fingerprint,
            production::recent::prod_recent_relocate_photo_plan,
            production::recent::prod_recent_relocate_photo_commit,
            production::recent::prod_recent_list,
            production::recent::prod_recent_remove,
            production::recent::prod_recent_hide,
            production::recent::prod_recent_relink,
            production::folder_reconnect::prod_folder_fingerprint,
            production::folder_reconnect::prod_folder_reconnect_plan,
            production::compare::prod_variant_compare_open,
            production::compare::prod_self_compare_open,
            production::compare::prod_photo_compare_open,
            production::compare::prod_photo_compare_direct,
            production::compare::prod_variant_compare_frame,
            production::compare::prod_variant_compare_close,
            production::compare::prod_variant_compare_continue,
            production::prod_diagnostics,
            production::prod_c32_contention_trace,
            production::fix07_probe::prod_fix07_probe_config,
            production::fix07_probe::prod_fix07_capture_frame,
            production::prod_gui_geometry,
            production::prod_record_frontend,
            production::prod_fix02_trace,
            production::prod_clock_anchor,
            production::photo::prod_photo_claim,
            production::photo::prod_photo_present,
            production::photo::prod_photo_hide,
            production::photo::prod_photo_sample,
            production::edit::prod_gesture_begin,
            production::edit::prod_gesture_begin_intent,
            production::edit::prod_gesture_apply_intent,
            production::edit::prod_gesture_commit_intent,
            production::edit::prod_gesture_settle_status,
            production::edit::prod_gesture_cancel_intent,
            production::edit::prod_gesture_apply,
            production::edit::prod_gesture_commit,
            production::edit::prod_gesture_cancel,
            production::edit::prod_undo,
            production::edit::prod_redo,
            production::edit::prod_edit_status,
            production::edit::prod_edit_context_bump,
            production::prod_document,
            production::prod_draft_document,
            production::prod_commit_draft,
            production::prod_mask_overlay,
            production::prod_mask_overlay_view,
            production::prod_range_candidate_view_overlay,
            production::prod_freeze_mask_for_repair,
            production::prod_paint_mask_protection,
            production::prod_range_candidate_preview,
            production::prod_save_retry,
            production::prod_save_retry_local,
            production::exit::prod_exit_begin,
            production::exit::prod_exit_choose,
            production::exit::prod_exit_tasks_settled,
            production::exit::prod_exit_final,
            production::exit::prod_exit_status,
            production::exit::prod_exit_perform,
            production::exit::prod_c22_gate_arm,
            production::exit::prod_c22_gate_status,
            production::exit::prod_c22_gate_release,
            production::prod_leave_request,
            production::prod_leave_cancel,
            production::prod_leave_give_up,
            production::prod_leave_poll,
            production::prod_close_window,
            production::prod_compare_enter,
            production::prod_compare_exit,
            production::prod_boot_hint,
            production::prod_set_window_theme,
            production::prod_boot_status,
            production::prod_boot_retry
        ])
        // C04 2.3：退出确认由 Rust 拦截，未落定的编辑把窗口留在当前页。
        // FIX11：macOS 窗口菜单按系统首选语言（中/英）自建；设置… 与退出 LumiCraft
        // 沿用自定义 id 事件，使两者先走可异步完成的退出守门与统一设置入口。
        .menu(app_menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "lumicraft-quit" => {
                if let Some(state) = app.try_state::<production::ProdState>() {
                    production::exit::request_app_exit(app, &state);
                }
            }
            "lumicraft-settings" => {
                use tauri::Emitter;
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.emit("prod-open-settings", ());
                }
            }
            other => {
                // FIX11：系统「文件」菜单命令转发给前端隐藏命令按钮，沿用既有处理。
                if let Some(dom_id) = menu_command_target(other) {
                    use tauri::Emitter;
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.emit("prod-menu-command", dom_id);
                    }
                }
            }
        })
        .on_window_event(production::on_window_event)
        .build(tauri::generate_context!())
        .expect("build prototype")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = event
                && let Some(state) = app.try_state::<production::ProdState>()
                && state.service.exit_verdict().status != "granted"
                && app.get_webview_window("main").is_some()
            {
                api.prevent_exit();
                production::exit::request_app_exit(app, &state);
            }
        });
}

/// FIX11：窗口菜单的两套语言词条（仅中/英）。
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
struct MenuText {
    file: &'static str,
    edit: &'static str,
    view: &'static str,
    window: &'static str,
    help: &'static str,
    close_window: &'static str,
    home: &'static str,
    open_photo: &'static str,
    open_group: &'static str,
    open_folder: &'static str,
    project_open: &'static str,
    project_save: &'static str,
    reconnect: &'static str,
    recent_saved: &'static str,
    undo: &'static str,
    redo: &'static str,
    cut: &'static str,
    copy: &'static str,
    paste: &'static str,
    select_all: &'static str,
    fullscreen: &'static str,
    minimize: &'static str,
    zoom: &'static str,
    about: &'static str,
    services: &'static str,
    hide: &'static str,
    hide_others: &'static str,
    show_all: &'static str,
    settings: &'static str,
    quit: &'static str,
}

#[cfg(any(target_os = "macos", test))]
const MENU_TEXT_ZH: MenuText = MenuText {
    file: "文件",
    edit: "编辑",
    view: "显示",
    window: "窗口",
    help: "帮助",
    close_window: "关闭窗口",
    home: "返回首页",
    open_photo: "打开照片…",
    open_group: "打开多张…",
    open_folder: "打开文件夹…",
    project_open: "打开项目…",
    project_save: "保存为项目…",
    reconnect: "重连原片…",
    recent_saved: "最近保存…",
    undo: "撤销",
    redo: "重做",
    cut: "剪切",
    copy: "复制",
    paste: "粘贴",
    select_all: "全选",
    fullscreen: "进入全屏幕",
    minimize: "最小化",
    zoom: "缩放",
    about: "关于 LumiCraft",
    services: "服务",
    hide: "隐藏 LumiCraft",
    hide_others: "隐藏其他",
    show_all: "显示全部",
    settings: "设置…",
    quit: "退出 LumiCraft",
};

#[cfg(any(target_os = "macos", test))]
const MENU_TEXT_EN: MenuText = MenuText {
    file: "File",
    edit: "Edit",
    view: "View",
    window: "Window",
    help: "Help",
    close_window: "Close Window",
    home: "Home",
    open_photo: "Open Photo…",
    open_group: "Open Multiple…",
    open_folder: "Open Folder…",
    project_open: "Open Project…",
    project_save: "Save as Project…",
    reconnect: "Reconnect Originals…",
    recent_saved: "Recent Saved Versions…",
    undo: "Undo",
    redo: "Redo",
    cut: "Cut",
    copy: "Copy",
    paste: "Paste",
    select_all: "Select All",
    fullscreen: "Enter Full Screen",
    minimize: "Minimize",
    zoom: "Zoom",
    about: "About LumiCraft",
    services: "Services",
    hide: "Hide LumiCraft",
    hide_others: "Hide Others",
    show_all: "Show All",
    settings: "Settings…",
    quit: "Quit LumiCraft",
};

/// FIX11：系统「文件」菜单命令到前端隐藏命令按钮的映射（沿用原有处理与可用性判断）。
fn menu_command_target(id: &str) -> Option<&'static str> {
    Some(match id {
        "lumicraft-home" => "home-menu-item",
        "lumicraft-open" => "open",
        "lumicraft-open-group" => "open-group",
        "lumicraft-open-folder" => "open-folder",
        "lumicraft-project-open" => "project-open",
        "lumicraft-project-save" => "project-save",
        "lumicraft-reconnect" => "menu-reconnect",
        "lumicraft-recent-saved" => "menu-recent-saved",
        _ => return None,
    })
}

/// FIX11：首选语言首项以 zh 开头用中文，其余用英文；缺失时回退中文（与界面其余文案一致）。
#[cfg(any(target_os = "macos", test))]
fn menu_text_for(preferred: Option<&str>) -> &'static MenuText {
    match preferred {
        Some(lang) if lang.to_lowercase().starts_with("zh") => &MENU_TEXT_ZH,
        Some(_) => &MENU_TEXT_EN,
        None => &MENU_TEXT_ZH,
    }
}

#[cfg(target_os = "macos")]
fn system_preferred_language() -> Option<String> {
    use objc2_foundation::NSLocale;
    let languages = NSLocale::preferredLanguages();
    languages.iter().next().map(|lang| lang.to_string())
}

fn app_menu<R: tauri::Runtime>(app: &AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    #[cfg(target_os = "macos")]
    {
        build_macos_menu(app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        tauri::menu::Menu::default(app)
    }
}

#[cfg(target_os = "macos")]
fn build_macos_menu<R: tauri::Runtime>(app: &AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};
    let text = menu_text_for(system_preferred_language().as_deref());
    let package = app.package_info();
    let config = app.config();
    let about_metadata = AboutMetadata {
        name: Some(package.name.clone()),
        version: Some(package.version.to_string()),
        copyright: config.bundle.copyright.clone(),
        authors: config.bundle.publisher.clone().map(|p| vec![p]),
        ..Default::default()
    };
    let settings = MenuItem::with_id(
        app,
        "lumicraft-settings",
        text.settings,
        true,
        Some("Cmd+,"),
    )?;
    let quit = MenuItem::with_id(app, "lumicraft-quit", text.quit, true, Some("Cmd+Q"))?;
    let app_submenu = Submenu::with_items(
        app,
        &package.name,
        true,
        &[
            &PredefinedMenuItem::about(app, Some(text.about), Some(about_metadata))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, Some(text.services))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, Some(text.hide))?,
            &PredefinedMenuItem::hide_others(app, Some(text.hide_others))?,
            &PredefinedMenuItem::show_all(app, Some(text.show_all))?,
            &PredefinedMenuItem::separator(app)?,
            &settings,
            &quit,
        ],
    )?;
    let file_submenu = Submenu::with_items(
        app,
        text.file,
        true,
        &[
            &MenuItem::with_id(app, "lumicraft-home", text.home, true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "lumicraft-open", text.open_photo, true, Some("Cmd+O"))?,
            &MenuItem::with_id(
                app,
                "lumicraft-open-group",
                text.open_group,
                true,
                None::<&str>,
            )?,
            &MenuItem::with_id(
                app,
                "lumicraft-open-folder",
                text.open_folder,
                true,
                Some("Cmd+Shift+O"),
            )?,
            &MenuItem::with_id(
                app,
                "lumicraft-project-open",
                text.project_open,
                true,
                None::<&str>,
            )?,
            &MenuItem::with_id(
                app,
                "lumicraft-project-save",
                text.project_save,
                true,
                None::<&str>,
            )?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(
                app,
                "lumicraft-reconnect",
                text.reconnect,
                true,
                None::<&str>,
            )?,
            &MenuItem::with_id(
                app,
                "lumicraft-recent-saved",
                text.recent_saved,
                true,
                None::<&str>,
            )?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, Some(text.close_window))?,
        ],
    )?;
    let edit_submenu = Submenu::with_items(
        app,
        text.edit,
        true,
        &[
            &PredefinedMenuItem::undo(app, Some(text.undo))?,
            &PredefinedMenuItem::redo(app, Some(text.redo))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, Some(text.cut))?,
            &PredefinedMenuItem::copy(app, Some(text.copy))?,
            &PredefinedMenuItem::paste(app, Some(text.paste))?,
            &PredefinedMenuItem::select_all(app, Some(text.select_all))?,
        ],
    )?;
    let view_submenu = Submenu::with_items(
        app,
        text.view,
        true,
        &[&PredefinedMenuItem::fullscreen(app, Some(text.fullscreen))?],
    )?;
    let window_submenu = Submenu::with_items(
        app,
        text.window,
        true,
        &[
            &PredefinedMenuItem::minimize(app, Some(text.minimize))?,
            &PredefinedMenuItem::maximize(app, Some(text.zoom))?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, Some(text.close_window))?,
        ],
    )?;
    let help_submenu = Submenu::with_items(app, text.help, true, &[])?;
    Menu::with_items(
        app,
        &[
            &app_submenu,
            &file_submenu,
            &edit_submenu,
            &view_submenu,
            &window_submenu,
            &help_submenu,
        ],
    )
}

#[cfg(all(test, target_os = "macos"))]
mod menu_text_tests {
    use super::{MENU_TEXT_EN, MENU_TEXT_ZH, menu_command_target, menu_text_for};

    #[test]
    fn menu_labels_follow_preferred_language() {
        let zh = menu_text_for(Some("zh-Hans-CN"));
        assert_eq!(zh.file, "文件");
        assert_eq!(zh.edit, "编辑");
        assert_eq!(zh.view, "显示");
        assert_eq!(zh.window, "窗口");
        assert_eq!(zh.help, "帮助");
        assert_eq!(zh.settings, "设置…");
        assert_eq!(zh.quit, "退出 LumiCraft");
        assert_eq!(zh.about, "关于 LumiCraft");
        assert_eq!(zh.fullscreen, "进入全屏幕");
        assert_eq!(zh.close_window, "关闭窗口");
        assert_eq!(zh.select_all, "全选");
        assert_eq!(zh.home, "返回首页");
        assert_eq!(zh.open_photo, "打开照片…");
        assert_eq!(zh.open_folder, "打开文件夹…");

        let en = menu_text_for(Some("en-US"));
        assert_eq!(en.file, "File");
        assert_eq!(en.edit, "Edit");
        assert_eq!(en.view, "View");
        assert_eq!(en.window, "Window");
        assert_eq!(en.help, "Help");
        assert_eq!(en.settings, "Settings…");
        assert_eq!(en.quit, "Quit LumiCraft");
        assert_eq!(en.about, "About LumiCraft");
        assert_eq!(en.fullscreen, "Enter Full Screen");
        assert_eq!(en.close_window, "Close Window");
        assert_eq!(en.home, "Home");
        assert_eq!(en.open_photo, "Open Photo…");

        // 其他语言回退英文，缺失回退中文。
        assert_eq!(menu_text_for(Some("ja-JP")).file, "File");
        assert_eq!(menu_text_for(None).file, MENU_TEXT_ZH.file);
        assert_eq!(menu_text_for(Some("ZH")).file, MENU_TEXT_ZH.file);
        assert_eq!(MENU_TEXT_EN.copy, "Copy");
        assert_eq!(MENU_TEXT_ZH.copy, "复制");
    }

    #[test]
    fn file_menu_commands_map_to_hidden_buttons() {
        assert_eq!(
            menu_command_target("lumicraft-home"),
            Some("home-menu-item")
        );
        assert_eq!(menu_command_target("lumicraft-open"), Some("open"));
        assert_eq!(
            menu_command_target("lumicraft-open-group"),
            Some("open-group")
        );
        assert_eq!(
            menu_command_target("lumicraft-open-folder"),
            Some("open-folder")
        );
        assert_eq!(
            menu_command_target("lumicraft-project-open"),
            Some("project-open")
        );
        assert_eq!(
            menu_command_target("lumicraft-project-save"),
            Some("project-save")
        );
        assert_eq!(
            menu_command_target("lumicraft-reconnect"),
            Some("menu-reconnect")
        );
        assert_eq!(
            menu_command_target("lumicraft-recent-saved"),
            Some("menu-recent-saved")
        );
        assert_eq!(menu_command_target("lumicraft-quit"), None);
    }
}
