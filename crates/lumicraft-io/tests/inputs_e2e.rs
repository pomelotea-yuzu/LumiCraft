//! C25 真实样片端到端（本机登记输入，不入库）。
//!
//! 覆盖 C25-01／C25-02 的实片部分：真实 iPhone HEIC 与外部堆栈生成的星空 TIFF
//! 从探测、源结论到规范化工作图的完整链路。独立读回与十六位级差判据见各测试。
//!
//! ```text
//! cargo test -p lumicraft-io --test c25_inputs_e2e -- --ignored
//! ```

#![allow(clippy::many_single_char_names)]
#![allow(
    clippy::cast_possible_truncation,
    reason = "尺寸来自已核对的源结论，取值远小于上限"
)]

use lumicraft_io::{ColorLabel, Container, OrientationState};
use lumicraft_io::{
    Limits, ReadOnlyInput, SourceRef, VerifiedBytes, inspect, normalize_with, probe,
};

fn repo_root() -> std::path::PathBuf {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root");
    p.to_path_buf()
}

fn verified_at(rel: &str) -> VerifiedBytes {
    let path = repo_root().join(rel);
    let input = ReadOnlyInput::open(&path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES)
        .unwrap_or_else(|e| panic!("{rel} 读不出去（{e}）——本机样片缺失，判据未执行"));
    VerifiedBytes::establish(input)
}

fn stats(image: &lumicraft_core::WorkingImage) -> (f32, f32, usize) {
    let mut min = f32::MAX;
    let mut max = f32::MIN;
    let mut distinct = std::collections::BTreeSet::new();
    for y in 0..image.height() {
        for x in 0..image.width() {
            let [r, g, b, _a] = image.pixel(x, y).expect("工作图像素");
            for v in [r, g, b] {
                min = min.min(v);
                max = max.max(v);
                distinct.insert(v.to_bits());
            }
        }
    }
    (min, max, distinct.len())
}

#[test]
#[ignore = "需要本机许可 HEIC 样片（不入库）"]
fn real_heic_routes_to_heic_and_normalizes() {
    let bytes = verified_at("datasets/heic-samples/IMG_1054.HEIC");
    let p = probe(bytes.bytes());
    assert_eq!(p.container, Container::Heic, "静态 HEIC 按内容分流");
    let source = inspect(&bytes, &Limits::default()).expect("HEIC 源结论");
    assert_eq!(source.stored_size, (4032, 3024), "T01 登记尺寸");
    assert_eq!(source.effective_size, (4032, 3024), "方向 1 不改变尺寸");
    assert_eq!(
        source.orientation,
        OrientationState::Declared(lumicraft_core::grid::Orientation::Normal)
    );
    assert!(
        matches!(source.color, ColorLabel::Icc { .. }),
        "Display P3 必须按实际 ICC 解释，实际 {:?}",
        source.color
    );
    let work = normalize_with(&source, &bytes, &Limits::default()).expect("规范化");
    assert_eq!((work.width(), work.height()), (4032, 3024));
    let (min, max, distinct) = stats(&work);
    // P3 → sRGB 转换允许少量越域扩展值（D2：扩展值由工作图承载，输出阶段才裁剪）
    assert!(
        min >= -0.05 && (0.5..=1.2).contains(&max),
        "线性值应落在 SDR 邻域（可含小越域值）: [{min}, {max}]"
    );
    assert!(
        distinct > 10_000,
        "真实照片应保留大量可分辨线性值: {distinct}"
    );
}

#[test]
#[ignore = "需要本机星空堆栈 TIFF（不入库）"]
fn real_stack_tiff_is_ordinary_not_raw_and_keeps_precision() {
    let bytes = verified_at("datasets/tiff-samples/星轨2.tif");
    let p = probe(bytes.bytes());
    // D1 关键判据：带相机 EXIF（Nikon/Z fc）的普通 RGB TIFF 不得路由成 RAW
    assert_eq!(p.container, Container::Tiff, "堆栈 TIFF 按普通图分流");
    assert_eq!(p.container.ciraw_uti(), None);
    let source = inspect(&bytes, &Limits::default()).expect("TIFF 源结论");
    assert_eq!(source.stored_size, (5600, 3728), "T01 登记尺寸");
    assert!(
        matches!(source.color, ColorLabel::AssumedSrgb),
        "无 ICC 按 sRGB 假设，实际 {:?}",
        source.color
    );
    let work = normalize_with(&source, &bytes, &Limits::default()).expect("规范化");
    assert_eq!((work.width(), work.height()), (5600, 3728));
    // 暗部级差仍在：星空堆栈有大量低值样本，16 位码值映射到线性域后必须可分辨
    let (min, max, distinct) = stats(&work);
    assert!(min >= 0.0, "无负值: {min}");
    assert!(max > 0.3, "星点应亮: {max}");
    assert!(distinct > 50_000, "16 位源不得塌到 8 级: {distinct}");
}

#[test]
#[ignore = "需要本机星空堆栈 TIFF（不入库）"]
fn tiff_dark_levels_survive_into_working_image() {
    // C25-02 数值判据的实片对应：暗部样本的相邻 16 位码值必须产生不同的工作值。
    // 直接用 16 位码值经 sRGB EOTF 独立计算期望值，与工作图逐位对齐。
    let bytes = verified_at("datasets/tiff-samples/星轨2.tif");
    let source = inspect(&bytes, &Limits::default()).expect("源结论");
    let work = normalize_with(&source, &bytes, &Limits::default()).expect("规范化");
    // 用 image crate 独立解一次码值（同一实现但独立调用点），逐像素核对
    let img = image::ImageReader::new(std::io::Cursor::new(bytes.bytes()))
        .with_guessed_format()
        .expect("TIFF 可识别")
        .decode()
        .expect("独立解码");
    let rgba = match img {
        image::DynamicImage::ImageRgba16(i) => i,
        other => other.into_rgba16(),
    };
    assert_eq!((rgba.width(), rgba.height()), source.stored_size);
    let (w, h) = (rgba.width(), rgba.height());
    // 抽样核对：每 4096 像素取一个
    let mut checked = 0usize;
    for y in (0..h).step_by(64) {
        for x in (0..w).step_by(64) {
            let px = rgba.get_pixel(x, y);
            let [r, g, b, _a] = px.0;
            let [wr, wg, wb, _] = work.pixel(x, y).expect("工作像素");
            let want = [
                lumicraft_io::icc::srgb_eotf(f32::from(r) / 65535.0),
                lumicraft_io::icc::srgb_eotf(f32::from(g) / 65535.0),
                lumicraft_io::icc::srgb_eotf(f32::from(b) / 65535.0),
            ];
            for (got, want) in [(wr, want[0]), (wg, want[1]), (wb, want[2])] {
                assert!(
                    (got - want).abs() < 1e-6,
                    "工作值与独立换算不符: {got} vs {want}"
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 1000, "抽样数不足: {checked}");
}

#[test]
#[ignore = "需要本机许可 NEF 样片（不入库）"]
fn real_nef_still_routes_to_raw() {
    // C25-03 前置：判据收紧后既有 NEF 分流不得改变
    let bytes = verified_at("datasets/raw-samples/_DSC3505.NEF");
    let p = probe(bytes.bytes());
    assert_eq!(p.container, Container::Raw(lumicraft_io::RawFlavor::Nikon));
    assert_eq!(
        p.container.ciraw_uti(),
        Some("com.nikon.raw-image"),
        "CFA 证据存在时保持原 RAW 路由"
    );
    let _source: SourceRef = inspect(&bytes, &Limits::default()).expect("RAW 源结论");
}

/// V3-04/1.2：本机 CR3/RAF/HEIC 真样片按内容正确分流。
#[test]
#[ignore = "需要本机许可的 CR3/RAF/HEIC 样片（不入库）"]
fn v304_real_cr3_raf_heic_route_by_content() {
    // CR3：佳能 crx 容器 → RAW(CanonCr3)
    let cr3 = verified_at("datasets/cr3-samples/Canon_EOS_R_CRAW_ISO_100.CR3");
    let p = probe(cr3.bytes());
    assert_eq!(
        p.container,
        Container::Raw(lumicraft_io::RawFlavor::CanonCr3)
    );
    assert_eq!(p.container.ciraw_uti(), Some("com.canon.cr3-raw-image"));

    // RAF：富士固定头 → RAW(Fuji)
    let raf = verified_at("datasets/person-samples/01_花柒天桥阴天_卡正.RAF");
    let p = probe(raf.bytes());
    assert_eq!(p.container, Container::Raw(lumicraft_io::RawFlavor::Fuji));
    assert_eq!(p.container.ciraw_uti(), Some("com.fuji.raw-image"));

    // HEIC 仍走 HEIC，不得被 CR3/RAF 判据抢走
    let heic = verified_at("datasets/heic-samples/IMG_1054.HEIC");
    let p = probe(heic.bytes());
    assert_eq!(p.container, Container::Heic);
    assert!(
        matches!(p.heic, Some(lumicraft_io::HeicVerdict::StaticMaster(_))),
        "真 HEIC 应验证出静态主项: {:?}",
        p.heic
    );

    // 分流后必须能建立可编辑 RAW 源（Apple 后端能建滤镜并给出原生尺寸），
    // 而不是静默降级为普通图或只给内嵌缩略图。
    for (label, bytes) in [("CR3", &cr3), ("RAF", &raf)] {
        let src = inspect(bytes, &Limits::default())
            .unwrap_or_else(|e| panic!("{label} 应能建立 RAW 源，实际 {e}"));
        assert_eq!(
            src.source_kind(),
            lumicraft_core::SourceKind::Raw,
            "{label}"
        );
        assert!(
            u64::from(src.effective_size.0) * u64::from(src.effective_size.1) > 1_000_000,
            "{label} 不得只给内嵌缩略图: {:?}",
            src.effective_size
        );
        println!("V3-04 {label} inspect 成功: size={:?}", src.effective_size);
    }
    println!(
        "V3-04 真样片分流：CR3={:?} RAF=Fuji HEIC=StaticMaster",
        probe(cr3.bytes()).container
    );
}

/// macOS 导出的紧凑 v4 sRGB JPEG（描述只有 "sRGB"，TRC 为 para 函数 3）：
/// 矩阵/曲线与标准 sRGB 数值一致，不能因描述不匹配或与 EXIF sRGB 冲突而拒绝。
#[test]
#[ignore = "需要本机 macOS 导出 JPEG 样片（不入库）"]
fn compact_v4_srgb_jpeg_is_actionable() {
    let bytes = verified_at("datasets/person-samples/03_剑道服DSC03775ex_卡线.jpg");
    let source = inspect(&bytes, &Limits::default()).expect("紧凑 sRGB JPEG 应可建立源结论");
    assert!(
        matches!(source.color, ColorLabel::DeclaredSrgb),
        "数值等价 sRGB profile 应归类为 DeclaredSrgb: {:?}",
        source.color
    );
    assert_eq!(source.stored_size, (5304, 7952));
}

/// 竖拍 RAF：EXIF 方向 8 来自内嵌 JPEG 预览，不能把方向当 1。
#[test]
#[ignore = "需要本机竖拍 RAF 样片（不入库）"]
fn raf_portrait_orientation_comes_from_embedded_exif() {
    let raf = verified_at("datasets/person-samples/02_vv百禧公园白裙_卡腰正.RAF");
    let p = probe(raf.bytes());
    assert_eq!(p.container, Container::Raw(lumicraft_io::RawFlavor::Fuji));
    assert_eq!(
        p.meta.as_ref().and_then(|m| m.orientation),
        Some(8),
        "竖拍 RAF 方向应读自内嵌预览 EXIF"
    );
    let src = inspect(&raf, &Limits::default()).expect("竖拍 RAF 应能建立 RAW 源");
    assert_eq!(src.stored_size, (6240, 4160));
    assert_eq!(src.effective_size, (4160, 6240));
    assert_eq!(src.source_kind(), lumicraft_core::SourceKind::Raw);
}

/// 浏览缩略图：RAW 内存源必须带内容 UTI 提示；ARW/RAF/CR3 都要能生成有界缩略图。
#[test]
#[ignore = "需要本机许可的 RAW 样片（不入库）"]
fn raw_browse_thumbnails_use_content_uti_hint() {
    let files = [
        "datasets/person-samples/01_花柒天桥阴天_卡正.RAF",
        "datasets/person-samples/02_抚子海边制服_侧脸近景.ARW",
        "datasets/person-samples/1CR55467.CR3",
    ];
    for rel in files {
        let path = repo_root().join(rel);
        let bytes = verified_at(rel);
        let png = lumicraft_io::thumbnail_png_from_verified(&bytes, &path)
            .unwrap_or_else(|e| panic!("{rel} 缩略图: {e}"));
        let decoded = image::load_from_memory(&png).expect("缩略图是可解码 PNG");
        assert!(decoded.width() > 0 && decoded.height() > 0, "{rel}");
        assert!(
            decoded.width() <= lumicraft_io::THUMBNAIL_MAX_EDGE
                && decoded.height() <= lumicraft_io::THUMBNAIL_MAX_EDGE,
            "{rel} 缩略图有界，实际 {}x{}",
            decoded.width(),
            decoded.height()
        );
    }
}

/// V3-04/1.2：本机真 DNG 样片按 `DNGVersion` 分流为可编辑 RAW（不依赖厂商名单）。
#[test]
#[ignore = "需要本机许可的 DNG 样片（不入库）"]
fn v304_real_dng_routes_to_raw_and_inspects() {
    let dng = verified_at("datasets/raw-samples/飞飞海南酒吧内景.DNG");
    let p = probe(dng.bytes());
    assert!(
        matches!(
            p.container,
            Container::Raw(lumicraft_io::RawFlavor::Dng | lumicraft_io::RawFlavor::AppleProRaw)
        ),
        "真 DNG 必须按 DNGVersion 分流为 RAW，实际 {:?}",
        p.container
    );
    assert_eq!(p.container.ciraw_uti(), Some("com.adobe.raw-image"));

    // 真 DNG 的 DNGVersion 必须被 dng_signature 读到（证明不是靠扩展名）。
    let sig =
        lumicraft_io::tiff::dng_signature(dng.bytes()).expect("真 DNG 应核验出 DNGVersion 签名");
    println!(
        "V3-04 真 DNG: flavor={:?} version={:?} pro_raw={}",
        p.container, sig.version, sig.pro_raw
    );

    // 分流后建立可编辑 RAW 源（Apple 后端能建滤镜并给出原生尺寸）。
    let src = inspect(&dng, &Limits::default())
        .unwrap_or_else(|e| panic!("真 DNG 应能建立 RAW 源，实际 {e}"));
    assert_eq!(src.source_kind(), lumicraft_core::SourceKind::Raw);
    assert!(
        u64::from(src.effective_size.0) * u64::from(src.effective_size.1) > 1_000_000,
        "真 DNG 不得只给内嵌缩略图: {:?}",
        src.effective_size
    );
    println!("V3-04 真 DNG inspect 成功: size={:?}", src.effective_size);

    // 这份 DNG 无 AsShotWhiteXY tag：白平衡依据必须诚实降级为 Estimated，不臆造 AsShot。
    let raw = src.raw.as_ref().expect("DNG 源应带 RawInfo");
    assert_eq!(
        raw.wb_basis,
        lumicraft_core::WhiteBalanceBasis::Estimated,
        "缺拍摄白点记录时不得谎报 AsShot"
    );
    println!(
        "V3-04 真 DNG wb_basis={:?}（无白点记录→Estimated）",
        raw.wb_basis
    );
}
