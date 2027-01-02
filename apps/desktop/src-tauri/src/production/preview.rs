// FIX04 D3 · 构图、视口与预览命令：wire 与求解辅助随组。
use super::edit::{FrameExtrasWireReq, WirePoint};
use super::*;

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
    /// 取景目标："fit" | "full100" | "cropview" | "scaled"（V3-03/2.1 中间倍率）
    pub mode: String,
    /// 仅 `scaled`：取样成片矩形的尺寸（原点仍是 x/y）；`width`/`height` 是输出物理像素。
    #[serde(default)]
    pub region_width: u32,
    #[serde(default)]
    pub region_height: u32,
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
    /// V3-03/3.4：发起时固定的送显目标（"srgb" | "display-p3"）。未知值回退 sRGB。
    #[serde(default)]
    pub display_target: String,
    /// V3-03/3.4：发起时固定的显示环境代次；换屏后旧代次的帧必须被前端拒收。
    #[serde(default)]
    pub display_generation: u64,
    #[serde(default)]
    pub edr_headroom: Option<f32>,
    /// V4-05：全局曝光等活跃手势候选的意图；普通/确认请求缺省。
    #[serde(default)]
    pub gesture_intent: Option<u64>,
    /// V4-12/10：按需工作图曝光/色域诊断（默认关闭）。
    #[serde(default)]
    pub diagnose_exposure: bool,
    #[serde(default)]
    pub diagnose_gamut: bool,
    /// V4-15/4：候选预览——服务端候选段 + 临时深度附件替换确认配方（不写档库）。
    #[serde(default)]
    pub blur_candidate: bool,
    /// FIX10：换底草稿候选预览开关与候选代次（正常/检查底都由服务端候选求值）。
    #[serde(default)]
    pub background_candidate: bool,
    #[serde(default)]
    pub background_candidate_generation: u64,
    /// V4-24/3.1：生成候选呈现槽代次（0 表示无候选；修边/换候选后须重新呈现）。
    #[serde(default)]
    pub generative_candidate_generation: u64,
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
    let (framing, crop, extras) =
        compose_next(source, req).map_err(|code| state.fail(ServiceError::Fault(code)))?;
    let extras_json = extras.map(|extras| {
        json!({
            "version": extras.version,
            "flipH": extras.flip_h,
            "flipV": extras.flip_v,
            "perspectivePMilli": extras.perspective_p_milli,
            "perspectiveQMilli": extras.perspective_q_milli,
            "aspectMilli": extras.aspect_milli,
            "zoomMilli": extras.zoom_milli,
            "offsetXMilli": extras.offset_x_milli,
            "offsetYMilli": extras.offset_y_milli,
            "blank": match extras.blank {
                lumicraft_core::BlankPolicy::CropBlank => "crop",
                lumicraft_core::BlankPolicy::KeepBlank => "keep",
            },
        })
    });
    Ok(json!({
        "framing": {
            "quarterTurns": framing.quarter_turns,
            "angleTenths": framing.angle_tenths,
        },
        "crop": crop.map(|c| json!({
            "x": c.x, "y": c.y, "width": c.width, "height": c.height,
        })),
        "frameExtras": extras_json,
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
    /// V3-07：当前候选的构图扩展段（工具草稿值）。
    #[serde(default)]
    pub frame_extras: Option<FrameExtrasWireReq>,
    /// V3-07 数值型操作的目标值（透视 p/q、缩放、位移、长宽、细转等在 0.1° 之外）。
    #[serde(default)]
    pub p_milli: Option<i32>,
    #[serde(default)]
    pub q_milli: Option<i32>,
    #[serde(default)]
    pub zoom_milli: Option<u32>,
    #[serde(default)]
    pub aspect_milli: Option<u32>,
    #[serde(default)]
    pub offset_x_milli: Option<i32>,
    #[serde(default)]
    pub offset_y_milli: Option<i32>,
    /// V3-07 `op = "blank"`：空白策略（"crop" | "keep"）。
    #[serde(default)]
    pub blank: Option<String>,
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

/// 裁框在新几何下是否合法；不合法时按当前框形状收回有效四边形（保中心、只缩不放）。
/// 保留空白策略下裁框允许越出有效画面，合法性只要求仍含有效内容。
fn refit_crop_under(
    source: lumicraft_core::Extent,
    framing: lumicraft_core::Framing,
    crop: Option<CropRect>,
    extras: Option<&lumicraft_core::FrameExtras>,
) -> Result<Option<CropRect>, &'static str> {
    use lumicraft_core::FrameGeometry;
    if crop.is_none()
        && framing.angle_tenths == 0
        && extras.is_none_or(lumicraft_core::FrameExtras::is_neutral)
    {
        return Ok(None);
    }
    let extras_owned = extras.cloned();
    let viewer = FrameGeometry::grid_of_extras(source, framing, extras_owned.clone())
        .map_err(|_| "compose.invalid_geometry")?;
    if let Some(crop) = crop {
        if FrameGeometry::new_extras(source, framing, Some(crop), extras_owned).is_ok() {
            return Ok(Some(crop));
        }
        return lumicraft_core::fit_crop(&viewer, crop, None)
            .map(Some)
            .ok_or("compose.no_solution");
    }
    // 无裁框时补一个覆盖有效画面的框：扩展变换可能收窄或偏移有效四边形，
    // 裁切空白策略下必须把整幅 G 收进有效四边形内，不能直接写满网格。
    let full = CropRect::full(viewer.grid().width, viewer.grid().height);
    if viewer.contains_crop(full) {
        return Ok(Some(full));
    }
    lumicraft_core::fit_crop(&viewer, full, None)
        .map(Some)
        .ok_or("compose.no_solution")
}

/// 单个几何参数复位使扩展段回到中性时，如果当前裁框正是上一状态自动补出的整幅框，
/// 一并撤回该自动裁框，恢复无框全幅；用户自己拖出的裁框保持不动。
fn clear_auto_crop_on_neutral(
    source: lumicraft_core::Extent,
    framing: lumicraft_core::Framing,
    old_crop: Option<CropRect>,
    old_extras: Option<&lumicraft_core::FrameExtras>,
    next_extras: &lumicraft_core::FrameExtras,
    next_crop: Option<CropRect>,
) -> Result<Option<CropRect>, &'static str> {
    if framing.angle_tenths != 0 || !next_extras.is_neutral() {
        return Ok(next_crop);
    }
    let (Some(old_crop), Some(next_crop)) = (old_crop, next_crop) else {
        return Ok(next_crop);
    };
    let auto = refit_crop_under(source, framing, None, old_extras)?;
    if auto == Some(old_crop) && next_crop == old_crop {
        return Ok(None);
    }
    Ok(Some(next_crop))
}

/// 纯几何：把一次构图操作解成新的（构图角，裁框，扩展段）。
pub(super) fn compose_next(
    source: lumicraft_core::Extent,
    req: ComposeReq,
) -> Result<
    (
        lumicraft_core::Framing,
        Option<CropRect>,
        Option<lumicraft_core::FrameExtras>,
    ),
    &'static str,
> {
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
    let extras = match req.frame_extras {
        Some(wire) => {
            let extras = wire.into_core().map_err(|_| "compose.invalid_extras")?;
            (!extras.is_neutral()).then_some(extras)
        }
        None => None,
    };
    let aspect: Option<AspectRatio> = parse_aspect(req.aspect.as_deref());
    let done = |framing, crop, extras| Ok((framing, crop, extras));
    match req.op.as_str() {
        "rotate" => {
            let (next_framing, next_crop) =
                lumicraft_core::rotate_composition(source, framing, crop, req.clockwise)
                    .map_err(|_| "compose.no_solution")?;
            let next_crop = refit_crop_under(source, next_framing, next_crop, extras.as_ref())?;
            done(next_framing, next_crop, extras)
        }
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
                return done(framing, crop, extras);
            }
            let fitted = lumicraft_core::reframe_crop(source, framing, crop, next, aspect)
                .ok_or("compose.no_solution")?;
            done(next, Some(fitted), extras)
        }
        "aspect" => {
            let geometry = FrameGeometry::grid_of_extras(source, framing, extras.clone())
                .map_err(|_| "compose.invalid_framing")?;
            let grid = geometry.grid();
            let desired = crop.unwrap_or_else(|| CropRect::full(grid.width, grid.height));
            let fitted = fit_crop(&geometry, desired, aspect).ok_or("compose.no_solution")?;
            done(framing, Some(fitted), extras)
        }
        // ---- V3-07 新增几何操作：改扩展段，裁框随有效区重收 ----
        "flipH" | "flipV" => {
            let mut next = extras.clone().unwrap_or_default();
            if req.op == "flipH" {
                next.flip_h = !next.flip_h;
            } else {
                next.flip_v = !next.flip_v;
            }
            let next_crop = refit_crop_under(source, framing, crop, Some(&next))?;
            let next_crop = clear_auto_crop_on_neutral(
                source,
                framing,
                crop,
                extras.as_ref(),
                &next,
                next_crop,
            )?;
            done(framing, next_crop, Some(next))
        }
        "perspective" => {
            let mut next = extras.clone().unwrap_or_default();
            next.perspective_p_milli = req.p_milli.ok_or("compose.invalid_perspective")?;
            next.perspective_q_milli = req.q_milli.ok_or("compose.invalid_perspective")?;
            next.validate().map_err(|_| "compose.invalid_perspective")?;
            let next_crop = refit_crop_under(source, framing, crop, Some(&next))?;
            let next_crop = clear_auto_crop_on_neutral(
                source,
                framing,
                crop,
                extras.as_ref(),
                &next,
                next_crop,
            )?;
            done(framing, next_crop, Some(next))
        }
        "aspectScale" => {
            let mut next = extras.clone().unwrap_or_default();
            next.aspect_milli = req.aspect_milli.ok_or("compose.invalid_aspect")?;
            next.validate().map_err(|_| "compose.invalid_aspect")?;
            let next_crop = refit_crop_under(source, framing, crop, Some(&next))?;
            let next_crop = clear_auto_crop_on_neutral(
                source,
                framing,
                crop,
                extras.as_ref(),
                &next,
                next_crop,
            )?;
            done(framing, next_crop, Some(next))
        }
        "zoom" | "offset" => {
            let mut next = extras.clone().unwrap_or_default();
            if let Some(zoom) = req.zoom_milli {
                next.zoom_milli = zoom;
            }
            if let Some(x) = req.offset_x_milli {
                next.offset_x_milli = x;
            }
            if let Some(y) = req.offset_y_milli {
                next.offset_y_milli = y;
            }
            next.validate().map_err(|_| "compose.invalid_transform")?;
            let next_crop = refit_crop_under(source, framing, crop, Some(&next))?;
            let next_crop = clear_auto_crop_on_neutral(
                source,
                framing,
                crop,
                extras.as_ref(),
                &next,
                next_crop,
            )?;
            done(framing, next_crop, Some(next))
        }
        "blank" => {
            let mut next = extras.clone().unwrap_or_default();
            next.blank = match req.blank.as_deref() {
                Some("keep") => lumicraft_core::BlankPolicy::KeepBlank,
                _ => lumicraft_core::BlankPolicy::CropBlank,
            };
            let next_crop = refit_crop_under(source, framing, crop, Some(&next))?;
            let next_crop = clear_auto_crop_on_neutral(
                source,
                framing,
                crop,
                extras.as_ref(),
                &next,
                next_crop,
            )?;
            done(framing, next_crop, Some(next))
        }
        "reset" => done(Framing::NEUTRAL, None, None),
        _ => Err("compose.unknown_op"),
    }
}

/// C06 T07：返回三种观察配方各自的构图回执（G／O 尺寸、四角、构图身份）。
///
/// 前端必须先拿它再做 100% 取片与覆盖层映射：旋转后 G 与源网格不同，前端不重算旋转。
#[tauri::command]
pub async fn prod_geometry(
    state: State<'_, ProdState>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let after = state
        .service
        .composition(&Observation::After)
        .map_err(|e| state.fail(e))?;
    let before = state
        .service
        .composition(&Observation::Before)
        .map_err(|e| state.fail(e))?;
    let crop_view = state
        .service
        .composition(&Observation::CropTool)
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

pub type PreviewResponse = (Response, Option<(u64, super::edr::EdrFrame)>);

struct QueuedPreview {
    req: PreviewReq,
    request_us: Option<u64>,
    reply: tokio::sync::oneshot::Sender<Result<PreviewResponse, ServiceError>>,
}

#[derive(Default)]
struct SchedulerState {
    busy: bool,
    pending: Option<QueuedPreview>,
}

/// V4-05：主画布预览调度（3.2）。统一持有一个执行槽和一个可替换待办：
/// - 空槽立即派工作线程；占用时新请求只登记/替换待办，不开始昂贵准备；
/// - 被替换的待办立即以 `preview.superseded` 回传作废结果；
/// - 在途工作释放执行槽时由同一调度消费最新待办；完成后若无待办再释放槽；
/// - 界面限时与帧租约各自结算：跨过界面截止的旧请求照常完成并回传，由其 ACK 归还。
pub struct PreviewScheduler {
    state: std::sync::Mutex<SchedulerState>,
    runner:
        Box<dyn Fn(PreviewReq, Option<u64>) -> Result<PreviewResponse, ServiceError> + Send + Sync>,
}

impl std::fmt::Debug for PreviewScheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewScheduler")
            .field("busy", &lock_scheduler(&self.state).busy)
            .finish()
    }
}

fn lock_scheduler<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl PreviewScheduler {
    #[must_use]
    pub fn new(
        service: Arc<lumicraft_service::EditorService>,
        log_dir: PathBuf,
        origin: Arc<Instant>,
        photo_stage: Arc<super::photo::PhotoStage>,
        diagnostics: Arc<super::diagnostics::DiagnosticsStore>,
    ) -> Self {
        Self::with_runner(Box::new(move |req, request_us| {
            prod_preview_blocking(
                &service,
                &log_dir,
                origin.as_ref(),
                request_us,
                &photo_stage,
                &diagnostics,
                req,
            )
        }))
    }

    /// 测试/受控接线：用显式执行体构造调度（不触碰真实成像）。
    #[doc(hidden)]
    #[must_use]
    pub fn with_runner(
        runner: Box<
            dyn Fn(PreviewReq, Option<u64>) -> Result<PreviewResponse, ServiceError> + Send + Sync,
        >,
    ) -> Self {
        Self {
            state: std::sync::Mutex::new(SchedulerState::default()),
            runner,
        }
    }

    /// 提交一个主画布预览请求，返回等待结果的接收端。
    pub fn submit(
        self: &Arc<Self>,
        req: PreviewReq,
        request_us: Option<u64>,
    ) -> tokio::sync::oneshot::Receiver<Result<PreviewResponse, ServiceError>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job = QueuedPreview {
            req,
            request_us,
            reply: tx,
        };
        let mut state = lock_scheduler(&self.state);
        if state.busy {
            if let Some(old) = state.pending.replace(job) {
                // 淘汰待办：立即结束被替换的请求并回传作废结果。
                let _ = old
                    .reply
                    .send(Err(ServiceError::Stale("preview_superseded")));
            }
            return rx;
        }
        state.busy = true;
        drop(state);
        self.spawn_worker(job);
        rx
    }

    fn spawn_worker(self: &Arc<Self>, first: QueuedPreview) {
        let scheduler = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("lumicraft-preview".to_string())
            .spawn(move || {
                let mut job = Some(first);
                while let Some(current) = job.take() {
                    let outcome = (scheduler.runner)(current.req, current.request_us);
                    let _ = current.reply.send(outcome);
                    // 完成移交：取最新待办，或在同一把锁下释放执行槽。
                    let next = {
                        let mut state = lock_scheduler(&scheduler.state);
                        match state.pending.take() {
                            Some(next) => Some(next),
                            None => {
                                state.busy = false;
                                None
                            }
                        }
                    };
                    job = next;
                }
            });
        if spawned.is_err() {
            // 线程创建失败：释放执行槽；首个任务随闭包丢弃，接收端按工作失败结束。
            let mut state = lock_scheduler(&self.state);
            state.busy = false;
        }
    }
}

/// 6.2：返回 4 字节小端元数长度 + JSON + RGBA8；控制消息永不带像素。
///
/// V3-01/T03：异步命令。主线程只做快速门禁，随后把请求交给调度排队；
/// 调度持有唯一执行槽与可替换待办，跨过界面截止的旧请求完成后由其 ACK 回收租约。
#[tauri::command]
pub async fn prod_preview(
    state: State<'_, ProdState>,
    req: PreviewReq,
) -> Result<Response, String> {
    // 主线程快速门禁：真实封包从未应答的实例不再接纳新帧；在途租约不靠超时归还。
    if state.service.frames_quarantined() {
        return Err(state.fail(ServiceError::FrameQuarantined));
    }
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    if req.width == 0 || req.height == 0 || req.width > 16_384 || req.height > 16_384 {
        return Err(state.fail(ServiceError::Fault("invalid_viewport")));
    }
    let request_us = c12_trace_enabled().then(|| state.process_us());
    let rx = state.preview_scheduler.submit(req, request_us);
    let outcome = rx
        .await
        .map_err(|_| ServiceError::Fault("preview.worker"))
        .and_then(|outcome| outcome);
    match outcome {
        Ok((response, native)) => {
            if let Some((seq, frame)) = native {
                state.edr_frame.store(format!("preview:{seq}"), frame);
            }
            Ok(response)
        }
        // 被更新待办替换：受控作废结果，前端按过期待办安静忽略。
        Err(ServiceError::Stale("preview_superseded")) => Err("preview.superseded".to_string()),
        Err(error) => Err(state.fail(error)),
    }
}

/// V4-12/10–11：按帧身份取回按需工作图诊断（统计 + nibble 警示位图）。
#[tauri::command]
pub fn prod_preview_diagnostics(
    state: State<'_, ProdState>,
    key: String,
) -> Result<Response, String> {
    let entry = state
        .diagnostics
        .get(&key)
        .ok_or_else(|| "diagnostics.unavailable".to_string())?;
    let packet = super::diagnostics::encode_packet(&entry)?;
    Ok(Response::new(packet))
}

/// 预览的取票→执行→编码→封包（阻塞部分）。不含任何 `State<'_>` 借用；错误以
/// `ServiceError` 返回，由 async 壳统一 `state.fail` 记录稳定码。
fn prod_preview_blocking(
    service: &lumicraft_service::EditorService,
    log_dir: &std::path::Path,
    origin: &Instant,
    request_us: Option<u64>,
    photo_stage: &super::photo::PhotoStage,
    diagnostics_store: &super::diagnostics::DiagnosticsStore,
    req: PreviewReq,
) -> Result<PreviewResponse, ServiceError> {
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
        // V3-03/2.1：中间倍率——按 x/y + region 尺寸取成片矩形，缩放到 width×height 物理像素。
        "scaled" => {
            if req.region_width == 0 || req.region_height == 0 {
                return Err(ServiceError::Fault("invalid_scaled_region"));
            }
            RenderTarget::Scaled {
                region: PixelRegion {
                    x: req.x,
                    y: req.y,
                    width: req.region_width,
                    height: req.region_height,
                },
                width: req.width,
                height: req.height,
            }
        }
        _ => return Err(ServiceError::Fault("unknown_view_mode")),
    };
    let observation = match req.mode.as_str() {
        "cropview" => Observation::CropTool,
        // V4-08/2.2：改框放大/平移时观察配方独立表达（G 网格的 fit/full100/scaled）。
        _ if req.observe == "crop" => Observation::CropTool,
        // FIX08/R03：修边工具帧——保留编辑但不叠合成层变换，供源坐标落笔。
        _ if req.observe == "edge-tool" => Observation::EdgeTool,
        _ if req.observe == "before" => Observation::Before,
        // V4-24/3.1：候选原位对照的「操作前」仍按确认成片几何呈现，仅不注入候选文档。
        _ if req.observe == "generative:before" => Observation::After,
        // V4-15 · 景深/动态模糊按住对照：只旁路所选子效果（只读投影，不写历史）。
        _ if req.observe == "blur:dof" => Observation::BlurDepthBefore,
        _ if req.observe == "blur:motion" => Observation::BlurMotionBefore,
        _ if req.observe == "refine:liquify" => Observation::RefineLiquifyBefore,
        _ if req.observe == "refine:shaping" => Observation::RefineShapingBefore,
        // V3-15 补齐 · 人像单项/整人前后对照（临时旁路，不改档库）。
        _ if req.observe == "portrait:texture" => Observation::PortraitTextureBefore,
        _ if req.observe == "portrait:tone" => Observation::PortraitToneBefore,
        _ if req.observe == "portrait:light" => Observation::PortraitLightBefore,
        _ if req.observe == "portrait:all" => Observation::PortraitAllBefore,
        // V4-17/13 · 精确单项字段/当前人物/修复项/部位对照（固定目标，只读投影）。
        _ if req.observe.starts_with("portrait:field@") => {
            let rest = req.observe.trim_start_matches("portrait:field@");
            match rest.split_once(':') {
                Some((entry_id, key)) if !entry_id.is_empty() && !key.is_empty() => {
                    Observation::PortraitFieldBefore {
                        entry_id: entry_id.to_string(),
                        key: key.to_string(),
                    }
                }
                _ => Observation::After,
            }
        }
        _ if req.observe.starts_with("portrait:person@")
            || req.observe.starts_with("portrait:all@") =>
        {
            let entry_id = req
                .observe
                .split_once('@')
                .map_or("", |(_, id)| id)
                .to_string();
            if entry_id.is_empty() {
                Observation::After
            } else {
                Observation::PortraitPersonBefore { entry_id }
            }
        }
        _ if req.observe.starts_with("repair:item@") => req
            .observe
            .trim_start_matches("repair:item@")
            .parse::<u32>()
            .map_or(Observation::After, |repair_id| Observation::RepairBefore {
                repair_id,
            }),
        _ if req.observe.starts_with("refine:part@") => {
            let rest = req.observe.trim_start_matches("refine:part@");
            match rest.split_once(':') {
                Some((entry_id, part_id)) if !entry_id.is_empty() && !part_id.is_empty() => {
                    Observation::ShapingPartBefore {
                        entry_id: entry_id.to_string(),
                        part_id: part_id.to_string(),
                    }
                }
                _ => Observation::After,
            }
        }
        // V3-16 · 五官/头发/妆容三组前后对照（临时旁路，不改档库）。
        // `features:<group>@<entryId>` 只旁路当前人物；无 @ 后缀沿用全局旁路。
        _ if req.observe.starts_with("features:") => {
            let (group, target) = req
                .observe
                .trim_start_matches("features:")
                .split_once('@')
                .map_or(
                    (req.observe.trim_start_matches("features:"), ""),
                    |(g, id)| (g, id),
                );
            if target.is_empty() {
                match group {
                    "facial" => Observation::FeatureFacialBefore,
                    "hair" => Observation::FeatureHairBefore,
                    "cosmetic" => Observation::FeatureCosmeticBefore,
                    _ => Observation::FeatureAllBefore,
                }
            } else {
                Observation::feature_before(group, target)
            }
        }
        _ => Observation::After,
    };
    // 先有同代尺寸再取片：请求带着它规划时用的构图身份与编辑代次，
    // 服务侧再核一次（旧 G／O 一律拒绝，不拿旧尺寸钳新视口）。
    let decision = match service.request_preview_composed_candidates(
        req.seq,
        published,
        target,
        observation.clone(),
        &req.composition_id,
        req.edit_generation,
        req.gesture_intent,
        req.blur_candidate,
        req.background_candidate
            .then_some(req.background_candidate_generation),
        (req.generative_candidate_generation != 0).then_some(req.generative_candidate_generation),
    ) {
        Ok(decision) => decision,
        // 手势候选在登记前已确认/取消：该票已过期，按受控作废安静返回。
        Err(ServiceError::Stale("gesture")) => {
            return Err(ServiceError::Stale("preview_superseded"));
        }
        Err(error) => return Err(error),
    };
    let mut task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    // V3-03/3.4：把发起时固定的送显目标与显示代次写进冻结的票；出帧按它选末端变换，
    // 帧元数据再原样带回给前端核对。显示目标不进成像身份/缓存键，只影响送显。
    let display = lumicraft_service::DisplayTarget::from_wire(&req.display_target);
    task.display_target = display;
    task.display_generation = req.display_generation;
    task.diagnostics = lumicraft_service::diagnostics::DiagnosticSelection {
        exposure: req.diagnose_exposure,
        gamut: req.diagnose_gamut,
    };
    // V4-5.5/3.1：原生照片层已就绪且 SDR 时走 GPU 显示纹理直出（元数据帧，不经 RGBA8 IPC）。
    // HDR 查看带 headroom 时也告知目标色域，供 GPU 快路产出 SDR 回退像素与原生 EDR 纹理。
    let hdr_edr_requested = task.snapshot.hdr.is_some()
        && req
            .edr_headroom
            .is_some_and(|value| value.is_finite() && value > 1.0);
    if hdr_edr_requested
        || (super::photo::photo_layer_enabled()
            && task.snapshot.hdr.is_none()
            && photo_stage.native_ready())
    {
        task.native_color_space = Some(match display {
            lumicraft_service::DisplayTarget::DisplayP3 => 1,
            lumicraft_service::DisplayTarget::Srgb => 0,
        });
    }
    if observation == Observation::After && req.mode == "full100" {
        super::fix07_probe::record_ticket(&format!("ticket-{}", req.seq), || {
            let variant = service.variant_info();
            let confirmed = service.revision() == Some(task.snapshot.revision)
                && service.render_generation() == Some(task.identity.edit_generation)
                && service.draft_document().is_none();
            Some(json!({
                "requestSeq": task.seq,
                "sourceId": task.identity.source_id,
                "revision": task.snapshot.revision,
                "variantId": variant.as_ref().map(|entry| &entry.variant_id),
                "revisionToken": variant.as_ref().map(|entry| &entry.revision_token),
                "nonDraft": confirmed,
                "imagingId": task.imaging_identity_for_evidence()?,
            }))
        });
    }
    let started = Instant::now();
    let outcome = service.execute_preview_with_edr(&task, req.edr_headroom);
    // 无论成功失败都要把票交还状态机，否则一次失败会让后续请求永远排在待处理槽里。
    // 帧按值交还，从接纳事件里取回；不再克隆整帧。
    let completion = match outcome {
        Ok(frame) => service.complete_preview(task.token, Ok(frame)),
        Err(error) => {
            let _ = service.complete_preview(task.token, Err(error.clone()));
            return Err(error);
        }
    };
    let mut accepted = None;
    let mut discarded = false;
    for event in completion.events {
        match event {
            PreviewEvent::FrameAccepted(frame) => accepted = Some(frame),
            PreviewEvent::Discarded { .. } => discarded = true,
            _ => {}
        }
    }
    let Some(result) = accepted else {
        // 票在完成前被新请求/确认/取消取代属于正常流程：按受控作废安静返回，不报告故障。
        return Err(if discarded {
            ServiceError::Stale("preview_superseded")
        } else {
            ServiceError::Fault("frame_not_accepted")
        });
    };
    // V3-03/3.4：从帧取出送显目标与代次（像素在此后被移走），写进元数据供前端核对。
    let display_target = result.display_target;
    let display_generation = result.display_generation;
    // V3-08：直方图是帧自带的辅助统计，与帧同票取走。
    let histogram = result.histogram;
    let diagnostics = result.diagnostics;
    let pixels = result.pixels;
    let native = result.native;
    let edr_native = result.edr_native;
    let accepted = task.identity.view_generation == req.view_generation;
    let source_id = service.open_info().map(|i| i.source_id).unwrap_or_default();
    // 帧携带**它自己那份**构图：从这次渲染的快照派生，而不是再读一次账本，
    // 否则并发提交时帧会声称属于一个它并没有画过的几何。
    let extent = service
        .open_info()
        .map(|i| i.effective_size)
        .unwrap_or((0, 0));
    let extent = lumicraft_core::Extent::new(extent.0, extent.1);
    let extras = task.snapshot.frame_extras.clone();
    let geometry = if task.snapshot.crop.is_some() {
        lumicraft_core::FrameGeometry::new_extras(
            extent,
            task.snapshot.framing,
            task.snapshot.crop,
            extras,
        )
    } else {
        lumicraft_core::FrameGeometry::grid_of_extras(extent, task.snapshot.framing, extras)
    };
    let composition = geometry
        .map(|geometry| {
            lumicraft_service::CompositionWire::of(
                &geometry,
                task.identity.edit_generation,
                &observation,
            )
        })
        .map_err(ServiceError::Document)?;
    // FIX08/R03：帧自证"是不是修边可接笔的工具帧"。只有 edge-tool 观察帧是工具帧；
    // 合成帧即便同修订也带 has_layer_transform（照片层非默认变换时），修边一律不接源落点。
    let is_tool = observation == Observation::EdgeTool;
    let has_layer_transform = task
        .snapshot
        .composition
        .as_ref()
        .filter(|stack| stack.enabled)
        .is_some_and(|stack| {
            let neutral = lumicraft_core::LayerTransform::default();
            stack.layers.iter().any(|layer| {
                matches!(layer.content, lumicraft_core::LayerContent::Photo { .. })
                    && (layer.transform.center_x_permille != neutral.center_x_permille
                        || layer.transform.center_y_permille != neutral.center_y_permille
                        || layer.transform.scale_percent != neutral.scale_percent)
            })
        });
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
        color_space: display_target.as_wire().to_string(),
        accepted,
        render_us: started.elapsed().as_micros() as u64,
        composition,
        kind: if is_tool {
            lumicraft_service::FRAME_KIND_C18_TOOL.to_string()
        } else {
            lumicraft_service::FRAME_KIND_COMPOSITE.to_string()
        },
        activation: service.activation_id(),
        revision: task.snapshot.revision,
        has_layer_transform: has_layer_transform && !is_tool,
        display_generation, // V3-03/3.4：发起时固定的显示环境代次，前端据此拒收旧环境迟到帧
        histogram,          // V3-08：工作图直方图（辅助数据，透明视口无样本）
        // V4-05：手势候选冻结的意图与已接纳补丁序号，供前端按同一手势接纳递增候选。
        gesture_intent: task.identity.gesture.as_ref().map(|scope| scope.intent),
        gesture_patch_seq: task.identity.gesture.as_ref().map(|scope| scope.patch_seq),
    };
    // V4-5.5/1.4/3.1：原生照片层模式暂存已接纳帧（GPU 显示纹理优先，否则 RGBA8 回退）。
    let direct_native = super::photo::photo_layer_enabled() && native.is_some();
    if direct_native {
        if let Some(texture) = native {
            photo_stage.stage_native(format!("preview:{}", meta.seq), texture);
        }
    } else if super::photo::photo_layer_enabled() {
        photo_stage.stage(
            format!("preview:{}", meta.seq),
            meta.width,
            meta.height,
            meta.color_space.clone(),
            pixels.rgba.clone(),
        );
    }
    if let Some(diag) = diagnostics {
        let key = format!("preview:{}", req.seq);
        let stats = diag.stats;
        let entry = super::diagnostics::DiagnosticEntry {
            meta: json!({
                "key": key,
                "seq": meta.seq,
                "sourceId": meta.source_id,
                "viewGeneration": meta.view_generation,
                "editGeneration": meta.edit_generation,
                "activation": meta.activation,
                "displayGeneration": meta.display_generation,
                "stats": stats,
            }),
            mask: diag.mask,
        };
        diagnostics_store.store(key, entry);
    }
    let encode_started = Instant::now();
    let packet = if direct_native {
        service.encode_meta_frame(&meta)?
    } else {
        service.encode_frame(&meta, &pixels.rgba)?
    };
    let encode_us = encode_started.elapsed().as_micros() as u64;
    // C31/T08：租约按请求身份登记到待确认表，前端原始 invoke Promise 收全包后
    // 调用 prod_frame_ack 才归还；命令返回不等于已消费（D3/R02）。帧格式不变。
    let bytes = service.hold_frame(packet, format!("preview:{}", req.seq));
    if let Some(request_us) = request_us {
        let response_us = u64::try_from(origin.elapsed().as_micros()).unwrap_or(u64::MAX);
        let _ = append_line(
            log_dir,
            "c12-preview.jsonl",
            &json!({
                "event": "frame",
                "clock": "rust_instant_since_state_init_us",
                "requestUs": request_us,
                "responseUs": response_us,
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
                "frameLeaseOutstanding": service.frame_lease_outstanding(),
                "quarantined": service.frames_quarantined(),
                "wallNs": super::wall_ns(),
            })
            .to_string(),
        );
    }
    // `packet` 的 IpcCopy 租约活到本函数返回之后；字节移交给 Tauri。
    let edr = result
        .edr_pixels
        .map(|frame| (req.seq, super::edr::EdrFrame::Pixels(frame)))
        .or_else(|| edr_native.map(|texture| (req.seq, super::edr::EdrFrame::Native(texture))));
    Ok((Response::new(bytes), edr))
}
