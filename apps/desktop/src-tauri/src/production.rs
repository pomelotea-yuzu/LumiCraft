use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    BrushStroke, CropRect, EditDocument, GradientEnd, LocalRegion, ParamSet, ParamValue,
    PixelRegion, RegionGeometry, RenderTarget, RepairSpot, SourceKind, spec_for_str,
};
use lumicraft_service::{
    ArchiveNote, CancelOutcome, CommitOutcome, EditPatch, EditorService, ExportSpec, ExportStart,
    FrameMeta, GestureToken, LeaveStatus, Observation, OutputFormat, PreviewDecision, PreviewEvent,
    SaveRetryProjection, SaveState, ServiceError, SyncOutcome, SyncPrecheckRequest, SyncRequest,
    TraceContext, ViewportSignature, exit_flow::ExitKind,
};
use serde::Deserialize;
use serde_json::json;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{append_line, sanitize_name};

pub(crate) mod auto_mask;
pub(crate) mod backup;
/// V3-26 · 完整备份目录包与资源迁移命令。
pub(crate) mod bundle;
pub(crate) mod c32_trace;
pub(crate) mod compare;
/// C19 · 合成栈右栏命令。
pub(crate) mod composition;
/// V3-20 · 创意风格命令。
pub(crate) mod creative_style;
/// C28 · 离线辅助选片命令。
pub(crate) mod culling;
/// V3-06 · 选片标记与命名组图命令。
pub(crate) mod curation;
/// V4-12/10–11 · 预览诊断侧存与封包。
pub(crate) mod diagnostics;
pub(crate) mod edit;
/// V3-19 · 原生 EDR 呈现命令。
pub(crate) mod edr;
pub(crate) mod exit;
pub(crate) mod export;
/// C20 · 胶片效果命令。
pub(crate) mod film;
pub(crate) mod fix07_probe;
/// V3-05 · 文件夹浏览范围重连。
pub(crate) mod folder_reconnect;
/// V3-25 · 可选生成式处理偏好与钥匙串凭据。
pub(crate) mod generative;
/// V3-02 · 版本内历史与命名保存点命令。
pub(crate) mod history;
pub(crate) mod layer_tree;
/// V3-23 · 排版工作区命令。
pub(crate) mod layout;
/// C21 · 镜头虚化命令。
pub(crate) mod lens;
pub(crate) mod lut;
pub(crate) mod makeup;
/// V4-5.5/1.4 · 原生照片层与按需取色命令。
pub(crate) mod native_lease;
pub(crate) mod person;
pub(crate) mod photo;
/// V3-21 · 景深与动态模糊命令。
pub(crate) mod photo_blur;
/// V3-15 · 按人精修命令。
pub(crate) mod portrait;
pub(crate) mod presets;
pub(crate) mod preview;
/// C27 · 持久项目与原片重连命令。
pub(crate) mod project;
/// V3-05 · 最近使用轻量列表。
pub(crate) mod recent;
/// V3-20 · 参考图命令。
pub(crate) mod reference;
/// V3-17 · 液化、脸形与身形命令。
pub(crate) mod refine;
pub(crate) mod repair;
/// V3-26 · 资源分享包命令。
pub(crate) mod share;
pub(crate) mod skin;
pub(crate) mod variant;
pub(crate) mod warp;
pub(crate) mod workspace;

/// C12 观测默认关闭；只有显式设置这个开关才写逐帧／逐批时间行。
/// 开关不改变成像、写档或调度，只补自动化需要的同钟标记。
fn c12_trace_enabled() -> bool {
    std::env::var("LUMICRAFT_C12_TRACE").as_deref() == Ok("1")
}

/// C23 D4：只观测的 Work 拒绝申请点接缝默认关闭；打开后随诊断落有界事件。
fn c23_trace_enabled() -> bool {
    std::env::var("LUMICRAFT_C23_TRACE").as_deref() == Ok("1")
}

fn elapsed_us(origin: &Instant) -> u64 {
    origin.elapsed().as_micros() as u64
}

/// V4-5.5 · 跨进程墙钟（Unix 纪元纳秒）：诊断行与外部驱动/显示探针对齐用。
pub(crate) fn wall_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        })
}

/// V4-5.5 · 前端时钟锚点：返回 Rust 侧墙钟纳秒，前端在 invoke 前后各记一次
/// `performance.now()` 以估算 JS 单调钟与墙钟的偏移（误差 ≤ 半个往返）。
#[tauri::command]
pub fn prod_clock_anchor() -> serde_json::Value {
    json!({ "wallNs": wall_ns().to_string() })
}

/// 启动门槛：启动裁决或升级受阻时记录阶段与稳定码，所有接库入口共享这一状态。
#[derive(Debug, Clone)]
pub struct BootGate {
    pub stage: &'static str,
    pub code: String,
}

#[derive(Debug)]
pub struct ProdState {
    pub service: Arc<EditorService>,
    pub log_dir: PathBuf,
    pub export_dir: PathBuf,
    /// 应用数据目录：由 `setup` 注入（Tauri 的 `app_data_dir`），首次开图时接存档。
    data_dir: Mutex<Option<PathBuf>>,
    /// 接库失败的稳定码。未接库时编辑仍可做，但必须显式呈现"未持久化"，
    /// 不静默另起一份库冒充接回。
    archive_error: Mutex<Option<String>>,
    /// V3-27：启动裁决／升级结果门槛。受阻时 `ensure_archive` 不接库，旧库与队列保持原样。
    boot_gate: Mutex<Option<BootGate>>,
    last_error: Mutex<Option<String>>,
    /// C12 同钟探针的零点：Rust 侧所有时间都从这里起算，不跨钟相减。
    clock_origin: Arc<Instant>,
    /// V3-19：原生 EDR 呈现视图句柄（按需创建，附着到主窗口内容视图）。
    pub edr_view: Mutex<Option<lumicraft_service::edr_view::EdrView>>,
    pub edr_frame: edr::PendingFrame,
    /// V4-12：当前 EDR 视图是否正在呈现照片帧（false 时保持透明探测层）。
    pub edr_showing: AtomicBool,
    /// V4-12/9：原生 EDR 层所有者与显示代次栅栏。
    pub edr_lease: Mutex<native_lease::NativeLease>,
    /// V4-5.5/1.4：WebView 下方的原生照片层（`LUMICRAFT_PHOTO_LAYER=1` 启用）。
    pub photo_layer: Mutex<Option<lumicraft_service::photo_layer::PhotoLayer>>,
    /// V4-5.5/1.4：预览已接纳帧暂存（供原生层呈现）。
    pub photo_stage: Arc<photo::PhotoStage>,
    /// V4-12/9：原生照片层所有者与显示代次栅栏。
    pub photo_lease: Mutex<native_lease::NativeLease>,
    /// V4-05：主画布预览调度（一个执行槽 + 一个可替换待办）。
    pub preview_scheduler: Arc<preview::PreviewScheduler>,
    /// V4-12/10–11：按需预览/导出诊断侧存（有界）。
    pub diagnostics: Arc<diagnostics::DiagnosticsStore>,
    /// V4-06/1.2：本机最近工作记录仓库（串行读写与隐藏状态）。
    pub recent_store: Arc<recent::RecentStore>,
}

impl ProdState {
    #[must_use]
    pub fn new(log_dir: PathBuf, export_dir: PathBuf) -> Self {
        let service = Arc::new(EditorService::new());
        // 只在安装接口，不读取钥匙串、不联网；启动与开图保持静默。
        service
            .set_generative_credential_store(Arc::new(generative::KeychainCredentialStore::new()));
        service
            .set_generative_transport(Arc::new(lumicraft_service::CurlGenerativeTransport::new()));
        let clock_origin = Arc::new(service.observe_log().origin());
        let photo_stage = Arc::new(photo::PhotoStage::new());
        let diagnostics = Arc::new(diagnostics::DiagnosticsStore::default());
        let preview_scheduler = Arc::new(preview::PreviewScheduler::new(
            Arc::clone(&service),
            log_dir.clone(),
            Arc::clone(&clock_origin),
            Arc::clone(&photo_stage),
            Arc::clone(&diagnostics),
        ));
        Self {
            service,
            preview_scheduler,
            diagnostics,
            log_dir,
            export_dir,
            data_dir: Mutex::new(None),
            archive_error: Mutex::new(None),
            boot_gate: Mutex::new(None),
            last_error: Mutex::new(None),
            clock_origin,
            edr_view: Mutex::new(None),
            edr_frame: edr::PendingFrame::default(),
            edr_showing: AtomicBool::new(false),
            edr_lease: Mutex::new(native_lease::NativeLease::default()),
            photo_layer: Mutex::new(None),
            photo_stage,
            photo_lease: Mutex::new(native_lease::NativeLease::default()),
            recent_store: Arc::new(recent::RecentStore::new()),
        }
    }

    fn process_us(&self) -> u64 {
        elapsed_us(&self.clock_origin)
    }

    /// 接库结果：未接库时给 UI 一个可显示的稳定码，不用"detached"掩盖失败。
    pub fn archive_attach_error(&self) -> Option<String> {
        if let Some(gate) = self.boot_gate() {
            return Some(gate.code);
        }
        self.archive_error.lock().ok().and_then(|e| e.clone())
    }

    /// V3-27：启动裁决／升级受阻时的门槛状态（未受阻为 `None`）。
    pub fn boot_gate(&self) -> Option<BootGate> {
        self.boot_gate.lock().ok().and_then(|g| g.clone())
    }

    /// V4-02：启动时与重试入口共用的统一裁决：服务在同一把工作区独占锁内完成恢复与归属
    /// 裁决、升级与接库。任一阶段受阻即设置门槛并返回原因；成功则清门槛。
    pub fn run_boot_checks(&self, data_dir: &Path) -> Option<BootGate> {
        let gate = match self.service.boot_and_attach(data_dir) {
            Ok(report) => {
                let _ = append_line(
                    &self.log_dir,
                    "session.jsonl",
                    &json!({
                        "event": "archive-boot",
                        "recovered": report.recovered,
                        "upgraded": report.upgraded,
                        "attached": report.archive_attached,
                    })
                    .to_string(),
                );
                None
            }
            Err(error) => {
                let code = error.stable_code();
                let block = self.service.boot_block();
                let stage = block.as_ref().map_or("restore", |b| b.stage);
                let event = if stage == "upgrade" {
                    "archive-upgrade-blocked"
                } else {
                    "restore-boot-blocked"
                };
                let _ = append_line(
                    &self.log_dir,
                    "session.jsonl",
                    &json!({ "event": event, "code": code, "stage": stage }).to_string(),
                );
                Some(BootGate { stage, code })
            }
        };
        if let Ok(mut slot) = self.boot_gate.lock() {
            *slot = gate.clone();
        }
        if gate.is_none()
            && let Ok(mut slot) = self.archive_error.lock()
        {
            *slot = None;
        }
        gate
    }

    /// `setup` 阶段注入应用数据目录。
    pub fn set_data_dir(&self, dir: PathBuf) {
        self.service.set_model_root(dir.clone());
        self.service.set_data_root(dir.clone());
        self.recent_store.set_path(dir.join(recent::RECENT_FILE));
        if let Ok(mut slot) = self.data_dir.lock() {
            *slot = Some(dir);
        }
    }

    /// V3-05/4.1：应用数据目录根，供「最近使用」轻量列表等不放进档库的引用数据使用。
    pub(crate) fn app_data_dir(&self) -> Option<PathBuf> {
        self.data_dir.lock().ok().and_then(|d| d.clone())
    }

    /// C29：档库所在目录（`data_dir/workspace`）。空白态也能取到，供备份／恢复使用。
    pub(crate) fn workspace_dir(&self) -> Option<PathBuf> {
        self.data_dir
            .lock()
            .ok()
            .and_then(|d| d.as_ref().map(|p| p.join("workspace")))
    }

    /// 接入本机存档。已接入时幂等；第二个持有同一数据目录的进程会在锁上被拒，
    /// 拒了也不影响这一张图的编辑与导出（只是不持久化）。
    fn ensure_archive(&self) {
        if self.service.archive_attached() {
            return;
        }
        // V3-27：启动裁决或升级受阻时，正式入口共享同一门槛：不接库、不迁移、不覆盖旧库。
        if let Some(gate) = self.boot_gate() {
            if let Ok(mut slot) = self.archive_error.lock() {
                *slot = Some(gate.code);
            }
            return;
        }
        let Some(dir) = self.data_dir.lock().ok().and_then(|d| d.clone()) else {
            if let Ok(mut slot) = self.archive_error.lock() {
                *slot = Some("archive.data_dir_unavailable".to_string());
            }
            return;
        };
        if let Err(error) = self.service.attach_archive(&dir.join("workspace"))
            && let Ok(mut slot) = self.archive_error.lock()
        {
            *slot = Some(error.stable_code());
        }
        // 验收专用（与 `LUMICRAFT_AUTOTEST` 同套路）：让存档从第 2 版起写失败，
        // 真 GUI 才能确定性地走通「保存失败 → 离页被拦 → 重试／放弃」这条路径（W03）。
        if std::env::var("LUMICRAFT_VERIFY_FAULT").ok().as_deref() == Some("archive-write")
            && let Some(archive) = self.service.archive()
        {
            let _ = archive.inject_write_failure(true);
        }
    }

    fn fail(&self, error: ServiceError) -> String {
        let code = error.stable_code();
        if let Ok(mut last) = self.last_error.lock() {
            *last = Some(code.clone());
        }
        code
    }

    /// C09 D3：请求自带激活代次时，写入／发布前先核对；省略只兼容旧调用。
    fn guard_activation(&self, requested: Option<u64>) -> Result<(), ServiceError> {
        match requested {
            Some(activation) => self.service.require_activation(activation),
            None => Ok(()),
        }
    }
}

/// C05 右栏分组（设计 §1 的 1./2./3./4. 四组，顺序即呈现顺序）。
const PANEL_GROUPS: [(&str, &str, &[&str]); 5] = [
    (
        "1",
        "基础与光调",
        &[
            "exposure.ev",
            "color.temperature",
            "color.tint",
            "tone.brightness",
        ],
    ),
    (
        "2",
        "高光与暗部",
        &[
            "tone.highlights",
            "tone.shadows",
            "tone.whites",
            "tone.blacks",
        ],
    ),
    (
        "3",
        "反差与浓淡",
        &["tone.contrast", "color.vibrance", "color.saturation"],
    ),
    (
        "4",
        "质感",
        &["detail.texture", "detail.clarity", "detail.dehaze"],
    ),
    ("5", "画质", &["detail.sharpen", "detail.denoise"]),
];

/// 十四项的中文名；`key` 与 [`lumicraft_core::C05_KEYS`] 一一对应。
const PANEL_LABELS: [(&str, &str); 14] = [
    ("exposure.ev", "曝光"),
    ("color.temperature", "色温"),
    ("color.tint", "色调"),
    ("tone.brightness", "亮度"),
    ("tone.highlights", "高光"),
    ("tone.shadows", "阴影"),
    ("tone.whites", "白色色阶"),
    ("tone.blacks", "黑色色阶"),
    ("tone.contrast", "对比度"),
    ("color.vibrance", "自然饱和度"),
    ("color.saturation", "饱和度"),
    ("detail.texture", "纹理"),
    ("detail.clarity", "清晰度"),
    ("detail.dehaze", "去雾"),
];

/// 画质两项的中文名（C08）：独立于基础十四项，不进 `C05_KEYS`。
const QUALITY_LABELS: [(&str, &str); 2] = [("detail.sharpen", "锐化"), ("detail.denoise", "降噪")];

fn label_of(key: &str) -> &'static str {
    PANEL_LABELS
        .iter()
        .chain(QUALITY_LABELS.iter())
        .find(|(k, _)| *k == key)
        .map_or("", |(_, label)| *label)
}

/// 右栏参数的分组、值域、单位和适用来源由服务提供。
fn panel_specs(source: SourceKind) -> serde_json::Value {
    use lumicraft_core::{Applicability, ParamUnit};
    let mut groups = Vec::new();
    for (id, title, keys) in PANEL_GROUPS {
        let mut items = Vec::new();
        for key in keys {
            let spec = lumicraft_core::spec_for_str(key).expect("C05 key 已注册");
            let applicable = match spec.applies_to {
                Applicability::AllSources => true,
                Applicability::RawOnly => source == SourceKind::Raw,
            };
            let unit = match spec.unit {
                ParamUnit::ExposureValue => "ev",
                _ => "offset",
            };
            items.push(json!({
                "key": key,
                "label": label_of(key),
                "min": spec.min,
                "max": spec.max,
                "step": spec.step,
                // V3-03/1.3：规格自带的默认值下发，前端数值框据此显示零位与复位目标。
                "default": spec.default,
                "unit": unit,
                "applicable": applicable,
            }));
        }
        groups.push(json!({"id": id, "title": title, "items": items}));
    }
    let local: Vec<serde_json::Value> = lumicraft_core::LOCAL_PARAM_KEYS
        .iter()
        .map(|key| {
            let spec = lumicraft_core::spec_for_str(key).expect("局部 key 已注册");
            json!({
                "key": key,
                "label": label_of(key),
                "min": spec.min,
                "max": spec.max,
                "step": spec.step,
                "unit": "offset",
            })
        })
        .collect();
    // V3-14/3.1：命名蒙版的六项局部光色规格。与旧选区三项（local）分开下发，
    // 前端据此建独立控件，按蒙版 ID 读写；key/范围/单位仍出自 core 同一份规格。
    let mask_params: Vec<serde_json::Value> = lumicraft_core::MANUAL_MASK_PARAM_KEYS
        .iter()
        .map(|key| {
            let spec = lumicraft_core::spec_for_str(key).expect("蒙版参数 key 已注册");
            let unit = match spec.unit {
                ParamUnit::ExposureValue => "ev",
                _ => "offset",
            };
            json!({
                "key": key,
                "label": label_of(key),
                "min": spec.min,
                "max": spec.max,
                "step": spec.step,
                "unit": unit,
            })
        })
        .collect();
    json!({
        "sourceKind": match source {
            SourceKind::Ordinary => "ordinary",
            SourceKind::Raw => "raw",
        },
        "groups": groups,
        "discs": [],
        "local": local,
        "maskParams": mask_params,
        "lightColor": light_color_spec(),
    })
}

/// V3-08：光色段的控件规格。范围与默认值全部来自 Rust 常量，前端只消费。
fn light_color_spec() -> serde_json::Value {
    use lumicraft_core::light_color::{
        BALANCE_LIMIT_MILLI, COLOR_AXIS_LIMIT, HUE_SHIFT_MAX_DEG, MIX_DEFAULT_MILLI, MIX_MAX_MILLI,
        MIX_MIN_MILLI, SPLIT_SOFTNESS_MAX_DEG, SPLIT_WIDTH_MAX_DEG,
    };
    let axis = |label: &str| {
        json!({
            "label": label,
            "min": -i32::from(COLOR_AXIS_LIMIT),
            "max": i32::from(COLOR_AXIS_LIMIT),
            "step": 1,
            "default": 0,
        })
    };
    let hue = |label: &str| {
        json!({
            "label": label,
            "min": -i32::from(HUE_SHIFT_MAX_DEG),
            "max": i32::from(HUE_SHIFT_MAX_DEG),
            "step": 1,
            "default": 0,
        })
    };
    let groups = [
        ("baseTone", "基础明暗"),
        ("vibranceSaturation", "浓淡"),
        ("curves", "曲线"),
        ("split", "分色"),
        ("grading", "分级"),
        ("texture", "质感"),
    ]
    .into_iter()
    .map(|(id, label)| json!({ "id": id, "label": label, "defaultEnabled": true }))
    .collect::<Vec<_>>();
    let zones = [
        ("total", "总体"),
        ("shadows", "阴影"),
        ("midtones", "中间调"),
        ("highlights", "高光"),
    ]
    .into_iter()
    .map(|(id, label)| {
        json!({
            "id": id,
            "label": label,
            "hueShift": hue("色相"),
            "saturation": axis("饱和度"),
            "lightness": axis("明度"),
        })
    })
    .collect::<Vec<_>>();
    json!({
        "groups": groups,
        "split": {
            "centerHueDeg": { "label": "中心色相", "min": 0, "max": 360, "step": 1, "default": 0 },
            "widthDeg": { "label": "范围宽度", "min": 0, "max": SPLIT_WIDTH_MAX_DEG, "step": 1, "default": 0 },
            "softnessDeg": { "label": "软过渡", "min": 0, "max": SPLIT_SOFTNESS_MAX_DEG, "step": 1, "default": 0 },
            "hueShift": hue("色相"),
            "saturation": axis("饱和度"),
            "lightness": axis("明度"),
        },
        "grading": {
            "zones": zones,
            "balanceMilli": { "label": "平衡", "min": -BALANCE_LIMIT_MILLI, "max": BALANCE_LIMIT_MILLI, "step": 10, "default": 0 },
            "mixMilli": { "label": "混合", "min": MIX_MIN_MILLI, "max": MIX_MAX_MILLI, "step": 10, "default": MIX_DEFAULT_MILLI },
        },
        "mono": {
            "label": "黑白混色",
            "bands": lumicraft_core::HueBand::ALL.iter().map(|band| band.as_str()).collect::<Vec<_>>(),
            "weight": axis("灰度权重"),
        },
        "lumaCurveChannel": "luma",
    })
}

/// C05：返回当前源的右栏规格；没有会话时明确报 `no_session`。
///
/// # Errors
///
/// 尚未打开照片。
#[tauri::command]
pub fn prod_panel_specs(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let info = state
        .service
        .open_info()
        .ok_or_else(|| "no_session".to_string())?;
    Ok(panel_specs(info.source_kind))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendTraceReq {
    /// 只允许 ipc / draw 两个跨进程阶段。
    pub event: String,
    pub source_id: String,
    pub seq: u64,
    pub micros: u64,
    pub detail: String,
}

fn save_state_json(state: &SaveState) -> serde_json::Value {
    #[allow(
        clippy::match_same_arms,
        reason = "两种未落定形态的文案不同，但结构一致"
    )]
    match state {
        SaveState::Detached => json!({"state": "detached", "revision": null}),
        SaveState::Saved { revision } => json!({"state": "saved", "revision": revision}),
        SaveState::Unsaved { revision } => json!({"state": "unsaved", "revision": revision}),
        SaveState::Saving { revision } => json!({"state": "saving", "revision": revision}),
        SaveState::Failed { revision, code } => {
            json!({"state": "failed", "revision": revision, "code": code})
        }
    }
}

pub(crate) fn save_retry_json(retry: Option<&SaveRetryProjection>) -> serde_json::Value {
    match retry {
        Some(value) => serde_json::to_value(value).unwrap_or(serde_json::Value::Null),
        None => json!(null),
    }
}

fn note_json(note: &Option<ArchiveNote>) -> serde_json::Value {
    match note {
        None => json!(null),
        Some(ArchiveNote::Restored { revision }) => json!({"kind":"restored","revision":revision}),
        Some(ArchiveNote::Fresh) => json!({"kind":"fresh"}),
        Some(ArchiveNote::SourceChanged { records }) => {
            json!({"kind":"source-changed","records":records})
        }
        Some(ArchiveNote::Incompatible(reason)) => {
            json!({"kind":"incompatible","reason": reason.stable_code()})
        }
        Some(ArchiveNote::Detached) => json!({"kind":"detached"}),
    }
}

fn document_json(doc: &EditDocument) -> serde_json::Value {
    serde_json::to_value(doc).ok().unwrap_or_default()
}

/// 两种禁编辑成因分开报：UI 要按「比较和离页互不解除」锁控件（B04）。
fn freeze_json(service: &lumicraft_service::EditorService) -> serde_json::Value {
    json!({
        "leave": service.leave_frozen(),
        "compare": service.compare_frozen(),
        "edit": service.edit_frozen(),
    })
}

/// 只作测试的启动提示：`LUMICRAFT_AUTOOPEN` 指一张原片，让真 GUI 取证不必穿越
/// 系统文件面板（CGEvent 键盘在 Go-to 工作表里不可达）。前端仍走同一个 `prod_open`。
/// `LUMICRAFT_DEV=1` 时前端才显示原型跳转与诊断取证入口（UI01 D1：不与用户主操作同层）。
#[tauri::command]
pub fn prod_boot_hint() -> serde_json::Value {
    json!({
        "autoOpen": std::env::var("LUMICRAFT_AUTOOPEN").unwrap_or_default(),
        // 自动化只注入路径；选图、清单、接纳与校验仍走与面板相同的 prod_workspace_open。
        "autoWorkspace": std::env::var("LUMICRAFT_AUTOWORKSPACE").unwrap_or_default(),
        // V3-05 真 GUI：以 `LUMICRAFT_AUTOBROWSE` 从正式入口注入浏览范围，
        // 前端仍走同一 `prod_browse_open`（不绕过验源/清单/配对）。
        "autoBrowse": std::env::var("LUMICRAFT_AUTOBROWSE").unwrap_or_default(),
        // V3-05 真 GUI：预置「最近使用重连」的目标目录，绕过自动化不可达的原生面板；
        // 只注入路径字符串，核对/验源/条件写仍走同一 prod_folder_reconnect_plan/relink。
        "relinkRoot": std::env::var("LUMICRAFT_RELINK_ROOT").unwrap_or_default(),
        // V4-06/2.4：预置「照片卡片重新定位」的候选路径，绕过自动化不可达的原生面板；
        // 只注入路径字符串，内容核验、占用核对与档库换绑仍走同一服务命令。
        "relinkPhoto": std::env::var("LUMICRAFT_RELINK_PHOTO").unwrap_or_default(),
        "dev": std::env::var("LUMICRAFT_DEV").as_deref() == Ok("1"),
        // V4-01/3.2：切换诊断仅在本次运行显式启用时写入本机日志。
        "diagnostics": std::env::var("LUMICRAFT_DIAGNOSTICS").as_deref() == Ok("1"),
        // V4-5.5/1.4：原生照片层（WebView 下方）与按需取色探针。
        "photoLayer": photo::photo_layer_enabled(),
        "canvasProbe": photo::canvas_probe_enabled(),
        "c12Trace": c12_trace_enabled(),
        // C29 T11：真 GUI 主串预置路径，绕过自动化不可达的原生文件面板；仍走同一服务命令。
        "c29BackupSave": std::env::var("LUMICRAFT_C29_BACKUP_SAVE").unwrap_or_default(),
        "c29BackupOpen": std::env::var("LUMICRAFT_C29_BACKUP_OPEN").unwrap_or_default(),
        // V3-02 真 GUI：预置 `.lcedit` 另存／导入路径，绕过自动化不可达的原生面板；仍走同一服务命令。
        "lceditSave": std::env::var("LUMICRAFT_LCEDIT_SAVE").unwrap_or_default(),
        "lceditOpen": std::env::var("LUMICRAFT_LCEDIT_OPEN").unwrap_or_default(),
        "lceditName": std::env::var("LUMICRAFT_LCEDIT_NAME").unwrap_or_default(),
        // C23 T03 阶段 A：真 GUI 混合串预置导出目录，绕过自动化不可达的原生目录面板。
        // 只注入目录字符串，清单／接纳／校验/出片仍走同一 pickDirectory → prod_export_begin；
        // 默认空（关闭），未设置时前端照常调用原生面板。
        "c23ExportDir": std::env::var("LUMICRAFT_C23_EXPORT_DIR").unwrap_or_default(),
        // V3-27 真 GUI：预置排版整幅出片目录，绕过自动化不可达的原生目录面板；
        // 只注入目录字符串，冻结／求值／无覆盖发布仍走 prod_layout_export_start。
        "layoutExportDir": std::env::var("LUMICRAFT_LAYOUT_EXPORT_DIR").unwrap_or_default(),
        // V3-27 真 GUI：完整备份恢复的承载原片目录与迁移续跑目录（绕过原生面板，仍走同一命令）。
        "v326OriginalsDir": std::env::var("LUMICRAFT_V326_ORIGINALS_DIR").unwrap_or_default(),
        "v326MigrationDir": std::env::var("LUMICRAFT_V326_MIGRATION_DIR").unwrap_or_default(),
        "v326BundlePublish": std::env::var("LUMICRAFT_V326_BUNDLE_PUBLISH").unwrap_or_default(),
        "v326BundleOpen": std::env::var("LUMICRAFT_V326_BUNDLE_OPEN").unwrap_or_default(),
        // V4-02 真 GUI：预置迁移新目标目录（绕过原生面板，仍先走 plan_target 预览再确认）。
        "v402MigrationDir": std::env::var("LUMICRAFT_V402_MIGRATION_DIR").unwrap_or_default(),
        // V4-02 真 GUI：预置重连入口的新原片路径（绕过原生面板，仍走 prod_project_reconnect 验真重连）。
        "v402ReconnectFile": std::env::var("LUMICRAFT_V402_RECONNECT_FILE").unwrap_or_default(),
        // FIX08/D2：真 GUI 主串预置本机素材路径与意图，绕过自动化不可达的原生文件面板；
        // 只注入路径字符串，验真／受管发布／重连条件写仍走同一 prod_composition_import／relink。
        "fix08Asset": std::env::var("LUMICRAFT_FIX08_ASSET").unwrap_or_default(),
        "fix08AssetIntent": std::env::var("LUMICRAFT_FIX08_ASSET_INTENT").unwrap_or_default(),
    })
}

/// V4-06/3.1：把原生窗口（含 macOS 标题栏与红黄绿按钮）外观同步到界面外观。
/// `system` 交回系统默认，浅色/深色显式固定，避免浅色界面配深色标题栏。
#[tauri::command]
pub fn prod_set_window_theme(app: AppHandle, mode: String) -> Result<(), String> {
    let theme = match mode.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    };
    if let Some(window) = app.get_webview_window("main") {
        window.set_theme(theme).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// V3-27：启动门槛状态。受阻时启动页与备份恢复入口据此显示原因和可重试操作。
#[tauri::command]
pub fn prod_boot_status(state: State<'_, ProdState>) -> serde_json::Value {
    match state.boot_gate() {
        Some(gate) => {
            let block = state.service.boot_block();
            json!({
                "blocked": true,
                "stage": gate.stage,
                "code": gate.code,
                "reason": block.as_ref().map(|b| b.code),
                "locations": block.as_ref().map(|b| b.locations.clone()).unwrap_or_default(),
                "archiveAttached": state.service.archive_attached(),
            })
        }
        None => json!({
            "blocked": false,
            "archiveAttached": state.service.archive_attached(),
        }),
    }
}

/// V3-27：从正式入口重试启动裁决与升级。成功后后续入口可正常接库。
#[tauri::command]
pub fn prod_boot_retry(state: State<'_, ProdState>) -> serde_json::Value {
    let Some(dir) = state.app_data_dir() else {
        return json!({
            "blocked": true,
            "stage": "data",
            "code": "archive.data_dir_unavailable",
        });
    };
    match state.run_boot_checks(&dir) {
        Some(gate) => json!({
            "blocked": true,
            "stage": gate.stage,
            "code": gate.code,
        }),
        None => json!({
            "blocked": false,
            "archiveAttached": state.service.archive_attached(),
        }),
    }
}

/// 当前文档（重开回显与调试用）。
#[tauri::command]
pub fn prod_document(state: State<'_, ProdState>) -> Option<serde_json::Value> {
    state.service.document().map(|d| document_json(&d))
}

/// 当前草稿文档（V3-11）：面板段替换写的是草稿，画布绘制据此定位目标蒙版。
/// 只读投影，不写编辑、不进存档。
#[tauri::command]
pub fn prod_draft_document(state: State<'_, ProdState>) -> Option<serde_json::Value> {
    state.service.draft_document().map(|d| document_json(&d))
}

/// 提交当前隐式草稿（V3-11）：进入画布绘制前把面板建立的蒙版段落为确认基线，
/// 否则隐式手势仍占用账本，画布的显式手势补丁会被 `service.gesture.owned` 拒绝。
/// 读取当前范围候选的覆盖预览（V3-11 候选覆盖对照）。只读，不写编辑、不进存档。
/// V4-16：按请求代次核对，迟到请求不发布到新候选。
#[tauri::command]
pub fn prod_range_candidate_preview(
    state: State<'_, ProdState>,
    request_id: Option<String>,
) -> Result<serde_json::Value, String> {
    let preview = state.service.range_candidate_preview(request_id.as_deref());
    Ok(match preview {
        Some(p) => json!({
            "requestId": p.request_id,
            "rgba": p.rgba, "width": p.width, "height": p.height,
            "rect": [p.rect_x0, p.rect_y0, p.rect_x1, p.rect_y1],
        }),
        None => {
            json!({ "requestId": "", "rgba": [], "width": 0, "height": 0, "rect": [0, 0, 0, 0] })
        }
    })
}

/// 生成命名蒙版的最终覆盖权重预览（V3-11 黑白/彩色覆盖显示）。
/// 返回紧凑 RGBA 与网格尺寸；与成像共用 CompiledMasks 求值器。
#[tauri::command]
pub fn prod_paint_mask_protection(
    state: State<'_, ProdState>,
    mask_id: u32,
    stroke: lumicraft_core::BrushStroke,
    activation: u64,
) -> Result<serde_json::Value, String> {
    let object = state
        .service
        .paint_mask_protection(mask_id, &stroke, activation)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(object).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn prod_freeze_mask_for_repair(
    state: State<'_, ProdState>,
    mask_id: u32,
    activation: u64,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(activation))
        .map_err(|error| state.fail(error))?;
    let object = state
        .service
        .freeze_mask_for_repair(mask_id)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(object).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn prod_mask_overlay(
    state: State<'_, ProdState>,
    mode: Option<String>,
    mask_index: Option<usize>,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .mask_overlay(mode.as_deref().unwrap_or("gray"), mask_index)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "rgba": overlay.rgba,
        "width": overlay.width,
        "height": overlay.height,
    }))
}

/// V4-16/6：按呈现帧可见网格与几何／形变逆映射生成蒙版覆盖视图。
#[tauri::command]
pub async fn prod_mask_overlay_view(
    state: State<'_, ProdState>,
    spec: lumicraft_service::mask_overlay::MaskOverlayViewSpec,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(spec.activation))
        .map_err(|e| state.fail(e))?;
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.mask_overlay_view(&spec))
        .await
        .map_err(|e| format!("mask.overlay_view.join: {e}"))?;
    let view = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|e| format!("mask.overlay_view: {e}"))
}

/// V4-16/6：把范围候选按呈现帧可见网格渲染成对齐覆盖（彩色）。
#[tauri::command]
pub async fn prod_range_candidate_view_overlay(
    state: State<'_, ProdState>,
    request_id: String,
    spec: lumicraft_service::mask_overlay::MaskOverlayViewSpec,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(spec.activation))
        .map_err(|e| state.fail(e))?;
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || {
        service.range_candidate_view_overlay(&request_id, &spec)
    })
    .await
    .map_err(|e| format!("range.view_overlay.join: {e}"))?;
    let view = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|e| format!("range.view_overlay: {e}"))
}

#[tauri::command]
pub fn prod_commit_draft(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let before = state.service.revision();
    match state.service.commit() {
        Ok(snapshot) => Ok(json!({
            "revision": snapshot.revision,
            "changed": before.is_none_or(|r| r != snapshot.revision),
            "document": document_json(&state.service.document().unwrap_or_default()),
        })),
        Err(e) => Err(state.fail(e)),
    }
}

/// 保存失败后重试同一版。
#[tauri::command]
pub fn prod_save_retry(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.retry_save().map_err(|e| state.fail(e))?;
    Ok(save_state_json(
        &state.service.flush_saves(std::time::Duration::from_secs(5)),
    ))
}

/// UI04：就地重试只认状态投影里的一次性凭据；不等待事务、不写终态。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalRetryRequest {
    pub token: u64,
    pub activation: u64,
}

#[tauri::command]
pub fn prod_save_retry_local(
    state: State<'_, ProdState>,
    req: LocalRetryRequest,
) -> Result<serde_json::Value, String> {
    let revision = state
        .service
        .retry_save_exact(req.token, req.activation)
        .map_err(|e| state.fail(e))?;
    Ok(json!({"accepted": true, "revision": revision}))
}

fn leave_json(status: &LeaveStatus) -> serde_json::Value {
    match status {
        LeaveStatus::Free => json!({"status": "free"}),
        LeaveStatus::Waiting { revision } => json!({"status": "waiting", "revision": revision}),
        LeaveStatus::Blocked { revision, code } => {
            json!({"status": "blocked", "revision": revision, "code": code})
        }
        LeaveStatus::NoSession => json!({"status": "no-session"}),
    }
}

/// 换图／退出前询问能否离开（同时取消草稿并冻结提交）。
#[tauri::command]
pub fn prod_leave_request(state: State<'_, ProdState>) -> serde_json::Value {
    leave_json(&state.service.request_leave())
}

/// 离页轮询的返回形状：状态词表与 `leave_json` 一致，前端只按 `status` 分支。
fn leave_poll_json(
    save: &SaveState,
    dirty: bool,
    frozen: bool,
    revision: Option<u64>,
    work_pending: bool,
    work_in_flight: bool,
) -> serde_json::Value {
    let status = if !dirty {
        "free"
    } else if matches!(save, SaveState::Failed { .. }) {
        "blocked"
    } else if work_pending || work_in_flight {
        "waiting"
    } else {
        "blocked"
    };
    json!({
        "status": status,
        "save": save_state_json(save),
        "dirty": dirty,
        "frozen": frozen,
        "revision": revision,
        "workPending": work_pending,
        "workInFlight": work_in_flight,
    })
}

/// 离页被拦下之后的轮询：不再重复请求离页，只回当前落定情况与会话是否仍冻结。
#[tauri::command]
pub fn prod_leave_poll(state: State<'_, ProdState>) -> serde_json::Value {
    let save = state.service.save_view();
    let mut out = leave_poll_json(
        &save.state,
        state.service.has_unsaved_edits(),
        state.service.leave_frozen(),
        save.revision,
        save.pending,
        save.in_flight,
    );
    // `frozen` 只表示离页成因；对比成因是否仍在要单独看（B04）。
    out["freeze"] = freeze_json(&state.service);
    out
}

/// 明确放弃／落定后由前端请求真正关窗。这条路径仍会过 `CloseRequested`，
/// 但那时的离页判定已经是可放行，不会自锁。
#[tauri::command]
pub fn prod_close_window(app: AppHandle) -> Result<serde_json::Value, String> {
    app.get_webview_window("main")
        .ok_or_else(|| "service.fault.no_window".to_string())?
        .close()
        .map_err(|_| "service.fault.close_failed".to_string())?;
    Ok(json!({"status": "closing"}))
}

/// 取消离页，恢复编辑。
#[tauri::command]
pub fn prod_leave_cancel(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.cancel_leave().map_err(|e| state.fail(e))?;
    // 停在「前」时取消离页并不恢复编辑：把权威成因回给前端，别用它自己的布尔位猜。
    Ok(json!({
        "status": if state.service.edit_frozen() { "frozen" } else { "editing" },
        "freeze": freeze_json(&state.service),
    }))
}

/// 明确放弃：移除未开写的待办，等待在途落定，不回滚已提交事务。
#[tauri::command]
pub fn prod_leave_give_up(state: State<'_, ProdState>) -> serde_json::Value {
    let outcome = state.service.give_up_and_leave();
    json!({"removed": outcome.removed, "inFlight": outcome.in_flight})
}

/// 离页结论 → 是否放行关窗。只有"可以直接走"才放行，其它一律留在当前页。
#[derive(Debug, PartialEq, Eq)]
enum CloseAction {
    Allow,
    Prevent,
}

fn close_action(verdict: &LeaveStatus) -> CloseAction {
    match verdict {
        LeaveStatus::Free | LeaveStatus::NoSession => CloseAction::Allow,
        LeaveStatus::Waiting { .. } | LeaveStatus::Blocked { .. } => CloseAction::Prevent,
    }
}

/// 2.3：窗口关闭的**权威**拦截点。JS 的 `beforeunload` 只能提示、拦不住窗口销毁，
/// 因此放行与否只在这里判：拦下时保持会话冻结并把三态推给前端（`prod-leave`），
/// 放行时才收尾存档并释放工作区锁。判定与结论都落一行日志，供真 GUI 复核。
pub fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    let Some(state) = window.try_state::<ProdState>() else {
        return;
    };
    match event {
        tauri::WindowEvent::CloseRequested { api, .. } => {
            // C22 D4：先过任务门。有在办出片只拦截并发信，等待/停止/留下由前端选择，
            // 原保存门在任务落定后再异步接上；原生回调不同步等待任务或保存。
            let active = state.service.exit_active_batch_id();
            let prior = state.service.exit_verdict();
            if prior.status == "granted" {
                // 只有工作区已经释放的本轮回入会获得许可。
                return;
            }
            if active.is_some()
                || state.service.export_busy()
                || !matches!(prior.status, "idle" | "stayed")
            {
                let exit_verdict = state.service.begin_exit(ExitKind::WindowClose, active);
                api.prevent_close();
                exit::trace(&state, "native-window-request", &exit_verdict);
                if exit_verdict.status == "need-choice"
                    || prior.generation != exit_verdict.generation
                {
                    let _ = window.emit("prod-exit", exit_verdict);
                }
                return;
            }
            let verdict = state.service.request_leave();
            let payload = leave_json(&verdict);
            let _ = append_line(
                &state.log_dir,
                "production.jsonl",
                &json!({
                    "event": "close-request",
                    "status": payload["status"].as_str().unwrap_or_default(),
                    "revision": payload["revision"].as_u64(),
                    "code": payload["code"].as_str(),
                })
                .to_string(),
            );
            let _ = window.emit("prod-leave", payload);
            if close_action(&verdict) == CloseAction::Allow {
                // 放行前先把写入线程与存档收尾，锁不跟着窗口一起悬着。
                let _ = state.service.close_archive();
            } else {
                api.prevent_close();
            }
        }
        tauri::WindowEvent::Destroyed => {
            // 未经 CloseRequested 的销毁路径（如退出进程）同样释放工作区锁；幂等。
            let _ = state.service.close_archive();
        }
        // V3-03/3.4：像素比例变化（换到不同缩放的屏幕 / 系统改分辨率）由原生窗口层捕获，
        // 合并连续通知后推给前端重新探测色域并重取帧。前端据此推进显示代次，旧帧被拒。
        tauri::WindowEvent::ScaleFactorChanged { .. } => {
            static LAST_EMIT_MS: AtomicU64 = AtomicU64::new(0);
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let last = LAST_EMIT_MS.load(Ordering::Relaxed);
            // 150ms 合并：换屏常连发多次配置通知，只让前端重取一次。
            if now_ms.saturating_sub(last) >= 150
                && LAST_EMIT_MS
                    .compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                let _ = window.emit("prod-display-change", json!({ "scaleFactorChanged": true }));
            }
        }
        // V4-06/3.1：跟随系统外观时由原生窗口层捕获系统主题变化。
        tauri::WindowEvent::ThemeChanged(theme) => {
            let dark = matches!(theme, tauri::Theme::Dark);
            let _ = window.emit("prod-system-theme", json!({ "dark": dark }));
        }
        _ => {}
    }
}

/// 「前」对比：进入时取消草稿并禁编辑，退出不写修订。
#[tauri::command]
pub fn prod_compare_enter(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let frozen = state.service.enter_compare().map_err(|e| state.fail(e))?;
    Ok(json!({
        "document": document_json(&frozen),
        "renderGeneration": state.service.render_generation(),
        "editContext": state.service.edit_context(),
        "freeze": freeze_json(&state.service),
    }))
}

#[tauri::command]
pub fn prod_compare_exit(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.exit_compare().map_err(|e| state.fail(e))?;
    Ok(json!({
        "status": "editing",
        "renderGeneration": state.service.render_generation(),
        // 退出同样回传权威文档：进入「前」时草稿被取消，页面不能继续拿旧候选值回填控件。
        "document": state.service.document().map(|d| document_json(&d)),
        "freeze": freeze_json(&state.service),
    }))
}

/// C32-01 实机等待链取证：环境开关关闭时直接报稳定码，产品默认路径不可达。
#[tauri::command]
pub fn prod_c32_contention_trace(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    c32_trace::trace_contention(&state)
}

/// 6.3：缓存、预算与阶段汇总。字段都是计数／短标识，不含路径与原片信息。
#[tauri::command]
pub fn prod_diagnostics(state: State<'_, ProdState>) -> serde_json::Value {
    let cache = state.service.cache_stats();
    let budget = state.service.budget_snapshot();
    let summary = state.service.trace_summary();
    // C23 D4 / Q-009：开关打开时带出有界的 Work 拒绝申请点（站点／字节／在用／上限／
    // 稳定码，均为受控值）。默认关闭，不影响产品路径，也不改成像与写档。
    let c23_rejects: Vec<serde_json::Value> = if c23_trace_enabled() {
        state
            .service
            .trace_events()
            .into_iter()
            .filter(|event| event.stage == "work.reject")
            .rev()
            .take(64)
            .map(|event| {
                json!({ "detail": event.detail, "seq": event.seq, "taskId": event.task_id })
            })
            .collect()
    } else {
        Vec::new()
    };
    // C23 D3：逐项绝对时钟事件（领取/发布/失败），同一门控，有界。
    let c23_events: Vec<serde_json::Value> = if c23_trace_enabled() {
        state
            .service
            .observe_log()
            .events()
            .iter()
            .rev()
            .take(128)
            .map(|event| serde_json::to_value(event).unwrap_or_default())
            .collect()
    } else {
        Vec::new()
    };
    // C33 T08: actual execution plus accepted/published boundary; preserve both
    // sides of each identity pair in the bounded diagnostic snapshot.
    let c33_lens_exec: Vec<serde_json::Value> = if c23_trace_enabled() {
        state
            .service
            .trace_events()
            .into_iter()
            .filter(|event| {
                matches!(
                    event.stage,
                    "lens-exec"
                        | "lens-bypass"
                        | "lens-unverified"
                        | "lens-accepted"
                        | "lens-published"
                )
            })
            .rev()
            .take(128)
            .filter_map(|event| {
                let receipt: serde_json::Value = serde_json::from_str(&event.detail).ok()?;
                Some(json!({"stage": event.stage, "sourceId": event.source_id,
                            "seq": event.seq, "taskId": event.task_id, "receipt": receipt}))
            })
            .collect()
    } else {
        Vec::new()
    };
    let task_ledger = state.service.ledger();
    let ledger_events = task_ledger.events();
    let ledger_seen = ledger_events
        .last()
        .map_or(0, |event| event.seq.saturating_add(1));
    // C32-01 实机等待链：开关打开时借这次诊断调用，在同一进程／同一账本上跑一次
    // 受控工作位争用并把链读回；默认关闭，不影响产品路径，也不改成像与写档。
    let contention_trace = if std::env::var("LUMICRAFT_C32_TRACE").as_deref() == Ok("1") {
        c32_trace::trace_contention(&state).ok()
    } else {
        None
    };
    let out = json!({
        "event": "diag",
        "source": state.service.open_info().map(|i| i.source_id),
        "revision": state.service.committed().map(|s| s.revision),
        "imagingId": state.service.committed().map(|s| s.imaging_id()),
        "freeze": freeze_json(&state.service),
        "cache": {
            "hits": cache.hits, "misses": cache.misses,
            "evictions": cache.evictions, "inserts": cache.inserts,
            "skipped": cache.skipped, "bytes": cache.bytes,
        },
        "budget": {
            "source": budget.source, "work": budget.work,
            "previewFrame": budget.preview_frame, "ipcCopy": budget.ipc_copy,
            "encode": budget.encode, "exportSlot": budget.export_slot,
            "peakWork": budget.peak_work, "peakFrame": budget.peak_frame,
            "peakIpcCopy": budget.peak_ipc,
            "rejects": budget.rejects,
        },
        "stages": serde_json::to_value(summary).unwrap_or_default(),
        // C32-04：同一诊断快照带一段有界任务账本，字段全为受控值，供实机核对等待、
        // 归还、准入与终态。丢弃计数与缺段标记让证据缺段可见，不靠汇总补签。
        "taskLedger": {
            "seen": ledger_seen,
            "dropped": task_ledger.dropped(),
            "gapSinceBoot": task_ledger.has_gap_since(0),
            "tail": ledger_events.iter().rev().take(1024).collect::<Vec<_>>(),
        },
        "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
        "ipcClockScope": lumicraft_service::IPC_BOUNDARY,
        "archiveAttached": state.service.archive_attached(),
        "archiveAttachError": state.archive_attach_error(),
        "c12Trace": c12_trace_enabled(),
        "c23RejectSites": c23_rejects,
        "c23Events": c23_events,
        "c23WorkIntervals": state.service.observe_log().work_intervals(),
        "c33LensExec": c33_lens_exec,
        "c32ContentionTrace": contention_trace,
        "lastError": state.last_error.lock().map_or(None, |e| e.clone()),
    });
    // 光把诊断回给前端，自动化与事后复核就只能靠截屏读字；同一份快照落一行，
    // W07 的预算租约与缓存驻留才有可复跑的出处。
    let _ = append_line(&state.log_dir, "production.jsonl", &out.to_string());
    out
}

/// T20：GUI 自动化的落点几何。窗口内容区原点由 Rust 权威给出（AX 树不提供 frame），
/// 页面元素矩形由前端测量；同一行落盘后，外部指针落点才能被独立换算与复核。
#[tauri::command]
pub fn prod_gui_geometry(
    state: State<'_, ProdState>,
    window: tauri::WebviewWindow,
    geometry: serde_json::Value,
) -> Result<serde_json::Value, String> {
    if geometry.to_string().len() > 4096 {
        return Err("geometry_too_large".to_string());
    }
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let origin = window
        .inner_position()
        .map(|p| p.to_logical::<f64>(scale))
        .map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map(|s| s.to_logical::<f64>(scale))
        .map_err(|e| e.to_string())?;
    let out = json!({
        "event": "geometry",
        "window": {
            "x": origin.x, "y": origin.y,
            "width": size.width, "height": size.height,
            "scale": scale,
        },
        "dom": geometry,
        "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
    });
    append_line(&state.log_dir, "production.jsonl", &out.to_string())?;
    Ok(out)
}

/// 6.3：前端只回传 ipc/draw 两个时间点和脱敏细节，不回传像素或路径。
#[tauri::command]
pub fn prod_record_frontend(
    state: State<'_, ProdState>,
    req: FrontendTraceReq,
) -> Result<(), String> {
    if !matches!(req.event.as_str(), "ipc" | "draw") {
        return Err("event must be ipc or draw".to_string());
    }
    if req.source_id.len() > 64 || req.detail.len() > 128 || req.detail.contains('/') {
        return Err("unsanitized frontend trace".to_string());
    }
    state.service.trace().emit(
        if req.event == "ipc" { "ipc" } else { "draw" },
        TraceContext::source(req.source_id.clone()).with_seq(req.seq),
        req.micros,
        &req.detail,
    );
    append_line(
        &state.log_dir,
        "production.jsonl",
        &json!({
            "event": req.event, "source": req.source_id, "seq": req.seq,
            "micros": req.micros, "detail": req.detail,
        })
        .to_string(),
    )
}

/// FIX02 只观测探针：把前端同一单调时钟上的输入／覆盖／候选／出帧串进独立日志。
/// 不参与调度，不改变成像；测量行不串行阻塞调用方（前端 fire-and-forget）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fix02TraceReq {
    /// 固定事件名白名单，避免调试开关之外的内容落盘。
    pub event: String,
    pub intent: u64,
    pub seq: u64,
    pub generation: u64,
    /// performance.now() × 1000，微秒整数。
    pub t: u64,
    /// 该事件的脱敏细节（JSON 字符串），不含路径与像素。
    pub detail: String,
}

#[tauri::command]
pub fn prod_fix02_trace(state: State<'_, ProdState>, req: Fix02TraceReq) -> Result<(), String> {
    const EVENTS: [&str; 12] = [
        "gesture",
        "input",
        "target",
        "overlay",
        "candidate",
        "preview",
        "draw",
        "compare-draw",
        "finish",
        "cancel",
        "clock",
        "sample",
    ];
    if !EVENTS.contains(&req.event.as_str()) {
        return Err("event not allowed".to_string());
    }
    if req.event == "compare-draw" && !c23_trace_enabled() {
        return Ok(());
    }
    if req.detail.len() > 768 || req.detail.contains('\n') || req.detail.contains('\r') {
        return Err("invalid fix02 trace detail".to_string());
    }
    append_line(
        &state.log_dir,
        "fix02-trace.jsonl",
        &json!({
            "event": req.event, "intent": req.intent, "seq": req.seq,
            "generation": req.generation, "t": req.t, "wallNs": wall_ns(),
            "detail": req.detail,
        })
        .to_string(),
    )
}

/// C31/T08：前端原始 invoke Promise 收全包后按请求身份归还帧 IPC 租约。
/// 重复归还返回 false（幂等）；错身份不能释放别人的包。
#[tauri::command]
pub fn prod_frame_ack(state: State<'_, ProdState>, key: String) -> bool {
    state.service.release_frame(&key)
}

/// V3-01/R2：预览超时后的服务端仲裁。只对**已经交给传输层**（`hold_frame` 登记到
/// frame_ledger）、且超过窗口仍未 ACK 的帧判到期并隔离；后台仍在排队／计算的慢请求
/// 尚未登记帧包，不会被误判为传输失联，实例保持可用、允许重试。
///
/// 返回 `{ expired, quarantined, outstanding }`：expired 为本次新到期的帧数
/// （>0 表示确有帧包交出后未应答）；quarantined 为仲裁后的隔离位。
#[tauri::command]
pub fn prod_frame_probe(state: State<'_, ProdState>) -> serde_json::Value {
    // 用与前端 withPreviewDeadline 默认截止一致的窗口（15s）：只有登记满窗口仍未
    // 确认才算真失联。后台计算慢不登记帧包，这里不会命中。
    let expired = state
        .service
        .expire_stale_frames(std::time::Duration::from_secs(15));
    let quarantined = state.service.frames_quarantined();
    let _ = append_line(
        &state.log_dir,
        "production.jsonl",
        &json!({
            "event": "frame_probe",
            "expired": expired,
            "quarantined": quarantined,
            "outstanding": state.service.frame_lease_outstanding(),
        })
        .to_string(),
    );
    json!({
        "expired": expired,
        "quarantined": quarantined,
    })
}

/// C31/T08：真实封包从未到达前端时隔离本实例，此后不再接纳新帧。
/// 不释放任何在途租约；返回调用前是否已经隔离（幂等）。
///
/// V3-01/R2：常规超时路径改走 `prod_frame_probe` 仲裁；本命令保留给 C31/C32 既有
/// 针对性测试与前端明确判定"封包确已丢失"的场景，不再由普通预览超时直接调用。
#[tauri::command]
pub fn prod_frame_quarantine(state: State<'_, ProdState>) -> bool {
    let was_quarantined = state.service.quarantine_frames();
    let _ = append_line(
        &state.log_dir,
        "production.jsonl",
        &json!({
            "event": "frame_quarantine",
            "already": was_quarantined,
            "outstanding": state.service.frame_lease_outstanding(),
        })
        .to_string(),
    );
    was_quarantined
}

/// C31/T08：只读诊断——隔离位与在途帧租约数，供恢复腿核对旧进程未早退租。
#[tauri::command]
pub fn prod_frame_gate_status(state: State<'_, ProdState>) -> serde_json::Value {
    json!({
        "quarantined": state.service.frames_quarantined(),
        "outstanding": state.service.frame_lease_outstanding(),
    })
}

#[cfg(test)]
mod tests;
