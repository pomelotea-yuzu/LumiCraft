//! V3-14 · 自动選区范围对象：档库写入／读回／版本派生。
//!
//! 锁定：自动选区覆盖对象按种类存入 `range_object` 表并读回，坏对象 fail closed；
//! 含自动组成区的文档派生到 schema v19 / engine 0.20.0，旧版本组合被拒。
//! 用合成覆盖夹具，无需真机。

#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::cast_possible_truncation,
    reason = "服务集成测试，panic 即取证失败；合成夹具尺寸为小整数"
)]

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AUTO_SELECT_DOCUMENT_SCHEMA_VERSION, AUTO_SELECT_ENGINE_VERSION,
    AutoSelectKind, BlendOp, ComponentGeometry, CoverageRect, EdgeAdjust, ImageVersions,
    MANUAL_MASK_DOCUMENT_SCHEMA_VERSION, ManualMask, ManualMaskSegment, MaskComponent, ParamSet,
    RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
};
use lumicraft_service::archive::{Archive, StoredRangeObject};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v314-auto-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn auto_reference(object_id: &str, kind: AutoSelectKind, samples: usize) -> RangeObjectRef {
    let width = samples as u32;
    RangeObjectRef {
        object_id: object_id.to_string(),
        kind: RangeKind::Auto(kind),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: "aabb".to_string(),
        source_size: (width, 1),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: width,
            y1: 1,
        },
        width,
        height: 1,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: AUTO_REGION_RULE_VERSION,
    }
}

fn stored_auto(object_id: &str, kind: AutoSelectKind, values: Vec<f32>) -> StoredRangeObject {
    let mut reference = auto_reference(object_id, kind, values.len());
    let coverage =
        lumicraft_core::build_range_coverage(&reference, values.len() as u32, 1, values.into())
            .unwrap();
    reference.content_id = coverage.content_id().to_string();
    StoredRangeObject::new(reference, &coverage)
}

#[test]
fn auto_range_object_round_trips_by_kind() {
    let dir = temp_dir("roundtrip");
    let archive = Archive::open(&dir).unwrap();
    let original = stored_auto("auto-hair-1", AutoSelectKind::Hair, vec![0.25, 0.5, 0.75]);
    archive.put_range_object(&original).unwrap();

    let loaded = archive.load_range_object("auto-hair-1").unwrap().unwrap();
    assert_eq!(loaded.reference, original.reference);
    assert_eq!(loaded.reference.kind, RangeKind::Auto(AutoSelectKind::Hair));
    assert_eq!(loaded.reference.kind.as_str(), "auto_hair");
    assert!(loaded.binding().is_ok(), "自动覆盖对象应能绑定求值");
}

#[test]
fn every_auto_kind_parses_from_storage() {
    let kinds = [
        AutoSelectKind::Subject,
        AutoSelectKind::Background,
        AutoSelectKind::Sky,
        AutoSelectKind::Object,
        AutoSelectKind::Depth,
        AutoSelectKind::Person,
        AutoSelectKind::Face,
        AutoSelectKind::Skin,
        AutoSelectKind::Hair,
        AutoSelectKind::Body,
    ];
    for kind in kinds {
        assert_eq!(
            AutoSelectKind::from_storage_kind(kind.storage_kind()),
            Some(kind),
            "{} 往返",
            kind.as_str()
        );
    }
    assert_eq!(AutoSelectKind::from_storage_kind("color"), None);
    assert_eq!(AutoSelectKind::from_storage_kind("auto_unknown"), None);
}

#[test]
fn auto_mask_segment_derives_new_document_schema() {
    let component = MaskComponent {
        id: 2,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Automatic {
            object_id: "auto-face-1".to_string(),
            develop_prefix: "dev".to_string(),
            selection: AutoSelectKind::Face,
            person_id: "person-1".to_string(),
            rule: "face-v1".to_string(),
            rule_version: AUTO_REGION_RULE_VERSION,
        },
    };
    let segment = ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "人物 1 · 面部".to_string(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }]);
    assert!(segment.has_auto_select());
    assert_eq!(
        segment.validate((100, 100), lumicraft_core::SourceKind::Ordinary),
        Ok(())
    );

    let document = lumicraft_core::EditDocument::default().with_manual_masks(Some(segment));
    assert_eq!(document.schema, AUTO_SELECT_DOCUMENT_SCHEMA_VERSION);

    let base = ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: None,
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.to_string(),
    };
    let versions = base.for_document(&document);
    assert_eq!(versions.engine, AUTO_SELECT_ENGINE_VERSION);
    assert!(versions.is_supported_group());
    assert!(versions.accepts_document_schema(AUTO_SELECT_DOCUMENT_SCHEMA_VERSION));
    assert!(!versions.accepts_document_schema(MANUAL_MASK_DOCUMENT_SCHEMA_VERSION));
}

#[test]
fn plain_manual_mask_stays_on_old_document_schema() {
    let component = MaskComponent {
        id: 2,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Linear {
            start: lumicraft_core::GradientEnd { x: 0.0, y: 0.0 },
            end: lumicraft_core::GradientEnd { x: 10.0, y: 0.0 },
        },
    };
    let segment = ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "渐变".to_string(),
        enabled: true,
        components: vec![component],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::new(),
        boundary: None,
        protection: None,
    }]);
    assert!(!segment.has_auto_select());
    let document = lumicraft_core::EditDocument::default().with_manual_masks(Some(segment));
    assert_eq!(document.schema, MANUAL_MASK_DOCUMENT_SCHEMA_VERSION);
}

#[test]
fn malformed_auto_object_length_is_rejected() {
    let dir = temp_dir("bad");
    let archive = Archive::open(&dir).unwrap();
    drop(archive);
    // 写一条声明 2×1 但 BLOB 只有一个样点的记录，读回须 fail closed。
    let conn = rusqlite::Connection::open(Archive::open(&dir).unwrap().db_path()).unwrap();
    conn.execute(
        "INSERT INTO range_object (object_id, kind, schema, source_hex, source_w, source_h, rect,
             width, height, content_id, geometry_interpretation, object_version, samples, created_at)
         VALUES ('auto-bad', 'auto_skin', ?1, 'aabb', 2, 1, '{\"x0\":0,\"y0\":0,\"x1\":2,\"y1\":1}',
             2, 1, 'fake', ?2, ?3, ?4, 0)",
        rusqlite::params![
            RANGE_OBJECT_SCHEMA_VERSION,
            RANGE_GEOMETRY_VERSION,
            AUTO_REGION_RULE_VERSION,
            [0.5_f32].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>(),
        ],
    )
    .unwrap();
    drop(conn);

    let archive = Archive::open(&dir).unwrap();
    let result = archive.load_range_object("auto-bad").unwrap_err();
    assert!(format!("{result:?}").contains("range_object.length"));
}
