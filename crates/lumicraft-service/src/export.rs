//! 单张导出调度：全局一项在途、第二项明确忙、取消截止点是成功发布（任务 5.3、V14/V20）。
//!
//! 这里只管任务槽与冻结的值；真正的渲染／编码／发布在 [`crate::EditorService::run_export`]，
//! 由调用方放到后台线程执行。取消用原子标志，不需要杀线程，也不会在发布后回滚成片。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lumicraft_core::{ImagingSnapshot, VerifiedLut};
use lumicraft_io::AlphaHandling;
use lumicraft_io::SourceRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    Png,
    /// 前端用 `jpeg`（与既有面板一致），也接受 `jpg`。
    #[serde(alias = "jpg")]
    Jpeg,
    /// V3-18：四种新增成片格式。
    Tiff,
    Heic,
    Webp,
    Avif,
    /// V3-19：10 位 BT.2020 PQ HEIC（单张 HDR 成片目标）。
    Heif10,
}

impl OutputFormat {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Tiff => "tiff",
            Self::Heic => "heic",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Heif10 => "heif10",
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Tiff => "tiff",
            Self::Heic | Self::Heif10 => "heic",
            Self::Webp => "webp",
            Self::Avif => "avif",
        }
    }

    #[must_use]
    pub const fn alpha(self) -> AlphaHandling {
        match self {
            // 可保留透明的容器默认保留；其余展平到线性白（Heif10 首轮仅白底）。
            Self::Png | Self::Tiff | Self::Webp => AlphaHandling::Keep,
            Self::Jpeg | Self::Heic | Self::Avif | Self::Heif10 => {
                AlphaHandling::FlattenOnLinearWhite
            }
        }
    }

    /// 是否 HDR 成片目标（V3-19）。
    #[must_use]
    pub const fn is_hdr(self) -> bool {
        matches!(self, Self::Heif10)
    }

    /// 映射到 IO 层格式枚举，供统一编码分派与能力表使用（V3-18）。
    #[must_use]
    pub const fn encode_format(self) -> lumicraft_io::EncodeFormat {
        use lumicraft_io::EncodeFormat as E;
        match self {
            Self::Png => E::Png,
            Self::Jpeg => E::Jpeg,
            Self::Tiff => E::Tiff,
            Self::Heic => E::Heic,
            Self::Webp => E::Webp,
            Self::Avif => E::Avif,
            Self::Heif10 => E::Heif10,
        }
    }

    /// 从 IO 层格式枚举还原（V3-18，供能力表驱动的面板回传）。
    #[must_use]
    pub const fn from_encode_format(value: lumicraft_io::EncodeFormat) -> Self {
        use lumicraft_io::EncodeFormat as E;
        match value {
            E::Png => Self::Png,
            E::Jpeg => Self::Jpeg,
            E::Tiff => Self::Tiff,
            E::Heic => Self::Heic,
            E::Webp => Self::Webp,
            E::Avif => Self::Avif,
            E::Heif10 => Self::Heif10,
        }
    }
}

/// 入场即冻结：快照、输出规格与目的地都不再读当前草稿或画布。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSpec {
    pub snapshot: ImagingSnapshot,
    pub format: OutputFormat,
    pub target: PathBuf,
    /// V3-18：冻结的编码规格。None 走经验证的默认（sRGB / 默认质量与压缩）。
    pub encode: Option<lumicraft_io::EncodeSpec>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportTask {
    pub id: u64,
    pub spec: ExportSpec,
    /// 入场冻结的源结论与定位：切图后旧任务仍消费自己的源。
    pub source: SourceRef,
    pub path: PathBuf,
    /// 入场时编译的 `Full` 计划身份，执行时再核对一次。
    pub plan_id: String,
    /// C13：入场时冻结的已核验 LUT；执行与重试只认票内持有者。
    pub local_lut: Vec<VerifiedLut>,
    /// C14：入场时冻结的确认人物覆盖与驻留租约。
    pub person: Option<crate::person::PersonAttachment>,
    /// C15：入场时冻结的确认皮肤精修与驻留租约；执行时只认这里的附件。
    pub skin: Option<crate::archive::SkinAttachment>,
    /// C17：入场时冻结的确认美妆；执行与重取只认这里的附件。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    /// C16：入场时冻结的确认形变；执行时只认这里的附件。
    pub warp: Option<crate::warp::WarpAttachment>,
    /// C18：入场时冻结的主体／天空覆盖；执行与重取只认票内附件。
    pub auto: Option<crate::auto_mask::AutoAttachment>,
    /// C19：入场时冻结的合成栈、主体裁切与已验证素材及租约；执行不回查档库。
    pub composition: Option<crate::compositing::CompositionAttachment>,
    /// C21：入场时冻结的确认深度附件；执行与重试只认票内附件，不回查档库。
    pub lens: Option<crate::lens::LensAttachment>,
    /// V3-21：入场时冻结的自动景深 v2 深度附件；执行与重试只认票内附件。
    pub photo_blur_depth: Option<crate::lens::PhotoBlurDepthAttachment>,
    /// V3-22/FIX10：入场时冻结的图层树执行绑定及素材持有租约；树本体进身份，逐像素场随票，执行不回查活态方案。
    pub layer_tree: Option<crate::layer_tree::FrozenLayerTree>,
    /// V3-11：入场时冻结的固定范围对象；执行只认票内绑定，与接纳端同身份。
    pub ranges: Vec<lumicraft_core::RangeBinding>,
}

// 任务票只在接纳时构造一次；Box 化只会给 C04 的调用点增加解引用噪声。
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ExportStart {
    Accepted(ExportTask),
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    /// 截止点之前取消，临时文件会被清掉。
    Pending,
    /// 已成功发布，不能回滚。
    TooLate,
    Unknown,
}

#[derive(Debug)]
pub struct ExportGate {
    in_flight: Option<ExportTask>,
    cancel: Arc<AtomicBool>,
    published: bool,
    /// 最近一次成功发布的任务：任务槽释放后迟到的取消仍要被识别为"太晚了"（V20）。
    last_published_id: Option<u64>,
    next_id: u64,
}

impl ExportGate {
    #[must_use]
    pub fn new() -> Self {
        Self {
            in_flight: None,
            cancel: Arc::new(AtomicBool::new(false)),
            published: false,
            last_published_id: None,
            next_id: 0,
        }
    }

    #[must_use]
    pub const fn in_flight(&self) -> Option<&ExportTask> {
        self.in_flight.as_ref()
    }

    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.in_flight.is_some()
    }

    #[must_use]
    pub const fn cancel_flag(&self) -> &Arc<AtomicBool> {
        &self.cancel
    }

    /// 第二项提交直接返回忙，不排无界队列。
    /// 入场即冻结源结论与定位：任务票随后不再读当前会话。
    #[must_use]
    pub fn submit(&mut self, spec: ExportSpec, source: SourceRef, path: PathBuf) -> ExportStart {
        self.submit_with_lut(spec, source, path, Vec::new())
    }

    /// 同 [`Self::submit`]，另把已核验 LUT 冻结进票。
    #[must_use]
    pub fn submit_with_lut(
        &mut self,
        spec: ExportSpec,
        source: SourceRef,
        path: PathBuf,
        local_lut: Vec<VerifiedLut>,
    ) -> ExportStart {
        if self.in_flight.is_some() {
            return ExportStart::Busy;
        }
        self.next_id += 1;
        self.cancel.store(false, Ordering::SeqCst);
        self.published = false;
        self.last_published_id = None;
        let task = ExportTask {
            id: self.next_id,
            spec,
            source,
            path,
            plan_id: String::new(),
            local_lut,
            person: None,
            skin: None,
            warp: None,
            makeup: None,
            auto: None,
            composition: None,
            lens: None,
            photo_blur_depth: None,
            layer_tree: None,
            ranges: Vec::new(),
        };
        self.in_flight = Some(task.clone());
        ExportStart::Accepted(task)
    }

    /// V3-21：由服务在计划编译后挂上自动景深的 v2 深度附件；只按任务 ID 匹配。
    pub fn bind_photo_blur_depth(
        &mut self,
        id: u64,
        depth: Option<crate::lens::PhotoBlurDepthAttachment>,
    ) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.photo_blur_depth = depth;
        }
    }

    /// V3-22/FIX10：由服务在计划编译后挂上冻结的图层树绑定及持有租约；只按任务 ID 匹配。
    pub fn bind_layer_tree(&mut self, id: u64, tree: Option<crate::layer_tree::FrozenLayerTree>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.layer_tree = tree;
        }
    }

    /// 由服务在计划编译后挂上确认人物附件；只按任务 ID 匹配。
    pub fn bind_person(&mut self, id: u64, person: Option<crate::person::PersonAttachment>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.person = person;
        }
    }

    /// V3-11：由服务在计划编译后挂上固定范围对象；只按任务 ID 匹配。
    pub fn bind_ranges(&mut self, id: u64, ranges: Vec<lumicraft_core::RangeBinding>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.ranges = ranges;
        }
    }

    /// C18：由服务在计划编译后挂上确认自动蒙版；只按任务 ID 匹配。
    pub fn bind_auto(&mut self, id: u64, auto: Option<crate::auto_mask::AutoAttachment>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.auto = auto;
        }
    }

    /// C21：由服务在计划编译后挂上冻结的确认深度附件；只按任务 ID 匹配。
    pub fn bind_lens(&mut self, id: u64, lens: Option<crate::lens::LensAttachment>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.lens = lens;
        }
    }

    /// C19：由服务在计划编译后挂上冻结的合成附件；只按任务 ID 匹配。
    pub fn bind_composition(
        &mut self,
        id: u64,
        composition: Option<crate::compositing::CompositionAttachment>,
    ) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.composition = composition;
        }
    }

    /// C15：由服务在计划编译后挂上确认皮肤附件；只按任务 ID 匹配。
    pub fn bind_skin(&mut self, id: u64, skin: Option<crate::archive::SkinAttachment>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.skin = skin;
        }
    }

    /// C16：由服务在计划编译后挂上确认形变附件；只按任务 ID 匹配。
    pub fn bind_warp(&mut self, id: u64, warp: Option<crate::warp::WarpAttachment>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.warp = warp;
        }
    }

    pub fn bind_makeup(&mut self, id: u64, makeup: Option<crate::archive::MakeupAttachment>) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.makeup = makeup;
        }
    }

    /// 由服务在计划编译后填入 `plan_id`，仍保持同一任务槽。
    pub fn bind_plan(&mut self, id: u64, plan_id: String) {
        if let Some(task) = self.in_flight.as_mut()
            && task.id == id
        {
            task.plan_id = plan_id;
        }
    }

    pub fn mark_published(&mut self, id: u64) {
        if self.in_flight.as_ref().is_some_and(|t| t.id == id) {
            self.published = true;
            self.last_published_id = Some(id);
        }
    }

    #[must_use]
    pub fn cancel(&self, id: u64) -> CancelOutcome {
        let Some(task) = self.in_flight.as_ref() else {
            return if self.last_published_id == Some(id) {
                CancelOutcome::TooLate
            } else {
                CancelOutcome::Unknown
            };
        };
        if task.id != id {
            return CancelOutcome::Unknown;
        }
        if self.published {
            return CancelOutcome::TooLate;
        }
        self.cancel.store(true, Ordering::SeqCst);
        CancelOutcome::Pending
    }

    /// 成功、失败、取消都走这里释放忙状态；迟到的取消不会再找到任务。
    pub fn finish(&mut self, id: u64) {
        if self.in_flight.as_ref().is_some_and(|t| t.id == id) {
            self.in_flight = None;
            self.published = false;
            self.cancel.store(false, Ordering::SeqCst);
        }
    }
}

impl Default for ExportGate {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::manual_let_else,
        clippy::match_wildcard_for_single_variants
    )]

    use super::*;
    use lumicraft_core::{
        ENGINE_VERSION, ImageVersions, ImagingSnapshot, ParamSet, SourceIdentity,
    };

    fn snapshot() -> ImagingSnapshot {
        ImagingSnapshot {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            frame_extras: None,
            light_color: None,
            manual_masks: None,
            sampled_repairs: None,
            portrait: None,
            refine: None,
            hdr: None,
            source: SourceIdentity::new("a".repeat(64)),
            source_kind: lumicraft_core::SourceKind::Ordinary,
            params: ParamSet::new(),
            crop: None,
            local_regions: Vec::new(),
            framing: lumicraft_core::Framing::NEUTRAL,
            curves: lumicraft_core::Curves::default(),
            color_mix: lumicraft_core::ColorMix::default(),
            external_refs: Vec::new(),
            local_lut: None,
            lut_stack: None,
            composition: None,
            film_style: None,
            lens_blur: None,
            raw_develop: None,
            versions: ImageVersions {
                engine: ENGINE_VERSION.to_string(),
                source_interpretation: "1".into(),
                raw_mapping: None,
                codec_policy: "1".into(),
            },
            revision: 1,
            repair_spots: Vec::new(),
        }
    }

    fn snapshot_source() -> SourceRef {
        SourceRef {
            identity: lumicraft_io::ReadOnlyInput::from_bytes(vec![7u8; 32]).identity(),
            container: lumicraft_io::Container::Png,
            byte_len: 4,
            stored_size: (2, 2),
            effective_size: (2, 2),
            orientation: lumicraft_io::OrientationState::Missing,
            orientation_applied_by: lumicraft_io::AppliedBy::IoNormalize,
            color: lumicraft_io::ColorLabel::AssumedSrgb,
            raw: None,
            versions: snapshot().versions,
            input_profile: None,
            hdr: None,
        }
    }

    fn spec() -> ExportSpec {
        ExportSpec {
            snapshot: snapshot(),
            format: OutputFormat::Png,
            target: PathBuf::from("out.png"),
            encode: None,
        }
    }

    #[test]
    fn second_submission_is_busy_without_a_queue() {
        let mut gate = ExportGate::new();
        assert!(matches!(
            gate.submit(spec(), snapshot_source(), PathBuf::from("source.png")),
            ExportStart::Accepted(t) if t.id == 1
        ));
        assert_eq!(
            gate.submit(spec(), snapshot_source(), PathBuf::from("source.png")),
            ExportStart::Busy
        );
        assert_eq!(gate.in_flight().map(|t| t.id), Some(1));
        gate.finish(1);
        assert!(!gate.is_busy());
        assert!(matches!(
            gate.submit(spec(), snapshot_source(), PathBuf::from("source.png")),
            ExportStart::Accepted(t) if t.id == 2
        ));
    }

    #[test]
    fn cancel_after_publish_cannot_roll_back() {
        let mut gate = ExportGate::new();
        let ExportStart::Accepted(task) =
            gate.submit(spec(), snapshot_source(), PathBuf::from("source.png"))
        else {
            panic!("首个任务必须接纳")
        };
        assert_eq!(gate.cancel(task.id), CancelOutcome::Pending);
        assert!(gate.cancel_flag().load(Ordering::SeqCst));
        gate.mark_published(task.id);
        assert_eq!(gate.cancel(task.id), CancelOutcome::TooLate);
        gate.finish(task.id);
        assert_eq!(
            gate.cancel(task.id),
            CancelOutcome::TooLate,
            "发布后迟到取消永远太晚"
        );
        assert!(!gate.cancel_flag().load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod v319_hdr_format_tests {
    use super::*;

    #[test]
    fn heif10_format_maps_and_is_hdr() {
        assert_eq!(OutputFormat::Heif10.as_str(), "heif10");
        assert_eq!(OutputFormat::Heif10.extension(), "heic");
        assert!(OutputFormat::Heif10.is_hdr());
        assert!(!OutputFormat::Heic.is_hdr());
        assert_eq!(
            OutputFormat::Heif10.encode_format(),
            lumicraft_io::EncodeFormat::Heif10
        );
        assert_eq!(
            OutputFormat::from_encode_format(lumicraft_io::EncodeFormat::Heif10),
            OutputFormat::Heif10
        );
        assert_eq!(
            OutputFormat::Heif10.alpha(),
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite
        );
    }
}
