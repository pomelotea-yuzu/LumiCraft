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
    AutoMaskBinding, AutoRegionKind, CompositionAsset, CompositionStack, ExternalError,
    ImagingSnapshot, LayerContent, RegionGeometry, SubjectCutout,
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
#[derive(Debug, Clone, PartialEq)]
pub struct RawLayerAsset {
    pub width: u32,
    pub height: u32,
    /// 规范线性 RGBA，非预乘，行序左上，长度 = width×height×4。
    pub rgba: Arc<[f32]>,
    /// 原字节 SHA-256，仅追溯。
    pub byte_sha256: String,
}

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
            let (expected, builtin, locator) = match &layer.content {
                LayerContent::Image { asset } => (
                    &asset.content_id,
                    asset.builtin.as_str(),
                    asset.locator.as_str(),
                ),
                _ => continue,
            };
            let raw = if builtin == lumicraft_core::BUILTIN_BADGE_ID {
                let samples = lumicraft_core::builtin_badge_rgba();
                let content_id = lumicraft_core::builtin_badge_content_id();
                if &content_id != expected {
                    return Err(ServiceError::External(
                        ExternalError::ContentMismatch.to_string(),
                    ));
                }
                RawLayerAsset {
                    width: 128,
                    height: 128,
                    rgba: samples,
                    byte_sha256: String::new(),
                }
            } else {
                let provider = provider
                    .as_ref()
                    .ok_or(ServiceError::Fault("composition.provider_unavailable"))?;
                provider.load(layer.id, expected, builtin, locator)?
            };
            // 解码样点的规范摘要与栈内引用必须一致；路径与自报摘要都不采信。
            let samples = raw.rgba;
            let canonical = lumicraft_core::digest_bytes(&canonical_rgba_bytes(&samples));
            if canonical != *expected {
                return Err(ServiceError::External(
                    ExternalError::ContentMismatch.to_string(),
                ));
            }
            let pixels = u64::from(raw.width)
                .checked_mul(u64::from(raw.height))
                .and_then(|n| n.checked_mul(4))
                .ok_or(ServiceError::Budget("composition_overflow"))?;
            let lease = Arc::new(self.budget.try_acquire(BudgetKind::External, pixels * 4)?);
            leases.push(lease);
            assets.push(CompositionAsset {
                layer_id: layer.id,
                width: raw.width,
                height: raw.height,
                samples,
                content_id: canonical,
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
                                    let canonical = lumicraft_core::digest_bytes(
                                        &canonical_rgba_bytes(&raw.rgba),
                                    );
                                    if canonical != asset.content_id {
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

    /// 只改目标素材层的本机定位（同身份重绑）；层身份、内容与其他层不动。
    ///
    /// 走草稿补丁 → 确认 → 保存的权威链；内容不符由 `resolve_composition_binding`
    /// 在下次装配时 fail closed，重绑不静默改身份。
    ///
    /// # Errors
    /// 层不存在、无会话或账本冻结。
    pub fn relink_composition_asset(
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
        // C29/R10：候选必须在改档前经正式 provider 验同——按新定位解码，重算内容身份与
        // 目标层引用一致；错件即时拒绝，原定位／追溯信息不动。
        let target = stack
            .layers
            .iter()
            .find(|layer| layer.id == layer_id)
            .and_then(|layer| match &layer.content {
                LayerContent::Image { asset } => {
                    Some((asset.content_id.clone(), asset.builtin.clone()))
                }
                _ => None,
            })
            .ok_or(ServiceError::Fault("composition.layer_not_found"))?;
        if target.1 != lumicraft_core::BUILTIN_BADGE_ID {
            let provider = self
                .composition_provider
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
                .ok_or(ServiceError::Fault("composition.provider_unavailable"))?;
            provider.load(layer_id, &target.0, &target.1, locator)?;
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
        // locator 不进成像身份，普通 commit 会判同值而不落档。这里走"同身份换定位"的
        // 强制新修订：保留 content_key、不推进渲染代次，但持久化新文档并写账本。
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
