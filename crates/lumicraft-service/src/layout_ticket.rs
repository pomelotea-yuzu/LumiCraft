//! V3-24 · 排版工作票：冻结场景、稳定行 ID、按行状态与恢复的可测状态机。
//!
//! 分工：本模块只定义「一次提交冻结什么、每行怎样推进、重开后怎样续跑」，
//! 不碰 SQLite、不读像素、不调用编码器（这些分别由 archive、装配层与执行层完成）。
//!
//! 口径（设计 §5、审阅 R4）：
//! - 一次提交冻结一份排版场景（文档、解释版本、可重算来源修订与依赖引用）、
//!   目标规格与逐行矩形/序号/文件名。同行共享场景，行 ID 稳定且贯穿全流程。
//! - 共享对象须先落盘并核验，再接纳工作票；失败保留草稿，不留下悬空引用。
//! - 完成/取消/重试/结算按行 ID；重开只续未完成项，已发布文件不动。
//! - 冻结后作品的重排、换片、调序、换字体或清缓存都不改变已接纳的行。

#![allow(clippy::missing_errors_doc)]

use serde::{Deserialize, Serialize};

/// 冻结的成像身份：解释版本 + 依赖摘要，缺件时单项受阻。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenScene {
    /// 排版文档内容身份。
    pub document_key: String,
    /// 布局算子/引擎版本，决定取景与合成解释。
    pub engine: String,
    /// 可重算的来源修订与有效依赖引用（内容身份，不含路径）。
    pub source_refs: Vec<String>,
    /// 覆盖对象与字形的可核验身份（同一场景只存一份）。
    pub object_refs: Vec<String>,
    /// 冻结的排版文档 JSON（typed，续跑按它重建场景）。
    pub document_json: String,
    /// V4-20：冻结的可见题签解析文本（节点 ID → 文字行与字形身份；续跑不再读源片）。
    #[serde(default)]
    pub caption_texts: Vec<FrozenCaptionText>,
    /// V4-20：可见题签在目标尺度的实际字体、字形记录与覆盖率（续跑直接装配）。
    #[serde(default)]
    pub caption_glyphs: Vec<FrozenCaptionGlyph>,
    /// V4-20 任务12：可见普通文字在目标尺度的字形记录与覆盖率（续跑直接装配，不重排字体）。
    #[serde(default)]
    pub text_glyphs: Vec<FrozenCaptionGlyph>,
    /// V4-20 任务13：该场景是否已冻结普通文字字形（旧票缺省 false，沿用运行时装配）。
    #[serde(default)]
    pub text_glyphs_frozen: bool,
}

/// V4-20：冻结的题签解析结果（节点 ID → 排进画面的文字行与字形身份）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenCaptionText {
    pub node_id: u64,
    pub lines: Vec<String>,
    /// 与 `object_refs` 中 `glyph:` 引用一致的字形身份。
    pub glyph_ref: String,
}

/// V4-20：冻结的题签字形记录与目标尺度覆盖率（不可变场景依赖）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenCaptionGlyph {
    pub node_id: u64,
    pub glyph_ref: String,
    /// Core Text 字形布局记录 JSON（含实际字体与回退位置）。
    pub layout_json: String,
    /// 实际采用的字体集合（含回退）。
    pub fonts: Vec<String>,
    pub missing_glyphs: usize,
    /// 目标尺度覆盖率（8 位，行优先顶行在前，base64）。
    pub width: u32,
    pub height: u32,
    pub coverage_base64: String,
}

/// V4-20 任务13 · 一次发布尝试的持久意图：用于中断后核对目录、暂存与成片身份。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishIntent {
    /// 行尝试号（与 `row.attempt` 一致，旧领取不能推进较新结算）。
    pub attempt: u64,
    /// 派工时目录身份（规范路径与文件系统身份摘要）。
    pub directory_identity: String,
    /// 目标规范路径。
    pub path: String,
    pub file_name: String,
    /// 同目录暂存文件名（结算前保留供中断核对）。
    pub temp_file_name: String,
    /// 预期成片摘要（小写十六进制）。
    pub expected_sha256: String,
}

/// 一行的冻结目标。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTicketRow {
    /// 稳定行 ID（全流程的键，与照片身份分离）。
    pub row_id: String,
    /// 网格位置索引。
    pub index: u32,
    /// 出片序号（发布顺序）。
    pub ordinal: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub file_name: String,
    pub format: String,
    pub state: RowState,
    /// 已发布文件字节数；仅 `Published` 有值。
    pub bytes: Option<u64>,
    /// 单次写入失败的可重试原因。
    pub reason: Option<String>,
    /// 尝试次数（重试递增）。
    pub attempt: u64,
    /// V3-27：写盘前记录的预期摘要（发布证据）；旧票没有该字段时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// V4-20 任务12：`scenes` 下标（旧票或缺省 0 使用旧单场景）。
    #[serde(default)]
    pub scene_index: usize,
    /// V4-20 任务12：套版对应的草稿行 ID（仅溯源；整幅/切片为空）。
    #[serde(default)]
    pub draft_row_id: String,
    /// V4-20 任务13：发布意图（写盘前持久，结算成功后清空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_intent: Option<PublishIntent>,
}

/// 行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RowState {
    Pending,
    Running,
    Published,
    Failed,
    Cancelled,
    NotRun,
    /// 发布意图已写但终态不明，需人工核对。
    NeedsReconcile,
}

/// 一张排版工作票：一批行共享一份冻结场景。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTicket {
    pub batch_id: String,
    /// 目标目录（由交付层解析为原生路径，票内只存字符串投影）。
    pub target_dir: String,
    pub scene: FrozenScene,
    pub rows: Vec<LayoutTicketRow>,
    /// 是否已停止接项/取消。
    pub stopped: bool,
    /// 冻结时的作品修订，防止旧票按新作品续跑。
    pub frozen_revision: u64,
    /// V4-20 任务12：`whole`（旧票或整幅）、`slice`（切片）、`batch`（套版逐行多场景）。
    #[serde(default)]
    pub mode: String,
    /// V4-20 任务12：切片行共用的整幅目标尺寸（0 表示为旧整幅票，按行宽高求值）。
    #[serde(default)]
    pub scene_width: u32,
    #[serde(default)]
    pub scene_height: u32,
    /// V4-20 任务12：套版逐行各自引用的冻结场景（空表示沿用单场景 `scene`）。
    #[serde(default)]
    pub scenes: Vec<FrozenScene>,
    /// V4-20 任务12：套版来源草稿 ID（仅溯源）。
    #[serde(default)]
    pub draft_id: String,
    /// V4-20 任务13：冻结时的目标目录身份（同路径换目录后拒绝写出）。
    #[serde(default)]
    pub directory_key: String,
}

impl LayoutTicket {
    #[must_use]
    pub fn identity(&self) -> &str {
        &self.batch_id
    }

    /// 尚未完成的行（重开续跑集合）。
    #[must_use]
    pub fn unfinished(&self) -> Vec<&LayoutTicketRow> {
        self.rows
            .iter()
            .filter(|r| !matches!(r.state, RowState::Published | RowState::Cancelled))
            .collect()
    }

    /// V4-20 任务12：某行使用的冻结场景（套版按行引用自己的场景；旧票单场景）。
    #[must_use]
    pub fn scene_for_row(&self, row: &LayoutTicketRow) -> &FrozenScene {
        if self.scenes.is_empty() {
            &self.scene
        } else {
            self.scenes.get(row.scene_index).unwrap_or(&self.scene)
        }
    }

    /// 切片票：行矩形为整幅目标画布上的像素矩形。
    #[must_use]
    pub fn is_slice(&self) -> bool {
        self.mode == "slice" && self.scene_width > 0 && self.scene_height > 0
    }

    /// 全部完成（含取消）时为真。
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.rows.iter().all(|r| {
            matches!(
                r.state,
                RowState::Published | RowState::Cancelled | RowState::NotRun
            )
        })
    }
}

/// 新建工作票前的冻结校验：共享对象是否已落盘并核验。
///
/// 返回 `false` 表示有对象缺失/未核验，调用方须保留草稿、不接纳工作票。
#[must_use]
pub fn scene_objects_verified(scene: &FrozenScene, available: &[String]) -> bool {
    scene
        .source_refs
        .iter()
        .chain(scene.object_refs.iter())
        .all(|r| available.contains(r))
}

/// 按当前尝试号核对：给定代次与行尝试号不符则拒绝（旧领取/旧回执不能推进较新结算）。
fn check_attempt(row: &LayoutTicketRow, expected_attempt: Option<u64>) -> Result<(), &'static str> {
    if let Some(expected) = expected_attempt
        && row.attempt != expected
    {
        return Err("layout_ticket.attempt_stale");
    }
    Ok(())
}

/// 开始一行：Pending/Failed/NotRun → Running，尝试递增。
///
/// `expected_attempt` 非空时须与当前尝试号一致，避免并发派工重复领取。
///
/// # Errors
/// 行不存在、状态不可开始（已发布/已取消）、票已停止或尝试号过期时返回稳定错误。
pub fn begin_row(
    ticket: &mut LayoutTicket,
    row_id: &str,
    expected_attempt: Option<u64>,
) -> Result<(), &'static str> {
    if ticket.stopped {
        return Err("layout_ticket.stopped");
    }
    let row = ticket
        .rows
        .iter_mut()
        .find(|r| r.row_id == row_id)
        .ok_or("layout_ticket.no_row")?;
    check_attempt(row, expected_attempt)?;
    match row.state {
        RowState::Pending | RowState::Failed | RowState::NotRun => {
            row.state = RowState::Running;
            row.attempt += 1;
            row.reason = None;
            row.publish_intent = None;
            Ok(())
        }
        _ => Err("layout_ticket.bad_state"),
    }
}

/// 发布一行：Running → Published，记录字节数并清空发布意图。
///
/// `expected_attempt` 非空时须与当前尝试号一致（结算前保留意图供中断核对）。
///
/// # Errors
/// 行不存在、不在 Running 或尝试号过期时返回稳定错误。
pub fn publish_row(
    ticket: &mut LayoutTicket,
    row_id: &str,
    bytes: u64,
    expected_attempt: Option<u64>,
) -> Result<(), &'static str> {
    let row = ticket
        .rows
        .iter_mut()
        .find(|r| r.row_id == row_id)
        .ok_or("layout_ticket.no_row")?;
    if row.state != RowState::Running {
        return Err("layout_ticket.not_running");
    }
    check_attempt(row, expected_attempt)?;
    row.state = RowState::Published;
    row.bytes = Some(bytes);
    row.reason = None;
    row.publish_intent = None;
    Ok(())
}

/// 一行写入失败：Running → Failed（可重试），记录稳定原因。
///
/// # Errors
/// 行不存在、不在 Running 或尝试号过期时返回稳定错误。
pub fn fail_row(
    ticket: &mut LayoutTicket,
    row_id: &str,
    reason: &str,
    expected_attempt: Option<u64>,
) -> Result<(), &'static str> {
    let row = ticket
        .rows
        .iter_mut()
        .find(|r| r.row_id == row_id)
        .ok_or("layout_ticket.no_row")?;
    if row.state != RowState::Running {
        return Err("layout_ticket.not_running");
    }
    check_attempt(row, expected_attempt)?;
    row.state = RowState::Failed;
    row.reason = Some(reason.to_string());
    row.publish_intent = None;
    Ok(())
}

/// 取消一行：非 Published 行 → Cancelled；已发布文件不动。
///
/// # Errors
/// 行不存在时返回稳定错误。
pub fn cancel_row(ticket: &mut LayoutTicket, row_id: &str) -> Result<(), &'static str> {
    let row = ticket
        .rows
        .iter_mut()
        .find(|r| r.row_id == row_id)
        .ok_or("layout_ticket.no_row")?;
    if row.state != RowState::Published {
        row.state = RowState::Cancelled;
    }
    Ok(())
}

/// 取消整票：停止接项，未发布行取消，已发布保留。
pub fn cancel_ticket(ticket: &mut LayoutTicket) {
    ticket.stopped = true;
    for row in &mut ticket.rows {
        if row.state != RowState::Published {
            row.state = RowState::Cancelled;
        }
    }
}

/// 可续停止：先持久化暂停领取，未发布且未开始的行回到 `NotRun`，
/// 正在发布的行保留 `Running`（由核对决定补结算或复位），`NeedsReconcile` 保留现场。
///
/// 已发布文件与行号不动；继续时按冻结行重领未完成项。
pub fn stop_resumable(ticket: &mut LayoutTicket) {
    ticket.stopped = true;
    for row in &mut ticket.rows {
        if matches!(row.state, RowState::Pending | RowState::Failed) {
            row.state = RowState::NotRun;
            row.reason = Some("layout_ticket.stopped".to_string());
        }
    }
}

/// 重试未完成项：Failed/NeedsReconcile/NotRun → Pending，清原因并解除暂停。
///
/// 已发布与已取消的不动；清临时缓存不影响这些状态，因为冻结对象在票内。
pub fn retry_unfinished(ticket: &mut LayoutTicket) {
    ticket.stopped = false;
    for row in &mut ticket.rows {
        if matches!(
            row.state,
            RowState::Failed | RowState::NotRun | RowState::NeedsReconcile
        ) {
            row.state = RowState::Pending;
            row.reason = None;
            row.publish_intent = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> FrozenScene {
        FrozenScene {
            document_key: "doc".to_string(),
            engine: "0.30.0".to_string(),
            source_refs: vec!["src-a".to_string()],
            object_refs: vec!["obj-a".to_string()],
            document_json: "{}".to_string(),
            caption_texts: Vec::new(),
            caption_glyphs: Vec::new(),
            text_glyphs: Vec::new(),
            text_glyphs_frozen: false,
        }
    }

    fn ticket() -> LayoutTicket {
        LayoutTicket {
            batch_id: "b1".to_string(),
            target_dir: "/out".to_string(),
            scene: scene(),
            rows: (1..=3)
                .map(|i| LayoutTicketRow {
                    row_id: format!("b1:r{i}"),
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
            frozen_revision: 5,

            mode: "whole".to_string(),
            scene_width: 0,
            scene_height: 0,
            scenes: Vec::new(),
            draft_id: String::new(),
            directory_key: String::new(),
        }
    }

    #[test]
    fn scene_verification_requires_all_objects() {
        let s = scene();
        assert!(scene_objects_verified(
            &s,
            &["src-a".to_string(), "obj-a".to_string()]
        ));
        assert!(!scene_objects_verified(&s, &["src-a".to_string()]));
    }

    #[test]
    fn row_lifecycle_publish_fail_retry() {
        let mut t = ticket();
        begin_row(&mut t, "b1:r1", None).unwrap();
        assert_eq!(t.rows[0].state, RowState::Running);
        assert_eq!(t.rows[0].attempt, 1);
        fail_row(&mut t, "b1:r1", "write.fail", None).unwrap();
        assert_eq!(t.rows[0].state, RowState::Failed);
        retry_unfinished(&mut t);
        assert_eq!(t.rows[0].state, RowState::Pending);
        begin_row(&mut t, "b1:r1", None).unwrap();
        publish_row(&mut t, "b1:r1", 123, None).unwrap();
        assert_eq!(t.rows[0].state, RowState::Published);
        assert_eq!(t.rows[0].bytes, Some(123));
        assert_eq!(t.rows[0].attempt, 2);
    }

    #[test]
    fn publish_requires_running_and_bad_state_rejected() {
        let mut t = ticket();
        assert_eq!(
            publish_row(&mut t, "b1:r1", 1, None),
            Err("layout_ticket.not_running")
        );
        begin_row(&mut t, "b1:r1", None).unwrap();
        begin_row(&mut t, "b1:r1", None).unwrap_err(); // 已在 Running
    }

    #[test]
    fn cancel_ticket_keeps_published_and_stops_new_work() {
        let mut t = ticket();
        begin_row(&mut t, "b1:r1", None).unwrap();
        publish_row(&mut t, "b1:r1", 10, None).unwrap();
        cancel_ticket(&mut t);
        assert!(t.stopped);
        assert_eq!(t.rows[0].state, RowState::Published);
        assert_eq!(t.rows[1].state, RowState::Cancelled);
        assert_eq!(
            begin_row(&mut t, "b1:r2", None),
            Err("layout_ticket.stopped")
        );
        assert_eq!(t.unfinished().len(), 0);
        assert!(t.is_settled());
    }

    #[test]
    fn resume_continues_only_unfinished() {
        let mut t = ticket();
        begin_row(&mut t, "b1:r1", None).unwrap();
        publish_row(&mut t, "b1:r1", 10, None).unwrap();
        begin_row(&mut t, "b1:r2", None).unwrap();
        fail_row(&mut t, "b1:r2", "io", None).unwrap();
        let unfinished: Vec<_> = t.unfinished().iter().map(|r| r.row_id.as_str()).collect();
        assert_eq!(unfinished, ["b1:r2", "b1:r3"], "已发布行不重跑");
        retry_unfinished(&mut t);
        assert_eq!(t.rows[0].state, RowState::Published, "冻结后已发布不动");
    }

    #[test]
    fn shared_scene_rows_reference_same_key() {
        let t = ticket();
        assert!(t.rows.iter().all(|_| t.scene.document_key == "doc"));
        assert_eq!(t.frozen_revision, 5);
    }
}
