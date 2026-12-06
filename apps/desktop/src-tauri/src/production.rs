//! C03 桌面验证入口（任务 6.1–6.3）。
//!
//! 这一层只做壳：原生文件选择由前端调用 dialog 插件；Rust 侧把路径交给生产服务，
//! 把帧封成带接纳标识的二进制消息，把单张导出放到后台线程，并把阶段观测写成脱敏日志。
//! **不读 C02 夹具，不调用原型 `Photo` 缓存，不在 JS 重算像素。**

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lumicraft_core::{
    BrushStroke, CropRect, EditDocument, GradientEnd, LocalRegion, ParamSet, ParamValue,
    PixelRegion, RegionGeometry, RenderTarget, RepairSpot, SourceKind, spec_for_str,
};
use lumicraft_service::{
    ArchiveNote, CancelOutcome, CommitOutcome, EditPatch, EditorService, ExportSpec, ExportStart,
    FrameMeta, GestureToken, LeaveStatus, Observation, OutputFormat, PreviewDecision, PreviewEvent,
    SaveState, ServiceError, SyncOutcome, SyncRequest, TraceContext, ViewportSignature,
};
use serde::Deserialize;
use serde_json::json;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{append_line, sanitize_name};

/// C12 观测默认关闭；只有显式设置这个开关才写逐帧／逐批时间行。
/// 开关不改变成像、写档或调度，只补自动化需要的同钟标记。
fn c12_trace_enabled() -> bool {
    std::env::var("LUMICRAFT_C12_TRACE").as_deref() == Ok("1")
}

fn elapsed_us(origin: &Instant) -> u64 {
    origin.elapsed().as_micros() as u64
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
    last_error: Mutex<Option<String>>,
    /// C12 同钟探针的零点：Rust 侧所有时间都从这里起算，不跨钟相减。
    clock_origin: Arc<Instant>,
}

impl ProdState {
    #[must_use]
    pub fn new(log_dir: PathBuf, export_dir: PathBuf) -> Self {
        Self {
            service: Arc::new(EditorService::new()),
            log_dir,
            export_dir,
            data_dir: Mutex::new(None),
            archive_error: Mutex::new(None),
            last_error: Mutex::new(None),
            clock_origin: Arc::new(Instant::now()),
        }
    }

    fn process_us(&self) -> u64 {
        elapsed_us(&self.clock_origin)
    }

    /// 接库结果：未接库时给 UI 一个可显示的稳定码，不用"detached"掩盖失败。
    pub fn archive_attach_error(&self) -> Option<String> {
        self.archive_error.lock().ok().and_then(|e| e.clone())
    }

    /// `setup` 阶段注入应用数据目录。
    pub fn set_data_dir(&self, dir: PathBuf) {
        if let Ok(mut slot) = self.data_dir.lock() {
            *slot = Some(dir);
        }
    }

    /// 接入本机存档。已接入时幂等；第二个持有同一数据目录的进程会在锁上被拒，
    /// 拒了也不影响这一张图的编辑与导出（只是不持久化）。
    fn ensure_archive(&self) {
        if self.service.archive_attached() {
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

/// 三个圆盘：横轴、纵轴各两项（设计 §2）。
struct DiscSpec {
    id: &'static str,
    title: &'static str,
    x_key: &'static str,
    x_negative: &'static str,
    x_positive: &'static str,
    y_key: &'static str,
    y_negative: &'static str,
    y_positive: &'static str,
}

const PANEL_DISCS: [DiscSpec; 3] = [
    DiscSpec {
        id: "tone",
        title: "明暗与冷暖",
        x_key: "color.temperature",
        x_negative: "冷",
        x_positive: "暖",
        y_key: "exposure.ev",
        y_negative: "暗",
        y_positive: "亮",
    },
    DiscSpec {
        id: "contrast",
        title: "高光与阴影",
        x_key: "tone.shadows",
        x_negative: "压暗",
        x_positive: "提亮",
        y_key: "tone.highlights",
        y_negative: "压暗",
        y_positive: "提亮",
    },
    DiscSpec {
        id: "saturation",
        title: "反差与浓淡",
        x_key: "color.vibrance",
        x_negative: "淡",
        x_positive: "浓",
        y_key: "tone.contrast",
        y_negative: "柔",
        y_positive: "强",
    },
];

fn label_of(key: &str) -> &'static str {
    PANEL_LABELS
        .iter()
        .chain(QUALITY_LABELS.iter())
        .find(|(k, _)| *k == key)
        .map_or("", |(_, label)| *label)
}

/// 右栏规格：分组、滑块、圆盘与源适用性全部由 Rust 定义，前端只消费。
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
                "unit": unit,
                "applicable": applicable,
            }));
        }
        groups.push(json!({"id": id, "title": title, "items": items}));
    }
    let discs: Vec<serde_json::Value> = PANEL_DISCS
        .iter()
        .map(|disc| {
            json!({
                "id": disc.id,
                "title": disc.title,
                "x": {
                    "key": disc.x_key,
                    "negative": disc.x_negative,
                    "positive": disc.x_positive,
                },
                "y": {
                    "key": disc.y_key,
                    "negative": disc.y_negative,
                    "positive": disc.y_positive,
                },
            })
        })
        .collect();
    // 局部作用域只开放三项；前端按实际作用域取控件规格，不另抄一份值域。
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
    json!({
        "sourceKind": match source {
            SourceKind::Ordinary => "ordinary",
            SourceKind::Raw => "raw",
        },
        "groups": groups,
        "discs": discs,
        "local": local,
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
pub struct ParamReq {
    pub exposure: f32,
    pub temperature: f32,
    pub tint: f32,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// C10：命名保存所选项的服务端快照请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetSaveReq {
    pub name: String,
    pub keys: Vec<String>,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
}

/// C10：试用控制命令；`intent` 由前端在发请求前分配，服务按水位拒绝迟到请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetTrialReq {
    pub preset_id: String,
    pub intent: u64,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
    #[serde(default)]
    pub base_revision: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetTrialCancelReq {
    pub intent: u64,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetApplyReq {
    pub intent: u64,
    pub token: u64,
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub edit_context: Option<u64>,
    #[serde(default)]
    pub base_revision: Option<u64>,
}

/// UI02：参考小图请求；指纹不符的迟到回包在服务侧拒绝。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetThumbReq {
    pub preset_id: String,
    pub patch_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetThumbReleaseReq {
    pub token: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireViewport {
    pub width: u32,
    pub height: u32,
    pub dpr_milli: u32,
    pub pan_x: i32,
    pub pan_y: i32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewReq {
    pub seq: u64,
    pub view_generation: u64,
    pub viewport: WireViewport,
    /// 取景目标："fit" | "full100" | "cropview"
    pub mode: String,
    /// 观察配方："after" | "before"；`cropview` 自带配方，此项忽略
    #[serde(default)]
    pub observe: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// 规划这次取片所依据的构图身份与编辑代次（C06 T07）：对不上就拒绝，
    /// 不允许拿旧尺寸去钳新视口、也不允许用旧映射解释新帧。
    pub composition_id: String,
    pub edit_generation: u64,
    /// 请求发出时的激活代次；切图后的迟到请求必须被拒。
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReq {
    pub output_name: String,
    /// "png" | "jpeg"
    pub format: String,
    /// 打开文件对话框之前记下的会话身份（原片 sha256）。迟到对话框不得替另一张照片接纳。
    pub session: String,
    /// 原生"另存为"返回的绝对路径；为空时落进默认导出目录（供自动化复跑）。
    #[serde(default)]
    pub target_path: Option<String>,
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

/// 一次编辑补丁的线上形态。`kind` 决定读哪些字段，缺省即"不动这一项"。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchReq {
    /// "global" | "crop" | "gradient" | "framing" | "curve" | "mix"
    pub kind: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub value: Option<f32>,
    #[serde(default)]
    pub x: Option<u32>,
    #[serde(default)]
    pub y: Option<u32>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// true ⇒ 清除该项（裁剪回到全图、渐变删除）
    #[serde(default)]
    pub clear: Option<bool>,
    /// `kind = "framing"`：四分之一转与细转（C06 T08）。
    #[serde(default)]
    pub quarter_turns: Option<u8>,
    #[serde(default)]
    pub angle_tenths: Option<i16>,
    /// `kind = "curve"`：通道名 `rgb`／`red`／`green`／`blue`（C06 T09）。
    #[serde(default)]
    pub channel: Option<String>,
    /// `kind = "curve"`：控制点；缺省或 `null` 表示重置该通道。
    #[serde(default)]
    pub curve: Option<CurveWire>,
    /// `kind = "mix"`：色域名 `red`…`magenta`（C06 T10）。
    #[serde(default)]
    pub band: Option<String>,
    /// `kind = "mix"`：该色域三轴；缺省或 `null` 表示重置该色域。
    #[serde(default)]
    pub adjust: Option<BandAdjustWire>,
    /// `kind = "local*"`：选区 ID。
    #[serde(default)]
    pub id: Option<u32>,
    /// `kind = "localEnabled"`：目标开关状态。
    #[serde(default)]
    pub enabled: Option<bool>,
    /// `kind = "localRegion"`：完整几何。
    #[serde(default)]
    pub geometry: Option<RegionGeometryWire>,
    /// `kind = "localRegion"`：局部参数（key → f32），只允许白名单内的 key。
    #[serde(default)]
    pub params: Option<std::collections::BTreeMap<String, f32>>,
    /// `kind = "repairSpot"`：修补点中心（源网格 S，像素中心口径）。
    #[serde(default)]
    pub center: Option<WirePoint>,
    /// `kind = "repairSpot"`：源像素半径（3…64）。
    #[serde(default)]
    pub radius: Option<u32>,
}

/// 选区几何的线上形态：`kind` 决定读哪些字段。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RegionGeometryWire {
    Linear {
        start: WirePoint,
        end: WirePoint,
    },
    Radial {
        center: WirePoint,
        radius_x: f32,
        radius_y: f32,
        feather: f32,
    },
    Brush {
        strokes: Vec<BrushStrokeWire>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushStrokeWire {
    pub erase: bool,
    pub radius: f32,
    pub feather: f32,
    pub paths: Vec<Vec<WirePoint>>,
}

impl RegionGeometryWire {
    fn into_core(self) -> RegionGeometry {
        match self {
            Self::Linear { start, end } => RegionGeometry::Linear {
                start: GradientEnd {
                    x: start.x,
                    y: start.y,
                },
                end: GradientEnd { x: end.x, y: end.y },
            },
            Self::Radial {
                center,
                radius_x,
                radius_y,
                feather,
            } => RegionGeometry::Radial {
                center: GradientEnd {
                    x: center.x,
                    y: center.y,
                },
                radius_x,
                radius_y,
                feather,
            },
            Self::Brush { strokes } => RegionGeometry::Brush {
                strokes: strokes
                    .into_iter()
                    .map(|stroke| BrushStroke {
                        erase: stroke.erase,
                        radius: stroke.radius,
                        feather: stroke.feather,
                        paths: stroke
                            .paths
                            .into_iter()
                            .map(|path| {
                                path.into_iter()
                                    .map(|point| GradientEnd {
                                        x: point.x,
                                        y: point.y,
                                    })
                                    .collect()
                            })
                            .collect(),
                    })
                    .collect(),
            },
        }
    }
}

fn local_region_wire(
    id: u32,
    enabled: bool,
    geometry: RegionGeometryWire,
    params: Option<std::collections::BTreeMap<String, f32>>,
) -> Result<LocalRegion, &'static str> {
    let mut set = ParamSet::new();
    for (key, value) in params.unwrap_or_default() {
        if !value.is_finite() {
            return Err("non_finite_param");
        }
        let spec = spec_for_str(&key).ok_or("unknown_local_key")?;
        if !lumicraft_core::LOCAL_PARAM_KEYS.contains(&key.as_str()) {
            return Err("local_param_not_allowed");
        }
        set.insert(&spec.key, ParamValue::F32(value), SourceKind::Ordinary)
            .map_err(|_| "invalid_local_param")?;
    }
    Ok(LocalRegion {
        id,
        enabled,
        geometry: geometry.into_core(),
        params: set,
    })
}

/// 一条点曲线的线上形态：控制点按 x 递增，刻度 0…4096。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurveWire {
    pub points: Vec<lumicraft_core::CurvePoint>,
}

/// 一个色域三轴的线上形态；范围沿用 core 的校验，不在协议层另立一套。
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BandAdjustWire {
    pub hue_shift: i16,
    pub saturation: i16,
    pub lightness: i16,
}

impl BandAdjustWire {
    fn into_core(self) -> lumicraft_core::BandAdjust {
        lumicraft_core::BandAdjust {
            hue_shift: self.hue_shift,
            saturation: self.saturation,
            lightness: self.lightness,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WirePoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureTokenReq {
    pub session: u64,
    pub gesture: u64,
}

impl GestureTokenReq {
    const fn token(self) -> GestureToken {
        GestureToken {
            session: self.session,
            gesture: self.gesture,
        }
    }
}

fn token_json(token: GestureToken) -> serde_json::Value {
    json!({ "session": token.session, "gesture": token.gesture })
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

/// 线上补丁 → 服务补丁。非法形状在这里就拒，不进账本。
fn to_patch(req: PatchReq) -> Result<EditPatch, &'static str> {
    let clear = req.clear.unwrap_or(false);
    Ok(match req.kind.as_str() {
        "global" => {
            let key = req.key.ok_or("global patch needs key")?;
            let value = req.value.ok_or("global patch needs value")?;
            if !value.is_finite() {
                return Err("non_finite_param");
            }
            EditPatch::Global {
                key,
                value: ParamValue::F32(value),
            }
        }
        "crop" => {
            if clear {
                EditPatch::Crop(None)
            } else {
                let (Some(x), Some(y), Some(width), Some(height)) =
                    (req.x, req.y, req.width, req.height)
                else {
                    return Err("crop patch needs rect");
                };
                EditPatch::Crop(Some(CropRect {
                    x,
                    y,
                    width,
                    height,
                }))
            }
        }
        "curve" => {
            let channel = match req.channel.as_deref() {
                Some("rgb") => lumicraft_core::CurveChannel::Rgb,
                Some("red") => lumicraft_core::CurveChannel::Red,
                Some("green") => lumicraft_core::CurveChannel::Green,
                Some("blue") => lumicraft_core::CurveChannel::Blue,
                _ => return Err("curve patch needs a known channel"),
            };
            EditPatch::Curve {
                channel,
                curve: req.curve.map(|curve| lumicraft_core::ToneCurve {
                    points: curve.points,
                }),
            }
        }
        "mix" => {
            let band = match req.band.as_deref() {
                Some("red") => lumicraft_core::HueBand::Red,
                Some("orange") => lumicraft_core::HueBand::Orange,
                Some("yellow") => lumicraft_core::HueBand::Yellow,
                Some("green") => lumicraft_core::HueBand::Green,
                Some("cyan") => lumicraft_core::HueBand::Cyan,
                Some("blue") => lumicraft_core::HueBand::Blue,
                Some("purple") => lumicraft_core::HueBand::Purple,
                Some("magenta") => lumicraft_core::HueBand::Magenta,
                _ => return Err("mix patch needs a known band"),
            };
            let adjust = req
                .adjust
                .map(BandAdjustWire::into_core)
                .unwrap_or(lumicraft_core::BandAdjust::NEUTRAL);
            if adjust.validate().is_err() {
                return Err("mix patch axes out of range");
            }
            EditPatch::ColorBand { band, adjust }
        }
        "framing" => {
            let (Some(quarter_turns), Some(angle_tenths)) = (req.quarter_turns, req.angle_tenths)
            else {
                return Err("framing patch needs quarterTurns and angleTenths");
            };
            EditPatch::Framing(lumicraft_core::Framing {
                quarter_turns,
                angle_tenths,
            })
        }
        "localRegion" => {
            let id = req.id.ok_or("localRegion patch needs id")?;
            let geometry = req.geometry.ok_or("localRegion patch needs geometry")?;
            EditPatch::LocalRegion(local_region_wire(
                id,
                req.enabled.unwrap_or(true),
                geometry,
                req.params,
            )?)
        }
        "localParam" => {
            let id = req.id.ok_or("localParam patch needs id")?;
            let key = req.key.ok_or("localParam patch needs key")?;
            let value = req.value.ok_or("localParam patch needs value")?;
            if !value.is_finite() {
                return Err("non_finite_param");
            }
            EditPatch::LocalParam {
                id,
                key,
                value: ParamValue::F32(value),
            }
        }
        "localEnabled" => {
            let id = req.id.ok_or("localEnabled patch needs id")?;
            let enabled = req.enabled.ok_or("localEnabled patch needs enabled")?;
            EditPatch::LocalEnabled { id, enabled }
        }
        "localRemove" => {
            let id = req.id.ok_or("localRemove patch needs id")?;
            EditPatch::LocalRemove { id }
        }
        "repairSpot" => {
            let id = req.id.ok_or("repairSpot patch needs id")?;
            let center = req.center.ok_or("repairSpot patch needs center")?;
            let radius = req.radius.ok_or("repairSpot patch needs radius")?;
            EditPatch::RepairSpot(RepairSpot {
                id,
                center: GradientEnd {
                    x: center.x,
                    y: center.y,
                },
                radius,
            })
        }
        "repairRemove" => {
            let id = req.id.ok_or("repairRemove patch needs id")?;
            EditPatch::RepairRemove { id }
        }
        _ => return Err("unknown_patch_kind"),
    })
}

/// 开图回执的公共组装：单图与组图必须完全一致，只有 `workspace` 不同。
fn open_json(state: &ProdState, path: &Path) -> serde_json::Value {
    let snapshot = state.service.committed();
    let mut archive = note_json(&state.service.archive_note());
    if !archive.is_object() {
        archive = json!({"kind":"detached"});
    }
    if let Some(obj) = archive.as_object_mut() {
        obj.insert(
            "attached".to_string(),
            json!(state.service.archive_attached()),
        );
        obj.insert(
            "attachError".to_string(),
            json!(state.archive_attach_error()),
        );
    }
    json!({
        "sourceId": state.service.open_info().map(|i| i.source_id).unwrap_or_default(),
        "identity": state.service.open_info().map(|i| i.identity).unwrap_or_default(),
        // 激活代次替代内容摘要，成为会话、导出和手势的唯一令牌（C09 D3）。
        "activationId": state.service.activation_id(),
        "editContext": state.service.edit_context(),
        "sourceDir": path.parent().map(|p| p.to_string_lossy().to_string()),
        "fileName": state.service.workspace_snapshot().and_then(|g| {
            g.current.as_ref().and_then(|id| g.find(id).map(|e| e.name.clone()))
        }),
        "sourceKind": state.service.open_info().map_or("ordinary", |i| if i.source_kind == SourceKind::Raw { "raw" } else { "ordinary" }),
        "width": state.service.open_info().map_or(0, |i| i.effective_size.0),
        "height": state.service.open_info().map_or(0, |i| i.effective_size.1),
        "archive": archive,
        "document": state.service.document().map(|d| document_json(&d)),
        "revision": state.service.revision(),
        "renderGeneration": state.service.render_generation(),
        "snapshot": snapshot.map(|s| json!({
            "imagingId": s.imaging_id(),
            "revision": s.revision,
        })),
    })
}

/// 6.1：打开用户选定的文件。失败只回稳定码，下一次打开仍可成功。
#[tauri::command]
pub fn prod_open(state: State<'_, ProdState>, path: String) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .open(Path::new(&path))
        .map_err(|e| state.fail(e))?;
    Ok(open_json(&state, Path::new(&path)))
}

/// C09：从显式多文件或文件夹进入组图。失败不改旧组，错误为稳定码。
#[tauri::command]
pub fn prod_workspace_open(
    state: State<'_, ProdState>,
    paths: Vec<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let group = state
        .service
        .open_group(&paths)
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, Path::new(&paths[0]));
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// C09：激活同组另一张；打不开时当前图保持不变。
#[tauri::command]
pub fn prod_workspace_activate(
    state: State<'_, ProdState>,
    photo_id: String,
) -> Result<serde_json::Value, String> {
    let group = state
        .service
        .activate_photo(&photo_id)
        .map_err(|e| state.fail(e))?;
    let path = state
        .service
        .workspace_path(
            group["workspace"]["workspaceId"].as_str().unwrap_or(""),
            &photo_id,
        )
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, &path);
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// C09：浏览小图。二进制 PNG；RAW 或缺图返回稳定码，前端改用文件名占位。
#[tauri::command]
pub fn prod_workspace_thumbnail(
    state: State<'_, ProdState>,
    workspace_id: String,
    photo_id: String,
) -> Result<Response, String> {
    let (bytes, _lease) = state
        .service
        .workspace_thumbnail(&workspace_id, &photo_id)
        .map_err(|e| state.fail(e))?;
    Ok(Response::new(bytes))
}

/// C10：项选择器的稳定 key、标签与当前已确认值（不读草稿、不读圆盘位置）。
#[tauri::command]
pub fn prod_preset_candidates(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    let items: Vec<serde_json::Value> = lumicraft_core::C05_KEYS
        .iter()
        .map(|key| {
            let spec = lumicraft_core::spec_for_str(key).expect("C05 key 已注册");
            let value = document
                .global
                .get(&spec.key)
                .and_then(ParamValue::as_f32)
                .unwrap_or(spec.default);
            json!({
                "key": key,
                "label": label_of(key),
                "value": value,
                "default": spec.default,
            })
        })
        .collect();
    Ok(json!({
        "formatVersion": lumicraft_service::PATCH_FORMAT_VERSION,
        "items": items,
    }))
}

/// C10：把当前确认编辑的所选参数命名保存为本机预设。
#[tauri::command]
pub fn prod_preset_save(
    state: State<'_, ProdState>,
    req: PresetSaveReq,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let record = state
        .service
        .save_preset(&req.name, &req.keys, req.activation, req.edit_context)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "id": record.id,
        "name": record.name,
        "formatVersion": record.patch.format_version,
    }))
}

/// C10：预设短列表。坏项按条给出原因，不能试用或应用。
#[tauri::command]
pub fn prod_preset_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let entries = state.service.list_presets().map_err(|e| state.fail(e))?;
    Ok(json!({
        "items": entries.iter().map(|entry| json!({
            "id": entry.id,
            "name": entry.name,
            "usable": entry.usable,
            "reason": entry.reason,
            "patchId": entry.patch_id,
            "keys": entry.keys,
            "categories": entry.categories,
        })).collect::<Vec<_>>(),
    }))
}

/// UI02：按预设补丁生成参考小图，载荷租约保留到前端明确归还。
#[tauri::command]
pub fn prod_preset_thumbnail(
    state: State<'_, ProdState>,
    req: PresetThumbReq,
) -> Result<serde_json::Value, String> {
    let thumb = state
        .service
        .preset_thumbnail(&req.preset_id, &req.patch_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "token": thumb.token,
        "patchId": thumb.patch_id,
        "pngBase64": thumb.png_base64,
        "bytes": thumb.bytes,
    }))
}

/// UI02：前端已收取或丢弃载荷时归还实际的 IPC 租约。
#[tauri::command]
pub fn prod_preset_thumb_release(
    state: State<'_, ProdState>,
    req: PresetThumbReleaseReq,
) -> serde_json::Value {
    json!({ "released": state.service.release_preset_thumbnail(req.token) })
}

fn trial_ack_json(ack: &lumicraft_service::TrialAck) -> serde_json::Value {
    json!({
        "token": ack.token,
        "intent": ack.intent,
        "activationId": ack.activation_id,
        "editContext": ack.edit_context,
        "baseRevision": ack.base_revision,
        "renderGeneration": ack.render_generation,
        "keys": ack.keys,
    })
}

/// C10：开始／换项试用。候选只供预览，不确认、不保存、不影响导出。
#[tauri::command]
pub fn prod_preset_trial(
    state: State<'_, ProdState>,
    req: PresetTrialReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .trial_begin(
            req.intent,
            &req.preset_id,
            &req.keys,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| state.fail(e))?;
    Ok(trial_ack_json(&ack))
}

/// C10：取消试用，回到确认态；先到的取消会挡住迟到的旧开始。
#[tauri::command]
pub fn prod_preset_trial_cancel(
    state: State<'_, ProdState>,
    req: PresetTrialCancelReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .trial_cancel(req.intent, req.activation, req.edit_context)
        .map_err(|e| state.fail(e))?;
    Ok(trial_ack_json(&ack))
}

/// C10：切工具、离页或离开面板时作废试用，回到确认态。
#[tauri::command]
pub fn prod_preset_trial_invalidate(state: State<'_, ProdState>) -> serde_json::Value {
    state.service.invalidate_trial();
    json!({ "invalidated": true })
}

/// C10：明确应用有效试用，走单图确认与自动保存。
#[tauri::command]
pub fn prod_preset_apply(
    state: State<'_, ProdState>,
    req: PresetApplyReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .trial_apply(
            req.intent,
            req.token,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| state.fail(e))?;
    let (revision, changed) = match outcome {
        CommitOutcome::Committed {
            revision, changed, ..
        } => (revision, changed),
        CommitOutcome::Unchanged { revision, .. } => (revision, false),
    };
    Ok(json!({
        "revision": revision,
        "changed": changed,
        "renderGeneration": state.service.render_generation(),
        "saveState": save_state_json(&state.service.save_state()),
    }))
}

/// C10：同步批次结果的可读回执。
fn sync_batch_json(batch: &lumicraft_service::SyncBatch) -> serde_json::Value {
    let outcome = |item: &lumicraft_service::SyncItem| match &item.outcome {
        SyncOutcome::Saved { revision } => json!({ "kind": "saved", "revision": revision }),
        SyncOutcome::Unchanged => json!({ "kind": "unchanged" }),
        SyncOutcome::Skipped { reason } => json!({ "kind": "skipped", "reason": reason }),
        SyncOutcome::Failed { reason } => json!({ "kind": "failed", "reason": reason }),
        SyncOutcome::NotRun => json!({ "kind": "not_run" }),
    };
    json!({
        "id": batch.id,
        "done": batch.done,
        "stopped": batch.stopped,
        "items": batch.items.iter().map(|item| json!({
            "photoId": item.photo_id,
            "outcome": outcome(item),
        })).collect::<Vec<_>>(),
    })
}

/// C10：确认后接纳一次按项同步，并在后台工作位串行运行。
#[tauri::command]
pub fn prod_sync_begin(
    state: State<'_, ProdState>,
    req: SyncRequest,
) -> Result<serde_json::Value, String> {
    let job = state.service.sync_begin(req).map_err(|e| state.fail(e))?;
    let targets: Vec<serde_json::Value> = job
        .targets
        .iter()
        .map(|target| json!({ "photoId": target.photo_id }))
        .collect();
    let id = job.id;
    state.service.sync_start(id).map_err(|e| state.fail(e))?;
    Ok(json!({
        "id": id,
        "targets": targets,
        "activationId": job.activation_id,
        "editContext": job.edit_context,
        "keys": job.patch.entries.keys().collect::<Vec<_>>(),
    }))
}

/// C10：读批次回执；已结算或编号不符返回 `null`。
#[tauri::command]
pub fn prod_sync_status(state: State<'_, ProdState>, id: u64) -> Result<serde_json::Value, String> {
    Ok(state
        .service
        .sync_status(id)
        .as_ref()
        .map(sync_batch_json)
        .unwrap_or_default())
}

/// C10：停止剩余目标；已提交项保留。
#[tauri::command]
pub fn prod_sync_stop(state: State<'_, ProdState>, id: u64) -> Result<serde_json::Value, String> {
    state.service.sync_stop(id).map_err(|e| state.fail(e))?;
    Ok(json!({ "stopped": true }))
}

/// 6.1：写草稿参数。三个 key 都是 C03 冻结的稳定标识。
#[tauri::command]
pub fn prod_set_params(
    state: State<'_, ProdState>,
    req: ParamReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    for (key, value) in [
        ("exposure.ev", req.exposure),
        ("color.temperature", req.temperature),
        ("color.tint", req.tint),
    ] {
        if !value.is_finite() {
            return Err(state.fail(ServiceError::Fault("non_finite_param")));
        }
        state
            .service
            .set_param(key, ParamValue::F32(value))
            .map_err(|e| state.fail(e))?;
    }
    Ok(json!({ "draft": "set" }))
}

/// 6.1：确认快照。导出只接受这里交出去的已提交值。
#[tauri::command]
pub fn prod_commit(
    state: State<'_, ProdState>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let snapshot = state.service.commit().map_err(|e| state.fail(e))?;
    Ok(json!({
        "imagingId": snapshot.imaging_id(),
        "revision": snapshot.revision,
        "renderGeneration": state.service.render_generation(),
        "planId": lumicraft_core::RenderPlan::compile(&snapshot, RenderTarget::Full)
            .map(|p| p.plan_id)
            .unwrap_or_default(),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishViewReq {
    pub intent: u64,
    pub viewport: WireViewport,
    #[serde(default)]
    pub activation: Option<u64>,
}

fn viewport_of(wire: &WireViewport) -> ViewportSignature {
    ViewportSignature {
        width: wire.width,
        height: wire.height,
        dpr_milli: wire.dpr_milli,
        pan_x: wire.pan_x,
        pan_y: wire.pan_y,
    }
}

/// C06 T08：构图工具的一次操作 → 新的构图角与裁框（**纯计算**，不动账本）。
///
/// 输入是前端手里那份当前候选（framing + crop）：旋转、角度、拉水平、比例、重置都在 core
/// 的几何层求解，前端只负责把结果当作同一批补丁提交。这样"角度与为它收回的裁框同批"
/// 仍然是账本的一条规则，而不是两处各算一半。
///
/// # Errors
///
/// 没有会话，或该操作在当前几何下无解（`compose.no_solution` 等）。
#[tauri::command]
pub fn prod_compose(
    state: State<'_, ProdState>,
    req: ComposeReq,
) -> Result<serde_json::Value, String> {
    let extent = state
        .service
        .open_info()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?
        .effective_size;
    let source = lumicraft_core::Extent::new(extent.0, extent.1);
    let (framing, crop) =
        compose_next(source, req).map_err(|code| state.fail(ServiceError::Fault(code)))?;
    Ok(json!({
        "framing": {
            "quarterTurns": framing.quarter_turns,
            "angleTenths": framing.angle_tenths,
        },
        "crop": crop.map(|c| json!({
            "x": c.x, "y": c.y, "width": c.width, "height": c.height,
        })),
    }))
}

/// 构图工具请求：当前候选 + 一次操作。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeReq {
    /// "rotate" | "angle" | "level" | "aspect" | "reset"
    pub op: String,
    /// 当前候选的构图角（工具视图里就是草稿的值）。
    pub framing: WireFraming,
    /// 当前候选的裁框（G 上）；`None` 表示零细转的整幅。
    #[serde(default)]
    pub crop: Option<WireCrop>,
    #[serde(default)]
    pub clockwise: bool,
    /// `op = "angle"`：目标细转（0.1°）。
    #[serde(default)]
    pub tenths: Option<i16>,
    /// `op = "level"`：两点在**当前 G** 里。
    #[serde(default)]
    pub from: Option<WirePoint>,
    #[serde(default)]
    pub to: Option<WirePoint>,
    /// `op = "aspect"`：`"16:9"` 之类的比例锁；空串／缺省是自由。
    #[serde(default)]
    pub aspect: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireFraming {
    pub quarter_turns: u8,
    pub angle_tenths: i16,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireCrop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

fn parse_aspect(text: Option<&str>) -> Option<lumicraft_core::AspectRatio> {
    let text = text?.trim();
    let (width, height) = text.split_once(':')?;
    let width: u32 = width.parse().ok()?;
    let height: u32 = height.parse().ok()?;
    (width > 0 && height > 0).then(|| lumicraft_core::AspectRatio::new(width, height))
}

/// 纯几何：把一次构图操作解成新的（构图角，裁框）。
fn compose_next(
    source: lumicraft_core::Extent,
    req: ComposeReq,
) -> Result<(lumicraft_core::Framing, Option<CropRect>), &'static str> {
    use lumicraft_core::{AspectRatio, FrameGeometry, Framing, Point, fit_crop, level_angle};

    let framing = Framing {
        quarter_turns: req.framing.quarter_turns,
        angle_tenths: req.framing.angle_tenths,
    };
    let crop = req.crop.map(|c| CropRect {
        x: c.x,
        y: c.y,
        width: c.width,
        height: c.height,
    });
    let aspect: Option<AspectRatio> = parse_aspect(req.aspect.as_deref());
    match req.op.as_str() {
        "rotate" => lumicraft_core::rotate_composition(source, framing, crop, req.clockwise)
            .map_err(|_| "compose.no_solution"),
        "angle" | "level" => {
            let tenths = if req.op == "level" {
                let (Some(from), Some(to)) = (req.from.as_ref(), req.to.as_ref()) else {
                    return Err("compose.invalid_line");
                };
                level_angle(
                    framing.angle_tenths,
                    Point::new(f64::from(from.x), f64::from(from.y)),
                    Point::new(f64::from(to.x), f64::from(to.y)),
                )
                .ok_or("compose.invalid_line")?
            } else {
                req.tenths.ok_or("compose.invalid_tenths")?
            };
            let next = Framing {
                quarter_turns: framing.quarter_turns,
                angle_tenths: tenths,
            };
            next.validate().map_err(|_| "compose.invalid_tenths")?;
            if next == framing {
                return Ok((framing, crop));
            }
            if next.angle_tenths == 0 && crop.is_none() {
                // 纯四分之一转允许省略裁框：整幅就是合法成片
                return Ok((next, None));
            }
            let fitted = lumicraft_core::reframe_crop(source, framing, crop, next, aspect)
                .ok_or("compose.no_solution")?;
            Ok((next, Some(fitted)))
        }
        "aspect" => {
            let geometry =
                FrameGeometry::grid_of(source, framing).map_err(|_| "compose.invalid_framing")?;
            let grid = geometry.grid();
            let desired = crop.unwrap_or_else(|| CropRect::full(grid.width, grid.height));
            let fitted = fit_crop(&geometry, desired, aspect).ok_or("compose.no_solution")?;
            Ok((framing, Some(fitted)))
        }
        "reset" => Ok((Framing::NEUTRAL, None)),
        _ => Err("compose.unknown_op"),
    }
}

/// C06 T07：返回三种观察配方各自的构图回执（G／O 尺寸、四角、构图身份）。
///
/// 前端必须先拿它再做 100% 取片与覆盖层映射：旋转后 G 与源网格不同，前端不重算旋转。
#[tauri::command]
pub fn prod_geometry(
    state: State<'_, ProdState>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let after = state
        .service
        .composition(Observation::After)
        .map_err(|e| state.fail(e))?;
    let before = state
        .service
        .composition(Observation::Before)
        .map_err(|e| state.fail(e))?;
    let crop_view = state
        .service
        .composition(Observation::CropTool)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "editGeneration": after.edit_generation,
        "after": after,
        "before": before,
        "cropView": crop_view,
    }))
}

/// 先发布视口，再允许预览取票：几何与单调意图号在这里核对，回已发布代次。
#[tauri::command]
pub fn prod_viewport_publish(
    state: State<'_, ProdState>,
    req: PublishViewReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let published = state
        .service
        .publish_viewport(req.intent, viewport_of(&req.viewport))
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "intent": published.intent,
        "generation": published.generation,
        "viewport": {
            "width": published.viewport.width,
            "height": published.viewport.height,
            "dprMilli": published.viewport.dpr_milli,
            "panX": published.viewport.pan_x,
            "panY": published.viewport.pan_y,
        },
    }))
}

/// 6.2：返回 4 字节小端元数长度 + JSON + RGBA8；控制消息永不带像素。
#[tauri::command]
pub fn prod_preview(state: State<'_, ProdState>, req: PreviewReq) -> Result<Response, String> {
    let request_us = c12_trace_enabled().then(|| state.process_us());
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    if req.width == 0 || req.height == 0 || req.width > 16_384 || req.height > 16_384 {
        return Err(state.fail(ServiceError::Fault("invalid_viewport")));
    }
    // 预览不写视图：只认已经发布的那一份代次与几何。
    let viewport = viewport_of(&req.viewport);
    let published = lumicraft_service::PublishedView {
        intent: 0,
        generation: req.view_generation,
        viewport,
    };
    // 取景目标与观察配方是两个独立的轴（B04）：`cropview` 是整图工具视图（不应用裁剪），
    // `observe=before` 是「前」（默认全局、无局部、保留裁剪与取样）。
    // 「前」必须能配 100% 的同一裁片坐标，不能只退成 Fit。
    let target = match req.mode.as_str() {
        "fit" | "cropview" => RenderTarget::Fit {
            width: req.width,
            height: req.height,
        },
        "full100" => RenderTarget::Region(PixelRegion {
            x: req.x,
            y: req.y,
            width: req.width,
            height: req.height,
        }),
        _ => return Err(state.fail(ServiceError::Fault("unknown_view_mode"))),
    };
    let observation = match req.mode.as_str() {
        "cropview" => Observation::CropTool,
        _ if req.observe == "before" => Observation::Before,
        _ => Observation::After,
    };
    // 先有同代尺寸再取片：请求带着它规划时用的构图身份与编辑代次，
    // 服务侧再核一次（旧 G／O 一律拒绝，不拿旧尺寸钳新视口）。
    let task = match state
        .service
        .request_preview_composed(
            req.seq,
            published,
            target,
            observation,
            &req.composition_id,
            req.edit_generation,
        )
        .map_err(|e| state.fail(e))?
    {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let started = Instant::now();
    let outcome = state.service.execute_preview(&task);
    // 无论成功失败都要把票交还状态机，否则一次失败会让后续请求永远排在待处理槽里。
    // 帧按值交还，从接纳事件里取回；不再克隆整帧。
    let completion = match outcome {
        Ok(frame) => state.service.complete_preview(task.token, Ok(frame)),
        Err(error) => {
            let _ = state
                .service
                .complete_preview(task.token, Err(error.clone()));
            return Err(state.fail(error));
        }
    };
    let result = completion
        .events
        .into_iter()
        .find_map(|event| match event {
            PreviewEvent::FrameAccepted(frame) => Some(frame),
            _ => None,
        })
        .ok_or_else(|| state.fail(ServiceError::Fault("frame_not_accepted")))?;
    let pixels = result.pixels;
    let accepted = task.identity.view_generation == req.view_generation;
    let source_id = state
        .service
        .open_info()
        .map(|i| i.source_id)
        .unwrap_or_default();
    // 帧携带**它自己那份**构图：从这次渲染的快照派生，而不是再读一次账本，
    // 否则并发提交时帧会声称属于一个它并没有画过的几何。
    let extent = state
        .service
        .open_info()
        .map(|i| i.effective_size)
        .unwrap_or((0, 0));
    let composition = lumicraft_core::FrameGeometry::new(
        lumicraft_core::Extent::new(extent.0, extent.1),
        task.snapshot.framing,
        task.snapshot.crop,
    )
    .or_else(|_| {
        lumicraft_core::FrameGeometry::grid_of(
            lumicraft_core::Extent::new(extent.0, extent.1),
            task.snapshot.framing,
        )
    })
    .map(|geometry| {
        lumicraft_service::CompositionWire::of(
            &geometry,
            task.identity.edit_generation,
            observation,
        )
    })
    .map_err(|e| state.fail(ServiceError::Document(e)))?;
    let meta = FrameMeta {
        version: lumicraft_service::FRAME_VERSION,
        source_id,
        view_generation: task.identity.view_generation,
        viewport,
        edit_generation: task.identity.edit_generation,
        seq: req.seq,
        plan_id: task.plan_id,
        width: pixels.width,
        height: pixels.height,
        color_space: "srgb".to_string(),
        accepted,
        render_us: started.elapsed().as_micros() as u64,
        composition,
    };
    let encode_started = Instant::now();
    let mut packet = state
        .service
        .encode_frame(&meta, &pixels.rgba)
        .map_err(|e| state.fail(e))?;
    let encode_us = encode_started.elapsed().as_micros() as u64;
    let bytes = std::mem::take(&mut packet.bytes);
    if let Some(request_us) = request_us {
        let _ = append_line(
            &state.log_dir,
            "c12-preview.jsonl",
            &json!({
                "event": "frame",
                "clock": "rust_instant_since_state_init_us",
                "requestUs": request_us,
                "responseUs": state.process_us(),
                "source": meta.source_id,
                "seq": meta.seq,
                "viewGeneration": meta.view_generation,
                "editGeneration": meta.edit_generation,
                "compositionId": meta.composition.composition_id,
                "mode": req.mode,
                "width": meta.width,
                "height": meta.height,
                "renderUs": meta.render_us,
                "encodeUs": encode_us,
                "frameBytes": bytes.len(),
            })
            .to_string(),
        );
    }
    // `packet` 的 IpcCopy 租约活到本函数返回之后；字节移交给 Tauri。
    Ok(Response::new(bytes))
}

/// 导出目标的唯一解析入口：原生对话框给了绝对路径就用它，否则落进默认导出目录。
/// 用户在对话框里改名会改掉扩展名，这里要求扩展名与所选格式一致，避免"选的是 PNG
/// 却写出一个 `.jpg` 名字"的歧义文件。
fn resolve_export_target(
    req: &ExportReq,
    format: OutputFormat,
    default_dir: &Path,
) -> Result<PathBuf, ServiceError> {
    let chosen = req.target_path.as_deref().unwrap_or_default();
    let target = if chosen.is_empty() {
        default_dir.join(format!(
            "{}.{}",
            sanitize_name(&req.output_name),
            format.extension()
        ))
    } else {
        let path = PathBuf::from(chosen);
        if !path.is_absolute() {
            return Err(ServiceError::Fault("target_not_absolute"));
        }
        let suffix = path
            .extension()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let accepted: &[&str] = match format {
            OutputFormat::Png => &["png"],
            OutputFormat::Jpeg => &["jpg", "jpeg"],
        };
        if !accepted.contains(&suffix.as_str()) {
            return Err(ServiceError::Fault("target_format_mismatch"));
        }
        path
    };
    Ok(target)
}

/// 会话令牌先对：迟到的文件对话框不能替另一张照片接纳（设计 §1、W06）。
/// T30 把判定提成纯函数：壳层拒绝与服务层接纳点复核共用同一语义。
/// C09 D3：导出令牌只认 activation_id。内容身份 A→B→A 会复用，不能当会话令牌。
fn export_session_guard(current: Option<&str>, req_session: &str) -> Result<(), ServiceError> {
    let Some(activation) = current else {
        return Err(ServiceError::NoSession);
    };
    if req_session != activation {
        return Err(ServiceError::Stale("export_session"));
    }
    Ok(())
}

/// 6.1：单张后台导出。成功发布前可由 6.2 的取消入口打断。
#[tauri::command]
pub fn prod_export(
    app: AppHandle,
    state: State<'_, ProdState>,
    req: ExportReq,
) -> Result<u64, String> {
    let activation = state.service.activation_id().to_string();
    export_session_guard(Some(&activation), &req.session).map_err(|e| state.fail(e))?;
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    let format = match req.format.as_str() {
        "png" => OutputFormat::Png,
        "jpeg" => OutputFormat::Jpeg,
        _ => return Err(state.fail(ServiceError::Fault("unsupported_format"))),
    };
    let target =
        resolve_export_target(&req, format, &state.export_dir).map_err(|e| state.fail(e))?;
    let task = match state
        .service
        .submit_export(ExportSpec {
            snapshot,
            format,
            target,
        })
        .map_err(|e| state.fail(e))?
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => return Err(state.fail(ServiceError::Busy("export"))),
    };
    let service = Arc::clone(&state.service);
    let log_dir = state.log_dir.clone();
    let task_id = task.id;
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let result = service.run_export(task_id);
        let ms = started.elapsed().as_millis() as u64;
        let (status, detail) = match &result {
            Ok(report) => (
                "done",
                report
                    .published
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
            Err(error) => ("failed", error.stable_code()),
        };
        let _ = append_line(
            &log_dir,
            "production.jsonl",
            &json!({
                "event": "export", "taskId": task_id, "status": status,
                "source": result.as_ref().map(|r| r.source_label.clone()).unwrap_or_default(),
                "detail": detail, "ms": ms,
                "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
            })
            .to_string(),
        );
        let _ = app.emit(
            "prod-export",
            json!({ "taskId": task_id, "status": status, "detail": detail, "ms": ms }),
        );
    });
    Ok(task_id)
}

#[tauri::command]
pub fn prod_cancel_export(state: State<'_, ProdState>, task_id: u64) -> String {
    match state.service.cancel_export(task_id) {
        CancelOutcome::Pending => "pending".to_string(),
        CancelOutcome::TooLate => "too-late".to_string(),
        CancelOutcome::Unknown => "unknown".to_string(),
    }
}

/// C11：确认范围后接纳一批导出。前端只给 ID、格式、尺寸与目标目录，不接受源路径。
#[tauri::command]
pub fn prod_export_begin(
    app: AppHandle,
    state: State<'_, ProdState>,
    req: lumicraft_service::batch_export::BatchExportRequest,
) -> Result<serde_json::Value, String> {
    use lumicraft_service::batch_export::BatchStart;
    let batch = match state
        .service
        .export_begin(&req)
        .map_err(|e| state.fail(e))?
    {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => return Err(state.fail(ServiceError::Busy("batch"))),
    };
    let id = batch.id;
    let wire = batch.wire();
    let service = Arc::clone(&state.service);
    let log_dir = state.log_dir.clone();
    let clock_origin = Arc::clone(&state.clock_origin);
    let trace = c12_trace_enabled();
    let accepted_us = state.process_us();
    let _ = app.emit(
        "prod-export-batch",
        json!({ "batchId": id, "status": "accepted", "batch": wire }),
    );
    std::thread::Builder::new()
        .name(format!("prod-export-{id}"))
        .spawn(move || {
            let started = Instant::now();
            let result = service.export_drive(id);
            let ms = started.elapsed().as_millis() as u64;
            let (status, detail) = match &result {
                Ok(batch) => (
                    "done",
                    serde_json::to_string(&batch.wire()).unwrap_or_default(),
                ),
                Err(error) => ("failed", error.stable_code()),
            };
            let _ = append_line(
                &log_dir,
                "production.jsonl",
                &json!({
                    "event": "export_batch", "batchId": id, "status": status,
                    "detail": detail, "ms": ms,
                    "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
                })
                .to_string(),
            );
            if trace {
                use lumicraft_service::batch_export::BatchItemState;
                let (published, failed, not_run) = result.as_ref().map_or((0, 0, 0), |batch| {
                    let mut counts = (0, 0, 0);
                    for item in &batch.items {
                        match item.state {
                            BatchItemState::Published { .. } => counts.0 += 1,
                            BatchItemState::Failed { .. } => counts.1 += 1,
                            BatchItemState::NotRun
                            | BatchItemState::Cancelled { .. }
                            | BatchItemState::Skipped { .. } => counts.2 += 1,
                            BatchItemState::Pending | BatchItemState::Running => {}
                        }
                    }
                    counts
                });
                let _ = append_line(
                    &log_dir,
                    "c12-export.jsonl",
                    &json!({
                        "event": "batch",
                        "clock": "rust_instant_since_state_init_us",
                        "batchId": id,
                        "acceptedUs": accepted_us,
                        "terminalUs": elapsed_us(&clock_origin),
                        "status": status,
                        "published": published,
                        "failed": failed,
                        "notRun": not_run,
                    })
                    .to_string(),
                );
            }
            let _ = app.emit(
                "prod-export-batch",
                json!({ "batchId": id, "status": status, "detail": detail, "ms": ms }),
            );
        })
        .map_err(|_| state.fail(ServiceError::Busy("batch.thread")))?;
    Ok(wire)
}

/// C11：查询当前或最近一批；切图／换组不影响。
#[tauri::command]
pub fn prod_export_status(
    state: State<'_, ProdState>,
    batch_id: Option<u64>,
) -> Result<serde_json::Value, String> {
    let batch = match batch_id {
        Some(id) => state.service.export_status(id),
        None => state.service.export_last(),
    };
    Ok(batch.map_or(serde_json::Value::Null, |b| b.wire()))
}

#[tauri::command]
pub fn prod_export_stop(state: State<'_, ProdState>, batch_id: u64) -> bool {
    state.service.export_stop(batch_id)
}

#[tauri::command]
pub fn prod_export_retry(
    state: State<'_, ProdState>,
    batch_id: u64,
    photo_id: String,
    target_dir: Option<PathBuf>,
) -> Result<serde_json::Value, String> {
    state
        .service
        .export_retry(batch_id, &photo_id, target_dir.as_ref())
        .map_err(|e| state.fail(e))?;
    Ok(state
        .service
        .export_status(batch_id)
        .map_or(serde_json::Value::Null, |b| b.wire()))
}

/// 7.x（C04 2.2）：开始一次手势。同一次拖动内的所有预览共用这个令牌。
#[tauri::command]
pub fn prod_gesture_begin(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let token = state.service.begin_gesture().map_err(|e| state.fail(e))?;
    Ok(token_json(token))
}

/// 把一批补丁应用到草稿并回一份候选文档；渲染仍由 `prod_preview` 走同一条路。
#[tauri::command]
pub fn prod_gesture_apply(
    state: State<'_, ProdState>,
    token: GestureTokenReq,
    patches: Vec<PatchReq>,
) -> Result<serde_json::Value, String> {
    if patches.is_empty() || patches.len() > 8 {
        return Err(state.fail(ServiceError::Fault("bad_patch_batch")));
    }
    let mut built = Vec::with_capacity(patches.len());
    for req in patches {
        built.push(to_patch(req).map_err(|code| state.fail(ServiceError::Fault(code)))?);
    }
    let draft = state
        .service
        .draft_apply(token.token(), &built)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "draft": document_json(&draft),
        "renderGeneration": state.service.render_generation(),
    }))
}

/// 确认手势：有效变更才产生修订并排队自动保存。
#[tauri::command]
pub fn prod_gesture_commit(
    state: State<'_, ProdState>,
    token: GestureTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .draft_commit(token.token())
        .map_err(|e| state.fail(e))?;
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    Ok(json!({
        "outcome": if matches!(outcome, CommitOutcome::Committed { .. }) { "committed" } else { "unchanged" },
        "revision": snapshot.revision,
        "imagingId": snapshot.imaging_id(),
        "document": state.service.document().map(|d| document_json(&d)),
        "renderGeneration": state.service.render_generation(),
        "save": save_state_json(&state.service.save_state()),
    }))
}

/// 取消手势：草稿丢弃、令牌失效，画面回到确认状态。
#[tauri::command]
pub fn prod_gesture_cancel(
    state: State<'_, ProdState>,
    token: GestureTokenReq,
) -> Result<serde_json::Value, String> {
    let restored = state
        .service
        .draft_cancel(token.token())
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "document": document_json(&restored) }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentBeginReq {
    pub intent: u64,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentApplyReq {
    pub token: GestureTokenReq,
    pub intent: u64,
    pub seq: u64,
    pub patches: Vec<PatchReq>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentRefReq {
    pub intent: u64,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentCommitReq {
    pub token: GestureTokenReq,
    pub intent: u64,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// 登记一次显式意图（会话内单调编号）；不建草稿。
#[tauri::command]
pub fn prod_gesture_begin_intent(
    state: State<'_, ProdState>,
    req: IntentBeginReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let token = state
        .service
        .begin_gesture_intent(req.intent)
        .map_err(|e| state.fail(e))?;
    Ok(token_json(token))
}

/// 应用一批补丁：整批校验、序号严格递增；首批非法不建草稿。
#[tauri::command]
pub fn prod_gesture_apply_intent(
    state: State<'_, ProdState>,
    req: IntentApplyReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    if req.patches.is_empty() || req.patches.len() > 8 {
        return Err(state.fail(ServiceError::Fault("bad_patch_batch")));
    }
    let mut built = Vec::with_capacity(req.patches.len());
    for patch in req.patches {
        built.push(to_patch(patch).map_err(|code| state.fail(ServiceError::Fault(code)))?);
    }
    let draft = state
        .service
        .draft_apply_intent(req.token.token(), req.intent, req.seq, &built)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "draft": document_json(&draft),
        "renderGeneration": state.service.render_generation(),
    }))
}

/// 确认显式意图；重复结束返回 `unchanged` 回执。
#[tauri::command]
pub fn prod_gesture_commit_intent(
    state: State<'_, ProdState>,
    req: IntentCommitReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .draft_commit_intent(req.token.token(), req.intent)
        .map_err(|e| state.fail(e))?;
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    Ok(json!({
        "outcome": if matches!(outcome, CommitOutcome::Committed { .. }) { "committed" } else { "unchanged" },
        "revision": snapshot.revision,
        "imagingId": snapshot.imaging_id(),
        "document": state.service.document().map(|d| document_json(&d)),
        "renderGeneration": state.service.render_generation(),
        "save": save_state_json(&state.service.save_state()),
    }))
}

/// 取消显式意图（可早于 begin 抵达）。
#[tauri::command]
pub fn prod_gesture_cancel_intent(
    state: State<'_, ProdState>,
    req: IntentRefReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let restored = state
        .service
        .draft_cancel_intent(req.intent)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "document": document_json(&restored) }))
}

/// 撤销：恢复完整文档内容并作为新修订发布（同时排队保存）。
#[tauri::command]
pub fn prod_undo(
    state: State<'_, ProdState>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let record = state.service.undo().map_err(|e| state.fail(e))?;
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    Ok(json!({
        "revision": record.revision,
        "imagingId": snapshot.imaging_id(),
        "document": document_json(&record.document),
        "history": {"undo": state.service.undo_depth(), "redo": state.service.redo_depth()},
        "renderGeneration": state.service.render_generation(),
        "save": save_state_json(&state.service.save_state()),
    }))
}

/// 重做。
#[tauri::command]
pub fn prod_redo(
    state: State<'_, ProdState>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let record = state.service.redo().map_err(|e| state.fail(e))?;
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    Ok(json!({
        "revision": record.revision,
        "imagingId": snapshot.imaging_id(),
        "document": document_json(&record.document),
        "history": {"undo": state.service.undo_depth(), "redo": state.service.redo_depth()},
        "renderGeneration": state.service.render_generation(),
        "save": save_state_json(&state.service.save_state()),
    }))
}

/// 保存状态与历史深度（UI 的「未保存／保存中／已保存／保存失败」角标）。
/// 推进编辑上下文：切图、切工具／选区、取景或构图变化、Esc、捕获丢失与切「前」时调用。
///
/// 服务在同一状态锁内取消未确认草稿；此前已确认的修订不回滚，之后到达的旧确认被拒。
#[tauri::command]
pub fn prod_edit_context_bump(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let context = state
        .service
        .invalidate_edit_context()
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "context": context,
        "renderGeneration": state.service.render_generation(),
    }))
}

#[tauri::command]
pub fn prod_edit_status(state: State<'_, ProdState>) -> serde_json::Value {
    json!({
        "revision": state.service.revision(),
        "save": save_state_json(&state.service.save_state()),
        "history": {"undo": state.service.undo_depth(), "redo": state.service.redo_depth()},
        "archive": note_json(&state.service.archive_note()),
        "archiveAttached": state.service.archive_attached(),
        "archiveAttachError": state.archive_attach_error(),
        "dirty": state.service.has_unsaved_edits(),
        "renderGeneration": state.service.render_generation(),
        "editContext": state.service.edit_context(),
        "freeze": freeze_json(&state.service),
    })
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
        "dev": std::env::var("LUMICRAFT_DEV").as_deref() == Ok("1"),
        "c12Trace": c12_trace_enabled(),
    })
}

/// 当前文档（重开回显与调试用）。
#[tauri::command]
pub fn prod_document(state: State<'_, ProdState>) -> Option<serde_json::Value> {
    state.service.document().map(|d| document_json(&d))
}

/// 保存失败后重试同一版。
#[tauri::command]
pub fn prod_save_retry(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.retry_save().map_err(|e| state.fail(e))?;
    Ok(save_state_json(
        &state.service.flush_saves(std::time::Duration::from_secs(5)),
    ))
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
) -> serde_json::Value {
    let status = if !dirty {
        "free"
    } else if matches!(save, SaveState::Failed { .. }) {
        "blocked"
    } else {
        "waiting"
    };
    json!({
        "status": status,
        "save": save_state_json(save),
        "dirty": dirty,
        "frozen": frozen,
        "revision": revision,
    })
}

/// 离页被拦下之后的轮询：不再重复请求离页，只回当前落定情况与会话是否仍冻结。
#[tauri::command]
pub fn prod_leave_poll(state: State<'_, ProdState>) -> serde_json::Value {
    let mut out = leave_poll_json(
        &state.service.save_state(),
        state.service.has_unsaved_edits(),
        state.service.leave_frozen(),
        state.service.revision(),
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

/// 6.3：缓存、预算与阶段汇总。字段都是计数／短标识，不含路径与原片信息。
#[tauri::command]
pub fn prod_diagnostics(state: State<'_, ProdState>) -> serde_json::Value {
    let cache = state.service.cache_stats();
    let budget = state.service.budget_snapshot();
    let summary = state.service.trace_summary();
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
        "memoryScope": lumicraft_service::MEMORY_BOUNDARY,
        "ipcClockScope": lumicraft_service::IPC_BOUNDARY,
        "archiveAttached": state.service.archive_attached(),
        "archiveAttachError": state.archive_attach_error(),
        "c12Trace": c12_trace_enabled(),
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
    const EVENTS: [&str; 8] = [
        "gesture",
        "input",
        "overlay",
        "candidate",
        "preview",
        "draw",
        "finish",
        "cancel",
    ];
    if !EVENTS.contains(&req.event.as_str()) {
        return Err("event not allowed".to_string());
    }
    if req.detail.len() > 768 || req.detail.contains('\n') || req.detail.contains('\r') {
        return Err("invalid fix02 trace detail".to_string());
    }
    append_line(
        &state.log_dir,
        "fix02-trace.jsonl",
        &json!({
            "event": req.event, "intent": req.intent, "seq": req.seq,
            "generation": req.generation, "t": req.t, "detail": req.detail,
        })
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_attach_failure_is_visible_not_silent() {
        let base =
            std::env::temp_dir().join(format!("lumicraft-c12-archive-{}", std::process::id()));
        let logs = base.join("logs");
        let exports = base.join("exports");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::create_dir_all(&exports).unwrap();
        let state = ProdState::new(logs, exports);
        state.ensure_archive();
        assert_eq!(
            state.archive_attach_error().as_deref(),
            Some("archive.data_dir_unavailable")
        );
        let out = open_json(&state, Path::new("/not-a-real-source"));
        assert_eq!(out["archive"]["attached"], json!(false));
        assert_eq!(
            out["archive"]["attachError"],
            json!("archive.data_dir_unavailable")
        );
        std::fs::remove_dir_all(base).ok();
    }

    #[test]
    fn panel_specs_generate_four_four_three_three_and_three_discs_for_both_sources() {
        for source in [SourceKind::Ordinary, SourceKind::Raw] {
            let spec = panel_specs(source);
            let groups = spec["groups"].as_array().expect("groups");
            let counts: Vec<usize> = groups
                .iter()
                .map(|g| g["items"].as_array().expect("items").len())
                .collect();
            assert_eq!(
                counts,
                vec![4, 4, 3, 3, 2],
                "{source:?} 分组必须是 4/4/3/3/2"
            );
            let keys: Vec<String> = groups
                .iter()
                .flat_map(|g| g["items"].as_array().unwrap().iter())
                .map(|item| item["key"].as_str().unwrap().to_string())
                .collect();
            // 基础十四项顺序不变，画质两项独立成组（C08 D1）。
            assert_eq!(
                &keys[..lumicraft_core::C05_KEYS.len()],
                lumicraft_core::C05_KEYS.to_vec(),
                "基础十四项顺序即面板顺序"
            );
            assert_eq!(
                &keys[lumicraft_core::C05_KEYS.len()..],
                vec!["detail.sharpen".to_string(), "detail.denoise".to_string()],
                "画质两项独立成组"
            );
            for item in groups
                .iter()
                .flat_map(|g| g["items"].as_array().unwrap().iter())
            {
                let key = item["key"].as_str().unwrap();
                let core = lumicraft_core::spec_for_str(key).expect("已注册");
                assert_eq!(
                    item["min"].as_f64().unwrap(),
                    f64::from(core.min),
                    "{key} min"
                );
                assert_eq!(
                    item["max"].as_f64().unwrap(),
                    f64::from(core.max),
                    "{key} max"
                );
                assert_eq!(
                    item["step"].as_f64().unwrap(),
                    f64::from(core.step),
                    "{key} step"
                );
                assert!(
                    !item["label"].as_str().unwrap().is_empty(),
                    "{key} 必须有名称"
                );
                assert_eq!(item["applicable"], true, "{key} 两类源都适用");
            }
            let discs = spec["discs"].as_array().expect("discs");
            assert_eq!(discs.len(), 3, "{source:?} 必须有三个圆盘");
            assert_eq!(discs[0]["x"]["key"], "color.temperature");
            assert_eq!(discs[0]["y"]["key"], "exposure.ev");
            assert_eq!(discs[1]["x"]["key"], "tone.shadows");
            assert_eq!(discs[1]["y"]["key"], "tone.highlights");
            assert_eq!(discs[2]["x"]["key"], "color.vibrance");
            assert_eq!(discs[2]["y"]["key"], "tone.contrast");
            assert_eq!(
                spec["sourceKind"],
                match source {
                    SourceKind::Ordinary => "ordinary",
                    SourceKind::Raw => "raw",
                },
                "源语义由 Rust 返回，不由 UI 推导"
            );
        }
    }

    #[test]
    fn protocol_stage_names_are_fixed() {
        // 固定口径：6.3 报告按这些阶段汇总，改名等于换协议。
        assert_eq!(
            ServiceError::Busy("export").stable_code(),
            "service.busy.export"
        );
        let meta = FrameMeta {
            version: lumicraft_service::FRAME_VERSION,
            source_id: "sha256:abc#png".to_string(),
            view_generation: 1,
            viewport: ViewportSignature {
                width: 2,
                height: 2,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            edit_generation: 1,
            seq: 1,
            plan_id: "p".to_string(),
            width: 2,
            height: 2,
            color_space: "srgb".to_string(),
            accepted: true,
            render_us: 1,
            composition: lumicraft_service::CompositionWire::neutral((2, 2), 1),
        };
        let bytes = lumicraft_service::frame::encode(&meta, &[0; 16]).unwrap();
        let decoded = lumicraft_service::frame::decode(&bytes).unwrap();
        assert!(decoded.meta.accepted);
        assert_eq!(decoded.meta.color_space, "srgb");
    }

    #[test]
    fn only_a_settled_leave_verdict_allows_the_window_to_close() {
        // 关闭拦截的判定表：等待与失败都必须把窗口留在当前页（W03）。
        assert_eq!(close_action(&LeaveStatus::Free), CloseAction::Allow);
        assert_eq!(close_action(&LeaveStatus::NoSession), CloseAction::Allow);
        assert_eq!(
            close_action(&LeaveStatus::Waiting { revision: 2 }),
            CloseAction::Prevent
        );
        assert_eq!(
            close_action(&LeaveStatus::Blocked {
                revision: 2,
                code: "service.archive.write",
            }),
            CloseAction::Prevent
        );
        // 前端按 status 字符串分支，这里改名等于改协议。
        assert_eq!(
            leave_json(&LeaveStatus::Waiting { revision: 3 })["status"],
            "waiting"
        );
        assert_eq!(
            leave_json(&LeaveStatus::Blocked {
                revision: 3,
                code: "service.archive.write",
            })["code"],
            "service.archive.write"
        );
    }

    #[test]
    fn leave_poll_never_reports_free_while_dirty() {
        // 未落定 ⇒ 绝不能回 free，否则前端会在写入在途时关窗（旧回执放行）。
        let failed = SaveState::Failed {
            revision: 4,
            code: "service.archive.write",
        };
        assert_eq!(
            leave_poll_json(&failed, true, true, Some(4))["status"],
            "blocked"
        );
        assert_eq!(
            leave_poll_json(&SaveState::Saving { revision: 4 }, true, true, Some(4))["status"],
            "waiting"
        );
        assert_eq!(
            leave_poll_json(&SaveState::Saved { revision: 4 }, false, true, Some(4))["status"],
            "free"
        );
        // 未接入存档：没有东西可等，直接可走
        assert_eq!(
            leave_poll_json(&SaveState::Detached, false, true, Some(4))["status"],
            "free"
        );
    }

    fn export_req(name: &str, path: Option<&str>, format: &str) -> ExportReq {
        ExportReq {
            output_name: name.to_string(),
            format: format.to_string(),
            session: "b".repeat(64),
            target_path: path.map(str::to_string),
        }
    }

    #[test]
    fn stale_export_dialog_is_rejected_by_its_own_session() {
        // T30「旧对话框按会话拒绝」的壳层面：令牌在打开对话框前记下，
        // 对话框回来时会话已换图 ⇒ 拒；没有会话 ⇒ 拒；令牌相符 ⇒ 放行。
        let current = "17";
        assert!(export_session_guard(Some(current), current).is_ok());
        assert_eq!(
            export_session_guard(Some("18"), current)
                .unwrap_err()
                .stable_code(),
            "service.stale.export_session",
            "迟到对话框不得替另一张照片接纳"
        );
        assert_eq!(
            export_session_guard(None, current)
                .unwrap_err()
                .stable_code(),
            "service.session.none"
        );
    }

    #[test]
    fn export_target_must_be_absolute_and_match_the_chosen_format() {
        let dir = PathBuf::from("/tmp/lumicraft-export");
        // 没走原生对话框（自动化复跑路径）：落进默认导出目录
        assert_eq!(
            resolve_export_target(&export_req("shot-1", None, "png"), OutputFormat::Png, &dir)
                .unwrap(),
            dir.join("shot-1.png")
        );
        // 对话框给的绝对路径按原样使用（含中文名）
        assert_eq!(
            resolve_export_target(
                &export_req("ignored", Some("/Users/me/Desktop/成片.png"), "png"),
                OutputFormat::Png,
                &dir,
            )
            .unwrap(),
            PathBuf::from("/Users/me/Desktop/成片.png")
        );
        // 用户在对话框里改名改掉扩展名 ⇒ 拒；相对路径（无法定位到用户选的目录）⇒ 拒
        assert_eq!(
            resolve_export_target(
                &export_req("x", Some("/tmp/a.jpg"), "png"),
                OutputFormat::Png,
                &dir
            )
            .unwrap_err()
            .stable_code(),
            "service.fault.target_format_mismatch"
        );
        assert_eq!(
            resolve_export_target(
                &export_req("x", Some("a.png"), "png"),
                OutputFormat::Png,
                &dir
            )
            .unwrap_err()
            .stable_code(),
            "service.fault.target_not_absolute"
        );
        // jpg 与 jpeg 都算 JPEG，不能因为浏览器风格的后缀名差异误拒
        assert!(
            resolve_export_target(
                &export_req("x", Some("/tmp/a.jpeg"), "jpeg"),
                OutputFormat::Jpeg,
                &dir,
            )
            .is_ok()
        );
    }

    // ---- C06 T08：构图工具的一次操作 ----

    fn compose_req(op: &str) -> ComposeReq {
        ComposeReq {
            op: op.to_string(),
            framing: WireFraming {
                quarter_turns: 0,
                angle_tenths: 0,
            },
            crop: None,
            clockwise: true,
            tenths: None,
            from: None,
            to: None,
            aspect: None,
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> WireCrop {
        WireCrop {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn rotate_turns_the_frame_and_carries_the_crop_as_integers() {
        let source = lumicraft_core::Extent::new(400, 300);
        let mut req = compose_req("rotate");
        req.crop = Some(rect(10, 20, 100, 60));
        let (framing, crop) = compose_next(source, req).unwrap();
        assert_eq!(framing.quarter_turns, 1);
        let crop = crop.expect("有裁框时旋转后仍是裁框");
        // 顺时针：x' = 旧 G 高 − y − h，y' = x，宽高互换
        assert_eq!((crop.x, crop.y), (300 - 20 - 60, 10));
        assert_eq!((crop.width, crop.height), (60, 100));

        // 连续四次回到同一构图与同一裁框
        let mut framing_now = lumicraft_core::Framing::NEUTRAL;
        let mut crop_now = Some(CropRect {
            x: 10,
            y: 20,
            width: 100,
            height: 60,
        });
        for _ in 0..4 {
            let mut req = compose_req("rotate");
            req.framing = WireFraming {
                quarter_turns: framing_now.quarter_turns,
                angle_tenths: framing_now.angle_tenths,
            };
            req.crop = crop_now.map(|c| rect(c.x, c.y, c.width, c.height));
            let (next, next_crop) = compose_next(source, req).unwrap();
            framing_now = next;
            crop_now = next_crop;
        }
        assert_eq!(framing_now, lumicraft_core::Framing::NEUTRAL);
        assert_eq!(
            crop_now.map(|c| (c.x, c.y, c.width, c.height)),
            Some((10, 20, 100, 60))
        );
    }

    #[test]
    fn angle_changes_reframe_the_crop_and_return_to_zero() {
        let source = lumicraft_core::Extent::new(400, 300);
        let mut req = compose_req("angle");
        req.tenths = Some(200);
        req.crop = Some(rect(10, 10, 380, 280));
        let (framing, crop) = compose_next(source, req).unwrap();
        assert_eq!(framing.angle_tenths, 200);
        let crop = crop.expect("细转必须有内接裁框");
        // 新裁框必须落在新 G 的源四边形内
        let geometry = lumicraft_core::FrameGeometry::new(source, framing, Some(crop)).unwrap();
        assert!(geometry.contains_crop(crop));
        assert!(crop.width >= 1 && crop.height >= 1);

        // 角度回 0：裁框保留且合法，不强制清空
        let mut back = compose_req("angle");
        back.framing = WireFraming {
            quarter_turns: 0,
            angle_tenths: 200,
        };
        back.tenths = Some(0);
        back.crop = Some(rect(crop.x, crop.y, crop.width, crop.height));
        let (framing, crop) = compose_next(source, back).unwrap();
        assert_eq!(framing, lumicraft_core::Framing::NEUTRAL);
        assert!(crop.is_some(), "回零不该把用户框丢掉");
    }

    #[test]
    fn level_cancels_the_drawn_slope_and_ignores_direction() {
        let source = lumicraft_core::Extent::new(400, 300);
        let mut req = compose_req("level");
        req.framing = WireFraming {
            quarter_turns: 0,
            angle_tenths: 100,
        };
        // 画一条向右下 5° 的线：当前 +10° 应被抵消到 +5°
        let dx = 100.0f32;
        let dy = dx * 5.0f32.to_radians().tan();
        req.from = Some(WirePoint { x: 50.0, y: 50.0 });
        req.to = Some(WirePoint {
            x: 50.0 + dx,
            y: 50.0 + dy,
        });
        let (framing, _) = compose_next(source, req).unwrap();
        assert_eq!(framing.angle_tenths, 50);

        // 反向画同一条线结果相同
        let mut reverse = compose_req("level");
        reverse.framing = WireFraming {
            quarter_turns: 0,
            angle_tenths: 100,
        };
        reverse.from = Some(WirePoint {
            x: 150.0,
            y: 50.0 + dy,
        });
        reverse.to = Some(WirePoint { x: 50.0, y: 50.0 });
        let (framing_rev, _) = compose_next(source, reverse).unwrap();
        assert_eq!(framing_rev.angle_tenths, 50);

        // 退化线段：明确拒绝而不是猜一个角度
        let mut degenerate = compose_req("level");
        degenerate.from = Some(WirePoint { x: 10.0, y: 10.0 });
        degenerate.to = Some(WirePoint { x: 10.0, y: 10.0 });
        assert_eq!(
            compose_next(source, degenerate),
            Err("compose.invalid_line")
        );
    }

    #[test]
    fn aspect_refits_the_current_box_without_growing_it() {
        let source = lumicraft_core::Extent::new(400, 300);
        let mut req = compose_req("aspect");
        req.crop = Some(rect(0, 0, 400, 300));
        req.aspect = Some("16:9".to_string());
        let (framing, crop) = compose_next(source, req).unwrap();
        assert_eq!(framing, lumicraft_core::Framing::NEUTRAL);
        let crop = crop.unwrap();
        assert_eq!(
            (crop.width, crop.height),
            (400, 225),
            "只缩不放，落最简整数比"
        );
        assert!(crop.x == 0 && crop.y == (300 - 225) / 2, "在框内居中");

        // 当前候选仍是比例锁内的框时原样保留
        let mut again = compose_req("aspect");
        again.crop = Some(rect(crop.x, crop.y, crop.width, crop.height));
        again.aspect = Some("16:9".to_string());
        let (_, same) = compose_next(source, again).unwrap();
        assert_eq!(
            same.map(|c| (c.x, c.y, c.width, c.height)),
            Some((crop.x, crop.y, 400, 225))
        );
    }

    #[test]
    fn reset_returns_to_the_neutral_full_frame() {
        let source = lumicraft_core::Extent::new(400, 300);
        let mut req = compose_req("reset");
        req.framing = WireFraming {
            quarter_turns: 2,
            angle_tenths: -150,
        };
        req.crop = Some(rect(10, 10, 50, 40));
        let (framing, crop) = compose_next(source, req).unwrap();
        assert_eq!(framing, lumicraft_core::Framing::NEUTRAL);
        assert_eq!(crop, None);
        // 未知操作明确报错，不静默返回原值
        assert_eq!(
            compose_next(source, compose_req("magnify")),
            Err("compose.unknown_op")
        );
    }

    // ---- C06 T09：曲线的线上补丁 ----

    #[test]
    fn curve_patches_map_the_channel_and_reset_to_null() {
        let req: PatchReq = serde_json::from_value(json!({
            "kind": "curve",
            "channel": "blue",
            "curve": { "points": [
                { "x": 0, "y": 0 },
                { "x": 2048, "y": 2600 },
                { "x": 4096, "y": 4096 }
            ] }
        }))
        .unwrap();
        match to_patch(req).unwrap() {
            EditPatch::Curve { channel, curve } => {
                assert_eq!(channel, lumicraft_core::CurveChannel::Blue);
                let points = curve.expect("带上点才是修改").points;
                assert_eq!(points.len(), 3);
                assert_eq!((points[1].x, points[1].y), (2048, 2600));
            }
            other => panic!("必须是曲线补丁：{other:?}"),
        }
        // null 点集 = 重置该通道（与"不设置"同义）
        let reset: PatchReq = serde_json::from_value(json!({
            "kind": "curve",
            "channel": "rgb",
            "curve": null
        }))
        .unwrap();
        assert!(matches!(
            to_patch(reset).unwrap(),
            EditPatch::Curve {
                channel: lumicraft_core::CurveChannel::Rgb,
                curve: None
            }
        ));
        // 未知通道明确拒绝，不猜成 rgb
        let bad: PatchReq = serde_json::from_value(json!({
            "kind": "curve",
            "channel": "magenta",
            "curve": null
        }))
        .unwrap();
        assert_eq!(to_patch(bad), Err("curve patch needs a known channel"));
    }

    // ---- C06 T10：颜色混合的线上补丁 ----

    #[test]
    fn mix_patches_map_the_band_and_reset_to_neutral() {
        let req: PatchReq = serde_json::from_value(json!({
            "kind": "mix",
            "band": "blue",
            "adjust": { "hueShift": -12, "saturation": 20, "lightness": -5 }
        }))
        .unwrap();
        match to_patch(req).unwrap() {
            EditPatch::ColorBand { band, adjust } => {
                assert_eq!(band, lumicraft_core::HueBand::Blue);
                assert_eq!(adjust.hue_shift, -12);
                assert_eq!(adjust.saturation, 20);
                assert_eq!(adjust.lightness, -5);
            }
            other => panic!("必须是单色域补丁：{other:?}"),
        }
        // null = 重置该色域；与三轴全零同义，且只改这一域
        let reset: PatchReq = serde_json::from_value(json!({
            "kind": "mix",
            "band": "magenta",
            "adjust": null
        }))
        .unwrap();
        assert_eq!(
            to_patch(reset).unwrap(),
            EditPatch::ColorBand {
                band: lumicraft_core::HueBand::Magenta,
                adjust: lumicraft_core::BandAdjust::NEUTRAL,
            }
        );
    }

    #[test]
    fn mix_patches_reject_unknown_bands_and_out_of_range_axes() {
        let bad: PatchReq = serde_json::from_value(json!({
            "kind": "mix",
            "band": "teal",
            "adjust": null
        }))
        .unwrap();
        assert_eq!(to_patch(bad), Err("mix patch needs a known band"));
        // 协议层早拒越界，不让坏值进账本再等文档校验
        let wide: PatchReq = serde_json::from_value(json!({
            "kind": "mix",
            "band": "red",
            "adjust": { "hueShift": 31, "saturation": 0, "lightness": 0 }
        }))
        .unwrap();
        assert_eq!(to_patch(wide), Err("mix patch axes out of range"));
        let wide: PatchReq = serde_json::from_value(json!({
            "kind": "mix",
            "band": "red",
            "adjust": { "hueShift": 0, "saturation": 101, "lightness": 0 }
        }))
        .unwrap();
        assert_eq!(to_patch(wide), Err("mix patch axes out of range"));
    }
    #[test]
    fn local_patches_map_ids_geometry_and_params() {
        let region: PatchReq = serde_json::from_value(json!({
            "kind": "localRegion",
            "id": 5,
            "enabled": false,
            "geometry": { "kind": "radial", "center": { "x": 20.0, "y": 10.0 },
                          "radius_x": 8.0, "radius_y": 4.0, "feather": 0.5 },
            "params": { "exposure.ev": 0.75, "tone.highlights": -0.5 }
        }))
        .unwrap();
        match to_patch(region).unwrap() {
            EditPatch::LocalRegion(region) => {
                assert_eq!(region.id, 5);
                assert!(!region.enabled);
                match region.geometry {
                    lumicraft_core::RegionGeometry::Radial {
                        center,
                        radius_x,
                        radius_y,
                        feather,
                    } => {
                        assert_eq!((center.x, center.y), (20.0, 10.0));
                        assert_eq!((radius_x, radius_y, feather), (8.0, 4.0, 0.5));
                    }
                    other => panic!("必须是径向几何：{other:?}"),
                }
                assert_eq!(region.param("exposure.ev"), 0.75);
                assert_eq!(region.param("tone.highlights"), -0.5);
            }
            other => panic!("必须是选区补丁：{other:?}"),
        }
        let stroke: PatchReq = serde_json::from_value(json!({
            "kind": "localRegion",
            "id": 6,
            "geometry": { "kind": "brush", "strokes": [
                { "erase": false, "radius": 12.0, "feather": 0.5,
                  "paths": [ [ { "x": -2.0, "y": 3.0 }, { "x": 9.0, "y": 4.0 } ],
                             [ { "x": 8.0, "y": 1.0 } ] ] }
            ] }
        }))
        .unwrap();
        match to_patch(stroke).unwrap() {
            EditPatch::LocalRegion(region) => {
                assert!(region.enabled, "缺省即启用");
                let lumicraft_core::RegionGeometry::Brush { strokes } = &region.geometry else {
                    panic!("必须是画笔几何");
                };
                assert_eq!(strokes[0].paths.len(), 2, "断笔必须保留为两条子路径");
                assert_eq!(
                    strokes[0].paths[0][0].x, -2.0,
                    "出界点原样上交，由 core 校验"
                );
            }
            other => panic!("必须是选区补丁：{other:?}"),
        }
    }

    #[test]
    fn local_scalar_patches_map_to_param_enable_and_remove() {
        let param: PatchReq = serde_json::from_value(json!({
            "kind": "localParam", "id": 3, "key": "tone.shadows", "value": 0.5
        }))
        .unwrap();
        assert_eq!(
            to_patch(param).unwrap(),
            EditPatch::LocalParam {
                id: 3,
                key: "tone.shadows".into(),
                value: ParamValue::F32(0.5),
            }
        );
        let enable: PatchReq = serde_json::from_value(json!({
            "kind": "localEnabled", "id": 3, "enabled": true
        }))
        .unwrap();
        assert_eq!(
            to_patch(enable).unwrap(),
            EditPatch::LocalEnabled {
                id: 3,
                enabled: true
            }
        );
        let remove: PatchReq = serde_json::from_value(json!({
            "kind": "localRemove", "id": 3
        }))
        .unwrap();
        assert_eq!(to_patch(remove).unwrap(), EditPatch::LocalRemove { id: 3 });
    }

    #[test]
    fn local_patches_reject_bad_keys_and_missing_fields() {
        let bad_key: PatchReq = serde_json::from_value(json!({
            "kind": "localParam", "id": 3, "key": "color.saturation", "value": 1.0
        }))
        .unwrap();
        // 协议层只查形状；白名单在账本层拒绝（value 仍按 f32 带上）
        match to_patch(bad_key).unwrap() {
            EditPatch::LocalParam { key, .. } => assert_eq!(key, "color.saturation"),
            other => panic!("必须是局部参数补丁：{other:?}"),
        }
        let no_id: PatchReq = serde_json::from_value(json!({ "kind": "localRemove" })).unwrap();
        assert_eq!(to_patch(no_id), Err("localRemove patch needs id"));
        let no_geometry: PatchReq =
            serde_json::from_value(json!({ "kind": "localRegion", "id": 1 })).unwrap();
        assert_eq!(
            to_patch(no_geometry),
            Err("localRegion patch needs geometry")
        );
        let non_finite = serde_json::from_value::<PatchReq>(json!({
            "kind": "localParam", "id": 3, "key": "exposure.ev", "value": "NaN"
        }))
        .expect_err("非数值 value 必须在解析层被拒");
        assert!(
            non_finite.to_string().contains("invalid type"),
            "非数值 value 必须在解析层被拒: {non_finite}"
        );
        let unknown_geometry = serde_json::from_value::<PatchReq>(json!({
            "kind": "localRegion", "id": 1, "geometry": { "kind": "magic" }
        }))
        .expect_err("未知几何必须被拒");
        assert!(
            unknown_geometry.to_string().contains("unknown variant"),
            "未知几何必须被拒: {unknown_geometry}"
        );
    }
}
