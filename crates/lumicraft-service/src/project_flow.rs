//! C27 D1–D4 · 项目保存／恢复、浏览状态持久化与原片定位的服务编排。
//!
//! 项目只为组图保存浏览状态：成员有序快照、星标与上次位置。每图方案仍在 C26 真值里。
//! 所有会失败的工作（验源、解码、读档）都在状态锁外先做完；条件 SQL 成功后才一次性发布
//! 工作区与会话，观察者看不到新会话配旧状态的拼装态。
//!
//! 每个公开入口的失败都用稳定 `ServiceError` 码返回，逐方法 `# Errors` 不作机械铺陈。
#![allow(clippy::missing_errors_doc, clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use super::{
    EditorService, OpenInfo, ServiceError, SourceBinding, Workspace, WorkspaceEntry, lock, verify,
};
use crate::archive::{
    NewProjectMember, ProjectListEntry, ProjectMemberRecord, ProjectRecord, ProjectState,
    Relocation,
};

/// 项目操作的统一回执：工作区线 + 列表项，前端只拿稳定 ID 与展示字段。
#[derive(Debug, Clone)]
pub struct ProjectWire {
    pub workspace: serde_json::Value,
    pub project_id: String,
    pub display_name: String,
}

fn new_project_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("j{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

fn new_member_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("m{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

/// 默认显示名：目录来源用目录名；同目录手选也用共同父目录名；其余"未命名项目"。
fn derive_display_name(root: Option<&Path>, entries: &[WorkspaceEntry]) -> String {
    if let Some(root) = root
        && let Some(name) = root.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    if !entries.is_empty() {
        let mut common = entries[0].path.parent().map(Path::to_path_buf);
        for entry in &entries[1..] {
            let p = entry.path.parent();
            common = match (common, p) {
                (Some(a), Some(b)) if a == b => Some(a),
                _ => None,
            };
            if common.is_none() {
                break;
            }
        }
        if let Some(dir) = common
            && let Some(name) = dir.file_name()
        {
            return name.to_string_lossy().into_owned();
        }
    }
    "未命名项目".to_string()
}

/// 判断临时组是否共享一个父目录，且该目录可作重定位根（同目录手选可定位，R01）。
fn shared_root(entries: &[WorkspaceEntry]) -> Option<PathBuf> {
    if entries.is_empty() {
        return None;
    }
    let first = entries[0].path.parent()?.to_path_buf();
    for entry in &entries[1..] {
        if entry.path.parent()? != first {
            return None;
        }
    }
    Some(first)
}

/// 单个成员在新根下的重连判定；预检与提交共用同一规则、结果码与原因。
struct RelocationCheck {
    member_id: String,
    display_name: String,
    relative_path: Option<String>,
    /// `match`（可迁移） / `needs_identity`（缺旧身份摘要，需另行建立）/
    /// `mismatch`（同名异内容）/ `no_candidate`（缺相对路径或文件不可读）。
    outcome: &'static str,
    reason: Option<String>,
    new_binding: Option<SourceBinding>,
}

fn check_relocation_member(
    member: &ProjectMemberRecord,
    root: &Path,
    max_bytes: u64,
) -> RelocationCheck {
    let relative_path = member
        .rel_path
        .as_ref()
        .map(|path| path.to_string_lossy().to_string());
    let base = |outcome: &'static str,
                reason: Option<String>,
                new_binding: Option<SourceBinding>| RelocationCheck {
        member_id: member.member_id.clone(),
        display_name: member.display_name.clone(),
        relative_path: relative_path.clone(),
        outcome,
        reason,
        new_binding,
    };
    let Some(rel) = member.rel_path.as_deref() else {
        return base("no_candidate", Some("relocate.no_candidate".into()), None);
    };
    let candidate = root.join(rel);
    let expected = member.expected_binding();
    let verification = verify::verify_source(
        &candidate,
        Some(root),
        expected.as_ref(),
        max_bytes,
        &|| true,
    );
    let has_expected = expected.is_some();
    match verification {
        verify::Verification::Verified(new_binding) if has_expected => {
            base("match", None, Some(new_binding))
        }
        // 缺旧身份摘要的成员只能建立身份，不能当作已核验匹配被提交吞掉。
        verify::Verification::Verified(_) | verify::Verification::Unverified(_)
            if !has_expected =>
        {
            base(
                "needs_identity",
                Some("relocate.needs_identity".into()),
                None,
            )
        }
        verify::Verification::Verified(_) | verify::Verification::Unverified(_) => {
            base("mismatch", Some("relocate.verify".into()), None)
        }
        verify::Verification::Mismatch => base("mismatch", Some("source.mismatch".into()), None),
        verify::Verification::Missing => base("no_candidate", Some("source.missing".into()), None),
        verify::Verification::Retryable(error) => {
            base("no_candidate", Some(error.stable_code()), None)
        }
    }
}

/// 重连预检的判定明细（含原因），供界面逐条展示并选择要提交的成员。
impl RelocationCheck {
    fn plan_json(&self) -> serde_json::Value {
        serde_json::json!({
            "memberId": self.member_id,
            "displayName": self.display_name,
            "relativePath": self.relative_path,
            "outcome": self.outcome,
            "reason": self.reason,
        })
    }
}

impl EditorService {
    /// 当前组的项目默认显示名：目录来源或同目录手选取目录名，其余未命名项目。
    #[must_use]
    pub fn project_default_name(&self) -> String {
        let group = lock(&self.state).ok().and_then(|s| s.workspace.clone());
        match group {
            Some(group) => derive_display_name(group.root_path.as_deref(), &group.entries),
            None => "未命名项目".to_string(),
        }
    }

    /// C27-01：从当前组显式保存为项目。目录来源与同目录手选保留可重定位根与相对候选；
    /// 跨目录显式组逐张定位。成功前失败不改当前工作区，不留半份成员。
    ///
    /// # Errors
    /// 无工作区、未接档、核验失败、写入被拒或 SQL 失败。
    pub fn save_project(&self, display_name: &str) -> Result<ProjectWire, ServiceError> {
        self.begin_switch()?;
        let result = self.save_project_inner(display_name);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn save_project_inner(&self, display_name: &str) -> Result<ProjectWire, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let (group, current_binding) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            (group, state.binding.clone())
        };
        // 已挂项目的组不产生隐式副本。
        if group.project_id.is_some() {
            return Err(ServiceError::Fault("project.exists"));
        }
        let name = display_name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(ServiceError::Fault("project.name"));
        }
        let root = group
            .root_path
            .clone()
            .or_else(|| shared_root(&group.entries));
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let mut members = Vec::with_capacity(group.entries.len());
        for entry in &group.entries {
            // 已验绑定直接复用；没验过才首次读摘要。错件不认领旧身份。
            let binding = match entry.verified_binding.clone() {
                Some(b) => b,
                None => match verify::verify_source(
                    &entry.path,
                    root.as_deref(),
                    None,
                    max_bytes,
                    &still_current,
                ) {
                    verify::Verification::Verified(b) | verify::Verification::Unverified(b) => b,
                    _ => SourceBinding::new(entry.path.clone(), String::new()),
                },
            };
            let sha = if binding.sha256.is_empty() {
                None
            } else {
                Some(binding.sha256.clone())
            };
            let rel = root.as_deref().and_then(|r| {
                binding
                    .canonical_path
                    .strip_prefix(r)
                    .ok()
                    .map(Path::to_path_buf)
            });
            members.push(NewProjectMember {
                member_id: new_member_id(),
                path: binding.canonical_path.clone(),
                expected_sha256: sha,
                display_name: entry.name.clone(),
                rel_path: rel,
                starred: group.is_starred(&entry.photo_id),
            });
        }
        let last_member_id = group.current.as_deref().and_then(|photo_id| {
            group
                .entries
                .iter()
                .find(|e| e.photo_id == photo_id)
                .and_then(|e| members.iter().find(|m| m.path == e.path))
                .map(|m| m.member_id.clone())
        });
        let project_id = new_project_id();
        archive.create_project(
            &project_id,
            name,
            root.as_deref(),
            last_member_id.as_deref(),
            &members,
        )?;

        // 提交成功后发布：工作区挂上项目身份，不重建会话／不换当前图。
        let mut state = lock(&self.state)?;
        if let Some(ws) = state.workspace.as_mut() {
            ws.project_id = Some(project_id.clone());
            ws.root_path = root;
            ws.state_generation = 1;
            // 把持久化的稳定成员 ID 回填到内存条目，后续星标／位置写入按 photo_id 映射。
            for (i, member) in members.iter().enumerate() {
                if let Some(entry) = ws.entries.get_mut(i) {
                    entry.member_id = Some(member.member_id.clone());
                    entry.expected_binding = member
                        .expected_sha256
                        .as_ref()
                        .map(|sha| SourceBinding::new(member.path.clone(), sha.clone()));
                }
            }
            if let Some(binding) = current_binding
                && let Some(photo_id) = ws.current.clone()
            {
                ws.record_verified_binding(&photo_id, binding);
            }
        }
        let workspace = state.workspace.clone().unwrap_or_else(|| {
            Workspace::temporary(
                format!("w{}", self.workspace_seq.load(Ordering::SeqCst)),
                Vec::new(),
                None,
            )
        });
        drop(state);
        Ok(ProjectWire {
            workspace: workspace.wire(),
            project_id,
            display_name: name.to_string(),
        })
    }

    /// C27-01／02：只读项目列表，不扫目录、不读原片。
    pub fn list_projects(&self) -> Result<Vec<ProjectListEntry>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        archive.list_projects().map_err(ServiceError::Archive)
    }

    /// 只读项目明细，供定位界面展示成员与失联原因。
    pub fn project_detail(&self, project_id: &str) -> Result<ProjectRecord, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        archive
            .load_project(project_id)?
            .ok_or(ServiceError::Fault("project.missing"))
    }

    /// C27-01／02：从持久快照恢复工作区。优先上次成员，失联则按保存顺序取首个可正式
    /// 打开成员；自动回退不擦掉失联的上次位置。不扫描目录补齐成员。
    ///
    /// # Errors
    /// 未接档、项目不存在、全组不可用或换组事务忙。
    pub fn open_project(&self, project_id: &str) -> Result<serde_json::Value, ServiceError> {
        self.begin_switch()?;
        let result = self.open_project_inner(project_id);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn open_project_inner(&self, project_id: &str) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let record = archive
            .load_project(project_id)?
            .ok_or(ServiceError::Fault("project.missing"))?;
        let group_no = self.workspace_seq.fetch_add(1, Ordering::SeqCst);
        let prefix = format!("w{group_no}-");

        // 先按记录造一份带预期绑定的工作区；逐项验源只在关系可用时标失败原因。
        let mut entries = Vec::with_capacity(record.members.len());
        for (i, member) in record.members.iter().enumerate() {
            entries.push(WorkspaceEntry {
                photo_id: format!("{prefix}p{}", i + 1),
                path: member.path.clone(),
                name: member.display_name.clone(),
                failure: None,
                verified_binding: None,
                expected_binding: member.expected_binding(),
                member_id: Some(member.member_id.clone()),
                rel_path: member.rel_path.clone(),
            });
        }
        let mut group = Workspace {
            id: format!("w{group_no}"),
            entries,
            current: None,
            stars: Vec::new(),
            star_generation: 0,
            root_path: record.root_path.clone(),
            project_id: Some(project_id.to_string()),
            binding_generation: record.binding_generation,
            state_generation: record.state_generation,
        };
        // 恢复星标：按成员顺序投影，不还原勾选与临时视图。
        let starred_ids: Vec<String> = record
            .members
            .iter()
            .enumerate()
            .filter(|(_, m)| m.starred)
            .map(|(i, _)| format!("{prefix}p{}", i + 1))
            .collect();
        group = group.with_initial_stars(starred_ids);

        let order = activation_order(&record, &prefix);
        self.drain_ordinary_writes()?;
        for photo_id in order {
            let entry = group
                .find(&photo_id)
                .cloned()
                .ok_or(ServiceError::Fault("workspace.photo"))?;
            // 验预期身份：不可用不标坏图，保留占位与原因，让正常成员继续。
            if let Some(expected) = entry.expected_binding.as_ref() {
                let max_bytes = self.budget.config().max_source_bytes;
                let still_current = || true;
                match verify::verify_source(
                    &entry.path,
                    record.root_path.as_deref(),
                    Some(expected),
                    max_bytes,
                    &still_current,
                ) {
                    verify::Verification::Verified(_) => {}
                    other => {
                        group.mark_failed(&photo_id, other.reason());
                        continue;
                    }
                }
            } else if !entry.path.exists() {
                group.mark_failed(&photo_id, "source.missing");
                continue;
            }
            let expected_binding = entry.expected_binding.clone();
            let prepared = match self.prepare_variant_with_expected(
                &entry.path,
                true,
                None,
                expected_binding.as_ref(),
            ) {
                Ok(p) => p,
                Err(error) => {
                    group.mark_failed(&photo_id, &error.stable_code());
                    continue;
                }
            };
            let mut next = group.clone_with_current(&photo_id);
            next.record_verified_binding(&photo_id, prepared.binding.clone());
            let _info: OpenInfo = self.accept(prepared, Some(next))?;
            return self.group_wire();
        }
        Err(ServiceError::Fault("project.unusable"))
    }

    /// C27-02：项目星标与上次位置持久化。准备（成功才）落条件 SQL，成功后才发布内存；
    /// 自动激活失败不写上次位置。回执带新的状态代次供前台核对。
    pub fn set_project_state(
        &self,
        workspace_id: &str,
        expected_generation: u64,
        last_photo_id: Option<&str>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let mut state = lock(&self.state)?;
        let group = state
            .workspace
            .as_mut()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        let project_id = group
            .project_id
            .clone()
            .ok_or(ServiceError::Fault("project.none"))?;
        if group.state_generation != expected_generation {
            return Err(ServiceError::Stale("project.state"));
        }
        let stars: Vec<String> = group
            .stars
            .iter()
            .filter_map(|photo_id| group.find(photo_id).and_then(|e| e.member_id.clone()))
            .collect();
        let last_member = last_photo_id
            .and_then(|photo_id| group.find(photo_id).and_then(|e| e.member_id.clone()));
        let next = archive
            .write_project_state(
                &project_id,
                expected_generation,
                &ProjectState {
                    stars,
                    last_member_id: last_member,
                },
            )
            .map_err(ServiceError::Archive)?;
        group.state_generation = next;
        Ok(group.wire())
    }

    /// C27-03：项目目录重定位。准备可匹配清单（只按相对候选、不递归），确认后由
    /// `commit_relocation` 在同一事务迁移精确绑定。逐成员区分已核验匹配、需建立身份、
    /// 同名异内容与无法重连；提交与预检共用同一判定规则。
    pub fn plan_directory_relocation(
        &self,
        project_id: &str,
        new_root: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let record = self.project_detail(project_id)?;
        let root = new_root
            .canonicalize()
            .map_err(|_| ServiceError::Fault("relocate.root"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let matches: Vec<serde_json::Value> = record
            .members
            .iter()
            .map(|member| check_relocation_member(member, &root, max_bytes).plan_json())
            .collect();
        Ok(serde_json::json!({
            "projectId": project_id,
            "root": root.to_string_lossy().to_string(),
            "matches": matches,
        }))
    }

    /// C27-03：提交目录重定位。只迁移计划里已核验的精确旧绑定，一次事务全成全退；
    /// 逐条返回实际迁移项、未选入项与仍需核验项及原因。选中缺身份或内容不符的成员时
    /// 整次拒绝且不产生部分迁移。
    pub fn commit_directory_relocation(
        &self,
        project_id: &str,
        new_root: &Path,
        member_ids: &[String],
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let record = self.project_detail(project_id)?;
        let root = new_root
            .canonicalize()
            .map_err(|_| ServiceError::Fault("relocate.root"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let checks: Vec<RelocationCheck> = record
            .members
            .iter()
            .map(|member| check_relocation_member(member, &root, max_bytes))
            .collect();
        let mut relocations = Vec::new();
        let mut moved_ids: Vec<String> = Vec::new();
        let mut selected_any = false;
        for check in &checks {
            if !member_ids.contains(&check.member_id) {
                continue;
            }
            selected_any = true;
            match check.outcome {
                "match" => {
                    let expected = record
                        .members
                        .iter()
                        .find(|member| member.member_id == check.member_id)
                        .and_then(ProjectMemberRecord::expected_binding)
                        .ok_or(ServiceError::Fault("relocate.verify"))?;
                    let new_binding = check
                        .new_binding
                        .clone()
                        .ok_or(ServiceError::Fault("relocate.verify"))?;
                    let source_id = archive.source_id_for(&expected)?;
                    relocations.push(Relocation {
                        old_binding: expected,
                        source_id,
                        new_binding,
                    });
                    moved_ids.push(check.member_id.clone());
                }
                "needs_identity" => return Err(ServiceError::Fault("relocate.needs_identity")),
                _ => return Err(ServiceError::Fault("relocate.verify")),
            }
        }
        if !selected_any || relocations.is_empty() {
            return Err(ServiceError::Fault("relocate.empty"));
        }
        let generation = {
            let _curation_gate = lock(&self.curation_commit)?;
            let generation = archive.relocate_bindings(project_id, Some(&root), &relocations)?;
            self.note_binding_invalidation(&relocations);
            self.refresh_workspace_after_relocation(project_id, &root, &relocations, generation)?;
            generation
        };
        let mut results = Vec::with_capacity(checks.len());
        let mut pending = Vec::new();
        for check in &checks {
            let moved = moved_ids.contains(&check.member_id);
            let outcome = if moved {
                "moved"
            } else if check.outcome == "match" {
                "unselected"
            } else {
                check.outcome
            };
            results.push(serde_json::json!({
                "memberId": check.member_id,
                "displayName": check.display_name,
                "relativePath": check.relative_path,
                "outcome": outcome,
                "reason": check.reason,
            }));
            if !moved && check.outcome != "match" {
                pending.push(serde_json::json!({
                    "memberId": check.member_id,
                    "outcome": check.outcome,
                    "reason": check.reason,
                }));
            }
        }
        Ok(serde_json::json!({
            "projectId": project_id,
            "moved": relocations.len(),
            "bindingGeneration": generation,
            "results": results,
            "pending": pending,
        }))
    }

    /// C27-03：项目内单张重定位；无项目旧档走 `reconnect_source`。
    pub fn relocate_member(
        &self,
        project_id: &str,
        member_id: &str,
        new_path: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let record = self.project_detail(project_id)?;
        let member = record
            .members
            .iter()
            .find(|m| m.member_id == member_id)
            .ok_or(ServiceError::Fault("relocate.member"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("relocate.needs_identity"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let verified =
            verify::verify_source(new_path, None, Some(&expected), max_bytes, &still_current);
        let verify::Verification::Verified(new_binding) = verified else {
            return Err(ServiceError::Fault("relocate.verify"));
        };
        let source_id = archive.source_id_for(&expected)?;
        let relocations = vec![Relocation {
            old_binding: expected,
            source_id,
            new_binding,
        }];
        let generation = {
            let _curation_gate = lock(&self.curation_commit)?;
            let generation = archive.relocate_bindings(project_id, None, &relocations)?;
            self.note_binding_invalidation(&relocations);
            let root = record.root_path.clone().unwrap_or_default();
            self.refresh_workspace_after_relocation(project_id, &root, &relocations, generation)?;
            generation
        };
        Ok(serde_json::json!({
            "projectId": project_id,
            "memberId": member_id,
            "bindingGeneration": generation,
        }))
    }

    /// C27-03：无项目旧档重连。用旧记录的完整摘要核验新文件，成功后只迁档案绑定，
    /// 不创建项目；接回同一方案集合与当前指针。
    pub fn reconnect_source(
        &self,
        old_binding: &SourceBinding,
        new_path: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let verified =
            verify::verify_source(new_path, None, Some(old_binding), max_bytes, &still_current);
        let verify::Verification::Verified(new_binding) = verified else {
            return Err(ServiceError::Fault("relocate.verify"));
        };
        let source_id = Some(
            archive
                .source_id_for(old_binding)?
                .ok_or(ServiceError::Fault("relocate.source"))?,
        );
        // 无项目重连也走完整重定位：同一旧绑定可能被多个项目引用，必须一起更新
        // 精确成员定位并各推进绑定代次；空 project_id 表示无发起项目。
        let relocations = vec![Relocation {
            old_binding: old_binding.clone(),
            source_id,
            new_binding: new_binding.clone(),
        }];
        let _curation_gate = lock(&self.curation_commit)?;
        archive.relocate_bindings("", None, &relocations)?;
        self.note_binding_invalidation(&relocations);
        Ok(serde_json::json!({
            "oldSha256": old_binding.sha256,
            "newPath": new_binding.canonical_path.to_string_lossy().to_string(),
            "reconnected": true,
        }))
    }

    /// V4-06/2.4：按重连不变的 `source_id` 查档库当前绑定，并核对已保存版本 ID。
    pub fn recent_source_binding(
        &self,
        source_id: i64,
        expected_variant_id: Option<&str>,
    ) -> Result<Option<SourceBinding>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        Ok(archive.source_binding_for_id(source_id, expected_variant_id)?)
    }

    /// V4-06/2.4：核验照片重新定位候选。
    /// `kind` 为 `relink`（档库换绑）、`sync_only`（档库已重连，仅补写本机）或 `local_only`。
    pub fn plan_recent_photo_relocation(
        &self,
        old_path: &Path,
        old_sha256: &str,
        source_id: i64,
        expected_variant_id: Option<&str>,
        candidate: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let expected_binding =
            SourceBinding::new(old_path.to_path_buf(), old_sha256.to_ascii_lowercase());
        let verify::Verification::Verified(new_binding) = verify::verify_source(
            candidate,
            None,
            Some(&expected_binding),
            max_bytes,
            &still_current,
        ) else {
            return Err(ServiceError::Fault("relocate.verify"));
        };
        let new_path = new_binding.canonical_path.to_string_lossy().to_string();
        let kind = if source_id > 0 {
            let Some(current) = archive.source_binding_for_id(source_id, expected_variant_id)?
            else {
                return Err(ServiceError::Fault("relocate.source"));
            };
            if current.canonical_path == new_binding.canonical_path
                && current.sha256 == new_binding.sha256
            {
                "sync_only"
            } else if current.canonical_path
                == old_path.canonicalize().map_err(|_| {
                    ServiceError::Io(lumicraft_io::IoError::new(
                        lumicraft_io::Stage::Open,
                        lumicraft_io::IoErrorCode::NotFound,
                    ))
                })?
            {
                if new_binding.sha256 != old_sha256.to_ascii_lowercase() {
                    return Err(ServiceError::Fault("relocate.content_mismatch"));
                }
                if let Some(owner) = archive.source_id_for(&new_binding)?
                    && owner != source_id
                {
                    return Err(ServiceError::Fault("relocate.occupied"));
                }
                "relink"
            } else {
                // 档库已重连到别处：只认档库当前绑定，避免同内容独立副本被误认成同一来源。
                return Err(ServiceError::Fault("relocate.stale_local"));
            }
        } else {
            if new_binding.sha256 != old_sha256.to_ascii_lowercase() {
                return Err(ServiceError::Fault("relocate.content_mismatch"));
            }
            if archive.source_id_for(&new_binding)?.is_some() {
                return Err(ServiceError::Fault("relocate.occupied"));
            }
            "local_only"
        };
        Ok(serde_json::json!({
            "kind": kind,
            "newPath": new_path,
            "newSha256": new_binding.sha256,
            "sourceId": source_id,
        }))
    }

    /// V4-06/2.4：确认时再次复核候选内容，按稳定身份提交档库换绑。
    pub fn commit_recent_photo_relocation(
        &self,
        old_path: &Path,
        old_sha256: &str,
        source_id: i64,
        expected_variant_id: Option<&str>,
        candidate: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let plan = self.plan_recent_photo_relocation(
            old_path,
            old_sha256,
            source_id,
            expected_variant_id,
            candidate,
        )?;
        if plan["kind"] == "relink" {
            let canonical_old = old_path.canonicalize().map_err(|_| {
                ServiceError::Io(lumicraft_io::IoError::new(
                    lumicraft_io::Stage::Open,
                    lumicraft_io::IoErrorCode::NotFound,
                ))
            })?;
            let old_binding = SourceBinding::new(canonical_old, old_sha256.to_ascii_lowercase());
            self.reconnect_source(&old_binding, candidate)?;
        }
        Ok(plan)
    }

    /// 列出本机已存编辑的原片旧身份，供无项目重连挑选（有界分页）。
    pub fn known_sources(
        &self,
        limit: usize,
        offset: usize,
        name_contains: Option<&str>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("project.archive"))?;
        let bindings = archive.known_sources(limit.min(200), offset, name_contains)?;
        let items: Vec<serde_json::Value> = bindings
            .into_iter()
            .map(|b| {
                serde_json::json!({
                    "sha256": b.sha256,
                    "fileName": b.canonical_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    "oldLocation": b.canonical_path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
                })
            })
            .collect();
        Ok(serde_json::json!({ "sources": items }))
    }

    /// 重连提交后刷新当前工作区：替换旧绑定的成员定位与预期身份，失效旧会话写权限。
    fn refresh_workspace_after_relocation(
        &self,
        project_id: &str,
        root: &Path,
        relocations: &[Relocation],
        generation: u64,
    ) -> Result<(), ServiceError> {
        let mut state = lock(&self.state)?;
        let active_matches = state.binding.as_ref().and_then(|b| {
            relocations
                .iter()
                .find(|r| &r.old_binding == b)
                .map(|r| r.new_binding.clone())
        });
        if let Some(ws) = state.workspace.as_mut()
            && ws.project_id.as_deref() == Some(project_id)
        {
            for relocation in relocations {
                for entry in &mut ws.entries {
                    let matches_old = entry
                        .expected_binding
                        .as_ref()
                        .is_some_and(|b| b == &relocation.old_binding)
                        || entry
                            .verified_binding
                            .as_ref()
                            .is_some_and(|b| b == &relocation.old_binding);
                    if matches_old {
                        entry
                            .path
                            .clone_from(&relocation.new_binding.canonical_path);
                        entry.verified_binding = Some(relocation.new_binding.clone());
                        entry.expected_binding = Some(relocation.new_binding.clone());
                        entry.rel_path = relocation
                            .new_binding
                            .canonical_path
                            .strip_prefix(root)
                            .ok()
                            .map(Path::to_path_buf);
                    }
                }
            }
            ws.root_path = if root.as_os_str().is_empty() {
                ws.root_path.clone()
            } else {
                Some(root.to_path_buf())
            };
            ws.binding_generation = generation;
        }
        if let Some(new_binding) = active_matches {
            state.binding = Some(new_binding);
        }
        Ok(())
    }
}

/// 恢复激活顺序：先上次稳定成员，再按保存顺序的其余成员。失败的上次不擦除。
fn activation_order(record: &ProjectRecord, prefix: &str) -> Vec<String> {
    let to_photo = |member_id: &str| -> Option<String> {
        record
            .members
            .iter()
            .position(|m| m.member_id == member_id)
            .map(|i| format!("{prefix}p{}", i + 1))
    };
    let mut order = Vec::new();
    if let Some(last) = record.last_member_id.as_deref()
        && let Some(photo_id) = to_photo(last)
    {
        order.push(photo_id);
    }
    for i in 0..record.members.len() {
        let photo_id = format!("{prefix}p{}", i + 1);
        if !order.contains(&photo_id) {
            order.push(photo_id);
        }
    }
    order
}
