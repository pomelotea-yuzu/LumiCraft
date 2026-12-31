//! V3-24 · 排版工作票的服务编排：冻结场景、接纳、派工推进与重开续跑。
//!
//! 分工：本模块把纯状态机（`layout_ticket`）与档库持久化连起来，不碰像素与编码。
//! 共享对象先落盘核验再接纳；失败保留草稿，不留下悬空引用。

#![allow(clippy::missing_errors_doc)]

use crate::archive::Archive;
use crate::backup::bundle::migration::{self, MigrationAccess};
use crate::error::ServiceError;
use crate::layout_ticket::{
    FrozenScene, LayoutTicket, LayoutTicketRow, RowState, begin_row, cancel_row, cancel_ticket,
    fail_row, publish_row, retry_unfinished, scene_objects_verified, stop_resumable,
};

/// 生成稳定批次 ID：时间纳秒 + 单调序列，只增不复用。
pub fn new_layout_ticket_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("lt{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

/// 冻结并接纳一张排版工作票。
///
/// `available` 是档库中已落盘且核验过的对象身份集合；缺失任一引用即拒绝接纳，
/// 调用方保留草稿。行的 `row_id` 由调用方按稳定规则生成，与照片身份分离。
///
/// # Errors
/// 对象未核验、票非法或写盘失败时返回稳定错误。
pub fn accept_layout_ticket(
    archive: &Archive,
    ticket: &LayoutTicket,
    available: &[String],
) -> Result<(), ServiceError> {
    if !scene_objects_verified(&ticket.scene, available) {
        return Err(ServiceError::Fault("layout_ticket.objects_unverified"));
    }
    if ticket.rows.is_empty() {
        return Err(ServiceError::Fault("layout_ticket.no_rows"));
    }
    // V4-02：已有迁移批次的整票重提交拒绝覆盖（旧票或重复接纳都不能改动迁移批次）。
    if archive
        .migration_batch("layout", &ticket.batch_id)
        .map_err(|_| ServiceError::Fault("layout_ticket.migration_probe"))?
        .is_some()
    {
        return Err(ServiceError::Fault("layout_ticket.migrated"));
    }
    archive
        .put_layout_ticket(ticket, "running")
        .map_err(|_| ServiceError::Fault("layout_ticket.persist"))
}

/// 载入一张工作票。
///
/// # Errors
/// 票不存在或写盘损坏时返回稳定错误。
pub fn load_layout_ticket(archive: &Archive, batch_id: &str) -> Result<LayoutTicket, ServiceError> {
    archive
        .load_layout_ticket(batch_id)
        .map_err(|_| ServiceError::Fault("layout_ticket.load"))?
        .ok_or(ServiceError::Fault("layout_ticket.missing"))
}

/// 推进一行：载入 → 改状态 → 落盘（同一份冻结场景不变）。
///
/// # Errors
/// 票不存在、状态非法或写盘失败时返回稳定错误。
fn map_ticket_write(error: crate::archive::ArchiveError) -> ServiceError {
    match error {
        crate::archive::ArchiveError::Write(
            "layout_ticket.migrated_paused" | "layout_ticket.migrated",
        ) => ServiceError::Fault("migration.paused"),
        crate::archive::ArchiveError::Write("layout_ticket.migration_stale") => {
            ServiceError::Fault("migration.generation")
        }
        _ => ServiceError::Fault("layout_ticket.persist"),
    }
}

pub fn advance_row<F>(
    archive: &Archive,
    batch_id: &str,
    mutate: F,
) -> Result<LayoutTicket, ServiceError>
where
    F: FnOnce(&mut LayoutTicket) -> Result<(), &'static str>,
{
    // V4-02：行推进共用迁移判断；已迁移批次必须已确认，写入按当前代次受检。
    let expected_generation = match migration::access(archive, "layout", batch_id)? {
        MigrationAccess::Paused(reason) => return Err(ServiceError::Fault(reason)),
        MigrationAccess::Ordinary => None,
        MigrationAccess::Authorized(batch) => Some(batch.generation),
    };
    let mut ticket = load_layout_ticket(archive, batch_id)?;
    mutate(&mut ticket).map_err(ServiceError::Fault)?;
    let state = if ticket.is_settled() {
        "finished"
    } else if ticket.stopped {
        "stopped"
    } else {
        "running"
    };
    archive
        .put_layout_ticket_generation(&ticket, state, expected_generation)
        .map_err(map_ticket_write)?;
    Ok(ticket)
}

/// 开始一行（便捷封装）。
pub fn start_row(
    archive: &Archive,
    batch_id: &str,
    row_id: &str,
    expected_attempt: Option<u64>,
) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| {
        begin_row(t, row_id, expected_attempt)
    })
}

/// 发布一行（便捷封装）。
pub fn finish_row(
    archive: &Archive,
    batch_id: &str,
    row_id: &str,
    bytes: u64,
    expected_attempt: Option<u64>,
) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| {
        publish_row(t, row_id, bytes, expected_attempt)
    })
}

/// 失败一行（便捷封装）。
pub fn mark_row_failed(
    archive: &Archive,
    batch_id: &str,
    row_id: &str,
    reason: &str,
    expected_attempt: Option<u64>,
) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| {
        fail_row(t, row_id, reason, expected_attempt)
    })
}

/// 取消一行（便捷封装）。
pub fn cancel_one_row(
    archive: &Archive,
    batch_id: &str,
    row_id: &str,
) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| cancel_row(t, row_id))
}

/// 取消整票（便捷封装）。
pub fn cancel_all(archive: &Archive, batch_id: &str) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| {
        cancel_ticket(t);
        Ok(())
    })
}

/// 可续停止：持久化暂停领取，未派工行回到 `NotRun`；已发布行不动。
pub fn stop_resumable_ticket(
    archive: &Archive,
    batch_id: &str,
) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| {
        stop_resumable(t);
        Ok(())
    })
}

/// 重开续跑：只把未完成项复位，已发布行不动。
pub fn resume_ticket(archive: &Archive, batch_id: &str) -> Result<LayoutTicket, ServiceError> {
    advance_row(archive, batch_id, |t| {
        retry_unfinished(t);
        Ok(())
    })
}

/// 列出未结算工作票（重开入口）。
///
/// # Errors
/// 存档查询失败时返回稳定错误。
pub fn unfinished_tickets(archive: &Archive) -> Result<Vec<LayoutTicket>, ServiceError> {
    archive
        .unfinished_layout_tickets()
        .map_err(|_| ServiceError::Fault("layout_ticket.list"))
}

/// 构造冻结场景（服务入口）：把作品文档 JSON 与对象身份填入。
#[must_use]
pub fn freeze_scene(
    document_json: String,
    document_key: String,
    engine: &str,
    source_refs: Vec<String>,
    object_refs: Vec<String>,
) -> FrozenScene {
    FrozenScene {
        document_key,
        engine: engine.to_string(),
        source_refs,
        object_refs,
        document_json,
        caption_texts: Vec::new(),
        caption_glyphs: Vec::new(),
        text_glyphs: Vec::new(),
        text_glyphs_frozen: false,
    }
}

/// 从切片计划行生成工作票行（稳定 ID = 批次 ID + 序号）。
#[must_use]
pub fn ticket_rows(
    batch_id: &str,
    plan: &crate::layout_slice_plan::SlicePlan,
) -> Vec<LayoutTicketRow> {
    plan.lines
        .iter()
        .map(|line| LayoutTicketRow {
            row_id: format!("{batch_id}:r{}", line.ordinal),
            index: line.index,
            ordinal: line.ordinal,
            x: line.x,
            y: line.y,
            width: line.width,
            height: line.height,
            file_name: line.file_name.clone(),
            format: if std::path::Path::new(&line.file_name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            {
                "png".to_string()
            } else {
                "jpeg".to_string()
            },
            state: RowState::Pending,
            bytes: None,
            reason: None,
            attempt: 0,
            sha256: None,
            scene_index: 0,
            draft_row_id: String::new(),

            publish_intent: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(tag: &str) -> (std::path::PathBuf, Archive) {
        let dir = std::env::temp_dir().join(format!(
            "lc-v324-ticket-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let a = Archive::open(&dir).unwrap();
        (dir, a)
    }

    fn ticket(batch: &str) -> LayoutTicket {
        LayoutTicket {
            batch_id: batch.to_string(),
            target_dir: "/out".to_string(),
            scene: freeze_scene(
                "{}".to_string(),
                "doc".to_string(),
                "0.30.0",
                vec!["src".to_string()],
                vec!["obj".to_string()],
            ),
            rows: (1..=2)
                .map(|i| LayoutTicketRow {
                    row_id: format!("{batch}:r{i}"),
                    index: i - 1,
                    ordinal: i,
                    x: 0,
                    y: 0,
                    width: 10,
                    height: 10,
                    file_name: format!("p{i}.png"),
                    format: "png".to_string(),
                    state: RowState::Pending,
                    bytes: None,
                    reason: None,
                    attempt: 0,
                    sha256: None,
                    scene_index: 0,
                    draft_row_id: String::new(),
                    publish_intent: None,
                })
                .collect(),
            stopped: false,
            frozen_revision: 1,

            mode: "whole".to_string(),
            scene_width: 0,
            scene_height: 0,
            scenes: Vec::new(),
            draft_id: String::new(),
            directory_key: String::new(),
        }
    }

    #[test]
    fn accept_requires_verified_objects() {
        let (_dir, a) = archive("verify");
        let t = ticket("b1");
        assert!(accept_layout_ticket(&a, &t, &["src".to_string()]).is_err());
        accept_layout_ticket(&a, &t, &["src".to_string(), "obj".to_string()]).unwrap();
        assert_eq!(load_layout_ticket(&a, "b1").unwrap().rows.len(), 2);
    }

    #[test]
    fn dispatch_publish_and_resume_keep_published() {
        let (_dir, a) = archive("dispatch");
        let t = ticket("b2");
        accept_layout_ticket(&a, &t, &["src".to_string(), "obj".to_string()]).unwrap();
        start_row(&a, "b2", "b2:r1", None).unwrap();
        finish_row(&a, "b2", "b2:r1", 100, None).unwrap();
        start_row(&a, "b2", "b2:r2", None).unwrap();
        mark_row_failed(&a, "b2", "b2:r2", "io", None).unwrap();
        let pending = unfinished_tickets(&a).unwrap();
        assert_eq!(pending.len(), 1);
        resume_ticket(&a, "b2").unwrap();
        let resumed = load_layout_ticket(&a, "b2").unwrap();
        assert_eq!(resumed.rows[0].state, RowState::Published, "已发布不动");
        assert_eq!(resumed.rows[1].state, RowState::Pending, "失败项复位");
    }

    #[test]
    fn cancel_ticket_settles_and_stops() {
        let (_dir, a) = archive("cancel");
        let t = ticket("b3");
        accept_layout_ticket(&a, &t, &["src".to_string(), "obj".to_string()]).unwrap();
        start_row(&a, "b3", "b3:r1", None).unwrap();
        finish_row(&a, "b3", "b3:r1", 10, None).unwrap();
        cancel_all(&a, "b3").unwrap();
        let t = load_layout_ticket(&a, "b3").unwrap();
        assert!(t.stopped);
        assert_eq!(t.rows[0].state, RowState::Published);
        assert_eq!(t.rows[1].state, RowState::Cancelled);
        assert_eq!(unfinished_tickets(&a).unwrap().len(), 0, "结算后不再续跑");
    }

    #[test]
    fn ticket_rows_from_slice_plan_use_stable_ids() {
        let mut doc = lumicraft_core::LayoutDocument::blank(100, 100);
        doc.slices = Some(lumicraft_core::SliceSettings::grid(1, 2));
        let plan = crate::layout_slice_plan::build_slice_plan(&doc, 100, "p").unwrap();
        let rows = ticket_rows("batch", &plan);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].row_id, "batch:r1");
        assert_eq!(rows[1].row_id, "batch:r2");
    }
}
