//! V3-05/3.1 · RAW + JPEG 自动配对规则（纯逻辑，不读文件、不写状态）。
//!
//! 判据来自 design「怎样认出同一次拍摄」：
//! 1. 同一比较范围（调用方按 `rel_dir` 分好；对应目录由调用方映射到同一相对目录）；
//! 2. 归一化同名主名（大小写、前后空白不敏感）；
//! 3. 恰好一份 RAW 与一份 JPEG；
//! 4. 拍摄时间精确到秒一致，且有相同机身序号或相同 Make/Model 佐证；
//! 5. 多候选、类型不符、证据互相矛盾 → 不自动配，留给用户手动配对。
//!
//! 文件名只缩小范围，绝不单独作为配对依据；不读文件修改时间与遍历顺序。

/// 候选类型。只区分 RAW 与 JPEG 两类，其余不参与自动配对。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairKind {
    Raw,
    Jpeg,
}

/// 一个待配对候选（由调用方从浏览清单与内容探测结果构造）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairCandidate {
    pub photo_id: String,
    /// 归一主名（去扩展名、去大小写/空白差异）。
    pub stem: String,
    /// 相对比较目录；对应目录由调用方映射到同一值。
    pub rel_dir: String,
    pub kind: PairKind,
    /// `DateTimeOriginal` 原始串，精确到秒。
    pub date_time: Option<String>,
    /// 机身标识：优先机身序号，其次 Make+Model 归一化串。
    pub camera: Option<String>,
}

/// 一条建议配对（尚未持久生效，待用户或规则确认）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairSuggestion {
    pub raw_id: String,
    pub jpeg_id: String,
}

/// 归一化主名：去扩展名、转小写、去首尾空白。空主名不参与配对。
#[must_use]
pub fn normalize_stem(name: &str) -> String {
    let base = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    base.trim().to_lowercase()
}

/// 归一化机身/时间串：去首尾空白与内部连续空白，大小写不敏感。
fn normalize_evidence(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// 两份候选的证据是否矛盾。只有两边都有值且不同才算矛盾；单边缺失不阻断
/// （设计允许证据不足时手配，自动配对在证据充分时更可信）。
fn evidence_conflicts(a: &PairCandidate, b: &PairCandidate) -> bool {
    // 拍摄时间：两边都有且不同 → 矛盾。
    if let (Some(ta), Some(tb)) = (&a.date_time, &b.date_time)
        && normalize_evidence(ta) != normalize_evidence(tb)
    {
        return true;
    }
    // 机身：两边都有且不同 → 矛盾。
    if let (Some(ca), Some(cb)) = (&a.camera, &b.camera)
        && normalize_evidence(ca) != normalize_evidence(cb)
    {
        return true;
    }
    false
}

/// 是否具备足以自动配对的佐证：时间精确到秒一致，且机身标识一致。
/// 缺任一项都保守地不自动配（留手配），避免同名不同次拍摄被误合并。
fn has_positive_evidence(a: &PairCandidate, b: &PairCandidate) -> bool {
    let time_ok = matches!((&a.date_time, &b.date_time), (Some(ta), Some(tb))
        if normalize_evidence(ta) == normalize_evidence(tb) && !ta.trim().is_empty());
    let camera_ok = matches!((&a.camera, &b.camera), (Some(ca), Some(cb))
        if normalize_evidence(ca) == normalize_evidence(cb) && !ca.trim().is_empty());
    time_ok && camera_ok
}

/// 从候选集计算自动配对建议。返回的 `suggestions` 只含证据充分且无矛盾的成对项；
/// 其余候选一律不自动配（调用方展示为独立卡片并提供手配入口）。
#[must_use]
pub fn suggest_pairs(candidates: &[PairCandidate]) -> Vec<PairSuggestion> {
    let mut buckets: std::collections::BTreeMap<(String, String), Vec<&PairCandidate>> =
        std::collections::BTreeMap::new();
    for c in candidates {
        if c.stem.is_empty() {
            continue;
        }
        buckets
            .entry((c.rel_dir.clone(), c.stem.clone()))
            .or_default()
            .push(c);
    }
    let mut out = Vec::new();
    for group in buckets.values() {
        // 桶内恰好两条、一 RAW 一 JPEG 才可能配对。
        if group.len() != 2 {
            continue;
        }
        let (a, b) = (group[0], group[1]);
        let (raw, jpeg) = match (a.kind, b.kind) {
            (PairKind::Raw, PairKind::Jpeg) => (a, b),
            (PairKind::Jpeg, PairKind::Raw) => (b, a),
            _ => continue,
        };
        if evidence_conflicts(raw, jpeg) || !has_positive_evidence(raw, jpeg) {
            continue;
        }
        out.push(PairSuggestion {
            raw_id: raw.photo_id.clone(),
            jpeg_id: jpeg.photo_id.clone(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(
        id: &str,
        stem: &str,
        kind: PairKind,
        time: Option<&str>,
        camera: Option<&str>,
    ) -> PairCandidate {
        PairCandidate {
            photo_id: id.into(),
            stem: normalize_stem(stem),
            rel_dir: String::new(),
            kind,
            date_time: time.map(str::to_string),
            camera: camera.map(str::to_string),
        }
    }

    #[test]
    fn normalizes_stem_case_and_extension() {
        assert_eq!(normalize_stem("DSC001.NEF"), "dsc001");
        assert_eq!(normalize_stem("  Dsc002.JpG "), "dsc002");
        assert_eq!(normalize_stem("noext"), "noext");
    }

    #[test]
    fn pairs_when_name_time_and_camera_match() {
        let cs = [
            cand(
                "raw",
                "dsc001",
                PairKind::Raw,
                Some("2026:12:15 10:30:00"),
                Some("NIKON D850 S/N123"),
            ),
            cand(
                "jpg",
                "DSC001",
                PairKind::Jpeg,
                Some("2026:12:15 10:30:00"),
                Some("NIKON D850 S/N123"),
            ),
        ];
        assert_eq!(
            suggest_pairs(&cs),
            vec![PairSuggestion {
                raw_id: "raw".into(),
                jpeg_id: "jpg".into()
            }]
        );
    }

    #[test]
    fn does_not_pair_without_positive_evidence() {
        let cs = [
            cand("raw", "dsc001", PairKind::Raw, None, None),
            cand("jpg", "dsc001", PairKind::Jpeg, None, None),
        ];
        assert_eq!(suggest_pairs(&cs), Vec::new(), "缺拍摄证据不自动配");
    }

    #[test]
    fn conflicting_evidence_blocks_pairing() {
        let cs = [
            cand(
                "raw",
                "dsc001",
                PairKind::Raw,
                Some("2026:12:15 10:30:00"),
                Some("cam-a"),
            ),
            cand(
                "jpg",
                "dsc001",
                PairKind::Jpeg,
                Some("2026:12:15 11:00:00"),
                Some("cam-a"),
            ),
        ];
        assert_eq!(suggest_pairs(&cs), Vec::new(), "时间矛盾不自动配");
        let cs2 = [
            cand(
                "raw",
                "dsc002",
                PairKind::Raw,
                Some("2026:12:15 10:30:00"),
                Some("cam-a"),
            ),
            cand(
                "jpg",
                "dsc002",
                PairKind::Jpeg,
                Some("2026:12:15 10:30:00"),
                Some("cam-b"),
            ),
        ];
        assert_eq!(suggest_pairs(&cs2), Vec::new(), "机身矛盾不自动配");
    }

    #[test]
    fn multiple_candidates_or_same_type_never_pair() {
        let three = [
            cand("r1", "dsc001", PairKind::Raw, Some("t"), Some("c")),
            cand("j1", "dsc001", PairKind::Jpeg, Some("t"), Some("c")),
            cand("j2", "dsc001", PairKind::Jpeg, Some("t"), Some("c")),
        ];
        assert_eq!(suggest_pairs(&three), Vec::new(), "多候选不自动配");
        let same = [
            cand("r1", "dsc003", PairKind::Raw, Some("t"), Some("c")),
            cand("r2", "dsc003", PairKind::Raw, Some("t"), Some("c")),
        ];
        assert_eq!(suggest_pairs(&same), Vec::new(), "同类两份不自动配");
    }

    #[test]
    fn different_relative_directories_never_pair() {
        let mut a = cand("raw", "dsc001", PairKind::Raw, Some("t"), Some("c"));
        a.rel_dir = "A".into();
        let mut b = cand("jpg", "dsc001", PairKind::Jpeg, Some("t"), Some("c"));
        b.rel_dir = "B".into();
        assert_eq!(suggest_pairs(&[a, b]), Vec::new());
    }
}
