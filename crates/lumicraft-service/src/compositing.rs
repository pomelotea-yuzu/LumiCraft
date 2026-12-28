//! C19 · 合成素材的规范解码、有界装配与方案内确认。
//!
//! Core 只认已解码的规范 RGBA 与请求键，不找路径、不读存档。本模块把方案里逐层
//! 引用经受界 provider 解码为规范线性 RGBA、核对规范内容摘要，装配成
//! [`CompositionBinding`]；定位与原字节摘要只追溯，不进身份。素材先核长度／维度
//! 乘法与峰值，再租后分配；隐藏层与零透明度层保留引用但不强制读取。
//!
//! 主体裁切消费者从**确切修订**的唯一 Subject 自动区装配，与局部三项的非中性
//! 筛选分开；坏对象、类型／源／显影不符 fail closed。

use std::fmt::Debug;
use std::sync::Arc;

pub use lumicraft_core::CompositionBinding;
use lumicraft_core::{
    AutoMaskBinding, AutoRegionKind, CompositionAsset, CompositionAssetRef, CompositionStack,
    ExternalError, ImagingSnapshot, LayerContent, RegionGeometry, SubjectCutout,
};

use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::{EditorService, lock};

/// 一份已冻结的合成附件：绑定本体 + 逐素材租约（租约随最后持有者归还）。
#[derive(Debug, Clone)]
pub struct CompositionAttachment {
    pub binding: CompositionBinding,
    #[allow(dead_code, reason = "租约只在持有期内生效，随票移交到最后持有者退出")]
    pub(crate) leases: Vec<Arc<BudgetLease>>,
}

impl PartialEq for CompositionAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}

/// 一份候选层素材：原字节 + 解码后的规范线性 RGBA。
///
/// `content_id` 由解码样点重算，provider 自报的只作提示；服务按重算值核对引用。
/// 宽高、解释／算子版本与来源类型随实解码返回，供重连与装配逐项核同（R12）。
#[derive(Debug, Clone)]
pub struct RawLayerAsset {
    pub width: u32,
    pub height: u32,
    /// 规范线性 RGBA，非预乘，行序左上，长度 = width×height×4。
    pub rgba: Arc<[f32]>,
    /// 原字节 SHA-256，仅追溯。
    pub byte_sha256: String,
    /// 解码采用的解释版本（文件 provider 恒为 `COMPOSITION_INPUT_INTERPRETATION`）。
    pub interpretation: u32,
    /// 解码／归一化算子版本。
    pub operator_version: u32,
    /// 来源类型：`file` 或内建标识；只作身份核对，不进 locator。
    pub source_kind: String,
    /// FIX10：解码样点在持有期占用的预算租约；随素材移交，释放与内存归还同步。
    pub hold: Option<Arc<BudgetLease>>,
}

impl PartialEq for RawLayerAsset {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.rgba == other.rgba
            && self.byte_sha256 == other.byte_sha256
            && self.interpretation == other.interpretation
            && self.operator_version == other.operator_version
            && self.source_kind == other.source_kind
    }
}

impl RawLayerAsset {
    /// 实解码身份是否与引用逐项一致（R12：摘要、宽高、解释、算子、来源）。
    /// 新引用按包含尺寸/解释/算子/来源的完整内容身份核对；旧引用按旧像素摘要加字段核对。
    /// `locator`／`byte_sha256` 只追溯，不参与身份。
    #[must_use]
    pub fn matches_ref(&self, expected: &CompositionAssetRef) -> bool {
        let fields_match = self.width == expected.width
            && self.height == expected.height
            && self.interpretation == expected.interpretation
            && self.operator_version == expected.operator_version
            && self.source_kind == expected_asset_source(expected);
        if !fields_match {
            return false;
        }
        let complete = crate::composition_asset::managed_asset_content_id(
            self.width,
            self.height,
            self.interpretation,
            self.operator_version,
            &self.source_kind,
            &self.rgba,
        );
        if complete.eq_ignore_ascii_case(&expected.content_id) {
            return true;
        }
        let legacy = lumicraft_core::digest_bytes(&canonical_rgba_bytes(&self.rgba));
        legacy.eq_ignore_ascii_case(&expected.content_id)
    }
}

/// 引用对应的来源类型串：内建标识优先，否则为文件。
pub(crate) fn expected_asset_source(reference: &CompositionAssetRef) -> &str {
    if reference.builtin.is_empty() {
        COMPOSITION_SOURCE_FILE
    } else {
        &reference.builtin
    }
}

/// 文件来源类型的稳定串（与内置角标身份里的 `source:` 分支同口径）。
pub(crate) const COMPOSITION_SOURCE_FILE: &str = "file";

/// 素材定位者：产品构建按档库与本机定位，测试按夹具。只给字节与解释线索。
pub trait CompositionAssetProvider: Debug + Send + Sync {
    /// 按层 ID 的规范内容 ID 定位并解码一份素材。
    ///
    /// # Errors
    /// 定位失败、坏文件、超预算或内容摘要不符都用稳定码上报。
    fn load(
        &self,
        layer_id: u32,
        expected_content_id: &str,
        builtin: &str,
        // 该层在确切方案里的素材定位（仅作定位线索，身份仍由解码样点重算核对）。
        locator: &str,
    ) -> Result<RawLayerAsset, ServiceError>;

    /// FIX08/D2：导入外部图片为受管规范素材并生成新引用。测试／内置 provider 不支持。
    ///
    /// # Errors
    /// 该 provider 不支持导入，或源文件／预算／发布失败。
    fn import_asset(
        &self,
        _source: &std::path::Path,
        _display_name: &str,
    ) -> Result<CompositionAssetRef, ServiceError> {
        Err(ServiceError::Fault("composition.import_unsupported"))
    }

    /// 受管素材的共享预算；返回 `None` 的 provider（内建／测试替身）不占外部额度。
    fn budget(&self) -> Option<&crate::budget::ResourceBudget> {
        None
    }
}

impl EditorService {
    /// 从确切快照装配完整合成绑定：主体裁切消费者 + 可见非零层素材。
    ///
    /// 隐藏层／零透明度层保留引用但不强制读取；无任何可见合成依赖时返回 `None`。
    /// 未启用合成或空栈时也返回 `None`，调用方走旧链。
    ///
    /// # Errors
    /// 素材缺失／损坏／内容不符、主体对象坏、源／显影不符或预算不足。
    #[allow(
        clippy::too_many_lines,
        reason = "权威装配按主体消费者、逐层素材与租约三段展开"
    )]
    pub fn resolve_composition_binding(
        &self,
        snapshot: &ImagingSnapshot,
        auto_masks: &[AutoMaskBinding],
        source_extent: (u32, u32),
    ) -> Result<Option<CompositionAttachment>, ServiceError> {
        let Some(stack) = snapshot.composition.as_ref() else {
            return Ok(None);
        };
        if !stack.enabled || stack.is_empty() {
            return Ok(None);
        }
        stack
            .validate()
            .map_err(|_| ServiceError::Fault("composition.stack_invalid"))?;

        // 主体裁切消费者：同修订、唯一有效的 Subject 自动区。
        let subject = if stack.subject_cutout() {
            let region = snapshot
                .local_regions
                .iter()
                .find(|region| {
                    region.enabled
                        && matches!(
                            region.geometry,
                            RegionGeometry::Auto {
                                auto_kind: AutoRegionKind::Subject,
                                ..
                            }
                        )
                })
                .ok_or(ServiceError::Fault("composition.subject_missing"))?;
            let (object_id, inverted, strokes) = match &region.geometry {
                RegionGeometry::Auto {
                    object_id,
                    inverted,
                    strokes,
                    ..
                } => (object_id, *inverted, strokes),
                _ => unreachable!(),
            };
            let binding = auto_masks
                .iter()
                .find(|binding| {
                    binding.kind() == AutoRegionKind::Subject && binding.object_id() == object_id
                })
                .ok_or(ServiceError::Fault("composition.subject_missing"))?;
            let reference = binding.reference();
            if reference.source_hex != snapshot.source.as_hex()
                || reference.develop_key != snapshot.develop_key()
            {
                return Err(ServiceError::Fault("composition.subject_binding"));
            }
            Some(
                SubjectCutout::new(binding, inverted, strokes, source_extent)
                    .map_err(|_| ServiceError::Fault("composition.subject_binding"))?,
            )
        } else {
            None
        };

        // 可见非零层的素材：构建内置角标直接生成，其余走 provider。
        let provider = self
            .composition_provider
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let mut assets = Vec::new();
        let mut leases: Vec<Arc<BudgetLease>> = Vec::new();
        for layer in &stack.layers {
            if !layer.visible || layer.opacity == 0 {
                continue;
            }
            let LayerContent::Image { asset } = &layer.content else {
                continue;
            };
            let (expected, builtin, locator) = (
                &asset.content_id,
                asset.builtin.as_str(),
                asset.locator.as_str(),
            );
            let raw = if builtin == lumicraft_core::BUILTIN_BADGE_ID {
                let samples = lumicraft_core::builtin_badge_rgba();
                RawLayerAsset {
                    width: 128,
                    height: 128,
                    rgba: samples,
                    byte_sha256: String::new(),
                    interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
                    operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
                    source_kind: builtin.to_string(),
                    hold: None,
                }
            } else {
                let provider = provider
                    .as_ref()
                    .ok_or(ServiceError::Fault("composition.provider_unavailable"))?;
                provider.load(layer.id, expected, builtin, locator)?
            };
            // R12：实解码的摘要、宽高、解释／算子版本与来源类型须与引用逐项一致；
            // 同摘要异形状也拒。路径与自报摘要都不采信。
            if !raw.matches_ref(asset) {
                return Err(ServiceError::External(
                    ExternalError::ContentMismatch.to_string(),
                ));
            }
            // 引用身份已经逐项核验；绑定沿用引用身份，保持新旧对象与配方身份一致。
            let RawLayerAsset {
                width,
                height,
                rgba: samples,
                hold,
                ..
            } = raw;
            let pixels = u64::from(width)
                .checked_mul(u64::from(height))
                .and_then(|n| n.checked_mul(4))
                .ok_or(ServiceError::Budget("composition_overflow"))?;
            // FIX10：provider 解码样点已有覆盖同笔预算的持有租约就直接移交，
            // 不为同一份内存重复计费；不匹配（测试替身／独立预算）时当场新租。
            let lease = match hold {
                Some(lease)
                    if lease.covers(self.budget.as_ref(), BudgetKind::External, pixels * 4) =>
                {
                    lease
                }
                _ => Arc::new(self.budget.try_acquire(BudgetKind::External, pixels * 4)?),
            };
            leases.push(lease);
            assets.push(CompositionAsset {
                layer_id: layer.id,
                width,
                height,
                samples,
                content_id: asset.content_id.clone(),
            });
        }

        let binding = CompositionBinding {
            stack: stack.clone(),
            subject,
            assets,
        };
        binding
            .validate()
            .map_err(|_| ServiceError::Fault("composition.binding"))?;
        Ok(Some(CompositionAttachment { binding, leases }))
    }

    /// 只读状态：从确认文档直接核对每层素材与主体依赖，供坏档恢复提示。
    ///
    /// 不等准确帧、不发布预览或出票，也不把坏对象当空覆盖。
    ///
    /// # Errors
    /// 无会话、档库不可用或预算不足。
    pub fn composition_layer_status(
        &self,
    ) -> Result<Vec<CompositionLayerStatusWire>, ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        let bindings: &[AutoMaskBinding] = auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        let mut out = Vec::new();
        let Some(stack) = snapshot.composition.as_ref() else {
            return Ok(out);
        };
        for layer in &stack.layers {
            let mut reason = "ok".to_string();
            if layer.opacity == 0 || !layer.visible {
                reason = "inactive".to_string();
            } else if let LayerContent::Image { asset } = &layer.content {
                if asset.builtin == lumicraft_core::BUILTIN_BADGE_ID {
                    if lumicraft_core::builtin_badge_content_id() != asset.content_id {
                        reason = "composition.content_mismatch".to_string();
                    }
                } else {
                    let provider = self
                        .composition_provider
                        .lock()
                        .ok()
                        .and_then(|guard| guard.clone());
                    match provider {
                        None => reason = "composition.provider_unavailable".to_string(),
                        Some(provider) => {
                            match provider.load(
                                layer.id,
                                &asset.content_id,
                                &asset.builtin,
                                &asset.locator,
                            ) {
                                Ok(raw) => {
                                    if !raw.matches_ref(asset) {
                                        reason = "composition.content_mismatch".to_string();
                                    }
                                }
                                Err(error) => reason = error.stable_code(),
                            }
                        }
                    }
                }
            } else if layer.is_photo() && layer.subject_cutout() {
                let has_subject = bindings.iter().any(|binding| {
                    binding.kind() == AutoRegionKind::Subject
                        && binding.reference().source_hex == snapshot.source.as_hex()
                        && binding.reference().develop_key == snapshot.develop_key()
                });
                if !has_subject {
                    reason = "composition.subject_missing".to_string();
                }
            }
            out.push(CompositionLayerStatusWire {
                layer_id: layer.id,
                is_photo: layer.is_photo(),
                background: layer.background,
                reason,
            });
        }
        Ok(out)
    }

    /// 供隔离测试注入合成素材 provider；产品构建无此安装者。
    #[doc(hidden)]
    pub fn set_composition_provider_for_test(
        &self,
        provider: Arc<dyn CompositionAssetProvider>,
    ) -> Result<(), ServiceError> {
        *lock(&self.composition_provider)? = Some(provider);
        Ok(())
    }

    /// FIX08/D2：把用户选择的外部图片导入为受管规范素材，返回新引用。
    /// 引用只指向已发布、已验字节的受管对象；来源路径不留进引用。
    ///
    /// # Errors
    /// provider 不可用／不支持导入、源文件非法、超预算或发布失败。
    pub fn import_composition_asset(
        &self,
        source: &std::path::Path,
        display_name: &str,
    ) -> Result<CompositionAssetRef, ServiceError> {
        let provider = self
            .composition_provider
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .ok_or(ServiceError::Fault("composition.provider_unavailable"))?;
        provider.import_asset(source, display_name)
    }
}

/// 规范 RGBA 字节：与 `digest_bytes` 共用的稳定布局（类型前缀 + 维度 + f32 位）。
/// `pub(crate)`：正式素材 provider 在落库前复用它核对候选身份，避免两套摘要口径。
pub(crate) fn canonical_rgba_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + samples.len() * 4);
    out.extend_from_slice(b"lumicraft.composition.rgba.v1");
    out.extend_from_slice(
        &u32::try_from(samples.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for value in samples {
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    out
}

/// 右栏素材诊断的只读投影。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionLayerStatusWire {
    pub layer_id: u32,
    pub is_photo: bool,
    pub background: bool,
    /// `ok`／`inactive`／稳定错误码。
    pub reason: String,
}

/// 模板试用确认返回：方案修订与栈内容身份。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionTemplateWire {
    pub revision: u64,
    pub content_identity: String,
}

impl EditorService {
    /// 把一份合成栈写入当前草稿（一次补丁 = 一次可撤销步）。
    ///
    /// 与所有编辑一样经账本草稿 → `commit()` 权威段落地并排队保存；`None` 移除合成段。
    /// 桌面侧模板试用先取栈预览、确认时才调用本方法并提交，取消不写档。
    ///
    /// # Errors
    /// 栈非法、无会话或账本冻结。
    pub fn set_composition(&self, stack: Option<CompositionStack>) -> Result<(), ServiceError> {
        if let Some(stack) = stack.as_ref() {
            stack
                .validate()
                .map_err(|_| ServiceError::Document(lumicraft_core::DocumentError::Malformed))?;
        }
        let mut state = lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(&[crate::gesture::EditPatch::Composition(stack)])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// 把一份图层合成树写入当前草稿（一次补丁 = 一次可撤销步）。
    ///
    /// 与所有编辑一样经账本草稿 → `commit()` 权威段落地并排队保存；`None` 移除树。
    ///
    /// # Errors
    /// 树非法（含与旧平铺栈冲突）、无会话或账本冻结。
    pub fn set_layer_composition(
        &self,
        tree: Option<lumicraft_core::LayerComposition>,
    ) -> Result<(), ServiceError> {
        if let Some(tree) = tree.as_ref() {
            tree.validate()
                .map_err(|_| ServiceError::Document(lumicraft_core::DocumentError::Malformed))?;
        }
        let mut state = lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(&[crate::gesture::EditPatch::LayerComposition(tree)])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// 只改目标素材层的本机定位（同身份重绑）；层身份、内容与其他层不动。
    ///
    /// 兼容入口供隔离测试／无档诊断使用（可能没有完整方案头凭据）。生产命令 MUST 走
    /// [`Self::relink_composition_asset_intent`]，在异步前固定捕获身份并按确切头条件落库（R11）。
    ///
    /// # Errors
    /// 层不存在、无会话或账本冻结。
    pub fn relink_composition_asset(
        &self,
        layer_id: u32,
        locator: &str,
    ) -> Result<(), ServiceError> {
        self.relink_composition_asset_legacy(layer_id, locator)
    }

    /// 无完整方案头时的兼容重绑：验同候选后走强制新修订的普通保存链。
    fn relink_composition_asset_legacy(
        &self,
        layer_id: u32,
        locator: &str,
    ) -> Result<(), ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        let stack = snapshot
            .composition
            .as_ref()
            .filter(|stack| !stack.is_empty())
            .ok_or(ServiceError::Fault("composition.no_stack"))?;
        let target_ref = stack
            .layers
            .iter()
            .find(|layer| layer.id == layer_id)
            .and_then(|layer| match &layer.content {
                LayerContent::Image { asset } => Some(asset.clone()),
                _ => None,
            })
            .ok_or(ServiceError::Fault("composition.layer_not_found"))?;
        if target_ref.builtin != lumicraft_core::BUILTIN_BADGE_ID {
            let provider = self
                .composition_provider
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
                .ok_or(ServiceError::Fault("composition.provider_unavailable"))?;
            let raw = provider.load(
                layer_id,
                &target_ref.content_id,
                &target_ref.builtin,
                locator,
            )?;
            if !raw.matches_ref(&target_ref) {
                return Err(ServiceError::External(
                    ExternalError::ContentMismatch.to_string(),
                ));
            }
        }
        let mut next = stack.clone();
        let mut found = false;
        for layer in &mut next.layers {
            if layer.id == layer_id {
                if let LayerContent::Image { asset } = &mut layer.content {
                    asset.locator = locator.to_string();
                    found = true;
                }
                break;
            }
        }
        if !found {
            return Err(ServiceError::Fault("composition.layer_not_found"));
        }
        next.validate()
            .map_err(|_| ServiceError::Fault("composition.stack_invalid"))?;
        let (binding, variant_id, revision, document, versions) = {
            let state = lock(&self.state)?;
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("composition.no_binding"))?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let mut document = ledger.confirmed().clone();
            document.composition = Some(next);
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let versions = state
                .committed
                .as_ref()
                .map(|snap| snap.versions.clone())
                .ok_or(ServiceError::NotCommitted)?;
            (binding, variant_id, ledger.revision(), document, versions)
        };
        let revision = {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let rev = ledger
                .publish_relocation(document.clone(), revision)
                .map_err(|_| ServiceError::Fault("composition.relink_frozen"))?;
            state.revision = rev;
            rev
        };
        self.enqueue_save_ticket(&binding, &variant_id, revision, &document, &versions);
        Ok(())
    }

    /// FIX08/R11：按**捕获身份**同身份重绑本机定位，维护许可下按确切方案头条件落库。
    ///
    /// `activation`／`variant_id`／`expected_revision`／`revision_token` 全部由调用方在
    /// 异步操作前从权威上下文捕获，服务不回读实时值补齐；验素材用捕获段里受检的目标引用，
    /// 最终核对与条件写处于同一状态仲裁段。只有档库条件写成功后才一起推进账本、确认镜像、
    /// 修订与存档凭据；过期或写失败保持旧头，不先报成功，已冻结票不换附件。
    ///
    /// # Errors
    /// 意图过期、目标层不存在、候选身份不符、档库条件冲突、预算不足或账本冻结。
    pub fn relink_composition_asset_intent(
        &self,
        layer_id: u32,
        locator: &str,
        activation: u64,
        variant_id: &str,
        expected_revision: u64,
        revision_token: &str,
    ) -> Result<(), ServiceError> {
        let admission = self.backup_gate.admit().ok_or(ServiceError::Backup(
            crate::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let (result, reached_write) = self.relink_intent_admitted(
            layer_id,
            locator,
            activation,
            variant_id,
            expected_revision,
            revision_token,
        );
        // V4-03：过期激活或验素材拒绝没有推进确认头，直接释放许可；
        // 进入条件写之后才按真实写入结果结算失败位。
        if reached_write {
            self.backup_gate.settle(admission, result.is_ok());
        } else {
            self.backup_gate.release(admission);
        }
        result
    }

    #[allow(
        clippy::too_many_lines,
        reason = "R11 重连按捕获身份、验素材、条件写与一致发布四段展开，须在同一仲裁段"
    )]
    fn relink_intent_admitted(
        &self,
        layer_id: u32,
        locator: &str,
        activation: u64,
        variant_id: &str,
        expected_revision: u64,
        revision_token: &str,
    ) -> (Result<(), ServiceError>, bool) {
        let mut reached_write = false;
        let result = (|| -> Result<(), ServiceError> {
            // 第一段：在锁内一次性捕获受检对象（绑定／确切方案文档／版本／目标层引用／
            // provider），核对捕获身份；锁外验素材用同一份受检引用，不读实时状态。
            let (binding, document, target_ref, provider) = {
                let state = lock(&self.state)?;
                if state.activation_id != activation {
                    return Err(ServiceError::Stale("activation"));
                }
                let variant = state
                    .variant
                    .as_ref()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                if variant.variant_id != variant_id || variant.revision_token != revision_token {
                    return Err(ServiceError::Stale("revision_token"));
                }
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.revision() != expected_revision || ledger.is_frozen() {
                    return Err(ServiceError::Stale("revision"));
                }
                let binding = state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("composition.no_binding"))?;
                if state.committed.is_none() {
                    return Err(ServiceError::NotCommitted);
                }
                let document = ledger.confirmed().clone();
                let stack = document
                    .composition
                    .as_ref()
                    .filter(|stack| !stack.is_empty())
                    .ok_or(ServiceError::Fault("composition.no_stack"))?;
                let target_ref = stack
                    .layers
                    .iter()
                    .find(|layer| layer.id == layer_id)
                    .and_then(|layer| match &layer.content {
                        LayerContent::Image { asset } => Some(asset.clone()),
                        _ => None,
                    })
                    .ok_or(ServiceError::Fault("composition.layer_not_found"))?;
                let provider = self
                    .composition_provider
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone());
                (binding, document, target_ref, provider)
            };

            // 锁外验候选：按捕获的目标引用逐项核同（摘要、宽高、解释、算子、来源），
            // 同摘要异形状也拒；内建角标不接受外部重绑。验过的同一份字节摘要随定位落库。
            let verified_sha256 = if target_ref.builtin == lumicraft_core::BUILTIN_BADGE_ID {
                None
            } else {
                let provider =
                    provider.ok_or(ServiceError::Fault("composition.provider_unavailable"))?;
                let raw = provider.load(
                    layer_id,
                    &target_ref.content_id,
                    &target_ref.builtin,
                    locator,
                )?;
                if !raw.matches_ref(&target_ref) {
                    return Err(ServiceError::External(
                        ExternalError::ContentMismatch.to_string(),
                    ));
                }
                Some(raw.byte_sha256)
            };

            // 只在目标层换定位与已验字节追溯；成像身份与其他层不动。
            let mut next = document.composition.clone().unwrap_or_default();
            let mut found = false;
            for layer in &mut next.layers {
                if layer.id == layer_id {
                    if let LayerContent::Image { asset } = &mut layer.content {
                        asset.locator = locator.to_string();
                        if let Some(sha) = &verified_sha256 {
                            asset.byte_sha256.clone_from(sha);
                        }
                        found = true;
                    }
                    break;
                }
            }
            if !found {
                return Err(ServiceError::Fault("composition.layer_not_found"));
            }
            next.validate()
                .map_err(|_| ServiceError::Fault("composition.stack_invalid"))?;
            let mut next_document = document;
            next_document.composition = Some(next);
            let new_revision = expected_revision.saturating_add(1);

            // 第二段：同一锁内按确切方案头条件写档库，成功后一起推进账本／镜像／凭据。
            // 档库同步落库（不进普通保存队列），避免"先报成功再异步失败"与镜像-头不一致。
            let mut state = lock(&self.state)?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &next_document,
                new_revision,
            );
            reached_write = true;
            let saved = archive.save_exact_variant_checked(
                &binding,
                variant_id,
                expected_revision,
                revision_token,
                new_revision,
                &next_document,
                &snapshot.versions,
            )?;
            // 条件写成功后的推进不可失败地整体完成；账本 publish_relocation 保留 content_key、
            // 不推进渲染代次（locator 不进成像身份），但持久化新文档并写历史。
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let published = ledger
                .publish_relocation(next_document.clone(), expected_revision)
                .map_err(|_| ServiceError::Fault("composition.relink_frozen"))?;
            if published != new_revision {
                return Err(ServiceError::Fault("composition.relink_revision"));
            }
            state.revision = published;
            if let Some(variant) = state.variant.as_mut() {
                variant.revision_token = saved.revision_token;
            }
            state.committed = Some(snapshot);
            Ok(())
        })();
        (result, reached_write)
    }

    /// 模板试用预览：返回展开后的栈（独立层），试用本身不写档。
    #[must_use]
    pub fn preview_photo_card_template(subject_cutout: bool) -> CompositionStack {
        lumicraft_core::expand_template(lumicraft_core::TEMPLATE_PHOTO_CARD, subject_cutout)
            .unwrap_or_default()
    }

    /// 应用「照片卡片」模板到当前方案草稿：展开为独立层，确认时一次提交。
    ///
    /// 应用时明确是否启用主体裁切；模板取消不写档，重开不重新套用模板。
    /// `subject_cutout` 为真但当前方案没有确认主体时，确认阶段由绑定解析 fail closed。
    ///
    /// # Errors
    /// 模板未知、栈非法、无会话或账本冻结。
    pub fn apply_photo_card_template(
        &self,
        subject_cutout: bool,
    ) -> Result<CompositionTemplateWire, ServiceError> {
        let stack =
            lumicraft_core::expand_template(lumicraft_core::TEMPLATE_PHOTO_CARD, subject_cutout)
                .map_err(|_| ServiceError::Fault("composition.template"))?;
        let identity = stack.content_identity();
        self.set_composition(Some(stack))?;
        Ok(CompositionTemplateWire {
            revision: self.revision().unwrap_or(0),
            content_identity: identity,
        })
    }
}
