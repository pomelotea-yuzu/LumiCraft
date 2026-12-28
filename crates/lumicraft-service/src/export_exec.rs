//! 出片执行：旧单张与 C11 冻结票两条既有链，以及出片专用辅助（FIX03）。
//!
//! 只搬实现，不合并两条编排：入口、锁范围、取消点、故障／trace 与租约作用域都不变。
//! 逆重新验到 `Staged` 发布的相关代码集中在这里，便于定位出片维护点。

#[cfg(test)]
use super::export_probe::ExportProbePoint;
use super::{
    Arc, AtomicBool, BudgetKind, EditorService, ExportResult, ExportTask, FaultPoint, FrozenExport,
    LensSharedFrame, Ordering, OutcomeJournal, OutputFormat, PublishIntent, PublishSettlement,
    RenderPlan, RenderTarget, SAMPLES, ServiceError, SourceStages, Staged, TaskClass, TaskPriority,
    TerminalState, TraceContext, band_from_lens_frame, execute_full_band_with_stages, lock,
    same_file,
};
use crate::ResourceBudget;
use crate::lens::{LensReceipt, LensResultWork, LensTrace, LensWork};
use lumicraft_core::{WorkingImage, lens_exec::CapturedLensCore};
use lumicraft_io::Faults;
use serde_json::{Value, json};

/// V4-03：物理成片已发布，但持久发布回执是否落定的结果。
struct PublishedOutcome {
    bytes: u64,
    receipt_pending: bool,
}

struct LeasedLensFrame {
    // Drop pixels before their grant. The row allowance lives until the
    // encoder has returned, including failures on the write path.
    frame: LensSharedFrame,
    _grant: LensResultWork,
}

/// V3-21：是否需要完整 O 格共享帧（C21 散景或 V3-21 景深/动态模糊）。
/// 两者都要求先一次生产完整成片帧，再逐带取行，保证预览/出片同源。
fn needs_shared_frame(plan: &RenderPlan) -> bool {
    plan.has_lens() || plan.has_photo_blur()
}

/// FIX10：有生效图层树且不走上列共享生产者时，分带编码同样复用一次完整求值结果。
fn has_effective_layer_tree(plan: &RenderPlan) -> bool {
    plan.has_effective_layer_tree()
}

/// Encoding reads either lazily produced original rows or a fully materialized lens frame.
/// The second variant cannot borrow the developed source or its source-stage auxiliaries.
enum ExportBands<'a> {
    Source {
        plan: &'a RenderPlan,
        image: &'a WorkingImage,
        stages: Option<&'a SourceStages<'a>>,
    },
    Frame(&'a WorkingImage),
    /// FIX10：一次图层树完整求值后的整幅成片，逐带只裁行不重算。
    TreeFrame(&'a WorkingImage),
    Lens {
        frame: &'a LensSharedFrame,
        opaque: bool,
    },
}

#[derive(Clone, Copy)]
struct BandFinish<'a> {
    output: Option<&'a crate::export_finish::FrozenOutput>,
    hdr: Option<lumicraft_io::HdrOutput>,
}

impl ExportBands<'_> {
    fn check_size(&self, width: u32, height: u32) -> Result<(), ServiceError> {
        if let Self::Lens { frame, .. } = self
            && (frame.width() != width || frame.height() != height)
        {
            return Err(ServiceError::Fault("lens_frame_size"));
        }
        Ok(())
    }

    fn finished(
        &self,
        y: u32,
        rows: u32,
        extent: (u32, u32),
        finish: BandFinish<'_>,
    ) -> Result<WorkingImage, ServiceError> {
        let Some(output) = finish.output else {
            let mut image = self.read(y, rows)?;
            if let Some(target) = finish.hdr {
                lumicraft_io::map_hdr_output(&mut image, target);
            }
            return Ok(image);
        };
        let halo = u32::from(output.sharpen);
        let first = y.saturating_sub(halo);
        let end = (y + rows + halo).min(extent.1);
        let mut image = self.read(first, end - first)?;
        output.finish(&mut image, extent, first, finish.hdr)?;
        if first == y && end == y + rows {
            return Ok(image);
        }
        Ok(lumicraft_core::execute(
            &image,
            &RenderTarget::Region(lumicraft_core::PixelRegion {
                x: 0,
                y: y - first,
                width: extent.0,
                height: rows,
            }),
            u64::MAX,
        )?)
    }

    fn read(&self, row: u32, rows: u32) -> Result<WorkingImage, ServiceError> {
        Ok(match self {
            Self::Source {
                plan,
                image,
                stages,
            } => execute_full_band_with_stages(plan, image, row, rows, *stages)?,
            Self::Lens { frame, .. } => band_from_lens_frame(frame, row, rows)?,
            Self::Frame(frame) => lumicraft_core::execute(
                frame,
                &RenderTarget::Region(lumicraft_core::PixelRegion {
                    x: 0,
                    y: row,
                    width: frame.width(),
                    height: rows,
                }),
                u64::MAX,
            )?,
            Self::TreeFrame(frame) => {
                lumicraft_core::lens_metrics_tree_band();
                lumicraft_core::execute(
                    frame,
                    &RenderTarget::Region(lumicraft_core::PixelRegion {
                        x: 0,
                        y: row,
                        width: frame.width(),
                        height: rows,
                    }),
                    u64::MAX,
                )?
            }
        })
    }
}

use std::time::Duration;

/// T12 子进程中断钩子。只在显式设置内部环境变量 `LUMICRAFT_C32_CRASH_POINT` 时
/// abort，用于受控子进程验证发布交界；正常路径（含产品运行）不设该变量即为空操作。
/// 不能放进 `#[cfg(test)]`：集成测试链接的是非 test 的库，cfg(test) 代码不可见。
fn maybe_crash(point: &str) {
    use std::io::Write;
    if std::env::var("LUMICRAFT_C32_CRASH_POINT").as_deref() == Ok(point) {
        let _ = std::io::stdout().flush();
        std::process::abort();
    }
}

/// V3-18：按冻结格式编码 8 位成片像素，走 IO 层唯一分派入口。
///
/// 现阶段的既有票沿用默认规格（sRGB、JPEG 质量 92、PNG zlib 6），与旧行为逐字节一致；
/// 新格式（TIFF/HEIC/WebP/AVIF）由此接入。带规格的完整路径在后续接线任务中冻结。
fn encode_frozen_fmt(
    pixels: &lumicraft_io::Srgb8,
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
) -> Result<Vec<u8>, ServiceError> {
    use lumicraft_io::{Background, ColorDepth, EncodeSpec, OutputColor};
    let default_spec = || EncodeSpec {
        format: format.encode_format(),
        depth: ColorDepth::Eight,
        color: OutputColor::Srgb,
        background: if format.alpha() == lumicraft_io::AlphaHandling::Keep {
            Background::KeepAlpha
        } else {
            Background::LinearWhite
        },
        quality: lumicraft_io::JPEG_QUALITY,
        compression: lumicraft_io::PNG_ZLIB_LEVEL,
    };
    let spec = selected.copied().unwrap_or_else(default_spec);
    lumicraft_io::encode_8bit(pixels, &spec).map_err(ServiceError::Io)
}

/// V3-18：新格式（TIFF/HEIC/AVIF/WebP）不支持分带写入，按成片像素格拼出整帧后一次编码。
///
/// 复用已有的逐带读取，保证与 PNG/JPEG 分带路径取同一像素相位与邻域；额外整帧缓冲由
/// 调用方在整帧路径已申领的 Encode 预算覆盖，与其余导出互斥时按行说明限制。
/// V3-18：按冻结规格把工作图量化到 8 位成片像素。色域与背景都取自规格，
/// 未指定时沿用旧格式默认（sRGB + 格式 alpha 规则），保证旧票逐字节不变。
pub(crate) fn quantize_8bit(
    image: &lumicraft_core::WorkingImage,
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
) -> lumicraft_io::Srgb8 {
    use lumicraft_io::OutputColor;
    let alpha = selected.map_or_else(|| format.alpha(), |s| s.background.alpha());
    match selected.map(|s| s.color) {
        Some(OutputColor::DisplayP3) => lumicraft_io::to_display_p3_8(image, alpha),
        _ => lumicraft_io::to_srgb8(image, alpha),
    }
}

fn quantize_16bit(image: &WorkingImage, spec: lumicraft_io::EncodeSpec) -> lumicraft_io::Rgba16 {
    let alpha = spec.background.alpha();
    match spec.color {
        lumicraft_io::OutputColor::Srgb => lumicraft_io::to_rgba16_srgb(image, alpha),
        lumicraft_io::OutputColor::DisplayP3 => lumicraft_io::to_rgba16_p3(image, alpha),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "V3-18 整帧路径显式接收预算与编码规格，避免隐藏状态"
)]
fn write_full_export(
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
    source: &ExportBands<'_>,
    size: (u32, u32, u32),
    target_file: &mut Staged,
    faults: Faults,
    service: &EditorService,
    finish: BandFinish<'_>,
    cancel: &dyn Fn() -> bool,
) -> Result<u64, ServiceError> {
    use lumicraft_core::WorkingImage;
    let budget = &service.budget;
    let (width, height, band_rows) = size;
    source.check_size(width, height)?;
    // 整帧工作缓冲属工作内存（不是编码输出），按 Work 预算申领：真实大图 f32 RGBA
    // 约 300 MiB，Encode 预算（默认 256 MiB）容不下。与已有工作图叠加仍在 Work 上限内。
    let full_bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(16))
        .ok_or(ServiceError::Budget("encode_overflow"))?;
    let _full_lease = budget.try_acquire(BudgetKind::Work, full_bytes)?;
    let mut full =
        WorkingImage::zeros(width, height).map_err(|_| ServiceError::Budget("encode_overflow"))?;
    let band = band_rows.max(1);
    let mut y = 0u32;
    while y < height {
        let rows = band.min(height - y);
        if cancel() {
            return Err(ServiceError::Cancelled("export"));
        }
        let strip = source.finished(y, rows, (width, height), finish)?;
        for by in 0..rows {
            for bx in 0..width {
                let px = strip
                    .pixel(bx, by)
                    .ok_or(ServiceError::Fault("band_pixel"))?;
                if !full.set_pixel(bx, y + by, px) {
                    return Err(ServiceError::Fault("full_pixel"));
                }
            }
        }
        y += rows;
    }
    let sample_bytes =
        if selected.is_some_and(|spec| spec.depth == lumicraft_io::ColorDepth::Sixteen) {
            8
        } else {
            4
        };
    let _pixels = budget.try_acquire(
        BudgetKind::Encode,
        u64::from(width) * u64::from(height) * sample_bytes,
    )?;
    #[cfg(test)]
    service.probe_wait(ExportProbePoint::OutputBeforeFullEncode);
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    let encoded = if let Some(spec) = selected
        && spec.depth == lumicraft_io::ColorDepth::Sixteen
    {
        lumicraft_io::encode_tiff_16(&quantize_16bit(&full, *spec), spec.color)?
    } else {
        encode_frozen_fmt(&quantize_8bit(&full, format, selected), format, selected)?
    };
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    let len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
    let _encoded_lease = budget.try_acquire(BudgetKind::Encode, len)?;
    target_file.write(&encoded, &faults)?;
    Ok(len)
}

/// V3-19：HDR 成片（HEIF10）走扩展线性浮点编码，量化前不钳位。
/// 白底/白水印在目标线性空间以参考白 1.0 合成（复用 `output.finish`）；
/// 整帧工作缓冲按 Work 预算申领，与 SDR 的 `write_full_export` 同一份装配路径。
#[allow(
    clippy::too_many_arguments,
    reason = "与 SDR 的 write_full_export 同一份参数契约"
)]
fn write_hdr_export(
    format: OutputFormat,
    selected: Option<&lumicraft_io::EncodeSpec>,
    source: &ExportBands<'_>,
    size: (u32, u32, u32),
    target_file: &mut Staged,
    faults: Faults,
    service: &EditorService,
    finish: BandFinish<'_>,
    cancel: &dyn Fn() -> bool,
) -> Result<u64, ServiceError> {
    let budget = &service.budget;
    let (width, height, band_rows) = size;
    source.check_size(width, height)?;
    let pixels = u64::from(width) * u64::from(height);
    let full_bytes = pixels
        .checked_mul(16)
        .ok_or(ServiceError::Budget("encode_overflow"))?;
    let _full_lease = budget.try_acquire(BudgetKind::Work, full_bytes)?;
    let _bridge_lease = budget.try_acquire(BudgetKind::Work, full_bytes)?;
    let _encoder_lease = budget.try_acquire(
        BudgetKind::Encode,
        pixels
            .checked_mul(4)
            .ok_or(ServiceError::Budget("encode_overflow"))?,
    )?;
    let mut full =
        WorkingImage::zeros(width, height).map_err(|_| ServiceError::Budget("encode_overflow"))?;
    let band = band_rows.max(1);
    let mut y = 0u32;
    while y < height {
        let rows = band.min(height - y);
        if cancel() {
            return Err(ServiceError::Cancelled("export"));
        }
        let strip = source.finished(y, rows, (width, height), finish)?;
        for by in 0..rows {
            for bx in 0..width {
                let px = strip
                    .pixel(bx, by)
                    .ok_or(ServiceError::Fault("band_pixel"))?;
                if !full.set_pixel(bx, y + by, px) {
                    return Err(ServiceError::Fault("full_pixel"));
                }
            }
        }
        y += rows;
    }
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    // HDR 目标强制白底（首轮仅白底、移除来源元数据）。
    let hdr_spec = selected
        .copied()
        .unwrap_or_else(|| lumicraft_io::EncodeSpec {
            format: format.encode_format(),
            depth: lumicraft_io::ColorDepth::Eight,
            color: lumicraft_io::OutputColor::Srgb,
            background: lumicraft_io::Background::LinearWhite,
            quality: 90,
            compression: 0,
        });
    let encoded = lumicraft_io::encode_hdr(&full, &hdr_spec)?;
    if cancel() {
        return Err(ServiceError::Cancelled("export"));
    }
    let len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
    let _encoded_lease = budget.try_acquire(BudgetKind::Encode, len)?;
    target_file.write(&encoded, &faults)?;
    Ok(len)
}

impl EditorService {
    /// C32 D4：带本机发布记录的暂存提交。发布前持久写意图并登记在途，链接后按实际
    /// 结果写终态；任何一步的记录不可用都不发布（不把未知当成成功）。
    /// 记录成功与否不改变 `Staged` 的原子不覆盖语义。
    ///
    /// # Errors
    ///
    /// 意图写入失败、取消、链接失败或输出错误。
    fn publish_recorded(
        &self,
        staged: Staged,
        faults: Faults,
        outcome: &mut OutcomeJournal,
        cancel: &dyn Fn() -> bool,
        attempt_key: Option<&str>,
    ) -> Result<PublishedOutcome, ServiceError> {
        let journal = self.publish_journal();
        let key = attempt_key.map_or_else(|| self.next_publish_key(), str::to_owned);
        let target = staged.target_path().to_path_buf();
        let staging_name = staged.staging_name();

        if cancel() {
            return Err(ServiceError::Cancelled("export"));
        }

        // 有存档才记录；诊断路径（无存档）沿用原发布，但不冒充已记录。
        if let Some(journal) = &journal {
            // V3-10：全文件摘要，能识别同大小但尾部被改动的成片；目录句柄模式经句柄读取。
            let (digest, bytes) = staged.digest_and_bytes().map_err(ServiceError::Io)?;
            let intent = PublishIntent {
                key: key.clone(),
                target: target.clone(),
                staging_name,
                digest_hex: digest,
                bytes,
                digest_kind: lumicraft_io::publish_journal::DigestKind::Full,
            };
            journal.mark_in_flight(&key)?;
            journal.begin(&intent)?;
            // T12 子进程中断：意图已持久化、链接未发生。
            maybe_crash("after_intent");
            // C22 D4/R20：尝试级发布门——持久意图之后、不可撤回链接之前仲裁停止。
            // 停止先赢则收尾本次意图与暂存、不链接；不把物理暂存当成已发布。
            if cancel() {
                let _ = journal.settle(
                    &key,
                    &PublishSettlement::NotPublished("cancelled_before_link"),
                );
                journal.clear_in_flight(&key);
                return Err(ServiceError::Cancelled("export"));
            }
            let result = staged.publish(&faults, outcome);
            let mut receipt_pending = false;
            match &result {
                Ok(_) => {
                    // T12 子进程中断：链接已成功、持久回执未写。
                    maybe_crash("after_link_ok");
                    // V4-03：物理写出成功但回执未落盘时保留成片，回报待补回执，
                    // 不让普通重试把已发布成片当成未发布再次生成。
                    receipt_pending = journal.settle(&key, &PublishSettlement::Published).is_err();
                }
                Err(_) => {
                    // 具体失败分类已由 OutcomeJournal 记录；发布记录只需标"未发布"。
                    let _ =
                        journal.settle(&key, &PublishSettlement::NotPublished("publish_failed"));
                }
            }
            journal.clear_in_flight(&key);
            result
                .map(|bytes| PublishedOutcome {
                    bytes,
                    receipt_pending,
                })
                .map_err(ServiceError::Io)
        } else {
            staged
                .publish(&faults, outcome)
                .map(|bytes| PublishedOutcome {
                    bytes,
                    receipt_pending: false,
                })
                .map_err(ServiceError::Io)
        }
    }

    /// 在一次导出任务里执行：重验源 → 渲染 → 编码 → 原子发布。
    ///
    /// 草稿／视图／新快照在此之后怎么变都不影响这个任务：它消费的是入场时冻结的
    /// [`ExportSpec`]，不是服务的当前状态。
    ///
    /// # Errors
    ///
    /// 来源变化、取消、预算、编码或发布失败。
    pub fn run_export(&self, id: u64) -> Result<ExportResult, ServiceError> {
        let task = {
            let gate = lock(&self.export)?;
            gate.in_flight()
                .filter(|t| t.id == id)
                .cloned()
                .ok_or(ServiceError::Stale("export_task"))?
        };
        let result = self.export_inner(&task);
        lock(&self.export)?.finish(id);
        result
    }

    #[allow(
        clippy::too_many_lines,
        reason = "单张出片按既有阶段顺序展开，不合并取消点"
    )]
    fn export_inner(&self, task: &ExportTask) -> Result<ExportResult, ServiceError> {
        if task.spec.snapshot.source.as_hex() != task.source.identity.as_hex() {
            return Err(ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Identity,
                lumicraft_io::IoErrorCode::SourceChanged,
            )));
        }
        self.faults.pause(FaultPoint::BeforeVerify);
        self.require_not_cancelled(task)?;
        // C32：交付类工作位准入。C11 单活批次已限制并发，这里提供跨类协调，
        // 使交付/交互/分析共享有界准入；demand 不预留字节，出片的 ExportSlot/编码/
        // 工作图计费沿用既有分配前路径（历史峰值/发布判据不变）。
        let permit = self.admit_task(
            TaskClass::Delivery,
            format!("export:{}", task.id),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(5),
        )?;
        // 执行前重开并核对：缓存命中也不能绕过这一步（V03）。
        let _identity = self.trace.timed(
            "identity",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        // C31/T07：单一句柄取上界 → 分配前租 → 同句柄限读核验。租约持有到本函数末，
        // 覆盖工作图解码对源字节的最后一次读取；失败在读入前即拒，不改票/终态。
        let (verified, _verify_lease) = self.reopen_verified(&task.path, task.source.identity)?;
        self.faults.pause(FaultPoint::BeforeExecute);
        self.require_not_cancelled(task)?;
        let auto_bindings = task
            .auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        // C19：接纳与执行用同一编译契约；合成附件只从原票取，不回查档库／活态定位。
        // V3-11：范围绑定随票移交，与接纳端同身份（R3）。
        // V3-15：逐人精修从票内冻结快照 + 冻结范围重建，与接纳端同一份绑定。
        let portrait = lumicraft_core::binding_from_segment_ranges(
            task.spec.snapshot.portrait.as_ref(),
            &task.ranges,
        )
        .map_err(|_| ServiceError::Fault("portrait.range_missing"))?;
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                &task.spec.snapshot,
                RenderTarget::Full,
                &[],
                task.person.as_ref().map(|attachment| &attachment.binding),
                Some(task.local_lut.as_slice()),
                task.skin.as_ref().map(|attachment| &attachment.binding),
                task.warp.as_ref().map(|attachment| &attachment.binding),
                task.makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                auto_bindings,
                task.composition
                    .as_ref()
                    .map(|attachment| &attachment.binding),
                task.lens.as_ref().map(|attachment| &attachment.ops),
                &task.ranges,
            )?
        } else {
            RenderPlan::compile_with_ranges(
                &task.spec.snapshot,
                RenderTarget::Full,
                &[],
                task.person.as_ref().map(|attachment| &attachment.binding),
                Some(task.local_lut.as_slice()),
                task.skin.as_ref().map(|attachment| &attachment.binding),
                task.warp.as_ref().map(|attachment| &attachment.binding),
                task.makeup.as_ref().map(|attachment| &attachment.binding),
                auto_bindings,
                task.composition
                    .as_ref()
                    .map(|attachment| &attachment.binding),
                task.lens.as_ref().map(|attachment| &attachment.ops),
                &task.ranges,
            )?
        };
        // V3-21：用票内冻结的自动景深深度装配执行配方（不改计划身份）。
        let plan = plan.with_photo_blur_depth(
            task.photo_blur_depth
                .as_ref()
                .map(|attachment| attachment.ops.clone()),
        );
        // V3-22：用票内冻结的图层树绑定装配执行配方；续跑按行内树，不回查当前编辑。
        let plan = plan.with_layer_tree(task.layer_tree.as_ref().map(|tree| tree.binding.clone()));
        let plan = self.with_generative_binding(plan, &task.spec.snapshot)?;
        if plan.plan_id != task.plan_id {
            return Err(ServiceError::Stale("plan"));
        }
        let _tree_work = self.lease_layer_tree_work(
            &plan,
            lumicraft_core::Extent::new(task.source.effective_size.0, task.source.effective_size.1),
        )?;
        crate::lens::check_frozen_backend(task.lens.as_ref())?;
        let (working, lens_work) = self.export_working(&task.source, &verified, &plan)?;
        let (width, height) = Self::frame_size(&plan, &working.image)?;
        // 导出侧的中止判据：取消标志由导出门禁持有，取一次即可，不在带循环里加锁。
        let cancel_flag = lock(&self.export)?.cancel_flag().clone();
        let cancel = || cancel_flag.load(Ordering::SeqCst);
        let (rows, warp_work) = if lens_work.is_some() {
            (Self::band_rows(width), None)
        } else {
            self.choose_original_bands(&plan, &working.image, (width, height))?
        };
        // 一次整张导出只有一份点决策表：各带的供体与评分结果必须相同。
        let stages =
            SourceStages::of(&plan, &working.image).map(|stages| stages.with_cancel(&cancel));
        let _scratch = if warp_work.is_some() || lens_work.is_some() {
            None
        } else {
            self.lease_source_scratch(&plan, stages.as_ref(), Self::band_temp_bytes(width)?)?
        };
        // C33 T06：一次导出只生产一次完整散景帧，各带从它裁行；租约持有到本函数末。
        let trace = self.lens_trace(
            TraceContext::source(task.source.log_label()).with_task(permit.id().get()),
            "export",
            &plan.plan_id,
            plan.snapshot.revision,
            plan.target,
            || json!({"singleExportId": task.id}),
        );
        let (lens_frame, lens_receipt) = self.lens_frame_for(
            &plan,
            &working.image,
            stages.as_ref(),
            (width, height),
            trace,
            lens_work,
            &cancel,
        )?;
        let _output = self.trace.timed(
            "output",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let _encode = self.trace.timed(
            "encode",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let _slot = self.budget.try_acquire(BudgetKind::ExportSlot, 1)?;
        let faults = self.faults.file_fault();
        let mut journal = OutcomeJournal::new();
        let mut target_file = Staged::stage(&task.spec.target, &format!("export{}", task.id))?;
        // FIX10：图层树分带编码复用一次完整求值结果，不再逐带重算整幅。
        let tree_frame = if lens_frame.is_none() && has_effective_layer_tree(&plan) {
            Some(lumicraft_core::execute_plan_with_stages(
                &plan,
                &working.image,
                self.budget.config().max_pixels,
                stages.as_ref(),
            )?)
        } else {
            None
        };
        let source = if let Some(frame) = lens_frame.as_ref() {
            let opaque = task.spec.format == OutputFormat::Png
                && Self::frame_is_opaque(&plan, &working.image);
            // Computing the opacity flag is the final source read, not the start of a second
            // whole-image lifetime. The encoded bands only borrow the independently leased frame.
            drop(stages);
            drop(working);
            ExportBands::Lens {
                frame: &frame.frame,
                opaque,
            }
        } else if let Some(image) = tree_frame.as_ref() {
            drop(stages);
            drop(working);
            ExportBands::TreeFrame(image)
        } else {
            ExportBands::Source {
                plan: &plan,
                image: &working.image,
                stages: stages.as_ref(),
            }
        };
        let written = self.write_export_bands(
            task.spec.format,
            task.spec.encode.as_ref(),
            &source,
            (width, height, rows),
            &mut target_file,
            faults,
            None,
            None,
            task.spec.snapshot.hdr.is_some(),
            &cancel,
        );
        let _written = match written {
            Ok(bytes) => bytes,
            Err(e) => {
                let _ = journal.record(TerminalState::Failed("write"));
                return Err(e);
            }
        };
        drop(lens_frame);
        drop(tree_frame);
        self.faults.pause(FaultPoint::BeforePublish);
        #[cfg(test)]
        self.probe_wait(ExportProbePoint::SingleBeforePublish);
        if self.cancelled(task) {
            target_file.cancel(&mut journal)?;
            return Err(ServiceError::Cancelled("export"));
        }
        let _publish = self.trace.timed(
            "publish",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let published = self.publish_recorded(
            target_file,
            faults,
            &mut journal,
            &|| self.cancelled(task),
            None,
        )?;
        if let Some(receipt) = lens_receipt {
            receipt.delivered(self.trace(), "lens-published");
        }
        lock(&self.export)?.mark_published(task.id);
        self.faults.pause(FaultPoint::AfterPublish);
        Ok(ExportResult {
            task_id: task.id,
            plan_id: task.plan_id.clone(),
            source_label: task.source.log_label(),
            published: task.spec.target.clone(),
            bytes: published.bytes,
            terminal: TerminalState::Published,
            receipt_pending: published.receipt_pending,
        })
    }

    /// 从 C11 冻结票执行一件成片（C11 的 Current 单项也走这条链）。
    ///
    /// 这不是旧单张的 `run_export`：那条入口只编译 `Full`，由 `ExportGate` 自己收票。
    /// 这里先重验原片（缓存命中也不绕过），按票的规格编译并核对计划，再按 Full 行带或
    /// 有租约的 Fit 输出编码，最后由 `Staged` 原子发布。票之外的当前会话状态一概不读。
    ///
    /// # Errors
    ///
    /// 源变化、取消、预算、计划不符、编码或发布失败。
    pub fn execute_frozen(
        &self,
        frozen: &FrozenExport,
        cancel: &AtomicBool,
    ) -> Result<ExportResult, ServiceError> {
        self.execute_frozen_traced(frozen, cancel, || json!({"kind": "directFrozen"}))
    }

    #[allow(
        clippy::too_many_lines,
        reason = "冻结票按既有阶段顺序展开，不合并取消点"
    )]
    pub(crate) fn execute_frozen_traced(
        &self,
        frozen: &FrozenExport,
        cancel: &AtomicBool,
        ticket: impl FnOnce() -> Value,
    ) -> Result<ExportResult, ServiceError> {
        if frozen.snapshot.source.as_hex() != frozen.source.identity.as_hex() {
            return Err(ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Identity,
                lumicraft_io::IoErrorCode::SourceChanged,
            )));
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(ServiceError::Cancelled("export"));
        }
        // C32：冻结/退役批项执行也走交付工作位准入，与单张共用同一协调器。
        // 等待期间若停止生效，在真正的重验前再查一次取消（D1 停止先赢）。
        let permit = self.admit_task(
            TaskClass::Delivery,
            format!("frozen:{}", frozen.plan_id),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(5),
        )?;
        if cancel.load(Ordering::SeqCst) {
            return Err(ServiceError::Cancelled("export"));
        }
        // C31/T07：冻结票执行同样走单一句柄限读接缝，租约覆盖工作图解码期。
        let (verified, _verify_lease) =
            self.reopen_verified(&frozen.path, frozen.source.identity)?;
        // V3-10：从冻结原片按白名单提取四项拍摄参数；默认（空白名单）不注入。
        let exif_kept: Option<lumicraft_io::exif::ShootingMeta> = {
            let whitelist = lumicraft_io::exif::ExifWhitelist {
                shutter: frozen
                    .privacy
                    .keep
                    .contains(&crate::export_privacy::PhotoTag::Shutter),
                aperture: frozen
                    .privacy
                    .keep
                    .contains(&crate::export_privacy::PhotoTag::Aperture),
                iso: frozen
                    .privacy
                    .keep
                    .contains(&crate::export_privacy::PhotoTag::Iso),
                focal_length: frozen
                    .privacy
                    .keep
                    .contains(&crate::export_privacy::PhotoTag::FocalLength),
            };
            if frozen.privacy.keep.is_empty() {
                None
            } else {
                let source_meta =
                    lumicraft_io::exif::shooting_meta(verified.bytes()).unwrap_or_default();
                let kept = whitelist.apply(&source_meta);
                (!kept.is_empty()).then_some(kept)
            }
        };
        let (target, dimensions) =
            frozen
                .size
                .resolve(&frozen.snapshot, &frozen.source, frozen.format)?;
        if frozen.dimensions.is_some_and(|frozen| frozen != dimensions) {
            return Err(ServiceError::Stale("export.dimensions"));
        }
        let output = frozen.output.as_deref();
        let selected = output.map(|output| &output.encode);
        let map_hdr = frozen.snapshot.hdr.is_some() && output.is_some_and(|spec| spec.hdr_mapping);
        if let Some(output) = output {
            output.validate(frozen.format)?;
            output.validate_extent(dimensions)?;
        }
        // C19-R01：冻结票必须同时移交 C18 本地消费者与 C19 裁切消费者所需附件；
        // 接纳与执行用同一编译契约，执行端不补查档库或活态定位。
        let auto_bindings = frozen
            .auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        // V3-11：固定范围对象随冻结票解析；坏对象 fail closed，与接纳端同身份（R3）。
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &frozen.snapshot,
            frozen.source.effective_size,
        )
        .map_err(|_| ServiceError::Fault("range.frozen"))?;
        // V3-15：冻结票内快照带按人段 + 冻结范围，重建同一份绑定。
        let portrait =
            lumicraft_core::binding_from_segment_ranges(frozen.snapshot.portrait.as_ref(), &ranges)
                .map_err(|_| ServiceError::Fault("portrait.range_missing"))?;
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                &frozen.snapshot,
                target,
                &frozen.inputs,
                frozen.person.as_ref().map(|attachment| &attachment.binding),
                Some(frozen.local_lut.as_slice()),
                frozen.skin.as_ref().map(|attachment| &attachment.binding),
                frozen.warp.as_ref().map(|attachment| &attachment.binding),
                frozen.makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                auto_bindings,
                frozen.composition.as_ref().map(|a| &a.binding),
                frozen.lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
            )?
        } else {
            RenderPlan::compile_with_ranges(
                &frozen.snapshot,
                target,
                &frozen.inputs,
                frozen.person.as_ref().map(|attachment| &attachment.binding),
                Some(frozen.local_lut.as_slice()),
                frozen.skin.as_ref().map(|attachment| &attachment.binding),
                frozen.warp.as_ref().map(|attachment| &attachment.binding),
                frozen.makeup.as_ref().map(|attachment| &attachment.binding),
                auto_bindings,
                frozen.composition.as_ref().map(|a| &a.binding),
                frozen.lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
            )?
        };
        // V3-21：用冻结票内的自动景深深度装配执行配方（不改计划身份）。
        let plan = plan
            .with_photo_blur_depth(frozen.photo_blur_depth.as_ref().map(|a| a.ops.clone()))
            .with_layer_tree(frozen.layer_tree.as_ref().map(|tree| tree.binding.clone()));
        let plan = self.with_generative_binding(plan, &frozen.snapshot)?;
        if plan.plan_id != frozen.plan_id {
            return Err(ServiceError::Stale("plan"));
        }
        let _tree_work = self.lease_layer_tree_work(
            &plan,
            lumicraft_core::Extent::new(
                frozen.source.effective_size.0,
                frozen.source.effective_size.1,
            ),
        )?;
        let work_trace = self.observe_log();
        let content_start = work_trace.start_work();
        let identity = work_trace.enabled().then(ticket);
        crate::lens::check_frozen_backend(frozen.lens.as_ref())?;
        let (working, lens_work) = self.export_working(&frozen.source, &verified, &plan)?;
        let full =
            lumicraft_core::target_extent(Self::frame_size(&plan, &working.image)?, &plan.target);
        if same_file(&frozen.target, &frozen.path) {
            return Err(ServiceError::Fault("target_is_source"));
        }
        let _slot = self.budget.try_acquire(BudgetKind::ExportSlot, 1)?;
        let faults = self.faults.file_fault();
        let mut staged = if let Some(guard) = &frozen.migration_guard {
            // V4-02：迁移授权出片：核对恢复身份、行与目录身份，全部相对同一目录句柄操作。
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            crate::backup::bundle::migration::ensure_row_authorized(
                &archive,
                "photo",
                &guard.batch_id,
                &guard.row_id,
                guard.generation,
            )?;
            let dir = frozen
                .target
                .parent()
                .ok_or(ServiceError::Fault("migration.target_dir"))?;
            let file_name = frozen
                .target
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or(ServiceError::Fault("migration.target_file"))?;
            let handle = std::sync::Arc::new(
                lumicraft_io::dir_fs::DirHandle::open(dir)
                    .map_err(|_| ServiceError::Fault("migration.target_changed"))?,
            );
            if handle.identity().as_string() != guard.dir_identity || !handle.still_resolves() {
                return Err(ServiceError::Fault("migration.target_changed"));
            }
            if handle.exists(file_name).unwrap_or(true) {
                return Err(ServiceError::Fault("migration.target_exists"));
            }
            let token = format!(
                "{}-{}",
                guard.row_id.replace([':', '/'], "_"),
                frozen.journal_key.as_deref().unwrap_or("frozen")
            );
            Staged::stage_in_handle(handle, file_name, &token)?
        } else {
            Staged::stage(
                &frozen.target,
                frozen.journal_key.as_deref().unwrap_or("frozen"),
            )?
        };
        let stop_now = || cancel.load(Ordering::SeqCst);
        let trace = self.lens_trace(
            TraceContext::source(frozen.source.log_label()).with_task(permit.id().get()),
            "export",
            &plan.plan_id,
            plan.snapshot.revision,
            plan.target,
            || identity.clone().unwrap_or(Value::Null),
        );
        let lens_receipt = if target == RenderTarget::Full {
            let (rows, warp_work) = if lens_work.is_some() {
                (Self::band_rows(full.0), None)
            } else {
                self.choose_original_bands(&plan, &working.image, full)?
            };
            let band = (full.0, full.1, rows);
            let source_stages =
                SourceStages::of(&plan, &working.image).map(|stages| stages.with_cancel(&stop_now));
            let _scratch = if warp_work.is_some() || lens_work.is_some() {
                None
            } else {
                self.lease_source_scratch(
                    &plan,
                    source_stages.as_ref(),
                    Self::band_temp_bytes(full.0)?,
                )?
            };
            // C33 T06：冻结票同样一次尝试只生产一次共享散景帧，各带裁行。
            let (lens_frame, receipt) = self.lens_frame_for(
                &plan,
                &working.image,
                source_stages.as_ref(),
                full,
                trace,
                lens_work,
                &stop_now,
            )?;
            // FIX10：图层树分带编码复用一次完整求值结果，不再逐带重算整幅。
            let tree_frame = if lens_frame.is_none() && has_effective_layer_tree(&plan) {
                Some(lumicraft_core::execute_plan_with_stages(
                    &plan,
                    &working.image,
                    self.budget.config().max_pixels,
                    source_stages.as_ref(),
                )?)
            } else {
                None
            };
            let source = if let Some(frame) = lens_frame.as_ref() {
                let opaque = frozen.format == OutputFormat::Png
                    && Self::frame_is_opaque(&plan, &working.image);
                drop(source_stages);
                drop(working);
                ExportBands::Lens {
                    frame: &frame.frame,
                    opaque,
                }
            } else if let Some(image) = tree_frame.as_ref() {
                drop(source_stages);
                drop(working);
                ExportBands::TreeFrame(image)
            } else {
                ExportBands::Source {
                    plan: &plan,
                    image: &working.image,
                    stages: source_stages.as_ref(),
                }
            };
            self.write_export_bands(
                frozen.format,
                selected,
                &source,
                band,
                &mut staged,
                faults,
                exif_kept.as_ref(),
                output,
                map_hdr,
                &stop_now,
            )?;
            receipt
        } else {
            let active_warp = plan.recipe().has_effective_warp();
            let lens_stages =
                SourceStages::of(&plan, &working.image).map(|stages| stages.with_cancel(&stop_now));
            if needs_shared_frame(&plan) {
                // C33 T06 / V3-21：限长边冻结出片先生产一次共享成片帧（形变作照片前缀、
                // 含 Fit 目标取样），编码器只逐行取；不得直落 render_warp_fit 旧快路。
                let (lens_frame, receipt) = self.lens_frame_for(
                    &plan,
                    &working.image,
                    lens_stages.as_ref(),
                    full,
                    trace,
                    lens_work,
                    &stop_now,
                )?;
                let frame = lens_frame
                    .as_ref()
                    .ok_or(ServiceError::Fault("lens_frame_missing"))?;
                let opaque = frozen.format == OutputFormat::Png
                    && Self::frame_is_opaque(&plan, &working.image);
                drop(lens_stages);
                drop(working);
                let rows = Self::band_rows(full.0);
                self.write_export_bands(
                    frozen.format,
                    selected,
                    &ExportBands::Lens {
                        frame: &frame.frame,
                        opaque,
                    },
                    (full.0, full.1, rows),
                    &mut staged,
                    faults,
                    exif_kept.as_ref(),
                    output,
                    map_hdr,
                    &stop_now,
                )?;
                receipt
            } else {
                let use_warp_fit = active_warp && matches!(target, RenderTarget::Fit { .. });
                let source_stages = if use_warp_fit { None } else { lens_stages };
                let _scratch = if use_warp_fit {
                    None
                } else {
                    self.lease_source_scratch(
                        &plan,
                        source_stages.as_ref(),
                        lumicraft_core::target_temp_bytes(&plan.target, full)?,
                    )?
                };
                let placed_photo = self.lease_placed_photo(&plan, &working.image)?;
                let image = if active_warp
                    && !plan.placed_photo()
                    && matches!(target, RenderTarget::Fit { .. })
                {
                    self.render_warp_fit(&plan, &working.image, Some(&stop_now))?
                } else {
                    crate::RenderedWork {
                        image: lumicraft_core::execute_plan_with_stages(
                            &plan,
                            &working.image,
                            self.budget.config().max_pixels,
                            source_stages.as_ref(),
                        )?,
                        _lease: None,
                        fast: None,
                    }
                };
                // V4-5.5/2.4：成片工作图已生成后释放源工作图与源阶段借用，PNG/JPEG
                // 编码期间只保留成片工作图与必要 scratch，让出后台导出所占交互 Work 额度。
                drop(source_stages);
                drop(placed_photo);
                drop(working);
                if output.is_some() {
                    self.write_export_bands(
                        frozen.format,
                        selected,
                        &ExportBands::Frame(&image.image),
                        (full.0, full.1, Self::band_rows(full.0)),
                        &mut staged,
                        faults,
                        exif_kept.as_ref(),
                        output,
                        map_hdr,
                        &stop_now,
                    )?;
                } else {
                    let _srgb_lease = if active_warp {
                        let bytes =
                            u64::from(image.image.width()) * u64::from(image.image.height()) * 4;
                        Some(self.budget.try_acquire(BudgetKind::Encode, bytes)?)
                    } else {
                        None
                    };
                    let srgb = quantize_8bit(&image.image, frozen.format, None);
                    drop(image);
                    let encoded = encode_frozen_fmt(&srgb, frozen.format, None)?;
                    let len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
                    let _encode = self.budget.try_acquire(BudgetKind::Encode, len)?;
                    let encoded = match (frozen.format, exif_kept.as_ref()) {
                        (OutputFormat::Jpeg, Some(meta)) => {
                            lumicraft_io::exif::inject_jpeg_exif(&encoded, meta)?
                        }
                        (OutputFormat::Png, Some(meta)) => {
                            lumicraft_io::exif::inject_png_exif(&encoded, meta)?
                        }
                        _ => encoded,
                    };
                    staged.write(&encoded, &faults)?;
                }
                trace.map(|trace| trace.finish(self.trace(), false, full, CapturedLensCore::None))
            }
        };
        work_trace.finish_work("export.formed_and_written", content_start, || {
            json!({
                "ticket": identity, "taskId": permit.id().get(), "planId": plan.plan_id,
                "revision": plan.snapshot.revision,
            })
        });
        #[cfg(test)]
        self.probe_wait(ExportProbePoint::FrozenBeforeFinalCancel);
        if cancel.load(Ordering::SeqCst) {
            let mut journal = OutcomeJournal::new();
            staged.cancel(&mut journal)?;
            return Err(ServiceError::Cancelled("export"));
        }
        let mut journal = OutcomeJournal::new();
        let published = self.publish_recorded(
            staged,
            faults,
            &mut journal,
            &|| cancel.load(Ordering::SeqCst),
            frozen.journal_key.as_deref(),
        )?;
        if let Some(receipt) = lens_receipt {
            receipt.delivered(self.trace(), "lens-published");
        }
        #[cfg(test)]
        self.probe_wait(ExportProbePoint::FrozenAfterSuccess);
        Ok(ExportResult {
            task_id: 0,
            plan_id: plan.plan_id,
            source_label: frozen.source.log_label(),
            published: frozen.target.clone(),
            bytes: published.bytes,
            terminal: TerminalState::Published,
            receipt_pending: published.receipt_pending,
        })
    }

    fn export_working(
        &self,
        source: &crate::SourceRef,
        bytes: &crate::VerifiedBytes,
        plan: &RenderPlan,
    ) -> Result<(Arc<crate::CachedImage>, Option<LensWork>), ServiceError> {
        if !needs_shared_frame(plan) {
            return Ok((self.working_for(source, bytes, plan)?, None));
        }
        let target = plan.output_extent(lumicraft_core::Extent::new(
            source.effective_size.0,
            source.effective_size.1,
        ))?;
        let dimensions = lumicraft_core::target_extent((target.width, target.height), &plan.target);
        let rows = Self::band_rows(dimensions.0).min(dimensions.1);
        // The row consumer temporarily owns an RGBAf32 strip, its RGBA8
        // conversion and one compact output row. PNG/JPEG stream memory other
        // than these strips remains on the existing Encode leases.
        let strip = u64::from(dimensions.0) * (20 * u64::from(rows) + 4);
        let (work, allowance) = self.prepare_lens_work(source, bytes, plan, strip)?;
        Ok((work, Some(allowance)))
    }

    /// The pre-admission output allowance moves with the shared result through
    /// encoding; no new Work acquisition can fail after successful production.
    #[allow(
        clippy::too_many_arguments,
        reason = "keep the request stop predicate independent from optional source stages"
    )]
    fn lens_frame_for(
        &self,
        plan: &RenderPlan,
        working: &WorkingImage,
        stages: Option<&SourceStages<'_>>,
        expected: (u32, u32),
        trace: Option<LensTrace>,
        allowance: Option<LensWork>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Option<LeasedLensFrame>, Option<LensReceipt>), ServiceError> {
        let Some(allowance) = allowance else {
            if needs_shared_frame(plan) {
                return Err(ServiceError::Fault("lens.missing_work_grant"));
            }
            let receipt = trace
                .map(|trace| trace.finish(self.trace(), false, expected, CapturedLensCore::None));
            return Ok((None, receipt));
        };
        let ((frame, core), work) = allowance.execute(|| {
            let (frame, core) = LensTrace::capture(trace.as_ref(), || {
                // V4-15/11：新解释票据按所见执行；历史 v1 段 + 生效旧虚化只走旧虚化。
                // 旧冻结票保留当时保存的旧引擎标签，继续走新版段优先的旧行为。
                let new_interpretation = matches!(
                    plan.snapshot.versions.engine.as_str(),
                    lumicraft_core::PHOTO_BLUR_V2_ENGINE_VERSION
                        | lumicraft_core::LOCAL_REPAIR_ENGINE_VERSION
                );
                let legacy_seen_lens =
                    new_interpretation && plan.has_lens() && !plan.photo_blur_corrected();
                if plan.has_photo_blur() && !legacy_seen_lens {
                    // V3-21：景深/动态模糊走完整格生产者，与预览同源；beat 不落旧 lens 后端。
                    lumicraft_core::exec::produce_photo_blur_shared_frame(
                        plan,
                        working,
                        stages,
                        Some(cancel),
                    )
                } else {
                    lumicraft_core::exec::produce_lens_shared_frame_with_cancel(
                        plan,
                        working,
                        stages,
                        Some(cancel),
                    )
                }
            });
            Ok::<_, ServiceError>((frame?, core))
        })?;
        let out = (frame.width(), frame.height());
        if out != expected {
            return Err(ServiceError::Fault("lens_frame_size"));
        }
        let receipt = trace.map(|trace| trace.finish(self.trace(), true, out, core));
        Ok((
            Some(LeasedLensFrame {
                frame,
                _grant: work,
            }),
            receipt,
        ))
    }

    fn frame_size(
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
    ) -> Result<(u32, u32), ServiceError> {
        let source = lumicraft_core::Extent::new(working.width(), working.height());
        let extent = plan.output_extent(source)?;
        Ok((extent.width, extent.height))
    }

    /// 生产 Full 的行带高度：每带不超过 4 MiB 的 `RGBAf32` 行。
    fn band_rows(width: u32) -> u32 {
        let row_bytes = u64::from(width).saturating_mul(16).max(1);
        let rows = (4 * 1024 * 1024 / row_bytes).clamp(1, 1024);
        u32::try_from(rows).unwrap_or(1)
    }

    /// 单带输出的临时量上界（字节）：带内浮点图 ＋ sRGB8 缓冲。
    fn band_temp_bytes(width: u32) -> Result<u64, ServiceError> {
        let rows = u64::from(Self::band_rows(width));
        let pixels = u64::from(width)
            .checked_mul(rows)
            .ok_or(ServiceError::Budget("work_overflow"))?;
        pixels
            .checked_mul(16 + 4)
            .ok_or(ServiceError::Budget("work_overflow"))
    }

    /// Original 的最短合法单元为一整行。位移 footprint 与预览同口径，不使用固定的
    /// 带宽近似反投临时量，额度不足时先尝试合法短带，不改变编码与采样。
    #[allow(clippy::too_many_lines, reason = "逐带预算上界与缩带重试用同一口径")]
    fn choose_original_bands(
        &self,
        plan: &RenderPlan,
        input: &lumicraft_core::WorkingImage,
        size: (u32, u32),
    ) -> Result<(u32, Option<crate::BudgetLease>), ServiceError> {
        let (width, height) = size;
        let start = Self::band_rows(width).min(height).max(1);
        let warp = plan.recipe().has_effective_warp();
        let placed_bands = plan.placed_photo() && !needs_shared_frame(plan);
        if !warp && !placed_bands {
            return Ok((start, None));
        }
        let source = lumicraft_core::Extent::new(input.width(), input.height());
        let stage = lumicraft_core::warp_source_stage_bytes(plan)?;
        let full = lumicraft_core::Extent::new(width, height);
        let glow = plan.film_ops().and_then(|ops| ops.glow.as_ref()).is_some();
        let halo = if glow && placed_bands {
            lumicraft_core::glow_radius(width, height)
        } else {
            0
        };
        let max_pixels = self.budget.config().max_pixels;
        let fits = |rows: u32| -> Result<(u64, bool), ServiceError> {
            let mut peak = 0;
            let mut pixels_ok = true;
            let mut y = 0;
            while y < height {
                let tile = lumicraft_core::PixelRegion {
                    x: 0,
                    y,
                    width,
                    height: rows.min(height - y),
                };
                let (output, read) = if placed_bands {
                    let first = y.saturating_sub(halo);
                    let end = y
                        .saturating_add(tile.height)
                        .saturating_add(halo)
                        .min(height);
                    let out = ResourceBudget::estimate_work_bytes(width, end - first)?;
                    let read = match plan.placed_photo_rows(full, first, end - first) {
                        Some(range) if warp => {
                            let photo = lumicraft_core::PixelRegion {
                                x: 0,
                                y: range.start,
                                width,
                                height: range.end - range.start,
                            };
                            let (rgba, tiled) = Self::warp_tile_bytes(plan, source, photo)?;
                            rgba.checked_add(tiled)
                                .ok_or(ServiceError::Budget("warp_band_overflow"))?
                        }
                        Some(range) => {
                            ResourceBudget::estimate_work_bytes(width, range.end - range.start)?
                        }
                        None => 0,
                    };
                    (out, read)
                } else {
                    Self::warp_tile_bytes(plan, source, tile)?
                };
                pixels_ok &= output.max(read) / 16 <= max_pixels;
                let rgba8 = output / 4;
                let cost = output
                    .checked_add(read)
                    .and_then(|n| n.checked_add(rgba8))
                    .ok_or(ServiceError::Budget("warp_band_overflow"))?;
                peak = peak.max(cost);
                y += tile.height;
            }
            Ok((
                stage
                    .checked_add(peak)
                    .ok_or(ServiceError::Budget("warp_band_overflow"))?,
                pixels_ok,
            ))
        };
        let mut rows = start;
        let mut did_evict = false;
        loop {
            let (bytes, pixels_ok) = fits(rows)?;
            if pixels_ok && bytes <= self.budget.available(BudgetKind::Work) {
                let lease = self.budget.try_acquire(BudgetKind::Work, bytes)?;
                self.trace.emit(
                    "warp.export_band",
                    TraceContext::source(plan.snapshot.source.as_hex()),
                    0,
                    &format!("rows={rows} width={width} work={bytes}"),
                );
                return Ok((rows, Some(lease)));
            }
            if !did_evict {
                lock(&self.block_cache)?.clear();
                did_evict = true;
                continue;
            }
            if rows == 1 {
                let held = lumicraft_core::tiles::tile_output_bytes(source.width, source.height)
                    .unwrap_or(u64::MAX);
                let observed = self.budget.try_acquire(BudgetKind::Work, bytes).err();
                return Err(
                    if !pixels_ok
                        || held.saturating_add(bytes) > self.budget.config().max_work_bytes
                    {
                        ServiceError::BudgetOverLimit("work")
                    } else {
                        observed.unwrap_or(ServiceError::Budget("work"))
                    },
                );
            }
            rows = (rows / 2).max(1);
        }
    }

    /// 成片网格是否全不透明：PNG 用它预判 RGB／RGBA 颜色类型。
    ///
    /// 有构图角时一律按 RGBA 写出：旧的源网格轴对齐扫描不能证明 G 的区域完全不透明
    /// （细转的角落可能落在源四边形之外），零旋转才保留扫描与 RGB 快路（设计 §D4）。
    fn frame_is_opaque(plan: &RenderPlan, working: &lumicraft_core::WorkingImage) -> bool {
        // V3-25：生成扩图可新增透明区域且补片保留 alpha，不能走原片不透明快路。
        if plan.has_generative() {
            return false;
        }
        // C19-R02：合成栈（主体裁切／图层透明度／变换）可以产生透明，原片工作图
        // 不透明不能证明成片不透明；直接走 RGBA，不用原片快路、不再全图预扫。
        if plan
            .steps
            .contains(&lumicraft_core::PlanStep::CompositionLayers)
        {
            return false;
        }
        // FIX10：图层树独立装配不含旧合成步骤；位移、隐藏、蒙版或空层都可能产生透明，
        // 不透明 JPEG 源图不能证明合成后全幅不透明，8/16 位 PNG 一律保留 alpha 通道。
        if plan
            .recipe()
            .layer_tree()
            .is_some_and(lumicraft_core::LayerTreeBinding::is_effective)
        {
            return false;
        }
        // 形变可反查原裁框之外的 taps，裁框采样不能证明输出不透明。
        if plan.recipe().has_effective_warp() {
            return false;
        }
        if !plan.framing().is_neutral() {
            return false;
        }
        let (x0, y0, width, height) = match plan.crop() {
            Some(crop) => (crop.x, crop.y, crop.width, crop.height),
            None => (0, 0, working.width(), working.height()),
        };
        for y in y0..y0 + height {
            for x in x0..x0 + width {
                if working.pixel(x, y).map(|px| px[3]) != Some(1.0) {
                    return false;
                }
            }
        }
        true
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "V3-18 编码规格随冻结票参与分带写入，参数逐项显式传递避免隐藏状态"
    )]
    fn write_export_bands(
        &self,
        format: OutputFormat,
        selected: Option<&lumicraft_io::EncodeSpec>,
        source: &ExportBands<'_>,
        size: (u32, u32, u32),
        target_file: &mut Staged,
        faults: Faults,
        exif: Option<&lumicraft_io::exif::ShootingMeta>,
        output: Option<&crate::export_finish::FrozenOutput>,
        hdr: bool,
        cancel: &dyn Fn() -> bool,
    ) -> Result<u64, ServiceError> {
        #[cfg(test)]
        if matches!(source, ExportBands::Lens { .. }) {
            self.probe_wait(ExportProbePoint::LensBeforeEncode);
        }
        let _finish_lease = output
            .map(|_| {
                let bytes = u64::from(size.0) * (40 * (u64::from(size.2.min(size.1)) + 2) + 64);
                self.reclaim_work_for(bytes)?;
                self.budget.try_acquire(BudgetKind::Work, bytes)
            })
            .transpose()?;
        let finish = BandFinish {
            output,
            hdr: hdr.then(|| {
                crate::export_finish::hdr_target(
                    format,
                    selected.map_or(lumicraft_io::OutputColor::Srgb, |spec| spec.color),
                )
            }),
        };
        match format {
            OutputFormat::Png => self.write_png_export(
                source,
                size,
                target_file,
                faults,
                exif,
                selected,
                finish,
                cancel,
            ),
            OutputFormat::Jpeg => self.write_jpeg_export(
                source,
                size,
                target_file,
                faults,
                exif,
                selected,
                finish,
                cancel,
            ),
            OutputFormat::Tiff | OutputFormat::Heic | OutputFormat::Webp | OutputFormat::Avif => {
                write_full_export(
                    format,
                    selected,
                    source,
                    size,
                    target_file,
                    faults,
                    self,
                    finish,
                    cancel,
                )
            }
            // V3-19：HDR 成片走扩展线性浮点编码，不经过 8 位量化。
            OutputFormat::Heif10 => write_hdr_export(
                format,
                selected,
                source,
                size,
                target_file,
                faults,
                self,
                finish,
                cancel,
            ),
        }
    }

    /// 分带把成片填进紧凑 RGB8（JPEG 用，不先建整幅 RGBA8）。
    fn frame_rgb8(
        source: &ExportBands<'_>,
        size: (u32, u32, u32),
        selected: Option<&lumicraft_io::EncodeSpec>,
        finish: BandFinish<'_>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, ServiceError> {
        let (width, height, band) = size;
        source.check_size(width, height)?;
        let bytes = usize::try_from(u64::from(width) * u64::from(height) * 3)
            .map_err(|_| ServiceError::Budget("encode_overflow"))?;
        let mut rgb = Vec::with_capacity(bytes);
        let mut y = 0u32;
        while y < height {
            let rows = band.min(height - y);
            if cancel() {
                return Err(ServiceError::Cancelled("export"));
            }
            let band_image = source.finished(y, rows, (width, height), finish)?;
            let srgb = quantize_8bit(&band_image, OutputFormat::Jpeg, selected);
            for px in srgb.rgba.chunks(SAMPLES) {
                rgb.extend_from_slice(&px[..3]);
            }
            y += rows;
        }
        Ok(rgb)
    }

    /// 分带把 Full 直接写成 PNG 流：不物化整幅 RGBA8、filtered 向量或整段 IDAT。
    #[allow(clippy::too_many_arguments)]
    fn stream_png(
        source: &ExportBands<'_>,
        size: (u32, u32, u32),
        opaque: bool,
        writer: &mut dyn std::io::Write,
        exif: Option<&lumicraft_io::exif::ShootingMeta>,
        selected: Option<&lumicraft_io::EncodeSpec>,
        finish: BandFinish<'_>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), ServiceError> {
        use lumicraft_io::{ColorDepth, OutputColor};
        let (width, height, band) = size;
        source.check_size(width, height)?;
        let tiff = exif.map(lumicraft_io::exif::build_exif_tiff);
        let settings = selected.map_or(
            (
                ColorDepth::Eight,
                OutputColor::Srgb,
                lumicraft_io::PNG_ZLIB_LEVEL,
            ),
            |spec| (spec.depth, spec.color, spec.compression),
        );
        let mut png = lumicraft_io::PngRowWriter::with_spec(
            writer,
            (width, height),
            opaque,
            settings,
            tiff.as_deref(),
        )?;
        let channels = png.channels();
        let mut row = Vec::new();
        let mut y = 0u32;
        let row_rgba = width as usize * 4;
        while y < height {
            if cancel() {
                return Err(ServiceError::Cancelled("export"));
            }
            let rows = band.min(height - y);
            let image = source.finished(y, rows, (width, height), finish)?;
            if let Some(spec) = selected
                && spec.depth == ColorDepth::Sixteen
            {
                let samples = quantize_16bit(&image, *spec);
                for line in samples.rgba.chunks_exact(row_rgba) {
                    row.clear();
                    for pixel in line.as_chunks::<4>().0 {
                        for sample in &pixel[..channels] {
                            row.extend_from_slice(&sample.to_be_bytes());
                        }
                    }
                    png.write_row(&row)?;
                }
            } else {
                let samples = quantize_8bit(&image, OutputFormat::Png, selected);
                for line in samples.rgba.chunks_exact(row_rgba) {
                    row.clear();
                    for pixel in line.as_chunks::<4>().0 {
                        row.extend_from_slice(&pixel[..channels]);
                    }
                    png.write_row(&row)?;
                }
            }
            y += rows;
        }
        png.finish()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn write_png_export(
        &self,
        source: &ExportBands<'_>,
        size: (u32, u32, u32),
        target_file: &mut Staged,
        faults: Faults,
        exif: Option<&lumicraft_io::exif::ShootingMeta>,
        selected: Option<&lumicraft_io::EncodeSpec>,
        finish: BandFinish<'_>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<u64, ServiceError> {
        let opaque = selected
            .is_some_and(|spec| spec.background == lumicraft_io::Background::LinearWhite)
            || match source {
                ExportBands::Source { plan, image, .. } => Self::frame_is_opaque(plan, image),
                ExportBands::Lens { opaque, .. } => *opaque,
                ExportBands::Frame(image) | ExportBands::TreeFrame(image) => {
                    image.as_slice().chunks_exact(image.stride()).all(|line| {
                        line[..image.width() as usize * 4]
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .all(|pixel| pixel[3] >= 1.0)
                    })
                }
            };
        let _encode_lease = self
            .budget
            .try_acquire(BudgetKind::Encode, lumicraft_io::PNG_STREAM_BYTES)?;
        let mut failure = None;
        let result = target_file.write_with(&faults, |writer| {
            match Self::stream_png(source, size, opaque, writer, exif, selected, finish, cancel) {
                Ok(()) => Ok(()),
                Err(error) => {
                    failure = Some(error);
                    Err(lumicraft_io::IoError::new(
                        lumicraft_io::Stage::Encode,
                        lumicraft_io::IoErrorCode::EncodeFailed,
                    ))
                }
            }
        });
        result.map_err(|error| failure.unwrap_or_else(|| error.into()))
    }

    #[allow(clippy::too_many_arguments)]
    fn write_jpeg_export(
        &self,
        source: &ExportBands<'_>,
        size: (u32, u32, u32),
        target_file: &mut Staged,
        faults: lumicraft_io::Faults,
        exif: Option<&lumicraft_io::exif::ShootingMeta>,
        selected: Option<&lumicraft_io::EncodeSpec>,
        finish: BandFinish<'_>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<u64, ServiceError> {
        let (width, height, _) = size;
        let rgb_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(3))
            .ok_or(ServiceError::Budget("encode_overflow"))?;
        let _rgb_lease = self.budget.try_acquire(BudgetKind::Encode, rgb_bytes)?;
        let rgb = Self::frame_rgb8(source, size, selected, finish, cancel)?;
        let encoded = match selected {
            Some(spec) => lumicraft_io::output::encode_jpeg_rgb_with(
                width,
                height,
                &rgb,
                spec.color,
                spec.quality,
            )?,
            None => lumicraft_io::encode_jpeg_rgb(width, height, &rgb)?,
        };
        if cancel() {
            return Err(ServiceError::Cancelled("export"));
        }
        drop(rgb);
        // V3-10：按冻结白名单注入最小 EXIF；None 时字节与既有输出逐字节一致。
        let encoded = if let Some(meta) = exif {
            lumicraft_io::exif::inject_jpeg_exif(&encoded, meta)
                .map_err(|_| ServiceError::Fault("export.exif"))?
        } else {
            encoded
        };
        let encoded_len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
        let _encoded_lease = self.budget.try_acquire(BudgetKind::Encode, encoded_len)?;
        target_file.write(&encoded, &faults)?;
        Ok(encoded_len)
    }

    fn require_not_cancelled(&self, task: &ExportTask) -> Result<(), ServiceError> {
        if self.cancelled(task) {
            Err(ServiceError::Cancelled("export"))
        } else {
            Ok(())
        }
    }

    fn cancelled(&self, task: &ExportTask) -> bool {
        let flag = match lock(&self.export) {
            Ok(gate) => Arc::clone(gate.cancel_flag()),
            Err(_) => return false,
        };
        let _ = task;
        flag.load(std::sync::atomic::Ordering::SeqCst)
    }
}
