//! C21 · 深度候选的离线供给：把已校验的 S 显影前缀适配到随包 Core ML 深度模型，
//! 产出规范相对逆深度栅格（含有效域与引导亮度），供候选点焦与确认落库使用。
//!
//! 只接收方向已校正的 SDR RGBA 代理；等比缩放与中灰铺边在 Rust 侧完成并随解释版本冻结。
//! 模型输出为 518×392 fp16 逆深度；P02/P98 归一、近常量拒绝与定点编码在 Rust 侧版本化。
//! Core 只收规范深度对象，不认识平台张量、fp16 位或模型权重。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::too_many_arguments,
    reason = "代理尺寸与深度格定点编码由固定 518×392 边界钳制，集中在本模块"
)]

#[cfg(target_os = "macos")]
use std::ffi::c_char;
use std::ffi::c_void;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AUTO_REGION_RULE_VERSION, AnalysisRequestKey, AutoSelectKind,
    CoverageRect, DEPTH_OBJECT_VERSION, DepthBandRule, DepthObjectRef, LENS_OPERATOR_VERSION,
    LensBlurSlot, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
    RenderPlan, RenderTarget, depth_is_distinguishable,
};
use serde::Serialize;

use crate::analysis::{self, AnalysisDecision, AnalysisTicket as SlotTicket};
use crate::archive::StoredRangeObject;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::manual_mask_range::RangeConfirmWire;
use crate::person::ProxyImage;
use crate::{EditorService, TaskClass, TaskPriority, lock};

/// 模型固定输入/输出：官方 Core ML 包为 4:3 的 518×392（非 518×518 方形）。
pub const DEPTH_W: u32 = 518;
pub const DEPTH_H: u32 = 392;
/// 铺边中灰（SDR sRGB）：竖图等比缩放后左右补 0.46，横图上下补，避免拉伸。
const PAD_GRAY: u8 = 117; // round(0.46 * 255)
/// 近常量结果的健全性门槛（不是置信度）：(P98-P02)/max(|P98|,|P02|,1e-6) < 0.04 拒绝。
const FLAT_SPREAD: f32 = 0.04;
/// 解释版本标签：模型 + 预处理 + 归一化 + 铺边策略的任一变化都要递增。
const DEPTH_INTERPRETATION: &str = "dadiv2s.f16.518x392.pad046.p02p98.r1";

#[allow(unsafe_code)]
type DepthCallback = unsafe extern "C" fn(c_uint, c_uint, *const f32, *mut c_void);
use std::ffi::c_uint;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn lc_depth_capabilities(version_out: *mut c_char, cap: usize) -> i32;
    fn lc_depth_estimate(
        rgba: *const u8,
        width: c_uint,
        height: c_uint,
        callback: DepthCallback,
        ctx: *mut c_void,
    ) -> i32;
}

/// 一次深度估计的原始结果（模型坐标 518×392，含有效域）。
#[derive(Debug, Clone)]
pub struct RawDepth {
    /// 归一到 [0,1] 的相对逆深度（越大越近），无效格为 0 但由 `valid` 区分。
    pub depth: Vec<f32>,
    /// 每格是否落在真实图域（铺边格为 false，不计分位、不可点焦）。
    pub valid: Vec<bool>,
    pub width: u32,
    pub height: u32,
    /// 有效图域在 518×392 内的整数半开矩形。
    pub rect: CoverageRect,
    /// 有效区 P02/P98（归一后），供诊断与方向核对。
    pub p02: f32,
    pub p98: f32,
}

/// 深度供应者的窄接口；产品构建只有随包 Core ML，测试可注入合成供应者。
pub trait DepthProvider: Send + Sync + Debug {
    fn version(&self) -> String;
    /// # Errors
    /// `unavailable`／`no_result`／`invalid_result` 三种稳定状态，不退化成平面深度。
    fn estimate(&self, proxy: &ProxyImage) -> Result<RawDepth, crate::error::ServiceError>;
}

#[derive(Debug, Clone, Copy)]
pub struct CoreMlDepthProvider;

impl CoreMlDepthProvider {
    #[must_use]
    pub fn version() -> String {
        let mut buffer = [0u8; 256];
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = lc_depth_capabilities(buffer.as_mut_ptr().cast::<c_char>(), buffer.len());
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let text = b"coreml.unsupported-platform\0";
            buffer[..text.len()].copy_from_slice(text);
        }
        let end = buffer
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(buffer.len());
        let base = String::from_utf8_lossy(&buffer[..end]);
        format!("{DEPTH_INTERPRETATION}/{base}")
    }

    #[must_use]
    pub fn available() -> bool {
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe {
                let mut buffer = [0u8; 256];
                lc_depth_capabilities(buffer.as_mut_ptr().cast::<c_char>(), buffer.len()) == 0
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

/// 把 SDR 代理等比缩放到 518×392 内并以中灰铺边，返回 RGBA 与有效矩形。
///
/// 与 T01 探针一致：scale=min(W/pw,H/ph)，居中，短边补 `PAD_GRAY`。
#[must_use]
pub fn fit_proxy(proxy: &ProxyImage) -> (Vec<u8>, CoverageRect) {
    let (pw, ph) = (proxy.width, proxy.height);
    let scale = (f64::from(DEPTH_W) / f64::from(pw)).min(f64::from(DEPTH_H) / f64::from(ph));
    let fw = (f64::from(pw) * scale).round().max(1.0) as u32;
    let fh = (f64::from(ph) * scale).round().max(1.0) as u32;
    let fw = fw.min(DEPTH_W);
    let fh = fh.min(DEPTH_H);
    let ox = (DEPTH_W - fw) / 2;
    let oy = (DEPTH_H - fh) / 2;
    let mut rgba = vec![PAD_GRAY; (DEPTH_W as usize) * (DEPTH_H as usize) * 4];
    // 逐目标像素双线性反采样源代理；源代理本身是 sRGB8。
    for ty in 0..fh {
        for tx in 0..fw {
            let sx = (f64::from(tx) + 0.5) / f64::from(fw) * f64::from(pw);
            let sy = (f64::from(ty) + 0.5) / f64::from(fh) * f64::from(ph);
            let ix = (sx.floor() as u32).min(pw - 1);
            let iy = (sy.floor() as u32).min(ph - 1);
            let src = ((iy * pw + ix) as usize) * 4;
            let dst = (((oy + ty) * DEPTH_W + (ox + tx)) as usize) * 4;
            rgba[dst..dst + 4].copy_from_slice(&proxy.rgba[src..src + 4]);
        }
    }
    let rect = CoverageRect {
        x0: ox,
        y0: oy,
        x1: ox + fw,
        y1: oy + fh,
    };
    (rgba, rect)
}

#[allow(unsafe_code)]
unsafe extern "C" fn collect_depth(
    width: c_uint,
    height: c_uint,
    samples: *const f32,
    ctx: *mut c_void,
) {
    if samples.is_null() || ctx.is_null() {
        return;
    }
    let _ = (width, height);
    let values = unsafe { &mut *(ctx.cast::<Vec<f32>>()) };
    let count = (width as usize).saturating_mul(height as usize);
    let borrowed = unsafe { std::slice::from_raw_parts(samples, count) };
    values.clear();
    values.extend_from_slice(borrowed);
}

impl DepthProvider for CoreMlDepthProvider {
    fn version(&self) -> String {
        Self::version()
    }

    #[cfg(not(target_os = "macos"))]
    fn estimate(&self, _proxy: &ProxyImage) -> Result<RawDepth, crate::error::ServiceError> {
        Err(crate::error::ServiceError::Fault(
            "depth.provider_unavailable",
        ))
    }

    #[cfg(target_os = "macos")]
    #[allow(unsafe_code, reason = "平台桥接只在受界的 518×392 缓冲上调用")]
    fn estimate(&self, proxy: &ProxyImage) -> Result<RawDepth, crate::error::ServiceError> {
        if !Self::available() {
            return Err(crate::error::ServiceError::Fault(
                "depth.provider_unavailable",
            ));
        }
        let (rgba, rect) = fit_proxy(proxy);
        let mut values: Vec<f32> = Vec::new();
        let ctx = std::ptr::from_mut(&mut values).cast::<c_void>();
        let code =
            unsafe { lc_depth_estimate(rgba.as_ptr(), DEPTH_W, DEPTH_H, collect_depth, ctx) };
        match code {
            0 => {}
            1 => {
                return Err(crate::error::ServiceError::Fault(
                    "depth.provider_unavailable",
                ));
            }
            2 => return Err(crate::error::ServiceError::Fault("depth.no_result")),
            5 => return Err(crate::error::ServiceError::Fault("depth.invalid_result")),
            _ => return Err(crate::error::ServiceError::Fault("depth.provider_failed")),
        }
        normalize_raw(&values, rect)
    }
}

/// 对模型原始浮点深度做有效域 P02/P98 归一与近常量拒绝。
///
/// 只在有效图域内取分位；铺边格标无效、不计分位、不可点焦。归一采用参照自身的
/// P02/P98 并夹紧到 [0,1]，与 T01 预登记口径一致。
/// # Errors
/// 尺寸/矩形非法、非有限值或有效域近常量时返回稳定错误码。
pub fn normalize_raw(
    values: &[f32],
    rect: CoverageRect,
) -> Result<RawDepth, crate::error::ServiceError> {
    let count = (DEPTH_W as usize) * (DEPTH_H as usize);
    if values.len() != count
        || rect.x0 >= rect.x1
        || rect.y0 >= rect.y1
        || rect.x1 > DEPTH_W
        || rect.y1 > DEPTH_H
    {
        return Err(crate::error::ServiceError::Fault("depth.invalid_result"));
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err(crate::error::ServiceError::Fault("depth.invalid_result"));
    }
    // 有效域内取 P02/P98。
    let mut valid_samples: Vec<f32> =
        Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for y in rect.y0 as usize..rect.y1 as usize {
        valid_samples.extend_from_slice(
            &values
                [y * DEPTH_W as usize + rect.x0 as usize..y * DEPTH_W as usize + rect.x1 as usize],
        );
    }
    if valid_samples.is_empty() {
        return Err(crate::error::ServiceError::Fault("depth.no_result"));
    }
    valid_samples.sort_by(f32::total_cmp);
    let at = |p: f32| -> f32 {
        let idx = ((valid_samples.len() - 1) as f32 * p).round() as usize;
        valid_samples[idx.min(valid_samples.len() - 1)]
    };
    let (lo, hi) = (at(0.02), at(0.98));
    let spread = (hi - lo).abs() / lo.abs().max(hi.abs()).max(1e-6);
    if spread < FLAT_SPREAD {
        return Err(crate::error::ServiceError::Fault("depth.no_result"));
    }
    let span = hi - lo;
    let mut norm = vec![0.0f32; count];
    let mut valid = vec![false; count];
    for y in rect.y0 as usize..rect.y1 as usize {
        for x in rect.x0 as usize..rect.x1 as usize {
            let i = y * DEPTH_W as usize + x;
            norm[i] = ((values[i] - lo) / span).clamp(0.0, 1.0);
            valid[i] = true;
        }
    }
    Ok(RawDepth {
        depth: norm,
        valid,
        width: DEPTH_W,
        height: DEPTH_H,
        rect,
        p02: lo,
        p98: hi,
    })
}

/// 把规范深度栅格编码为存档 BLOB：每格 u16 深度码（0 无效）+ u8 SDR 线性亮度引导。
/// 只存有效图域内的格，按行优先；`rect` 在元数据里，读取时按 checked 实长还原。
#[must_use]
pub fn encode_raster(raw: &RawDepth, proxy_rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.rect.width() as usize * raw.rect.height() as usize * 3);
    for y in raw.rect.y0 as usize..raw.rect.y1 as usize {
        for x in raw.rect.x0 as usize..raw.rect.x1 as usize {
            let i = y * DEPTH_W as usize + x;
            let code = lumicraft_core::encode_depth(raw.depth[i]);
            let luma = linear_luma_at(proxy_rgba, i);
            out.extend_from_slice(&code.to_le_bytes());
            out.push(luma);
        }
    }
    out
}

/// V3-21 新解释的深度栅格编码：每格 u16 深度码 + u8 SDR 线性亮度引导。
///
/// 与旧 `encode_raster` 的关键差异：`0` 码仅表示无效（铺边或模型无结果），
/// 有效的最远端（深度 0.0）写 `1` 码，最近端写 `65535`。有效性由 `raw.valid`
/// 显式给出，不再把"深度等于 0"误当作无效。
#[must_use]
pub fn encode_raster_v2(raw: &RawDepth, proxy_rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.rect.width() as usize * raw.rect.height() as usize * 3);
    for y in raw.rect.y0 as usize..raw.rect.y1 as usize {
        for x in raw.rect.x0 as usize..raw.rect.x1 as usize {
            let i = y * DEPTH_W as usize + x;
            let valid = i < raw.valid.len() && raw.valid[i];
            let code = lumicraft_core::encode_depth_v2(valid, raw.depth[i]);
            let luma = linear_luma_at(proxy_rgba, i);
            out.extend_from_slice(&code.to_le_bytes());
            out.push(luma);
        }
    }
    out
}

fn srgb_to_linear(c: u8) -> f32 {
    let v = f32::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// 从适配后代理的 SDR 线性亮度取 u8 引导；铺边格仍写中灰亮度，但深度码为 0（无效）。
#[must_use]
pub fn linear_luma_at(proxy_rgba: &[u8], index: usize) -> u8 {
    let p = index * 4;
    if p + 2 >= proxy_rgba.len() {
        return 0;
    }
    let y = 0.2126 * srgb_to_linear(proxy_rgba[p])
        + 0.7152 * srgb_to_linear(proxy_rgba[p + 1])
        + 0.0722 * srgb_to_linear(proxy_rgba[p + 2]);
    (y.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 深度候选的用途。景深与局部深度选区共用一个候选槽，但各自只认自己的用途，
/// 单靠分析键无法区分同图重试；取消/取样/提交都按用途过滤，互不误取消（设计 §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepthPurpose {
    /// C21 旧镜头虚化。
    LensBlur,
    /// V3-21 景深。
    DepthOfField,
    /// V3-14 局部深度区间选区。
    DepthBand,
}

impl DepthPurpose {
    const fn index(self) -> usize {
        match self {
            Self::LensBlur => 0,
            Self::DepthOfField => 1,
            Self::DepthBand => 2,
        }
    }
}

/// 确认深度对象 ID 的进程内单调序号（与时间戳拼接，避免同纳秒重名）。
static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// V4-15/4：取下一个深度对象序号（候选采用与旧确认共用同一序号源）。
pub(crate) fn next_object_seq() -> u64 {
    OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

/// 一次深度估计的候选票：只活在当前代次槽里，确认成功后才转成档库对象。
#[derive(Debug, Clone)]
pub(crate) struct DepthCandidate {
    pub(crate) purpose: DepthPurpose,
    pub(crate) ticket: SlotTicket,
    pub(crate) key: AnalysisRequestKey,
    /// V4-15/3：本次请求代次；取消与采用按用途与代次核对，迟到回执不混入新代次。
    pub(crate) request_id: u64,
    pub(crate) raw: RawDepth,
    pub(crate) provider_version: String,
    /// 适配后的 518×392 SDR RGBA，确认时据此取 SDR 线性亮度引导（D2）。
    pub(crate) proxy_rgba: Vec<u8>,
    /// 租约持有到候选被替换或会话退出，避免缓冲被提前复用。
    pub(crate) _leases: Vec<Arc<BudgetLease>>,
}

#[derive(Debug, Default)]
pub(crate) struct DepthSlot {
    pub(crate) candidate: Option<DepthCandidate>,
    /// V4-15/3：单调请求代次与各用途最近代次；取消只作废发起代次。
    next_request: u64,
    latest: [u64; 3],
}

impl EditorService {
    /// 隔离测试注入合成深度供应者；产品构建没有安装入口。
    #[doc(hidden)]
    pub fn set_depth_provider_for_test(
        &self,
        provider: Arc<dyn DepthProvider>,
    ) -> Result<(), crate::error::ServiceError> {
        self.depth_provider
            .lock()
            .map_err(|_| ServiceError::Fault("lock.depth_provider"))?
            .replace(provider);
        Ok(())
    }

    /// 按需为当前照片估计深度候选。浏览不写编辑、不进存档。
    ///
    /// 复用 C14/C18 的分析代次仲裁与 C32 分析准入：同键就绪直接复用、同键在途报忙、
    /// 异键在途报忙；额度不足在加载/调用前拒绝，调用计数不增。
    ///
    /// # Errors
    /// 无会话、预算不足、代次失效或供应者不可用；业务三态由调用方读 `reason`。
    pub fn request_depth(&self) -> Result<DepthRequest, ServiceError> {
        self.request_depth_for(DepthPurpose::LensBlur)
    }

    /// V3-21：按用途登记一次深度估计。景深与局部深度选区各持自己的用途令牌，
    /// 共用分析槽但取消/提交只认本用途，互不误取消。
    ///
    /// # Errors
    /// 同 [`Self::request_depth`]；用途不匹配时复用就绪候选会报陈旧。
    #[allow(
        clippy::too_many_lines,
        reason = "请求代次/复用/发布/错误屏蔽在同一准入边界集中核对"
    )]
    pub fn request_depth_for(&self, purpose: DepthPurpose) -> Result<DepthRequest, ServiceError> {
        let (key, decision, session, provider_version) = {
            let version = self
                .depth_provider
                .lock()
                .map_err(|_| ServiceError::Fault("lock.depth_provider"))?
                .as_ref()
                .map_or_else(CoreMlDepthProvider::version, |p| p.version());
            let mut state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let upstream = snapshot.upstream_only();
            upstream.validate_params()?;
            let mut key = analysis::canonical_request(
                upstream.source.as_hex(),
                &upstream.develop_key(),
                session.source.effective_size,
                &version,
            );
            key.result_type = DEPTH_RESULT_TYPE.to_string();
            key.spec_version = ANALYSIS_SPEC_VERSION;
            let activation = state.activation_id;
            let decision = state.analysis.request(key.clone(), activation);
            (key, decision, session, version)
        };
        let ticket = match decision {
            AnalysisDecision::Ready(ticket) => {
                let slot = lock(&self.depth_slot)?;
                if let Some(candidate) = slot
                    .candidate
                    .as_ref()
                    .filter(|c| c.ticket == ticket && c.purpose == purpose)
                {
                    return Ok(DepthRequest::from_candidate(candidate));
                }
                return Err(ServiceError::Stale("depth.candidates"));
            }
            AnalysisDecision::BusyTicket(_) | AnalysisDecision::Busy(_) => {
                return Err(ServiceError::Busy("depth.analysis"));
            }
            AnalysisDecision::Start(ticket) => ticket,
        };
        // V4-15/3：登记本次请求代次；只有仍是该用途最新代次的请求才能发布候选或回报错误。
        let request_id = {
            let mut slot = lock(&self.depth_slot)?;
            slot.next_request += 1;
            let id = slot.next_request;
            slot.latest[purpose.index()] = id;
            id
        };
        let admit_key = format!("depth:{}", key.identity());
        let _permit = match self.admit_task(
            TaskClass::Analysis,
            admit_key,
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        ) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = lock(&self.state)?
                    .analysis
                    .finish(&ticket, Err(error.stable_code()));
                return Err(error);
            }
        };
        let outcome = self.prepare_depth(
            &session,
            &ticket,
            &key,
            &provider_version,
            purpose,
            request_id,
        );
        match outcome {
            Ok(candidate) => {
                let (accepted, is_latest) = {
                    let mut state = lock(&self.state)?;
                    let accepted = state.analysis.finish(&ticket, Ok(()));
                    let mut is_latest = false;
                    if accepted {
                        let mut slot = lock(&self.depth_slot)?;
                        // 在途被取消或被更新请求取代：不发布候选。
                        is_latest = slot.latest[purpose.index()] == request_id;
                        if is_latest {
                            slot.candidate = Some(candidate.clone());
                        }
                    }
                    (accepted, is_latest)
                };
                if !accepted {
                    return Ok(DepthRequest::stale(&key, &provider_version, request_id));
                }
                if !is_latest {
                    return Ok(DepthRequest::cancelled(&key, &provider_version, request_id));
                }
                Ok(DepthRequest::from_candidate(&candidate))
            }
            Err(error) => {
                let stable = error.stable_code();
                let (still_current, is_latest) = {
                    let mut state = lock(&self.state)?;
                    let still_current = state.analysis.in_flight.as_ref() == Some(&ticket)
                        && state.analysis.key.as_ref() == Some(&key)
                        && state.analysis.generation == ticket.generation
                        && state.activation_id == ticket.activation;
                    let _ = state.analysis.finish(&ticket, Err(stable.clone()));
                    let slot = lock(&self.depth_slot)?;
                    let is_latest = slot.latest[purpose.index()] == request_id;
                    (still_current, is_latest)
                };
                // 取消、换片或改版后旧结果与旧错误都不出现。
                if !still_current {
                    return Ok(DepthRequest::stale(&key, &provider_version, request_id));
                }
                if !is_latest {
                    return Ok(DepthRequest::cancelled(&key, &provider_version, request_id));
                }
                Ok(DepthRequest::failure(
                    &key,
                    &provider_version,
                    &stable,
                    request_id,
                ))
            }
        }
    }

    fn prepare_depth(
        &self,
        session: &Arc<crate::Session>,
        ticket: &SlotTicket,
        key: &AnalysisRequestKey,
        provider_version: &str,
        purpose: DepthPurpose,
        request_id: u64,
    ) -> Result<DepthCandidate, ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let plan = RenderPlan::compile(&snapshot.upstream_only(), RenderTarget::Full)?;
        if plan.develop_key() != key.develop_key {
            return Err(ServiceError::Stale("depth.develop"));
        }
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let size = (working.image.width(), working.image.height());
        if size != key.source_size {
            return Err(ServiceError::Stale("depth.source_size"));
        }
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        // 适配后的代理确定性重算一次并保留，供确认时取引导亮度；estimate 内部同法适配。
        let (proxy_rgba, _) = fit_proxy(&proxy);
        // 额度：代理字节（可精确计量）+ 518×392 输出与栅格走 Work/External；
        // 框架冷加载部分由 C21 专属 External 额度承担（T07 提升并登记实测值）。
        let proxy_bytes = u64::from(proxy.width)
            .checked_mul(u64::from(proxy.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(ServiceError::Budget("depth_proxy_overflow"))?;
        let proxy_lease = Arc::new(self.budget.try_acquire(BudgetKind::External, proxy_bytes)?);
        let raw = self.estimate_depth_proxy(&proxy)?;
        let result_bytes = u64::from(raw.width)
            .checked_mul(u64::from(raw.height))
            .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64))
            .ok_or(ServiceError::Budget("depth_result_overflow"))?;
        let result_lease = Arc::new(
            self.budget
                .try_acquire(BudgetKind::External, result_bytes)?,
        );
        Ok(DepthCandidate {
            purpose,
            ticket: ticket.clone(),
            key: key.clone(),
            request_id,
            raw,
            provider_version: provider_version.to_string(),
            proxy_rgba,
            _leases: vec![proxy_lease, result_lease],
        })
    }

    pub(crate) fn estimate_depth_proxy(
        &self,
        proxy: &ProxyImage,
    ) -> Result<RawDepth, ServiceError> {
        let guard = self
            .depth_provider
            .lock()
            .map_err(|_| ServiceError::Fault("lock.depth_provider"))?;
        match guard.as_ref() {
            Some(provider) => provider.estimate(proxy),
            None => CoreMlDepthProvider.estimate(proxy),
        }
    }

    /// 在候选深度上点焦并确认：一次事务把深度对象与方案修订原子落库。
    ///
    /// `focus_x`/`focus_y` 是深度栅格 518×392 的归一化坐标（与 D1 适配版本同源）；
    /// 焦深从候选在该点的有效邻域取中值。焦点无效、候选/头过期或写失败都不落库、
    /// 不发布修订，确认/历史/出票仍指旧确认。
    ///
    /// # Errors
    /// 候选过期、焦点落在无效域、方案并发更新或档库写失败。
    #[allow(clippy::too_many_lines)]
    pub fn confirm_depth(
        &self,
        focus_x: f32,
        focus_y: f32,
        strength_percent: u8,
        replace: bool,
    ) -> Result<DepthConfirm, ServiceError> {
        if !focus_x.is_finite()
            || !focus_y.is_finite()
            || !(0.0..1.0).contains(&focus_x)
            || !(0.0..1.0).contains(&focus_y)
        {
            return Err(ServiceError::Fault("depth.focus"));
        }
        let (candidate, live, revision, variant_id, document, versions, binding, archive, expected) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.depth_slot)?;
            let candidate = slot
                .candidate
                .as_ref()
                .filter(|c| {
                    c.purpose == DepthPurpose::LensBlur
                        && c.ticket.activation == state.activation_id
                        && c.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&c.key)
                })
                .cloned()
                .ok_or(ServiceError::Stale("depth.candidates"))?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            if ledger
                .confirmed()
                .lens_blur
                .as_ref()
                .is_some_and(|slot| !slot.object_id.is_empty())
                && !replace
            {
                return Err(ServiceError::Stale("depth.replace_required"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let expected_token = archive.variant_revision_token(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
            )?;
            let upstream = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                ledger.confirmed(),
                ledger.revision(),
            )
            .upstream_only();
            (
                candidate,
                state
                    .analysis
                    .key
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .clone(),
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                upstream.versions.clone(),
                binding,
                archive,
                expected_token,
            )
        };
        if candidate.key != live {
            return Err(ServiceError::Stale("depth.input"));
        }
        let focus_depth = sample_focus_depth(&candidate.raw, focus_x, focus_y)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "depth-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let mut confirmed = document.clone();
        let slot = LensBlurSlot {
            version: lumicraft_core::LENS_SEGMENT_VERSION,
            object_id: object_id.clone(),
            interpretation: LENS_OPERATOR_VERSION,
            focus_x,
            focus_y,
            focus_depth,
            enabled: true,
            strength_percent,
        };
        slot.validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        confirmed = confirmed.with_lens_blur(Some(slot));
        let source_kind = lock(&self.state)?
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .source_kind();
        confirmed.validate(
            (candidate.key.source_size.0, candidate.key.source_size.1),
            source_kind,
        )?;
        let save_versions = versions.for_document(&confirmed);
        let raster = encode_raster(&candidate.raw, &candidate.proxy_rgba);
        let content_hex = lumicraft_core::digest_bytes(&raster);
        let reference = DepthObjectRef {
            object_id: object_id.clone(),
            version: DEPTH_OBJECT_VERSION,
            interpretation: LENS_OPERATOR_VERSION,
            model_signature: candidate.provider_version.clone(),
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_width: DEPTH_W,
            source_height: DEPTH_H,
            rect: candidate.raw.rect,
            content_hex,
        };
        let stored = crate::archive::StoredDepthObject::new(reference, raster.into())?;
        let saved = {
            let mut state = lock(&self.state)?;
            let depth_slot = lock(&self.depth_slot)?;
            if state.activation_id != candidate.ticket.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || !depth_slot.candidate.as_ref().is_some_and(|active| {
                    active.purpose == DepthPurpose::LensBlur
                        && active.ticket == candidate.ticket
                        && active.key == candidate.key
                        && active.request_id == candidate.request_id
                })
                || state.analysis.key.as_ref() != Some(&live)
            {
                return Err(ServiceError::Stale("depth.confirm_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.confirmed() != &document
            {
                return Err(ServiceError::Stale("depth.confirm_revision"));
            }
            if !self.queue.settle(Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("depth.confirm_save"));
            }
            let saved = archive.save_lens_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected.map(|_| revision),
                revision + 1,
                &confirmed,
                &save_versions,
                &stored,
            )?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &confirmed,
                revision + 1,
            );
            snapshot.validate_params()?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .publish_exact(confirmed, saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            drop(depth_slot);
            state.committed = Some(snapshot);
            self.queue.attach(binding, Some(saved.revision), variant_id);
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        lock(&self.depth_slot)?.candidate = None;
        self.sync_preview_generations();
        Ok(DepthConfirm {
            object_id,
            revision: saved.revision,
            focus_depth,
            request_id: candidate.request_id,
        })
    }

    /// V3-21 · 景深自动深度的确认事务：把新解释（v2）深度对象与景深段原子落库。
    ///
    /// 与 `confirm_depth` 共用候选/代次/所见核对与档库事务；差异是深度栅格用
    /// `encode_raster_v2`（有效标志，最远端不丢），方案写 `photo_blur.depth.depth_ref`，
    /// 保留人工修正、范围、强度与保护（由调用方在 `base` 段里带入）。
    ///
    /// # Errors
    /// 候选过期、焦点无效、深度用途不符、方案并发更新或档库写失败。
    #[allow(clippy::too_many_lines)]
    pub fn confirm_photo_blur_depth(
        &self,
        base: lumicraft_core::PhotoBlurSegment,
        focus_x: f32,
        focus_y: f32,
    ) -> Result<DepthConfirm, ServiceError> {
        use lumicraft_core::{DEPTH_INTERPRETATION_V2, DEPTH_OBJECT_VERSION_V2, DepthObjectRefV2};
        if !focus_x.is_finite()
            || !focus_y.is_finite()
            || !(0.0..1.0).contains(&focus_x)
            || !(0.0..1.0).contains(&focus_y)
        {
            return Err(ServiceError::Fault("depth.focus"));
        }
        let (candidate, live, revision, variant_id, document, versions, binding, archive, expected) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.depth_slot)?;
            let candidate = slot
                .candidate
                .as_ref()
                .filter(|c| {
                    c.purpose == DepthPurpose::DepthOfField
                        && c.ticket.activation == state.activation_id
                        && c.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&c.key)
                })
                .cloned()
                .ok_or(ServiceError::Stale("depth.candidates"))?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let expected_token = archive.variant_revision_token(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
            )?;
            let upstream = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                ledger.confirmed(),
                ledger.revision(),
            )
            .upstream_only();
            (
                candidate,
                state
                    .analysis
                    .key
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .clone(),
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                upstream.versions.clone(),
                binding,
                archive,
                expected_token,
            )
        };
        if candidate.key != live {
            return Err(ServiceError::Stale("depth.input"));
        }
        let focus_depth = sample_focus_depth(&candidate.raw, focus_x, focus_y)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!(
            "depth-v2-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        // 在 base 段上写入自动景深：焦点、焦深与确认深度对象引用；其余子项原样保留。
        let mut confirmed = document.clone();
        let mut photo = base;
        let dof = photo
            .depth
            .as_mut()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        dof.source = lumicraft_core::DepthSource::Auto;
        dof.focus_x = focus_x;
        dof.focus_y = focus_y;
        dof.focus_depth = focus_depth;
        dof.enabled = true;
        dof.depth_ref = Some(DepthObjectRefV2 {
            object_id: object_id.clone(),
            version: DEPTH_OBJECT_VERSION_V2,
            interpretation: DEPTH_INTERPRETATION_V2,
            model_signature: candidate.provider_version.clone(),
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_width: DEPTH_W,
            source_height: DEPTH_H,
            rect: candidate.raw.rect,
            content_hex: String::new(), // 下方按栅格内容填入
        });
        photo
            .validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        confirmed = confirmed.with_photo_blur(Some(photo));
        // 采用新景深时移除生效旧镜头虚化槽，禁止新旧景深重复求值。
        if confirmed
            .lens_blur
            .as_ref()
            .is_some_and(lumicraft_core::LensBlurSlot::is_effective)
        {
            confirmed = confirmed.with_lens_blur(None);
        }
        let source_kind = lock(&self.state)?
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .source_kind();
        confirmed.validate(
            (candidate.key.source_size.0, candidate.key.source_size.1),
            source_kind,
        )?;
        let raster = encode_raster_v2(&candidate.raw, &candidate.proxy_rgba);
        let content_hex = lumicraft_core::digest_bytes(&raster);
        // 写回内容摘要到段（canonical 需要它，身份才完整）。
        let mut photo = confirmed
            .photo_blur
            .clone()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        let depth_ref = photo
            .depth
            .as_mut()
            .and_then(|d| d.depth_ref.as_mut())
            .ok_or(ServiceError::Fault("depth.segment"))?;
        depth_ref.content_hex = content_hex;
        photo
            .validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        confirmed = confirmed.with_photo_blur(Some(photo));
        let stored = {
            let reference_v2 = confirmed
                .photo_blur
                .as_ref()
                .and_then(|p| p.depth.as_ref())
                .and_then(|d| d.depth_ref.as_ref())
                .ok_or(ServiceError::Fault("depth.segment"))?;
            crate::archive::StoredDepthObject::new(reference_v2.to_stored_ref(), raster.into())
                .map_err(|_| ServiceError::Fault("depth.object"))?
        };

        let saved = {
            let mut state = lock(&self.state)?;
            let depth_slot = lock(&self.depth_slot)?;
            if state.activation_id != candidate.ticket.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || !depth_slot.candidate.as_ref().is_some_and(|active| {
                    active.purpose == DepthPurpose::DepthOfField
                        && active.ticket == candidate.ticket
                        && active.key == candidate.key
                        && active.request_id == candidate.request_id
                })
                || state.analysis.key.as_ref() != Some(&live)
            {
                return Err(ServiceError::Stale("depth.confirm_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.confirmed() != &document
            {
                return Err(ServiceError::Stale("depth.confirm_revision"));
            }
            if !self.queue.settle(Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("depth.confirm_save"));
            }
            let save_versions = versions.for_document(&confirmed);
            let saved = archive.save_lens_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected.map(|_| revision),
                revision + 1,
                &confirmed,
                &save_versions,
                &stored,
            )?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &confirmed,
                revision + 1,
            );
            snapshot.validate_params()?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .publish_exact(confirmed, saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            drop(depth_slot);
            state.committed = Some(snapshot);
            self.queue.attach(binding, Some(saved.revision), variant_id);
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        lock(&self.depth_slot)?.candidate = None;
        self.sync_preview_generations();
        Ok(DepthConfirm {
            object_id,
            revision: saved.revision,
            focus_depth,
            request_id: candidate.request_id,
        })
    }

    /// 一次性设置已确认深度的强度与开关（不重估、不重写深度对象）。
    /// 走草稿/确认链：手势松手或单次开关各推进一个修订。
    ///
    /// # Errors
    /// 无段、坏段、令牌失效或冻结。
    pub fn set_depth_settings(
        &self,
        enabled: bool,
        strength_percent: u8,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        let current = self.document().and_then(|doc| doc.lens_blur);
        let mut slot = current.ok_or(ServiceError::Stale("depth.no_confirmation"))?;
        slot.enabled = enabled;
        slot.strength_percent = strength_percent;
        slot.validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[crate::EditPatch::LensBlur(Some(slot))])?;
        self.draft_commit(token)
    }

    /// V4-5.5/3.2：镜头虚化强度/开关草稿；拖动期间只更新草稿，松手一次确认。
    ///
    /// # Errors
    /// 无段、坏段、令牌失效或冻结。
    pub fn draft_depth_settings(
        &self,
        token: crate::GestureToken,
        enabled: bool,
        strength_percent: u8,
    ) -> Result<lumicraft_core::EditDocument, ServiceError> {
        let current = self.document().and_then(|doc| doc.lens_blur);
        let mut slot = current.ok_or(ServiceError::Stale("depth.no_confirmation"))?;
        slot.enabled = enabled;
        slot.strength_percent = strength_percent;
        slot.validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        self.draft_apply(token, &[crate::EditPatch::LensBlur(Some(slot))])
    }

    /// V3-14 · 2.4：把当前深度候选按相对逆深度区间确认成**自动选区覆盖对象**
    /// （`auto_depth`），供调用方挂到 `ComponentGeometry::Automatic`，不改文档。
    ///
    /// 区间规则来自用户取样的远近两端与软过渡；只作用于本片相对逆深度，不写米数、
    /// 不改镜头虚化。近常量输入或近乎全无效的结果拒绝，不能生成整张或空范围。
    /// 深度栅格 `raw.rect`（等比适配后的有效带）映射回源 S 全幅；带外/无效格权重恒 0。
    ///
    /// # Errors
    /// 候选过期、深度不可区分、区间规则无效、无档库或写失败。
    #[allow(clippy::too_many_lines)]
    pub fn confirm_depth_range_candidate(
        &self,
        rule: DepthBandRule,
        seen: Option<&str>,
    ) -> Result<RangeConfirmWire, ServiceError> {
        let (stored, develop_prefix) =
            self.prepare_depth_range(rule, seen, crate::archive::new_id("auto-depth-"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("depth_range.persist"))?;
        {
            let mut state = lock(&self.state)?;
            lock(&self.depth_slot)?.candidate = None;
            self.analysis_invalidate_locked(&mut state);
        }
        Ok(RangeConfirmWire {
            object_id: stored.reference.object_id,
            develop_prefix,
            content_id: stored.reference.content_id,
        })
    }

    pub(crate) fn prepare_depth_range(
        &self,
        rule: DepthBandRule,
        seen: Option<&str>,
        object_id: String,
    ) -> Result<(StoredRangeObject, String), ServiceError> {
        if !rule.is_usable() {
            return Err(ServiceError::Fault("depth_range.bad_rule"));
        }
        // 所见候选、激活、代次与输入键四项权威核对（与 confirm_depth 同源）。
        let candidate = {
            let state = lock(&self.state)?;
            let slot = lock(&self.depth_slot)?;
            let live = state
                .analysis
                .key
                .as_ref()
                .ok_or(ServiceError::Stale("depth_range.candidates"))?;
            slot.candidate
                .as_ref()
                .filter(|c| {
                    c.purpose == DepthPurpose::DepthBand
                        && c.ticket.activation == state.activation_id
                        && c.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&c.key)
                        && c.key == *live
                        && seen.is_none_or(|seen| seen == c.key.identity())
                })
                .cloned()
                .ok_or(ServiceError::Stale("depth_range.candidates"))?
        };
        let (band_w, band_h, samples) = depth_band_samples(&candidate.raw, rule)?;
        let source_size = candidate.key.source_size;
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: source_size.0,
            y1: source_size.1,
        };
        let mut reference = RangeObjectRef {
            object_id,
            kind: RangeKind::Auto(AutoSelectKind::Depth),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: candidate.key.source_hex.clone(),
            source_size,
            rect,
            width: band_w,
            height: band_h,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            reference.width,
            reference.height,
            samples.clone().into(),
        )
        .map_err(|_| ServiceError::Fault("depth_range.coverage"))?;
        reference.content_id = coverage.content_id().to_string();
        Ok((
            StoredRangeObject {
                reference,
                samples: samples.into(),
            },
            candidate.key.develop_key.clone(),
        ))
    }

    /// 丢弃当前未确认的深度候选（取消、切图、切方案或输入变化时调用）。
    ///
    /// # Errors
    /// 候选槽锁不可用时返回错误。
    pub fn cancel_depth_candidate(&self) -> Result<(), ServiceError> {
        let mut slot = lock(&self.depth_slot)?;
        slot.candidate = None;
        // 同时作废该用途在途代次，避免迟到结果在取消后发布。
        slot.latest[DepthPurpose::LensBlur.index()] = 0;
        Ok(())
    }

    /// V3-21：只取消指定用途的候选，另一个入口（景深 ↔ 局部深度选区）的候选不受影响。
    /// 用途不匹配时保留原候选并返回 `false`，调用方据此决定是否提示。
    ///
    /// # Errors
    /// 候选槽锁不可用时返回错误。
    pub fn cancel_depth_candidate_for(&self, purpose: DepthPurpose) -> Result<bool, ServiceError> {
        self.cancel_depth_request(purpose, None)
    }

    /// V4-15/3：按用途与请求代次取消。只作废发起代次及其待显示候选；
    /// 迟到取消只结算原代次，不清除更新的候选，也不影响其他用途。
    ///
    /// # Errors
    /// 候选槽锁不可用时返回错误。
    pub fn cancel_depth_request(
        &self,
        purpose: DepthPurpose,
        request_id: Option<u64>,
    ) -> Result<bool, ServiceError> {
        let mut slot = lock(&self.depth_slot)?;
        let idx = purpose.index();
        let Some(target) = request_id.or(Some(slot.latest[idx]).filter(|id| *id != 0)) else {
            // 没有可取消的代次：仅清掉该用途游离的旧候选。
            let matched = slot
                .candidate
                .as_ref()
                .is_some_and(|c| c.purpose == purpose);
            if matched {
                slot.candidate = None;
            }
            return Ok(matched);
        };
        if slot.latest[idx] != target {
            // 迟到取消：该代次已被更新的请求取代，不动新候选。
            return Ok(false);
        }
        // 作废该代次：在途返回后因代次不匹配而不发布、不回报错误。
        slot.latest[idx] = 0;
        if slot
            .candidate
            .as_ref()
            .is_some_and(|c| c.purpose == purpose && c.request_id == target)
        {
            slot.candidate = None;
        }
        Ok(true)
    }

    /// V3-14/2.4：从当前所见深度候选在归一化坐标处采样相对逆深度，供远近取点。
    /// 与 `confirm_depth` 共用 `sample_focus_depth` 与同一套激活/代次/所见核对；
    /// 只读，不消费候选、不写档。落在无效域返回稳定错误码。
    ///
    /// # Errors
    /// 坐标非有限、无候选、代次或所见不符、落在无效域。
    pub fn sample_depth_point(&self, x: f32, y: f32, seen: &str) -> Result<f32, ServiceError> {
        if !x.is_finite() || !y.is_finite() || !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y)
        {
            return Err(ServiceError::Fault("depth.point"));
        }
        let candidate = {
            let state = lock(&self.state)?;
            let slot = lock(&self.depth_slot)?;
            slot.candidate
                .as_ref()
                .filter(|c| {
                    c.purpose == DepthPurpose::DepthBand
                        && c.ticket.activation == state.activation_id
                        && c.ticket.generation == state.analysis.generation
                        && state.analysis.key.as_ref() == Some(&c.key)
                        && c.key.identity() == seen
                })
                .cloned()
                .ok_or(ServiceError::Stale("depth.candidates"))?
        };
        sample_focus_depth(&candidate.raw, x, y)
    }
}

/// Sample the adopted band on the model's valid strip.
pub(crate) fn depth_band_samples(
    raw: &RawDepth,
    rule: DepthBandRule,
) -> Result<(u32, u32, Vec<f32>), ServiceError> {
    if !rule.is_usable() {
        return Err(ServiceError::Fault("depth_range.bad_rule"));
    }
    let valid_samples: Vec<f32> = raw
        .depth
        .iter()
        .zip(raw.valid.iter())
        .filter(|(_, valid)| **valid)
        .map(|(depth, _)| *depth)
        .collect();
    if !depth_is_distinguishable(&valid_samples) {
        return Err(ServiceError::Fault("depth_range.flat"));
    }
    let band_w = raw.rect.width().max(1);
    let band_h = raw.rect.height().max(1);
    let mut samples: Vec<f32> = Vec::with_capacity((band_w * band_h) as usize);
    for by in 0..band_h {
        for bx in 0..band_w {
            let gx = raw.rect.x0 + bx;
            let gy = raw.rect.y0 + by;
            let index = (gy as usize) * (raw.width as usize) + (gx as usize);
            let weight = if gx >= raw.rect.x1
                || gy >= raw.rect.y1
                || index >= raw.depth.len()
                || !raw.valid[index]
            {
                0.0
            } else {
                rule.weight(raw.depth[index])
            };
            samples.push(weight);
        }
    }
    if samples.iter().all(|&v| v <= 0.0) {
        return Err(ServiceError::Fault("depth_range.empty"));
    }
    Ok((band_w, band_h, samples))
}

/// 焦点处焦深：从候选有效邻域取中值；落在无效域则拒绝（不可点焦）。
///
/// 焦点是方向校正 S 的归一化坐标，深度只在 `rect` 有效带内（等比缩放 + 铺边）；
/// 先换到带内格坐标再取邻域，否则竖图两侧会采样到铺边、且整体按整格错位。
pub(crate) fn sample_focus_depth(
    raw: &RawDepth,
    focus_x: f32,
    focus_y: f32,
) -> Result<f32, ServiceError> {
    let rect = raw.rect;
    let band_w = (rect.x1 - rect.x0) as f32;
    let band_h = (rect.y1 - rect.y0) as f32;
    let x = (rect.x0 as f32 + focus_x * band_w).round() as usize;
    let y = (rect.y0 as f32 + focus_y * band_h).round() as usize;
    let mut values = Vec::new();
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let xx = x.saturating_add_signed(dx).min((rect.x1 - 1) as usize);
            let yy = y.saturating_add_signed(dy).min((rect.y1 - 1) as usize);
            let i = yy * DEPTH_W as usize + xx;
            if raw.valid[i] {
                values.push(raw.depth[i]);
            }
        }
    }
    if values.is_empty() {
        return Err(ServiceError::Fault("depth.focus_invalid"));
    }
    values.sort_by(f32::total_cmp);
    Ok(values[values.len() / 2])
}

/// 深度估计结果的任务回执：成功时带规范深度摘要，失败时带稳定原因码。
#[derive(Debug, Clone, Serialize)]
pub struct DepthRequest {
    pub key: String,
    pub provider: String,
    pub reason: String,
    /// V4-15/3：本次请求代次；取消与采用按它核对，迟到回执不混入新代次。
    pub request_id: u64,
    /// V4-15/3：`ready` | `failed` | `cancelled` | `stale`。
    pub status: &'static str,
    /// 有效域 P02/P98，成功时可核对方向；失败时为 0。
    pub p02: f32,
    pub p98: f32,
    pub rect: Option<CoverageRect>,
}

impl DepthRequest {
    fn from_candidate(candidate: &DepthCandidate) -> Self {
        Self {
            key: candidate.key.identity(),
            provider: candidate.provider_version.clone(),
            reason: String::new(),
            request_id: candidate.request_id,
            status: "ready",
            p02: candidate.raw.p02,
            p98: candidate.raw.p98,
            rect: Some(candidate.raw.rect),
        }
    }

    fn failure(key: &AnalysisRequestKey, provider: &str, reason: &str, request_id: u64) -> Self {
        Self {
            key: key.identity(),
            provider: provider.to_string(),
            reason: reason.to_string(),
            request_id,
            status: "failed",
            p02: 0.0,
            p98: 0.0,
            rect: None,
        }
    }

    fn cancelled(key: &AnalysisRequestKey, provider: &str, request_id: u64) -> Self {
        Self {
            key: key.identity(),
            provider: provider.to_string(),
            reason: "cancelled".to_string(),
            request_id,
            status: "cancelled",
            p02: 0.0,
            p98: 0.0,
            rect: None,
        }
    }

    fn stale(key: &AnalysisRequestKey, provider: &str, request_id: u64) -> Self {
        Self {
            key: key.identity(),
            provider: provider.to_string(),
            reason: "stale".to_string(),
            request_id,
            status: "stale",
            p02: 0.0,
            p98: 0.0,
            rect: None,
        }
    }
}

/// 确认落库回执：对象 ID、新修订与焦点处焦深。
#[derive(Debug, Clone, Serialize)]
pub struct DepthConfirm {
    pub object_id: String,
    pub revision: u64,
    pub focus_depth: f32,
    /// V4-15/3：本次采用对应的候选请求代次，供结算与原事务核对。
    pub request_id: u64,
}

/// 深度分析请求键的结果类型标签。
pub const DEPTH_RESULT_TYPE: &str = "depth.relative.v1";

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(w: u32, h: u32) -> ProxyImage {
        ProxyImage {
            rgba: vec![128; (w * h * 4) as usize],
            width: w,
            height: h,
        }
    }

    #[test]
    fn fit_proxy_keeps_aspect_and_pads() {
        let (rgba, rect) = fit_proxy(&proxy(300, 600));
        assert_eq!(rgba.len(), (DEPTH_W as usize) * (DEPTH_H as usize) * 4);
        // 竖图：fit 196×392，左右各铺 (518-196)/2=161
        assert_eq!(rect.width(), 196);
        assert_eq!(rect.height(), DEPTH_H);
        assert_eq!(rect.x0, 161);
        assert_eq!(rect.y0, 0);
        // 铺边位置是中灰
        assert_eq!(rgba[0], PAD_GRAY);
    }

    #[test]
    fn normalize_rejects_near_constant_and_keeps_valid_domain() {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let rect = CoverageRect {
            x0: 100,
            y0: 0,
            x1: 200,
            y1: 50,
        };
        // 铺边区随机大值，有效区线性梯度；分位只取有效区。
        let mut values = vec![1.0f32; count];
        for y in 0..50usize {
            for x in 100..200usize {
                values[y * DEPTH_W as usize + x] = x as f32 / 100.0;
            }
        }
        let raw = normalize_raw(&values, rect).unwrap();
        assert!(!raw.valid[0]);
        assert!(raw.valid[49 * DEPTH_W as usize + 150]);
        assert!(raw.depth[49 * DEPTH_W as usize + 100] <= raw.depth[49 * DEPTH_W as usize + 199]);
        // 近常量有效区拒绝
        let flat = vec![0.5f32; count];
        assert!(normalize_raw(&flat, rect).is_err());
    }

    #[test]
    fn encode_raster_layout() {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.5f32; count];
        let valid = vec![true; count];
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 1,
        };
        depth[0] = 0.0;
        depth[1] = 1.0;
        let raw = RawDepth {
            depth,
            valid,
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.0,
            p98: 1.0,
        };
        let proxy = vec![0u8; (DEPTH_W * DEPTH_H * 4) as usize];
        let bytes = encode_raster(&raw, &proxy);
        assert_eq!(bytes.len(), 2 * 3);
        assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]), 0);
        assert_eq!(u16::from_le_bytes([bytes[3], bytes[4]]), 65535);
    }

    #[test]
    fn encode_raster_v2_distinguishes_valid_far_from_invalid() {
        let count = (DEPTH_W * DEPTH_H) as usize;
        let mut depth = vec![0.5f32; count];
        let mut valid = vec![true; count];
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 3,
            y1: 1,
        };
        depth[0] = 0.0; // 有效最远端
        depth[1] = 1.0; // 有效最近端
        depth[2] = 0.7; // 无效格
        valid[2] = false;
        let raw = RawDepth {
            depth,
            valid,
            width: DEPTH_W,
            height: DEPTH_H,
            rect,
            p02: 0.0,
            p98: 1.0,
        };
        let proxy = vec![0u8; (DEPTH_W * DEPTH_H * 4) as usize];
        let bytes = encode_raster_v2(&raw, &proxy);
        assert_eq!(bytes.len(), 3 * 3);
        // 新解释：有效最远写 1，最近写 65535，无效写 0。
        assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]), 1);
        assert_eq!(u16::from_le_bytes([bytes[3], bytes[4]]), 65535);
        assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 0);
        // 读回：最远端 0.0 可被解码，无效格为 None。
        assert_eq!(lumicraft_core::decode_depth_v2(1), Some(0.0));
        assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 0);
    }
}
