//! V3-02 · 升级前保护与副本迁移（R3）。
//!
//! 目标结构投入使用**之前**：先把旧库按原结构封装成带原库版本的独立 `.lcbackup`，
//! 回读校验后长期保留（不参加自动轮换）；再从已验副本解出私有工作副本，只在副本上
//! 走既有迁移链，校验后 checkpoint／关库、按目标结构复核并重算安装摘要。安装交给
//! `switch` 的同一套可回退记录，确认票只认最终候选文件及其新摘要。
//!
//! 原库在候选验证通过前不被改写；无法解释的版本／文档／引用一律停止并保留原库。

#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::BackupError;
use super::flow;
use crate::archive::{self, ARCHIVE_USER_VERSION};

/// 升级前副本所在目录（应用管理，自动轮换不碰）。
const PRE_UPGRADE_DIR: &str = "pre-upgrade";

/// 一份已准备好、可交给 `switch` 安装的升级候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeCandidate {
    /// 通过原结构校验并迁移到目标版本的工作副本（安装件来源）。
    pub staged_snapshot: PathBuf,
    /// 迁移后工作副本的最终摘要；安装凭据必须认它，而非升级前副本摘要。
    pub final_sha: String,
    /// 保留的升级前 `.lcbackup` 路径。
    pub pre_upgrade_backup: PathBuf,
    pub from_version: i32,
    pub to_version: i32,
}

/// 检测档库版本。未建库返回 `None`；`0` 或高于本构建返回不可解释；已是目标返回 `None`。
///
/// # Errors
///
/// 无法识别或版本越界返回 [`BackupError::Rejected`] / [`BackupError::Undecidable`]。
pub fn needs_upgrade(db_path: &Path) -> Result<Option<i32>, BackupError> {
    if !db_path.exists() {
        return Ok(None);
    }
    let (version, fresh) =
        archive::inspect_version(db_path).map_err(|_| BackupError::Rejected("db_version"))?;
    if fresh || version <= 0 {
        return Err(BackupError::Rejected("db_version_zero"));
    }
    if version > ARCHIVE_USER_VERSION {
        return Err(BackupError::Rejected("db_version_newer"));
    }
    if version == ARCHIVE_USER_VERSION {
        return Ok(None);
    }
    Ok(Some(version))
}

/// 在应用数据根下保留升级前整库副本：按原结构封装成 `.lcbackup`，回读无误后独立留存。
/// 目标位于应用管理的 `pre-upgrade/` 子目录，与自动轮换的备份目录分离，不会被轮换清理；
/// 因此这里不给 `format::create` 传 `forbidden_root`（那用于拦用户自选目标落进应用数据）。
///
/// # Errors
///
/// 快照、封装或回读失败返回 [`BackupError`]。
pub fn preserve_pre_upgrade(
    db_path: &Path,
    data_root: &Path,
    version: i32,
) -> Result<PathBuf, BackupError> {
    let dir = data_root.join(PRE_UPGRADE_DIR);
    std::fs::create_dir_all(&dir).map_err(|_| BackupError::Io("pre_upgrade_dir"))?;
    let op_id = flow::new_id("pre-");
    let snapshot = dir.join(format!("{op_id}.snapshot.sqlite3"));
    // 只读连接 + VACUUM INTO 取含已提交 WAL 的一致快照，不复制活主文件、不改日志模式。
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BackupError::Rejected("pre_upgrade_open"))?;
    let quoted = snapshot.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{quoted}'"))
        .map_err(|_| BackupError::Rejected("pre_upgrade_vacuum"))?;
    drop(conn);

    let backup = dir.join(format!("{op_id}.lcbackup"));
    // create 返回整封摘要；open_into_staging 内部已按尾部摘要校验负载完整，
    // 回读这里只需确认封装头带的是原库版本（不是目标版本）。
    super::format::create(
        &snapshot,
        &backup,
        flow::now_secs(),
        version as u32,
        None,
        &format!("{op_id}.stage"),
    )
    .map_err(BackupError::from)?;
    let _ = std::fs::remove_file(&snapshot);
    let opened =
        super::format::open_into_staging(&backup, &dir, &format!("{op_id}.verify.sqlite3"))
            .map_err(BackupError::from)?;
    let version_ok = opened.header.db_version == version as u32;
    let staged = opened.staged_snapshot;
    let _ = std::fs::remove_file(&staged);
    if !version_ok {
        return Err(BackupError::Rejected("pre_upgrade_verify"));
    }
    Ok(backup)
}

/// 从升级前整库包解出工作副本，在其中走迁移链到目标结构，校验后返回安装候选。
/// 验收凭据绑定工作副本的最终摘要，而不是升级前副本的摘要。
///
/// # Errors
///
/// 解包、迁移、结构校验或摘要计算失败返回 [`BackupError`]。
pub fn prepare_candidate(
    pre_upgrade: &Path,
    work_dir: &Path,
    from_version: i32,
) -> Result<UpgradeCandidate, BackupError> {
    std::fs::create_dir_all(work_dir).map_err(|_| BackupError::Io("upgrade_work_dir"))?;
    let opened = super::format::open_into_staging(
        pre_upgrade,
        work_dir,
        &format!("work-{}.sqlite3", flow::new_id("")),
    )
    .map_err(BackupError::from)?;
    if opened.header.db_version != from_version as u32 {
        let _ = std::fs::remove_file(&opened.staged_snapshot);
        return Err(BackupError::Rejected("upgrade_source_version"));
    }
    let work = opened.staged_snapshot;

    // 工作副本上跑既有迁移链（备份目录指向 work_dir，不碰应用数据根）。
    {
        let mut conn =
            Connection::open(&work).map_err(|_| BackupError::Rejected("upgrade_open"))?;
        archive::migrate_to_current(&mut conn, work_dir, from_version)
            .map_err(|_| BackupError::Rejected("upgrade_migrate"))?;
        // checkpoint 把 WAL 写回主文件并截断，随后关连接，确保摘要对应完整落盘内容。
        let busy: (i32, i32, i32) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|_| BackupError::Rejected("upgrade_checkpoint"))?;
        if busy.0 != 0 {
            let _ = std::fs::remove_file(&work);
            return Err(BackupError::Unsettled("upgrade_checkpoint_busy"));
        }
        conn.close()
            .map_err(|_| BackupError::Rejected("upgrade_close"))?;
    }
    // 按目标结构只读复核（结构白名单 + 内容检查），不执行候选里任何 DDL。
    super::schema::validate_schema(&work)?;
    super::inspect::inspect(&work)?;
    let final_sha = super::file_sha256(&work)?;

    Ok(UpgradeCandidate {
        staged_snapshot: work,
        final_sha,
        pre_upgrade_backup: pre_upgrade.to_path_buf(),
        from_version,
        to_version: ARCHIVE_USER_VERSION,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("lc-v302-upgrade-{tag}-{nanos}"));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn missing_and_current_db_need_no_upgrade() {
        let d = temp("none");
        assert_eq!(needs_upgrade(&d.join("nope.sqlite3")).unwrap(), None);
        let db = d.join("cur.sqlite3");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE x(a);").unwrap();
        conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
            .unwrap();
        drop(conn);
        assert_eq!(needs_upgrade(&db).unwrap(), None);
    }

    #[test]
    fn newer_db_is_rejected() {
        let d = temp("newer");
        let db = d.join("db.sqlite3");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE x(a);").unwrap();
        conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION + 1)
            .unwrap();
        drop(conn);
        assert!(matches!(needs_upgrade(&db), Err(BackupError::Rejected(_))));
    }
}
