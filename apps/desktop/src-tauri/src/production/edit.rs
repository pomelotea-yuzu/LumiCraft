// FIX04 D3 · 参数、手势与撤销命令：补丁 wire 与翻译器随组。
use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamReq {
    pub exposure: f32,
    pub temperature: f32,
    pub tint: f32,
    #[serde(default)]
    pub activation: Option<u64>,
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
    /// V3-07 `kind = "frameExtras"`：构图扩展段整体替换；缺省且 clear=true 表示移除。
    #[serde(default)]
    pub frame_extras: Option<FrameExtrasWireReq>,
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
    /// `liquify`：起笔时的槽长及在 W 网格上的当前整笔目标。
    #[serde(default)]
    pub liquify: Option<lumicraft_core::LiquifyStroke>,
    #[serde(default)]
    pub stroke_index: Option<usize>,
    /// `kind = "inputProfile"`：`srgb`／`p3`，缺省或 `auto` 表示恢复自动（V3-03/3.2）。
    #[serde(default)]
    pub profile: Option<String>,
    /// V3-08 `kind = "lightColor"`：光色段整体替换（snake_case JSON，前端按 Rust 字段构造）。
    /// 缺省且 clear=true 表示移除段。
    #[serde(default)]
    pub light_color: Option<serde_json::Value>,
    /// V3-11 `kind = "manualMasks"`：命名蒙版段整体替换（ManualMaskSegment 的 JSON 文本）。
    /// 缺省且 clear=true 表示移除段；坏 JSON 明确拒绝。
    #[serde(default)]
    pub segment_json: Option<String>,
    /// V3-19 `kind = "hdr"`：HDR 高光意图（百分之一 EV 整数 + 开关）。
    /// 不传解释/版本/受阻状态——由服务层从冻结段继承。
    #[serde(default)]
    pub highlight_ev: Option<i32>,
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
    Person {
        object_id: String,
        strokes: Vec<BrushStrokeWire>,
    },
    Auto {
        auto_kind: lumicraft_core::AutoRegionKind,
        object_id: String,
        inverted: bool,
        strokes: Vec<AutoStrokeWire>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoStrokeWire {
    pub stroke: BrushStrokeWire,
    pub inverted: bool,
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
            Self::Person { object_id, strokes } => RegionGeometry::Person {
                object_id,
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
            Self::Auto {
                auto_kind,
                object_id,
                inverted,
                strokes,
            } => RegionGeometry::Auto {
                auto_kind,
                object_id,
                inverted,
                strokes: strokes
                    .into_iter()
                    .map(|entry| lumicraft_core::AutoStroke {
                        inverted: entry.inverted,
                        stroke: BrushStroke {
                            erase: entry.stroke.erase,
                            radius: entry.stroke.radius,
                            feather: entry.stroke.feather,
                            paths: entry
                                .stroke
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
                        },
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

/// V3-07 构图扩展段的线上形态；整数千分刻度，缺字段取中性值。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameExtrasWireReq {
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub perspective_p_milli: i32,
    #[serde(default)]
    pub perspective_q_milli: i32,
    #[serde(default = "default_thousand")]
    pub aspect_milli: u32,
    #[serde(default = "default_thousand")]
    pub zoom_milli: u32,
    #[serde(default)]
    pub offset_x_milli: i32,
    #[serde(default)]
    pub offset_y_milli: i32,
    #[serde(default)]
    pub blank: Option<String>,
}

fn default_thousand() -> u32 {
    1000
}

impl FrameExtrasWireReq {
    pub(super) fn into_core(self) -> Result<lumicraft_core::FrameExtras, String> {
        let blank = match self.blank.as_deref() {
            None | Some("crop") => lumicraft_core::BlankPolicy::CropBlank,
            Some("keep") => lumicraft_core::BlankPolicy::KeepBlank,
            _ => return Err("frameExtras blank must be crop or keep".to_string()),
        };
        Ok(lumicraft_core::FrameExtras {
            version: self
                .version
                .unwrap_or(lumicraft_core::FRAME_EXTRAS_SEGMENT_VERSION),
            flip_h: self.flip_h,
            flip_v: self.flip_v,
            perspective_p_milli: self.perspective_p_milli,
            perspective_q_milli: self.perspective_q_milli,
            aspect_milli: self.aspect_milli,
            zoom_milli: self.zoom_milli,
            offset_x_milli: self.offset_x_milli,
            offset_y_milli: self.offset_y_milli,
            blank,
        })
    }
}

/// 一条点曲线的线上形态：控制点按 x 递增，刻度 0…4096。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurveWire {
    /// V4-08/3.5：可选插值模式；缺省与 "linear" 保持旧折线，"smooth" 为保形平滑。
    #[serde(default)]
    pub interpolation: Option<String>,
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

/// 线上补丁 → 服务补丁。非法形状在这里就拒，不进账本。
pub(super) fn to_patch(req: PatchReq) -> Result<EditPatch, &'static str> {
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
            let interpolation = match req
                .curve
                .as_ref()
                .and_then(|curve| curve.interpolation.as_deref())
            {
                None | Some("linear") => lumicraft_core::CurveInterpolation::Linear,
                Some("smooth") => lumicraft_core::CurveInterpolation::Smooth,
                Some(_) => return Err("curve interpolation unknown"),
            };
            EditPatch::Curve {
                channel,
                curve: req.curve.map(|curve| lumicraft_core::ToneCurve {
                    interpolation,
                    points: curve.points,
                }),
            }
        }
        "lightColor" => {
            // V3-08：整段替换。前端传 snake_case JSON，直接反序列化成 core 段；
            // 版本与值域由 EditPatch::LightColor 落地前严格校验。
            if clear {
                EditPatch::LightColor(None)
            } else {
                let value = req.light_color.ok_or("lightColor patch needs lightColor")?;
                let segment: lumicraft_core::LightColorSegment =
                    serde_json::from_value(value).map_err(|_| "lightColor patch malformed")?;
                EditPatch::LightColor(Some(segment))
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
        "frameExtras" => {
            // V3-07：clear 或空段 → 移除，回到旧构图路径；否则整段替换。
            let extras = if clear {
                None
            } else {
                let wire = req.frame_extras.ok_or("frameExtras patch needs a value")?;
                Some(wire.into_core().map_err(|_| "frameExtras out of range")?)
            };
            EditPatch::FrameExtras(extras)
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
        "liquify" => EditPatch::Liquify {
            index: req.stroke_index.ok_or("liquify patch needs strokeIndex")?,
            stroke: req.liquify.ok_or("liquify patch needs liquify")?,
        },
        "repairRemove" => {
            let id = req.id.ok_or("repairRemove patch needs id")?;
            EditPatch::RepairRemove { id }
        }
        "inputProfile" => {
            // 缺省 / "auto" / clear → 恢复自动；"srgb" / "p3" → 明确指定（V3-03/3.2）。
            let profile = if clear {
                None
            } else {
                match req.profile.as_deref().unwrap_or("auto") {
                    "auto" => None,
                    "srgb" => Some(lumicraft_core::InputProfile::Srgb),
                    "p3" => Some(lumicraft_core::InputProfile::DisplayP3),
                    _ => return Err("unknown_input_profile"),
                }
            };
            EditPatch::InputProfile(profile)
        }
        "lutStack" => {
            // V4-13：LUT 栈整段替换（clear/缺省 → 移除）；严格校验由账本应用时完成。
            let segment = if clear {
                None
            } else {
                let text = req.segment_json.ok_or("lutStack patch needs segmentJson")?;
                Some(
                    serde_json::from_str::<lumicraft_core::LutStackSegment>(&text)
                        .map_err(|_| "lutStack bad segment")?,
                )
            };
            EditPatch::LutStack(segment)
        }
        "manualMasks" => {
            // V3-11：命名蒙版段整体替换；clear/缺省 → 移除整段。严格校验在账本应用时做。
            let segment = if clear {
                None
            } else {
                let text = req
                    .segment_json
                    .ok_or("manualMasks patch needs segmentJson")?;
                Some(
                    serde_json::from_str::<lumicraft_core::ManualMaskSegment>(&text)
                        .map_err(|_| "manualMasks bad segment")?,
                )
            };
            EditPatch::ManualMasks(segment)
        }
        "refine" => {
            let segment = if clear {
                None
            } else {
                let text = req.segment_json.ok_or("refine patch needs segmentJson")?;
                Some(serde_json::from_str(&text).map_err(|_| "refine bad segment")?)
            };
            EditPatch::Refine(segment)
        }
        "portrait" => {
            // V4-17/14：逐人精修段整段替换；clear/缺省 → 移除整段。严格校验在账本应用时做。
            let segment = if clear {
                None
            } else {
                let text = req.segment_json.ok_or("portrait patch needs segmentJson")?;
                Some(serde_json::from_str(&text).map_err(|_| "portrait bad segment")?)
            };
            EditPatch::Portrait(segment)
        }
        "skin" => {
            // V4-17/15：旧单槽肤质显式切换的草稿预览只支持撤下旧槽；新条目随 portrait 补丁写入。
            if !clear {
                return Err("skin patch supports clear only");
            }
            EditPatch::Skin(None)
        }
        "creativeStyle" => {
            // V3-20：创意风格段整体替换；clear/缺省 → 移除整段。严格校验在账本应用时做。
            let segment = if clear {
                None
            } else {
                let text = req
                    .segment_json
                    .ok_or("creativeStyle patch needs segmentJson")?;
                Some(Box::new(
                    serde_json::from_str::<lumicraft_core::CreativeStyleSegment>(&text)
                        .map_err(|_| "creativeStyle bad segment")?,
                ))
            };
            EditPatch::CreativeStyle(segment)
        }
        "photoBlur" => {
            // V4-15/9：景深与动态模糊段整体替换；clear/缺省 → 移除整段。严格校验在账本应用时做。
            let segment = if clear {
                None
            } else {
                let text = req
                    .segment_json
                    .ok_or("photoBlur patch needs segmentJson")?;
                Some(Box::new(
                    serde_json::from_str::<lumicraft_core::PhotoBlurSegment>(&text)
                        .map_err(|_| "photoBlur bad segment")?,
                ))
            };
            EditPatch::PhotoBlur(segment)
        }
        "hdr" => {
            // V3-19：只接受高光意图；冻结的输入解释由服务层从已确认段继承。
            if clear {
                return Err("hdr patch cannot clear frozen interpretation");
            }
            EditPatch::Hdr(lumicraft_core::HdrPatchParts {
                highlight_ev: req.highlight_ev,
                enabled: req.enabled,
            })
        }
        "sampledRepairs" => {
            // V3-12：取样修复段整体替换；clear/缺省 → 移除整段。严格校验在账本应用时做。
            let segment = if clear {
                None
            } else {
                let text = req
                    .segment_json
                    .ok_or("sampledRepairs patch needs segmentJson")?;
                Some(
                    serde_json::from_str::<lumicraft_core::SampledRepairSegment>(&text)
                        .map_err(|_| "sampledRepairs bad segment")?,
                )
            };
            EditPatch::SampledRepairs(segment)
        }
        _ => return Err("unknown_patch_kind"),
    })
}

/// V3-04：RAW 显影覆盖的 wire 形态。每项 `null` = 继承本版初值；
/// 显式值（含 0/false）= 用户覆盖。语义是"本次要设置的完整覆盖状态"，幂等。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDevelopReq {
    #[serde(default)]
    pub highlight_recovery: Option<bool>,
    #[serde(default)]
    pub luminance_denoise: Option<u8>,
    #[serde(default)]
    pub color_denoise: Option<u8>,
    #[serde(default)]
    pub sharpen: Option<u8>,
    #[serde(default)]
    pub distortion_correction: Option<bool>,
    #[serde(default)]
    pub lateral_ca: Option<bool>,
    #[serde(default)]
    pub vignette: Option<u8>,
    #[serde(default)]
    pub defringe: Option<u8>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V3-04：写 RAW 显影覆盖（基础恢复/降噪/锐化 + 镜头/暗角/紫边）。
/// 逐片初值由服务从解码器回读锁定，这里只传用户覆盖意图；走同一套草稿/确认/撤销。
#[tauri::command]
pub fn prod_set_raw_develop(
    state: State<'_, ProdState>,
    req: RawDevelopReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let overrides = lumicraft_core::RawOverrides {
        highlight_recovery: req.highlight_recovery,
        luminance_denoise: req.luminance_denoise,
        color_denoise: req.color_denoise,
        sharpen: req.sharpen,
    };
    let lens = lumicraft_core::LensManuals {
        distortion_correction: req.distortion_correction,
        lateral_ca: req.lateral_ca,
        vignette: req.vignette,
        defringe: req.defringe,
    };
    state
        .service
        .set_raw_develop(overrides, lens)
        .map_err(|e| state.fail(e))?;
    // 一次控件变更确认一步：写草稿后立即提交，返回修订与文档供前端回填。
    // 同值提交由账本归一丢弃，不产生新修订。
    let snapshot = state.service.commit().map_err(|e| state.fail(e))?;
    let document = state.service.document();
    Ok(json!({
        "draft": "raw_develop",
        "revision": snapshot.revision,
        "imagingId": snapshot.imaging_id(),
        "renderGeneration": state.service.render_generation(),
        "document": document.as_ref().map(document_json),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDevelopGestureDraftReq {
    pub token: GestureToken,
    pub req: RawDevelopReq,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawDevelopGestureTokenReq {
    pub token: GestureToken,
}

/// V4-5.5/3.2：RAW 显影滑杆手势登记（拖动中草稿 → 松手一次确认）。
#[tauri::command]
pub fn prod_raw_develop_gesture_begin(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let token = state.service.begin_gesture().map_err(|e| state.fail(e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[tauri::command]
pub fn prod_raw_develop_gesture_draft(
    state: State<'_, ProdState>,
    req: RawDevelopGestureDraftReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.req.activation)
        .map_err(|e| state.fail(e))?;
    let overrides = lumicraft_core::RawOverrides {
        highlight_recovery: req.req.highlight_recovery,
        luminance_denoise: req.req.luminance_denoise,
        color_denoise: req.req.color_denoise,
        sharpen: req.req.sharpen,
    };
    let lens = lumicraft_core::LensManuals {
        distortion_correction: req.req.distortion_correction,
        lateral_ca: req.req.lateral_ca,
        vignette: req.req.vignette,
        defringe: req.req.defringe,
    };
    state
        .service
        .draft_raw_develop(req.token, overrides, lens)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "raw_develop" }))
}

#[tauri::command]
pub fn prod_raw_develop_gesture_commit(
    state: State<'_, ProdState>,
    req: RawDevelopGestureTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .draft_commit(req.token)
        .map_err(|e| state.fail(e))?;
    let snapshot = state
        .service
        .committed()
        .ok_or_else(|| state.fail(ServiceError::NotCommitted))?;
    let document = state.service.document();
    Ok(json!({
        "draft": "raw_develop",
        "changed": outcome.changed(),
        "revision": snapshot.revision,
        "imagingId": snapshot.imaging_id(),
        "renderGeneration": state.service.render_generation(),
        "document": document.as_ref().map(document_json),
    }))
}

#[tauri::command]
pub fn prod_raw_develop_gesture_cancel(
    state: State<'_, ProdState>,
    req: RawDevelopGestureTokenReq,
) -> Result<serde_json::Value, String> {
    let restored = state
        .service
        .draft_cancel(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "document": document_json(&restored) }))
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

/// V3-11：设置命名蒙版段。`segmentJson` 是 ManualMaskSegment 的 JSON；
/// 传 `null` 或空串表示移除整段。段由「局部」面板构造，命名/启停/删除/复制同走此入口。
#[tauri::command]
pub fn prod_set_manual_masks(
    state: State<'_, ProdState>,
    segment_json: Option<String>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let segment = match segment_json.as_deref() {
        None | Some("") | Some("null") => None,
        Some(text) => Some(
            serde_json::from_str::<lumicraft_core::ManualMaskSegment>(text)
                .map_err(|e| format!("manual_mask.json: {e}"))?,
        ),
    };
    state
        .service
        .set_manual_masks(segment)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "manual_masks" }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnbindLutsForMaskReq {
    #[serde(default)]
    pub segment_json: Option<String>,
    pub mask_id: u32,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-13：删除蒙版时原子移除引用该蒙版的 LUT 条目（同一草稿批，一次撤销恢复）。
#[tauri::command]
pub fn prod_unbind_luts_for_mask(
    state: State<'_, ProdState>,
    req: UnbindLutsForMaskReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let segment = match req.segment_json.as_deref() {
        None | Some("") | Some("null") => None,
        Some(text) => Some(
            serde_json::from_str::<lumicraft_core::ManualMaskSegment>(text)
                .map_err(|e| format!("manual_mask.json: {e}"))?,
        ),
    };
    state
        .service
        .set_manual_masks_and_unbind_luts(segment, req.mask_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "manual_masks" }))
}

/// V3-11：从显影底图按规则生成颜色／亮度范围候选。只读，不写编辑、不进存档。
/// V4-16：候选绑定请求代次、激活、确认基线、目标蒙版／组成区与取样点。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeCandidateReq {
    pub rule_json: String,
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub mask_id: u32,
    #[serde(default)]
    pub component_id: Option<u32>,
    #[serde(default)]
    pub sample: Option<[f32; 2]>,
}

#[tauri::command]
pub async fn prod_request_range_candidate(
    state: State<'_, ProdState>,
    req: RangeCandidateReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let rule =
        serde_json::from_str::<lumicraft_service::manual_mask_range::RangeRuleWire>(&req.rule_json)
            .map_err(|e| format!("range.rule: {e}"))?;
    let request = lumicraft_service::manual_mask_range::RangeCandidateRequest {
        request_id: req.request_id,
        activation: req.activation,
        revision: req.revision,
        mask_id: req.mask_id,
        component_id: req.component_id,
        rule,
        sample: req.sample,
    };
    // V4-16/13：范围生成放到后台线程，指针与笔迹不被重成像阻塞；取消/新请求可中止并归还租约。
    let service = std::sync::Arc::clone(&state.service);
    let joined =
        tauri::async_runtime::spawn_blocking(move || service.request_range_candidate(request))
            .await
            .map_err(|e| format!("range.join: {e}"))?;
    let wire = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| format!("range.wire: {e}"))
}

/// V4-16：从生成覆盖的同一份显影底图读真实点的线性工作 RGB（颜色范围取样）。
#[tauri::command]
pub async fn prod_sample_range_color(
    state: State<'_, ProdState>,
    x: u32,
    y: u32,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let service = std::sync::Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.sample_range_color_at(x, y))
        .await
        .map_err(|e| format!("range.sample.join: {e}"))?;
    let sample = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(sample).map_err(|e| format!("range.sample: {e}"))
}

/// V4-16：取消指定请求代次或当前激活代的范围候选。
#[tauri::command]
pub fn prod_cancel_range_candidate(
    state: State<'_, ProdState>,
    request_id: Option<String>,
    activation: Option<u64>,
) -> Result<bool, String> {
    state
        .service
        .cancel_range_candidate(request_id.as_deref(), activation)
        .map_err(|e| state.fail(e))
}

/// V4-16：采用当前范围候选：同一事务写入范围对象、新修订与历史。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeConfirmReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub mask_id: u32,
    #[serde(default)]
    pub component_id: Option<u32>,
    /// FIX10：固定工作区、照片、版本、激活、基线与意图；缺省兼容旧调用。
    #[serde(default)]
    pub confirm: Option<lumicraft_service::ConfirmContext>,
}

#[tauri::command]
pub async fn prod_confirm_range_candidate(
    state: State<'_, ProdState>,
    req: RangeConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let request = lumicraft_service::manual_mask_range::RangeConfirmRequest {
        request_id: req.request_id,
        activation: req.activation,
        revision: req.revision,
        mask_id: req.mask_id,
        component_id: req.component_id,
    };
    let confirm = req.confirm;
    let service = std::sync::Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || match confirm {
        Some(confirm) => service.confirm_range_candidate_checked(request, &confirm),
        None => service.confirm_range_candidate(request),
    })
    .await
    .map_err(|e| format!("range.confirm.join: {e}"))?;
    let wire = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| format!("range.confirm: {e}"))
}

/// V4-16：按原请求身份查询采用结算（确认回执丢失时核对）。
#[tauri::command]
pub fn prod_query_range_adopt(
    state: State<'_, ProdState>,
    request_id: String,
    activation: Option<u64>,
) -> Result<Option<serde_json::Value>, String> {
    let settled = state.service.query_range_adopt(&request_id, activation);
    settled
        .map(|wire| serde_json::to_value(wire).map_err(|e| format!("range.adopt: {e}")))
        .transpose()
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
    /// FIX10：完整确认上下文；缺省兼容旧调用。
    #[serde(default)]
    pub confirm: Option<lumicraft_service::ConfirmContext>,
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
    let start = state.service.observe_log().start_work();
    let token = state
        .service
        .begin_gesture_intent(req.intent)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .observe_log()
        .finish_work("gesture.begin", start, || {
            json!({
                "activation": req.activation, "intent": req.intent,
                "sourceId": state.service.open_info().map(|i| i.source_id),
            })
        });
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
        if req.seq == 1 {
            let _ = state.service.draft_cancel_intent(req.intent);
        }
        return Err(state.fail(ServiceError::Fault("bad_patch_batch")));
    }
    let mut built = Vec::with_capacity(req.patches.len());
    for patch in req.patches {
        match to_patch(patch) {
            Ok(patch) => built.push(patch),
            Err(code) => {
                // 首批补丁形状非法：服务侧 pending 意图由 begin_intent 登记，必须在返回错误前清掉，
                // 否则后续手势 begin_intent 会一直被 GestureOwned 挡住。
                if req.seq == 1 {
                    let _ = state.service.draft_cancel_intent(req.intent);
                }
                return Err(state.fail(ServiceError::Fault(code)));
            }
        }
    }
    let start = state.service.observe_log().start_work();
    let draft = state
        .service
        .draft_apply_intent(req.token.token(), req.intent, req.seq, &built)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .observe_log()
        .finish_work("gesture.apply", start, || {
            json!({
                "activation": req.activation, "intent": req.intent, "seq": req.seq,
                "generation": state.service.render_generation(),
                "sourceId": state.service.open_info().map(|i| i.source_id),
            })
        });
    Ok(json!({
        "draft": document_json(&draft),
        "renderGeneration": state.service.render_generation(),
    }))
}

/// 结算结果 → 线上 JSON（确认回执与按身份查询共用同一形状）。
fn settlement_json(
    state: &State<'_, ProdState>,
    settlement: &lumicraft_service::IntentSettlement,
) -> serde_json::Value {
    let snapshot = state.service.committed();
    let confirmed_like = matches!(settlement.status, "confirmed" | "unchanged");
    json!({
        "status": settlement.status,
        "outcome": if settlement.status == "confirmed" { "committed" } else { "unchanged" },
        "revision": settlement.revision.or_else(|| snapshot.as_ref().map(|s| s.revision)),
        "imagingId": snapshot.as_ref().map(|s| s.imaging_id()),
        "document": if confirmed_like { state.service.document().map(|d| document_json(&d)) } else { None },
        "renderGeneration": state.service.render_generation(),
        "save": save_state_json(&state.service.save_state()),
        "reason": settlement.reason,
        "published": settlement.published,
        "activation": settlement.activation,
        "intent": settlement.intent,
        "saveTicket": settlement.save_ticket,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettleStatusReq {
    #[serde(default)]
    pub token: Option<GestureTokenReq>,
    pub intent: u64,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-05：按原激活、会话、手势令牌与意图查询结算（回执丢失后的核对与补齐发布）。
/// 不因激活变化报错：无法归属时返回 `status: "unknown"`，前端提示未明并允许回原片核对。
#[tauri::command]
pub fn prod_gesture_settle_status(
    state: State<'_, ProdState>,
    req: SettleStatusReq,
) -> serde_json::Value {
    let settlement = state.service.intent_settlement(
        req.token.map(GestureTokenReq::token),
        req.intent,
        req.activation,
    );
    settlement_json(&state, &settlement)
}

/// 确认显式意图；重复结束按原身份复用结算（已确认/无变化/取消/拒绝/未明），
/// 已推进账本但快照未发布时补齐发布，不重复写历史。
#[tauri::command]
pub fn prod_gesture_commit_intent(
    state: State<'_, ProdState>,
    req: IntentCommitReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let start = state.service.observe_log().start_work();
    let settlement = match req.confirm {
        Some(confirm) => {
            state
                .service
                .draft_commit_intent_checked(req.token.token(), req.intent, &confirm)
        }
        None => state
            .service
            .draft_commit_intent(req.token.token(), req.intent),
    }
    .map_err(|e| state.fail(e))?;
    if settlement.status == "confirmed" {
        state.service.observe_log().finish_work("gesture.commit", start, || json!({
            "activation": req.activation, "intent": req.intent, "revision": settlement.revision,
            "generation": state.service.render_generation(),
            "sourceId": state.service.open_info().map(|i| i.source_id),
        }));
    }
    Ok(settlement_json(&state, &settlement))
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
    variant_id: Option<String>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let record = match variant_id {
        Some(id) => state
            .service
            .undo_variant(activation.unwrap_or_default(), &id)
            .map_err(|e| state.fail(e))?,
        None => state.service.undo().map_err(|e| state.fail(e))?,
    };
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
    variant_id: Option<String>,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(activation)
        .map_err(|e| state.fail(e))?;
    let record = match variant_id {
        Some(id) => state
            .service
            .redo_variant(activation.unwrap_or_default(), &id)
            .map_err(|e| state.fail(e))?,
        None => state.service.redo().map_err(|e| state.fail(e))?,
    };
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
    let save = state.service.save_view();
    json!({
        "activationId": save.activation,
        "revision": save.revision,
        "save": save_state_json(&save.state),
        "saveRetry": save_retry_json(save.retry.as_ref()),
        "saveWork": save.pending || save.in_flight,
        "lastSavedAt": save.last_saved_at,
        "archivePath": save.archive_path,
        "saveFailureReason": save.failure_reason,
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

#[cfg(test)]
mod v303_tests {
    use super::*;

    fn profile_req(profile: Option<&str>, clear: bool) -> PatchReq {
        PatchReq {
            kind: "inputProfile".to_string(),
            key: None,
            value: None,
            x: None,
            y: None,
            width: None,
            height: None,
            clear: Some(clear),
            frame_extras: None,
            quarter_turns: None,
            angle_tenths: None,
            channel: None,
            curve: None,
            band: None,
            adjust: None,
            id: None,
            enabled: None,
            geometry: None,
            params: None,
            center: None,
            radius: None,
            liquify: None,
            stroke_index: None,
            profile: profile.map(str::to_string),
            light_color: None,
            segment_json: None,
            highlight_ev: None,
        }
    }

    #[test]
    fn v303_input_profile_patch_wire() {
        assert_eq!(
            to_patch(profile_req(Some("srgb"), false)).unwrap(),
            EditPatch::InputProfile(Some(lumicraft_core::InputProfile::Srgb))
        );
        assert_eq!(
            to_patch(profile_req(Some("p3"), false)).unwrap(),
            EditPatch::InputProfile(Some(lumicraft_core::InputProfile::DisplayP3))
        );
        // 缺省 / auto / clear 都是"恢复自动"
        assert_eq!(
            to_patch(profile_req(None, false)).unwrap(),
            EditPatch::InputProfile(None)
        );
        assert_eq!(
            to_patch(profile_req(Some("auto"), false)).unwrap(),
            EditPatch::InputProfile(None)
        );
        assert_eq!(
            to_patch(profile_req(Some("p3"), true)).unwrap(),
            EditPatch::InputProfile(None)
        );
        assert!(to_patch(profile_req(Some("adobergb"), false)).is_err());
    }

    /// V3-11：`manualMasks` 补丁 wire：整段 JSON 解析、clear 移除、坏 JSON 拒绝。
    #[test]
    fn v311_manual_masks_patch_wire() {
        let seg: PatchReq = serde_json::from_value(json!({
            "kind": "manualMasks",
            "segmentJson": "{\"version\":1,\"masks\":[]}"
        }))
        .unwrap();
        match to_patch(seg).unwrap() {
            EditPatch::ManualMasks(Some(segment)) => assert!(segment.masks.is_empty()),
            other => panic!("expected Some segment, got {other:?}"),
        }
        let clear: PatchReq = serde_json::from_value(json!({
            "kind": "manualMasks", "clear": true
        }))
        .unwrap();
        assert_eq!(to_patch(clear).unwrap(), EditPatch::ManualMasks(None));
        let bad: PatchReq = serde_json::from_value(json!({
            "kind": "manualMasks", "segmentJson": "not-json"
        }))
        .unwrap();
        assert_eq!(to_patch(bad), Err("manualMasks bad segment"));
    }
}
