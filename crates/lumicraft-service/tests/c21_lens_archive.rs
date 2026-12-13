//! C21-02/04 · 镜头虚化方案 v13 与确认深度对象的存档闭环。
//! 覆盖：typed 段保存→冷开读回、对象原子落库与摘要核对、坏段拒绝、
//! 合法旁路保留设置、schema/版本白名单。模型与画质准入由 T01 记录，不在此重跑。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "测试数据构造的有界字节填充"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    CoverageRect, DEPTH_OBJECT_VERSION, DepthObjectRef, EditDocument, ImageVersions,
    LENS_DOCUMENT_SCHEMA_VERSION, LENS_ENGINE_VERSION, LENS_OPERATOR_VERSION, LensBlurSlot,
};
use lumicraft_service::archive::{Archive, Lookup, SourceBinding, StoredDepthObject};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lumicraft-c21-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn versions() -> ImageVersions {
    ImageVersions {
        engine: LENS_ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: Some("1".into()),
        codec_policy: "2".into(),
    }
}

fn binding(path: &Path, sha_hex: String) -> SourceBinding {
    SourceBinding::new(path.to_path_buf(), sha_hex)
}

fn lens_doc(slot: LensBlurSlot) -> EditDocument {
    EditDocument::baseline().with_lens_blur(Some(slot))
}

fn effective_slot() -> LensBlurSlot {
    LensBlurSlot {
        object_id: "depth-1".into(),
        interpretation: LENS_OPERATOR_VERSION,
        focus_x: 0.55,
        focus_y: 0.66,
        focus_depth: 0.3586,
        enabled: true,
        strength_percent: 65,
        ..LensBlurSlot::initial()
    }
}

fn depth_object(object_id: &str) -> StoredDepthObject {
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: 8,
        y1: 6,
    };
    let raster: Vec<u8> = (0..(8usize * 6 * 3)).map(|i| (i % 251) as u8).collect();
    let content_hex = lumicraft_core::digest_bytes(&raster);
    let reference = DepthObjectRef {
        object_id: object_id.into(),
        version: DEPTH_OBJECT_VERSION,
        interpretation: LENS_OPERATOR_VERSION,
        model_signature: "dadiv2s.f16.r1".into(),
        source_hex: "aa".into(),
        develop_key: "bb".into(),
        source_width: 100,
        source_height: 100,
        rect,
        content_hex,
    };
    StoredDepthObject::new(reference, raster.into()).unwrap()
}

#[test]
fn lens_v13_and_depth_object_survive_cold_open() {
    let d = dir("roundtrip");
    let bind = binding(&d.join("photo.NEF"), "6".repeat(64));
    let slot = effective_slot();
    let doc = lens_doc(slot.clone());
    assert_eq!(doc.schema, LENS_DOCUMENT_SCHEMA_VERSION);

    {
        let a = Archive::open(&d).unwrap();
        let obj = depth_object("depth-1");
        let saved = a
            .save_lens_confirmation(&bind, None, None, 1, &doc, &versions(), &obj)
            .unwrap();
        assert!(saved.revision > 0);
    }
    // 冷开：新 Archive 实例，从磁盘读回文档与深度对象。
    {
        let a = Archive::open(&d).unwrap();
        let Lookup::Matched(record) = a
            .lookup(&bind, lumicraft_core::SourceKind::Raw, (100, 100))
            .unwrap()
        else {
            panic!("expected matched record after cold open");
        };
        let back = record
            .document
            .lens_blur
            .as_ref()
            .expect("lens slot survived");
        assert_eq!(back.object_id, "depth-1");
        assert!((back.focus_depth - 0.3586).abs() < 1e-5);
        assert_eq!(back.strength_percent, 65);
        assert!(back.is_effective());

        let obj = a
            .load_depth_object("depth-1")
            .unwrap()
            .expect("depth object survived");
        assert_eq!(obj.raster.len(), 8 * 6 * 3);
        assert_eq!(obj.reference.object_id, "depth-1");
        assert_eq!(obj.reference.interpretation, LENS_OPERATOR_VERSION);
        // 与方案期望引用核对成功。
        let expected = back.expected_ref("aa", "bb");
        assert!(obj.binding(&expected).is_ok());
    }
}

#[test]
fn legal_bypass_preserves_settings_without_object() {
    let d = dir("bypass");
    let bind = binding(&d.join("photo.NEF"), "7".repeat(64));
    let mut slot = effective_slot();
    slot.enabled = false; // 合法停用，保留焦点/强度/引用
    let doc = lens_doc(slot.clone());
    assert_eq!(doc.schema, LENS_DOCUMENT_SCHEMA_VERSION);

    let a = Archive::open(&d).unwrap();
    // 不需要深度对象即可保存合法停用段。
    a.save_lens_confirmation(
        &bind,
        None,
        None,
        1,
        &doc,
        &versions(),
        &depth_object("unused"),
    )
    .unwrap();
    let Lookup::Matched(record) = a
        .lookup(&bind, lumicraft_core::SourceKind::Raw, (100, 100))
        .unwrap()
    else {
        panic!("matched");
    };
    let back = record.document.lens_blur.as_ref().unwrap();
    assert!(!back.enabled);
    assert!(back.is_legal_bypass());
    assert_eq!(back.strength_percent, 65);
    assert!((back.focus_x - 0.55).abs() < 1e-5);
}

#[test]
fn unknown_segment_version_is_rejected_before_bypass() {
    let d = dir("badversion");
    let bind = binding(&d.join("photo.NEF"), "8".repeat(64));
    let mut slot = effective_slot();
    slot.enabled = false; // 即使全关，坏版本也必须拒绝
    slot.version = 99;
    let bad = EditDocument::baseline().with_lens_blur(Some(slot));
    // 坏段不会被 normalized 归一掉，但 schema 仍未标记 v13（with 里 schema 从 effective 派生）。
    let a = Archive::open(&d).unwrap();
    let err = a
        .save_lens_confirmation(
            &bind,
            None,
            None,
            1,
            &bad,
            &versions(),
            &depth_object("unused"),
        )
        .unwrap_err();
    // 版本组不接受 + 段校验失败，均在写库前拒绝。
    assert!(format!("{err:?}").contains("version") || format!("{err:?}").contains("Write"));
}

#[test]
fn corrupt_depth_blob_is_rejected_on_load() {
    let d = dir("corrupt");
    let bind = binding(&d.join("photo.NEF"), "9".repeat(64));
    let slot = effective_slot();
    let doc = lens_doc(slot);
    let obj = depth_object("depth-bad");
    {
        let a = Archive::open(&d).unwrap();
        a.save_lens_confirmation(&bind, None, None, 1, &doc, &versions(), &obj)
            .unwrap();
    }
    // 直接篡改 BLOB，模拟损坏：冷开读取必须明确拒绝，不退化成平面深度。
    {
        let conn = rusqlite::Connection::open(Archive::open(&d).unwrap().db_path()).unwrap();
        conn.execute(
            "UPDATE depth_object SET raster = zeroblob(6) WHERE object_id = 'depth-bad'",
            [],
        )
        .unwrap();
    }
    let a = Archive::open(&d).unwrap();
    assert!(a.load_depth_object("depth-bad").is_err());
}

#[test]
fn first_lens_save_initializes_current_variant_pointer() {
    // C23 T03：无档照片首次经镜头确认建立默认方案后，photo_source 的当前方案
    // 指针必须指向该方案；否则整组批导清单会把该照片判为 archive.variant_missing。
    let d = dir("c23-pointer");
    let bind = binding(&d.join("photo.jpg"), "a".repeat(64));
    let a = Archive::open(&d).unwrap();
    let saved = a
        .save_lens_confirmation(
            &bind,
            None,
            None,
            1,
            &lens_doc(effective_slot()),
            &versions(),
            &depth_object("depth-pointer"),
        )
        .unwrap();
    let conn = rusqlite::Connection::open(a.db_path()).unwrap();
    let pointer: String = conn
        .query_row(
            "SELECT current_variant_id FROM photo_source WHERE source_sha256 = ?1",
            ["a".repeat(64)],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!pointer.is_empty(), "current_variant_id 必须初始化");
    let variant: String = conn
        .query_row(
            "SELECT variant_id FROM photo_edit WHERE source_sha256 = ?1 AND revision = ?2",
            rusqlite::params!["a".repeat(64), saved.revision as i64],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pointer, variant);
}
