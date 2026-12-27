//! V4-13 · 风格批量导入作业：Finder／选择器共用入口、逐文件报告与后台执行。
//!
//! 作业绑定开始时的档库与 LUT 库；枚举与解析在后台线程进行，逐文件提交、逐文件报告。
//! 关闭或停止只当前单文件完成；切换档库（archive epoch 变化）后剩余项不再接纳。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use serde::Serialize;

use lumicraft_io::develop_preset::{PRESET_MAX_FILE_BYTES, parse_preset};

use crate::archive::Archive;
use crate::error::ServiceError;
use crate::lut::LutLibrary;
use crate::preset_convert::convert;
use crate::style_catalog_service::{
    ReportWire, default_selected_keys, report_wires, sanitize_name,
};
use crate::{EditorService, lock};

/// 逐文件状态：等待处理 / 可用 / 重复 / 部分兼容 / 失败 / 跳过。
pub const ROW_PENDING: &str = "pending";
pub const ROW_IMPORTED: &str = "imported";
pub const ROW_DUPLICATE: &str = "duplicate";
pub const ROW_PARTIAL: &str = "partial";
pub const ROW_FAILED: &str = "failed";
pub const ROW_SKIPPED: &str = "skipped";

/// 一个文件的导入结论（wire）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleImportRow {
    /// 来源标签（相对拖入目录的路径或文件名；不含完整用户路径）。
    pub label: String,
    /// `lut` / `preset`；无法判定类别时为空。
    pub kind: String,
    pub status: String,
    /// 失败／跳过的稳定原因码；成功为空。
    pub reason: String,
    /// 可用或重复时定位到的资源 ID（重复时指向已有条目）。
    pub resource_id: String,
    pub display_name: String,
    pub short_digest: String,
    pub usable: bool,
    /// 显影预设的逐项兼容报告（含实际转换值与默认选择）。
    pub reports: Vec<ReportWire>,
}

/// 无法读取的子目录或目录级告警。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleImportWarning {
    pub label: String,
    pub reason: String,
}

/// 作业进度快照（前端轮询）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleImportStatus {
    pub job_id: u64,
    /// `enumerating` / `importing` / `done` / `stopped`。
    pub phase: String,
    pub total: usize,
    pub processed: usize,
    pub rows: Vec<StyleImportRow>,
    pub warnings: Vec<StyleImportWarning>,
    pub stopped: bool,
    pub archive_switched: bool,
}

struct ImportItem {
    abs: PathBuf,
    row_index: usize,
    kind: &'static str,
}

struct ProgressState {
    phase: String,
    rows: Vec<StyleImportRow>,
    items: Vec<ImportItem>,
    warnings: Vec<StyleImportWarning>,
    warning_paths: Vec<PathBuf>,
    archive_switched: bool,
}

/// 一次导入作业；线程与轮询共享。
pub struct StyleImportJob {
    id: u64,
    stop: AtomicBool,
    progress: Mutex<ProgressState>,
    original_paths: Vec<PathBuf>,
    archive_epoch: u64,
}

#[allow(
    clippy::missing_fields_in_debug,
    reason = "调试输出只标识作业编号，避免把用户来源路径写进日志"
)]
impl std::fmt::Debug for StyleImportJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StyleImportJob")
            .field("id", &self.id)
            .finish()
    }
}

impl StyleImportJob {
    fn new(id: u64, paths: Vec<PathBuf>, archive_epoch: u64) -> Self {
        Self {
            id,
            stop: AtomicBool::new(false),
            progress: Mutex::new(ProgressState {
                phase: "enumerating".to_string(),
                rows: Vec::new(),
                items: Vec::new(),
                warnings: Vec::new(),
                warning_paths: Vec::new(),
                archive_switched: false,
            }),
            original_paths: paths,
            archive_epoch,
        }
    }

    /// 当前进度快照。
    #[must_use]
    pub fn snapshot(&self) -> StyleImportStatus {
        let Ok(progress) = self.progress.lock() else {
            return StyleImportStatus {
                job_id: self.id,
                phase: "stopped".to_string(),
                total: 0,
                processed: 0,
                rows: Vec::new(),
                warnings: Vec::new(),
                stopped: true,
                archive_switched: false,
            };
        };
        let processed = progress
            .rows
            .iter()
            .filter(|row| row.status != ROW_PENDING)
            .count();
        StyleImportStatus {
            job_id: self.id,
            phase: progress.phase.clone(),
            total: progress.rows.len(),
            processed,
            rows: progress.rows.clone(),
            warnings: progress.warnings.clone(),
            stopped: progress.phase == "stopped",
            archive_switched: progress.archive_switched,
        }
    }

    fn stop_flag(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn set_phase(&self, phase: &str) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.phase = phase.to_string();
        }
    }

    fn push_row(&self, row: StyleImportRow) -> usize {
        let mut progress = self.progress.lock().expect("style import progress lock");
        let index = progress.rows.len();
        progress.rows.push(row);
        index
    }

    fn push_warning(&self, label: String, reason: &str, path: PathBuf) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.warnings.push(StyleImportWarning {
                label,
                reason: reason.to_string(),
            });
            progress.warning_paths.push(path);
        }
    }

    fn push_item(&self, item: ImportItem) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.items.push(item);
        }
    }

    fn update_row(&self, index: usize, row: StyleImportRow) {
        if let Ok(mut progress) = self.progress.lock()
            && let Some(slot) = progress.rows.get_mut(index)
        {
            *slot = row;
        }
    }

    fn items(&self) -> Vec<(usize, PathBuf, &'static str, String)> {
        self.progress.lock().map_or_else(
            |_| Vec::new(),
            |progress| {
                progress
                    .items
                    .iter()
                    .map(|item| {
                        (
                            item.row_index,
                            item.abs.clone(),
                            item.kind,
                            progress.rows[item.row_index].label.clone(),
                        )
                    })
                    .collect()
            },
        )
    }

    fn failed_paths(&self) -> Vec<PathBuf> {
        let Ok(progress) = self.progress.lock() else {
            return Vec::new();
        };
        progress
            .items
            .iter()
            .filter(|item| {
                progress
                    .rows
                    .get(item.row_index)
                    .is_some_and(|row| row.status == ROW_FAILED)
            })
            .map(|item| item.abs.clone())
            .collect()
    }

    fn warning_paths(&self) -> Vec<PathBuf> {
        self.progress
            .lock()
            .map_or_else(|_| Vec::new(), |progress| progress.warning_paths.clone())
    }

    fn mark_archive_switched(&self) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.archive_switched = true;
            progress.phase = "stopped".to_string();
        }
    }
}

fn pending_row(label: String, kind: &str) -> StyleImportRow {
    StyleImportRow {
        label,
        kind: kind.to_string(),
        status: ROW_PENDING.to_string(),
        reason: String::new(),
        resource_id: String::new(),
        display_name: String::new(),
        short_digest: String::new(),
        usable: false,
        reports: Vec::new(),
    }
}

fn failed_row(label: String, kind: &str, reason: String) -> StyleImportRow {
    StyleImportRow {
        label,
        kind: kind.to_string(),
        status: ROW_FAILED.to_string(),
        reason,
        resource_id: String::new(),
        display_name: String::new(),
        short_digest: String::new(),
        usable: false,
        reports: Vec::new(),
    }
}

fn supported_extension(path: &Path) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("cube") => Some("lut"),
        Some("lrtemplate" | "xmp") => Some("preset"),
        _ => None,
    }
}

fn file_name_label(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| "未命名".to_string(), str::to_string)
}

fn hidden_name(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|text| text.starts_with('.'))
}

/// 递归收集目录内的 `.cube`：跳过链接、隐藏项与无关文件；不可读子目录记告警。
fn enumerate_directory(
    job: &StyleImportJob,
    root: &Path,
    root_label: &str,
    stop_enabled: &dyn Fn() -> bool,
) {
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), root_label.to_string())];
    while let Some((dir, label)) = stack.pop() {
        if stop_enabled() {
            return;
        }
        let Ok(read) = std::fs::read_dir(&dir) else {
            job.push_warning(label, "style.import.unreadable_dir", dir);
            continue;
        };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        // 逆序压栈以保持名称升序处理。
        for entry in entries.into_iter().rev() {
            let name = entry.file_name();
            if hidden_name(&name) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                job.push_warning(
                    format!("{label}/{}", name.to_string_lossy()),
                    "style.import.unreadable",
                    path,
                );
                continue;
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                continue;
            }
            let child_label = format!("{label}/{}", name.to_string_lossy());
            if file_type.is_dir() {
                stack.push((path, child_label));
                continue;
            }
            if !file_type.is_file() || supported_extension(&path) != Some("lut") {
                continue;
            }
            let index = job.push_row(pending_row(child_label, "lut"));
            job.push_item(ImportItem {
                abs: path,
                row_index: index,
                kind: "lut",
            });
        }
    }
}

fn enumerate_inputs(job: &StyleImportJob, paths: &[PathBuf]) {
    for path in paths {
        if job.stop_flag() {
            return;
        }
        let label = file_name_label(path);
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            let _ = job.push_row(failed_row(label, "", "style.import.unreadable".to_string()));
            continue;
        };
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            let index = job.push_row(StyleImportRow {
                label,
                kind: String::new(),
                status: ROW_SKIPPED.to_string(),
                reason: "style.import.symlink".to_string(),
                resource_id: String::new(),
                display_name: String::new(),
                short_digest: String::new(),
                usable: false,
                reports: Vec::new(),
            });
            let _ = index;
            continue;
        }
        if file_type.is_dir() {
            enumerate_directory(job, path, &label, &|| job.stop_flag());
            continue;
        }
        let Some(kind) = supported_extension(path) else {
            let _ = job.push_row(failed_row(
                label,
                "",
                "style.import.unsupported_file".to_string(),
            ));
            continue;
        };
        let index = job.push_row(pending_row(label, kind));
        job.push_item(ImportItem {
            abs: path.clone(),
            row_index: index,
            kind,
        });
    }
}

fn lut_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("lut");
    let cleaned: String = stem.chars().filter(|c| !c.is_control()).take(64).collect();
    if cleaned.trim().is_empty() {
        "lut".to_string()
    } else {
        cleaned.trim().to_string()
    }
}

fn process_lut(library: &LutLibrary, abs: &Path, label: String) -> StyleImportRow {
    match library.import(abs, lut_name(abs)) {
        Ok(imported) => StyleImportRow {
            label,
            kind: "lut".to_string(),
            status: if imported.duplicate {
                ROW_DUPLICATE.to_string()
            } else {
                ROW_IMPORTED.to_string()
            },
            reason: String::new(),
            resource_id: imported.asset.asset_id,
            display_name: imported.asset.name,
            short_digest: imported.short_digest,
            usable: true,
            reports: Vec::new(),
        },
        Err(error) => {
            let reason = match &error {
                ServiceError::Cube(cube) => cube.to_string(),
                other => other.stable_code(),
            };
            failed_row(label, "lut", reason)
        }
    }
}

fn process_preset(archive: &Archive, abs: &Path, label: String) -> StyleImportRow {
    let Ok(meta) = std::fs::metadata(abs) else {
        return failed_row(label, "preset", "preset.unreadable".to_string());
    };
    if meta.len() > PRESET_MAX_FILE_BYTES {
        return failed_row(label, "preset", "preset.too_large".to_string());
    }
    let Ok(bytes) = std::fs::read(abs) else {
        return failed_row(label, "preset", "preset.unreadable".to_string());
    };
    let parsed = match parse_preset(&bytes, &label) {
        Ok(parsed) => parsed,
        Err(error) => {
            return failed_row(label, "preset", error.stable_code().to_string());
        }
    };
    let converted = convert(&parsed);
    let wires = report_wires(&converted);
    if !converted.has_usable() {
        let mut row = failed_row(label, "preset", "preset.no_usable_items".to_string());
        row.reports = wires;
        return row;
    }
    let fingerprint = crate::preset::patch_fingerprint(&converted.full_patch);
    let defaults = default_selected_keys(&wires);
    let partial = converted
        .reports
        .iter()
        .any(|report| report.compatibility == crate::preset_convert::Compatibility::Unsupported);
    let report_json = serde_json::to_string(&wires).unwrap_or_default();
    let source_note = format!("{}:{}", parsed.format.as_str(), label);
    match archive.find_preset_by_dedupe(&fingerprint, &defaults) {
        Ok(Some(existing)) => StyleImportRow {
            label,
            kind: "preset".to_string(),
            status: ROW_DUPLICATE.to_string(),
            reason: String::new(),
            resource_id: existing.id,
            display_name: existing.name,
            short_digest: String::new(),
            usable: true,
            reports: wires,
        },
        Ok(None) => {
            let base = sanitize_name(&converted.title);
            for _ in 0..3 {
                let name = match archive.unique_preset_name(&base) {
                    Ok(name) => name,
                    Err(error) => {
                        return failed_row(label, "preset", error.stable_code().to_string());
                    }
                };
                match archive.create_preset_with_meta(
                    &name,
                    &converted.full_patch,
                    &source_note,
                    &report_json,
                ) {
                    Ok(record) => {
                        return StyleImportRow {
                            label,
                            kind: "preset".to_string(),
                            status: if partial {
                                ROW_PARTIAL.to_string()
                            } else {
                                ROW_IMPORTED.to_string()
                            },
                            reason: String::new(),
                            resource_id: record.id,
                            display_name: name,
                            short_digest: String::new(),
                            usable: true,
                            reports: wires,
                        };
                    }
                    Err(crate::archive::ArchiveError::PresetDuplicate) => {}
                    Err(error) => {
                        return failed_row(label, "preset", error.stable_code().to_string());
                    }
                }
            }
            failed_row(label, "preset", "style.preset_name_race".to_string())
        }
        Err(error) => failed_row(label, "preset", error.stable_code().to_string()),
    }
}

fn run_job(
    job: &StyleImportJob,
    archive: &Weak<Archive>,
    library: &Weak<LutLibrary>,
    epoch: &AtomicU64,
    paths: &[PathBuf],
) {
    enumerate_inputs(job, paths);
    if job.stop_flag() {
        job.set_phase("stopped");
        return;
    }
    if epoch.load(Ordering::SeqCst) != job.archive_epoch {
        job.mark_archive_switched();
        return;
    }
    job.set_phase("importing");
    for (row_index, abs, kind, label) in job.items() {
        if job.stop_flag() {
            job.set_phase("stopped");
            return;
        }
        if epoch.load(Ordering::SeqCst) != job.archive_epoch {
            job.mark_archive_switched();
            return;
        }
        let row = if kind == "lut" {
            let Some(library) = library.upgrade() else {
                job.mark_archive_switched();
                return;
            };
            process_lut(&library, &abs, label)
        } else {
            let Some(archive) = archive.upgrade() else {
                job.mark_archive_switched();
                return;
            };
            process_preset(&archive, &abs, label)
        };
        job.update_row(row_index, row);
    }
    job.set_phase(if job.stop_flag() { "stopped" } else { "done" });
}

impl EditorService {
    /// 开始一次风格批量导入；路径可含文件与目录（目录只枚举 `.cube`）。
    /// 枚举与提交在后台线程进行，进度通过 [`Self::style_import_status`] 轮询。
    ///
    /// # Errors
    ///
    /// 空输入、未接入档库或后台线程无法启动。
    pub fn start_style_import(&self, paths: &[PathBuf]) -> Result<StyleImportStatus, ServiceError> {
        if paths.is_empty() {
            return Err(ServiceError::Fault("style.import.no_inputs"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("style.import.archive_detached"))?;
        let library = self
            .lut_library()
            .ok_or(ServiceError::Fault("style.import.archive_detached"))?;
        let id = self.style_import_seq.fetch_add(1, Ordering::SeqCst);
        let epoch = self.archive_epoch.load(Ordering::SeqCst);
        let job = Arc::new(StyleImportJob::new(id, paths.to_vec(), epoch));
        *lock(&self.style_import)? = Some(Arc::clone(&job));
        let worker = Arc::clone(&job);
        let epoch_handle = Arc::clone(&self.archive_epoch);
        let inputs = paths.to_vec();
        let archive = Arc::downgrade(&archive);
        let library = Arc::downgrade(&library);
        std::thread::Builder::new()
            .name("lumicraft-style-import".to_string())
            .spawn(move || run_job(&worker, &archive, &library, &epoch_handle, &inputs))
            .map_err(|_| ServiceError::Fault("style.import.worker"))?;
        Ok(job.snapshot())
    }

    /// 当前（或最近一次）导入作业的进度快照；提供 `job_id` 时只在吻合时返回。
    #[must_use]
    pub fn style_import_status(&self, job_id: Option<u64>) -> Option<StyleImportStatus> {
        let job = self
            .style_import
            .lock()
            .ok()
            .and_then(|slot| slot.clone())?;
        if job_id.is_some_and(|want| want != job.id) {
            return None;
        }
        Some(job.snapshot())
    }

    /// 请求停止：允许当前单文件完成后收尾。
    #[must_use]
    pub fn stop_style_import(&self, job_id: u64) -> bool {
        let Some(job) = self.style_import.lock().ok().and_then(|slot| slot.clone()) else {
            return false;
        };
        if job.id != job_id {
            return false;
        }
        job.stop.store(true, Ordering::SeqCst);
        true
    }

    /// 继续导入：`scope = "failed"` 重试失败文件，`"warnings"` 重试不可读子目录，
    /// `"all"` 重跑原选择（已提交项按重复安全返回）。
    ///
    /// # Errors
    ///
    /// 作业不匹配、无对应可重试项或无法启动新作业。
    pub fn retry_style_import(
        &self,
        job_id: u64,
        scope: &str,
    ) -> Result<StyleImportStatus, ServiceError> {
        let job = self
            .style_import
            .lock()
            .map_err(|_| ServiceError::Fault("style.import.lock"))?
            .clone()
            .filter(|job| job.id == job_id)
            .ok_or(ServiceError::Fault("style.import.job"))?;
        let paths = match scope {
            "failed" => job.failed_paths(),
            "warnings" => job.warning_paths(),
            "all" | "" => job.original_paths.clone(),
            _ => return Err(ServiceError::Fault("style.import.scope")),
        };
        if paths.is_empty() {
            return Err(ServiceError::Fault("style.import.nothing_to_retry"));
        }
        self.start_style_import(&paths)
    }
}
