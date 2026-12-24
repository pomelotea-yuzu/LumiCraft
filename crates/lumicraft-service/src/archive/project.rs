//! C27 · 持久文件夹项目与原片定位的存档表。
//!
//! 项目是**有序成员快照**，不是目录索引：成员路径、摘要、星标与上次位置都存成行，
//! 打开时绝不扫目录补齐。项目只为组图保存浏览状态；每图的 C26 方案／修订仍以
//! `photo_source`／`photo_edit` 为唯一真值，本模块不复制、不重写它们。
//!
//! 两张表都随 `user_version=10` 的同一事务建立（见 `variants/migration.rs`），
//! 新库直建走同一 SQL。所有写都带代次条件与占用核对，条件落空即 [`ArchiveError::Rejected`]。
//!
//! 本模块的 SQL 值都来自本构建写入的列（版本号、代次、ordinal 有界），错误分类由
//! `ArchiveError` 统一承载；逐方法 `# Errors` 与有界整数的显式转换在此不作机械铺陈。
#![allow(
    clippy::missing_errors_doc,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::unused_self,
    clippy::type_complexity,
    clippy::too_many_lines
)]

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, Connection, SourceBinding};

/// 项目表 + 成员表 + 索引，随 v10 一次提交，幂等可重复执行。
pub(crate) const PROJECT_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS project (
     project_id TEXT PRIMARY KEY,
     display_name TEXT NOT NULL,
     root_path BLOB,
     last_member_id TEXT,
     binding_generation INTEGER NOT NULL DEFAULT 1,
     state_generation INTEGER NOT NULL DEFAULT 1,
     opened_at INTEGER NOT NULL
 );
 CREATE TABLE IF NOT EXISTS project_member (
     project_id TEXT NOT NULL,
     member_id TEXT NOT NULL,
     ordinal INTEGER NOT NULL,
     path_bytes BLOB NOT NULL,
     expected_sha256 TEXT,
     display_name TEXT NOT NULL,
     rel_path BLOB,
     starred INTEGER NOT NULL DEFAULT 0,
     PRIMARY KEY (project_id, member_id)
 );
 CREATE INDEX IF NOT EXISTS project_member_order
     ON project_member (project_id, ordinal);
 CREATE INDEX IF NOT EXISTS project_member_path
     ON project_member (path_bytes);";

/// 一条持久化成员。路径为原生字节，摘要缺失表示"身份未核验"占位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMemberRecord {
    pub member_id: String,
    pub ordinal: usize,
    pub path: PathBuf,
    pub expected_sha256: Option<String>,
    pub display_name: String,
    pub rel_path: Option<PathBuf>,
    pub starred: bool,
}

impl ProjectMemberRecord {
    /// 把存档行还原为预期绑定；未核验占位返回 `None`，绝不按路径造一个绑定。
    #[must_use]
    pub fn expected_binding(&self) -> Option<SourceBinding> {
        self.expected_sha256
            .as_ref()
            .map(|sha| SourceBinding::new(self.path.clone(), sha.clone()))
    }
}

/// 一个项目的完整快照（只读、不持有连接）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRecord {
    pub project_id: String,
    pub display_name: String,
    pub root_path: Option<PathBuf>,
    pub last_member_id: Option<String>,
    pub binding_generation: u64,
    pub state_generation: u64,
    pub opened_at: i64,
    pub members: Vec<ProjectMemberRecord>,
}

/// 项目列表的一行：只含展示字段与可打开性线索，不含绝对路径文本以外的信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectListEntry {
    pub project_id: String,
    pub display_name: String,
    pub member_count: usize,
    pub has_root: bool,
    pub last_opened: i64,
}

/// 新建项目时的一条成员输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectMember {
    pub member_id: String,
    pub path: PathBuf,
    pub expected_sha256: Option<String>,
    pub display_name: String,
    pub rel_path: Option<PathBuf>,
    pub starred: bool,
}

/// 项目状态的条件写入载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectState {
    pub stars: Vec<String>,
    pub last_member_id: Option<String>,
}

/// 一条定位迁移：旧绑定 → 新绑定，逐成员原子更新。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocation {
    pub old_binding: SourceBinding,
    /// 已建档的原片才有 `source_id`；无档成员只迁移项目引用，不造默认编辑。
    pub source_id: Option<i64>,
    pub new_binding: SourceBinding,
}

fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

fn read_project_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectListEntry> {
    let count: i64 = row.get(2)?;
    let root: Option<Vec<u8>> = row.get(3)?;
    Ok(ProjectListEntry {
        project_id: row.get(0)?,
        display_name: row.get(1)?,
        member_count: usize::try_from(count).unwrap_or(usize::MAX),
        has_root: root.is_some(),
        last_opened: row.get(4)?,
    })
}

impl Archive {
    /// 新建项目与其全部成员：一次 `BEGIN IMMEDIATE` 全成全退。
    /// 同名显示名不是身份，不查重；`project_id` 由调用方生成并保证唯一。
    pub fn create_project(
        &self,
        project_id: &str,
        display_name: &str,
        root_path: Option<&Path>,
        last_member_id: Option<&str>,
        members: &[NewProjectMember],
    ) -> Result<(), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("project_create_begin"))?;
        tx.execute(
            "INSERT INTO project
                 (project_id, display_name, root_path, last_member_id,
                  binding_generation, state_generation, opened_at)
             VALUES (?1, ?2, ?3, ?4, 1, 1, ?5)",
            params![
                project_id,
                display_name,
                root_path.map(|p| p.as_os_str().as_bytes()),
                last_member_id,
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("project_create_insert"))?;
        for (index, member) in members.iter().enumerate() {
            tx.execute(
                "INSERT INTO project_member
                     (project_id, member_id, ordinal, path_bytes, expected_sha256,
                      display_name, rel_path, starred)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project_id,
                    member.member_id,
                    i64::try_from(index).unwrap_or(i64::MAX),
                    member.path.as_os_str().as_bytes(),
                    member.expected_sha256,
                    member.display_name,
                    member.rel_path.as_ref().map(|p| p.as_os_str().as_bytes()),
                    i64::from(member.starred),
                ],
            )
            .map_err(|_| ArchiveError::Write("project_create_member"))?;
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("project_create_commit"))
    }

    /// 只读项目列表：按最近打开降序，不扫描目录、不读原片。
    pub fn list_projects(&self) -> Result<Vec<ProjectListEntry>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT p.project_id, p.display_name,
                        (SELECT COUNT(*) FROM project_member m WHERE m.project_id = p.project_id),
                        p.root_path, p.opened_at
                   FROM project p
                  ORDER BY p.opened_at DESC, p.project_id",
            )
            .map_err(|_| ArchiveError::Write("project_list_prepare"))?;
        let rows = statement
            .query_map([], read_project_row)
            .map_err(|_| ArchiveError::Write("project_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("project_list_rows"))
    }

    /// 只读完整快照；不存在返回 `None`。成员按 `ordinal` 升序。
    pub fn load_project(&self, project_id: &str) -> Result<Option<ProjectRecord>, ArchiveError> {
        let conn = self.connection()?;
        self.load_project_in(&conn, project_id)
    }

    fn load_project_in(
        &self,
        conn: &Connection,
        project_id: &str,
    ) -> Result<Option<ProjectRecord>, ArchiveError> {
        let head: Option<(
            String,
            String,
            Option<Vec<u8>>,
            Option<String>,
            u64,
            u64,
            i64,
        )> = conn
            .query_row(
                "SELECT project_id, display_name, root_path, last_member_id,
                        binding_generation, state_generation, opened_at
                   FROM project WHERE project_id = ?1",
                params![project_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get::<_, i64>(4)? as u64,
                        row.get::<_, i64>(5)? as u64,
                        row.get(6)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("project_load_head"))?;
        let Some((project_id, display_name, root, last_member_id, binding_gen, state_gen, opened)) =
            head
        else {
            return Ok(None);
        };
        let mut statement = conn
            .prepare(
                "SELECT member_id, ordinal, path_bytes, expected_sha256,
                        display_name, rel_path, starred
                   FROM project_member WHERE project_id = ?1 ORDER BY ordinal",
            )
            .map_err(|_| ArchiveError::Write("project_members_prepare"))?;
        let members = statement
            .query_map(params![project_id], |row| {
                let ordinal: i64 = row.get(1)?;
                let path: Vec<u8> = row.get(2)?;
                let rel: Option<Vec<u8>> = row.get(5)?;
                let starred: i64 = row.get(6)?;
                Ok(ProjectMemberRecord {
                    member_id: row.get(0)?,
                    ordinal: usize::try_from(ordinal).unwrap_or(usize::MAX),
                    path: path_from_bytes(&path),
                    expected_sha256: row.get(3)?,
                    display_name: row.get(4)?,
                    rel_path: rel.map(|bytes| path_from_bytes(&bytes)),
                    starred: starred != 0,
                })
            })
            .map_err(|_| ArchiveError::Write("project_members_query"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("project_members_rows"))?;
        Ok(Some(ProjectRecord {
            project_id,
            display_name,
            root_path: root.map(|bytes| path_from_bytes(&bytes)),
            last_member_id,
            binding_generation: binding_gen,
            state_generation: state_gen,
            opened_at: opened,
            members,
        }))
    }

    /// 项目状态（星标 + 上次成员）条件写：`state_generation` 必须等于 `expected`，
    /// 每次实际变化推进一代。星标集合与上次成员在同一事务落下。
    pub fn write_project_state(
        &self,
        project_id: &str,
        expected_generation: u64,
        state: &ProjectState,
    ) -> Result<u64, ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("project_state_begin"))?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT state_generation FROM project WHERE project_id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("project_state_probe"))?;
        if current.map(|v| v as u64) != Some(expected_generation) {
            return Err(ArchiveError::Rejected);
        }
        tx.execute(
            "UPDATE project_member SET starred = 0 WHERE project_id = ?1",
            params![project_id],
        )
        .map_err(|_| ArchiveError::Write("project_state_clear_stars"))?;
        for member_id in &state.stars {
            let changed = tx
                .execute(
                    "UPDATE project_member SET starred = 1
                      WHERE project_id = ?1 AND member_id = ?2",
                    params![project_id, member_id],
                )
                .map_err(|_| ArchiveError::Write("project_state_star"))?;
            if changed != 1 {
                return Err(ArchiveError::Rejected);
            }
        }
        if let Some(last) = state.last_member_id.as_deref() {
            let changed = tx
                .execute(
                    "UPDATE project SET last_member_id = ?2 WHERE project_id = ?1",
                    params![project_id, last],
                )
                .map_err(|_| ArchiveError::Write("project_state_last"))?;
            if changed != 1 {
                return Err(ArchiveError::Rejected);
            }
        }
        let next = expected_generation.saturating_add(1);
        tx.execute(
            "UPDATE project SET state_generation = ?2, opened_at = ?3 WHERE project_id = ?1",
            params![project_id, next as i64, super::now_seconds()],
        )
        .map_err(|_| ArchiveError::Write("project_state_generation"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("project_state_commit"))?;
        Ok(next)
    }

    /// 定位迁移：一次事务内迁移方案档案定位、项目成员路径与其他项目的精确引用，
    /// 按目标路径显式核对占用。任一冲突或条件落空整份退回。
    ///
    /// `project_id` 是发起项目；同事务推进**所有**引用旧绑定的项目代次。
    pub fn relocate_bindings(
        &self,
        project_id: &str,
        new_root: Option<&Path>,
        relocations: &[Relocation],
    ) -> Result<u64, ArchiveError> {
        self.relocate_bindings_inner(project_id, new_root, relocations, None)
            .map(|(generation, _)| generation)
    }

    /// V4-09/2.4：按组修订与成员旧精确绑定条件重连，原子迁移所有引用同一旧绑定的
    /// 项目、组图成员与标记；返回该组推进后的修订。
    pub fn relocate_photo_set_member(
        &self,
        set_id: &str,
        expected_revision: u64,
        member_id: &str,
        relocations: &[Relocation],
    ) -> Result<u64, ArchiveError> {
        self.relocate_bindings_inner(
            "",
            None,
            relocations,
            Some((set_id, expected_revision, member_id)),
        )
        .map(|(_, revision)| revision)
    }

    /// 仅读核对目标路径是否可用于重连（与事务内占用检查同一口径）。
    pub fn relocation_target_available(
        &self,
        new_binding: &SourceBinding,
    ) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let path = new_binding.canonical_path.as_os_str().as_bytes();
        let edit: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                params![path],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_probe_edit"))?;
        let source: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_source WHERE source_path = ?1",
                params![path],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_probe_source"))?;
        let project: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM project_member WHERE path_bytes = ?1",
                params![path],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_probe_project"))?;
        let set: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_set_member WHERE path_bytes = ?1",
                params![path],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_probe_set"))?;
        let mark: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_mark WHERE path_bytes = ?1",
                params![path],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_probe_mark"))?;
        Ok(edit == 0 && source == 0 && project == 0 && set == 0 && mark == 0)
    }

    #[allow(clippy::too_many_lines)]
    fn relocate_bindings_inner(
        &self,
        project_id: &str,
        new_root: Option<&Path>,
        relocations: &[Relocation],
        set_guard: Option<(&str, u64, &str)>,
    ) -> Result<(u64, u64), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("relocate_begin"))?;
        if let Some((set_id, expected_revision, member_id)) = set_guard {
            let current: Option<i64> = tx
                .query_row(
                    "SELECT revision FROM photo_set WHERE set_id = ?1",
                    params![set_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("relocate_set_probe"))?;
            if current.map(|v| v as u64) != Some(expected_revision) {
                return Err(ArchiveError::Rejected);
            }
            let old = relocations.first().ok_or(ArchiveError::Rejected)?;
            let member_ok: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM photo_set_member
                      WHERE set_id = ?1 AND member_id = ?2
                        AND path_bytes = ?3 AND expected_sha256 = ?4",
                    params![
                        set_id,
                        member_id,
                        old.old_binding.canonical_path.as_os_str().as_bytes(),
                        old.old_binding.sha256
                    ],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("relocate_set_member_probe"))?;
            if member_ok != 1 {
                return Err(ArchiveError::Rejected);
            }
        }
        let mut touched_projects: Vec<String> = Vec::new();
        for item in relocations {
            // 目的路径不得被另一份档案或"仅成员"绑定占用；按路径查，不靠组合唯一键。
            let edition_count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                    params![item.new_binding.canonical_path.as_os_str().as_bytes()],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("relocate_target_edit"))?;
            let source_count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM photo_source WHERE source_path = ?1",
                    params![item.new_binding.canonical_path.as_os_str().as_bytes()],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("relocate_target_source"))?;
            if edition_count != 0 || source_count != 0 {
                return Err(ArchiveError::Rejected);
            }
            let occupant: Option<String> = tx
                .query_row(
                    "SELECT project_id FROM project_member WHERE path_bytes = ?1 LIMIT 1",
                    params![item.new_binding.canonical_path.as_os_str().as_bytes()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("relocate_target_member"))?;
            if occupant.is_some() {
                return Err(ArchiveError::Rejected);
            }
            // V3-06：目标路径也不得被命名组图成员或普通标记占用。
            let set_member_occupant: Option<String> = tx
                .query_row(
                    "SELECT set_id FROM photo_set_member WHERE path_bytes = ?1 LIMIT 1",
                    params![item.new_binding.canonical_path.as_os_str().as_bytes()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("relocate_target_set_member"))?;
            let mark_occupant: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM photo_mark WHERE path_bytes = ?1",
                    params![item.new_binding.canonical_path.as_os_str().as_bytes()],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("relocate_target_mark"))?;
            if set_member_occupant.is_some() || mark_occupant > 0 {
                return Err(ArchiveError::Rejected);
            }

            // 精确旧绑定 + 查得的 source_id 条件迁移两档案表。无档成员（没有
            // photo_source 行）只迁移下面的项目引用，不造默认编辑。
            if let Some(source_id) = item.source_id {
                let source_changed = tx
                    .execute(
                        "UPDATE photo_source
                            SET source_path = ?2, source_sha256 = ?3
                          WHERE source_path = ?4 AND source_sha256 = ?5 AND source_id = ?6",
                        params![
                            0_i64,
                            item.new_binding.canonical_path.as_os_str().as_bytes(),
                            item.new_binding.sha256,
                            item.old_binding.canonical_path.as_os_str().as_bytes(),
                            item.old_binding.sha256,
                            source_id,
                        ],
                    )
                    .map_err(|_| ArchiveError::Write("relocate_source"))?;
                if source_changed == 0 {
                    return Err(ArchiveError::Rejected);
                }
                tx.execute(
                    "UPDATE photo_edit
                        SET source_path = ?2, source_sha256 = ?3
                      WHERE source_path = ?4 AND source_sha256 = ?5",
                    params![
                        0_i64,
                        item.new_binding.canonical_path.as_os_str().as_bytes(),
                        item.new_binding.sha256,
                        item.old_binding.canonical_path.as_os_str().as_bytes(),
                        item.old_binding.sha256,
                    ],
                )
                .map_err(|_| ArchiveError::Write("relocate_edit"))?;
            }

            // 所有项目的精确成员绑定一起更新；记录被触碰的项目以推进代次。
            let mut statement = tx
                .prepare(
                    "SELECT project_id FROM project_member
                      WHERE path_bytes = ?1 AND expected_sha256 = ?2",
                )
                .map_err(|_| ArchiveError::Write("relocate_members_prepare"))?;
            let ids = statement
                .query_map(
                    params![
                        item.old_binding.canonical_path.as_os_str().as_bytes(),
                        item.old_binding.sha256
                    ],
                    |row| row.get::<_, String>(0),
                )
                .map_err(|_| ArchiveError::Write("relocate_members_query"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ArchiveError::Write("relocate_members_rows"))?;
            drop(statement);
            for id in ids {
                tx.execute(
                    "UPDATE project_member
                        SET path_bytes = ?2, expected_sha256 = ?3
                      WHERE project_id = ?4 AND path_bytes = ?5 AND expected_sha256 = ?6",
                    params![
                        0_i64,
                        item.new_binding.canonical_path.as_os_str().as_bytes(),
                        item.new_binding.sha256,
                        id,
                        item.old_binding.canonical_path.as_os_str().as_bytes(),
                        item.old_binding.sha256,
                    ],
                )
                .map_err(|_| ArchiveError::Write("relocate_member"))?;
                if !touched_projects.contains(&id) {
                    touched_projects.push(id);
                }
            }

            // V3-06：命名组图成员与普通标记按精确旧绑定一起迁移；无组/无档也迁已存在的引用。
            let old_path = item.old_binding.canonical_path.as_os_str().as_bytes();
            let old_sha = &item.old_binding.sha256;
            let new_path = item.new_binding.canonical_path.as_os_str().as_bytes();
            let new_sha = &item.new_binding.sha256;
            let mut set_stmt = tx
                .prepare(
                    "SELECT DISTINCT set_id FROM photo_set_member
                      WHERE path_bytes = ?1 AND expected_sha256 = ?2",
                )
                .map_err(|_| ArchiveError::Write("relocate_set_members_prepare"))?;
            let set_ids = set_stmt
                .query_map(params![old_path, old_sha], |row| row.get::<_, String>(0))
                .map_err(|_| ArchiveError::Write("relocate_set_members_query"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ArchiveError::Write("relocate_set_members_rows"))?;
            drop(set_stmt);
            for set_id in set_ids {
                tx.execute(
                    "UPDATE photo_set_member
                        SET path_bytes = ?2, expected_sha256 = ?3
                      WHERE set_id = ?1 AND path_bytes = ?4 AND expected_sha256 = ?5",
                    params![set_id, new_path, new_sha, old_path, old_sha],
                )
                .map_err(|_| ArchiveError::Write("relocate_set_member"))?;
                // 组图修订推进，使在途编辑失效；布局与版本引用保持不变。
                tx.execute(
                    "UPDATE photo_set SET revision = revision + 1, updated_at = ?2 WHERE set_id = ?1",
                    params![set_id, super::now_seconds()],
                )
                .map_err(|_| ArchiveError::Write("relocate_set_generation"))?;
            }
            // 普通标记：内容摘要随重连更新，路径随新位置；flag/revision 原样保留。
            tx.execute(
                "UPDATE photo_mark
                    SET path_bytes = ?1, source_sha256 = ?2
                  WHERE path_bytes = ?3 AND source_sha256 = ?4",
                params![new_path, new_sha, old_path, old_sha],
            )
            .map_err(|_| ArchiveError::Write("relocate_mark"))?;
            // 配对两侧路径随重连更新（共享标记与关系保留）。
            tx.execute(
                "UPDATE pair_group SET raw_path = ?1 WHERE raw_path = ?2 AND raw_sha256 = ?3",
                params![new_path, old_path, old_sha],
            )
            .map_err(|_| ArchiveError::Write("relocate_pair_raw"))?;
            tx.execute(
                "UPDATE pair_group SET jpeg_path = ?1 WHERE jpeg_path = ?2 AND jpeg_sha256 = ?3",
                params![new_path, old_path, old_sha],
            )
            .map_err(|_| ArchiveError::Write("relocate_pair_jpeg"))?;
        }
        if !touched_projects.is_empty() {
            if let Some(root) = new_root {
                tx.execute(
                    "UPDATE project SET root_path = ?1 WHERE project_id = ?2",
                    params![root.as_os_str().as_bytes(), project_id],
                )
                .map_err(|_| ArchiveError::Write("relocate_root"))?;
            }
            for id in &touched_projects {
                tx.execute(
                    "UPDATE project SET binding_generation = binding_generation + 1
                      WHERE project_id = ?1",
                    params![id],
                )
                .map_err(|_| ArchiveError::Write("relocate_generation"))?;
            }
        }
        // 在同一事务内读回代次，避免提交后再取连接锁自锁。无项目重连（空 ID）没有
        // 发起项目行，代次返回 0；受影响项目的成员引用仍已在此事务内一并更新。
        let generation: i64 = if project_id.is_empty() {
            0
        } else {
            tx.query_row(
                "SELECT binding_generation FROM project WHERE project_id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_generation_read"))?
        };
        let set_revision: i64 = if let Some((set_id, _, _)) = set_guard {
            tx.query_row(
                "SELECT revision FROM photo_set WHERE set_id = ?1",
                params![set_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("relocate_set_revision"))?
        } else {
            0
        };
        tx.commit()
            .map_err(|_| ArchiveError::Write("relocate_commit"))?;
        Ok((generation as u64, set_revision as u64))
    }

    /// 按旧绑定查 `source_id`；无档案时返回 `None`。
    pub fn source_id_for(&self, binding: &SourceBinding) -> Result<Option<i64>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT source_id FROM photo_source WHERE source_path = ?1 AND source_sha256 = ?2",
            params![
                binding.canonical_path.as_os_str().as_bytes(),
                binding.sha256
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("source_id_probe"))
    }

    /// V4-06/2.4：按重连不变的 `source_id` 读取档库当前绑定，并核对同属该来源的已保存版本 ID。
    /// 用于档库重连已提交但本机最近记录尚未写回时凭稳定身份找回新路径。
    pub fn source_binding_for_id(
        &self,
        source_id: i64,
        expected_variant_id: Option<&str>,
    ) -> Result<Option<SourceBinding>, ArchiveError> {
        let conn = self.connection()?;
        let row: Option<(Vec<u8>, String)> = conn
            .query_row(
                "SELECT source_path, source_sha256 FROM photo_source WHERE source_id = ?1",
                params![source_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("source_binding_probe"))?;
        let Some((path, sha)) = row else {
            return Ok(None);
        };
        if let Some(variant_id) = expected_variant_id.filter(|s| !s.is_empty()) {
            let hit: Option<String> = conn
                .query_row(
                    "SELECT variant_id FROM photo_edit
                      WHERE source_id = ?1 AND variant_id = ?2 AND revision > 0 AND revision_token != ''
                      LIMIT 1",
                    params![source_id, variant_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("source_binding_variant"))?;
            if hit.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(SourceBinding::new(path_from_bytes(&path), sha)))
    }

    /// 列出所有已存编辑的源绑定，供无项目重连挑选旧身份。有界分页，只返回展示所需字段。
    pub fn known_sources(
        &self,
        limit: usize,
        offset: usize,
        name_contains: Option<&str>,
    ) -> Result<Vec<SourceBinding>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT source_path, source_sha256 FROM photo_source
                  ORDER BY source_id LIMIT ?1 OFFSET ?2",
            )
            .map_err(|_| ArchiveError::Write("known_sources_prepare"))?;
        let rows = statement
            .query_map(params![limit as i64, offset as i64], |row| {
                let path: Vec<u8> = row.get(0)?;
                let sha: String = row.get(1)?;
                Ok(SourceBinding::new(path_from_bytes(&path), sha))
            })
            .map_err(|_| ArchiveError::Write("known_sources_query"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("known_sources_rows"))?;
        Ok(match name_contains {
            Some(needle) => rows
                .into_iter()
                .filter(|binding| {
                    binding
                        .canonical_path
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().contains(needle))
                })
                .collect(),
            None => rows,
        })
    }
}
