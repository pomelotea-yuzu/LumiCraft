//! 视口帧的二进制协议（任务 6.2）。
//!
//! 布局：4 字节小端元数据长度 + JSON 元数据 + 紧凑 RGBA8 像素。控制消息永远不带像素；
//! 全尺寸成片也绝不走这条 IPC。解码端必须校验版本、长度、物理尺寸、色彩空间和接纳标识，
//! 否则截断帧和旧帧会变成画布上的脏数据。

use serde::{Deserialize, Serialize};

use crate::budget::{BudgetKind, BudgetLease, ResourceBudget};
use crate::error::ServiceError;
use crate::preview::ViewportSignature;

/// 协议版本。任何字段语义变化都要 bump，旧前端必须拒绝而不是"尽力显示"。
///
/// v2（C06 T07）：元数据带 `composition`（G／O 尺寸、构图身份与映射参数），
/// 帧因此可以自证"属于哪份几何"；v1 前端读不到这个字段，必须拒绝。
/// v3（FIX08 R03）：元数据带 `kind`/`activation`/`revision`/`has_layer_transform`，
/// 修边落笔据此只在"未叠层变换的同修订工具帧"上接笔；v2 前端读不到，必须拒绝。
/// v4（V3-08）：元数据带 `histogram`（工作图有界统计），直方图与帧同票到达；
/// v3 前端读不到，必须拒绝。统计为辅助数据，失败或透明视口时为 `null`。
pub const FRAME_VERSION: u8 = 4;

/// 帧的观察种类：合成帧不接修边源落点，只有工具帧可接。
pub const FRAME_KIND_COMPOSITE: &str = "composite";
pub const FRAME_KIND_C18_TOOL: &str = "c18-tool";
/// 送显像素的色彩空间（V3-03/3.3）：sRGB 回退与 Display P3 广色域。
pub const FRAME_COLOR_SRGB: &str = "srgb";
pub const FRAME_COLOR_DISPLAY_P3: &str = "display-p3";
/// 元数据上限，防止一个坏长度把对端拖进大分配。
pub const MAX_META_BYTES: usize = 64 * 1024;

/// 帧元数据声明的色彩空间是否为已知目标（V3-03/3.3）。
#[must_use]
pub fn is_known_frame_color_space(v: &str) -> bool {
    v == FRAME_COLOR_SRGB || v == FRAME_COLOR_DISPLAY_P3
}

/// 送显目标（V3-03/3.4）：决定浮点工作图在出帧末端走哪个 SDR 变换。
///
/// 这是**显示环境**的选择，不进成像身份、不进缓存键（design「显示器、画布和输出目标
/// 不进入这些上游键」）；同一份浮点结果可以按目标换帧。线协议用 [`Self::as_wire`]
/// 写进帧元数据，前端据此用匹配色域的画布上下文绘制。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayTarget {
    /// sRGB SDR，也是所有受限/未知环境的回退目标。
    #[default]
    Srgb,
    /// Display P3 广色域 SDR。
    DisplayP3,
}

impl DisplayTarget {
    /// 从线协议字符串解析；未知值安全回退 sRGB（design「绘制目标不确定就切回 sRGB」）。
    #[must_use]
    pub fn from_wire(v: &str) -> Self {
        if v == FRAME_COLOR_DISPLAY_P3 {
            Self::DisplayP3
        } else {
            Self::Srgb
        }
    }

    /// 写进帧元数据的色彩空间标识。
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Srgb => FRAME_COLOR_SRGB,
            Self::DisplayP3 => FRAME_COLOR_DISPLAY_P3,
        }
    }
}

const HEADER_LEN: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameMeta {
    pub version: u8,
    /// 源内容短标识，不含路径。
    pub source_id: String,
    pub view_generation: u64,
    pub viewport: ViewportSignature,
    pub edit_generation: u64,
    pub seq: u64,
    pub plan_id: String,
    /// 物理像素尺寸，不是 CSS 尺寸。
    pub width: u32,
    pub height: u32,
    /// 画布口径只能是 sRGB；不是 sRGB 的帧必须被拒绝。
    pub color_space: String,
    /// 服务状态机是否接纳这帧。false 时前端必须丢弃。
    pub accepted: bool,
    /// 服务侧执行耗时（微秒），供 6.3 分段观测。
    pub render_us: u64,
    /// 本帧所依据的构图：前端据它建立/核验映射，不再自己从角度重算（C06 T07）。
    pub composition: crate::composition::CompositionWire,
    /// FIX08/R03：帧种类（`composite` 或 `c18-tool`）。修边笔迹只接工具帧。
    #[serde(default = "default_frame_kind")]
    pub kind: String,
    /// FIX08/R03：出帧时的激活代次，修边落笔核对同代次。
    #[serde(default)]
    pub activation: u64,
    /// FIX08/R03：出帧所据的确认修订，修边落笔核对同修订。
    #[serde(default)]
    pub revision: u64,
    /// FIX08/R03：本帧是否叠了合成层变换。为真时修边不接源落点。
    #[serde(default)]
    pub has_layer_transform: bool,
    /// V3-03/3.3：显示环境代次。换屏/色域变化推进它，前端据此拒绝旧环境迟到的帧。
    #[serde(default)]
    pub display_generation: u64,
    /// V3-08：本帧工作图的有界直方图统计（辅助数据，与帧同票到达）。
    /// 透明视口无有效样本时 `has_samples` 为 false；统计缺失为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub histogram: Option<lumicraft_core::HistogramStats>,
    /// V4-05：全局曝光等活跃手势候选的意图与已接纳补丁序号；确认帧与普通帧为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture_intent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture_patch_seq: Option<u64>,
}

fn default_frame_kind() -> String {
    FRAME_KIND_COMPOSITE.to_string()
}

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub meta: FrameMeta,
    pub rgba: Vec<u8>,
}

/// 并排比较的单侧帧元数据（C30 D5）：自带比较会话、侧别与已接纳意图，
/// 让前端在 IPC 成功／拒绝／实际绘制前都能复核归属，不依赖即时状态重签。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareFrameMeta {
    pub version: u8,
    pub session_id: u64,
    pub side: usize,
    pub intent: u64,
    pub plan_id: String,
    /// 有效输出区域（物理像素），1:1 对应该侧设备网格。
    pub width: u32,
    pub height: u32,
    pub color_space: String,
    /// V3-03/3.4：显示环境代次。换屏/色域变化推进它，前端据此拒收旧环境迟到的比较帧。
    #[serde(default)]
    pub display_generation: u64,
}

/// 比较帧协议版本。与画布帧分开，旧前端遇到新版本必须拒绝。
pub const COMPARE_FRAME_VERSION: u8 = 1;

/// 编码一帧并排比较帧：与画布帧同布局（4B LE 长度 + JSON + RGBA8），但元数据带
/// 会话／侧别／意图；不逐帧编码或解码 PNG（V2 §3.1）。
///
/// # Errors
///
/// 尺寸为 0、字节数不符或元数据过大。
pub fn encode_compare(meta: &CompareFrameMeta, rgba: &[u8]) -> Result<Vec<u8>, ServiceError> {
    let expected = usize::try_from(u64::from(meta.width) * u64::from(meta.height) * 4)
        .map_err(|_| ServiceError::Fault("frame_size_overflow"))?;
    if meta.width == 0 || meta.height == 0 || rgba.len() != expected {
        return Err(ServiceError::Fault("frame_length"));
    }
    let meta_bytes = serde_json::to_vec(meta).map_err(|_| ServiceError::Fault("frame_meta"))?;
    if meta_bytes.is_empty() || meta_bytes.len() > MAX_META_BYTES {
        return Err(ServiceError::Fault("frame_meta_size"));
    }
    let meta_len =
        u32::try_from(meta_bytes.len()).map_err(|_| ServiceError::Fault("frame_meta_size"))?;
    let mut out = Vec::with_capacity(HEADER_LEN + meta_bytes.len() + rgba.len());
    out.extend_from_slice(&meta_len.to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    out.extend_from_slice(rgba);
    Ok(out)
}

/// 解码并校验并排比较帧的协议层；归属是否可上画布由前端按会话／侧别／意图判定。
///
/// # Errors
///
/// 头部截断、元数据越界、JSON 损坏或版本／尺寸／长度不符。
pub fn decode_compare(bytes: &[u8]) -> Result<(CompareFrameMeta, &[u8]), ServiceError> {
    if bytes.len() < HEADER_LEN {
        return Err(ServiceError::Fault("frame_truncated_header"));
    }
    let meta_len = u32::from_le_bytes(
        bytes[..HEADER_LEN]
            .try_into()
            .map_err(|_| ServiceError::Fault("frame_truncated_header"))?,
    ) as usize;
    if meta_len == 0 || meta_len > MAX_META_BYTES {
        return Err(ServiceError::Fault("frame_meta_size"));
    }
    let meta_end = HEADER_LEN
        .checked_add(meta_len)
        .ok_or(ServiceError::Fault("frame_meta_size"))?;
    let meta_bytes = bytes
        .get(HEADER_LEN..meta_end)
        .ok_or(ServiceError::Fault("frame_truncated_meta"))?;
    let meta: CompareFrameMeta =
        serde_json::from_slice(meta_bytes).map_err(|_| ServiceError::Fault("frame_meta_json"))?;
    if meta.version != COMPARE_FRAME_VERSION {
        return Err(ServiceError::Fault("frame_version"));
    }
    if !is_known_frame_color_space(&meta.color_space) || meta.width == 0 || meta.height == 0 {
        return Err(ServiceError::Fault("frame_invalid"));
    }
    let expected = usize::try_from(u64::from(meta.width) * u64::from(meta.height) * 4)
        .map_err(|_| ServiceError::Fault("frame_size_overflow"))?;
    let rgba = bytes
        .get(meta_end..)
        .filter(|p| p.len() == expected)
        .ok_or(ServiceError::Fault("frame_pixel_length"))?;
    Ok((meta, rgba))
}

/// 编码一帧。像素必须是服务给出的紧凑 RGBA8；长度不符即失败，不补零、不截断。
///
/// # Errors
///
/// 尺寸为 0、字节数不符、元数据过大或序列化失败。
pub fn encode(meta: &FrameMeta, rgba: &[u8]) -> Result<Vec<u8>, ServiceError> {
    let expected = usize::try_from(u64::from(meta.width) * u64::from(meta.height) * 4)
        .map_err(|_| ServiceError::Fault("frame_size_overflow"))?;
    if meta.width == 0 || meta.height == 0 || rgba.len() != expected {
        return Err(ServiceError::Fault("frame_length"));
    }
    let meta_bytes = serde_json::to_vec(meta).map_err(|_| ServiceError::Fault("frame_meta"))?;
    if meta_bytes.is_empty() || meta_bytes.len() > MAX_META_BYTES {
        return Err(ServiceError::Fault("frame_meta_size"));
    }
    let mut out = Vec::with_capacity(HEADER_LEN + meta_bytes.len() + rgba.len());
    let meta_len =
        u32::try_from(meta_bytes.len()).map_err(|_| ServiceError::Fault("frame_meta_size"))?;
    out.extend_from_slice(&meta_len.to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    out.extend_from_slice(rgba);
    Ok(out)
}

/// 交给 Tauri 前的可计量封包：字节与本帧的 `IpcCopy` 租约同生共死。
#[derive(Debug)]
pub struct FramePacket {
    pub bytes: Vec<u8>,
    /// 只随包持有，不对外暴露；最后一个持有者释放时归还 `IpcCopy`。
    /// `into_parts` 把它转入待确认表，延续到前端收包 ack（C31/T08）。
    lease: BudgetLease,
}

impl FramePacket {
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// 拆出字节与其 `IpcCopy` 租约（C31/T08）。
    ///
    /// 桌面桥在把字节交给前端**之前**把租约登记到待确认表，拿到 token；前端
    /// 原始 invoke Promise 收全包后按 token 归还。这样租约活到可观察的消费边界，
    /// 不把 `Response::new` 或命令返回当作已释放（D3/R02）。帧格式不变。
    #[must_use]
    pub fn into_parts(self) -> (Vec<u8>, BudgetLease) {
        (self.bytes, self.lease)
    }
}

/// [`encode`] 的记账版：先按实际封包长度申请 `IpcCopy`，再分配字节。
///
/// # Errors
///
/// 与 [`encode`] 相同，外加 IPC 预算拒绝。
pub fn encode_leased(
    meta: &FrameMeta,
    rgba: &[u8],
    budget: &ResourceBudget,
) -> Result<FramePacket, ServiceError> {
    let expected = usize::try_from(u64::from(meta.width) * u64::from(meta.height) * 4)
        .map_err(|_| ServiceError::Fault("frame_size_overflow"))?;
    if meta.width == 0 || meta.height == 0 || rgba.len() != expected {
        return Err(ServiceError::Fault("frame_length"));
    }
    let meta_bytes = serde_json::to_vec(meta).map_err(|_| ServiceError::Fault("frame_meta"))?;
    if meta_bytes.is_empty() || meta_bytes.len() > MAX_META_BYTES {
        return Err(ServiceError::Fault("frame_meta_size"));
    }
    let meta_len =
        u32::try_from(meta_bytes.len()).map_err(|_| ServiceError::Fault("frame_meta_size"))?;
    let total = HEADER_LEN + meta_bytes.len() + rgba.len();
    let lease = budget.try_acquire(
        BudgetKind::IpcCopy,
        u64::try_from(total).unwrap_or(u64::MAX),
    )?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&meta_len.to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    out.extend_from_slice(rgba);
    Ok(FramePacket { bytes: out, lease })
}

/// 元数据-only 帧封包（原生 GPU 直出模式：像素不经 IPC，仅传帧身份与构图/直方图元数据）。
///
/// # Errors
///
/// 元数据编码失败、尺寸非法或 IPC 预算拒绝。
pub fn encode_leased_meta(
    meta: &FrameMeta,
    budget: &ResourceBudget,
) -> Result<FramePacket, ServiceError> {
    if meta.width == 0 || meta.height == 0 {
        return Err(ServiceError::Fault("frame_dimension"));
    }
    let meta_bytes = serde_json::to_vec(meta).map_err(|_| ServiceError::Fault("frame_meta"))?;
    if meta_bytes.is_empty() || meta_bytes.len() > MAX_META_BYTES {
        return Err(ServiceError::Fault("frame_meta_size"));
    }
    let meta_len =
        u32::try_from(meta_bytes.len()).map_err(|_| ServiceError::Fault("frame_meta_size"))?;
    let total = HEADER_LEN + meta_bytes.len();
    let lease = budget.try_acquire(
        BudgetKind::IpcCopy,
        u64::try_from(total).unwrap_or(u64::MAX),
    )?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&meta_len.to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    Ok(FramePacket { bytes: out, lease })
}

/// 解码并校验一帧。**只做协议校验**，帧是否上画布还要由视图代次与序号判定。
///
/// # Errors
///
/// 头部截断、元数据长度越界、JSON 损坏、版本／色彩空间不符、像素长度与尺寸不一致。
pub fn decode(bytes: &[u8]) -> Result<DecodedFrame, ServiceError> {
    if bytes.len() < HEADER_LEN {
        return Err(ServiceError::Fault("frame_truncated_header"));
    }
    let meta_len = u32::from_le_bytes(
        bytes[..HEADER_LEN]
            .try_into()
            .map_err(|_| ServiceError::Fault("frame_truncated_header"))?,
    ) as usize;
    if meta_len == 0 || meta_len > MAX_META_BYTES {
        return Err(ServiceError::Fault("frame_meta_size"));
    }
    let meta_end = HEADER_LEN
        .checked_add(meta_len)
        .ok_or(ServiceError::Fault("frame_meta_size"))?;
    let meta_bytes = bytes
        .get(HEADER_LEN..meta_end)
        .ok_or(ServiceError::Fault("frame_truncated_meta"))?;
    let meta: FrameMeta =
        serde_json::from_slice(meta_bytes).map_err(|_| ServiceError::Fault("frame_meta_json"))?;
    if meta.version != FRAME_VERSION {
        return Err(ServiceError::Fault("frame_version"));
    }
    if !is_known_frame_color_space(&meta.color_space) {
        return Err(ServiceError::Fault("frame_color_space"));
    }
    if meta.width == 0 || meta.height == 0 {
        return Err(ServiceError::Fault("frame_dimension"));
    }
    let expected = usize::try_from(u64::from(meta.width) * u64::from(meta.height) * 4)
        .map_err(|_| ServiceError::Fault("frame_size_overflow"))?;
    let rgba = bytes
        .get(meta_end..)
        .filter(|p| p.len() == expected)
        .ok_or(ServiceError::Fault("frame_pixel_length"))?;
    Ok(DecodedFrame {
        meta,
        rgba: rgba.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn meta() -> FrameMeta {
        FrameMeta {
            version: FRAME_VERSION,
            source_id: "sha256:abc#png".to_string(),
            view_generation: 2,
            viewport: ViewportSignature {
                width: 640,
                height: 480,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            edit_generation: 3,
            seq: 9,
            plan_id: "plan-9".to_string(),
            width: 2,
            height: 2,
            color_space: "srgb".to_string(),
            accepted: true,
            render_us: 1234,
            composition: crate::composition::CompositionWire::neutral((2, 2), 3),
            kind: FRAME_KIND_COMPOSITE.to_string(),
            activation: 1,
            revision: 3,
            has_layer_transform: false,
            display_generation: 0,
            histogram: None,
            gesture_intent: None,
            gesture_patch_seq: None,
        }
    }

    #[test]
    fn roundtrip_preserves_header_pixels_and_metadata() {
        let frame = encode(&meta(), &[7; 16]).unwrap();
        assert_eq!(
            u32::from_le_bytes(frame[..4].try_into().unwrap()) as usize,
            frame.len() - 4 - 16
        );
        let decoded = decode(&frame).unwrap();
        assert_eq!(decoded.meta, meta());
        assert_eq!(decoded.rgba, vec![7; 16]);
    }

    #[test]
    fn r03_tool_frame_identity_roundtrips() {
        // FIX08/R03：工具帧的四项身份随帧往返，供修边落笔逐项核对。
        let mut tool = meta();
        tool.kind = FRAME_KIND_C18_TOOL.to_string();
        tool.activation = 7;
        tool.revision = 12;
        tool.has_layer_transform = false;
        let decoded = decode(&encode(&tool, &[3; 16]).unwrap()).unwrap();
        assert_eq!(decoded.meta.kind, FRAME_KIND_C18_TOOL);
        assert_eq!(decoded.meta.activation, 7);
        assert_eq!(decoded.meta.revision, 12);
        assert!(!decoded.meta.has_layer_transform);

        let mut composite = meta();
        composite.has_layer_transform = true;
        let decoded = decode(&encode(&composite, &[3; 16]).unwrap()).unwrap();
        assert_eq!(decoded.meta.kind, FRAME_KIND_COMPOSITE);
        assert!(decoded.meta.has_layer_transform);
    }

    #[test]
    fn v308_histogram_roundtrips_and_old_frame_version_is_rejected() {
        // 直方图随帧同票到达；v3 前端读不到 histogram 字段，必须拒收（bump 到 v4）。
        assert_eq!(FRAME_VERSION, 4);
        let mut with_hist = meta();
        let mut luma = lumicraft_core::ChannelStats::default();
        luma.bins[118] = 2.0;
        let stats = lumicraft_core::HistogramStats {
            sample_weight: 3.0,
            luma,
            clipped_white: 1.0,
            sampled: 3,
            ..lumicraft_core::HistogramStats::default()
        };
        with_hist.histogram = Some(stats.clone());
        let decoded = decode(&encode(&with_hist, &[3; 16]).unwrap()).unwrap();
        assert_eq!(decoded.meta.histogram, Some(stats));

        // 手写 v3 版本帧：降级必须被拒。
        let mut old = with_hist;
        old.version = 3;
        assert!(decode(&encode(&old, &[3; 16]).unwrap()).is_err());
    }

    #[test]
    fn r03_legacy_v2_frame_is_rejected() {
        // bump 到 v3 后旧 v2 帧必须被拒，前端也不得"尽力显示"。
        let mut old = meta();
        old.version = 2;
        let encoded = encode(&old, &[0; 16]).unwrap();
        assert_eq!(
            decode(&encoded).unwrap_err(),
            ServiceError::Fault("frame_version")
        );
    }

    #[test]
    fn v303_display_p3_frame_roundtrips_with_display_generation() {
        let mut p3 = meta();
        p3.color_space = FRAME_COLOR_DISPLAY_P3.to_string();
        p3.display_generation = 7;
        let decoded = decode(&encode(&p3, &[5; 16]).unwrap()).unwrap();
        assert_eq!(decoded.meta.color_space, FRAME_COLOR_DISPLAY_P3);
        assert_eq!(decoded.meta.display_generation, 7);
        assert!(is_known_frame_color_space(FRAME_COLOR_SRGB));
        assert!(is_known_frame_color_space(FRAME_COLOR_DISPLAY_P3));
        assert!(!is_known_frame_color_space("adobergb"));
    }

    #[test]
    fn v303_display_target_wire_roundtrip_and_unknown_falls_back_to_srgb() {
        assert_eq!(DisplayTarget::Srgb.as_wire(), FRAME_COLOR_SRGB);
        assert_eq!(DisplayTarget::DisplayP3.as_wire(), FRAME_COLOR_DISPLAY_P3);
        assert_eq!(
            DisplayTarget::from_wire(FRAME_COLOR_DISPLAY_P3),
            DisplayTarget::DisplayP3
        );
        assert_eq!(
            DisplayTarget::from_wire(FRAME_COLOR_SRGB),
            DisplayTarget::Srgb
        );
        // 未知/空串都安全回退 sRGB（design「绘制目标不确定就切回 sRGB」）。
        assert_eq!(DisplayTarget::from_wire("adobergb"), DisplayTarget::Srgb);
        assert_eq!(DisplayTarget::from_wire(""), DisplayTarget::Srgb);
    }

    #[test]
    fn rejects_truncation_wrong_length_and_wrong_colorspace() {
        let frame = encode(&meta(), &[0; 16]).unwrap();
        for bad in [&frame[..2], &frame[..frame.len() - 1], &[0u8; 4]] {
            assert!(decode(bad).is_err());
        }
        let mut wrong = meta();
        wrong.color_space = "adobergb".to_string(); // 未知目标必须拒绝
        let encoded = encode(&wrong, &[0; 16]).unwrap();
        assert_eq!(
            decode(&encoded).unwrap_err(),
            ServiceError::Fault("frame_color_space")
        );
        let mut wrong = meta();
        wrong.version += 1;
        let encoded = encode(&wrong, &[0; 16]).unwrap();
        assert_eq!(
            decode(&encoded).unwrap_err(),
            ServiceError::Fault("frame_version")
        );
    }

    #[test]
    fn encoder_refuses_pixel_length_mismatch() {
        assert_eq!(
            encode(&meta(), &[0; 15]).unwrap_err(),
            ServiceError::Fault("frame_length")
        );
    }

    fn compare_meta() -> CompareFrameMeta {
        CompareFrameMeta {
            version: COMPARE_FRAME_VERSION,
            session_id: 42,
            side: 1,
            intent: 7,
            plan_id: "plan-compare".to_string(),
            width: 2,
            height: 2,
            color_space: "srgb".to_string(),
            display_generation: 0,
        }
    }

    #[test]
    fn compare_frame_roundtrip_carries_session_side_and_intent() {
        let frame = encode_compare(&compare_meta(), &[9; 16]).unwrap();
        let (meta, rgba) = decode_compare(&frame).unwrap();
        assert_eq!(meta, compare_meta());
        assert_eq!(rgba, &[9; 16]);
        // 归属字段可用于前端逐项复核：任意一项不同即视为旧帧／串侧帧。
        let mut other = compare_meta();
        other.intent = 8;
        assert_ne!(other, meta);
        other = compare_meta();
        other.side = 0;
        assert_ne!(other, meta);
    }

    #[test]
    fn compare_frame_rejects_truncation_version_and_wrong_length() {
        let frame = encode_compare(&compare_meta(), &[0; 16]).unwrap();
        assert!(decode_compare(&frame[..2]).is_err());
        assert!(decode_compare(&frame[..frame.len() - 1]).is_err());
        let mut wrong = compare_meta();
        wrong.version += 1;
        let encoded = encode_compare(&wrong, &[0; 16]).unwrap();
        assert_eq!(
            decode_compare(&encoded).unwrap_err(),
            ServiceError::Fault("frame_version")
        );
        assert_eq!(
            encode_compare(&compare_meta(), &[0; 15]).unwrap_err(),
            ServiceError::Fault("frame_length")
        );
    }
}
