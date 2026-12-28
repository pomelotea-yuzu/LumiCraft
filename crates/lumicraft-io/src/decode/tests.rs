#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::trivially_copy_pass_by_ref,
    clippy::map_unwrap_or
)]
// 测试夹具构造：把长度/偏移写成 u32、把 4 字节标签按值传递，
// 都是本文件内自造字节缓冲的必然操作，不存在真实溢出路径。
use super::*;
use crate::input::ReadOnlyInput;

fn verified(b: Vec<u8>) -> VerifiedBytes {
    VerifiedBytes::establish(ReadOnlyInput::from_bytes(b))
}

#[test]
fn fake_raw_bytes_never_become_working_pixels() {
    // 1.4 的教训：把 NEF 交给通用解码会静默拿到内嵌预览。
    // 这里只有 IFD0 的 Make 标签、没有任何可显影数据：必须失败，不得给出像素。
    let v = fake_nikon_tiff();
    let e =
        inspect(&verified(v.clone()), &Limits::default()).expect_err("无数据的伪 RAW 不得被接受");
    assert_eq!(e.stage(), Stage::Decode);
    assert!(
        matches!(
            e.code(),
            IoErrorCode::RawDecodeFailed | IoErrorCode::UnsupportedFormat
        ),
        "实际分类 {e}"
    );
    // 无论后端是否可用，都不允许留下"半个源"
    assert!(!e.to_string().contains('/'), "错误文本不得含路径: {e}");
}

#[test]
fn ordinary_decoder_refuses_raw_containers() {
    // 显影走适配器；普通图解码器必须从类型上就接不到 RAW
    let v = fake_nikon_tiff();
    let e = decode_to_rgba16(&v, Container::Raw(crate::probe::RawFlavor::Nikon)).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::UnsupportedFormat);
}

#[test]
fn ordinary_exposure_is_applied_exactly_once_on_the_working_image() {
    // V08：普通图走工作图上的一次线性增益，倍率精确 2^EV，alpha 不动
    let png = png_2x2(&[64, 64, 64, 255]);
    let bytes = verified(png);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    assert_eq!(source.source_kind(), lumicraft_core::SourceKind::Ordinary);
    let base = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    let base_v = base.pixel(1, 1).unwrap()[0];
    assert!(base_v > 0.0, "灰块应解出正的线性值");

    for (ev, want) in [(1.0f32, 2.0f32), (-1.0, 0.5), (2.0, 4.0)] {
        let plan = exposure_plan(&source, ev).unwrap();
        assert_eq!(plan.stages(), vec!["working.linear_gain"]);
        assert_eq!(plan.develop_exposure(), None, "普通图不得走显影旋钮");
        let got = working_with_exposure(&source, &bytes, &Limits::default(), &plan).unwrap();
        for y in 0..2 {
            for x in 0..2 {
                let px = got.pixel(x, y).unwrap();
                assert!(
                    (px[0] - base_v * want).abs() < 1e-6,
                    "{ev}EV 处 ({x},{y}) = {px:?}，期望 {}",
                    base_v * want
                );
                assert_eq!(px[3], 1.0, "增益不得动 alpha");
            }
        }
    }
}

#[test]
fn ordinary_source_rejects_nonzero_raw_axes_but_accepts_zero() {
    // C03-V08 仍有效：普通图把非零 RAW 轴直接送进显影接口必须被拒
    let png = png_2x2(&[64, 64, 64, 255]);
    let bytes = verified(png);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let plan = exposure_plan(&source, 0.0).unwrap();
    for axes in [
        RawAxes {
            temperature_offset: 0.2,
            tint_offset: 0.0,
            develop: None,
        },
        RawAxes {
            temperature_offset: 0.0,
            tint_offset: -0.3,
            develop: None,
        },
    ] {
        let e = working_with_axes(&source, &bytes, &Limits::default(), &plan, axes).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::UnsupportedForSource);
        assert_eq!(e.stage(), Stage::Param);
    }
    // 全零轴等价于不带轴：普通图白平衡属于下游步骤，不在这里
    let with_zero = working_with_axes(
        &source,
        &bytes,
        &Limits::default(),
        &plan,
        RawAxes::default(),
    )
    .unwrap();
    let without = working_with_exposure(&source, &bytes, &Limits::default(), &plan).unwrap();
    assert_eq!(with_zero.data(), without.data());
}

#[test]
fn ev_zero_changes_nothing_and_nan_is_refused() {
    let png = png_2x2(&[128, 96, 40, 255]);
    let bytes = verified(png);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let base = normalize_with(&source, &bytes, &Limits::default()).unwrap();
    let plan = exposure_plan(&source, 0.0).unwrap();
    assert_eq!(plan.stages(), Vec::<&'static str>::new());
    let same = working_with_exposure(&source, &bytes, &Limits::default(), &plan).unwrap();
    assert_eq!(same.data(), base.data());
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let e = exposure_plan(&source, v).unwrap_err();
        assert_eq!(e.stage(), Stage::Param);
        assert_eq!(e.code(), IoErrorCode::InvalidValue);
    }
}

#[test]
fn plan_built_for_the_wrong_source_is_rejected() {
    // 双调的另一种形态：拿普通图增益计划去喂 RAW 源（或反之），必须在执行前就被拒
    let png = png_2x2(&[64, 64, 64, 255]);
    let bytes = verified(png);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let wrong = ExposurePlan::compile(lumicraft_core::SourceKind::Raw, 1.0);
    let e = working_with_exposure(&source, &bytes, &Limits::default(), &wrong).unwrap_err();
    assert_eq!(e.stage(), Stage::Param);
    assert_eq!(
        e.to_string(),
        "io.param.invalid_value (计划的源类型与当前源不符)"
    );
}

#[test]
fn snapshot_carries_only_content_and_edit_state() {
    // V11／V12 的分界：快照里没有任何目标几何，换了窗口大小不该产生新快照
    use lumicraft_core::{
        Domain, ParamKey, ParamSet, ParamValue, RenderPlan, RenderTarget, SourceKind,
    };

    let png = png_2x2(&[64, 128, 200, 255]);
    let bytes = verified(png);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let mut params = ParamSet::new();
    params
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(0.5),
            SourceKind::Ordinary,
        )
        .unwrap();
    let snapshot = snapshot_for(&source, params.clone(), 3);
    assert_eq!(snapshot.source_kind, SourceKind::Ordinary);
    assert_eq!(snapshot.source.as_hex().len(), 64, "身份应是完整摘要");
    assert_eq!(snapshot.source.as_hex(), {
        // 同一份字节必须翻出同一个身份，不同路径重读也一样
        let again = verified(bytes.bytes().to_vec());
        snapshot_for(
            &inspect(&again, &Limits::default()).unwrap(),
            params.clone(),
            9,
        )
        .source
        .as_hex()
        .to_string()
    });
    assert_eq!(snapshot.versions.engine, lumicraft_core::ENGINE_VERSION);
    assert_eq!(
        snapshot.versions.source_interpretation,
        SOURCE_INTERPRETATION_VERSION
    );
    assert_eq!(snapshot.versions.codec_policy, CODEC_POLICY_VERSION);
    assert_eq!(
        snapshot.versions.raw_mapping, None,
        "普通图不该带 RAW 映射版本"
    );
    assert_eq!(snapshot.revision, 3);

    // 同一快照换目标：成像身份恒定，计划身份可区分
    let full = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    let fit = RenderPlan::compile(
        &snapshot,
        RenderTarget::Fit {
            width: 320,
            height: 240,
        },
    )
    .unwrap();
    assert_eq!(full.imaging_id, fit.imaging_id);
    assert_ne!(full.plan_id, fit.plan_id);
    assert_eq!(full.stages(), vec!["io.normalize", "working.linear_gain"]);
}

#[test]
fn plan_identity_tracks_the_version_strings() {
    use lumicraft_core::{ImagingSnapshot, ParamSet, RenderPlan, RenderTarget};

    let png = png_2x2(&[10, 20, 30, 255]);
    let bytes = verified(png);
    let source = inspect(&bytes, &Limits::default()).unwrap();
    let snapshot = snapshot_for(&source, ParamSet::new(), 1);
    let base = snapshot.imaging_id();
    let mut moved = snapshot.clone();
    moved.versions.source_interpretation = "下一版分流规则".into();
    assert_ne!(moved.imaging_id(), base, "源解释策略变了必须换身份");
    // C05：普通图不持 RAW 映射版本；它不在身份文本里，且编译会拒绝这个非法组合
    let mut moved = snapshot.clone();
    moved.versions.raw_mapping = Some("2".into());
    assert_eq!(moved.imaging_id(), base, "普通图的 raw_mapping 不进身份");
    assert!(matches!(
        RenderPlan::compile(&moved, RenderTarget::Full),
        Err(lumicraft_core::PlanError::InvalidVersionCombination)
    ));
    // 版本串确实进了规范文本，而不是恰好没参与
    let canonical: ImagingSnapshot = snapshot.clone();
    assert!(
        canonical
            .canonical()
            .iter()
            .any(|p| p == SOURCE_INTERPRETATION_VERSION)
    );
    assert!(RenderPlan::compile(&snapshot, RenderTarget::Full).is_ok());
}

#[test]
fn plain_tiff_is_still_out_of_scope() {
    let mut v = Vec::new();
    v.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
    v.extend_from_slice(&1u16.to_le_bytes());
    let make = b"Generic Scanner\0";
    v.extend_from_slice(&0x010Fu16.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&(make.len() as u32).to_le_bytes());
    v.extend_from_slice(&26u32.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(make);
    let e = inspect(&verified(v), &Limits::default()).unwrap_err();
    // C25 起结构不完整的 TIFF 报损坏（IFD0 结论缺失）；拒绝本身保持不变
    assert_eq!(e.to_string(), "io.decode.corrupt (TIFF IFD0 结构不完整)");
}

fn fake_nikon_tiff() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"II\x2a\x00\x08\x00\x00\x00");
    v.extend_from_slice(&1u16.to_le_bytes());
    let make = b"NIKON CORPORATION\0";
    v.extend_from_slice(&0x010Fu16.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&(make.len() as u32).to_le_bytes());
    v.extend_from_slice(&26u32.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(make);
    v
}

#[test]
fn fake_extension_does_not_change_routing() {
    // 内容是 PNG 却起名 .jpg：仍按 PNG 处理（V01）
    let png = png_2x2(&[255, 0, 0, 255]);
    let s = inspect(&verified(png.clone()), &Limits::default()).unwrap();
    assert_eq!(s.container, Container::Png);
    assert_eq!(s.stored_size, (2, 2));
    assert_eq!(s.effective_size, (2, 2));
}

pub(super) fn png_2x2(rgba: &[u8; 4]) -> Vec<u8> {
    use std::io::Write;
    let mut ihdr = Vec::new();
    ihdr.write_all(&2u32.to_be_bytes()).unwrap();
    ihdr.write_all(&2u32.to_be_bytes()).unwrap();
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut raw = Vec::new();
    for _ in 0..2 {
        raw.push(0u8);
        raw.extend_from_slice(rgba);
        raw.extend_from_slice(rgba);
    }
    let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &compress(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut c = Vec::new();
        c.extend_from_slice(&(body.len() as u32).to_be_bytes());
        c.extend_from_slice(tag);
        c.extend_from_slice(body);
        let crc = crc32(tag, body);
        c.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&c);
    }
    out
}

fn png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(body);
    out.extend_from_slice(&crc32(tag, body).to_be_bytes());
}

/// 带方向标签的 RGBA8 PNG；`pixel` 给出每像素的编码值。
fn png_rgba8_with_orientation(
    width: u32,
    height: u32,
    orientation: u16,
    pixel: impl Fn(u32, u32) -> [u8; 4],
) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0u8);
        for x in 0..width {
            raw.extend_from_slice(&pixel(x, y));
        }
    }
    // 小端 TIFF IFD0：一个 Orientation(0x0112) SHORT 条目
    let mut exif = b"II*\0\x08\0\0\0".to_vec();
    exif.extend_from_slice(&1u16.to_le_bytes());
    exif.extend_from_slice(&0x0112u16.to_le_bytes());
    exif.extend_from_slice(&3u16.to_le_bytes());
    exif.extend_from_slice(&1u32.to_le_bytes());
    exif.extend_from_slice(&orientation.to_le_bytes());
    exif.extend_from_slice(&[0, 0]);
    exif.extend_from_slice(&0u32.to_le_bytes());
    let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"eXIf", &exif);
    png_chunk(&mut out, b"IDAT", &compress(&raw));
    png_chunk(&mut out, b"IEND", &[]);
    out
}

pub(super) fn compress(raw: &[u8]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
    std::io::Write::write_all(&mut e, raw).unwrap();
    e.finish().unwrap()
}

pub(super) fn crc32(tag: &[u8], body: &[u8]) -> u32 {
    let mut h = 0xFFFF_FFFFu32;
    for b in tag.iter().chain(body.iter()) {
        h ^= u32::from(*b);
        for _ in 0..8 {
            h = (h >> 1) ^ (0xEDB8_8320 & (h & 1).wrapping_neg());
        }
    }
    !h
}

#[test]
fn undecodable_content_is_corrupt_not_missing() {
    let e = inspect(&verified(b"\x89PNG\r\n\x1a\n".to_vec()), &Limits::default()).unwrap_err();
    assert_eq!(e.stage(), Stage::Decode);
    assert_eq!(e.code(), IoErrorCode::Corrupt);
}

#[test]
fn png_dimension_limit_is_checked_before_metadata_scan() {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&4u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut png: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(&mut png, b"IHDR", &ihdr);
    // 截断的后续块链：先扫描块会报 corrupt，先查尺寸应先报预算拒绝。
    png.extend_from_slice(&[0, 0, 0, 100, b'I', b'D', b'A', b'T', 1, 2]);
    let e = inspect(&verified(png), &Limits::default()).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::MemoryBudget);
}

#[test]
fn png_metadata_limit_boundary_and_idat_is_not_counted() {
    let build = |exif_len: usize, idat_len: usize| {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut png: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
        png_chunk(&mut png, b"IHDR", &ihdr);
        png_chunk(&mut png, b"eXIf", &vec![0u8; exif_len]);
        // 像素数据不参与元数据限额，探测阶段也不复制/解压它。
        png_chunk(&mut png, b"IDAT", &vec![0u8; idat_len]);
        png_chunk(&mut png, b"IEND", &[]);
        png
    };
    let fit = crate::declarations::MAX_METADATA_BYTES - 13;
    let at_limit = build(fit, 1024 * 1024);
    let ok = inspect(&verified(at_limit), &Limits::default()).unwrap();
    assert_eq!(ok.stored_size, (2, 2));
    assert_eq!(ok.color, ColorLabel::AssumedSrgb);
    let over = build(fit + 1, 0);
    let e = inspect(&verified(over), &Limits::default()).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::Corrupt);
    assert!(e.to_string().contains("PNG 元数据超过上限"), "{e}");
}

#[test]
fn truncated_png_chunk_chain_is_corrupt() {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut png: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(&mut png, b"IHDR", &ihdr);
    // 声明 4096 字节的 iCCP 块但文件在块内截断。
    png.extend_from_slice(&4096u32.to_be_bytes());
    png.extend_from_slice(b"iCCP");
    png.extend_from_slice(b"truncated");
    let e = inspect(&verified(png), &Limits::default()).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::Corrupt);
    assert!(e.to_string().contains("PNG 块链不完整"), "{e}");
}

#[test]
fn png_metadata_chunk_count_is_bounded_before_collecting_views() {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut png: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(&mut png, b"IHDR", &ihdr);
    // 零长 sRGB 块重复堆叠：字节数不越限，但块数上限必须先行拒绝。
    for _ in 0..1100 {
        png_chunk(&mut png, b"sRGB", &[]);
    }
    png_chunk(&mut png, b"IEND", &[]);
    let e = inspect(&verified(png), &Limits::default()).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::Corrupt);
    assert!(e.to_string().contains("PNG 元数据块过多"), "{e}");
}

#[test]
fn oversized_image_is_rejected_before_allocating() {
    let limits = Limits {
        max_pixels: 4,
        ..Limits::default()
    };
    // 2x2 = 4 像素刚好通过；把上限压到 3 就必须拒绝
    let png = png_2x2(&[1, 2, 3, 255]);
    assert!(inspect(&verified(png.clone()), &limits).is_ok());
    let tight = Limits {
        max_pixels: 3,
        ..Limits::default()
    };
    let e = inspect(&verified(png), &tight).unwrap_err();
    assert_eq!(e.code(), IoErrorCode::MemoryBudget);
}

#[test]
fn normalize_keeps_sixteen_bit_steps_apart() {
    // V06 的核心反例：先读 RGBA8 会让相邻 16-bit 级差并档
    use std::io::Write;
    let mut ihdr = Vec::new();
    ihdr.write_all(&4u32.to_be_bytes()).unwrap();
    ihdr.write_all(&1u32.to_be_bytes()).unwrap();
    ihdr.extend_from_slice(&[16, 2, 0, 0, 0]); // 16-bit RGB
    let mut raw = vec![0u8];
    for v in [0u16, 1, 2, 3] {
        raw.extend_from_slice(&v.to_be_bytes());
        raw.extend_from_slice(&1000u16.to_be_bytes());
        raw.extend_from_slice(&65535u16.to_be_bytes());
    }
    let mut out: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
    for (tag, body) in [
        (&b"IHDR"[..], &ihdr[..]),
        (&b"IDAT"[..], &compress(&raw)[..]),
        (&b"IEND"[..], &[][..]),
    ] {
        let mut c = Vec::new();
        c.extend_from_slice(&(body.len() as u32).to_be_bytes());
        c.extend_from_slice(tag);
        c.extend_from_slice(body);
        c.extend_from_slice(&crc32(tag, body).to_be_bytes());
        out.extend_from_slice(&c);
    }
    let input = verified(out);
    let src = inspect(&input, &Limits::default()).unwrap();
    let work = normalize(&src, &input).unwrap();
    let step0 = work.pixel(0, 0).unwrap();
    let step1 = work.pixel(1, 0).unwrap();
    let step2 = work.pixel(2, 0).unwrap();
    assert_ne!(step0[0], step1[0], "16-bit 级差 0/1 在工作图里必须仍可区分");
    assert_ne!(step1[0], step2[0], "16-bit 级差 1/2 在工作图里必须仍可区分");
}

#[test]
fn adapter_already_oriented_input_is_not_rotated_again() {
    // 构造一个方向 3 的源，但标记为"适配器已应用"：输出尺寸必须仍是存储尺寸
    let mut src = inspect(&verified(png_2x2(&[9, 9, 9, 255])), &Limits::default()).unwrap();
    src.orientation = OrientationState::Declared(Orientation::Rotate180);
    src.orientation_applied_by = AppliedBy::Adapter;
    src.stored_size = (4, 2);
    src.effective_size = (4, 2);
    // normalize 会因解码尺寸与探测尺寸不符而拒绝——这正说明"已转过的输入
    // 不能带着未转的尺寸进来"，防止悄悄双转
    let err = normalize(&src, &verified(png_2x2(&[9, 9, 9, 255]))).unwrap_err();
    assert_eq!(err.code(), IoErrorCode::Corrupt);
}

#[test]
fn illegal_orientation_fails_at_normalize() {
    let mut src = inspect(&verified(png_2x2(&[1, 2, 3, 255])), &Limits::default()).unwrap();
    src.orientation = OrientationState::Illegal(0);
    let e = normalize(&src, &verified(png_2x2(&[1, 2, 3, 255]))).unwrap_err();
    assert_eq!(e.stage(), Stage::Geometry);
    assert_eq!(e.code(), IoErrorCode::InvalidOrientation);
}

#[test]
fn normalize_applies_orientation_in_the_single_float_pass() {
    let input = verified(png_rgba8_with_orientation(3, 2, 6, |x, y| {
        [40 + x as u8 * 60, 20 + y as u8 * 90, 7, 255]
    }));
    let src = inspect(&input, &Limits::default()).unwrap();
    assert!(matches!(
        src.orientation,
        OrientationState::Declared(Orientation::Rotate90Clockwise)
    ));
    assert_eq!(src.stored_size, (3, 2));
    assert_eq!(src.effective_size, (2, 3));
    let work = normalize(&src, &input).unwrap();
    assert_eq!((work.width(), work.height()), (2, 3), "方向 6 必须交换宽高");
    for v in 0..3u32 {
        for u in 0..2u32 {
            let (x, y) = Orientation::Rotate90Clockwise.canonical_to_stored(u, v, 2, 3);
            let codes = [40 + x as u8 * 60, 20 + y as u8 * 90];
            let got = work.pixel(u, v).unwrap();
            for channel in 0..2 {
                let expected = crate::icc::srgb_eotf(f32::from(codes[channel]) / 255.0);
                assert!(
                    (got[channel] - expected).abs() <= 1e-6,
                    "({u},{v})[c{channel}] {} vs {expected}",
                    got[channel]
                );
            }
            assert!((got[3] - 1.0).abs() <= 1e-6);
        }
    }
}

#[test]
fn rotate_moves_corner_pixels_where_orientation_says() {
    // 180°：左上必须换到右下
    let mut img = WorkingImage::zeros(2, 2).unwrap();
    img.set_pixel(0, 0, [1.0, 0.0, 0.0, 1.0]);
    img.set_pixel(1, 1, [0.0, 0.0, 1.0, 1.0]);
    let r = rotate(&img, Orientation::Rotate180).unwrap();
    assert_eq!(r.pixel(1, 1), Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(r.pixel(0, 0), Some([0.0, 0.0, 1.0, 1.0]));
    // 90°（方向 6）：宽高交换 + 存储左上角落到规范 (sh-1, 0)
    let mut rect = WorkingImage::zeros(4, 2).unwrap();
    rect.set_pixel(0, 0, [0.5, 0.5, 0.5, 1.0]);
    rect.set_pixel(3, 0, [0.25, 0.25, 0.25, 1.0]);
    let rr = rotate(&rect, Orientation::Rotate90Clockwise).unwrap();
    assert_eq!((rr.width(), rr.height()), (2, 4), "方向 6 必须交换宽高");
    assert_eq!(
        rr.pixel(1, 0),
        Some([0.5, 0.5, 0.5, 1.0]),
        "存储左上应到规范 (1,0)"
    );
    assert_eq!(
        rr.pixel(1, 3),
        Some([0.25, 0.25, 0.25, 1.0]),
        "存储右上应到规范 (1,3)"
    );
    // 镜像（方向 2）：宽高不变，但左右必须互换——只旋转不镜像的实现会在这里露馅
    let mut wide = WorkingImage::zeros(3, 2).unwrap();
    wide.set_pixel(0, 0, [1.0, 0.0, 0.0, 1.0]);
    wide.set_pixel(2, 1, [0.0, 1.0, 0.0, 1.0]);
    let m = rotate(&wide, Orientation::FlipHorizontal).unwrap();
    assert_eq!((m.width(), m.height()), (3, 2), "镜像不交换宽高");
    assert_eq!(m.pixel(2, 0), Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(m.pixel(0, 1), Some([0.0, 1.0, 0.0, 1.0]));
}

#[test]
fn striped_rgb16_matches_typed_legacy_decode_with_odd_tail_and_rotation() {
    use tiff::encoder::{TiffEncoder, colortype::RGB16};
    use tiff::tags::Tag;
    let (w, h) = (7u32, 5u32);
    let samples = (0..w * h * 3)
        .map(|i| i.wrapping_mul(601) as u16)
        .collect::<Vec<_>>();
    let mut encoded = Cursor::new(Vec::new());
    let mut enc = TiffEncoder::new(&mut encoded).unwrap();
    let mut writer = enc.new_image::<RGB16>(w, h).unwrap();
    writer.rows_per_strip(2).unwrap();
    writer.encoder().write_tag(Tag::Orientation, 6u16).unwrap();
    writer.write_data(&samples).unwrap();
    let bytes = verified(encoded.into_inner());
    let limits = Limits::default();
    let source = inspect(&bytes, &limits).unwrap();
    let decoded = striped_rgb16_tiff(&source, &bytes, &limits)
        .unwrap()
        .expect("three bounded strips, including one-row tail");
    let (_, _, reference) = decode_to_rgba16(bytes.bytes(), Container::Tiff).unwrap();
    let rotation = Orientation::from_exif(6).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (h, w));
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let [red, green, blue] =
                rgb16_to_working(None, [reference[i], reference[i + 1], reference[i + 2]]);
            let (cx, cy) = rotation.stored_to_canonical(x, y, w, h);
            assert_eq!(decoded.pixel(cx, cy), Some([red, green, blue, 1.0]));
        }
    }
}

/// V3-03/3.1 端到端：带 EXIF ColorSpace=sRGB、无嵌入 ICC 的 JPEG，
/// `inspect` 必须把它标成 [`ColorLabel::ExifSrgb`]（S1）。
#[test]
fn inspect_jpeg_with_exif_srgb_is_exif_srgb_label() {
    // 最小 SOF0：宽 2、高 2、3 分量
    let mut j: Vec<u8> = vec![0xFF, 0xD8];
    // APP1/EXIF：仅一个 IFD0 entry（EXIF IFD 指针），子 IFD 里放 ColorSpace=1
    let mut tiff: Vec<u8> = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes()); // IFD0 一项
    tiff.extend_from_slice(&0x8769u16.to_le_bytes()); // EXIF IFD 指针
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&26u32.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes()); // next
    tiff.extend_from_slice(&1u16.to_le_bytes()); // EXIF IFD 一项
    tiff.extend_from_slice(&0xA001u16.to_le_bytes()); // ColorSpace
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes()); // sRGB
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    j.push(0xFF);
    j.push(0xE1);
    let app1_len = (tiff.len() + 6 + 2) as u16;
    j.extend_from_slice(&app1_len.to_be_bytes());
    j.extend_from_slice(b"Exif\x00\x00");
    j.extend_from_slice(&tiff);
    // SOF0
    j.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
    j.extend_from_slice(&2u16.to_be_bytes()); // height
    j.extend_from_slice(&2u16.to_be_bytes()); // width
    j.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
    j.extend_from_slice(&[0xFF, 0xD9]);

    let source = inspect(&verified(j), &Limits::default()).unwrap();
    assert_eq!(source.color, ColorLabel::ExifSrgb);
    assert!(source.color.is_actionable());
}

// ===== V3-03/3.2：手动输入配置覆盖解码与缓存身份 =====

#[test]
fn v303_profile_override_applies_only_to_plain_no_icc_sources() {
    let bytes = verified(png_2x2(&[240, 0, 0, 255]));
    let mut source = inspect(&bytes, &Limits::default()).unwrap();
    assert!(source.profile_override_applies(), "无声明 PNG 应允许覆盖");
    assert_eq!(source.interpretation_version(), "1");

    source.input_profile = Some(lumicraft_core::InputProfile::DisplayP3);
    assert_eq!(source.interpretation_version(), "1:p3");
    source.input_profile = Some(lumicraft_core::InputProfile::Srgb);
    assert_eq!(source.interpretation_version(), "1:srgb");

    // 有 ICC 的源不接受覆盖
    source.color = ColorLabel::Icc {
        profile_sha256: "x".into(),
    };
    assert!(!source.profile_override_applies());
}

#[test]
fn v303_p3_override_keeps_two_reds_distinct_that_srgb_merges() {
    // design 的例子：Display P3 码值 (240,0,0) 与 (255,0,0) 在 sRGB 限幅下同为满红，
    // 按 P3 解释应保留两个可辨红阶。
    let a = verified(png_2x2(&[240, 0, 0, 255]));
    let b = verified(png_2x2(&[255, 0, 0, 255]));

    let mut sa = inspect(&a, &Limits::default()).unwrap();
    let mut sb = inspect(&b, &Limits::default()).unwrap();
    // sRGB 假定（自动）
    let srgb_a = normalize_with(&sa, &a, &Limits::default())
        .unwrap()
        .pixel(0, 0)
        .unwrap()[0];
    let srgb_b = normalize_with(&sb, &b, &Limits::default())
        .unwrap()
        .pixel(0, 0)
        .unwrap()[0];

    // P3 手动指定
    sa.input_profile = Some(lumicraft_core::InputProfile::DisplayP3);
    sb.input_profile = Some(lumicraft_core::InputProfile::DisplayP3);
    let p3_a = normalize_with(&sa, &a, &Limits::default())
        .unwrap()
        .pixel(0, 0)
        .unwrap()[0];
    let p3_b = normalize_with(&sb, &b, &Limits::default())
        .unwrap()
        .pixel(0, 0)
        .unwrap()[0];

    // 两种解释都产出有效工作值
    assert!(srgb_a > 0.0 && srgb_b > 0.0 && p3_a > 0.0 && p3_b > 0.0);
    // P3 下两阶的差必须比 sRGB 下更可分辨（sRGB 假定把高红压到 1 合并）
    let srgb_gap = (srgb_b - srgb_a).abs();
    let p3_gap = (p3_b - p3_a).abs();
    assert!(
        p3_gap > srgb_gap,
        "P3 应保留两红阶差异: srgb_gap={srgb_gap}, p3_gap={p3_gap} (srgb {srgb_a}/{srgb_b}, p3 {p3_a}/{p3_b})"
    );
}

/// V3-04/2.3：RAW 段从快照贯通到后端旋钮 spec——证明段不是死数据。
#[test]
fn v304_raw_develop_segment_flows_from_snapshot_to_backend_spec() {
    use lumicraft_core::{
        LensCorrectionState, ParamSet, RawDevelopSegment, RawOverrides, SourceIdentity,
        WhiteBalanceBasis,
    };
    let seg = RawDevelopSegment::baseline_for(
        "com.nikon.raw-image|4.5.0",
        WhiteBalanceBasis::AsShot,
        5000.0,
        11.0,
        true,
        30,
        40,
        20,
        LensCorrectionState::NoData,
    );
    let mut seg = seg;
    seg.overrides = RawOverrides {
        color_denoise: Some(0), // 显式关闭基础彩色降噪
        sharpen: Some(75),
        ..RawOverrides::default()
    };
    let snap = lumicraft_core::ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        source: SourceIdentity::new("a".repeat(64)),
        source_kind: lumicraft_core::SourceKind::Raw,
        params: ParamSet::new(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: Some(seg),
        versions: lumicraft_core::ImageVersions {
            engine: lumicraft_core::RAW_DEVELOP_ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: Some("1".into()),
            codec_policy: "2".into(),
        },
        revision: 0,
    };

    let axes = RawAxes::from_snapshot(&snap);
    let spec = axes.develop.expect("带段的 RAW 快照必须给出后端旋钮 spec");
    assert!(spec.highlight_recovery, "继承初值：高光恢复开");
    assert_eq!(spec.luminance_denoise, 30, "继承初值：亮度降噪 30");
    assert_eq!(spec.color_denoise, 0, "显式关闭：彩色降噪 0");
    assert_eq!(spec.sharpen, 75, "显式覆盖：锐化 75");
}

#[test]
fn v3_07_snapshot_with_document_carries_frame_extras() {
    // 回归：文档→快照是预览与导出的唯一入口，构图扩展段必须随文档进来，
    // 否则档库存了翻转/透视但成像恒按旧构图，导出不会镜像（真机像素回读发现）。
    use lumicraft_core::frame_extras::{BlankPolicy, FrameExtras};
    let source = crate::SourceRef {
        identity: verified(b"v37-source".to_vec()).identity(),
        container: crate::Container::Png,
        byte_len: 0,
        stored_size: (100, 50),
        effective_size: (100, 50),
        orientation: crate::OrientationState::Missing,
        orientation_applied_by: crate::AppliedBy::Pending,
        color: crate::ColorLabel::AssumedSrgb,
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: None,
    };
    let extras = FrameExtras {
        flip_h: true,
        perspective_p_milli: 150,
        perspective_q_milli: -80,
        zoom_milli: 1300,
        blank: BlankPolicy::KeepBlank,
        ..FrameExtras::default()
    };
    let doc = lumicraft_core::EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: Some(extras.clone()),
        light_color: None,
        ..Default::default()
    };
    let snap = snapshot_with_document(&source, &doc, 3);
    assert_eq!(snap.frame_extras, Some(extras));
    // 中性文档的快照不带段，旧路径不变。
    let snap_plain = snapshot_with_document(&source, &lumicraft_core::EditDocument::default(), 3);
    assert!(snap_plain.frame_extras.is_none());
}

#[test]
fn v3_08_snapshot_with_document_carries_light_color() {
    // 文档→快照是预览与导出的唯一入口：光色段必须随文档进来，且只改光色不得击穿显影键。
    use lumicraft_core::{ColorGrading, LightColorSegment, MonochromeMix};
    let source = crate::SourceRef {
        identity: verified(b"v38-source".to_vec()).identity(),
        container: crate::Container::Png,
        byte_len: 0,
        stored_size: (100, 50),
        effective_size: (100, 50),
        orientation: crate::OrientationState::Missing,
        orientation_applied_by: crate::AppliedBy::Pending,
        color: crate::ColorLabel::AssumedSrgb,
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: None,
    };
    let mut grading = ColorGrading::default();
    grading.shadows.hue_shift = 20;
    let segment = LightColorSegment {
        grading: Some(grading),
        monochrome: Some(MonochromeMix {
            enabled: true,
            ..MonochromeMix::default()
        }),
        ..LightColorSegment::default()
    };
    let doc = lumicraft_core::EditDocument {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        light_color: Some(segment.clone()),
        ..Default::default()
    };
    let snap = snapshot_with_document(&source, &doc, 3);
    assert_eq!(snap.light_color, Some(segment));
    // 光色是下游项：显影键不因光色改变。
    let snap_plain = snapshot_with_document(&source, &lumicraft_core::EditDocument::default(), 3);
    assert_eq!(snap.develop_key(), snap_plain.develop_key());
    assert!(snap_plain.light_color.is_none());
    // 但成像身份必须区分光色。
    assert_ne!(snap.imaging_id(), snap_plain.imaging_id());
}

#[test]
#[ignore = "需要本机许可 HDR HEIC 样片（不入库）"]
fn v319_inspect_and_normalize_heic_full_hdr_path() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root");
    let bytes =
        std::fs::read(root.join("datasets/heic-samples/IMG_1054.HEIC")).expect("本机 HDR 样片缺失");
    let v = verified(bytes);
    let src = inspect(&v, &Limits::default()).expect("inspect 失败");
    assert!(src.is_hdr(), "应探为 HDR 源");
    assert_eq!(
        src.hdr.as_ref().unwrap().branch,
        lumicraft_core::HdrBranch::AppleGainMap
    );
    // HDR 解释后缀进入快照解释版本，保证不与 SDR 底图复用缓存。
    assert!(src.hdr_interpretation_suffix().contains("hdr-"));

    let work = normalize(&src, &v).expect("HDR normalize 失败");
    assert_eq!((work.width(), work.height()), src.effective_size);
    let mut max_v = f32::NEG_INFINITY;
    let mut min_v = f32::INFINITY;
    for &sample in work.as_slice() {
        if sample.is_finite() {
            max_v = max_v.max(sample);
            min_v = min_v.min(sample);
        }
    }
    assert!(max_v > 1.0, "工作图必须保留超白: {max_v}");
    assert!(min_v < 0.0, "工作图必须保留负通道: {min_v}");

    // 同一字节按 SDR 解释（清掉 hdr）应得到完全不同的底图：显影键必须不同。
    let mut ordinary_source = src.clone();
    ordinary_source.hdr = None;
    let hdr_snapshot = snapshot_for(&src, lumicraft_core::ParamSet::default(), 1);
    let sdr_snapshot = snapshot_for(&ordinary_source, lumicraft_core::ParamSet::default(), 1);
    assert_ne!(hdr_snapshot.develop_key(), sdr_snapshot.develop_key());
}

#[test]
fn v3_22_snapshot_with_document_carries_layer_composition() {
    // 文档→快照是预览与导出的唯一入口，图层树必须随文档进来，
    // 否则档库存了图层树但成像恒按单张照片，导出不会合成。
    use lumicraft_core::{
        LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    };
    let source = crate::SourceRef {
        identity: verified(b"v322-source".to_vec()).identity(),
        container: crate::Container::Png,
        byte_len: 0,
        stored_size: (100, 50),
        effective_size: (100, 50),
        orientation: crate::OrientationState::Missing,
        orientation_applied_by: crate::AppliedBy::Pending,
        color: crate::ColorLabel::AssumedSrgb,
        raw: None,
        versions: versions(),
        input_profile: None,
        hdr: None,
    };
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "人物".into(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    let doc = lumicraft_core::EditDocument::default().with_layer_composition(Some(tree.clone()));
    let snap = snapshot_with_document(&source, &doc, 3);
    assert_eq!(snap.layer_composition, Some(tree));
    // 中性文档的快照不带树，旧路径不变。
    let snap_plain = snapshot_with_document(&source, &lumicraft_core::EditDocument::default(), 3);
    assert!(snap_plain.layer_composition.is_none());
}
