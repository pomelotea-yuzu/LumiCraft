//! V4-20 任务2 定向验证：题签从核验过的照片绑定读取实际 EXIF，接入共用场景与字形排版。
//!
//! 覆盖：横竖图与 JPEG；重开作品（原工作区未打开）；确认缺标签与占位策略；读取失败
//! 可通过手动覆盖或隐藏解决；同一来源框多个题签；缺字与缺字体提示；只有题签取字的
//! 隐藏框在文本冻结后无需再次读取；成片整幅回读。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::doc_markdown
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbImage};
use lumicraft_core::{
    CaptionEdit, CaptionField, CaptionFieldValue, CaptionMissingPolicy, ExifFieldKind,
    FrameTransform, ParamValue,
};
use lumicraft_service::{EditorService, OpenSource, RowState, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-capx-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 假 Core Text 装配器：装配返回固定布局记录（Helvetica），光栅返回固定 8×4 全白覆盖率。
fn fake_glyphs(dir: &Path, missing_glyphs: u32) -> PathBuf {
    let path = dir.join(format!("fake-glyphs-{missing_glyphs}.sh"));
    let script = format!(
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{{\"text\":\"caption\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":{missing_glyphs},\"lines\":[{{\"glyphs\":[{{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}}]}}]}}'\nfi\n"
    );
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

struct TiffEntry {
    tag: u16,
    typ: u16,
    count: u32,
    payload: Vec<u8>,
}

/// 构造最小小端 EXIF TIFF：IFD0 带 Make/Model（可选 DateTimeOriginal/LensModel），
/// ExifIFD 带快门/光圈/ISO/焦距。
fn exif_tiff(with_lens_and_date: bool) -> Vec<u8> {
    let ascii = |tag: u16, text: &[u8]| TiffEntry {
        tag,
        typ: 2,
        count: u32::try_from(text.len()).unwrap(),
        payload: text.to_vec(),
    };
    let rational = |tag: u16, num: u32, den: u32| {
        let mut payload = Vec::new();
        payload.extend_from_slice(&num.to_le_bytes());
        payload.extend_from_slice(&den.to_le_bytes());
        TiffEntry {
            tag,
            typ: 5,
            count: 1,
            payload,
        }
    };
    let short = |tag: u16, value: u16| {
        let mut payload = vec![0u8; 4];
        payload[..2].copy_from_slice(&value.to_le_bytes());
        TiffEntry {
            tag,
            typ: 3,
            count: 1,
            payload,
        }
    };
    let mut exif_entries = vec![
        rational(0x829A, 1, 250),
        rational(0x829D, 28, 10),
        short(0x8827, 400),
        rational(0x920A, 35, 1),
    ];
    exif_entries.sort_by_key(|e| e.tag);
    let mut ifd0_entries = vec![ascii(0x010F, b"LumiCam\0"), ascii(0x0110, b"X1\0")];
    if with_lens_and_date {
        ifd0_entries.push(ascii(0x9003, b"2026:12:31 10:00:00\0"));
        ifd0_entries.push(ascii(0xA434, b"35mm F1.4\0"));
    }
    ifd0_entries.sort_by_key(|e| e.tag);

    let ifd0_count = ifd0_entries.len() + 1; // + ExifIFD 指针
    let ifd0_size = 2 + 12 * ifd0_count + 4;
    let exif_off = 8 + ifd0_size;
    let exif_size = 2 + 12 * exif_entries.len() + 4;
    let mut heap = Vec::new();
    let heap_at = |payload: &[u8], heap: &mut Vec<u8>| -> u32 {
        let offset = u32::try_from(exif_off + exif_size + heap.len()).unwrap();
        heap.extend_from_slice(payload);
        offset
    };
    let mut ifd0_offsets = std::collections::BTreeMap::new();
    for entry in &ifd0_entries {
        if entry.payload.len() > 4 {
            ifd0_offsets.insert(entry.tag, heap_at(&entry.payload, &mut heap));
        }
    }
    let mut exif_offsets = std::collections::BTreeMap::new();
    for entry in &exif_entries {
        if entry.payload.len() > 4 {
            exif_offsets.insert(entry.tag, heap_at(&entry.payload, &mut heap));
        }
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&u16::try_from(ifd0_count).unwrap().to_le_bytes());
    let mut exif_pointer_written = false;
    for entry in &ifd0_entries {
        if !exif_pointer_written && entry.tag > 0x8769 {
            out.extend_from_slice(&0x8769u16.to_le_bytes());
            out.extend_from_slice(&4u16.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&u32::try_from(exif_off).unwrap().to_le_bytes());
            exif_pointer_written = true;
        }
        out.extend_from_slice(&entry.tag.to_le_bytes());
        out.extend_from_slice(&entry.typ.to_le_bytes());
        out.extend_from_slice(&entry.count.to_le_bytes());
        if let Some(offset) = ifd0_offsets.get(&entry.tag) {
            out.extend_from_slice(&offset.to_le_bytes());
        } else {
            let mut inline = [0u8; 4];
            inline[..entry.payload.len()].copy_from_slice(&entry.payload);
            out.extend_from_slice(&inline);
        }
    }
    if !exif_pointer_written {
        out.extend_from_slice(&0x8769u16.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&u32::try_from(exif_off).unwrap().to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&u16::try_from(exif_entries.len()).unwrap().to_le_bytes());
    for entry in &exif_entries {
        out.extend_from_slice(&entry.tag.to_le_bytes());
        out.extend_from_slice(&entry.typ.to_le_bytes());
        out.extend_from_slice(&entry.count.to_le_bytes());
        if let Some(offset) = exif_offsets.get(&entry.tag) {
            out.extend_from_slice(&offset.to_le_bytes());
        } else {
            let mut inline = [0u8; 4];
            inline[..entry.payload.len()].copy_from_slice(&entry.payload);
            out.extend_from_slice(&inline);
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&heap);
    out
}

/// 生成带 EXIF APP1 的 JPEG（可指定横竖与是否带镜头/日期标签）。
fn exif_jpeg(width: u32, height: u32, with_lens_and_date: bool) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            u8::try_from((x * 5) % 251).unwrap_or(0),
            u8::try_from((y * 7) % 251).unwrap_or(0),
            120,
        ])
    }));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Jpeg).unwrap();
    let jpeg = cursor.into_inner();
    let tiff = exif_tiff(with_lens_and_date);
    let mut app1 = Vec::new();
    app1.extend_from_slice(&[0xFF, 0xE1]);
    let length = u16::try_from(2 + 6 + tiff.len()).unwrap();
    app1.extend_from_slice(&length.to_be_bytes());
    app1.extend_from_slice(b"Exif\0\0");
    app1.extend_from_slice(&tiff);
    let mut out = Vec::with_capacity(jpeg.len() + app1.len());
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&app1);
    out.extend_from_slice(&jpeg[2..]);
    out
}

struct Seeded {
    root: PathBuf,
    service: EditorService,
    asset_id: String,
    frame_id: u64,
    source: PathBuf,
    binding: lumicraft_core::PhotoBinding,
}

fn seed(tag: &str, width: u32, height: u32, with_lens_and_date: bool) -> Seeded {
    let root = temp_dir(tag);
    let group = root.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let source = group.join("photo.jpg");
    std::fs::write(&source, exif_jpeg(width, height, with_lens_and_date)).unwrap();
    let workspace = root.join("data").join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
        .open_group_with_source(std::slice::from_ref(&source), OpenSource::Files)
        .unwrap();
    service
        .set_param("exposure.ev", ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }));
    service.set_coretext_binary(Some(fake_glyphs(&root, 0)));
    let binding = service.layout_freeze_current_source().unwrap();
    let created = service.layout_create_blank(320, 240, "题签成片").unwrap();
    let (rev2, frame_id) = service
        .layout_add_empty_frame(&created.asset_id, created.revision, "题签成片")
        .unwrap();
    let rev3 = service
        .layout_replace_binding(
            &created.asset_id,
            rev2,
            frame_id,
            Some(binding.clone()),
            "题签成片",
        )
        .unwrap();
    assert_eq!(rev3, rev2 + 1);
    Seeded {
        root,
        service,
        asset_id: created.asset_id,
        frame_id,
        source,
        binding,
    }
}

fn field(kind: ExifFieldKind, format: &str, value: CaptionFieldValue) -> CaptionField {
    CaptionField {
        kind,
        format: format.to_string(),
        value,
    }
}

#[test]
fn caption_reads_actual_exif_from_binding_and_exports_whole() {
    // 竖图 JPEG（48×64）带完整 EXIF。
    let seeded = seed("exif", 48, 64, true);
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let (rev_cap, caption_id) = seeded
        .service
        .layout_add_caption(
            &seeded.asset_id,
            opened.revision,
            seeded.frame_id,
            FrameTransform {
                x: 10,
                y: 190,
                width: 200,
                height: 30,
                ..FrameTransform::default()
            },
            "题签成片",
        )
        .unwrap();
    assert_eq!(rev_cap, opened.revision + 1);

    // 默认字段（机身/焦距/光圈/快门/感光度）从真实 EXIF 读出。
    let resolved = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_id, 1)
        .unwrap();
    assert_eq!(resolved.scope.target_kind, "work");
    assert_eq!(resolved.scope.target_id, seeded.asset_id);
    assert_eq!(resolved.scope.revision, rev_cap);
    assert_eq!(resolved.scope.caption_node_id, caption_id);
    assert_eq!(resolved.scope.source_frame_id, seeded.frame_id);
    assert_eq!(resolved.scope.content_id, seeded.binding.content_id);
    assert_eq!(resolved.scope.variant_id, seeded.binding.variant_id);
    assert_eq!(resolved.scope.binding_revision, seeded.binding.revision);
    assert_eq!(resolved.scope.request_generation, 1);
    assert_eq!(resolved.source_state, "verified");
    assert!(resolved.can_accept);
    assert_eq!(
        resolved.line,
        "LumiCam X1 · 35.0mm · f2.8 · 1/250s · ISO 400"
    );
    let glyphs = resolved.glyphs.as_ref().expect("有字形信息");
    assert_eq!(glyphs.requested_font, "system");
    assert!(!glyphs.font_missing, "系统字体不判缺");
    assert_eq!(glyphs.missing_glyphs, 0);
    assert_eq!(glyphs.fonts_used, vec!["Helvetica".to_string()]);

    // 增删改字段：格式、手动覆盖、隐藏；同一来源框读到的镜头与日期。
    let fields = vec![
        field(ExifFieldKind::Camera, "机身 {v}", CaptionFieldValue::Auto),
        field(ExifFieldKind::Lens, "", CaptionFieldValue::Auto),
        field(ExifFieldKind::FocalLength, "{v}", CaptionFieldValue::Auto),
        field(ExifFieldKind::Aperture, "", CaptionFieldValue::Hidden),
        field(ExifFieldKind::Shutter, "", CaptionFieldValue::Auto),
        field(
            ExifFieldKind::Iso,
            "",
            CaptionFieldValue::Manual("ISO 400 手".to_string()),
        ),
        field(ExifFieldKind::Date, "", CaptionFieldValue::Auto),
    ];
    let rev_edit = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            rev_cap,
            caption_id,
            &CaptionEdit {
                fields: Some(fields),
                font_size: Some(18),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let resolved = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_id, 2)
        .unwrap();
    assert_eq!(resolved.scope.revision, rev_edit);
    assert_eq!(
        resolved.line,
        "机身 LumiCam X1 · 35mm F1.4 · 35.0mm · 1/250s · ISO 400 手 · 2026:12:31 10:00:00",
        "隐藏项不留多余分隔符，手动覆盖与格式生效"
    );
    assert_eq!(resolved.fields.len(), 7);
    assert_eq!(
        resolved.fields[3].status,
        lumicraft_service::FrozenFieldStatus::Hidden
    );
    assert_eq!(resolved.fields[5].text.as_deref(), Some("ISO 400 手"));

    // 重开作品（全新服务实例、原工作区未打开）仍能从绑定读 EXIF。
    drop(seeded.service);
    let workspace = seeded.root.join("data").join("workspace");
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.set_coretext_binary(Some(fake_glyphs(&seeded.root, 0)));
    let reopened_resolve = reopened
        .layout_caption_resolve(&seeded.asset_id, caption_id, 3)
        .unwrap();
    assert_eq!(reopened_resolve.source_state, "verified");
    assert_eq!(reopened_resolve.line, resolved.line);

    // 整幅出片：预检包含题签字形引用，冻结保存题签文本与目标尺度覆盖，回读成片有题签像素。
    let out_dir = seeded.root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let plan = reopened
        .layout_export_plan(&seeded.asset_id, &out_dir, 320, "png", "题签成片")
        .unwrap();
    assert_eq!((plan.width, plan.height), (320, 240));
    assert!(
        plan.glyph_refs
            .iter()
            .any(|r| r.starts_with(&format!("glyph:{caption_id}:"))),
        "预检字形引用含题签: {:?}",
        plan.glyph_refs
    );
    let ticket = reopened
        .layout_export_freeze(&seeded.asset_id, &out_dir, 320, "png", "题签成片")
        .unwrap();
    let frozen_text = ticket
        .scene
        .caption_texts
        .iter()
        .find(|entry| entry.node_id == caption_id)
        .expect("冻结题签文本");
    assert_eq!(frozen_text.lines, vec![resolved.line.clone()]);
    let frozen_glyph = ticket
        .scene
        .caption_glyphs
        .iter()
        .find(|entry| entry.node_id == caption_id)
        .expect("冻结题签字形");
    assert_eq!(frozen_glyph.missing_glyphs, 0);
    assert_eq!(frozen_glyph.fonts, vec!["Helvetica".to_string()]);
    assert_eq!((frozen_glyph.width, frozen_glyph.height), (8, 4));
    assert_ne!(frozen_glyph.coverage_base64, "");
    assert!(
        ticket.scene.object_refs.contains(&frozen_glyph.glyph_ref),
        "题签字形引用在冻结对象内"
    );
    let run = reopened.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        run.rows[0].state,
        RowState::Published,
        "原因: {:?}",
        run.rows[0].reason
    );
    let bytes = std::fs::read(out_dir.join(&run.rows[0].file_name)).unwrap();
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (320, 240));
    // 题签框 (10,190)-(210,220)：假装配器 8×4 全白覆盖率按框拉伸成不透明白色。
    let pixel = image.get_pixel(40, 200);
    assert_eq!(pixel.0[3], 255, "题签区域不透明");
    assert_eq!(pixel.0[0], 255, "题签字色按样式着色");
    // 画框与题签之间的透明背景保持透明。
    assert_eq!(image.get_pixel(300, 10).0[3], 0);
    // 画布/检查预览与整幅出片共用同一题签场景装配。
    let preview = reopened
        .layout_inspect_frame(&seeded.asset_id, None, 320)
        .unwrap();
    let preview_image = image::load_from_memory(&preview).unwrap().to_rgba8();
    let preview_pixel = preview_image.get_pixel(40, 200);
    assert_eq!(preview_pixel.0[3], 255, "画布预览含题签像素");
    assert_eq!(preview_pixel.0[0], 255);
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn confirmed_missing_placeholder_manual_override_and_multiple_captions() {
    // 横图 JPEG 无镜头/日期标签，有四个拍摄参数。
    let seeded = seed("partial", 64, 48, false);
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let (rev_a, caption_a) = seeded
        .service
        .layout_add_caption(
            &seeded.asset_id,
            opened.revision,
            seeded.frame_id,
            FrameTransform::default(),
            "题签成片",
        )
        .unwrap();
    let _ = rev_a;
    // 同一来源框第二个题签。
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let (_, caption_b) = seeded
        .service
        .layout_add_caption(
            &seeded.asset_id,
            opened.revision,
            seeded.frame_id,
            FrameTransform::default(),
            "题签成片",
        )
        .unwrap();
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let caption_a_fields = vec![
        field(ExifFieldKind::Camera, "", CaptionFieldValue::Auto),
        field(ExifFieldKind::Lens, "", CaptionFieldValue::Auto),
        field(ExifFieldKind::Date, "", CaptionFieldValue::Auto),
    ];
    let caption_b_fields = vec![
        field(ExifFieldKind::Camera, "B:{v}", CaptionFieldValue::Auto),
        field(
            ExifFieldKind::Iso,
            "",
            CaptionFieldValue::Manual(String::new()),
        ),
    ];
    let rev2 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            opened.revision,
            caption_a,
            &CaptionEdit {
                fields: Some(caption_a_fields),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let rev3 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            rev2,
            caption_b,
            &CaptionEdit {
                fields: Some(caption_b_fields),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    assert_eq!(rev3, rev2 + 1);

    // 确认缺标签：默认省略，相邻分隔符不留多余。
    let resolved_a = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_a, 1)
        .unwrap();
    assert!(resolved_a.can_accept);
    assert_eq!(
        resolved_a.fields[0].status,
        lumicraft_service::FrozenFieldStatus::Verified
    );
    assert_eq!(
        resolved_a.fields[1].status,
        lumicraft_service::FrozenFieldStatus::ConfirmedMissing
    );
    assert_eq!(resolved_a.fields[1].text, None);
    assert_eq!(
        resolved_a.fields[2].status,
        lumicraft_service::FrozenFieldStatus::ConfirmedMissing
    );
    assert_eq!(resolved_a.line, "LumiCam X1", "缺失字段不留分隔符");

    // 缺失时占位文字。
    let rev4 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            rev3,
            caption_a,
            &CaptionEdit {
                missing: Some(CaptionMissingPolicy::Placeholder("—".to_string())),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let resolved_a = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_a, 2)
        .unwrap();
    assert_eq!(resolved_a.scope.revision, rev4);
    assert_eq!(resolved_a.line, "LumiCam X1 · — · —");

    // 同一来源框第二个题签：格式与空手动值，独立解析。
    let resolved_b = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_b, 1)
        .unwrap();
    assert_eq!(resolved_b.scope.caption_node_id, caption_b);
    assert_eq!(
        resolved_b.fields[1].status,
        lumicraft_service::FrozenFieldStatus::Manual
    );
    assert_eq!(
        resolved_b.fields[1].text.as_deref(),
        Some(""),
        "手动留空有效"
    );
    assert_eq!(resolved_b.line, "B:LumiCam X1", "空手动值不占位");
    let glyphs = resolved_b.glyphs.as_ref().unwrap();
    assert!(!glyphs.font_missing);

    // 缺字体提示：请求不存在的字体族，报告实际回退字体。
    let rev5 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            rev4,
            caption_b,
            &CaptionEdit {
                font_family: Some("LumiNoSuchFont".to_string()),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let resolved_b = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_b, 3)
        .unwrap();
    assert_eq!(resolved_b.scope.revision, rev5);
    let glyphs = resolved_b.glyphs.as_ref().unwrap();
    assert!(glyphs.font_missing, "请求字体不可用应有提示");
    assert_eq!(glyphs.primary_font, "Helvetica");
    assert_eq!(glyphs.fonts_used, vec!["Helvetica".to_string()]);
    // 选择替代字体后不再提示缺字体。
    let rev6 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            rev5,
            caption_b,
            &CaptionEdit {
                font_family: Some("Helvetica".to_string()),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let resolved_b = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption_b, 4)
        .unwrap();
    assert_eq!(resolved_b.scope.revision, rev6);
    assert!(!resolved_b.glyphs.as_ref().unwrap().font_missing);

    // 缺字阻止预检：装配器报告缺字时整幅预检给出稳定原因。
    seeded
        .service
        .set_coretext_binary(Some(fake_glyphs(&seeded.root, 1)));
    let out_dir = seeded.root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let error = seeded
        .service
        .layout_export_plan(&seeded.asset_id, &out_dir, 320, "png", "题签")
        .unwrap_err();
    assert!(
        error.stable_code().contains("caption_glyph_missing"),
        "{}",
        error.stable_code()
    );
    seeded
        .service
        .set_coretext_binary(Some(fake_glyphs(&seeded.root, 0)));
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn read_failed_can_be_resolved_by_override_hiding_or_retry() {
    let seeded = seed("failed", 48, 64, true);
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    // 第二个框绑定缺失来源（同名错件/失联）。
    let (rev2, frame_ok) = seeded
        .service
        .layout_add_empty_frame(&seeded.asset_id, opened.revision, "题签成片")
        .unwrap();
    let fake_binding = lumicraft_core::PhotoBinding {
        content_id: "missing-content-id".to_string(),
        variant_id: String::new(),
        revision: 1,
        crop_width: 64,
        crop_height: 48,
        input_interpretation: "64:48".to_string(),
        imaging_deps: "dep".to_string(),
    };
    let rev3 = seeded
        .service
        .layout_replace_binding(
            &seeded.asset_id,
            rev2,
            frame_ok,
            Some(fake_binding),
            "题签成片",
        )
        .unwrap();
    let (rev4, caption) = seeded
        .service
        .layout_add_caption(
            &seeded.asset_id,
            rev3,
            frame_ok,
            FrameTransform::default(),
            "题签成片",
        )
        .unwrap();
    let _ = rev4;
    let _ = &seeded.source;

    // 读取失败：自动字段未核实（带稳定原因），预检不能接纳。
    let resolved = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption, 1)
        .unwrap();
    assert!(
        resolved.source_state.starts_with("failed:"),
        "{}",
        resolved.source_state
    );
    assert!(!resolved.can_accept);
    assert!(resolved.reasons.iter().any(|r| r.contains("read_failed")));
    assert!(
        resolved
            .fields
            .iter()
            .all(|f| { f.status == lumicraft_service::FrozenFieldStatus::ReadFailed })
    );
    assert_eq!(resolved.line, "");
    let out_dir = seeded.root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let error = seeded
        .service
        .layout_export_plan(&seeded.asset_id, &out_dir, 320, "png", "题签")
        .unwrap_err();
    assert!(
        error.stable_code().contains("caption_unverified"),
        "{}",
        error.stable_code()
    );

    // 手动覆盖受影响字段后可以接纳。
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let manual_fields = vec![field(
        ExifFieldKind::Camera,
        "",
        CaptionFieldValue::Manual("手动机身".to_string()),
    )];
    let rev5 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            opened.revision,
            caption,
            &CaptionEdit {
                fields: Some(manual_fields.clone()),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let resolved = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption, 2)
        .unwrap();
    assert_eq!(resolved.scope.revision, rev5);
    assert!(resolved.can_accept, "手动覆盖后不再依赖读取");
    assert_eq!(resolved.line, "手动机身");
    let plan = seeded
        .service
        .layout_export_plan(&seeded.asset_id, &out_dir, 320, "png", "题签")
        .unwrap();
    assert!(
        plan.glyph_refs
            .iter()
            .any(|r| r.starts_with(&format!("glyph:{caption}:")))
    );

    // 切回自动 → 再次未核实；隐藏受影响字段或整层题签后可预检。
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let auto_fields = vec![field(ExifFieldKind::Camera, "", CaptionFieldValue::Auto)];
    let rev6 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            opened.revision,
            caption,
            &CaptionEdit {
                fields: Some(auto_fields),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let error = seeded
        .service
        .layout_export_plan(&seeded.asset_id, &out_dir, 320, "png", "题签")
        .unwrap_err();
    assert!(error.stable_code().contains("caption_unverified"));
    let rev7 = seeded
        .service
        .layout_edit_caption(
            &seeded.asset_id,
            rev6,
            caption,
            &CaptionEdit {
                visible: Some(false),
                ..CaptionEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let plan = seeded
        .service
        .layout_export_plan(&seeded.asset_id, &out_dir, 320, "png", "题签")
        .unwrap();
    assert!(
        !plan
            .glyph_refs
            .iter()
            .any(|r| r.starts_with(&format!("glyph:{caption}:"))),
        "隐藏题签退出有效依赖（rev {rev7}）"
    );
    let _ = &manual_fields;
    std::fs::remove_dir_all(&seeded.root).ok();
}

#[test]
fn hidden_caption_only_frame_needs_no_reread_after_freeze() {
    let seeded = seed("hidden-src", 48, 64, true);
    let opened = seeded.service.layout_open(&seeded.asset_id).unwrap();
    let rev_hidden = seeded
        .service
        .layout_edit_frame(
            &seeded.asset_id,
            opened.revision,
            seeded.frame_id,
            &lumicraft_core::FrameEdit {
                visible: Some(false),
                ..lumicraft_core::FrameEdit::default()
            },
            "题签成片",
        )
        .unwrap();
    let (rev_cap, caption) = seeded
        .service
        .layout_add_caption(
            &seeded.asset_id,
            rev_hidden,
            seeded.frame_id,
            FrameTransform {
                x: 20,
                y: 30,
                width: 180,
                height: 40,
                ..FrameTransform::default()
            },
            "题签成片",
        )
        .unwrap();
    let resolved = seeded
        .service
        .layout_caption_resolve(&seeded.asset_id, caption, 1)
        .unwrap();
    assert_eq!(resolved.scope.revision, rev_cap);
    assert!(resolved.can_accept);
    let line = resolved.line.clone();
    assert_eq!(line, "LumiCam X1 · 35.0mm · f2.8 · 1/250s · ISO 400");

    // 冻结后移除原片：隐藏框不再渲染/核验，续跑直接装配冻结题签覆盖。
    let out_dir = seeded.root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let ticket = seeded
        .service
        .layout_export_freeze(&seeded.asset_id, &out_dir, 320, "png", "隐藏题签")
        .unwrap();
    std::fs::remove_file(&seeded.source).unwrap();
    let run = seeded.service.layout_export_run(&ticket.batch_id).unwrap();
    assert_eq!(
        run.rows[0].state,
        RowState::Published,
        "隐藏来源框只供题签取字，冻结后无需再读: {:?}",
        run.rows[0].reason
    );
    let bytes = std::fs::read(out_dir.join(&run.rows[0].file_name)).unwrap();
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    let pixel = image.get_pixel(40, 40);
    assert_eq!(pixel.0[3], 255, "隐藏框不渲染，题签仍按冻结覆盖输出");
    assert_eq!(pixel.0[0], 255);
    std::fs::remove_dir_all(&seeded.root).ok();
}
