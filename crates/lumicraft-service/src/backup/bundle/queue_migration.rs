//! V3-26/2.5 · 跨目录恢复冻结队列的分类、持久暂停与新尝试身份。
//!
//! 快照保留照片与排版的冻结输入、规格、行 ID、次序与已知行状态。恢复后队列**先暂停**，
//! 按行分类：已完成的显示"源档已完成"并移出待调度；有旧尝试但结果未决的标为待核对，
//! 不自动调度；尚未开始或有确切未发布结果的可在核对新目标后继续，并分配新尝试身份。
//!
//! 旧目标路径与发布账本只用于只读核对；写出与临时文件清理只用本次确认的位置与新尝试身份。
//! 严重边界（独立审阅第 2 条）：本机日志的位置和旧目标文件属于另一台机器，不能把"找不到
//! 完成证据"误判为需重做已完成行。

use std::fmt::Write as _;

use super::BundleError;

/// 恢复后一行的分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MigrationClass {
    /// 源档已完成：档库已有完成记录，保留结果，不自动调度。
    SourceCompleted,
    /// 已核实发布但未结算：旧尝试的成片文件与凭据吻合，归入已完成（补结算），不重做。
    VerifiedPublished,
    /// 有旧尝试身份但发布结果未决：待核对，不自动调度。
    NeedsReconcile,
    /// 尚未开始或有确切未发布结果：可核对新计划后继续。
    Resumable,
    /// 依赖缺件：只影响该行，用户确认后可另出到新文件。
    MissingDependency,
}

impl MigrationClass {
    /// 稳定字符串（持久化与界面共用）。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        class_str(self)
    }

    /// 从持久化的稳定字符串解析；未知值返回 `None`。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "sourceCompleted" => Some(Self::SourceCompleted),
            "verifiedPublished" => Some(Self::VerifiedPublished),
            "needsReconcile" => Some(Self::NeedsReconcile),
            "resumable" => Some(Self::Resumable),
            "missingDependency" => Some(Self::MissingDependency),
            _ => None,
        }
    }
}

/// 一行冻结输入的迁移决策。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowDecision {
    /// 稳定行 ID（排版成片用行 ID，旧照片队列回退到照片 ID）。
    pub row_id: String,
    pub ordinal: u32,
    pub class: MigrationClass,
    /// 是否为该行分配新发布尝试身份。
    pub new_attempt: bool,
    /// 新尝试身份（仅 `new_attempt` 时非空）。
    pub attempt_id: String,
    /// 分类理由（稳定码，供界面展示）。
    pub reason: &'static str,
}

/// 一行冻结输入的分类输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenRow {
    pub row_id: String,
    pub ordinal: u32,
    /// 档库中的行状态（来自快照 payload）。
    pub state: &'static str,
    /// 旧尝试身份（`journal_key`）：有值表示曾尝试发布。
    pub old_attempt: Option<String>,
    /// 档库是否已有可核验的完成记录（本机账本之外的权威记录）。
    pub has_completion_record: bool,
    /// 是否存在可归属于该行的发布凭据与匹配文件。
    pub has_matching_artifact: bool,
    /// 该行冻结输入依赖是否已齐备。
    pub inputs_available: bool,
}

/// 迁移选项：新尝试身份前缀由调用方提供，保证跨重启不复用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationOptions {
    pub attempt_prefix: String,
    pub seq_start: u64,
}

/// 对一批冻结行分类并分配新尝试身份。
///
/// 分类优先级：缺件 → 完成 → 已核实发布 → 待核对 → 可续。已完成、已核实发布与待核对行
/// 都不分配新尝试，移出待调度；只有可续行获得新尝试身份，沿用冻结修订与行身份。
#[must_use]
pub fn classify(rows: &[FrozenRow], options: &MigrationOptions) -> Vec<RowDecision> {
    let mut seq = options.seq_start;
    rows.iter()
        .map(|row| {
            let (class, reason, new_attempt) = if !row.inputs_available {
                (
                    MigrationClass::MissingDependency,
                    "migration.input_missing",
                    false,
                )
            } else if row.has_completion_record {
                // 档库已有完成记录即"源档已完成"：目标机无发布账本也保留结果。
                (
                    MigrationClass::SourceCompleted,
                    "migration.source_completed",
                    false,
                )
            } else if row.old_attempt.is_some() && row.has_matching_artifact {
                // 有旧尝试且找到可归属的发布凭据与匹配成片：归入已完成，不重做。
                (
                    MigrationClass::VerifiedPublished,
                    "migration.verified_published",
                    false,
                )
            } else if row.old_attempt.is_some() {
                // 有旧尝试但找不到可归属的发布凭据/匹配文件 → 待核对，绝不自动重做。
                (
                    MigrationClass::NeedsReconcile,
                    "migration.needs_reconcile",
                    false,
                )
            } else {
                // 尚未开始，或有确切未发布结果（可证明未发布）→ 可续。
                (MigrationClass::Resumable, "migration.resumable", true)
            };
            let attempt_id = if new_attempt {
                let id = format!("{}-{:016x}", options.attempt_prefix, seq);
                seq += 1;
                id
            } else {
                String::new()
            };
            RowDecision {
                row_id: row.row_id.clone(),
                ordinal: row.ordinal,
                class,
                new_attempt,
                attempt_id,
                reason,
            }
        })
        .collect()
}

/// 迁移暂停报告：持久化的分类结果与是否允许调度。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationPause {
    pub schema: u32,
    pub op_id: String,
    /// 队列种类："photo" 或 "layout"。
    pub queue_kind: String,
    pub paused: bool,
    pub decisions: Vec<RowDecision>,
}

impl MigrationPause {
    /// 稳定序列化。
    ///
    /// # Errors
    ///
    /// 序列化失败（当前定义下不会发生）。
    pub fn to_json(&self) -> Result<String, BundleError> {
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"schema\":{},\"opId\":\"{}\",\"queueKind\":\"{}\",\"paused\":{},\"decisions\":[",
            self.schema,
            escape_json(&self.op_id),
            escape_json(&self.queue_kind),
            self.paused
        );
        for (i, d) in self.decisions.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"rowId\":\"{}\",\"ordinal\":{},\"class\":\"{}\",\"newAttempt\":{},\"attemptId\":\"{}\",\"reason\":\"{}\"}}",
                escape_json(&d.row_id),
                d.ordinal,
                class_str(d.class),
                d.new_attempt,
                escape_json(&d.attempt_id),
                d.reason
            );
        }
        out.push_str("]}");
        Ok(out)
    }

    /// 从 JSON 恢复迁移暂停报告；版本不符或字段非法拒绝。
    ///
    /// # Errors
    ///
    /// JSON 非法、版本不符或字段类型错误。
    pub fn from_json(text: &str) -> Result<Self, BundleError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| BundleError::Scan("migration_json"))?;
        let schema = value
            .get("schema")
            .and_then(serde_json::Value::as_u64)
            .ok_or(BundleError::Scan("migration_schema"))?;
        if schema != 1 {
            return Err(BundleError::Scan("migration_version"));
        }
        let string = |key: &str| -> Result<String, BundleError> {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .ok_or(BundleError::Scan("migration_string"))
        };
        let mut decisions = Vec::new();
        if let Some(arr) = value.get("decisions").and_then(serde_json::Value::as_array) {
            for item in arr {
                let class = match item
                    .get("class")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(BundleError::Scan("migration_class"))?
                {
                    "sourceCompleted" => MigrationClass::SourceCompleted,
                    "verifiedPublished" => MigrationClass::VerifiedPublished,
                    "needsReconcile" => MigrationClass::NeedsReconcile,
                    "resumable" => MigrationClass::Resumable,
                    "missingDependency" => MigrationClass::MissingDependency,
                    _ => return Err(BundleError::Scan("migration_class")),
                };
                decisions.push(RowDecision {
                    row_id: item
                        .get("rowId")
                        .and_then(serde_json::Value::as_str)
                        .ok_or(BundleError::Scan("migration_row"))?
                        .to_string(),
                    ordinal: u32::try_from(
                        item.get("ordinal")
                            .and_then(serde_json::Value::as_u64)
                            .ok_or(BundleError::Scan("migration_ordinal"))?,
                    )
                    .map_err(|_| BundleError::Scan("migration_ordinal"))?,
                    class,
                    new_attempt: item
                        .get("newAttempt")
                        .and_then(serde_json::Value::as_bool)
                        .ok_or(BundleError::Scan("migration_bool"))?,
                    attempt_id: item
                        .get("attemptId")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    reason: match item
                        .get("reason")
                        .and_then(serde_json::Value::as_str)
                        .ok_or(BundleError::Scan("migration_reason"))?
                    {
                        "migration.input_missing" => "migration.input_missing",
                        "migration.source_completed" => "migration.source_completed",
                        "migration.verified_published" => "migration.verified_published",
                        "migration.needs_reconcile" => "migration.needs_reconcile",
                        "migration.resumable" => "migration.resumable",
                        _ => return Err(BundleError::Scan("migration_reason")),
                    },
                });
            }
        }
        Ok(Self {
            schema: 1,
            op_id: string("opId")?,
            queue_kind: string("queueKind")?,
            paused: value
                .get("paused")
                .and_then(serde_json::Value::as_bool)
                .ok_or(BundleError::Scan("migration_bool"))?,
            decisions,
        })
    }

    /// 生成可实际调度的行 ID（仅可续行）。
    #[must_use]
    pub fn resumable_ids(&self) -> Vec<&str> {
        self.decisions
            .iter()
            .filter(|d| d.class == MigrationClass::Resumable)
            .map(|d| d.row_id.as_str())
            .collect()
    }

    /// 是否存在待核对或缺件行（界面需提示用户）。
    #[must_use]
    pub fn has_attention_rows(&self) -> bool {
        self.decisions.iter().any(|d| {
            matches!(
                d.class,
                MigrationClass::NeedsReconcile | MigrationClass::MissingDependency
            )
        })
    }
}

const fn class_str(class: MigrationClass) -> &'static str {
    match class {
        MigrationClass::SourceCompleted => "sourceCompleted",
        MigrationClass::VerifiedPublished => "verifiedPublished",
        MigrationClass::NeedsReconcile => "needsReconcile",
        MigrationClass::Resumable => "resumable",
        MigrationClass::MissingDependency => "missingDependency",
    }
}

fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn row(id: &str, state: &'static str) -> FrozenRow {
        FrozenRow {
            row_id: id.to_string(),
            ordinal: 0,
            state,
            old_attempt: None,
            has_completion_record: false,
            has_matching_artifact: false,
            inputs_available: true,
        }
    }

    #[test]
    fn mixed_batch_classifies_completed_reconcile_and_resumable() {
        let mut completed = row("done", "published");
        completed.has_completion_record = true;
        // 目标机无发布账本也无匹配文件，但档库有完成记录。
        let mut reconcile = row("old-attempt", "pending");
        reconcile.old_attempt = Some("pub-old".to_string());
        let not_started = row("fresh", "notRun");

        let decisions = classify(
            &[completed, reconcile, not_started],
            &MigrationOptions {
                attempt_prefix: "pub-new".to_string(),
                seq_start: 1,
            },
        );
        assert_eq!(decisions[0].class, MigrationClass::SourceCompleted);
        assert!(!decisions[0].new_attempt);
        assert_eq!(decisions[1].class, MigrationClass::NeedsReconcile);
        assert!(!decisions[1].new_attempt);
        assert_eq!(decisions[2].class, MigrationClass::Resumable);
        assert!(decisions[2].new_attempt);
        assert!(decisions[2].attempt_id.contains("pub-new"));
    }

    #[test]
    fn old_attempt_with_matching_artifact_is_completed() {
        let mut row = row("has-artifact", "pending");
        row.old_attempt = Some("pub-x".to_string());
        row.has_matching_artifact = true;
        // 有旧尝试且找到匹配成片：核实发布后归入已完成，不分配新尝试、不重做。
        let d = &classify(
            &[row],
            &MigrationOptions {
                attempt_prefix: "p".into(),
                seq_start: 0,
            },
        )[0];
        assert_eq!(d.class, MigrationClass::VerifiedPublished);
        assert!(!d.new_attempt);
        assert_eq!(d.attempt_id, "");
        assert_eq!(d.reason, "migration.verified_published");
    }

    #[test]
    fn missing_input_only_affects_its_row() {
        let mut missing = row("missing", "pending");
        missing.inputs_available = false;
        let ok = row("ok", "pending");
        let decisions = classify(
            &[missing, ok],
            &MigrationOptions {
                attempt_prefix: "p".into(),
                seq_start: 0,
            },
        );
        assert_eq!(decisions[0].class, MigrationClass::MissingDependency);
        assert_eq!(decisions[1].class, MigrationClass::Resumable);
    }

    #[test]
    fn pause_report_roundtrip_and_resumable_ids() {
        let mut done = row("r1", "published");
        done.has_completion_record = true;
        let rows = vec![done, row("r2", "notRun")];
        let decisions = classify(
            &rows,
            &MigrationOptions {
                attempt_prefix: "pub".into(),
                seq_start: 5,
            },
        );
        let pause = MigrationPause {
            schema: 1,
            op_id: "op".into(),
            queue_kind: "layout".into(),
            paused: true,
            decisions,
        };
        let json = pause.to_json().unwrap();
        assert_eq!(MigrationPause::from_json(&json).unwrap(), pause);
        assert_eq!(pause.resumable_ids(), vec!["r2"]);
        assert!(!pause.has_attention_rows());
    }

    #[test]
    fn attempt_ids_are_unique_monotonic() {
        let rows = vec![
            row("a", "pending"),
            row("b", "pending"),
            row("c", "pending"),
        ];
        let decisions = classify(
            &rows,
            &MigrationOptions {
                attempt_prefix: "pub".into(),
                seq_start: 10,
            },
        );
        let ids: Vec<_> = decisions.iter().map(|d| d.attempt_id.as_str()).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
    }
}
