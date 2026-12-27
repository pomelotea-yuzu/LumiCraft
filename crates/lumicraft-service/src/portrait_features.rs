//! V3-16 · 五官细节、头发与妆容的服务入口。
//!
//! 文档段的事务写入沿用 V3-15 的 `EditPatch::Portrait`（整段提交），因此参数、历史、
//! 备份恢复、同源副本与撤销重做天然贯通。这里新增的是本次特有的入口：手绘人物首部位
//! 建档、按部位绑定范围对象、部位覆盖预览，以及区分待设置/预览旁路/成片受阻的诊断。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "显示用网格取样：源尺寸/网格比例有界，权重钳到 0..1，cast 安全"
)]

use lumicraft_core::{EditDocument, PortraitEntry, PortraitSegment};

use crate::mask_overlay::{MaskOverlay, coverage_overlay};
use crate::{EditorService, ServiceError};

/// 一处部位依赖诊断。前端据此区分待设置、预览旁路（可继续编辑）与成片受阻（整行不可采用）。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct FeatureDependencyWire {
    pub entry_id: String,
    /// 部位标签：`left_eye`/`right_eye`/`lips`/`teeth`/`hair`/`brow`/`eyeshadow`/`blush`/`lipstick`。
    pub label: String,
    /// 状态：pending（待设置，正常旁路）/ ok / missing（已确认但对象缺失，成片受阻）。
    pub status: String,
    /// 缺失的对象 ID（status=missing 时给出，供恢复）。
    #[serde(default)]
    pub object_id: String,
}

/// 建档回执：稳定条目 ID + 本次提交。首部位可为任意五官/头发/妆容，无需先确认皮肤。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureBindWire {
    pub entry_id: String,
    pub revision: u64,
    pub changed: bool,
}

/// 一处五官/妆容候选：只提示，用户采用后才建档。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct FeatureCandidateWire {
    /// 部位标签（`left_eye`/`right_eye`/`brow`/`eyeshadow`/`blush`/`lips`/`hair`）。
    pub label: String,
    /// 源坐标外接矩形（像素中心口径）。
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    /// 可靠度 0…1；低于阈值标不可靠，只提示不自动采用。
    pub reliability: f32,
    /// 不可靠原因码：空串=可靠；`few_points`/`overflow`/`occluded`/`no_seed`。
    pub reason: String,
}

/// 候选结果：绑定条目、源、修订、激活；切人/切图/改基础后前端据此丢弃迟到候选。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct FeatureSuggestWire {
    pub entry_id: String,
    pub person_object_id: String,
    pub source_hex: String,
    pub revision: u64,
    pub activation: u64,
    pub candidates: Vec<FeatureCandidateWire>,
}

/// 新旧妆容冲突检测结果。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct MakeupConflictWire {
    pub entry_id: String,
    /// 部位标签（lipstick/blush 才与旧槽相关）。
    pub label: String,
    /// 旧槽对应项（lip/blush）。
    pub old_part: String,
    /// 重叠比例 0…1；超过阈值建议归零旧项。
    pub overlap: f32,
    /// 是否建议合并提交（旧项生效且重叠超阈值）。
    pub conflict: bool,
}

/// 新旧妆容冲突阈值：新覆盖过半像素与旧项重叠即建议归零旧项。
const MAKEUP_OVERLAP_THRESHOLD: f32 = 0.35;

/// 一个脸框归一化点（y 向上）；与本机 Vision 桥的关键点同口径。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LandmarkPoint {
    pub x: f32,
    pub y: f32,
}

/// 从某部位的地标点集派生代理像素外接矩形。
///
/// `face=(x,y,w,h)` 是代理归一化脸框（y 向下），点坐标是脸框内归一化且 y 向上；
/// 转代理像素时 y 翻转。`pad` 是相对部位宽高的外扩比例。点数不足返回 `None`（不可靠，不猜）。
///
/// # Errors
/// 无（纯几何）；调用方按 `None` 标原因。
#[must_use]
pub fn derive_part_rect(
    face: (f32, f32, f32, f32),
    points: &[LandmarkPoint],
    proxy: (u32, u32),
    pad: f32,
) -> Option<(u32, u32, u32, u32)> {
    if points.len() < 2 {
        return None;
    }
    let (fx, fy, fw, fh) = face;
    if fw <= 0.0 || fh <= 0.0 || proxy.0 == 0 || proxy.1 == 0 {
        return None;
    }
    let mut xs = Vec::with_capacity(points.len());
    let mut ys = Vec::with_capacity(points.len());
    for p in points {
        // 脸框内归一化 → 代理像素；y 向上翻转为左上原点的向下坐标。
        let px = (fx + p.x * fw) * proxy.0 as f32;
        let py = (fy + (1.0 - p.y) * fh) * proxy.1 as f32;
        if !px.is_finite() || !py.is_finite() {
            return None;
        }
        xs.push(px);
        ys.push(py);
    }
    let (min_x, max_x) = (
        xs.iter().copied().fold(f32::INFINITY, f32::min),
        xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    );
    let (min_y, max_y) = (
        ys.iter().copied().fold(f32::INFINITY, f32::min),
        ys.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    );
    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let pad_x = span_x * pad;
    let pad_y = span_y * pad;
    let clamp = |v: f32, hi: u32| -> u32 { (v.round().max(0.0) as u32).min(hi) };
    let x0 = clamp(min_x - pad_x, proxy.0);
    let y0 = clamp(min_y - pad_y, proxy.1);
    let x1 = clamp(max_x + pad_x, proxy.0).max(x0 + 1);
    let y1 = clamp(max_y + pad_y, proxy.1).max(y0 + 1);
    Some((x0, y0, x1.min(proxy.0), y1.min(proxy.1)))
}

/// 新旧妆容覆盖的重叠比例：按公共网格采样，统计两者权重都过半的像素占新覆盖像素的比例。
///
/// 用于判断新旧唇妆/腮红是否可核对为互斥。比例越高越可能是同一部位重复上色；
/// 低于阈值可安全共存。`new_weight`/`old_weight` 接收源坐标。
#[must_use]
pub fn overlap_fraction<N, O>(
    grid: (u32, u32),
    source: (u32, u32),
    new_weight: N,
    old_weight: O,
) -> f32
where
    N: Fn(f32, f32) -> f32,
    O: Fn(f32, f32) -> f32,
{
    let (gw, gh) = grid;
    if gw == 0 || gh == 0 || source.0 == 0 || source.1 == 0 {
        return 0.0;
    }
    let mut new_pixels = 0u32;
    let mut overlap = 0u32;
    for gy in 0..gh {
        for gx in 0..gw {
            let x = (gx as f32 + 0.5) / gw as f32 * source.0 as f32;
            let y = (gy as f32 + 0.5) / gh as f32 * source.1 as f32;
            if new_weight(x, y) >= 0.5 {
                new_pixels += 1;
                if old_weight(x, y) >= 0.5 {
                    overlap += 1;
                }
            }
        }
    }
    if new_pixels == 0 {
        0.0
    } else {
        overlap as f32 / new_pixels as f32
    }
}

/// 代理像素矩形回投源坐标（像素中心口径）。
#[must_use]
pub fn proxy_rect_to_source(
    rect: (u32, u32, u32, u32),
    proxy: (u32, u32),
    source: (u32, u32),
) -> (u32, u32, u32, u32) {
    let sx = source.0 as f32 / proxy.0 as f32;
    let sy = source.1 as f32 / proxy.1 as f32;
    (
        (rect.0 as f32 * sx).round() as u32,
        (rect.1 as f32 * sy).round() as u32,
        (rect.2 as f32 * sx).round() as u32,
        (rect.3 as f32 * sy).round() as u32,
    )
}

/// 部位族标签常量。
pub mod labels {
    pub const LEFT_EYE: &str = "left_eye";
    pub const RIGHT_EYE: &str = "right_eye";
    pub const LIPS: &str = "lips";
    pub const TEETH: &str = "teeth";
    pub const HAIR: &str = "hair";
    pub const BROW: &str = "brow";
    pub const EYESHADOW: &str = "eyeshadow";
    pub const BLUSH: &str = "blush";
    pub const LIPSTICK: &str = "lipstick";
}

impl EditorService {
    /// 1.2 / 1.3：按当前人物派生五官/妆容/头发候选（只提示，不落档）。
    ///
    /// 复用本机语义地标与人物归属：归属明确才派生；多脸歧义、地标溢出或部位点不足时
    /// 该部位标不可靠，交手绘补足。牙齿按设计以手绘为交付路径，不出自动候选。
    /// 结果绑定条目、源、基础修订与激活；切人/切图/改基础后前端据此丢弃迟到候选。
    ///
    /// # Errors
    /// 条目不存在、无会话、观察器不可用或解码失败。
    #[allow(clippy::too_many_lines)]
    pub fn suggest_feature_candidates(
        &self,
        entry_id: &str,
    ) -> Result<FeatureSuggestWire, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        let (revision, activation) = {
            let state = crate::lock(&self.state)?;
            (
                state
                    .ledger
                    .as_ref()
                    .map_or(0, crate::gesture::EditLedger::revision),
                state.activation_id,
            )
        };
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|seg| seg.find(entry_id))
            .ok_or(ServiceError::Fault("features.entry_missing"))?;
        let person_object_id = entry.person_object_id.clone();

        // 上游显影代理（与皮肤候选同源），避免越修越检出。
        let session = {
            let state = crate::lock(&self.state)?;
            std::sync::Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?)
        };
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
        let plan = lumicraft_core::RenderPlan::compile(
            &snapshot.upstream_only(),
            lumicraft_core::RenderTarget::Full,
        )?;
        let bytes = session.verified()?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        let srgb = lumicraft_io::to_srgb8(
            &working.image,
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
        );
        let proxy = crate::person::downscale(&srgb);
        let all = crate::skin::observe_all_faces(&proxy)?;

        // 人物归属：单人直接用；多人按 C14 人物覆盖归属，歧义则不猜。
        let face = if all.faces.len() == 1 {
            Some(&all.faces[0])
        } else {
            let archive = self.archive_handle();
            let person_coverage = archive.as_ref().and_then(|archive| {
                let stored = archive.load_person_mask(&person_object_id).ok()??;
                let key = lumicraft_core::AnalysisRequestKey {
                    source_hex: stored.reference.source_hex.clone(),
                    develop_key: stored.reference.develop_key.clone(),
                    source_size: stored.reference.source_size,
                    result_type: lumicraft_core::PERSON_COVERAGE_RESULT_TYPE.to_string(),
                    provider_version: stored.reference.provider_version.clone(),
                    spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
                };
                lumicraft_core::CoverageMap::new(
                    key,
                    stored.reference.width,
                    stored.reference.height,
                    stored.reference.rect,
                    stored.samples.clone(),
                )
                .ok()
            });
            let weight = |x: f32, y: f32| -> f32 {
                person_coverage.as_ref().map_or(0.0, |coverage| {
                    coverage.weight_at(x * source_size.0 as f32, y * source_size.1 as f32)
                })
            };
            crate::skin::skin_face_for_person(&all.faces, weight)
        };
        let Some(face) = face else {
            return Ok(FeatureSuggestWire {
                entry_id: entry_id.to_string(),
                person_object_id,
                source_hex,
                revision,
                activation,
                candidates: Vec::new(),
            });
        };

        let proxy_size = (proxy.width, proxy.height);
        let rect_face = (face.rect.x, face.rect.y, face.rect.width, face.rect.height);
        let mut candidates = Vec::new();
        let mut emit =
            |label: &str, part: crate::skin::LandmarkPart, pad: f32, reason_empty: &str| {
                let pts: Vec<LandmarkPoint> = face
                    .points
                    .iter()
                    .filter(|p| p.part == part)
                    .map(|p| LandmarkPoint { x: p.x, y: p.y })
                    .collect();
                if pts.len() < 2 {
                    candidates.push(FeatureCandidateWire {
                        label: label.to_string(),
                        x0: 0,
                        y0: 0,
                        x1: 0,
                        y1: 0,
                        reliability: 0.0,
                        reason: reason_empty.to_string(),
                    });
                    return;
                }
                let reliability = if all.overflow { 0.4 } else { 0.9 };
                if let Some(rect) = derive_part_rect(rect_face, &pts, proxy_size, pad) {
                    let source_rect = proxy_rect_to_source(rect, proxy_size, source_size);
                    candidates.push(FeatureCandidateWire {
                        label: label.to_string(),
                        x0: source_rect.0,
                        y0: source_rect.1,
                        x1: source_rect.2,
                        y1: source_rect.3,
                        reliability,
                        reason: if all.overflow {
                            "overflow".to_string()
                        } else {
                            String::new()
                        },
                    });
                }
            };
        emit(
            labels::LEFT_EYE,
            crate::skin::LandmarkPart::LeftEye,
            0.35,
            "few_points",
        );
        emit(
            labels::RIGHT_EYE,
            crate::skin::LandmarkPart::RightEye,
            0.35,
            "few_points",
        );
        emit(
            labels::BROW,
            crate::skin::LandmarkPart::LeftEyebrow,
            0.30,
            "few_points",
        );
        emit(
            labels::EYESHADOW,
            crate::skin::LandmarkPart::LeftEye,
            0.60,
            "few_points",
        );
        emit(
            labels::LIPS,
            crate::skin::LandmarkPart::OuterLips,
            0.25,
            "few_points",
        );
        emit(
            labels::BLUSH,
            crate::skin::LandmarkPart::LeftEyebrow,
            0.90,
            "few_points",
        );

        // 头发候选：脸框上方的带状区域（与 hair_seed_grow 种子带同口径）。
        // 自动覆盖可较粗，细发丝与间隙由手绘/补擦补足（设计 §2）。
        let hair_top = (face.rect.y - face.rect.height * 0.55).max(0.0);
        let hair_bottom = (face.rect.y + face.rect.height * 0.12).min(1.0);
        let hair_px = (
            ((face.rect.x - face.rect.width * 0.12).max(0.0) * proxy_size.0 as f32).round() as u32,
            (hair_top * proxy_size.1 as f32).round() as u32,
            ((face.rect.x + face.rect.width * 1.12).min(1.0) * proxy_size.0 as f32).round() as u32,
            (hair_bottom * proxy_size.1 as f32).round() as u32,
        );
        let hair_source = proxy_rect_to_source(hair_px, proxy_size, source_size);
        candidates.push(FeatureCandidateWire {
            label: labels::HAIR.to_string(),
            x0: hair_source.0,
            y0: hair_source.1,
            x1: hair_source.2,
            y1: hair_source.3,
            reliability: if all.overflow { 0.4 } else { 0.7 },
            reason: if all.overflow {
                "overflow".to_string()
            } else {
                String::new()
            },
        });

        Ok(FeatureSuggestWire {
            entry_id: entry_id.to_string(),
            person_object_id,
            source_hex,
            revision,
            activation,
            candidates,
        })
    }

    /// 从草稿文档与源身份取当前按人段与源信息。
    fn features_doc_and_source(&self) -> Result<(EditDocument, String, (u32, u32)), ServiceError> {
        let state = crate::lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let doc = state
            .ledger
            .as_ref()
            .and_then(|ledger| ledger.draft())
            .or_else(|| {
                state
                    .ledger
                    .as_ref()
                    .map(crate::gesture::EditLedger::confirmed)
            })
            .cloned()
            .ok_or(ServiceError::NoSession)?;
        Ok((
            doc,
            session.source.identity.as_hex(),
            session.source.effective_size,
        ))
    }

    /// 核对范围对象与当前源一致，返回覆盖与显影前缀。
    fn load_feature_cover(
        &self,
        object_id: &str,
        source_hex: &str,
        source_size: (u32, u32),
    ) -> Result<(lumicraft_core::CoverageMap, String), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let stored = archive
            .load_range_object(object_id)?
            .ok_or(ServiceError::Fault("features.range_missing"))?;
        let binding = stored
            .binding()
            .map_err(|_| ServiceError::Fault("features.range_coverage"))?;
        if binding.reference().source_size != source_size
            || binding.reference().source_hex != source_hex
        {
            return Err(ServiceError::Fault("features.range_source"));
        }
        let develop_prefix = binding.coverage().request().develop_key.clone();
        Ok((binding.coverage().clone(), develop_prefix))
    }

    /// 1.1 / 1.4：手绘人物与首个部位建档，或把范围绑定到已有条目的指定部位。
    ///
    /// `entry_id` 为空时按 `person_object_id` 新建条目并把 `label` 作为首部位建档；
    /// 否则更新该条目指定部位的 `range_object_id`（或 `protection` 时写保护）。
    /// 首部位可以是任意五官/头发/妆容，无需先确认皮肤（设计 §2、审阅 R1）。
    ///
    /// # Errors
    /// 部位标签非法、对象缺失/损坏/来源不符、条目不存在或档库冻结。
    pub fn bind_feature_range(
        &self,
        entry_id: &str,
        person_object_id: &str,
        label: &str,
        object_id: &str,
        protection: bool,
    ) -> Result<FeatureBindWire, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        self.load_feature_cover(object_id, &source_hex, source_size)?;

        let mut segment = doc
            .portrait
            .clone()
            .unwrap_or_else(PortraitSegment::default);
        let resolved_id = if entry_id.is_empty() {
            if person_object_id.is_empty() {
                return Err(ServiceError::Fault("features.person_required"));
            }
            let id = crate::archive::new_id("portrait-");
            let mut entry = PortraitEntry::new(id.clone(), person_object_id.to_string());
            create_item(&mut entry, label, object_id, protection)?;
            segment.entries.push(entry);
            id
        } else {
            let entry = segment
                .find_mut(entry_id)
                .ok_or(ServiceError::Fault("features.entry_missing"))?;
            if !person_object_id.is_empty() && entry.person_object_id != person_object_id {
                return Err(ServiceError::Fault("features.person_binding"));
            }
            // V4-17/9：先设范围再调参数；绑定范围时按需建立该部位项。
            if entry.features.is_none() {
                entry.features = Some(lumicraft_core::PortraitFeatures::default());
            }
            if let Some(features) = entry.features.as_mut() {
                ensure_item(features, label, &format!("{entry_id}-{label}"))?;
            }
            set_item_range(entry, label, object_id, protection)?;
            entry_id.to_string()
        };
        segment
            .validate()
            .map_err(|_| ServiceError::Fault("features.invalid"))?;
        let outcome = self.apply_portrait(Some(segment))?;
        Ok(FeatureBindWire {
            entry_id: resolved_id,
            revision: outcome.revision(),
            changed: outcome.changed(),
        })
    }

    /// V4-17/9：为五官/头发/妆容部位生成范围或保护/擦除覆盖。
    ///
    /// 部位范围限制在「本人边界 ∩ 皮肤 − 人物保护 − 部位保护 − 邻人交叠」内；
    /// 保护笔限制在本人边界内并可擦除；范围被保护全部覆盖时返回空范围错误。
    ///
    /// # Errors
    ///
    /// 部位标签非法、笔迹非法/为空、条目或范围对象缺失/损坏、无会话或档库写失败。
    #[allow(
        clippy::too_many_lines,
        reason = "部位范围需在同一处读取有效覆盖、部位保护并生成裁剪后覆盖"
    )]
    pub fn paint_feature_range(
        &self,
        entry_id: &str,
        label: &str,
        protection: bool,
        strokes: &[lumicraft_core::BrushStroke],
    ) -> Result<crate::manual_mask_range::RangeConfirmWire, ServiceError> {
        let known = [
            labels::LEFT_EYE,
            labels::RIGHT_EYE,
            labels::LIPS,
            labels::TEETH,
            labels::HAIR,
            labels::BROW,
            labels::EYESHADOW,
            labels::BLUSH,
            labels::LIPSTICK,
        ];
        if !known.contains(&label) {
            return Err(ServiceError::Fault("features.label_invalid"));
        }
        if strokes.is_empty() {
            return Err(ServiceError::Fault("features.stroke_empty"));
        }
        for stroke in strokes {
            stroke
                .validate()
                .map_err(|_| ServiceError::Fault("features.stroke"))?;
        }
        let (session, doc, revision) = self.current_doc_and_source()?;
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|segment| segment.find(entry_id))
            .ok_or(ServiceError::Fault("features.entry_missing"))?;
        let old_id = item_range(entry, label, protection).map(str::to_string);
        let old = match &old_id {
            Some(id) => Some(self.load_feature_cover(id, &source_hex, source_size)?.0),
            None => None,
        };
        let covers = Self::load_effective_covers(
            &doc,
            entry_id,
            "skin",
            &archive,
            &source_hex,
            source_size,
        )?;
        let feature_protection = if protection {
            None
        } else {
            match item_range(entry, label, true) {
                Some(id) => Some(self.load_feature_cover(id, &source_hex, source_size)?.0),
                None => None,
            }
        };
        let (sw, sh) = source_size;
        let (width, height) = crate::mask_overlay::cover_dimensions(sw, sh);
        let _lease = self.budget.try_acquire(
            crate::budget::BudgetKind::External,
            u64::from(width) * u64::from(height) * 4,
        )?;
        let samples = crate::mask_overlay::cover_samples(sw, sh, width, height, |x, y| {
            // 范围候选/手绘替换旧范围；保护笔在既有保护上叠加或擦除。
            let previous = if protection {
                old.as_ref()
                    .map_or(0.0, |cover| cover.weight_at(x, y).clamp(0.0, 1.0))
            } else {
                0.0
            };
            let mut weight = lumicraft_core::local::compose_strokes_from(previous, strokes, x, y)
                .clamp(0.0, 1.0);
            if protection {
                weight *= covers.boundary_weight_at(x, y);
            } else {
                weight *= covers.weight_at(x, y);
                if let Some(protect) = feature_protection.as_ref() {
                    weight *= 1.0 - protect.weight_at(x, y).clamp(0.0, 1.0);
                }
            }
            weight.clamp(0.0, 1.0)
        });
        if !protection && samples.iter().all(|value| *value <= 1.0e-6) {
            return Err(ServiceError::Fault("features.range_empty"));
        }
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &doc, revision);
        self.store_frozen_cover(
            if protection {
                "portrait-feature-protect-"
            } else {
                "portrait-feature-"
            },
            &snapshot,
            source_size,
            (width, height),
            samples,
        )
    }

    /// 1.4：渲染某条某部位的覆盖（灰度=权重，color=青色叠加）。未绑定返回透明图。
    ///
    /// # Errors
    /// 条目不存在、部位标签非法、对象缺失/损坏或来源不符。
    pub fn feature_overlay(
        &self,
        entry_id: &str,
        label: &str,
        mode: &str,
    ) -> Result<MaskOverlay, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        let object_id = doc
            .portrait
            .as_ref()
            .and_then(|seg| seg.find(entry_id))
            .and_then(|entry| item_range(entry, label, false))
            .map(str::to_string);
        let Some(object_id) = object_id else {
            return Ok(crate::mask_overlay::transparent_overlay());
        };
        let (coverage, _) = self.load_feature_cover(&object_id, &source_hex, source_size)?;
        Ok(coverage_overlay(source_size, mode, |x, y| {
            coverage.weight_at(x, y)
        }))
    }

    /// 3.1 / 3.3：诊断当前所有生效部位的依赖状态。
    ///
    /// - `pending`：参数生效但范围引用为空（待设置，正常旁路，可继续编辑）。
    /// - `missing`：范围引用存在但对象缺失/损坏（成片受阻，交互旁路并标出）。
    /// - `ok`：对象存在且与源一致。
    ///
    /// # Errors
    /// 无会话或档库不可用。
    pub fn feature_diagnostics(&self) -> Result<Vec<FeatureDependencyWire>, ServiceError> {
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        let mut out = Vec::new();
        let Some(segment) = doc.portrait.as_ref() else {
            return Ok(out);
        };
        for entry in &segment.entries {
            let Some(features) = &entry.features else {
                continue;
            };
            if !features.is_effective() {
                continue;
            }
            let effective_items = features_effective_parts(features);
            for label in effective_items {
                let range = item_range(entry, &label, false);
                let protection = item_range(entry, &label, true);
                let mut status = "ok".to_string();
                let mut missing_id = String::new();
                // 待设置：参数生效但范围引用为空 → 正常旁路。
                if range.is_none() {
                    status = "pending".to_string();
                } else {
                    // 已确认的范围/保护对象缺失或损坏 → 整项受阻（成片不可采用）。
                    for id in [range, protection].into_iter().flatten() {
                        if self
                            .load_feature_cover(id, &source_hex, source_size)
                            .is_err()
                        {
                            status = "missing".to_string();
                            missing_id = id.to_string();
                            break;
                        }
                    }
                }
                out.push(FeatureDependencyWire {
                    entry_id: entry.entry_id.clone(),
                    label,
                    status,
                    object_id: missing_id,
                });
            }
        }
        Ok(out)
    }

    /// 3.2：检测新唇妆/腮红部位与旧妆容槽的重叠。
    ///
    /// 只在旧槽对应项生效且新部位范围已确认时检测；重叠比例超阈值建议归零旧项。
    /// 其他部位返回 `conflict=false`。结果只提示，不写档库。
    ///
    /// # Errors
    /// 条目不存在、部位标签非法、范围对象缺失/损坏或来源不符。
    pub fn makeup_conflict(
        &self,
        entry_id: &str,
        label: &str,
    ) -> Result<MakeupConflictWire, ServiceError> {
        let old_part = match label {
            labels::LIPSTICK => "lip",
            labels::BLUSH => "blush",
            _ => {
                return Ok(MakeupConflictWire {
                    entry_id: entry_id.to_string(),
                    label: label.to_string(),
                    old_part: String::new(),
                    overlap: 0.0,
                    conflict: false,
                });
            }
        };
        let (doc, source_hex, source_size) = self.features_doc_and_source()?;
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|seg| seg.find(entry_id))
            .ok_or(ServiceError::Fault("features.entry_missing"))?;
        let old_slot = doc.makeup.clone();
        let old_active = old_slot.as_ref().is_some_and(|slot| match old_part {
            "lip" => slot.lip_available && slot.params.lip > 0.0,
            _ => slot.blush_available && slot.params.blush > 0.0,
        });
        let new_range = item_range(entry, label, false);
        let (Some(old_slot), Some(new_range)) = (old_slot, new_range) else {
            return Ok(MakeupConflictWire {
                entry_id: entry_id.to_string(),
                label: label.to_string(),
                old_part: old_part.to_string(),
                overlap: 0.0,
                conflict: false,
            });
        };
        let (new_cov, _) = self.load_feature_cover(new_range, &source_hex, source_size)?;
        let (old_cov, _) =
            self.load_feature_cover(&old_slot.object_id, &source_hex, source_size)?;
        let overlap = overlap_fraction(
            (new_cov.width().max(64), new_cov.height().max(64)),
            source_size,
            |x, y| new_cov.weight_at(x, y),
            |x, y| old_cov.weight_at(x, y),
        );
        Ok(MakeupConflictWire {
            entry_id: entry_id.to_string(),
            label: label.to_string(),
            old_part: old_part.to_string(),
            overlap,
            conflict: old_active && overlap >= MAKEUP_OVERLAP_THRESHOLD,
        })
    }

    /// 3.2 / S1：用户同意后把旧项归零与采用新项合成一步，整步可撤销。
    ///
    /// `new_segment` 是已含新部位参数与范围的完整按人段；`label` 决定旧槽哪一项归零。
    /// 两步在同一账本批次落地：撤销整步同时恢复旧值。
    ///
    /// # Errors
    /// 旧槽不存在、部位标签非法、段不合法或档库冻结。
    pub fn adopt_with_old_makeup_reset(
        &self,
        label: &str,
        new_segment: PortraitSegment,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        let old_part = match label {
            labels::LIPSTICK => "lip",
            labels::BLUSH => "blush",
            _ => return Err(ServiceError::Fault("features.makeup_part_invalid")),
        };
        let doc = self.document().ok_or(ServiceError::NoSession)?;
        let mut slot = doc
            .makeup
            .clone()
            .ok_or(ServiceError::Fault("features.makeup_slot_missing"))?;
        match old_part {
            "lip" => slot.params.lip = 0.0,
            _ => slot.params.blush = 0.0,
        }
        slot.params
            .validate()
            .map_err(|_| ServiceError::Fault("features.makeup_params"))?;
        let token = self.begin_gesture()?;
        self.draft_apply(
            token,
            &[
                crate::gesture::EditPatch::Makeup(Some(slot)),
                crate::gesture::EditPatch::Portrait(Some(new_segment)),
            ],
        )?;
        self.draft_commit(token)
    }
}

/// 建条目时创建首部位项（中性参数、启用），写入范围引用。
pub(crate) fn create_item(
    entry: &mut PortraitEntry,
    label: &str,
    object_id: &str,
    protection: bool,
) -> Result<(), ServiceError> {
    let features = entry
        .features
        .get_or_insert_with(lumicraft_core::PortraitFeatures::default);
    let id = format!("{}-{}", entry.entry_id, label);
    // 首部位：按标签建中性项；参数保持默认（中性），范围已核对。
    ensure_item(features, label, &id)?;
    set_item_range_by_label(features, label, object_id, protection)
}

/// 更新已有条目的部位范围。
fn set_item_range(
    entry: &mut PortraitEntry,
    label: &str,
    object_id: &str,
    protection: bool,
) -> Result<(), ServiceError> {
    let features = entry
        .features
        .as_mut()
        .ok_or(ServiceError::Fault("features.entry_missing"))?;
    set_item_range_by_label(features, label, object_id, protection)
}

fn set_item_range_by_label(
    features: &mut lumicraft_core::PortraitFeatures,
    label: &str,
    object_id: &str,
    protection: bool,
) -> Result<(), ServiceError> {
    macro_rules! set {
        ($item:expr) => {{
            let item = $item
                .as_mut()
                .ok_or(ServiceError::Fault("features.part_missing"))?;
            if protection {
                item.protection_object_id = Some(object_id.to_string());
            } else {
                item.range_object_id = Some(object_id.to_string());
            }
        }};
    }
    match label {
        labels::LEFT_EYE => set!(features.facial.left_eye),
        labels::RIGHT_EYE => set!(features.facial.right_eye),
        labels::LIPS => set!(features.facial.lips),
        labels::TEETH => set!(features.facial.teeth),
        labels::HAIR => set!(features.hair.hair),
        labels::BROW => set!(features.cosmetic.brow),
        labels::EYESHADOW => set!(features.cosmetic.eyeshadow),
        labels::BLUSH => set!(features.cosmetic.blush),
        labels::LIPSTICK => set!(features.cosmetic.lipstick),
        _ => return Err(ServiceError::Fault("features.part_invalid")),
    }
    Ok(())
}

/// 按标签确保部位项存在（中性），返回是否新建。
fn ensure_item(
    features: &mut lumicraft_core::PortraitFeatures,
    label: &str,
    id: &str,
) -> Result<bool, ServiceError> {
    use lumicraft_core::{CosmeticParams, CosmeticPart, FeatureItem};
    let exists = match label {
        labels::LEFT_EYE => features.facial.left_eye.is_some(),
        labels::RIGHT_EYE => features.facial.right_eye.is_some(),
        labels::LIPS => features.facial.lips.is_some(),
        labels::TEETH => features.facial.teeth.is_some(),
        labels::HAIR => features.hair.hair.is_some(),
        labels::BROW => features.cosmetic.brow.is_some(),
        labels::EYESHADOW => features.cosmetic.eyeshadow.is_some(),
        labels::BLUSH => features.cosmetic.blush.is_some(),
        labels::LIPSTICK => features.cosmetic.lipstick.is_some(),
        _ => return Err(ServiceError::Fault("features.part_invalid")),
    };
    if !exists {
        match label {
            labels::LEFT_EYE => {
                features.facial.left_eye = Some(FeatureItem::new(id.to_string()));
            }
            labels::RIGHT_EYE => {
                features.facial.right_eye = Some(FeatureItem::new(id.to_string()));
            }
            labels::LIPS => features.facial.lips = Some(FeatureItem::new(id.to_string())),
            labels::TEETH => features.facial.teeth = Some(FeatureItem::new(id.to_string())),
            labels::HAIR => features.hair.hair = Some(FeatureItem::new(id.to_string())),
            labels::BROW | labels::EYESHADOW | labels::BLUSH | labels::LIPSTICK => {
                let part = match label {
                    labels::BROW => CosmeticPart::Brow,
                    labels::EYESHADOW => CosmeticPart::EyeShadow,
                    labels::BLUSH => CosmeticPart::Blush,
                    _ => CosmeticPart::Lipstick,
                };
                *features.cosmetic.get_mut(part) =
                    Some(FeatureItem::<CosmeticParams>::new(id.to_string()));
            }
            _ => {}
        }
    }
    Ok(!exists)
}

/// 取部位项的范围或保护对象 ID。
fn pick_range<'a>(
    range: Option<&'a String>,
    protection: Option<&'a String>,
    want_protection: bool,
) -> Option<&'a str> {
    if want_protection {
        protection.map(String::as_str)
    } else {
        range.map(String::as_str)
    }
}

pub(crate) fn item_range<'a>(
    entry: &'a PortraitEntry,
    label: &str,
    protection: bool,
) -> Option<&'a str> {
    use lumicraft_core::CosmeticPart;
    let features = entry.features.as_ref()?;
    match label {
        labels::LEFT_EYE => features.facial.left_eye.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::RIGHT_EYE => features.facial.right_eye.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::LIPS => features.facial.lips.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::TEETH => features.facial.teeth.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::HAIR => features.hair.hair.as_ref().and_then(|i| {
            pick_range(
                i.range_object_id.as_ref(),
                i.protection_object_id.as_ref(),
                protection,
            )
        }),
        labels::BROW | labels::EYESHADOW | labels::BLUSH | labels::LIPSTICK => {
            let part = match label {
                labels::BROW => CosmeticPart::Brow,
                labels::EYESHADOW => CosmeticPart::EyeShadow,
                labels::BLUSH => CosmeticPart::Blush,
                _ => CosmeticPart::Lipstick,
            };
            features.cosmetic.get(part).and_then(|i| {
                pick_range(
                    i.range_object_id.as_ref(),
                    i.protection_object_id.as_ref(),
                    protection,
                )
            })
        }
        _ => None,
    }
}

/// 列出当前生效的部位标签（参数非中性且组/项开关开）。
#[allow(
    clippy::collapsible_if,
    reason = "按部位族逐项列出，展开更易与绑定顺序对照"
)]
fn features_effective_parts(features: &lumicraft_core::PortraitFeatures) -> Vec<String> {
    let mut out = Vec::new();
    let eff = |enabled: bool, neutral: bool| enabled && !neutral;
    if features.facial_enabled {
        if let Some(i) = &features.facial.left_eye {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::LEFT_EYE.to_string());
            }
        }
        if let Some(i) = &features.facial.right_eye {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::RIGHT_EYE.to_string());
            }
        }
        if let Some(i) = &features.facial.lips {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::LIPS.to_string());
            }
        }
        if let Some(i) = &features.facial.teeth {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::TEETH.to_string());
            }
        }
    }
    if features.hair_enabled {
        if let Some(i) = &features.hair.hair {
            if eff(i.enabled, i.params.is_neutral()) {
                out.push(labels::HAIR.to_string());
            }
        }
    }
    if features.cosmetic_enabled {
        for part in lumicraft_core::CosmeticPart::all() {
            if let Some(i) = features.cosmetic.get(part) {
                if eff(i.enabled, i.params.is_neutral()) {
                    out.push(part.label().to_string());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn derive_part_rect_maps_landmarks_with_y_flip() {
        // 脸框在代理左上 (0.2,0.2)，宽 0.6 高 0.6；代理 100×100。
        // 左眼点集两点：框内归一化 (0.25,0.5),(0.45,0.5)，y 向上 → 代理 y=0.5。
        let rect = derive_part_rect(
            (0.2, 0.2, 0.6, 0.6),
            &[
                LandmarkPoint { x: 0.25, y: 0.5 },
                LandmarkPoint { x: 0.45, y: 0.5 },
            ],
            (100, 100),
            0.0,
        )
        .unwrap();
        // x = (0.2+0.25*0.6)*100=35 到 (0.2+0.45*0.6)*100=47
        assert_eq!(rect.0, 35);
        assert_eq!(rect.2, 47);
        // y = (0.2+(1-0.5)*0.6)*100 = 50
        assert_eq!(rect.1, 50);
        assert_eq!(rect.3, 51);
    }

    #[test]
    fn derive_part_rect_rejects_too_few_points() {
        let rect = derive_part_rect(
            (0.0, 0.0, 1.0, 1.0),
            &[LandmarkPoint { x: 0.5, y: 0.5 }],
            (64, 64),
            0.1,
        );
        assert!(rect.is_none(), "单点不足以定外接矩形，标不可靠");
    }

    #[test]
    fn derive_part_rect_padding_within_bounds() {
        let rect = derive_part_rect(
            (0.0, 0.0, 1.0, 1.0),
            &[
                LandmarkPoint { x: 0.0, y: 0.0 },
                LandmarkPoint { x: 1.0, y: 1.0 },
            ],
            (64, 64),
            0.5,
        )
        .unwrap();
        assert_eq!(rect.0, 0);
        assert_eq!(rect.1, 0);
        assert_eq!(rect.2, 64);
        assert_eq!(rect.3, 64);
    }

    #[test]
    fn proxy_rect_to_source_scales() {
        // 代理 32×32 → 源 640×480（20× / 15×）。
        let rect = proxy_rect_to_source((4, 6, 8, 10), (32, 32), (640, 480));
        assert_eq!(rect, (80, 90, 160, 150));
    }

    #[test]
    fn overlap_fraction_detects_full_partial_and_none() {
        // 新覆盖中心 4×4 区域，源 8×8。
        let new = |x: f32, y: f32| {
            if (2.0..6.0).contains(&x) && (2.0..6.0).contains(&y) {
                1.0
            } else {
                0.0
            }
        };
        let old_full = |_: f32, _: f32| 1.0;
        let old_none = |_: f32, _: f32| 0.0;
        let old_half = |x: f32, _: f32| if x >= 4.0 { 1.0 } else { 0.0 };
        assert_eq!(overlap_fraction((16, 16), (8, 8), new, old_full), 1.0);
        assert_eq!(overlap_fraction((16, 16), (8, 8), new, old_none), 0.0);
        let half = overlap_fraction((16, 16), (8, 8), new, old_half);
        assert!(half > 0.45 && half < 0.55, "半重叠应约 0.5: {half}");
    }
}
