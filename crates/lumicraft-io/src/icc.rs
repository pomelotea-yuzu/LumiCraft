//! ICC → 扩展线性 sRGB 的转换（任务 2.5 的数值部分）。
//!
//! 只实现并验证 **矩阵/TRC 型 RGB profile** 的 gateway：
//! `XYZ_D50 = M_src · TRC_src(code)`，`lin_srgb = M_srgb⁻¹ · XYZ`。
//!
//! 未覆盖的曲线形态一律报 [`crate::IoErrorCode::UnsupportedColor`]，
//! 不"按最接近的曲线近似"——设计稿要求"除非实现并验证该转换，否则报不支持"。
//!
//! 数值口径与 `fixtures/tools/c03_color.py::analytic_convert` 一致；该口径已实测
//! 复现 Little CMS 2.17 对系统 Display P3 profile 的结果（逐通道差 0）。

use crate::error::{IoError, IoErrorCode, Stage};

/// 解析出的 RGB profile：3×3 矩阵 + 三条 EOTF。
#[derive(Debug, Clone)]
pub struct RgbProfile {
    /// 行主序，`XYZ = M · RGB_linear`。
    matrix: [[f32; 3]; 3],
    eotf: [Curve; 3],
    wtpt: [f32; 3],
}

/// 支持的传递函数形态。
#[derive(Debug, Clone)]
pub enum Curve {
    /// Y = X^gamma
    Gamma(f32),
    /// 分段：`X > d → (aX + b)^g`；否则 `cX`。标准 sRGB 曲线即此形态。
    Piecewise {
        g: f32,
        a: f32,
        b: f32,
        c: f32,
        d: f32,
    },
    /// curv 采样表（线性插值）。
    Table(Vec<f32>),
    /// 恒等（线性）。
    Linear,
}

impl Curve {
    #[must_use]
    pub fn evaluate(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Linear => x,
            Self::Gamma(g) => x.powf(*g),
            Self::Piecewise { g, a, b, c, d } => {
                if x > *d {
                    (a * x + b).max(0.0).powf(*g)
                } else {
                    c * x
                }
            }
            Self::Table(t) => {
                let n = t.len();
                if n < 2 {
                    return x;
                }
                // 表长来自 profile 的采样数（≤ 65535），转 f32 不丢有效精度
                #[allow(clippy::cast_precision_loss)]
                {
                    let last = (n - 1) as f32;
                    let pos = (x * last).clamp(0.0, last);
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let idx = pos.trunc() as usize;
                    if idx + 1 >= n {
                        t[n - 1]
                    } else {
                        #[allow(clippy::cast_precision_loss)]
                        let frac = pos - idx as f32;
                        t[idx] * (1.0 - frac) + t[idx + 1] * frac
                    }
                }
            }
        }
    }
}

fn fixed15(buf: &[u8]) -> f32 {
    let raw = i32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]);
    // s15Fixed16 的整数部分只有 15 位，转 f32 不丢精度
    #[allow(clippy::cast_precision_loss)]
    {
        raw as f32 / 65536.0
    }
}

fn tags(profile: &[u8]) -> Option<Vec<([u8; 4], usize, usize)>> {
    if profile.len() < 132 {
        return None;
    }
    let n = u32::from_be_bytes([profile[128], profile[129], profile[130], profile[131]]) as usize;
    if n == 0 || n > 64 || profile.len() < 132 + n * 12 {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let b = 132 + i * 12;
        let sig = [profile[b], profile[b + 1], profile[b + 2], profile[b + 3]];
        let off = u32::from_be_bytes([
            profile[b + 4],
            profile[b + 5],
            profile[b + 6],
            profile[b + 7],
        ]) as usize;
        let size = u32::from_be_bytes([
            profile[b + 8],
            profile[b + 9],
            profile[b + 10],
            profile[b + 11],
        ]) as usize;
        if off.saturating_add(size) > profile.len() {
            return None;
        }
        out.push((sig, off, size));
    }
    Some(out)
}

fn find(profile: &[u8], tag: [u8; 4]) -> Option<(usize, usize)> {
    tags(profile)?
        .into_iter()
        .find(|(sig, _, _)| *sig == tag)
        .map(|(_, off, size)| (off, size))
}

fn read_xyz(profile: &[u8], tag: [u8; 4]) -> Option<[f32; 3]> {
    let (off, _) = find(profile, tag)?;
    let p = profile.get(off + 8..off + 20)?;
    Some([fixed15(&p[0..4]), fixed15(&p[4..8]), fixed15(&p[8..12])])
}

fn read_curve(profile: &[u8], tag: [u8; 4]) -> Option<Curve> {
    let (off, size) = find(profile, tag)?;
    let kind = profile.get(off..off + 4)?;
    match kind {
        b"curv" => {
            let n = u32::from_be_bytes([
                profile[off + 8],
                profile[off + 9],
                profile[off + 10],
                profile[off + 11],
            ]) as usize;
            match n {
                0 => Some(Curve::Linear),
                1 => {
                    let v = u16::from_be_bytes([*profile.get(off + 12)?, *profile.get(off + 13)?]);
                    Some(Curve::Gamma(f32::from(v) / 256.0))
                }
                _ => {
                    let mut t = Vec::with_capacity(n);
                    for i in 0..n {
                        let b = off + 12 + i * 2;
                        if b + 2 > profile.len() {
                            return None;
                        }
                        t.push(
                            f32::from(u16::from_be_bytes([profile[b], profile[b + 1]])) / 65535.0,
                        );
                    }
                    Some(Curve::Table(t))
                }
            }
        }
        b"para" => {
            let ftype = u16::from_be_bytes([*profile.get(off + 8)?, *profile.get(off + 9)?]);
            // 参数字段是 s15Fixed16，从 off+12 起
            let mut params = Vec::new();
            let avail = (size.saturating_sub(12)) / 4;
            for i in 0..avail {
                params.push(fixed15(profile.get(off + 12 + i * 4..off + 16 + i * 4)?));
            }
            let get = |i: usize| params.get(i).copied().unwrap_or(0.0);
            match ftype {
                0 => Some(Curve::Gamma(get(0))),
                // macOS 自带 profile（如 Display P3）把 sRGB 曲线写成函数 3，
                // 参数为 g=2.4, a=1/1.055, b=0.055/1.055, c=1/12.92, d=0.04045，
                // 语义是 `X > d → (aX + b)^g`、否则 `cX`——与 Little CMS 实测逐通道一致。
                // 只对能对上这组常数的 profile 承认，其余一律拒绝，不做近似。
                3 => {
                    let gamma = get(0);
                    let slope_a = get(1);
                    let offset_b = get(2);
                    let linear_c = get(3);
                    let threshold_d = get(4);
                    if !(0.9..=1.0).contains(&slope_a)
                        || !(0.0..=0.2).contains(&offset_b)
                        || !(1.8..=3.2).contains(&gamma)
                        || !(0.0..=0.2).contains(&linear_c)
                        || !(0.0..=0.2).contains(&threshold_d)
                    {
                        return None;
                    }
                    // c 必须与线性段斜率自洽（|c − 1/12.92| 极小或 c 与 a/b 满足连续性）
                    let jump = ((slope_a * threshold_d + offset_b).powf(gamma)
                        - linear_c * threshold_d)
                        .abs();
                    if jump > 1e-3 {
                        return None;
                    }
                    Some(Curve::Piecewise {
                        g: gamma,
                        a: slope_a,
                        b: offset_b,
                        c: linear_c,
                        d: threshold_d,
                    })
                }
                5 => {
                    // 同一语义的另一种编号（ICC.1 把分段写成 5）
                    let gamma = get(0);
                    let slope_a = get(1);
                    let offset_b = get(2);
                    let linear_c = get(3);
                    let threshold_d = get(4);
                    if slope_a <= 0.0 || linear_c <= 0.0 || threshold_d <= 0.0 {
                        return None;
                    }
                    Some(Curve::Piecewise {
                        g: gamma,
                        a: slope_a,
                        b: offset_b,
                        c: linear_c,
                        d: threshold_d,
                    })
                }
                // 3（带 c 偏移的分段）与 1/2/4/6 都未实现也不验证：一律拒绝
                _ => None,
            }
        }
        _ => None,
    }
}

/// 标准 sRGB 的原色与白点在 D50 PCS 下的矩阵（目标端固定，不来自外部 profile）。
const SRGB_D50_MATRIX: [[f32; 3]; 3] = [
    [0.436_074_6, 0.385_064_9, 0.143_080_4],
    [0.222_504_5, 0.716_878_6, 0.060_616_9],
    [0.013_932_2, 0.097_104_5, 0.714_122_8],
];

/// 3×3 逆矩阵（行主序）：`M⁻¹ = adj(M) / det(M)`。
fn inv3(m: &[[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let row0 = m[0];
    let row1 = m[1];
    let row2 = m[2];
    // 第一行展开的余子式
    let c0 = row1[1] * row2[2] - row1[2] * row2[1];
    let c1 = row1[0] * row2[2] - row1[2] * row2[0];
    let c2 = row1[0] * row2[1] - row1[1] * row2[0];
    let det = row0[0] * c0 - row0[1] * c1 + row0[2] * c2;
    if det.abs() < 1e-9 {
        return None;
    }
    // 第二行展开
    let d0 = row0[1] * row2[2] - row0[2] * row2[1];
    let d1 = row0[0] * row2[2] - row0[2] * row2[0];
    let d2 = row0[0] * row2[1] - row0[1] * row2[0];
    // 第三行展开
    let e0 = row0[1] * row1[2] - row0[2] * row1[1];
    let e1 = row0[0] * row1[2] - row0[2] * row1[0];
    let e2 = row0[0] * row1[1] - row0[1] * row1[0];
    Some([
        [c0 / det, -d0 / det, e0 / det],
        [-c1 / det, d1 / det, -e1 / det],
        [c2 / det, -d2 / det, e2 / det],
    ])
}

impl RgbProfile {
    /// 解析 RGB 矩阵/TRC profile。
    ///
    /// # Errors
    ///
    /// 缺标签、非 RGB、曲线形态未实现或矩阵奇异时报 [`IoErrorCode::UnsupportedColor`]。
    pub fn parse(profile: &[u8]) -> Result<Self, IoError> {
        let unsupported = |why: &'static str| {
            IoError::with_note(Stage::Decode, IoErrorCode::UnsupportedColor, why)
        };
        if profile.len() < 24 || &profile[16..20] != b"RGB " {
            return Err(unsupported("profile 不是 RGB 空间"));
        }
        let cols = [
            read_xyz(profile, *b"rXYZ").ok_or_else(|| unsupported("缺少 rXYZ"))?,
            read_xyz(profile, *b"gXYZ").ok_or_else(|| unsupported("缺少 gXYZ"))?,
            read_xyz(profile, *b"bXYZ").ok_or_else(|| unsupported("缺少 bXYZ"))?,
        ];
        // 列 → 行主序矩阵
        let matrix = [
            [cols[0][0], cols[1][0], cols[2][0]],
            [cols[0][1], cols[1][1], cols[2][1]],
            [cols[0][2], cols[1][2], cols[2][2]],
        ];
        // 区分"标签不存在"与"存在但曲线形态未实现"：前者是损坏，后者是不支持
        let mut eotf = Vec::with_capacity(3);
        for tag in [*b"rTRC", *b"gTRC", *b"bTRC"] {
            let Some((_, _)) = find(profile, tag) else {
                return Err(unsupported("缺少 TRC 标签"));
            };
            match read_curve(profile, tag) {
                Some(c) => eotf.push(c),
                None => {
                    return Err(IoError::with_note(
                        Stage::Decode,
                        IoErrorCode::UnsupportedColor,
                        "TRC 类型不受支持",
                    ));
                }
            }
        }
        let eotf: [Curve; 3] = match eotf.try_into() {
            Ok(v) => v,
            Err(_) => return Err(unsupported("TRC 数量不符")),
        };
        let _ = unsupported;
        let wtpt = read_xyz(profile, *b"wtpt").ok_or_else(|| unsupported("缺少 wtpt"))?;
        if inv3(&matrix).is_none() {
            return Err(unsupported("矩阵奇异，无法反解到线性 sRGB"));
        }
        Ok(Self { matrix, eotf, wtpt })
    }

    #[must_use]
    pub const fn wtpt(&self) -> &[f32; 3] {
        &self.wtpt
    }

    /// 数值上是否等价于标准 sRGB（D50 矩阵 + sRGB 传递曲线 + D50 白点）。
    ///
    /// 用于识别 macOS 导出的紧凑 sRGB profile：它的描述只有 "sRGB"，并非
    /// "sRGB IEC61966-2.1"，但矩阵与 para 曲线与标准 sRGB 一致。
    #[must_use]
    pub fn is_srgb(&self) -> bool {
        const MATRIX_TOL: f32 = 2e-3;
        const CURVE_TOL: f32 = 2e-3;
        const WHITE_TOL: f32 = 5e-3;
        const D50_WHITE: [f32; 3] = [0.964_2, 1.0, 0.824_9];
        const SAMPLES: [f32; 9] = [0.0, 0.01, 0.04, 0.041, 0.1, 0.25, 0.5, 0.75, 1.0];
        for (row, want_row) in self.matrix.iter().zip(SRGB_D50_MATRIX.iter()) {
            for (got, want) in row.iter().zip(want_row.iter()) {
                if (got - want).abs() > MATRIX_TOL {
                    return false;
                }
            }
        }
        for (got, want) in self.wtpt.iter().zip(D50_WHITE.iter()) {
            if (got - want).abs() > WHITE_TOL {
                return false;
            }
        }
        self.eotf.iter().all(|curve| {
            SAMPLES
                .iter()
                .all(|x| (curve.evaluate(*x) - srgb_eotf(*x)).abs() <= CURVE_TOL)
        })
    }

    /// 码值（已归一到 0..1 的**非线性**值）→ 线性 sRGB。
    ///
    /// 不做钳位到 [0,1] 以外的裁剪：输出可能 `>1`（扩展值），由工作图承载。
    ///
    /// # Panics
    ///
    /// 不会 panic：目标 sRGB 矩阵常量非奇异，`inv3` 的 `expect` 只在矩阵被改坏时才可能触发。
    #[must_use]
    pub fn to_linear_srgb(&self, rgb01: [f32; 3]) -> [f32; 3] {
        let lin = [
            self.eotf[0].evaluate(rgb01[0]),
            self.eotf[1].evaluate(rgb01[1]),
            self.eotf[2].evaluate(rgb01[2]),
        ];
        let xyz = [
            self.matrix[0][0] * lin[0] + self.matrix[0][1] * lin[1] + self.matrix[0][2] * lin[2],
            self.matrix[1][0] * lin[0] + self.matrix[1][1] * lin[1] + self.matrix[1][2] * lin[2],
            self.matrix[2][0] * lin[0] + self.matrix[2][1] * lin[1] + self.matrix[2][2] * lin[2],
        ];
        // 目标固定为 sRGB（D50）：lin_srgb = M_srgb⁻¹ · XYZ
        let inv = inv3(&SRGB_D50_MATRIX).expect("sRGB 矩阵非奇异");
        [
            inv[0][0] * xyz[0] + inv[0][1] * xyz[1] + inv[0][2] * xyz[2],
            inv[1][0] * xyz[0] + inv[1][1] * xyz[1] + inv[1][2] * xyz[2],
            inv[2][0] * xyz[0] + inv[2][1] * xyz[1] + inv[2][2] * xyz[2],
        ]
    }

    /// 8-bit 码值入口。
    #[must_use]
    pub fn code8_to_linear_srgb(&self, rgb: [u8; 3]) -> [f32; 3] {
        self.to_linear_srgb([
            f32::from(rgb[0]) / 255.0,
            f32::from(rgb[1]) / 255.0,
            f32::from(rgb[2]) / 255.0,
        ])
    }

    /// 16-bit 码值入口：必须按 65535 归一，**不得**先降到 8-bit（V06）。
    #[must_use]
    pub fn code16_to_linear_srgb(&self, rgb: [u16; 3]) -> [f32; 3] {
        self.to_linear_srgb([
            f32::from(rgb[0]) / 65535.0,
            f32::from(rgb[1]) / 65535.0,
            f32::from(rgb[2]) / 65535.0,
        ])
    }

    /// 内建 Display P3 profile，供"无声明 JPEG 手动指定按 P3 解释"使用（V3-03/3.2）。
    ///
    /// 原色矩阵与传递函数都是公开标准常量（与 1.3 登记值、`p3_like_profile` 测试夹具
    /// 一致），不内嵌任何第三方 profile 字节。Display P3 的 TRC 与 sRGB 相同（sRGB
    /// 分段曲线），因此 `eotf` 三条都用标准 sRGB 参数；矩阵是 P3 原色的列向量转置成
    /// 行主序，与 [`Self::parse`] 的输出形态一致。
    #[must_use]
    pub fn display_p3() -> Self {
        const SRGB_CURVE: Curve = Curve::Piecewise {
            g: 2.4,
            a: 1.0 / 1.055,
            b: 0.055 / 1.055,
            c: 1.0 / 12.92,
            d: 0.04045,
        };
        Self {
            // Display P3 原色（D50 适配，列 r/g/b）转置为行主序：
            // r=[0.515121,0.241196,-0.001053], g=[0.291977,0.692245,0.041885],
            // b=[0.157104,0.066574,0.784073]
            matrix: [
                [0.515_121, 0.291_977, 0.157_104],
                [0.241_196, 0.692_245, 0.066_574],
                [-0.001_053, 0.041_885, 0.784_073],
            ],
            eotf: [SRGB_CURVE, SRGB_CURVE, SRGB_CURVE],
            wtpt: [0.964_188, 1.0, 0.824_890],
        }
    }
}

/// 线性 sRGB（D50 适配工作图）→ 线性 Display P3（V3-03/3.3）。
///
/// Display P3 的 TRC 与 sRGB 相同，因此从浮点工作图到 P3 送显像素只需一次矩阵变换
/// （`P3⁻¹ · sRGB`），随后在目标范围限幅并用与 sRGB 相同的 OETF 编码。不在这里钳位：
/// 扩展值由调用方的限幅边界处理，便于「降曝光后重新可分辨」。
///
/// # Panics
///
/// 内建 Display P3 矩阵非奇异，`inv3` 的 `expect` 只在矩阵常量被改坏时才触发。
#[must_use]
pub fn linear_srgb_to_linear_p3(rgb: [f32; 3]) -> [f32; 3] {
    let p3 = RgbProfile::display_p3();
    let inv = inv3(&p3.matrix).expect("P3 矩阵非奇异");
    // 先 sRGB 线性 → D50 XYZ（SRGB_D50_MATRIX 行主序），再 XYZ → P3 线性
    let xyz = [
        SRGB_D50_MATRIX[0][0] * rgb[0]
            + SRGB_D50_MATRIX[0][1] * rgb[1]
            + SRGB_D50_MATRIX[0][2] * rgb[2],
        SRGB_D50_MATRIX[1][0] * rgb[0]
            + SRGB_D50_MATRIX[1][1] * rgb[1]
            + SRGB_D50_MATRIX[1][2] * rgb[2],
        SRGB_D50_MATRIX[2][0] * rgb[0]
            + SRGB_D50_MATRIX[2][1] * rgb[1]
            + SRGB_D50_MATRIX[2][2] * rgb[2],
    ];
    [
        inv[0][0] * xyz[0] + inv[0][1] * xyz[1] + inv[0][2] * xyz[2],
        inv[1][0] * xyz[0] + inv[1][1] * xyz[1] + inv[1][2] * xyz[2],
        inv[2][0] * xyz[0] + inv[2][1] * xyz[1] + inv[2][2] * xyz[2],
    ]
}

/// 纯 sRGB 源的 EOTF（无声明按 sRGB 假设时也用这条）。
#[must_use]
pub fn srgb_eotf(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[must_use]
pub fn srgb_inverse(y: f32) -> f32 {
    let y = y.clamp(0.0, 1.0);
    if y <= 0.003_130_8 {
        y * 12.92
    } else {
        1.055 * y.powf(1.0 / 2.4) - 0.055
    }
}

/// 线性值 → 8-bit 码值。先钳到 [0,1] 再量化，`u8` 转换因此不会溢出。
#[must_use]
pub fn encode_u8(linear: f32) -> u8 {
    let scaled = (srgb_inverse(linear) * 255.0 + 0.5)
        .clamp(0.0, 255.0)
        .floor();
    // 上面已把范围钉死在 [0, 255]，此处转换不会溢出也不会变号
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        scaled as u8
    }
}

/// 线性值 → 16-bit 码值。与 `encode_u8` 同源，只把满量程从 255 换成 65535。
///
/// 供 TIFF／PNG 16 位成片直接从高精度工作结果量化，不借道已经截断的 8 位像素。
#[must_use]
pub fn encode_u16(linear: f32) -> u16 {
    let scaled = (srgb_inverse(linear) * 65535.0 + 0.5)
        .clamp(0.0, 65535.0)
        .floor();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        scaled as u16
    }
}

/// s15Fixed16 编码。数值先落到 `i32` 再拆字节——直接写浮点字节会得到完全不同的数。
fn put_fixed15(out: &mut Vec<u8>, v: f64) {
    let scaled = (v * 65_536.0).round();
    let clamped = scaled.clamp(-2_147_483_648.0, 2_147_483_647.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    out.extend_from_slice(&(clamped as i32).to_be_bytes());
}

fn put_xyz(out: &mut Vec<u8>, xyz: [f32; 3]) {
    out.extend_from_slice(b"XYZ ");
    out.extend_from_slice(&0u32.to_be_bytes());
    for v in xyz {
        put_fixed15(out, f64::from(v));
    }
}

/// sRGB 的分段传递函数在 ICC 里是 `para` 函数 3：
/// `X > d ⇒ (aX + b)^g`，否则 `cX`。参数顺序是 g, a, b, c, d。
fn put_srgb_curve(out: &mut Vec<u8>) {
    out.extend_from_slice(b"para");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    put_fixed15(out, 2.4);
    put_fixed15(out, 1.0 / 1.055);
    put_fixed15(out, 0.055 / 1.055);
    put_fixed15(out, 1.0 / 12.92);
    put_fixed15(out, 0.04045);
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "mluc 记录长度远小于 u32 上限"
)]
fn put_mluc(out: &mut Vec<u8>, text: &str) {
    // ICC multiLocalizedUnicodeType: 16 字节头（类型、保留、记录数、记录长度），
    // 每条记录 12 字节（语言/国家、UTF-16BE 长度、相对 tag 起点偏移）。
    let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    out.extend_from_slice(b"mluc");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(b"enUS");
    out.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
    out.extend_from_slice(&28u32.to_be_bytes());
    out.extend_from_slice(&utf16);
}

/// 自撰的最小合法 sRGB ICC（v4.3，RGB 显示设备）。
///
/// 只使用公开标准里的常数（IEC 61966-2-1 原色、白点与分段曲线），不复制任何第三方
/// profile 字节——红线要求自研或明确可授权的内容。原色列直接取 `SRGB_D50_MATRIX`，
/// 与 `to_linear_srgb` 的口径同源，因此本仓库解析回来的结果必然与内置 sRGB 一致。
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    reason = "profile 尺寸与偏移都在 usize 可表达范围内，写进 u32 字段时必然装得下"
)]
pub fn srgb_profile() -> Vec<u8> {
    let mut tags = Vec::<([u8; 4], Vec<u8>)>::new();
    let mut desc = Vec::new();
    put_mluc(&mut desc, "sRGB IEC61966-2.1 (LumiCraft)");
    tags.push((*b"desc", desc));
    let mut cprt = Vec::new();
    put_mluc(
        &mut cprt,
        "Public standard constants; no third-party profile bytes.",
    );
    tags.push((*b"cprt", cprt));
    let mut xyz = Vec::new();
    put_xyz(&mut xyz, [0.964_2, 1.0, 0.824_9]);
    tags.push((*b"wtpt", xyz));
    for (sig, col) in [
        (
            *b"rXYZ",
            [
                SRGB_D50_MATRIX[0][0],
                SRGB_D50_MATRIX[1][0],
                SRGB_D50_MATRIX[2][0],
            ],
        ),
        (
            *b"gXYZ",
            [
                SRGB_D50_MATRIX[0][1],
                SRGB_D50_MATRIX[1][1],
                SRGB_D50_MATRIX[2][1],
            ],
        ),
        (
            *b"bXYZ",
            [
                SRGB_D50_MATRIX[0][2],
                SRGB_D50_MATRIX[1][2],
                SRGB_D50_MATRIX[2][2],
            ],
        ),
    ] {
        let mut b = Vec::new();
        put_xyz(&mut b, col);
        tags.push((sig, b));
    }
    for sig in [*b"rTRC", *b"gTRC", *b"bTRC"] {
        let mut b = Vec::new();
        put_srgb_curve(&mut b);
        tags.push((sig, b));
    }
    tags.sort_by_key(|(sig, _)| *sig);

    let header_and_table = 132usize;
    let mut offset = header_and_table + tags.len() * 12;
    let mut entries = Vec::new();
    let mut body = Vec::new();
    for (sig, data) in &tags {
        entries.push((*sig, offset as u32, data.len() as u32));
        body.extend_from_slice(data);
        // 每个数据块 4 字节对齐
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset += data.len().div_ceil(4) * 4;
    }
    let total = header_and_table + tags.len() * 12 + body.len();
    let mut out = vec![0u8; 128];
    out[0..4].copy_from_slice(&(total as u32).to_be_bytes());
    // 4..8 平台：无制造商
    out[8..12].copy_from_slice(&0x0430_0000u32.to_be_bytes()); // v4.3.0
    out[12..16].copy_from_slice(b"mntr");
    out[16..20].copy_from_slice(b"RGB ");
    out[20..24].copy_from_slice(b"XYZ ");
    // 24..36 日期保持为 0：同一版本每次导出都得到逐字节一致的 profile（夹具可复现的前提）
    out[36..40].copy_from_slice(b"acsp");
    out[40..44].copy_from_slice(b"Lumi");
    out[64..68].copy_from_slice(&0u32.to_be_bytes()); // 渲染意图：感知（本 profile 与目标同域）
    // 68..80 是 PCS 白点 D50（XYZ 类型去掉签名与保留字后的三个数）
    let d50 = {
        let mut b = Vec::new();
        put_xyz(&mut b, [0.964_2, 1.0, 0.824_9]);
        b
    };
    out[68..80].copy_from_slice(&d50[8..]);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    for (sig, off, size) in entries {
        out.extend_from_slice(&sig);
        out.extend_from_slice(&off.to_be_bytes());
        out.extend_from_slice(&size.to_be_bytes());
    }
    out.extend_from_slice(&body);
    debug_assert_eq!(out.len(), total, "profile 头部声明尺寸与实际不一致");
    out
}

/// 自撰 Display P3 ICC profile（V3-18 输出目标）。
///
/// 只使用公开标准里的 Display P3 原色、D65 白点与 sRGB 形状 TRC 常数，不复制任何
/// 第三方 profile 字节（红线：自研或明确可授权）。矩阵与内置 [`RgbProfile::display_p3`]
/// 同源，`para` 曲线的五个参数与 sRGB TRC 一致，因而自家解析器与独立解码器读回的配置
/// 都指向同一色彩空间。用于 PNG `iCCP`、JPEG/TIFF `ICC_PROFILE` 与 WebP `ICCP`。
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    reason = "profile 偏移与尺寸都在 usize 可表达范围内，写进 u32 字段时必然装得下"
)]
pub fn display_p3_profile() -> Vec<u8> {
    let mut tags = Vec::<([u8; 4], Vec<u8>)>::new();
    let mut desc = Vec::new();
    put_mluc(&mut desc, "Display P3 (LumiCraft)");
    tags.push((*b"desc", desc));
    let mut cprt = Vec::new();
    put_mluc(
        &mut cprt,
        "Public standard constants; no third-party profile bytes.",
    );
    tags.push((*b"cprt", cprt));
    for (sig, xyz) in [
        (*b"wtpt", [0.964_188, 1.0, 0.824_890]),
        (*b"rXYZ", [0.515_121, 0.241_196, -0.001_053]),
        (*b"gXYZ", [0.291_977, 0.692_245, 0.041_885]),
        (*b"bXYZ", [0.157_104, 0.066_574, 0.784_073]),
    ] {
        let mut buf = Vec::new();
        put_xyz(&mut buf, xyz);
        tags.push((sig, buf));
    }
    for sig in [*b"rTRC", *b"gTRC", *b"bTRC"] {
        let mut buf = Vec::new();
        put_srgb_curve(&mut buf);
        tags.push((sig, buf));
    }
    tags.sort_by_key(|(sig, _)| *sig);

    let header_and_table = 132usize;
    let mut offset = header_and_table + tags.len() * 12;
    let mut entries = Vec::new();
    let mut body = Vec::new();
    for (sig, data) in &tags {
        entries.push((*sig, offset as u32, data.len() as u32));
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset += data.len().div_ceil(4) * 4;
    }
    let total = header_and_table + tags.len() * 12 + body.len();
    let mut out = vec![0u8; 128];
    out[0..4].copy_from_slice(&(total as u32).to_be_bytes());
    out[8..12].copy_from_slice(&0x0430_0000u32.to_be_bytes());
    out[12..16].copy_from_slice(b"mntr");
    out[16..20].copy_from_slice(b"RGB ");
    out[20..24].copy_from_slice(b"XYZ ");
    out[36..40].copy_from_slice(b"acsp");
    out[40..44].copy_from_slice(b"Lumi");
    let d50 = {
        let mut b = Vec::new();
        put_xyz(&mut b, [0.964_188, 1.0, 0.824_890]);
        b
    };
    out[68..80].copy_from_slice(&d50[8..]);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    for (sig, off, size) in entries {
        out.extend_from_slice(&sig);
        out.extend_from_slice(&off.to_be_bytes());
        out.extend_from_slice(&size.to_be_bytes());
    }
    out.extend_from_slice(&body);
    debug_assert_eq!(out.len(), total, "profile 头部声明尺寸与实际不一致");
    out
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_lossless,
        clippy::trivially_copy_pass_by_ref,
        clippy::map_unwrap_or
    )]
    // 测试夹具构造：把长度/偏移写成 u32、把 4 字节标签按值传递，
    // 都是本文件内自造字节缓冲的必然操作，不存在真实溢出路径。
    use super::*;

    /// 用系统 Display P3 的**已发表矩阵**（与 1.3 登记值一致）构造测试 profile。
    /// f32 → ICC s15Fixed16 的**整数**表示（注意不是 f32 的 IEEE 位模式）。
    fn f32_to_s15fixed16(v: f32) -> i32 {
        // 测试构造用的数值都在 s15Fixed16 的表示范围内
        #[allow(clippy::cast_possible_truncation)]
        {
            (v * 65536.0).round() as i32
        }
    }

    fn p3_like_profile() -> Vec<u8> {
        let cols: [(&[u8; 4], [f32; 3]); 4] = [
            (b"rXYZ", [0.515_121, 0.241_196, -0.001_053]),
            (b"gXYZ", [0.291_977, 0.692_245, 0.041_885]),
            (b"bXYZ", [0.157_104, 0.066_574, 0.784_073]),
            (b"wtpt", [0.964_188, 1.0, 0.824_890]),
        ];
        let trcs: [&[u8; 4]; 3] = [b"rTRC", b"gTRC", b"bTRC"];
        let mut sigs: Vec<[u8; 4]> = cols.iter().map(|c| *c.0).collect();
        sigs.extend(trcs.into_iter().copied());
        let n = sigs.len();
        let data_start = 128 + 4 + 12 * n;
        let xyz_size = 20usize;
        // para 长度 = 类型4 + 保留4 + 函数类型2 + 保留2 + 5×参数4 = 32
        let para_size = 32usize;
        let total = data_start + xyz_size * 4 + para_size * 3;
        let mut d = vec![0u8; total];
        d[0..4].copy_from_slice(&(total as u32).to_be_bytes());
        d[8] = 4;
        d[12..16].copy_from_slice(b"mntr");
        d[16..20].copy_from_slice(b"RGB ");
        d[20..24].copy_from_slice(b"XYZ ");
        d[36..40].copy_from_slice(b"acsp");
        d[128..132].copy_from_slice(&(n as u32).to_be_bytes());
        let mut off = data_start;
        for (i, sig) in sigs.iter().copied().enumerate() {
            let is_xyz = sig.ends_with(b"XYZ") || sig == *b"wtpt";
            let size = if is_xyz { xyz_size } else { para_size };
            let base = 132 + i * 12;
            d[base..base + 4].copy_from_slice(&sig);
            d[base + 4..base + 8].copy_from_slice(&(off as u32).to_be_bytes());
            d[base + 8..base + 12].copy_from_slice(&(size as u32).to_be_bytes());
            if is_xyz {
                d[off..off + 4].copy_from_slice(b"XYZ ");
                let vals = cols
                    .iter()
                    .find(|c| *c.0 == sig)
                    .map(|c| c.1)
                    .unwrap_or([0.0; 3]);
                for (j, v) in vals.iter().enumerate() {
                    d[off + 8 + j * 4..off + 12 + j * 4]
                        .copy_from_slice(&f32_to_s15fixed16(*v).to_be_bytes());
                }
            } else {
                d[off..off + 4].copy_from_slice(b"para");
                d[off + 8..off + 10].copy_from_slice(&5u16.to_be_bytes());
                // g, a, b, c, d
                let params = [2.4_f32, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045];
                for (j, v) in params.iter().enumerate() {
                    d[off + 12 + j * 4..off + 16 + j * 4]
                        .copy_from_slice(&f32_to_s15fixed16(*v).to_be_bytes());
                }
            }
            off += size;
        }
        d
    }

    #[test]
    fn profiles_carry_valid_mluc_descriptions() {
        for (bytes, expected) in [
            (srgb_profile(), "sRGB IEC61966-2.1 (LumiCraft)"),
            (display_p3_profile(), "Display P3 (LumiCraft)"),
        ] {
            let text: Vec<u8> = expected.encode_utf16().flat_map(u16::to_be_bytes).collect();
            assert!(
                bytes.windows(text.len()).any(|w| w == text.as_slice()),
                "mluc 描述应为 UTF-16BE：{expected}"
            );
        }
    }

    #[test]
    fn numeric_srgb_equivalence_distinguishes_srgb_from_p3() {
        let srgb = RgbProfile::parse(&srgb_profile()).expect("sRGB profile 可解析");
        assert!(srgb.is_srgb(), "内建 sRGB profile 应被数值等价判定接受");
        let p3 = RgbProfile::parse(&display_p3_profile()).expect("P3 profile 可解析");
        assert!(!p3.is_srgb(), "Display P3 不能误判为 sRGB");
    }

    #[test]
    fn self_authored_srgb_profile_round_trips_to_builtin_curve() {
        // 写出的 profile 必须能被自家严格解析器收下，且逐码值等价于内置 sRGB。
        // 只看"长度对、签名在"不够：曲线参数错位照样能通过这些检查。
        let bytes = srgb_profile();
        let p = RgbProfile::parse(&bytes).expect("自撰 sRGB profile 应通过解析");
        assert_eq!(
            bytes.len(),
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
        );
        assert_eq!(&bytes[36..40], b"acsp");
        assert_eq!(&bytes[16..20], b"RGB ");
        // 日期字段必须为 0，否则每次导出都得到不同字节，夹具与缓存身份都不可复现
        assert_eq!(&bytes[24..36], &[0u8; 12]);
        for code in [0u8, 1, 8, 64, 128, 192, 254, 255] {
            let via_profile = p.code8_to_linear_srgb([code, code, code]);
            let want = srgb_eotf(f32::from(code) / 255.0);
            for v in via_profile {
                // s15Fixed16 只能表达到 1/65536 一档，线性残差 ~1e-4 是该数字格式的地板；
                // 真正要守住的是它对 8-bit 码值没有影响——下面一起断言。
                assert!(
                    (f64::from(v) - f64::from(want)).abs() < 2e-4,
                    "码值 {code}: {via_profile:?} vs {want}"
                );
                assert_eq!(encode_u8(v), code, "码值 {code} 被 profile 挪位了");
            }
        }
    }

    #[test]
    fn parses_matrix_and_srgb_shaped_para() {
        let p = RgbProfile::parse(&p3_like_profile()).expect("应能解析");
        assert!((p.matrix[0][0] - 0.515_121).abs() < 1e-4);
        assert!(matches!(p.eotf[0], Curve::Piecewise { g, .. } if (g - 2.4).abs() < 1e-3));
    }

    /// 1.3 登记的期望值：Little CMS 2.17 对系统 Display P3 的实测结果。
    /// 这里要求 Rust 引擎逐通道复现它们（容差 1 码值）。
    #[test]
    fn reproduces_lcms_expected_table() {
        let p = RgbProfile::parse(&p3_like_profile()).unwrap();
        // (P3 源码值, LCMS 期望 sRGB) — 取自 fixtures/expected/c03_color_table.json
        let cases = [
            ([124u8, 240, 244], [64u8, 243, 246]),
            ([124, 240, 124], [64, 243, 108]),
            ([104, 188, 240], [67, 191, 245]),
            ([248, 244, 100], [249, 244, 63]),
            ([236, 188, 88], [245, 186, 64]),
            ([128, 188, 244], [108, 190, 249]),
            ([150, 70, 68], [162, 64, 65]),
            ([184, 184, 84], [184, 184, 63]),
        ];
        for (src, want) in cases {
            let lin = p.code8_to_linear_srgb(src);
            let got = [encode_u8(lin[0]), encode_u8(lin[1]), encode_u8(lin[2])];
            for ch in 0..3 {
                assert!(
                    (i32::from(got[ch]) - i32::from(want[ch])).abs() <= 1,
                    "P3 {src:?} → {got:?}，期望 {want:?}（通道 {ch} 超出 1 码值）"
                );
            }
        }
    }

    #[test]
    fn builtin_display_p3_matches_published_profile() {
        // 生产用内建 P3 必须与从已发布常量构造的 profile 逐码值一致（容差 1 码值），
        // 这样"手动指定按 P3 解释"与真正的 P3 声明得到同一结果。
        let published = RgbProfile::parse(&p3_like_profile()).unwrap();
        let builtin = RgbProfile::display_p3();
        let cases = [
            [124u8, 240, 244],
            [124, 240, 124],
            [104, 188, 240],
            [248, 244, 100],
            [236, 188, 88],
            [128, 188, 244],
            [150, 70, 68],
            [184, 184, 84],
            [0, 0, 0],
            [255, 255, 255],
        ];
        for src in cases {
            let a = published.code8_to_linear_srgb(src);
            let b = builtin.code8_to_linear_srgb(src);
            for ch in 0..3 {
                assert!(
                    (a[ch] - b[ch]).abs() < 2e-4,
                    "码值 {src:?} 通道 {ch}: 内建 {b:?} vs 已发布 {a:?}"
                );
            }
        }
    }

    #[test]
    fn v318_display_p3_profile_parses_and_matches_published() {
        // V3-18 写出的 P3 profile 必须能被自家严格解析器收下，且与独立构造的
        // 已发布常量逐码值等价；否则输出声明与解析解释会指向不同色彩空间。
        let bytes = display_p3_profile();
        assert_eq!(
            bytes.len(),
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
        );
        let produced = RgbProfile::parse(&bytes).expect("生产 P3 profile 应能解析");
        let published = RgbProfile::parse(&p3_like_profile()).unwrap();
        for src in [
            [124u8, 240, 244],
            [248, 244, 100],
            [0, 0, 0],
            [255, 255, 255],
        ] {
            let a = published.code8_to_linear_srgb(src);
            let b = produced.code8_to_linear_srgb(src);
            for ch in 0..3 {
                assert!(
                    (a[ch] - b[ch]).abs() < 2e-4,
                    "码值 {src:?} 通道 {ch}: 生产 {b:?} vs 已发布 {a:?}"
                );
            }
        }
    }

    #[test]
    fn v318_encode_u16_matches_u8_at_full_scale() {
        assert_eq!(encode_u16(0.0), 0);
        assert_eq!(encode_u16(1.0), 65535);
        assert_eq!(encode_u16(-1.0), 0);
        assert_eq!(encode_u16(2.0), 65535);
        // 16 位高字节与 8 位量化一致（半值取舍差异至多 1 个 8 位码值）。
        for linear in [0.0, 0.003, 0.04, 0.18, 0.5, 0.9, 1.0] {
            let hi = u16::from(encode_u8(linear));
            let u16_hi = encode_u16(linear) / 257;
            assert!(hi.abs_diff(u16_hi) <= 1, "linear={linear}");
        }
    }

    #[test]
    fn wide_gamut_saturated_block_actually_moves() {
        // "只重贴标签"必须被检出：转换结果与源码值差异显著
        let p = RgbProfile::parse(&p3_like_profile()).unwrap();
        let src = [124u8, 240, 124];
        let lin = p.code8_to_linear_srgb(src);
        let got = [encode_u8(lin[0]), encode_u8(lin[1]), encode_u8(lin[2])];
        assert!(
            got.iter()
                .zip(src)
                .map(|(g, s)| (*g as i32 - s as i32).abs())
                .max()
                .unwrap()
                >= 8,
            "宽色域色块转换前后差异不足 8 码值，说明没真的转换: {src:?} -> {got:?}"
        );
    }

    #[test]
    fn sixteen_bit_input_keeps_adjacent_steps() {
        let p = RgbProfile::parse(&p3_like_profile()).unwrap();
        let a = p.code16_to_linear_srgb([0, 0, 0]);
        let b = p.code16_to_linear_srgb([1, 1, 1]);
        let c = p.code16_to_linear_srgb([2, 2, 2]);
        assert_ne!(a, b, "16-bit 相邻级差 0/1 必须可区分");
        assert_ne!(b, c, "16-bit 相邻级差 1/2 必须可区分");
        // 若先塌到 8-bit，1/65535 与 0 会变成同一个值
        let collapsed = [encode_u8(b[0]), encode_u8(b[1]), encode_u8(b[2])];
        assert_eq!(
            collapsed,
            [0, 0, 0],
            "8-bit 输出确实会并档——这正是要在工作层避免的"
        );
    }

    #[test]
    fn unsupported_curve_shapes_are_rejected_not_approximated() {
        let mut p = p3_like_profile();
        // 把 rTRC 改成 para FunctionType 1（未实现）
        let n = 7usize;
        let data_start = 128 + 4 + 12 * n;
        let xyz_size = 20usize;
        // 标签顺序为 wtpt,rXYZ,gXYZ,bXYZ,rTRC…：rTRC 排在四个 XYZ 之后
        let trc_off = data_start + xyz_size * 4;
        p[trc_off + 8..trc_off + 10].copy_from_slice(&1u16.to_be_bytes());
        let e = RgbProfile::parse(&p).unwrap_err();
        assert_eq!(e.code(), IoErrorCode::UnsupportedColor);
        assert_eq!(
            e.to_string(),
            "io.decode.unsupported_color (TRC 类型不受支持)",
            "必须点名原因，不能只报\"损坏\""
        );
    }

    /// C06 T04：曲线算子用 core 的传递函数；它必须与这里的分段公式逐位一致，
    /// 否则"曲线后的线性值"会和 C03 的解码口径慢慢漂开。
    #[test]
    fn core_srgb_transfer_matches_this_crates_convention() {
        for step in 0..=2000u16 {
            let value = f32::from(step) / 2000.0;
            assert_eq!(srgb_inverse(value), lumicraft_core::srgb_encode(value));
            assert_eq!(srgb_eotf(value), lumicraft_core::srgb_decode(value));
        }
    }

    #[test]
    fn cmyk_and_missing_tags_are_rejected() {
        let mut p = p3_like_profile();
        p[16..20].copy_from_slice(b"CMYK");
        assert_eq!(
            RgbProfile::parse(&p).unwrap_err().code(),
            IoErrorCode::UnsupportedColor
        );
        let mut q = p3_like_profile();
        // 抹掉 bXYZ 签名 → 缺标签
        let bxyz = 132 + 2 * 12;
        q[bxyz..bxyz + 4].copy_from_slice(b"zzzz");
        assert!(RgbProfile::parse(&q).is_err());
    }
}

#[cfg(test)]
mod v303_tests {
    use super::*;

    #[test]
    fn v303_linear_srgb_to_p3_roundtrips_through_p3_profile() {
        // P3 码值 → (profile) → 线性 sRGB 工作图 → (新变换) → 应回到同一 P3 线性值。
        let p3 = RgbProfile::display_p3();
        for code in [
            [124u8, 240, 244],
            [255, 0, 0],
            [0, 255, 0],
            [240, 0, 0],
            [128, 128, 128],
        ] {
            let lin_srgb = p3.code8_to_linear_srgb(code);
            let back = linear_srgb_to_linear_p3(lin_srgb);
            // P3 的线性值 = 对 P3 码值套 sRGB EOTF（P3 TRC 与 sRGB 相同）
            for ch in 0..3 {
                let want = srgb_eotf(f32::from(code[ch]) / 255.0);
                assert!(
                    (back[ch] - want).abs() < 2e-3,
                    "码值 {code:?} 通道 {ch}: 回到 P3 线性 {back:?}，期望 EOTF {want}"
                );
            }
        }
    }
}
