#![allow(clippy::unwrap_used)]

use super::{
    ARCHIVE_USER_VERSION, Archive, ArchiveError, DB_FILE_NAME, IncompatibleReason, LOCK_FILE_NAME,
    LegacyDocument, Lookup, NewPhotoSetMember, PhotoSetLayout, SourceBinding, TxBarrier,
};
use lumicraft_core::{
    CropRect, DOCUMENT_SCHEMA_VERSION, Domain, EditDocument, Framing, GradientEnd, ImageVersions,
    LEGACY_DOCUMENT_SCHEMA_VERSION, ParamKey, ParamValue, SourceKind,
};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> std::path::PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "lumicraft-archive-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn versions() -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: Some("1".into()),
        codec_policy: "2".into(),
    }
}

fn legacy_document() -> LegacyDocument {
    LegacyDocument {
        schema: LEGACY_DOCUMENT_SCHEMA_VERSION,
        global: lumicraft_core::ParamSet::new(),
        crop: None,
        gradient: None,
    }
}

/// 直接写一行"旧构建当年的写法"：`save` 只接受当前组合，旧档只能按原始行构造。
fn insert_row(
    archive: &Archive,
    bind: &SourceBinding,
    revision: i64,
    schema: u32,
    versions: &ImageVersions,
    document: &str,
) {
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    conn.execute(
        "INSERT INTO photo_edit (source_path, source_sha256, revision, document_schema,
                                 image_versions, document, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
        rusqlite::params![
            bind.path_bytes(),
            bind.sha256,
            revision,
            i64::from(schema),
            serde_json::to_string(versions).unwrap(),
            document
        ],
    )
    .unwrap();
}

fn insert_legacy(
    archive: &Archive,
    bind: &SourceBinding,
    revision: i64,
    document: &LegacyDocument,
    versions: &ImageVersions,
) {
    insert_row(
        archive,
        bind,
        revision,
        LEGACY_DOCUMENT_SCHEMA_VERSION,
        versions,
        &document.to_json().unwrap(),
    );
}

fn row_document(data_dir: &std::path::Path, sha: &str) -> String {
    let conn = rusqlite::Connection::open(data_dir.join(DB_FILE_NAME)).unwrap();
    conn.query_row(
        "SELECT document FROM photo_edit WHERE source_sha256 = ?1",
        [sha],
        |row| row.get(0),
    )
    .unwrap()
}

fn binding(path: &str, sha: &str) -> SourceBinding {
    SourceBinding::new(std::path::PathBuf::from(path), sha.to_string())
}

fn document(ev: f32, crop: Option<CropRect>) -> EditDocument {
    let mut doc = EditDocument::baseline();
    doc.global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(ev),
            SourceKind::Raw,
        )
        .unwrap();
    doc.crop = crop;
    doc
}

#[test]
fn open_creates_schema_v1_and_is_idempotent() {
    let d = dir("init");
    {
        let a = Archive::open(&d).unwrap();
        assert_eq!(a.db_path().file_name().unwrap(), DB_FILE_NAME);
        assert_eq!(a.record_count().unwrap(), 0);
        let conn = rusqlite::Connection::open(a.db_path()).unwrap();
        let v: i32 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, ARCHIVE_USER_VERSION);
    }
    // 二次打开（同进程重开）不重复建表、不丢数据
    let b = document(
        1.5,
        Some(CropRect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        }),
    );
    let bind = binding("/tmp/one.NEF", &"a".repeat(64));
    {
        let a = Archive::open(&d).unwrap();
        a.save(&bind, 3, &b, &versions()).unwrap();
    }
    let a = Archive::open(&d).unwrap();
    let Lookup::Matched(record) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap() else {
        panic!("重开必须命中同一条记录")
    };
    assert_eq!(record.revision, 3);
    assert_eq!(record.document, b);
    assert_eq!(record.document_schema, DOCUMENT_SCHEMA_VERSION);
    assert!(d.join(LOCK_FILE_NAME).exists(), "锁文件不得被删除");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn identity_matching_distinguishes_clean_replaced_and_matched() {
    let d = dir("identity");
    let a = Archive::open(&d).unwrap();
    let original = binding("/tmp/two.NEF", &"b".repeat(64));
    assert_eq!(
        a.lookup(&original, SourceKind::Raw, (1000, 1000)).unwrap(),
        Lookup::Clean
    );
    a.save(&original, 1, &document(2.0, None), &versions())
        .unwrap();
    assert!(matches!(
        a.lookup(&original, SourceKind::Raw, (1000, 1000)).unwrap(),
        Lookup::Matched(_)
    ));
    // 同路径换了内容：必须报"原片已变化"，且拿不到旧文档
    let replaced = binding("/tmp/two.NEF", &"c".repeat(64));
    assert_eq!(
        a.lookup(&replaced, SourceKind::Raw, (1000, 1000)).unwrap(),
        Lookup::SourceChanged { other_revisions: 1 }
    );
    assert_eq!(a.stored_revision(&replaced).unwrap(), None);
    // 旧记录仍在，条数没变（W04）
    assert_eq!(a.record_count().unwrap(), 1);
    // 同尺寸同时间戳不管用：判定只看摘要
    let same_size = binding("/tmp/two.NEF", &"d".repeat(64));
    assert!(matches!(
        a.lookup(&same_size, SourceKind::Raw, (1000, 1000)).unwrap(),
        Lookup::SourceChanged { .. }
    ));
    // 原字节回到原位置：重新精确命中
    assert!(matches!(
        a.lookup(&original, SourceKind::Raw, (1000, 1000)).unwrap(),
        Lookup::Matched(_)
    ));
    std::fs::remove_dir_all(&d).ok();
}

fn test_patch() -> crate::patch::AdjustmentPatch {
    crate::patch::AdjustmentPatch {
        format_version: crate::patch::PATCH_FORMAT_VERSION,
        entries: [(
            "tone.contrast".to_string(),
            crate::patch::PatchValue::Set(ParamValue::F32(0.4)),
        )]
        .into(),
        local_lut: None,
        film: None,
        light_color: None,
        portrait: None,
        creative_style: None,
    }
}

#[test]
fn preset_migration_keeps_photo_rows_and_is_idempotent() {
    let d = dir("preset-migrate");
    let bind = binding("/tmp/lumicraft-preset-migrate.raw", "aabbccdd");
    {
        let a = Archive::open(&d).unwrap();
        a.save(&bind, 3, &document(0.7, None), &versions()).unwrap();
        assert_eq!(a.record_count().unwrap(), 1);
    }
    // 退回 C04 的 v1 形态：删预设表、把版本号调回去。
    {
        let conn = rusqlite::Connection::open(d.join(DB_FILE_NAME)).unwrap();
        conn.execute_batch("DROP TABLE preset;").unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
    }
    {
        let a = Archive::open(&d).unwrap();
        assert_eq!(a.record_count().unwrap(), 1);
        assert!(matches!(
            a.lookup(&bind, SourceKind::Raw, (100, 100)),
            Ok(Lookup::Matched(_))
        ));
        let created = a.create_preset("  晴天  ", &test_patch()).unwrap();
        assert_eq!(created.name, "晴天");
        assert_eq!(a.preset_count().unwrap(), 1);
    }
    // 二次打开不重复迁移，记录与预设都在。
    let a = Archive::open(&d).unwrap();
    assert_eq!(a.record_count().unwrap(), 1);
    assert_eq!(a.preset_count().unwrap(), 1);
    let entries = a.list_presets().unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].usable);
}

#[test]
fn preset_directory_isolates_bad_rows_and_refuses_duplicate_names() {
    let d = dir("preset-bad");
    let a = Archive::open(&d).unwrap();
    let patch = test_patch();
    let good = a.create_preset("晴天", &patch).unwrap();
    assert_eq!(
        a.create_preset(" 晴天 ", &patch).unwrap_err(),
        ArchiveError::PresetDuplicate
    );
    assert!(matches!(
        a.create_preset("   ", &patch),
        Err(ArchiveError::PresetName)
    ));
    assert!(matches!(
        a.create_preset("bad\nname", &patch),
        Err(ArchiveError::PresetName)
    ));
    // 坏行与未知版本直接落在表里，模拟外部改库／旧构建残留。
    {
        let conn = a.connection().unwrap();
        for (name, format, text) in [
            (
                "坏JSON",
                i64::from(crate::patch::PATCH_FORMAT_VERSION),
                "{not-json",
            ),
            ("未来版本", 99, r#"{"format_version":99,"entries":{}}"#),
        ] {
            conn.execute(
                "INSERT INTO preset (name, patch_format, patch, created_at)
                 VALUES (?1, ?2, ?3, 0)",
                rusqlite::params![name, format, text],
            )
            .unwrap();
        }
    }
    let entries = a.list_presets().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].id, good.id);
    assert!(entries[0].usable);
    assert!(!entries[1].usable);
    assert_eq!(entries[1].reason, Some("service.preset.corrupt"));
    assert!(!entries[2].usable);
    assert_eq!(entries[2].reason, Some("service.preset.version"));
    assert_eq!(a.load_preset(&good.id).unwrap().patch, patch);
    assert_eq!(
        a.load_preset(&entries[1].id).unwrap_err(),
        ArchiveError::PresetCorrupt
    );
    assert_eq!(
        a.load_preset("not-a-number").unwrap_err(),
        ArchiveError::PresetCorrupt
    );
    // 坏预设不封照片存档，也不影响正常项。
    assert!(!a.is_sealed());
    assert_eq!(a.record_count().unwrap(), 0);
    assert_eq!(a.preset_count().unwrap(), 3);
}

#[test]
fn stale_and_zero_revisions_are_never_reported_as_saved() {
    let d = dir("stale");
    let a = Archive::open(&d).unwrap();
    let bind = binding("/tmp/three.NEF", &"e".repeat(64));
    // 基线修订 0 不写库
    assert_eq!(
        a.save(&bind, 0, &EditDocument::baseline(), &versions()),
        Err(ArchiveError::Rejected)
    );
    assert_eq!(a.record_count().unwrap(), 0);
    a.save(&bind, 5, &document(1.0, None), &versions()).unwrap();
    // 同修订重放（迟到回执／重试）不算成功，也不改内容
    assert_eq!(
        a.save(&bind, 5, &document(4.0, None), &versions()),
        Err(ArchiveError::Rejected)
    );
    assert_eq!(
        a.save(&bind, 4, &document(4.0, None), &versions()),
        Err(ArchiveError::Rejected)
    );
    let Lookup::Matched(record) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap() else {
        panic!()
    };
    assert_eq!(record.revision, 5);
    assert_eq!(
        record
            .document
            .global
            .f32(&ParamKey::new(Domain::Exposure, "ev")),
        1.0,
        "过期写不得覆盖已保存内容"
    );
    // 严格更新才生效
    a.save(&bind, 6, &document(4.0, None), &versions()).unwrap();
    assert_eq!(a.stored_revision(&bind).unwrap(), Some(6));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn corrupt_unknown_schema_and_versions_are_preserved_not_overwritten() {
    let d = dir("corrupt");
    let bind = binding("/tmp/bad.NEF", &"f".repeat(64));
    let other = binding("/tmp/future.NEF", &"1".repeat(64));
    let third = binding("/tmp/shift.NEF", &"2".repeat(64));
    let mut moved = versions();
    moved.engine = "999.0.0".into();
    {
        let a = Archive::open(&d).unwrap();
        a.save(&bind, 2, &document(1.0, None), &versions()).unwrap();
        a.save(&other, 1, &document(1.0, None), &versions())
            .unwrap();
        insert_row(
            &a,
            &third,
            1,
            DOCUMENT_SCHEMA_VERSION,
            &moved,
            &document(1.0, None).to_json().unwrap(),
        );
        let conn = rusqlite::Connection::open(a.db_path()).unwrap();
        conn.execute(
            "UPDATE photo_edit SET document = '{\"schema\":1,' WHERE source_sha256 = ?1",
            [&bind.sha256],
        )
        .unwrap();
        conn.execute(
            "UPDATE photo_edit SET document_schema = 99, document = '{\"schema\":99}' \
              WHERE source_sha256 = ?1",
            [&other.sha256],
        )
        .unwrap();
    }
    // 每个场景各自开一次档：封档是实例级决定，不能互相污染
    {
        let a = Archive::open(&d).unwrap();
        assert_eq!(
            a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::Incompatible(IncompatibleReason::CorruptDocument)
        );
        assert_eq!(
            a.save(&bind, 3, &document(2.0, None), &versions()),
            Err(ArchiveError::Sealed),
            "坏记录不得被默认文档替换或重存"
        );
    }
    {
        let a = Archive::open(&d).unwrap();
        assert_eq!(
            a.lookup(&other, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::Incompatible(IncompatibleReason::DocumentSchema)
        );
        assert_eq!(
            a.save(&other, 4, &document(2.0, None), &versions()),
            Err(ArchiveError::Sealed)
        );
    }
    {
        let a = Archive::open(&d).unwrap();
        assert_eq!(
            a.lookup(&third, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::Incompatible(IncompatibleReason::ImageVersions)
        );
    }
    let a = Archive::open(&d).unwrap();
    assert_eq!(a.record_count().unwrap(), 3, "三条记录一条都没被覆盖或删除");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn write_failure_is_reported_and_retry_after_clearing_succeeds() {
    let d = dir("fault");
    let a = Archive::open(&d).unwrap();
    let bind = binding("/tmp/fail.NEF", &"3".repeat(64));
    a.save(&bind, 1, &document(1.0, None), &versions()).unwrap();
    a.inject_write_failure(true).unwrap();
    let err = a
        .save(&bind, 2, &document(2.0, None), &versions())
        .unwrap_err();
    assert!(
        matches!(err, ArchiveError::Write(_) | ArchiveError::Rejected),
        "注入写失败必须报错: {err:?}"
    );
    assert_eq!(
        a.stored_revision(&bind).unwrap(),
        Some(1),
        "失败不得推进修订"
    );
    a.inject_write_failure(false).unwrap();
    a.save(&bind, 2, &document(2.0, None), &versions()).unwrap();
    assert_eq!(a.stored_revision(&bind).unwrap(), Some(2));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn second_holder_of_same_directory_is_refused_without_touching_db() {
    let d = dir("lock");
    let first = Archive::open(&d).unwrap();
    let bind = binding("/tmp/locked.NEF", &"4".repeat(64));
    let before = first.record_count().unwrap();
    // 同进程第二个可写工作区也必须被拒：锁是进程级文件描述符级别的
    let second = Archive::open(&d);
    assert_eq!(second.err(), Some(ArchiveError::Busy));
    assert_eq!(first.record_count().unwrap(), before);
    // 释放后可以再开（模拟强杀后重新打开）
    drop(first);
    let reopened = Archive::open(&d).unwrap();
    assert_eq!(reopened.record_count().unwrap(), before);
    reopened
        .save(&bind, 1, &document(1.0, None), &versions())
        .unwrap();
    drop(reopened);
    // 另一个目录不受影响
    let other = dir("lock-other");
    let independent = Archive::open(&other).unwrap();
    assert_eq!(independent.record_count().unwrap(), 0);
    std::fs::remove_dir_all(&d).ok();
    std::fs::remove_dir_all(&other).ok();
}

#[test]
fn barrier_writes_inside_transaction_and_survives_killed_commit() {
    // 单元侧只能验屏障本身：跨进程强杀见 tests/archive_crash.rs
    let d = dir("barrier");
    let release = TxBarrier::at(&d);
    assert!(!release.is_inside_transaction());
    let signals = d.clone();
    let waiter = std::thread::spawn(move || {
        let a = Archive::with_barrier(&signals, Some(TxBarrier::at(&signals))).unwrap();
        a.save(
            &binding("/tmp/kill.NEF", &"5".repeat(64)),
            9,
            &document(3.0, None),
            &versions(),
        )
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !release.is_inside_transaction() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(release.is_inside_transaction(), "必须进入已写未提交窗口");
    release.release().unwrap();
    waiter.join().unwrap().unwrap();
    assert!(release.is_committed());
    drop(Archive::open(&d).unwrap());
    let check = Archive::open(&d).unwrap();
    assert_eq!(
        check.stored_revision(&binding("/tmp/kill.NEF", &"5".repeat(64))),
        Ok(Some(9))
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
#[allow(clippy::too_many_lines, reason = "三类选区的逐字节往返断言")]
fn gradient_and_crop_survive_the_round_trip_bit_for_bit() {
    let d = dir("typed");
    let a = Archive::open(&d).unwrap();
    let bind = binding("/tmp/grad.NEF", &"6".repeat(64));
    // 末位敏感的负值：0xBE99999A = -0.300000012，比 -0.3 更能暴露序列化丢位
    let doc = EditDocument {
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        schema: DOCUMENT_SCHEMA_VERSION,
        global: {
            let mut set = lumicraft_core::ParamSet::new();
            set.insert(
                &ParamKey::new(Domain::Color, "temperature"),
                ParamValue::F32(f32::from_bits(0xBE_99_99_9A)),
                SourceKind::Raw,
            )
            .unwrap();
            set
        },
        crop: Some(CropRect {
            x: 546,
            y: 556,
            width: 100,
            height: 80,
        }),
        local_regions: vec![
            lumicraft_core::LocalRegion::linear(
                1,
                GradientEnd { x: 0.0, y: 0.0 },
                GradientEnd { x: 199.5, y: 99.25 },
                -2.75,
            ),
            lumicraft_core::LocalRegion {
                id: 7,
                enabled: false,
                geometry: lumicraft_core::RegionGeometry::Radial {
                    center: GradientEnd { x: 50.0, y: 40.0 },
                    radius_x: 30.0,
                    radius_y: 20.0,
                    feather: 0.35,
                },
                params: {
                    let mut params = lumicraft_core::ParamSet::new();
                    params
                        .insert(
                            &ParamKey::new(Domain::Tone, "highlights"),
                            ParamValue::F32(-0.6),
                            SourceKind::Raw,
                        )
                        .unwrap();
                    params
                },
            },
            lumicraft_core::LocalRegion {
                id: 9,
                enabled: true,
                geometry: lumicraft_core::RegionGeometry::Brush {
                    strokes: vec![lumicraft_core::BrushStroke {
                        erase: false,
                        radius: 12.5,
                        feather: 0.5,
                        paths: vec![
                            vec![
                                GradientEnd { x: 1.0, y: 2.0 },
                                GradientEnd { x: 40.0, y: 60.0 },
                            ],
                            vec![GradientEnd { x: 90.0, y: 10.0 }],
                        ],
                    }],
                },
                params: {
                    let mut params = lumicraft_core::ParamSet::new();
                    params
                        .insert(
                            &ParamKey::new(Domain::Tone, "shadows"),
                            ParamValue::F32(0.9),
                            SourceKind::Raw,
                        )
                        .unwrap();
                    params
                },
            },
        ],
        // v2 的三个新切片也必须逐字节往返：曲线是控制点、颜色混合是整数刻度
        framing: lumicraft_core::Framing {
            quarter_turns: 3,
            angle_tenths: -125,
        },
        curves: lumicraft_core::Curves {
            rgb: Some(lumicraft_core::ToneCurve {
                interpolation: lumicraft_core::CurveInterpolation::default(),
                points: vec![
                    lumicraft_core::CurvePoint { x: 0, y: 64 },
                    lumicraft_core::CurvePoint { x: 2048, y: 2600 },
                    lumicraft_core::CurvePoint {
                        x: lumicraft_core::CURVE_TICKS,
                        y: 4096,
                    },
                ],
            }),
            ..lumicraft_core::Curves::default()
        },
        color_mix: {
            let mut mix = lumicraft_core::ColorMix::default();
            mix.set(
                lumicraft_core::HueBand::Blue,
                lumicraft_core::BandAdjust {
                    hue_shift: -7,
                    saturation: 33,
                    lightness: -11,
                },
            );
            mix
        },

        repair_spots: Vec::new(),
        local_lut: None,
        lut_stack: None,

        skin: None,
        warp: None,
        makeup: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        input_profile: None,
    };
    let key = doc.content_key();
    a.save(&bind, 1, &doc, &versions()).unwrap();
    let Lookup::Matched(loaded) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap() else {
        panic!()
    };
    assert_eq!(loaded.document.content_key(), key, "末位精度不得丢失");
    assert_eq!(loaded.document.local_regions, doc.local_regions);
    assert_eq!(loaded.document.crop, doc.crop);
    assert_eq!(loaded.document.framing, doc.framing);
    assert_eq!(loaded.document.curves, doc.curves);
    assert_eq!(loaded.document.color_mix, doc.color_mix);
    std::fs::remove_dir_all(&d).ok();
}

fn legacy_policy_versions(ordinary: bool) -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::LEGACY_ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: if ordinary { None } else { Some("1".into()) },
        codec_policy: "2".into(),
    }
}

#[test]
fn legacy_group_accepts_old_keys_and_refuses_new_key_or_ordinary_wb() {
    let d = dir("legacy-policy");
    let legacy = legacy_policy_versions(false);
    let legacy_ordinary = legacy_policy_versions(true);
    let raw_ok = binding("/tmp/legacy-ok.NEF", &"a1".repeat(32));
    let ordinary_zero = binding("/tmp/legacy-zero.NEF", &"a2".repeat(32));
    let ordinary_wb = binding("/tmp/legacy-wb.NEF", &"a3".repeat(32));
    let new_key = binding("/tmp/legacy-newkey.NEF", &"a4".repeat(32));

    let mut raw_doc = legacy_document();
    raw_doc
        .global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(0.5),
            SourceKind::Raw,
        )
        .unwrap();
    let mut zero = legacy_document();
    zero.global
        .insert(
            &ParamKey::new(Domain::Color, "temperature"),
            ParamValue::F32(0.0),
            SourceKind::Ordinary,
        )
        .unwrap();
    let mut wb = legacy_document();
    wb.global
        .insert(
            &ParamKey::new(Domain::Color, "temperature"),
            ParamValue::F32(0.2),
            SourceKind::Ordinary,
        )
        .unwrap();
    let mut new_key_doc = legacy_document();
    new_key_doc
        .global
        .insert(
            &ParamKey::new(Domain::Tone, "brightness"),
            ParamValue::F32(0.0),
            SourceKind::Raw,
        )
        .unwrap();
    {
        let a = Archive::open(&d).unwrap();
        insert_legacy(&a, &raw_ok, 1, &raw_doc, &legacy);
        insert_legacy(&a, &ordinary_zero, 1, &zero, &legacy_ordinary);
        insert_legacy(&a, &ordinary_wb, 1, &wb, &legacy_ordinary);
        insert_legacy(&a, &new_key, 1, &new_key_doc, &legacy);
    }
    let check = |bind: &SourceBinding, kind| {
        let a = Archive::open(&d).unwrap();
        a.lookup(bind, kind, (100, 50)).unwrap()
    };
    // 合法 v1：读回的是当前文档，盘上那条仍是 schema 1
    let Lookup::Matched(restored) = check(&raw_ok, SourceKind::Raw) else {
        panic!("合法 C04 旧档必须可读")
    };
    assert_eq!(restored.document_schema, LEGACY_DOCUMENT_SCHEMA_VERSION);
    assert_eq!(restored.document.schema, DOCUMENT_SCHEMA_VERSION);
    assert_eq!(restored.document.framing, Framing::NEUTRAL);
    assert!(matches!(
        check(&ordinary_zero, SourceKind::Ordinary),
        Lookup::Matched(_)
    ));
    assert_eq!(
        check(&ordinary_wb, SourceKind::Ordinary),
        Lookup::Incompatible(IncompatibleReason::LegacyWhiteBalance)
    );
    // 旧标签夹带零值新 key：必须拒绝，不能因为"值是 0"就放过
    assert_eq!(
        check(&new_key, SourceKind::Raw),
        Lookup::Incompatible(IncompatibleReason::LegacyKey)
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn legacy_geometry_codec_and_new_group_are_classified() {
    let d = dir("legacy-classify");
    let legacy = legacy_policy_versions(false);
    let bad_codec = ImageVersions {
        codec_policy: "1".into(),
        ..legacy.clone()
    };
    let bad_geometry = binding("/tmp/legacy-geo.NEF", &"a5".repeat(32));
    let codec_one = binding("/tmp/legacy-codec.NEF", &"a6".repeat(32));
    let current_doc = binding("/tmp/new-group.NEF", &"a7".repeat(32));
    let mut bad_geo = legacy_document();
    bad_geo.crop = Some(CropRect {
        x: 90,
        y: 0,
        width: 20,
        height: 10,
    });
    let mut modern = EditDocument::baseline();
    modern
        .global
        .insert(
            &ParamKey::new(Domain::Tone, "contrast"),
            ParamValue::F32(0.3),
            SourceKind::Raw,
        )
        .unwrap();
    {
        let a = Archive::open(&d).unwrap();
        insert_legacy(&a, &bad_geometry, 1, &bad_geo, &legacy);
        insert_legacy(&a, &codec_one, 1, &legacy_document(), &bad_codec);
        a.save(&current_doc, 1, &modern, &versions()).unwrap();
    }
    let check = |bind: &SourceBinding| {
        let a = Archive::open(&d).unwrap();
        a.lookup(bind, SourceKind::Raw, (100, 50)).unwrap()
    };
    assert_eq!(
        check(&bad_geometry),
        Lookup::Incompatible(IncompatibleReason::Geometry)
    );
    assert_eq!(
        check(&codec_one),
        Lookup::Incompatible(IncompatibleReason::ImageVersions)
    );
    assert!(matches!(check(&current_doc), Lookup::Matched(_)));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "一次取证覆盖迁移与三类拒绝；拆开要重复造四条坏档"
)]
fn previous_schema_migrates_on_read_and_version_mixes_are_refused() {
    let d = dir("schema-mix");
    let previous = ImageVersions {
        engine: lumicraft_core::PREVIOUS_ENGINE_VERSION.into(),
        ..legacy_policy_versions(false)
    };
    let c05 = ImageVersions {
        engine: lumicraft_core::C05_ENGINE_VERSION.into(),
        ..legacy_policy_versions(false)
    };
    let current = versions();
    let old = binding("/tmp/c05.NEF", &"b1".repeat(32));
    let old_with_new_engine = binding("/tmp/mix-old.NEF", &"b2".repeat(32));
    let new_with_old_engine = binding("/tmp/mix-new.NEF", &"b3".repeat(32));
    let shifted = binding("/tmp/schema-shift.NEF", &"b4".repeat(32));

    let mut v1 = legacy_document();
    v1.global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(1.25),
            SourceKind::Raw,
        )
        .unwrap();
    v1.crop = Some(CropRect {
        x: 10,
        y: 5,
        width: 40,
        height: 20,
    });
    let current_doc = document(0.5, None);
    {
        let a = Archive::open(&d).unwrap();
        insert_legacy(&a, &old, 4, &v1, &c05);
        insert_legacy(&a, &old_with_new_engine, 1, &v1, &current);
        insert_row(
            &a,
            &new_with_old_engine,
            1,
            DOCUMENT_SCHEMA_VERSION,
            &previous,
            &current_doc.to_json().unwrap(),
        );
        insert_legacy(&a, &shifted, 1, &v1, &c05);
        let conn = rusqlite::Connection::open(a.db_path()).unwrap();
        // 只改行、不改 JSON：两边 schema 不一致
        conn.execute(
            "UPDATE photo_edit SET document_schema = 2 WHERE source_sha256 = ?1",
            [&shifted.sha256],
        )
        .unwrap();
    }
    let before = row_document(&d, &old.sha256);
    let mixed_before = row_document(&d, &old_with_new_engine.sha256);

    // 合法 C05 旧档：读回当前文档，构图与中性切片就位，旧框原样
    {
        let a = Archive::open(&d).unwrap();
        let Lookup::Matched(record) = a.lookup(&old, SourceKind::Raw, (100, 50)).unwrap() else {
            panic!("合法 C05 旧档必须可读")
        };
        assert_eq!(record.revision, 4);
        assert_eq!(record.document_schema, LEGACY_DOCUMENT_SCHEMA_VERSION);
        assert_eq!(record.document.schema, DOCUMENT_SCHEMA_VERSION);
        assert_eq!(record.document.framing, Framing::NEUTRAL);
        assert!(record.document.curves.is_neutral());
        assert!(record.document.color_mix.is_neutral());
        assert_eq!(record.document.crop, v1.crop, "旧框原样保留");
        assert_eq!(
            record
                .document
                .global
                .f32(&ParamKey::new(Domain::Exposure, "ev")),
            1.25
        );
    }
    assert_eq!(row_document(&d, &old.sha256), before, "读档不得改写原行");

    // 旧文档配新引擎、新文档配旧引擎：都拒绝，不做"照着新语义猜"
    for bind in [&old_with_new_engine, &new_with_old_engine] {
        let a = Archive::open(&d).unwrap();
        assert_eq!(
            a.lookup(bind, SourceKind::Raw, (100, 50)).unwrap(),
            Lookup::Incompatible(IncompatibleReason::VersionCombination)
        );
    }
    // 行 schema 与 JSON schema 被单独改过
    {
        let a = Archive::open(&d).unwrap();
        assert_eq!(
            a.lookup(&shifted, SourceKind::Raw, (100, 50)).unwrap(),
            Lookup::Incompatible(IncompatibleReason::SchemaMismatch)
        );
    }
    // 封档后连重试也不能覆盖：保存被拒，行内容保持
    {
        let a = Archive::open(&d).unwrap();
        assert!(
            a.is_sealed() || {
                let _ = a
                    .lookup(&old_with_new_engine, SourceKind::Raw, (100, 50))
                    .unwrap();
                true
            }
        );
        assert_eq!(
            a.save(&old_with_new_engine, 5, &document(1.0, None), &current),
            Err(ArchiveError::Sealed)
        );
    }
    assert_eq!(
        row_document(&d, &old_with_new_engine.sha256),
        mixed_before,
        "坏档即使在重试后也不得改写"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn current_documents_are_geometry_checked_on_read() {
    let d = dir("current-geometry");
    let no_crop = binding("/tmp/angle-nocrop.NEF", &"c1".repeat(32));
    let outside = binding("/tmp/angle-outside.NEF", &"c2".repeat(32));
    let mut angled = EditDocument::baseline();
    angled.framing = Framing {
        quarter_turns: 0,
        angle_tenths: 300,
    };
    let mut cropped = angled.clone();
    cropped.crop = Some(CropRect {
        x: 0,
        y: 0,
        width: 10,
        height: 10,
    });
    {
        let a = Archive::open(&d).unwrap();
        insert_row(
            &a,
            &no_crop,
            1,
            DOCUMENT_SCHEMA_VERSION,
            &versions(),
            &angled.to_json().unwrap(),
        );
        insert_row(
            &a,
            &outside,
            1,
            DOCUMENT_SCHEMA_VERSION,
            &versions(),
            &cropped.to_json().unwrap(),
        );
    }
    // 非零细转缺框、框伸进 G 没有像素的角落：读档即拒，不"重画成默认值"
    for bind in [&no_crop, &outside] {
        let a = Archive::open(&d).unwrap();
        assert_eq!(
            a.lookup(bind, SourceKind::Raw, (100, 50)).unwrap(),
            Lookup::Incompatible(IncompatibleReason::Geometry)
        );
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn warp_confirmation_resolves_geometry_and_rejects_wrong_binding() {
    use lumicraft_core::{
        WARP_DOCUMENT_SCHEMA_VERSION, WARP_ENGINE_VERSION, WarpAnchor, WarpFeature, WarpObject,
    };

    use super::{StoredWarpObject, WarpExpectedRef};

    let d = dir("warp-confirm");
    let bind = binding("/photos/warp.png", "abcdef0123456789");
    // 确认对象带一个锚点；控制值故意非零，验证存档会被清成中性本体。
    let mut geometry = WarpObject::neutral();
    geometry.anchors.push(WarpAnchor {
        feature: WarpFeature::WaistWidth,
        center: lumicraft_core::Point::new(50.0, 40.0),
        axis: [1.0, 0.0],
        inner: 10.0,
        outer: 20.0,
        weight: 1.0,
    });
    geometry.controls[WarpFeature::WaistWidth.index()] = 55.0;
    let stored = StoredWarpObject::new(
        "warp-obj-1",
        &geometry,
        "abcdef0123456789",
        "develop-key-1",
        (100, 80),
        "person-1",
        "person-content-1",
    );
    assert!(
        stored.object.controls.iter().all(|v| *v == 0.0),
        "confirmation object must hold neutral values"
    );

    let doc = EditDocument::baseline().with_warp(Some(lumicraft_core::WarpSlot {
        object_id: "warp-obj-1".into(),
        interpretation: stored.object.interpretation,
        person_object_id: "person-1".into(),
        enabled: true,
        controls: [0.0; lumicraft_core::WARP_FEATURE_COUNT],
        strokes: Vec::new(),
    }));
    assert_eq!(doc.schema, WARP_DOCUMENT_SCHEMA_VERSION);
    let mut vers = versions();
    vers.engine = WARP_ENGINE_VERSION.into();

    {
        let a = Archive::open(&d).unwrap();
        a.save_warp_confirmation(&bind, None, None, 1, &doc, &vers, &stored)
            .unwrap();
    }
    let expected = WarpExpectedRef {
        object_id: "warp-obj-1".into(),
        interpretation: stored.object.interpretation,
        source_hex: "abcdef0123456789".into(),
        develop_key: "develop-key-1".into(),
        person_object_id: "person-1".into(),
        person_content_id: "person-content-1".into(),
    };
    {
        let a = Archive::open(&d).unwrap();
        let loaded = a.resolve_warp_binding("warp-obj-1", &expected).unwrap();
        assert_eq!(loaded, stored, "cold read must return the exact object");
        // 期望引用不符（改了显影键）必须拒绝，对象不自证。
        let mut wrong = expected.clone();
        wrong.develop_key = "develop-key-2".into();
        assert!(a.resolve_warp_binding("warp-obj-1", &wrong).is_err());
        // 重复确认同一对象主键必须失败，不覆盖。
        assert!(
            a.save_warp_confirmation(&bind, None, Some(1), 2, &doc, &vers, &stored)
                .is_err()
        );
    }
    std::fs::remove_dir_all(&d).ok();
}

/// V4-09/3.2：v16 旧档迁移到 v17 时补齐组图预览模式与成员取景列；旧行取缺省分页/居中，
/// 既有字段与修订保留，新字段写入后重开可回读。
#[test]
fn v409_v16_to_v17_adds_set_preview_fields_and_preserves_rows() {
    let d = dir("set-preview-migrate");
    {
        let _fresh = Archive::open(&d).unwrap();
    }
    {
        let conn = rusqlite::Connection::open(d.join(DB_FILE_NAME)).unwrap();
        conn.execute_batch(
            "DROP TABLE photo_set_member;
             DROP TABLE photo_set;
             CREATE TABLE photo_set (
                 set_id TEXT PRIMARY KEY,
                 display_name TEXT NOT NULL,
                 revision INTEGER NOT NULL DEFAULT 1,
                 per_page INTEGER NOT NULL DEFAULT 9,
                 aspect_mode TEXT NOT NULL DEFAULT 'original',
                 target_ratio TEXT NOT NULL DEFAULT '1:1',
                 last_member_id TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE photo_set_member (
                 set_id TEXT NOT NULL,
                 member_id TEXT NOT NULL,
                 ordinal INTEGER NOT NULL,
                 path_bytes BLOB NOT NULL,
                 expected_sha256 TEXT,
                 display_name TEXT NOT NULL,
                 variant_id TEXT NOT NULL DEFAULT '',
                 rel_path BLOB,
                 PRIMARY KEY (set_id, member_id)
             );
             INSERT INTO photo_set
                 (set_id, display_name, revision, per_page, aspect_mode, target_ratio,
                  last_member_id, created_at, updated_at)
             VALUES ('set-old', '旧组', 3, 9, 'original', '1:1', NULL, 100, 100);
             INSERT INTO photo_set_member
                 (set_id, member_id, ordinal, path_bytes, expected_sha256, display_name,
                  variant_id, rel_path)
             VALUES ('set-old', 'm1', 0, X'2f746d702f612e706e67', 'sha-a', 'a.png', '', NULL);
             PRAGMA user_version = 16;",
        )
        .unwrap();
    }
    {
        let archive = Archive::open(&d).unwrap();
        let loaded = archive.load_photo_set("set-old").unwrap().unwrap();
        assert_eq!(loaded.revision, 3);
        assert_eq!(loaded.display_name, "旧组");
        assert_eq!(loaded.layout.preview_mode, "pages", "旧组缺省既有分页");
        assert!(loaded.members[0].preview_center.is_none(), "旧成员缺省居中");
        assert_eq!(loaded.members[0].expected_sha256.as_deref(), Some("sha-a"));
        let next = archive
            .rewrite_photo_set(
                "set-old",
                3,
                "新组",
                &PhotoSetLayout {
                    per_page: 9,
                    aspect_mode: "original".into(),
                    target_ratio: "1:1".into(),
                    preview_mode: "small_square".into(),
                },
                Some("m1"),
                &[NewPhotoSetMember {
                    member_id: "m1".into(),
                    path: std::path::PathBuf::from("/tmp/a.png"),
                    expected_sha256: Some("sha-a".into()),
                    display_name: "a.png".into(),
                    variant_id: "v1".into(),
                    rel_path: None,
                    preview_center: Some((0.25, 0.75)),
                }],
            )
            .unwrap();
        assert_eq!(next, 4);
    }
    {
        let archive = Archive::open(&d).unwrap();
        let loaded = archive.load_photo_set("set-old").unwrap().unwrap();
        assert_eq!(loaded.revision, 4);
        assert_eq!(loaded.display_name, "新组");
        assert_eq!(loaded.layout.preview_mode, "small_square");
        assert_eq!(loaded.members[0].preview_center, Some((0.25, 0.75)));
        assert_eq!(loaded.members[0].variant_id, "v1");
        assert_eq!(loaded.last_member_id.as_deref(), Some("m1"));
    }
    std::fs::remove_dir_all(&d).ok();
}

/// V3-05/3.2：v11 旧档打开时自动建配对表到 v12，既有编辑记录保留，二次打开幂等。
#[test]
fn v305_v11_to_v12_migration_creates_pair_tables_and_keeps_records() {
    let d = dir("pair-migrate");
    let bind = binding("/tmp/lumicraft-pair-migrate.raw", "aabb1122");
    {
        let a = Archive::open(&d).unwrap();
        a.save(&bind, 3, &document(0.7, None), &versions()).unwrap();
        assert_eq!(a.record_count().unwrap(), 1);
    }
    // 退回 v11：删配对表、版本调回 11。
    {
        let conn = rusqlite::Connection::open(d.join(DB_FILE_NAME)).unwrap();
        conn.execute_batch("DROP TABLE IF EXISTS pair_group; DROP TABLE IF EXISTS pair_exclusion;")
            .unwrap();
        conn.pragma_update(None, "user_version", 11).unwrap();
    }
    {
        let a = Archive::open(&d).unwrap();
        let conn = a.connection().unwrap();
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, ARCHIVE_USER_VERSION, "旧档应迁移到当前版本");
        for table in [
            "pair_group",
            "pair_exclusion",
            "photo_mark",
            "mark_undo",
            "photo_set",
            "photo_set_member",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "迁移后应有 {table} 表");
        }
        drop(conn);
        assert_eq!(a.record_count().unwrap(), 1, "既有编辑记录保留");
    }
    // 二次打开幂等
    let a = Archive::open(&d).unwrap();
    assert_eq!(a.record_count().unwrap(), 1);
}

#[test]
fn v3_07_frame_extras_with_raw_develop_survives_round_trip() {
    use lumicraft_core::frame_extras::{BlankPolicy, FrameExtras};
    let d = dir("v37-frame-extras");
    let a = Archive::open(&d).unwrap();
    let bind = binding("/tmp/v37.NEF", &"b1".repeat(32));
    let mut doc = EditDocument::default();
    doc.frame_extras = Some(FrameExtras {
        flip_h: true,
        perspective_p_milli: 120,
        perspective_q_milli: -80,
        aspect_milli: 1250,
        zoom_milli: 1150,
        offset_x_milli: 150,
        offset_y_milli: -90,
        blank: BlankPolicy::KeepBlank,
        ..FrameExtras::default()
    });
    doc.crop = Some(CropRect {
        x: 10,
        y: 5,
        width: 80,
        height: 40,
    });
    doc.schema = doc.effective_schema();
    // 存档标签由文档派生：带构图扩展段应写 v15 标签。
    let stored_versions = versions().for_document(&doc);
    assert_eq!(
        stored_versions.engine,
        lumicraft_core::FRAME_EXTRAS_ENGINE_VERSION
    );
    let key = doc.content_key();
    a.save(&bind, 1, &doc, &stored_versions).unwrap();
    let Lookup::Matched(loaded) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap() else {
        panic!()
    };
    assert_eq!(loaded.document.frame_extras, doc.frame_extras);
    assert_eq!(loaded.document.crop, doc.crop);
    assert_eq!(loaded.document.content_key(), key, "扩展段不得丢位");
    assert_eq!(
        loaded.document_schema,
        lumicraft_core::FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
#[allow(
    clippy::field_reassign_with_default,
    reason = "分段构造夹具便于逐项设置参数"
)]
fn v3_20_creative_style_survives_round_trip() {
    use lumicraft_core::{
        ColorGrade, CreativeStyleSegment, Duotone, EffectStack, FadeEffect, GradientMap,
        STYLE_TICKS, StyleComponent, StyleRange, StyleStop,
    };
    let d = dir("v320-creative-style");
    let a = Archive::open(&d).unwrap();
    let bind = binding("/tmp/v320.NEF", &"c3".repeat(32));
    let mut doc = EditDocument::default();
    let mut style = CreativeStyleSegment::default();
    style.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: StyleComponent {
                enabled: true,
                strength_percent: 65,
            },
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [10, 20, 60],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [240, 120, 40],
                },
            ],
        }),
        duotone: Some(Duotone {
            component: StyleComponent {
                enabled: false,
                strength_percent: 30,
            },
            range: StyleRange::whole_image(),
            shadow: [20, 40, 90],
            highlight: [230, 200, 150],
            balance: 480,
            transition: 620,
        }),
        ..ColorGrade::default()
    });
    style.effects = Some(EffectStack {
        fade: Some(FadeEffect {
            component: StyleComponent {
                enabled: true,
                strength_percent: 40,
            },
            range: StyleRange::whole_image(),
        }),
        ..EffectStack::default()
    });
    doc.creative_style = Some(style);
    doc.schema = doc.effective_schema();
    let stored_versions = versions().for_document(&doc);
    assert_eq!(
        stored_versions.engine,
        lumicraft_core::CREATIVE_STYLE_ENGINE_VERSION
    );
    assert!(
        stored_versions.accepts_document_schema(doc.schema),
        "schema={} engine={}",
        doc.schema,
        stored_versions.engine
    );
    let key = doc.content_key();
    a.save(&bind, 1, &doc, &stored_versions).unwrap();
    let lookup_result = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap();
    let Lookup::Matched(loaded) = lookup_result else {
        panic!("lookup failed: {lookup_result:?}")
    };
    assert_eq!(loaded.document.creative_style, doc.creative_style);
    assert_eq!(loaded.document.content_key(), key, "创意风格段不得丢位");
    assert_eq!(
        loaded.document_schema,
        lumicraft_core::CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn raw_develop_document_schema_roundtrips_through_archive() {
    use lumicraft_core::{
        LensCorrectionState, RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION, RawDevelopSegment,
        WhiteBalanceBasis,
    };
    let d = dir("rawdev");
    let a = Archive::open(&d).unwrap();
    let bind = binding("/tmp/rawdev.NEF", &"4".repeat(64));
    let mut doc = EditDocument::baseline();
    doc.raw_develop = Some(RawDevelopSegment::baseline_for(
        "com.nikon.raw-image|8",
        WhiteBalanceBasis::Estimated,
        7121.0,
        11.0,
        true,
        0,
        50,
        100,
        LensCorrectionState::Unknown,
    ));
    doc.schema = RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION;
    let json = doc.to_json().unwrap();
    assert!(json.contains("\"schema\":14"), "{json}");
    let mut doc_versions = versions();
    doc_versions.engine = lumicraft_core::RAW_DEVELOP_ENGINE_VERSION.into();
    insert_row(
        &a,
        &bind,
        1,
        RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION,
        &doc_versions,
        &json,
    );
    match a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap() {
        Lookup::Matched(record) => {
            assert_eq!(record.document_schema, RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION);
            let segment = record.document.raw_develop.expect("RAW 显影段应随档重开");
            assert_eq!(segment.baseline.decoder_id, "com.nikon.raw-image|8");
            assert_eq!(segment.baseline.lens_state, LensCorrectionState::Unknown);
            assert!(segment.baseline.highlight_recovery);
            assert_eq!(segment.baseline.color_denoise, 50);
        }
        other => panic!("RAW 显影段文档应可重开，实际 {other:?}"),
    }
    std::fs::remove_dir_all(&d).ok();
}
