//! 用 1.3 生成的真实夹具端到端复验 2.x（V01／V04／V05／V06）。
//!
//! 默认 `#[ignore]`：夹具产物在 `artifacts/` 下、不入库，CI 上没有。
//! 本机执行方式（由任务 7.1 记录结果）：
//!
//! ```bash
//! python3 fixtures/tools/gen_c03_fixtures.py
//! cargo test -p lumicraft-io --test fixtures_e2e -- --ignored
//! ```

#![allow(
    // 期望表里的数值都是 u64，落到 u8/u16/u32 前由夹具自身取值范围保证
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::unwrap_used,
    clippy::float_cmp
)]

use std::path::{Path, PathBuf};

use lumicraft_core::grid::Orientation;
use lumicraft_io::icc::encode_u8;
use lumicraft_io::{
    AppliedBy, ColorLabel, Container, DEFAULT_MAX_SOURCE_BYTES, IoErrorCode, Limits,
    OrientationState, ReadOnlyInput, VerifiedBytes, inspect, normalize,
};
use serde_json::Value;

fn repo_root() -> PathBuf {
    // crates/lumicraft-io → crates → 仓库根
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(PathBuf::from)
        .expect("repo root")
}

fn fixtures() -> Option<(PathBuf, Value, Value)> {
    let root = repo_root();
    let dir = root.join("artifacts/c03-fixtures");
    if !dir.exists() {
        eprintln!("SKIP: 夹具目录不存在，先跑 gen_c03_fixtures.py");
        return None;
    }
    let dirs =
        std::fs::read_to_string(root.join("fixtures/expected/c03_direction_table.json")).ok()?;
    let cols = std::fs::read_to_string(root.join("fixtures/expected/c03_color_table.json")).ok()?;
    Some((dir, dirs.parse().ok()?, cols.parse().ok()?))
}

fn verified(dir: &Path, name: &str) -> VerifiedBytes {
    let input =
        ReadOnlyInput::open(&dir.join(name), DEFAULT_MAX_SOURCE_BYTES).expect("open fixture");
    VerifiedBytes::establish(input)
}

#[test]
#[ignore = "需要本机 artifacts/c03-fixtures；由任务 7.1 执行并记录"]
fn directions_match_expected_table() {
    let Some((dir, table, _)) = fixtures() else {
        return;
    };
    let rows = table["rows"].as_array().expect("rows");
    let limits = Limits::default();
    let mut checked = 0usize;
    for row in rows {
        let tag = row["orientation_tag"].as_u64().map(|v| v as u16);
        for key in ["jpeg", "png"] {
            let name = row[key].as_str().unwrap();
            let bytes = verified(&dir, name);
            let src =
                inspect(&bytes, &limits).unwrap_or_else(|e| panic!("{name}: inspect 失败 {e}"));
            match tag {
                None => {
                    assert_eq!(
                        src.orientation,
                        OrientationState::Missing,
                        "{name} 应报缺失"
                    );
                    continue;
                }
                Some(v) if !(1..=8).contains(&v) => {
                    let e = normalize(&src, &bytes).unwrap_err();
                    assert_eq!(
                        e.code(),
                        IoErrorCode::InvalidOrientation,
                        "{name} 非法方向未报错"
                    );
                    checked += 1;
                    continue;
                }
                Some(v) => {
                    let o = Orientation::from_exif(v).unwrap();
                    assert_eq!(
                        src.orientation,
                        OrientationState::Declared(o),
                        "{name} 方向不符"
                    );
                }
            }
            let want = [
                row["expect_effective_size"][0].as_u64().unwrap() as u32,
                row["expect_effective_size"][1].as_u64().unwrap() as u32,
            ];
            assert_eq!(
                src.effective_size,
                (want[0], want[1]),
                "{name} 有效尺寸不符（方向 {}）",
                tag.unwrap()
            );
            let work =
                normalize(&src, &bytes).unwrap_or_else(|e| panic!("{name}: normalize 失败 {e}"));
            assert_eq!(
                (work.width(), work.height()),
                (want[0], want[1]),
                "{name} 像素网格未校正"
            );
            assert_eq!(
                src.orientation_applied_by,
                AppliedBy::Pending,
                "{name} 应用者未初始化"
            );

            // 地标：按期望表在工作网格取值。
            // PNG 用精确期望；JPEG 是有损的，必须用独立解码后的中位值 + 登记容差，
            // 不能拿编码前的规范像素当 JPEG 的期望（1.3 的口径）。
            let is_png = key == "png";
            for m in row["landmarks"].as_array().unwrap() {
                let cx = m["canonical"][0].as_u64().unwrap() as u32;
                let cy = m["canonical"][1].as_u64().unwrap() as u32;
                let Some(px) = work.pixel(cx, cy) else {
                    continue;
                };
                let exp_key = if is_png {
                    "expect_rgb_png"
                } else {
                    "expect_rgb_jpeg_median"
                };
                let Some(exp) = m[exp_key].as_array() else {
                    continue;
                };
                let exp: Vec<u8> = exp.iter().map(|v| v.as_u64().unwrap() as u8).collect();
                let tol = if is_png {
                    0
                } else {
                    m["jpeg_tolerance_per_channel"].as_u64().unwrap_or(0) as i32
                };
                for ch in 0..3 {
                    // 工作图存的是线性值：与 8-bit 期望比较前必须过 sRGB 编码
                    let got = i32::from(encode_u8(px[ch]));
                    assert!(
                        (got - i32::from(exp[ch])).abs() <= tol,
                        "{name} 地标 {} 通道 {ch}: 得到 {got}，期望 {}（容差 {tol}）",
                        m["id"],
                        exp[ch]
                    );
                }
                checked += 1;
            }
        }
    }
    println!("方向端到端：{checked} 项断言通过");
    assert!(checked > 100, "断言太少，说明有用例没跑到: {checked}");
}

#[test]
#[ignore = "需要本机 artifacts/c03-fixtures；由任务 7.1 执行并记录"]
fn color_declarations_route_per_expectation() {
    let Some((dir, _, table)) = fixtures() else {
        return;
    };
    let limits = Limits::default();

    // 1) 宽色域 PNG：必须识别为 ICC 并真的做转换
    let wide = verified(&dir, "c_wide.png");
    let src = inspect(&wide, &limits).unwrap();
    assert_eq!(src.container, Container::Png);
    assert!(
        matches!(src.color, ColorLabel::Icc { .. }),
        "宽色域应识别为 ICC: {:?}",
        src.color
    );
    let work = normalize(&src, &wide).unwrap();
    let rows = table["color_blocks"].as_array().unwrap();
    let mut converted = 0usize;
    let mut moved = 0usize;
    for row in rows {
        if !row["usable_for_2_code_tolerance"]
            .as_bool()
            .unwrap_or(false)
        {
            continue;
        }
        let xy = row["block_xy"].as_array().unwrap();
        let x = xy[0].as_u64().unwrap() as u32;
        let y = xy[1].as_u64().unwrap() as u32;
        let want = row["expected_srgb_lcms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as u8)
            .collect::<Vec<u8>>();
        let px = work.pixel(x, y).unwrap();
        let got = [0usize, 1, 2].map(|ch| encode_u8(px[ch]));
        for ch in 0..3 {
            assert!(
                (i32::from(got[ch]) - i32::from(want[ch])).abs() <= 2,
                "色块 {:?} 工作值 {got:?} 与独立参考 {want:?} 相差超过 2 码值（通道 {ch}）",
                row["src_rgb"]
            );
        }
        converted += 1;
        let src_rgb = row["src_rgb"].as_array().unwrap();
        if (0..3).any(|ch| {
            (i32::from(got[ch]) - i32::from(src_rgb[ch].as_u64().unwrap() as u8)).abs() >= 8
        }) {
            moved += 1;
        }
    }
    assert!(converted >= 4, "可比对的 strict 色块太少: {converted}");
    assert!(
        moved >= 1,
        "没有任何色块因转换移动 ≥8 码值 → 可能只重贴了标签"
    );

    // 2) 异常声明一律拒绝进入工作空间
    for (file, why) in [
        ("c_conflicting.png", "iCCP+sRGB 冲突"),
        ("c_corrupt_icc.png", "iCCP 损坏"),
        ("c_truncated_icc.png", "iCCP 截断"),
        ("c_gamma_chrm_only.png", "仅 gAMA/cHRM"),
    ] {
        let bytes = verified(&dir, file);
        let src = inspect(&bytes, &limits).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(
            !src.color.is_actionable(),
            "{file}（{why}）被当成可继续: {:?}",
            src.color
        );
        let e = normalize(&src, &bytes).unwrap_err();
        assert!(
            matches!(
                e.code(),
                IoErrorCode::UnsupportedColor | IoErrorCode::Corrupt
            ),
            "{file} 错误码不符: {e}"
        );
        // 且绝不能被归到"无声明按 sRGB 假设"那一类
        assert!(
            !matches!(src.color, ColorLabel::AssumedSrgb),
            "{file} 被归成了无声明"
        );
    }

    // 3) 无声明 → assumed_srgb 诊断，可继续
    let und = verified(&dir, "c_undeclared.png");
    let src = inspect(&und, &limits).unwrap();
    assert_eq!(src.color, ColorLabel::AssumedSrgb);
    assert!(normalize(&src, &und).is_ok());

    // 4) 16-bit PNG：工作缓冲里相邻级差仍可区分（V06）
    let g16 = verified(&dir, "c_16bit_gray.png");
    let src = inspect(&g16, &limits).unwrap();
    let work = normalize(&src, &g16).unwrap();
    let mut distinct = 0usize;
    for x in 1..8u32 {
        if work.pixel(x, 0).unwrap()[0] != work.pixel(x - 1, 0).unwrap()[0] {
            distinct += 1;
        }
    }
    assert!(
        distinct >= 5,
        "16-bit 相邻级差只有 {distinct}/7 可区分，疑似先降到 8-bit"
    );
}
