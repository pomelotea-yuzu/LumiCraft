//! V3-23 · 排版作品的服务编排。
//!
//! 作品生命周期（新建／列表／打开／提交一步／视图状态／删除）走独立存档
//! （见 [`crate::archive::layout`]），与照片编辑的会话账本彼此独立。工作区切换、
//! 缩放、选择是视图状态，不产生修订。
//!
//! 固定照片来源（设计 §2）：从当前已确认修法解析确切内容身份、方案/修订、
//! 裁后尺寸、输入解释与成像依赖，冻结成 [`PhotoBinding`]。来源随后改版、删版或
//! 同名异图都不改变已放入排版的那份；换片是显式的一步，可撤销。

#![allow(clippy::too_many_lines)]

use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    FrameFraming, FrameTransform, LayoutDocument, LayoutNode, LayoutNodeKind, PendingPhoto,
    PhotoBinding, ROOT_NODE_ID,
};

use crate::archive::{LayoutAssetEntry, LayoutAssetKind, LayoutHistorySnapshot, SourceBinding};
use crate::error::ServiceError;

use crate::EditorService;

/// 稳定作品 ID：时间纳秒 + 单调序列，只增不复用。
pub fn new_layout_asset_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("la{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

/// 一棵树里下一个可用的稳定节点 ID：现有最大 ID + 1。
fn next_node_id(doc: &LayoutDocument) -> u64 {
    fn walk(node: &LayoutNode, max: &mut u64) {
        *max = (*max).max(node.node_id);
        for child in &node.children {
            walk(child, max);
        }
    }
    let mut max = ROOT_NODE_ID;
    walk(&doc.root, &mut max);
    max + 1
}

/// 打开一件作品时返回给服务的完整快照。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOpen {
    pub asset_id: String,
    pub display_name: String,
    pub revision: u64,
    pub document: LayoutDocument,
    pub view_state: String,
    pub history: Option<LayoutHistorySnapshot>,
}

impl EditorService {
    fn layout_archive(&self) -> Result<std::sync::Arc<crate::archive::Archive>, ServiceError> {
        self.archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))
    }

    /// 新建空白排版作品：一笔事务落记录、起始步骤与位置。
    ///
    /// # Errors
    /// 存档未接入、画布尺寸非法或写盘失败时返回稳定错误。
    pub fn layout_create_blank(
        &self,
        canvas_width: u32,
        canvas_height: u32,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        let archive = self.layout_archive()?;
        let asset_id = new_layout_asset_id();
        let document = LayoutDocument::blank(canvas_width, canvas_height);
        archive
            .create_layout_asset(
                &asset_id,
                LayoutAssetKind::Work,
                display_name,
                &document,
                "",
            )
            .map_err(|_| ServiceError::Fault("layout.create"))?;
        Ok(LayoutOpen {
            asset_id,
            display_name: display_name.to_string(),
            revision: 1,
            document,
            view_state: String::new(),
            history: None,
        })
    }

    /// 从已保存的模板新建独立作品：模板里的空框、样式与留用内容原样带入，
    /// 作品此后独立编辑，模板后续改动不影响它。
    ///
    /// # Errors
    /// 模板不存在、存档失败或文档非法时返回稳定错误。
    pub fn layout_create_from_template(
        &self,
        template_id: &str,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        let archive = self.layout_archive()?;
        let template = archive
            .load_layout_asset(template_id)
            .map_err(|_| ServiceError::Fault("layout.template_load"))?
            .ok_or(ServiceError::Fault("layout.template_missing"))?;
        if template.kind != LayoutAssetKind::Template {
            return Err(ServiceError::Fault("layout.not_template"));
        }
        let asset_id = new_layout_asset_id();
        let document = template.document;
        archive
            .create_layout_asset(
                &asset_id,
                LayoutAssetKind::Work,
                display_name,
                &document,
                "",
            )
            .map_err(|_| ServiceError::Fault("layout.create_from_template"))?;
        Ok(LayoutOpen {
            asset_id,
            display_name: display_name.to_string(),
            revision: 1,
            document,
            view_state: String::new(),
            history: None,
        })
    }

    /// 列出作品或模板（不读文档正文）。
    ///
    /// # Errors
    /// 存档查询失败时返回稳定错误。
    pub fn layout_list(
        &self,
        kind: LayoutAssetKind,
    ) -> Result<Vec<LayoutAssetEntry>, ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .list_layout_assets(kind)
            .map_err(|_| ServiceError::Fault("layout.list"))
    }

    /// 打开作品：读回文档、视图状态与可恢复历史；不产生修订。
    ///
    /// # Errors
    /// 作品不存在、文档损坏或存档失败时返回稳定错误。
    pub fn layout_open(&self, asset_id: &str) -> Result<LayoutOpen, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let history = archive
            .load_layout_history(asset_id)
            .map_err(|_| ServiceError::Fault("layout.history"))?;
        Ok(LayoutOpen {
            asset_id: record.asset_id,
            display_name: record.display_name,
            revision: record.revision,
            document: record.document,
            view_state: record.view_state,
            history,
        })
    }

    /// 一步确认：条件写当前修订并追加历史。迟到写按修订拒绝，不覆盖新画面。
    ///
    /// # Errors
    /// 修订过期、文档非法或写盘失败时返回稳定错误；调用方可据此重新读取。
    pub fn layout_commit_step(
        &self,
        asset_id: &str,
        expected_revision: u64,
        display_name: &str,
        document: &LayoutDocument,
        view_state: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                document,
                view_state,
            )
            .map_err(|_| ServiceError::Stale("layout.stale_revision"))
    }

    /// 只更新视图状态（选择、视口），不产生修订与历史。
    ///
    /// # Errors
    /// 存档写盘失败时返回稳定错误。
    pub fn layout_touch_view(&self, asset_id: &str, view_state: &str) -> Result<(), ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .touch_layout_view_state(asset_id, view_state)
            .map_err(|_| ServiceError::Fault("layout.touch_view"))
    }

    /// 删除作品或模板；已发布的库外对象由上层保留，不在此清理。
    ///
    /// # Errors
    /// 存档写盘失败时返回稳定错误。
    pub fn layout_delete(&self, asset_id: &str) -> Result<(), ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .delete_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.delete"))
    }

    /// 从已保存的作品另存一份个人模板：清理照片绑定、待放栏、自动 EXIF 与
    /// 照片专属蒙版，只留用户确认的版式、样式与留用内容。
    ///
    /// `template_id` 为空表示新建，非空表示替换同名模板的新修订（新建一份记录）。
    ///
    /// # Errors
    /// 作品不存在、派生文档非法或存档失败时返回稳定错误。
    pub fn layout_save_as_template(
        &self,
        work_id: &str,
        template_id: &str,
        display_name: &str,
        options: &lumicraft_core::TemplateSaveOptions,
    ) -> Result<(String, lumicraft_core::TemplateDerivation), ServiceError> {
        let archive = self.layout_archive()?;
        let work = archive
            .load_layout_asset(work_id)
            .map_err(|_| ServiceError::Fault("layout.work_load"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let derivation = lumicraft_core::derive_template(&work.document, options);
        derivation
            .document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.template_invalid"))?;
        let id = if template_id.is_empty() {
            new_layout_asset_id()
        } else {
            template_id.to_string()
        };
        if template_id.is_empty() {
            archive
                .create_layout_asset(
                    &id,
                    LayoutAssetKind::Template,
                    display_name,
                    &derivation.document,
                    "",
                )
                .map_err(|_| ServiceError::Fault("layout.template_create"))?;
        } else {
            // 替换已有模板：按当前修订追加一步，产生新修订而不覆盖历史。
            let existing = archive
                .load_layout_asset(&id)
                .map_err(|_| ServiceError::Fault("layout.template_load"))?
                .ok_or(ServiceError::Fault("layout.template_missing"))?;
            archive
                .commit_layout_step(
                    &id,
                    existing.revision,
                    display_name,
                    &derivation.document,
                    &existing.view_state,
                )
                .map_err(|_| ServiceError::Fault("layout.template_replace"))?;
        }
        Ok((id, derivation))
    }

    /// 从当前已确认修法冻结一份照片来源，供「放入排版」使用。
    ///
    /// 记录确切文件内容身份、方案/修订、裁后尺寸、输入解释与成像依赖；随后来源
    /// 改版、删版或同名异图都不改变这份绑定。尚未确认的草稿不得入版。
    ///
    /// # Errors
    /// 无会话、无已确认账本、无绑定或文档非法时返回稳定错误。
    pub fn layout_freeze_current_source(&self) -> Result<PhotoBinding, ServiceError> {
        let state = crate::lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let binding = state
            .binding
            .as_ref()
            .ok_or(ServiceError::Fault("layout.no_binding"))?;
        let document = ledger.confirmed();
        document
            .validate(session.source.effective_size, session.source.source_kind())
            .map_err(|_| ServiceError::Fault("layout.source_document"))?;
        let (crop_width, crop_height) =
            effective_crop_size(document, session.source.effective_size);
        let imaging_deps = document.canonical_parts().join("|");
        Ok(PhotoBinding {
            content_id: binding.sha256.clone(),
            variant_id: state
                .variant
                .as_ref()
                .map(|v| v.variant_id.clone())
                .unwrap_or_default(),
            revision: ledger.revision(),
            crop_width,
            crop_height,
            input_interpretation: format!(
                "{}:{}",
                session.source.effective_size.0, session.source.effective_size.1
            ),
            imaging_deps,
        })
    }

    /// 把一条已冻结来源作为新画框加入作品：一笔确认，返回新修订与节点 ID。
    ///
    /// # Errors
    /// 作品修订过期、来源绑定非法或文档校验失败时返回稳定错误。
    pub fn layout_add_frame(
        &self,
        asset_id: &str,
        expected_revision: u64,
        binding: PhotoBinding,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let node_id = next_node_id(&document);
        document.root.children.push(LayoutNode {
            node_id,
            name: format!("照片框 {node_id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: Some(binding),
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.frame_invalid"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(|_| ServiceError::Stale("layout.stale_revision"))?;
        Ok((revision, node_id))
    }

    /// 在作品里加入一个空照片框（供空白建版后手动加框/模板占位）。
    ///
    /// 空框只在编辑态提示，不入成片；绑定后可再取出景。
    ///
    /// # Errors
    /// 作品修订过期、文档非法或写盘失败时返回稳定错误。
    pub fn layout_add_empty_frame(
        &self,
        asset_id: &str,
        expected_revision: u64,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let node_id = next_node_id(&document);
        document.root.children.push(LayoutNode {
            node_id,
            name: format!("照片框 {node_id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.frame_invalid"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(|_| ServiceError::Stale("layout.stale_revision"))?;
        Ok((revision, node_id))
    }

    /// 把一条待放照片加入作品的待放栏（顺序 = 组图确认顺序或选片可见顺序）。
    ///
    /// # Errors
    /// 作品修订过期或待放栏越界时返回稳定错误。
    pub fn layout_add_pending(
        &self,
        asset_id: &str,
        expected_revision: u64,
        photo: PendingPhoto,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        document.pending.push(photo);
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.pending_invalid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(|_| ServiceError::Stale("layout.stale_revision"))
    }
}

/// 裁后尺寸：有裁剪矩形时取矩形范围，否则用输入有效尺寸。
fn effective_crop_size(document: &lumicraft_core::EditDocument, input: (u32, u32)) -> (u32, u32) {
    match document.crop {
        Some(crop) => (crop.width.max(1), crop.height.max(1)),
        None => input,
    }
}

/// 便捷构造：从一条来源绑定生成待放栏条目（不读像素，只记身份）。
#[must_use]
pub fn pending_from_binding(binding: &SourceBinding, revision: u64, name: &str) -> PendingPhoto {
    PendingPhoto {
        content_id: binding.sha256.clone(),
        variant_id: String::new(),
        revision,
        display_name: name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::LayoutAssetKind;
    use std::path::PathBuf;

    fn service_with_archive(tag: &str) -> (PathBuf, EditorService) {
        let dir = std::env::temp_dir().join(format!(
            "lc-v323-flow-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let service = EditorService::new();
        service.attach_archive(&dir).unwrap();
        (dir, service)
    }

    fn sample_binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 2,
            crop_width: 6000,
            crop_height: 4000,
            input_interpretation: "6000:4000".to_string(),
            imaging_deps: "dep".to_string(),
        }
    }

    #[test]
    fn create_list_open_commit_delete_roundtrip() {
        let (_dir, service) = service_with_archive("lifecycle");
        let created = service.layout_create_blank(1920, 1080, "作品一").unwrap();
        assert_eq!(created.revision, 1);
        assert_eq!(service.layout_list(LayoutAssetKind::Work).unwrap().len(), 1);

        let mut changed = created.document.clone();
        changed.canvas_width = 1280;
        let rev = service
            .layout_commit_step(&created.asset_id, 1, "作品一", &changed, "sel:v1")
            .unwrap();
        assert_eq!(rev, 2);

        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.revision, 2);
        assert_eq!(opened.document.canvas_width, 1280);
        assert_eq!(opened.view_state, "sel:v1");
        assert_eq!(opened.history.unwrap().undo.len(), 1);

        service.layout_delete(&created.asset_id).unwrap();
        assert_eq!(service.layout_list(LayoutAssetKind::Work).unwrap().len(), 0);
    }

    #[test]
    fn add_frame_and_pending_are_confirmed_steps() {
        let (_dir, service) = service_with_archive("frames");
        let created = service.layout_create_blank(800, 600, "作品二").unwrap();
        let (rev, node_id) = service
            .layout_add_frame(&created.asset_id, 1, sample_binding("abc"), "作品二")
            .unwrap();
        assert_eq!(rev, 2);
        assert!(node_id > ROOT_NODE_ID);

        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.frame_ids(), vec![node_id]);
        let frame = opened
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == node_id)
            .unwrap();
        assert!(matches!(frame.kind, LayoutNodeKind::Frame { .. }));

        let binding = SourceBinding::new("/tmp/a.jpg".into(), "deadbeef".to_string());
        let pending = pending_from_binding(&binding, 3, "a.jpg");
        let rev = service
            .layout_add_pending(&created.asset_id, 2, pending, "作品二")
            .unwrap();
        assert_eq!(rev, 3);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.pending.len(), 1);
    }

    #[test]
    fn add_empty_frame_then_bind() {
        let (_dir, service) = service_with_archive("empty-frame");
        let created = service.layout_create_blank(800, 600, "作品").unwrap();
        let (rev, node) = service
            .layout_add_empty_frame(&created.asset_id, 1, "作品")
            .unwrap();
        assert_eq!(rev, 2);
        let opened = service.layout_open(&created.asset_id).unwrap();
        let frame = opened.document.root.children[0].clone();
        match &frame.kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none()),
            _ => panic!(),
        }
        // 空框不入成片由 layout_eval 保证；随后可从正式来源填绑定。
        let (rev2, node2) = service
            .layout_add_frame(&created.asset_id, 2, sample_binding("src"), "作品")
            .unwrap();
        assert_eq!(rev2, 3);
        assert_ne!(node, node2);
    }

    #[test]
    fn stale_revision_cannot_overwrite() {
        let (_dir, service) = service_with_archive("stale");
        let created = service.layout_create_blank(100, 100, "作品三").unwrap();
        let mut changed = created.document.clone();
        changed.canvas_height = 200;
        assert!(
            service
                .layout_commit_step(&created.asset_id, 9, "x", &changed, "")
                .is_err()
        );
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.canvas_height, 100);
    }

    #[test]
    fn save_as_template_strips_private_data() {
        let (_dir, service) = service_with_archive("save-template");
        let work = service.layout_create_blank(800, 600, "带照片作品").unwrap();
        let (rev, _node) = service
            .layout_add_frame(&work.asset_id, 1, sample_binding("private"), "带照片作品")
            .unwrap();
        assert_eq!(rev, 2);
        let (template_id, derivation) = service
            .layout_save_as_template(
                &work.asset_id,
                "",
                "我的边框",
                &lumicraft_core::TemplateSaveOptions::default(),
            )
            .unwrap();
        assert_eq!(derivation.emptied_frames.len(), 1);
        let tpl = service.layout_open(&template_id).unwrap();
        assert_eq!(tpl.document.frame_ids().len(), 1);
        assert!(
            tpl.document
                .frame_ids()
                .contains(&derivation.emptied_frames[0])
        );
        // 模板中画框为空占位、无溯源路径、无待放栏。
        let frame = tpl
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == derivation.emptied_frames[0])
            .unwrap();
        match &frame.kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none()),
            _ => panic!(),
        }
        assert_eq!(tpl.document.pending.len(), 0);
    }

    #[test]
    fn template_creates_independent_work() {
        let (_dir, service) = service_with_archive("template");
        let archive = service.archive_handle().unwrap();
        let mut template_doc = LayoutDocument::blank(640, 480);
        template_doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "占位框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        archive
            .create_layout_asset(
                "tpl",
                LayoutAssetKind::Template,
                "边框模板",
                &template_doc,
                "",
            )
            .unwrap();

        let work = service
            .layout_create_from_template("tpl", "套用作品")
            .unwrap();
        assert_eq!(work.document.frame_ids(), vec![2]);
        // 删除模板后，已建立作品仍可按原版式打开。
        service.layout_delete("tpl").unwrap();
        let opened = service.layout_open(&work.asset_id).unwrap();
        assert_eq!(opened.document.frame_ids(), vec![2]);
    }
}
