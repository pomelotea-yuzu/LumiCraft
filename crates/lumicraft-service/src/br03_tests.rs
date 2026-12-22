//! BR03 验收场景：在 service 内部测试里装合成供应者，走 core 的窄编译接口。
//! 四组判据与本目录 change 的 `specs/analysis-results/spec.md` 一一对应。

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use super::*;
use crate::analysis::CoverageDecl;
use lumicraft_core::{
    AnalysisRequestKey, CoverageMap, CoverageRect, ParamValue, PixelRegion, RenderTarget,
};

fn zlib(raw: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut hash = 0xFFFF_FFFFu32;
    for byte in tag.iter().chain(body.iter()) {
        hash ^= u32::from(*byte);
        for _ in 0..8 {
            hash = (hash >> 1) ^ (0xEDB8_8320 & (hash & 1).wrapping_neg());
        }
    }
    !hash
}

/// 可解析的线性色块：R 随 x、G 随 y、B 常数、alpha 非全不透明。
#[allow(clippy::cast_possible_truncation, reason = "归一化码值恒在 0..=255")]
fn ramp_png(width: u32, height: u32, alpha: u8) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            let r = (x * 255 / (width - 1).max(1)) as u8;
            let g = (y * 255 / (height - 1).max(1)) as u8;
            raw.extend_from_slice(&[r, g, 96, alpha]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &zlib(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let length = u32::try_from(body.len()).expect("fixture fits u32");
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&length.to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

static SEQ: AtomicU64 = AtomicU64::new(1);

struct Fixture {
    dir: std::path::PathBuf,
    service: Arc<EditorService>,
}

fn fixture(width: u32, height: u32) -> Fixture {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-br03-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("fixture dir");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(width, height, 224)).expect("fixture png");
    let service = EditorService::new();
    service.open(&shot).expect("open");
    Fixture {
        dir,
        service: Arc::new(service),
    }
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 96,
        height: 64,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

#[derive(Debug, Clone)]
struct SyntheticProvider {
    version: String,
    rect: CoverageRect,
    weights: Vec<f32>,
    calls: Arc<AtomicU64>,
    entered: Option<Arc<Barrier>>,
    release: Option<Arc<Barrier>>,
    fail: bool,
    /// 每次 fill 把入参字节数记录下来，供额度与尺寸断言。
    lengths: Arc<std::sync::Mutex<Vec<usize>>>,
}

impl SyntheticProvider {
    fn new(rect: CoverageRect, weights: Vec<f32>) -> Self {
        Self {
            version: "synthetic-1".to_string(),
            rect,
            weights,
            calls: Arc::new(AtomicU64::new(0)),
            entered: None,
            release: None,
            fail: false,
            lengths: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    fn with_gate(mut self, entered: Arc<Barrier>, release: Arc<Barrier>) -> Self {
        self.entered = Some(entered);
        self.release = Some(release);
        self
    }
}

impl AnalysisProvider for SyntheticProvider {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn declare(&self, _request: &AnalysisRequestKey) -> Result<CoverageDecl, ServiceError> {
        Ok(CoverageDecl {
            width: self.rect.width(),
            height: self.rect.height(),
            rect: self.rect,
        })
    }

    fn fill(&self, _request: &AnalysisRequestKey, out: &mut [f32]) -> Result<(), ServiceError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(barrier) = &self.entered {
            barrier.wait();
        }
        if let Some(barrier) = &self.release {
            barrier.wait();
        }
        self.lengths
            .lock()
            .map_err(|_| ServiceError::Fault("test.lock"))?
            .push(out.len());
        if self.fail {
            return Err(ServiceError::Fault("analysis.synthetic_failure"));
        }
        if out.len() != self.weights.len() {
            return Err(ServiceError::Fault("analysis.buffer_length"));
        }
        out.copy_from_slice(&self.weights);
        Ok(())
    }
}

fn rect() -> CoverageRect {
    CoverageRect {
        x0: 6,
        y0: 5,
        x1: 21,
        y1: 17,
    }
}

/// 非对称低分辨率权重：错轴、半个样点偏移或边缘钳制错误都会改变输出。
#[allow(clippy::cast_precision_loss)]
fn weights(rect: CoverageRect) -> Vec<f32> {
    let width = rect.width() as usize;
    let height = rect.height() as usize;
    (0..height)
        .flat_map(|y| {
            (0..width).map(move |x| {
                let value = ((x * 7 + y * 11 + x * y * 3) % 17) as f32 / 17.0;
                0.15 + 0.8 * value
            })
        })
        .collect()
}

fn analysis_ready(service: &EditorService) -> AnalysisTicket {
    match service.request_analysis_for_test().expect("登记分析") {
        AnalysisDecision::Start(ticket) | AnalysisDecision::Ready(ticket) => ticket,
        other => panic!("首个分析必须启动或复用: {other:?}"),
    }
}

fn prepare_analysis(fixture: &Fixture) -> AnalysisTicket {
    fixture
        .service
        .install_analysis_provider_for_test(Arc::new(SyntheticProvider::new(
            rect(),
            weights(rect()),
        )))
        .expect("安装供应者");
    let ticket = analysis_ready(&fixture.service);
    fixture
        .service
        .run_analysis_for_test(&ticket)
        .expect("分析成功");
    ticket
}

fn pixels(
    service: &EditorService,
    ticket: &AnalysisTicket,
    seq: u64,
    target: RenderTarget,
) -> Vec<u8> {
    let decision = service
        .consume_analysis_for_test(ticket, seq, viewport(), target, Observation::After)
        .expect("带绑定的预览请求");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("执行带绑定的预览");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "带绑定的帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels.rgba
}

fn plain_pixels(service: &EditorService, seq: u64, target: RenderTarget) -> Vec<u8> {
    let decision = service
        .request_preview(seq, viewport(), target)
        .expect("无绑定预览");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("执行无绑定预览");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "无绑定帧必须被接纳: {:?}",
        completion.events
    );
    frame.pixels.rgba
}

/// 独立参考：先拿到未裁剪工作图，在 S 像素中心按 `2^(EV × weight)` 施加局部曝光，
/// 再按与生产相同的目标窗口与 sRGB 编码读出。权重与曝光公式独立于执行路径，
/// 不经过 8-bit 往返，避免量化临界把判据变成噪声。
#[allow(clippy::cast_possible_truncation)]
fn expect_with_gain(
    service: &EditorService,
    map: &CoverageMap,
    region: PixelRegion,
    gain_ev: f32,
) -> Vec<u8> {
    let (session, snapshot) = {
        let state = lock(&service.state).expect("state");
        let session = Arc::clone(state.session.as_ref().expect("session"));
        let ledger = state.ledger.as_ref().expect("ledger");
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        (session, snapshot)
    };
    let bytes = session.verified().expect("bytes");
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).expect("plan");
    let working = service
        .working_for(&session.source, &bytes, &plan)
        .expect("working")
        .image
        .clone();
    let mut expected =
        lumicraft_core::WorkingImage::zeros(region.width, region.height).expect("expected image");
    for py in 0..region.height {
        for px in 0..region.width {
            let sx = region.x + px;
            let sy = region.y + py;
            let sample = working.pixel(sx, sy).expect("source pixel");
            let gain = 2.0f32.powf(gain_ev * map.weight_at_pixel(sx, sy));
            expected.set_pixel(
                px,
                py,
                [
                    sample[0] * gain,
                    sample[1] * gain,
                    sample[2] * gain,
                    sample[3],
                ],
            );
        }
    }
    lumicraft_io::to_srgb8(&expected, lumicraft_io::AlphaHandling::Keep).rgba
}

#[test]
fn br03_01_asymmetric_coverage_lands_on_source_pixels_and_ids_track_content() {
    let fixture = fixture(40, 24);
    let ticket = prepare_analysis(&fixture);
    let binding = {
        let state = lock(&fixture.service.state).expect("state");
        state
            .analysis
            .ready
            .as_ref()
            .expect("ready")
            .binding
            .clone()
    };

    let region = PixelRegion {
        x: 2,
        y: 3,
        width: 24,
        height: 14,
    };
    let base = plain_pixels(&fixture.service, 1, RenderTarget::Region(region));
    let got = pixels(&fixture.service, &ticket, 2, RenderTarget::Region(region));
    let expected = expect_with_gain(
        &fixture.service,
        &binding.coverage,
        region,
        binding.consumer_ev,
    );
    for (index, (got_byte, want_byte)) in got.iter().zip(expected.iter()).enumerate() {
        assert!(
            got_byte.abs_diff(*want_byte) <= 1,
            "S 像素中心的软权重应逐像素命中，差在字节 {index}: {got_byte} vs {want_byte}"
        );
    }
    assert_ne!(got, base, "矩形内必须有可见变化");

    // 矩形外像素不施加局部效果（这里取片偏移小于矩形起点，仍能覆盖左/上外侧）。
    let outside = PixelRegion {
        x: 0,
        y: 0,
        width: rect().x0,
        height: rect().y0,
    };
    let plain_outside = plain_pixels(&fixture.service, 3, RenderTarget::Region(outside));
    let bound_outside = pixels(&fixture.service, &ticket, 4, RenderTarget::Region(outside));
    assert_eq!(bound_outside, plain_outside, "矩形外的 S 中心权重必须为零");

    // 同构建 Region 与 Full 的对应区域逐字节一致；Fit 不再与 1:1 硬比。
    let full = pixels(&fixture.service, &ticket, 5, RenderTarget::Full);
    for py in 0..region.height {
        for px in 0..region.width {
            let tile_index = ((py * region.width + px) * 4) as usize;
            let full_index = (((region.y + py) * 40 + region.x + px) * 4) as usize;
            assert_eq!(
                got[tile_index], full[full_index],
                "Region 与 Full 的同一源像素应逐字节一致"
            );
        }
    }

    // 固定目标换结果内容：两个身份都变，显影键不变。
    let snapshot = {
        let state = lock(&fixture.service.state).expect("state");
        let session = state.session.as_ref().expect("session");
        let ledger = state.ledger.as_ref().expect("ledger");
        lumicraft_io::snapshot_with_document(&session.source, ledger.confirmed(), ledger.revision())
    };
    let key = analysis::canonical_request(
        snapshot.source.as_hex(),
        &snapshot.develop_key(),
        (40, 24),
        "synthetic-1",
    );
    let mut changed = binding.clone();
    let mut samples = binding.coverage.samples().to_vec();
    samples[0] = 0.11;
    changed.coverage = CoverageMap::new(
        key.clone(),
        binding.coverage.width(),
        binding.coverage.height(),
        binding.coverage.rect(),
        samples.into(),
    )
    .expect("改后的结果仍合法");
    let plain = RenderPlan::compile(&snapshot, RenderTarget::Full).expect("无绑定计划");
    let bound =
        RenderPlan::compile_with_analysis(&snapshot, RenderTarget::Full, &[], &key, &binding)
            .expect("带绑定计划");
    let changed_plan =
        RenderPlan::compile_with_analysis(&snapshot, RenderTarget::Full, &[], &key, &changed)
            .expect("改后计划");
    assert_eq!(plain.develop_key(), bound.develop_key());
    assert_ne!(plain.imaging_id, bound.imaging_id);
    assert_ne!(bound.plan_id, changed_plan.plan_id);
    assert_ne!(bound.imaging_id, changed_plan.imaging_id);
    assert_eq!(bound.develop_key(), changed_plan.develop_key());
}

#[test]
fn br03_02_late_receipts_and_taken_bindings_cannot_enter_current_context() {
    let fixture = fixture(24, 16);
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let provider = Arc::new(
        SyntheticProvider::new(rect_clipped(), vec![0.5; 4])
            .with_gate(Arc::clone(&entered), Arc::clone(&release)),
    );
    fixture
        .service
        .install_analysis_provider_for_test(provider.clone())
        .expect("安装供应者");
    let ticket = analysis_ready(&fixture.service);
    let runner = {
        let service = Arc::clone(&fixture.service);
        let ticket = ticket.clone();
        thread::spawn(move || service.run_analysis_for_test(&ticket))
    };
    entered.wait();

    // 实际显影输入已变但 committed 镜像尚未发布：此时放行旧回执。
    // 裁剪不进分析键，这里必须改全局 EV 才是真的 K→K′。
    fixture
        .service
        .set_param("exposure.ev", ParamValue::F32(0.6))
        .expect("设置全局 EV");
    let _ = fixture.service.commit().expect("确认新显影输入");
    release.wait();
    runner.join().expect("分析线程").expect("分析返回");
    assert!(
        fixture
            .service
            .consume_analysis_for_test(
                &ticket,
                1,
                viewport(),
                RenderTarget::Full,
                Observation::After
            )
            .is_err(),
        "旧输入的成功回执不得进入新确认态"
    );
    assert!(
        matches!(
            fixture.service.request_analysis_for_test(),
            Ok(AnalysisDecision::Start(_))
        ),
        "失效后应能重新分析"
    );
}

fn rect_clipped() -> CoverageRect {
    CoverageRect {
        x0: 2,
        y0: 2,
        x1: 4,
        y1: 4,
    }
}

#[test]
fn br03_03_downstream_changes_do_not_reanalyze_and_budget_is_bounded() {
    let fixture = fixture(40, 24);
    let provider = Arc::new(SyntheticProvider::new(rect(), weights(rect())));
    fixture
        .service
        .install_analysis_provider_for_test(provider.clone())
        .expect("安装供应者");
    let ticket = analysis_ready(&fixture.service);
    fixture
        .service
        .run_analysis_for_test(&ticket)
        .expect("首次分析");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);

    // 局部强度、构图与视口都不进分析键。
    let gesture = fixture.service.begin_gesture().expect("手势");
    fixture
        .service
        .draft_apply(
            gesture,
            &[EditPatch::LocalRegion(lumicraft_core::LocalRegion::linear(
                9,
                lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
                lumicraft_core::GradientEnd { x: 10.0, y: 10.0 },
                0.5,
            ))],
        )
        .expect("局部强度变化");
    let _ = fixture.service.draft_commit(gesture).expect("确认");
    assert_eq!(
        fixture.service.request_analysis_for_test().expect("复用"),
        AnalysisDecision::Ready(ticket.clone())
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1, "不得重复分析");

    let _ = pixels(
        &fixture.service,
        &ticket,
        1,
        RenderTarget::Fit {
            width: 40,
            height: 24,
        },
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);

    // 真正改变显影输入（全局 EV）后必须重新调用，且供应者实收的是新请求键。
    fixture
        .service
        .set_param("exposure.ev", ParamValue::F32(0.75))
        .expect("全局 EV");
    let _ = fixture.service.commit().expect("确认全局 EV");
    match fixture.service.request_analysis_for_test().expect("新请求") {
        AnalysisDecision::Start(next) => {
            assert_ne!(next.key, ticket.key, "显影键变化必须换分析键");
            fixture
                .service
                .run_analysis_for_test(&next)
                .expect("新分析");
        }
        other => panic!("显影变化后应重新分析: {other:?}"),
    }
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert!(
        provider
            .lengths
            .lock()
            .expect("长度记录")
            .iter()
            .all(|len| *len == weights(rect()).len()),
        "供应者只填服务租好的有界缓冲"
    );
}

#[test]
fn br03_04_legacy_local_path_stays_analysis_free() {
    let fixture = fixture(32, 20);
    // 没有供应者时，正式路径完全不查分析槽。
    let before = plain_pixels(&fixture.service, 1, RenderTarget::Full);
    let gesture = fixture.service.begin_gesture().expect("手势");
    fixture
        .service
        .draft_apply(
            gesture,
            &[EditPatch::LocalRegion(lumicraft_core::LocalRegion::linear(
                1,
                lumicraft_core::GradientEnd { x: 1.0, y: 1.0 },
                lumicraft_core::GradientEnd { x: 20.0, y: 12.0 },
                0.8,
            ))],
        )
        .expect("应用手工渐变");
    let _ = fixture.service.draft_commit(gesture).expect("确认");
    let after = plain_pixels(&fixture.service, 2, RenderTarget::Full);
    assert_ne!(after, before, "手工局部仍应生效");

    let provider = Arc::new(SyntheticProvider::new(rect_clipped(), vec![0.5; 4]));
    fixture
        .service
        .install_analysis_provider_for_test(provider.clone())
        .expect("安装供应者");
    let _again = plain_pixels(&fixture.service, 3, RenderTarget::Full);
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        0,
        "正式预览不得调用分析"
    );
    assert!(
        !fixture
            .service
            .request_preview(4, viewport(), RenderTarget::Full)
            .expect("正式预览")
            .task_analysis_present(),
        "正式预览票不得携带分析绑定"
    );
}

/// 仅测试用：从 `PreviewDecision` 判断票是否带分析绑定。
trait TaskAnalysisProbe {
    fn task_analysis_present(&self) -> bool;
}

impl TaskAnalysisProbe for PreviewDecision {
    fn task_analysis_present(&self) -> bool {
        match self {
            Self::Start(task) | Self::Queue(task) => task.analysis.is_some(),
        }
    }
}

#[test]
#[allow(clippy::too_many_lines, reason = "一个屏障场景串起四类迟到回执守卫")]
fn br03_02_aba_taken_binding_draft_mismatch_and_wrong_type_are_rejected() {
    let fixture = fixture(24, 16);
    let provider = Arc::new(SyntheticProvider::new(rect_clipped(), vec![0.5; 4]));
    fixture
        .service
        .install_analysis_provider_for_test(provider.clone())
        .expect("安装供应者");
    let first = analysis_ready(&fixture.service);
    fixture
        .service
        .run_analysis_for_test(&first)
        .expect("首次分析");

    // 同图 K→K′→K：没有新请求也必须在账本写点失效。
    fixture
        .service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .expect("K′");
    let _ = fixture.service.commit().expect("确认 K′");
    let _ = fixture.service.undo().expect("回退到 K");
    assert!(
        fixture
            .service
            .consume_analysis_for_test(
                &first,
                1,
                viewport(),
                RenderTarget::Full,
                Observation::After
            )
            .is_err(),
        "ABA 后旧代次绑定不得消费"
    );

    let second = analysis_ready(&fixture.service);
    fixture
        .service
        .run_analysis_for_test(&second)
        .expect("新分析");
    let accepted = pixels(&fixture.service, &second, 2, RenderTarget::Full);
    assert_ne!(accepted, Vec::<u8>::new());

    // 已取出绑定后切图（同路径重开也算新激活），旧票不得再进帧。
    fixture
        .service
        .open(&fixture.dir.join("ramp.png"))
        .expect("重开换激活");
    assert!(
        fixture
            .service
            .consume_analysis_for_test(
                &second,
                3,
                viewport(),
                RenderTarget::Full,
                Observation::After
            )
            .is_err(),
        "换激活后取出的旧绑定必须拒绝"
    );

    // 再分析一次，改草稿 EV 但确认键未变：只拒绝这次消费，不清确认态分析。
    fixture
        .service
        .install_analysis_provider_for_test(provider.clone())
        .expect("重新安装供应者");
    let third = analysis_ready(&fixture.service);
    fixture.service.run_analysis_for_test(&third).expect("分析");
    fixture
        .service
        .set_param("exposure.ev", ParamValue::F32(0.25))
        .expect("只改草稿");
    assert!(
        fixture
            .service
            .consume_analysis_for_test(
                &third,
                4,
                viewport(),
                RenderTarget::Full,
                Observation::After
            )
            .is_err(),
        "草稿上游不同的帧不得套用确认态蒙版"
    );
    assert!(
        matches!(
            fixture.service.request_analysis_for_test(),
            Ok(AnalysisDecision::Ready(_))
        ),
        "草稿不符不应让确认态分析重算"
    );

    // 错类型／错规格的结果即使键字段相近，也不能经窄编译入口进入执行。
    let (session, snapshot) = {
        let state = lock(&fixture.service.state).expect("state");
        let session = Arc::clone(state.session.as_ref().expect("session"));
        let ledger = state.ledger.as_ref().expect("ledger");
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        (session, snapshot)
    };
    let expected = analysis::canonical_request(
        snapshot.source.as_hex(),
        &snapshot.develop_key(),
        session.source.effective_size,
        "synthetic-1",
    );
    let mut wrong_key = expected.clone();
    wrong_key.result_type = "other.v1".to_string();
    let mut wrong = third_key_binding(&wrong_key);
    wrong.consumer_ev = 1.0;
    assert!(
        RenderPlan::compile_with_analysis(&snapshot, RenderTarget::Full, &[], &expected, &wrong)
            .is_err(),
        "错类型的绑定不得编译"
    );
}

fn third_key_binding(key: &AnalysisRequestKey) -> lumicraft_core::AnalysisBinding {
    let coverage = CoverageMap::new(key.clone(), 2, 2, rect_clipped(), vec![0.5; 4].into())
        .expect("合法错类型结果");
    lumicraft_core::AnalysisBinding {
        coverage,
        consumer_ev: 1.0,
    }
}

#[test]
fn br03_03_budget_refuses_mask_before_provider_allocation() {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-br03-budget-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp_png(8, 8, 255)).expect("png");
    let service = EditorService::with_config(
        BudgetConfig {
            max_work_bytes: 1600,
            ..BudgetConfig::default()
        },
        crate::faults::FaultInjector::none(),
    );
    service.open(&shot).expect("open");
    // 先让工作图进缓存；否则冷解码峰值本来就该先拒绝，测不到蒙版那一段。
    let _warm = plain_pixels(&service, 1, RenderTarget::Full);

    let big_rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: 8,
        y1: 8,
    };
    // 另一个消费者占住 Work 额度：蒙版必须在分配前被拒，不能先让供应者填缓冲。
    let occupant = service
        .budget()
        .try_acquire(BudgetKind::Work, 500)
        .expect("占用额度");
    let provider = Arc::new(SyntheticProvider::new(big_rect, vec![0.5; 64]));
    service
        .install_analysis_provider_for_test(provider.clone())
        .expect("安装供应者");
    let ticket = analysis_ready(&service);
    service
        .run_analysis_for_test(&ticket)
        .expect("预算拒绝走错误回执");
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        0,
        "分配前拒绝，供应者不得先填缓冲"
    );
    assert!(
        service.budget_snapshot().rejects > 0,
        "预算必须留下明确拒绝记录"
    );
    {
        let state = lock(&service.state).expect("state");
        assert!(state.analysis.ready.is_none(), "预算拒绝后不得留下就绪结果");
        assert!(state.analysis.error.is_some(), "预算拒绝要有明确错误回执");
    }

    drop(occupant);
    let small_provider = Arc::new(SyntheticProvider::new(rect_clipped(), vec![0.5; 4]));
    service
        .install_analysis_provider_for_test(small_provider.clone())
        .expect("换小供应者");
    let retry = analysis_ready(&service);
    service.run_analysis_for_test(&retry).expect("小结果应成功");
    assert_eq!(small_provider.calls.load(Ordering::SeqCst), 1);
    assert!(
        matches!(
            service.request_analysis_for_test(),
            Ok(AnalysisDecision::Ready(_))
        ),
        "恢复后同键复用"
    );
}

#[test]
fn br03_01_rotated_fit_matches_independent_weighting_then_original_sampling() {
    let fixture = fixture(40, 24);
    let ticket = prepare_analysis(&fixture);
    let framing = lumicraft_core::Framing {
        quarter_turns: 1,
        angle_tenths: 25,
    };
    let geometry = FrameGeometry::grid_of(Extent::new(40, 24), framing).expect("grid");
    let crop = lumicraft_core::fit_crop(
        &geometry,
        CropRect {
            x: 0,
            y: 0,
            width: geometry.grid().width,
            height: geometry.grid().height,
        },
        None,
    )
    .expect("合法裁框");
    let gesture = fixture.service.begin_gesture().expect("手势");
    fixture
        .service
        .draft_apply(
            gesture,
            &[EditPatch::Framing(framing), EditPatch::Crop(Some(crop))],
        )
        .expect("裁剪＋旋转");
    let _ = fixture.service.draft_commit(gesture).expect("确认构图");

    let (session, snapshot, binding) = {
        let state = lock(&fixture.service.state).expect("state");
        let session = Arc::clone(state.session.as_ref().expect("session"));
        let ready = state.analysis.ready.as_ref().expect("ready").clone();
        let ledger = state.ledger.as_ref().expect("ledger");
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        (session, snapshot, ready.binding)
    };
    let bytes = session.verified().expect("bytes");
    let plan = RenderPlan::compile(&snapshot, RenderTarget::Full).expect("plan");
    let working = fixture
        .service
        .working_for(&session.source, &bytes, &plan)
        .expect("working")
        .image
        .clone();
    let mut weighted = working.clone();
    for py in 0..working.height() {
        for px in 0..working.width() {
            let sample = working.pixel(px, py).expect("pixel");
            let gain = 2.0f32.powf(binding.consumer_ev * binding.coverage.weight_at_pixel(px, py));
            weighted.set_pixel(
                px,
                py,
                [
                    sample[0] * gain,
                    sample[1] * gain,
                    sample[2] * gain,
                    sample[3],
                ],
            );
        }
    }
    let composition = lumicraft_core::Composition {
        frame_extras: None,
        manual_masks: None,
        range_bindings: Vec::new(),
        monochrome: false,
        framing: snapshot.framing,
        crop: snapshot.crop,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        sampled_repairs: None,
        analysis: None,
        person: None,
        auto_masks: Vec::new(),
        composition: None,
        layer_tree: None,
        generative: None,
        film: None,
        effect_ops: None,
        lens: None,
        photo_blur: None,
        photo_blur_depth: None,
    };
    let target = RenderTarget::Fit {
        width: viewport().width,
        height: viewport().height,
    };
    let reference = lumicraft_core::execute_composed(&weighted, &composition, &target, u64::MAX)
        .expect("独立加权后走原构图");
    let expected = lumicraft_io::to_srgb8(&reference, lumicraft_io::AlphaHandling::Keep).rgba;
    let got = pixels(&fixture.service, &ticket, 1, target);
    for (index, (got_byte, want_byte)) in got.iter().zip(expected.iter()).enumerate() {
        assert!(
            got_byte.abs_diff(*want_byte) <= 1,
            "旋转＋Fit 的独立加权参考差在字节 {index}: {got_byte} vs {want_byte}"
        );
    }
}
