//! V4-13 · 风格目录当前照片小图：只读候选渲染、按身份缓存与有界租约。
//!
//! 小图从当前已确认快照派生候选（预设默认/所选参数、LUT 按加入或换表），使用有界
//! 适窗目标调用与正式预览同一份 `render_document_work`；缓存键含档库代次、激活、
//! 版本、确认文档内容身份、条目/选项、尺寸与输出色彩，缺件不缓存（重连后自然新鲜）。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use lumicraft_core::RenderTarget;

use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;
use crate::{EditorService, lock};

/// 默认小图长边（适窗有界目标）。
pub const THUMB_DEFAULT_EDGE: u32 = 192;
pub const THUMB_MIN_EDGE: u32 = 64;
pub const THUMB_MAX_EDGE: u32 = 512;
/// 缓存上限：条目数与总字节；超限按最旧条目淘汰。
const CACHE_MAX_ENTRIES: usize = 512;
const CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;

/// 小图请求：条目身份 + 相应入口的默认/显式选择。
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleThumbRequest {
    pub item_id: String,
    #[serde(default)]
    pub lut_action: Option<String>,
    #[serde(default)]
    pub lut_entry_id: Option<u32>,
    #[serde(default)]
    pub lut_interpretation: Option<String>,
    #[serde(default)]
    pub lut_strength_percent: Option<u8>,
    #[serde(default)]
    pub preset_keys: Option<Vec<String>>,
    #[serde(default)]
    pub size: Option<u32>,
}

/// 小图回执（base64 PNG + 载荷租约令牌）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleThumbnail {
    pub token: u64,
    pub key: String,
    pub png_base64: String,
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
struct CachedImage {
    seq: u64,
    png: Arc<Vec<u8>>,
    width: u32,
    height: u32,
}

/// 有界小图缓存（LRU 语义按序号淘汰）。
#[derive(Debug, Default)]
pub struct StyleThumbCache {
    entries: HashMap<String, CachedImage>,
    order: VecDeque<(u64, String)>,
    next_seq: u64,
    bytes: usize,
}

impl StyleThumbCache {
    fn get(&mut self, key: &str) -> Option<(Arc<Vec<u8>>, u32, u32)> {
        self.next_seq += 1;
        let seq = self.next_seq;
        let entry = self.entries.get_mut(key)?;
        entry.seq = seq;
        let (png, width, height) = (Arc::clone(&entry.png), entry.width, entry.height);
        self.order.push_back((seq, key.to_string()));
        Some((png, width, height))
    }

    fn insert(&mut self, key: String, png: Arc<Vec<u8>>, width: u32, height: u32) {
        self.next_seq += 1;
        let seq = self.next_seq;
        let added = png.len();
        if let Some(old) = self.entries.insert(
            key.clone(),
            CachedImage {
                seq,
                png,
                width,
                height,
            },
        ) {
            self.bytes = self.bytes.saturating_sub(old.png.len());
        }
        self.bytes = self.bytes.saturating_add(added);
        self.order.push_back((seq, key));
        self.evict();
    }

    fn evict(&mut self) {
        while self.entries.len() > CACHE_MAX_ENTRIES || self.bytes > CACHE_MAX_BYTES {
            let Some((seq, key)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&key).is_some_and(|entry| entry.seq == seq)
                && let Some(removed) = self.entries.remove(&key)
            {
                self.bytes = self.bytes.saturating_sub(removed.png.len());
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// 当前驻留条目数（诊断/测试）。
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 是否为空（诊断/测试）。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 解析条目身份为类别与底层 ID。
fn split_item(item_id: &str) -> Result<(&str, &str), ServiceError> {
    match item_id.split_once(':') {
        Some((kind, rest)) if !rest.is_empty() => Ok((kind, rest)),
        _ => Err(ServiceError::Fault("style.item_id")),
    }
}

fn resolve_edge(requested: Option<u32>) -> u32 {
    requested
        .unwrap_or(THUMB_DEFAULT_EDGE)
        .clamp(THUMB_MIN_EDGE, THUMB_MAX_EDGE)
}

impl EditorService {
    /// 生成或复用当前照片的小图。失败（缺件、空选择、预算不足）不写缓存。
    ///
    /// # Errors
    ///
    /// 无会话、条目不存在、候选为空、资源不可用、预算不足或渲染失败。
    #[allow(
        clippy::too_many_lines,
        reason = "小图入口按解析候选、查缓存、同键合并与渲染编码顺序展开，集中便于核对身份"
    )]
    pub fn style_thumbnail(&self, req: &StyleThumbRequest) -> Result<StyleThumbnail, ServiceError> {
        let edge = resolve_edge(req.size);
        let (session, base_doc, revision, activation_id, variant_id, archive_epoch) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (
                session,
                ledger.confirmed().clone(),
                ledger.revision(),
                state.activation_id,
                state
                    .variant
                    .as_ref()
                    .map_or_else(String::new, |variant| variant.variant_id.clone()),
                self.archive_epoch.load(Ordering::SeqCst),
            )
        };
        let (kind, rest) = split_item(&req.item_id)?;
        let (candidate_doc, option_key) = match kind {
            "preset" | "builtin" => {
                let record = self.load_preset(if kind == "builtin" {
                    &req.item_id
                } else {
                    rest
                })?;
                let patch = match req.preset_keys.as_ref() {
                    Some(keys) => crate::trial::project(&record, keys, false)?,
                    None => match record.default_keys.as_deref() {
                        Some(keys) => crate::trial::project(&record, keys, false)?,
                        None => crate::trial::project(&record, &[], true)?,
                    },
                };
                if patch.entries.is_empty()
                    && patch.local_lut.is_none()
                    && patch.film.is_none()
                    && patch.light_color.is_none()
                    && patch.creative_style.is_none()
                {
                    return Err(ServiceError::Fault("style.thumb.empty"));
                }
                let outcome = crate::style_preflight::merge_effective(
                    &base_doc,
                    &patch,
                    &base_doc,
                    session.source.source_kind(),
                    session.source.effective_size,
                )?;
                let selection = match req.preset_keys.as_ref() {
                    Some(keys) => {
                        let mut keys = keys.clone();
                        keys.sort();
                        keys.join(",")
                    }
                    None => match record.default_keys.as_ref() {
                        Some(keys) => format!("default:{}", keys.join(",")),
                        None => "all".to_string(),
                    },
                };
                (
                    outcome.document,
                    format!(
                        "{}:{}:{}:{}",
                        kind,
                        record.id,
                        crate::preset::patch_fingerprint(&record.patch),
                        selection
                    ),
                )
            }
            "lut" => {
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                let asset = archive
                    .lut_asset(rest)?
                    .ok_or(ServiceError::Fault("style.item_missing"))?;
                let (stack, _) = crate::lut_stack::working_stack(&base_doc);
                let target_entry = req
                    .lut_entry_id
                    .and_then(|id| stack.entries.iter().find(|entry| entry.id == id));
                let action = req
                    .lut_action
                    .clone()
                    .unwrap_or_else(|| crate::lut_stack::ACTION_APPEND.to_string());
                let interpretation = req
                    .lut_interpretation
                    .clone()
                    .or_else(|| target_entry.map(|entry| entry.interpretation.clone()))
                    .unwrap_or_else(|| lumicraft_core::LOCAL_LUT_INTERPRETATION.to_string());
                let strength = req
                    .lut_strength_percent
                    .or_else(|| target_entry.map(|entry| entry.strength_percent))
                    .unwrap_or(100);
                let doc = crate::lut_stack::apply_lut_edit(
                    &base_doc,
                    &asset.content_sha256,
                    &interpretation,
                    strength,
                    &action,
                    req.lut_entry_id,
                )?;
                (
                    doc,
                    format!(
                        "lut:{}:{}:{}:{}:{}:{}",
                        asset.asset_id,
                        asset.content_sha256,
                        action,
                        req.lut_entry_id
                            .map_or_else(String::new, |id| id.to_string()),
                        interpretation,
                        strength
                    ),
                )
            }
            _ => return Err(ServiceError::Fault("style.item_id")),
        };
        let source_hex = session.source.identity.as_hex();
        let key = format!(
            "{archive_epoch}|{activation_id}|{variant_id}|{source_hex}|{}|{revision}|{option_key}|{edge}|srgb",
            base_doc.content_key()
        );
        if let Some((png, width, height)) = lock(&self.style_thumb_cache)?.get(&key) {
            return self.issue_thumbnail(key.clone(), png.as_ref(), width, height);
        }
        // 同键合并：并发重复请求按 key 串行，后到者命中已写缓存。
        let key_lock = {
            let mut locks = lock(&self.style_thumb_locks)?;
            Arc::clone(
                locks
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(Mutex::new(()))),
            )
        };
        let result = {
            let _guard = key_lock
                .lock()
                .map_err(|_| ServiceError::Fault("style.thumb.lock"))?;
            if let Some((png, width, height)) = lock(&self.style_thumb_cache)?.get(&key) {
                self.issue_thumbnail(key.clone(), png.as_ref(), width, height)
            } else {
                let (mut work, hdr, _permit) = self.render_document_work_background(
                    &format!("style-thumb:{key}"),
                    &session,
                    &candidate_doc,
                    revision,
                    RenderTarget::Fit {
                        width: edge,
                        height: edge,
                    },
                    &[],
                )?;
                if hdr {
                    lumicraft_io::map_hdr_output(
                        &mut work.image,
                        lumicraft_io::HdrOutput::Sdr(lumicraft_io::OutputColor::Srgb),
                    );
                }
                let width = work.image.width();
                let height = work.image.height();
                let srgb = lumicraft_io::to_srgb8(&work.image, lumicraft_io::AlphaHandling::Keep);
                let png = Arc::new(lumicraft_io::encode_png(&srgb).map_err(ServiceError::Io)?);
                lock(&self.style_thumb_cache)?.insert(key.clone(), Arc::clone(&png), width, height);
                self.issue_thumbnail(key.clone(), png.as_ref(), width, height)
            }
        };
        if let Ok(mut locks) = self.style_thumb_locks.lock() {
            locks.remove(&key);
        }
        result
    }

    fn issue_thumbnail(
        &self,
        key: String,
        png: &[u8],
        width: u32,
        height: u32,
    ) -> Result<StyleThumbnail, ServiceError> {
        let bytes = png.len();
        let lease: BudgetLease = self.budget.try_acquire(
            BudgetKind::IpcCopy,
            u64::try_from(bytes).unwrap_or(u64::MAX),
        )?;
        let token = self.style_thumb_seq.fetch_add(1, Ordering::SeqCst);
        lock(&self.style_thumb_leases)?.insert(token, lease);
        Ok(StyleThumbnail {
            token,
            key,
            png_base64: crate::preset::base64(png),
            bytes,
            width,
            height,
        })
    }

    /// 前端收取或丢弃载荷后归还租约；重复归还返回 `false`。
    pub fn release_style_thumbnail(&self, token: u64) -> bool {
        match self.style_thumb_leases.lock() {
            Ok(mut map) => map.remove(&token).is_some(),
            Err(_) => false,
        }
    }

    /// 在途小图载荷数（测试/诊断用）。
    #[must_use]
    pub fn style_thumbnail_outstanding(&self) -> usize {
        self.style_thumb_leases.lock().map_or(0, |map| map.len())
    }

    /// 清空小图缓存（重连/重绑/导入后可调用，确保依赖变化立即反映）。
    pub fn clear_style_thumbnails(&self) {
        if let Ok(mut cache) = self.style_thumb_cache.lock() {
            cache.clear();
        }
    }
}
