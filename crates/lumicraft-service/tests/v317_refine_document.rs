//! V3-17/1.1 · 形变段文档地基：schema v22 往返、engine 版本选择、
//! 停用值进内容身份、空段归一与旧档兼容。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::default_trait_access
)]

use lumicraft_core::{
    BrushFootprint, EditDocument, LiquifyKind, LiquifyRestore, Point,
    REFINE_DOCUMENT_SCHEMA_VERSION, REFINE_ENGINE_VERSION, RefineSegment,
};

fn stroke(id: &str, delta: f64) -> LumicraftStrokeAlias {
    let brush = BrushFootprint {
        center: Point::new(8.0, 8.0),
        axis_u: [3.0, 0.0],
        axis_v: [0.0, 3.0],
    };
    LumicraftStrokeAlias {
        id: id.to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(8.0, 8.0), Point::new(12.0, 8.0)],
        deltas: vec![[delta, 0.0]],
        brushes: vec![brush.clone(), brush],
        softness: 0.5,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    }
}

// 用公开别名，避免与旧 warp 的 LiquifyStroke 混淆。
type LumicraftStrokeAlias = lumicraft_core::RefineStroke;

fn refine_doc() -> EditDocument {
    let mut segment = RefineSegment::default();
    segment.liquify.strokes.push(stroke("s1", 1.0));
    EditDocument::default().with_refine(Some(segment))
}

#[test]
fn schema_v22_round_trip() {
    let doc = refine_doc();
    assert_eq!(doc.schema, REFINE_DOCUMENT_SCHEMA_VERSION);
    let json = doc.to_json().unwrap();
    let back = EditDocument::from_json(&json).unwrap();
    assert_eq!(back, doc);
    assert_eq!(back.refine.as_ref().unwrap().liquify.strokes.len(), 1);
}

#[test]
fn engine_version_selected_for_refine() {
    let doc = refine_doc();
    let versions = lumicraft_core::ImageVersions {
        engine: "0.5.0".to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    };
    let tagged = versions.for_document(&doc);
    assert_eq!(tagged.engine, REFINE_ENGINE_VERSION);
    assert!(tagged.is_supported_group());
    assert!(tagged.accepts_document_schema(REFINE_DOCUMENT_SCHEMA_VERSION));
}

#[test]
fn disabled_stroke_changes_content_but_not_effective() {
    let mut a = RefineSegment::default();
    let mut b = RefineSegment::default();
    a.liquify.strokes.push(stroke("s1", 1.0));
    let mut disabled = stroke("s1", 1.0);
    disabled.disabled = true;
    b.liquify.strokes.push(disabled);

    let da = EditDocument::default().with_refine(Some(a));
    let db = EditDocument::default().with_refine(Some(b));
    assert_ne!(da.content_key(), db.content_key());
    assert!(!db.refine.as_ref().unwrap().is_effective());
}

#[test]
fn empty_refine_segment_normalizes_to_missing() {
    let doc = EditDocument::default().with_refine(Some(RefineSegment::default()));
    assert_eq!(doc.schema, lumicraft_core::DOCUMENT_SCHEMA_VERSION);
    assert!(doc.refine.is_none());
}

#[test]
fn stale_restore_reference_rejected() {
    let mut segment = RefineSegment::default();
    segment.liquify.strokes.push(stroke("s1", 1.0));
    segment.liquify.restores.push(LiquifyRestore {
        id: "r1".to_string(),
        targets: vec!["gone".to_string()],
        brush: BrushFootprint {
            center: Point::new(8.0, 8.0),
            axis_u: [3.0, 0.0],
            axis_v: [0.0, 3.0],
        },
        weights: vec![0.5],
        disabled: false,
    });
    let doc = EditDocument::default().with_refine(Some(segment));
    assert!(
        doc.validate((16, 16), lumicraft_core::SourceKind::Ordinary)
            .is_err()
    );
}

#[test]
fn old_document_without_refine_still_valid() {
    let doc = EditDocument::default();
    assert!(doc.refine.is_none());
    let json = doc.to_json().unwrap();
    assert!(!json.contains("refine"));
    let back = EditDocument::from_json(&json).unwrap();
    assert!(back.refine.is_none());
    assert!(
        back.validate((16, 16), lumicraft_core::SourceKind::Ordinary)
            .is_ok()
    );
}
