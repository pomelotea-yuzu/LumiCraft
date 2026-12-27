// 源码模块边界整理 · 服务批：预设捕获与本机资源入口。
use super::{
    AdjustmentPatch, EditorService, Ordering, PresetListEntry, PresetRecord, PresetThumb,
    ServiceError, lock, patch, preset,
};

impl EditorService {
    /// 从**一次**服务端确认态快照捕获按项补丁。同步与预设只走这一个入口。
    ///
    /// 激活／上下文令牌可选；传入时先在同一状态锁内核对，过期请求不得读到新图的编辑。
    ///
    /// # Errors
    ///
    /// 没有会话、令牌过期、空项／表外 key，或确认文档不合法。
    pub fn capture_confirmed_patch(
        &self,
        keys: &[String],
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<AdjustmentPatch, ServiceError> {
        let state = lock(&self.state)?;
        if activation.is_some_and(|value| value != state.activation_id) {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if edit_context.is_some_and(|value| value != ledger.edit_context()) {
            return Err(ServiceError::Stale("edit_context"));
        }
        let selected = patch::select_keys(keys)?;
        Ok(patch::capture(ledger.confirmed(), &selected))
    }

    /// 按显式 LUT 选择投影并冻结一个补丁；未选不写分支，选中非零引用时验资源。
    ///
    /// # Errors
    ///
    /// 归属不符、key 非法或所选资源不可用。
    pub fn capture_patch_with_lut(
        &self,
        keys: &[String],
        lut: crate::patch::LutPatchSelection,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<AdjustmentPatch, ServiceError> {
        let state = lock(&self.state)?;
        if activation.is_some_and(|value| value != state.activation_id) {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if edit_context.is_some_and(|value| value != ledger.edit_context()) {
            return Err(ServiceError::Stale("edit_context"));
        }
        let selected = patch::select_keys(keys).unwrap_or_default();
        let mut outcome = patch::capture(ledger.confirmed(), &selected);
        let local_lut = patch::capture_lut(ledger.confirmed(), lut);
        if local_lut.is_some() {
            outcome.format_version = crate::patch::PATCH_FORMAT_VERSION_V2;
            outcome.local_lut = local_lut;
        }
        crate::patch::set_capture_version(&mut outcome);
        drop(state);
        self.verify_patch_resources(&outcome)?;
        Ok(outcome)
    }

    /// 按显式选择投影一个含标量/LUT/胶片的补丁；三类共用同一份键表。
    ///
    /// 胶片键投影整个胶片段，未选不写；只标量时可退化为旧信封。
    ///
    /// # Errors
    ///
    /// 归属不符、key 非法或所选资源不可用。
    pub fn capture_patch_typed(
        &self,
        keys: &[String],
        lut: crate::patch::LutPatchSelection,
        film: &crate::patch::FilmPatchSelection,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<AdjustmentPatch, ServiceError> {
        let state = lock(&self.state)?;
        if activation.is_some_and(|value| value != state.activation_id) {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if edit_context.is_some_and(|value| value != ledger.edit_context()) {
            return Err(ServiceError::Stale("edit_context"));
        }
        let scalar_keys: Vec<String> = keys
            .iter()
            .filter(|key| {
                key.as_str() != crate::patch::LUT_PATCH_KEY
                    && !lumicraft_core::FILM_SELECT_KEYS.contains(&key.as_str())
                    && !lumicraft_core::CREATIVE_STYLE_SELECT_KEYS.contains(&key.as_str())
                    && !lumicraft_core::light_color_keys::ALL.contains(&key.as_str())
            })
            .cloned()
            .collect();
        let light_keys: Vec<String> = keys
            .iter()
            .filter(|key| lumicraft_core::light_color_keys::ALL.contains(&key.as_str()))
            .cloned()
            .collect();
        let creative_keys: Vec<String> = keys
            .iter()
            .filter(|key| lumicraft_core::CREATIVE_STYLE_SELECT_KEYS.contains(&key.as_str()))
            .cloned()
            .collect();
        let selected = if scalar_keys.is_empty() {
            Vec::new()
        } else {
            patch::select_keys(&scalar_keys)?
        };
        patch::select_film_keys(&film.keys)?;
        let mut outcome = patch::capture(ledger.confirmed(), &selected);
        let local_lut = patch::capture_lut(ledger.confirmed(), lut);
        let film_patch = patch::capture_film(ledger.confirmed(), film);
        let light_patch = patch::capture_light(ledger.confirmed(), &light_keys)?;
        let creative_patch = patch::capture_creative_style(ledger.confirmed(), &creative_keys);
        // V3-09：有光色项时进 v4 信封；其它分支可共存。
        if let Some(light) = light_patch {
            outcome.format_version = crate::patch::PATCH_FORMAT_VERSION_V4;
            outcome.light_color = Some(light);
            outcome.local_lut = local_lut;
            outcome.film = film_patch;
        } else if film_patch.is_some() {
            outcome.format_version = crate::patch::PATCH_FORMAT_VERSION_V3;
            outcome.local_lut = local_lut;
            outcome.film = film_patch;
        } else if local_lut.is_some() {
            outcome.format_version = crate::patch::PATCH_FORMAT_VERSION_V2;
            outcome.local_lut = local_lut;
        }
        // V3-20：创意风格分支可与其它分支共存；有它时用最高 v6 信封。
        if let Some(creative) = creative_patch {
            outcome.format_version = crate::patch::PATCH_FORMAT_VERSION_V6;
            outcome.creative_style = Some(creative);
        }
        // V4-13：全图 LUT 序列使用 v7 信封（可带其它分支）。
        crate::patch::set_capture_version(&mut outcome);
        drop(state);
        self.verify_patch_resources(&outcome)?;
        Ok(outcome)
    }

    /// 命名保存确认编辑，显式带 LUT 与胶片选择。
    ///
    /// # Errors
    ///
    /// 投影或资源校验失败、未接入存档、名称非法或重名。
    pub fn save_preset_typed(
        &self,
        name: &str,
        keys: &[String],
        lut: crate::patch::LutPatchSelection,
        film: &crate::patch::FilmPatchSelection,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<PresetRecord, ServiceError> {
        let patch = self.capture_patch_typed(keys, lut, film, activation, edit_context)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.create_preset(name, &patch)?)
    }

    /// 命名保存确认编辑，显式带 LUT 选择；只存引用不复制表。
    ///
    /// # Errors
    ///
    /// 投影或资源校验失败、未接入存档、名称非法或重名。
    pub fn save_preset_with_lut(
        &self,
        name: &str,
        keys: &[String],
        lut: crate::patch::LutPatchSelection,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<PresetRecord, ServiceError> {
        let patch = self.capture_patch_with_lut(keys, lut, activation, edit_context)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.create_preset(name, &patch)?)
    }

    /// 命名保存当前确认编辑的所选参数。不写照片修订，也不进当前保存队列。
    ///
    /// # Errors
    ///
    /// 捕获失败、未接入存档、名称非法或重名。
    pub fn save_preset(
        &self,
        name: &str,
        keys: &[String],
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<PresetRecord, ServiceError> {
        let patch = self.capture_confirmed_patch(keys, activation, edit_context)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.create_preset(name, &patch)?)
    }

    /// 预设目录；坏项按条标不可用，不清库也不封照片存档。
    ///
    /// # Errors
    ///
    /// 未接入存档或 SQL 失败。
    pub fn list_presets(&self) -> Result<Vec<PresetListEntry>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.list_presets()?)
    }

    /// 读取一条可用预设。
    ///
    /// # Errors
    ///
    /// 未接入存档、条目不存在或条目损坏。
    pub fn load_preset(&self, id: &str) -> Result<PresetRecord, ServiceError> {
        // V4-13：内置风格用稳定身份 `builtin:<key>` 走同一试用与预览选择路径。
        if let Some(key) = id.strip_prefix("builtin:") {
            let patch = crate::style_catalog::builtin_patch(key)
                .ok_or(ServiceError::Fault("style.item_missing"))?;
            let name = crate::style_catalog::builtin_name(key)
                .unwrap_or("内置风格")
                .to_string();
            return Ok(PresetRecord {
                id: id.to_string(),
                name,
                patch,
                default_keys: None,
            });
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.load_preset(id)?)
    }

    /// 参考小图：只按预设补丁与内容指纹出图，不读当前照片。
    /// 返回的载荷受 `IpcCopy` 租约保护，直到前端显式归还。
    ///
    /// # Errors
    ///
    /// 条目不存在、指纹不符、补丁不能作用于普通参考图或预算不足。
    pub fn preset_thumbnail(&self, id: &str, patch_id: &str) -> Result<PresetThumb, ServiceError> {
        let record = self.load_preset(id)?;
        let fingerprint = preset::patch_fingerprint(&record.patch);
        if fingerprint != patch_id {
            return Err(ServiceError::Stale("preset.patch"));
        }
        let (png, lease) = preset::render_reference_thumbnail(&record.patch, &self.budget)?;
        let token = self.preset_thumb_seq.fetch_add(1, Ordering::SeqCst);
        lock(&self.preset_thumbs)?.insert(token, lease);
        Ok(PresetThumb {
            token,
            patch_id: fingerprint,
            png_base64: preset::base64(&png),
            bytes: png.len(),
        })
    }

    /// 前端已收取／丢弃载荷后归还 IPC 租约；重复归还返回 `false`。
    pub fn release_preset_thumbnail(&self, token: u64) -> bool {
        match self.preset_thumbs.lock() {
            Ok(mut map) => map.remove(&token).is_some(),
            Err(_) => false,
        }
    }

    /// 在途小图载荷数；压力测试用它确认关闭／重开不增加工作位。
    #[must_use]
    pub fn preset_thumbnail_outstanding(&self) -> usize {
        self.preset_thumbs.lock().map_or(0, |map| map.len())
    }
}
