//! 方向映射与规范化坐标（设计稿 §2）。
//!
//! 唯一坐标锚点：**方向校正后、未裁剪的全尺寸图**，原点左上、`x` 向右、`y` 向下；
//! 像素索引为整数，取样中心为 `(x+0.5, y+0.5)`，矩形使用半开区间。
//!
//! 方向是"从存储网格到工作网格"的一次性变换：由谁应用必须被记录（普通图＝规范化层，
//! RAW＝适配器），已应用过的输入**不得再转第二次**。

use core::fmt;

/// EXIF 2.32 定义的方向 1–8。
///
/// 缺失由调用方映射为 [`Orientation::Normal`]；显式非法值走 [`OrientationError::InvalidExif`]，
/// 不替用户"猜一个"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// 1：正常。
    Normal,
    /// 2：水平镜像。
    FlipHorizontal,
    /// 3：旋转 180°。
    Rotate180,
    /// 4：垂直镜像。
    FlipVertical,
    /// 5：沿主对角线镜像（transpose）。
    Transpose,
    /// 6：顺时针旋转 90° 后显示。
    Rotate90Clockwise,
    /// 7：沿反对角线镜像（transverse）。
    Transverse,
    /// 8：逆时针旋转 90° 后显示。
    Rotate90Counterclockwise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrientationError {
    /// 标签存在但不在 1–8。
    InvalidExif(u16),
}

impl fmt::Display for OrientationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidExif(value) => write!(f, "非法 EXIF 方向值 {value}（有效范围 1–8）"),
        }
    }
}

impl std::error::Error for OrientationError {}

impl Orientation {
    /// 从 EXIF 值解析。
    ///
    /// # Errors
    ///
    /// 值不在 1–8 时报 [`OrientationError::InvalidExif`]。
    pub fn from_exif(value: u16) -> Result<Self, OrientationError> {
        Ok(match value {
            1 => Self::Normal,
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90Clockwise,
            7 => Self::Transverse,
            8 => Self::Rotate90Counterclockwise,
            other => return Err(OrientationError::InvalidExif(other)),
        })
    }

    #[must_use]
    pub const fn exif_value(self) -> u16 {
        match self {
            Self::Normal => 1,
            Self::FlipHorizontal => 2,
            Self::Rotate180 => 3,
            Self::FlipVertical => 4,
            Self::Transpose => 5,
            Self::Rotate90Clockwise => 6,
            Self::Transverse => 7,
            Self::Rotate90Counterclockwise => 8,
        }
    }

    /// 是否交换宽高（5–8）。
    #[must_use]
    pub const fn swaps_axes(self) -> bool {
        matches!(
            self,
            Self::Transpose
                | Self::Rotate90Clockwise
                | Self::Transverse
                | Self::Rotate90Counterclockwise
        )
    }

    /// 是否含镜像分量（2、4、5、7）。只靠宽高交换判不出镜像，必须单独覆盖。
    #[must_use]
    pub const fn includes_mirror(self) -> bool {
        matches!(
            self,
            Self::FlipHorizontal | Self::FlipVertical | Self::Transpose | Self::Transverse
        )
    }

    /// 存储尺寸 → 校正后的有效尺寸。
    #[must_use]
    pub const fn oriented_size(self, stored_w: u32, stored_h: u32) -> (u32, u32) {
        if self.swaps_axes() {
            (stored_h, stored_w)
        } else {
            (stored_w, stored_h)
        }
    }

    /// 工作（校正后）坐标 `(u,v)` 映射到存储网格坐标。
    ///
    /// `cw × ch` 为校正后尺寸；返回的坐标落在存储网格内。逐条取自 EXIF 方向定义的解析逆，
    /// 并由单测用"再正向变换一次必须回到原坐标"钉住。
    #[must_use]
    pub const fn canonical_to_stored(self, u: u32, v: u32, cw: u32, ch: u32) -> (u32, u32) {
        match self {
            Self::Normal => (u, v),
            Self::FlipHorizontal => (cw - 1 - u, v),
            Self::Rotate180 => (cw - 1 - u, ch - 1 - v),
            Self::FlipVertical => (u, ch - 1 - v),
            Self::Transpose => (v, u),
            Self::Rotate90Clockwise => (v, cw - 1 - u),
            Self::Transverse => (ch - 1 - v, cw - 1 - u),
            Self::Rotate90Counterclockwise => (ch - 1 - v, u),
        }
    }

    /// 存储网格坐标 `(x,y)` 映射到工作（校正后）坐标：上面的解析逆。
    ///
    /// 每条右边注释是"显示 = 对存储做什么"，取自 3×2→2×3 网格上的实测置换
    /// （见 `fixtures/tools/gen_c03_fixtures.py` 的往返恒等自检）：
    /// 6 与 8 只差镜像方向，极易互换，因此必须留字面依据。
    #[must_use]
    pub const fn stored_to_canonical(self, x: u32, y: u32, sw: u32, sh: u32) -> (u32, u32) {
        match self {
            Self::Normal => (x, y),                            // 不变
            Self::FlipHorizontal => (sw - 1 - x, y),           // 水平镜像
            Self::Rotate180 => (sw - 1 - x, sh - 1 - y),       // 180°
            Self::FlipVertical => (x, sh - 1 - y),             // 垂直镜像
            Self::Transpose => (y, x),                         // u = y, v = x
            Self::Rotate90Clockwise => (sh - 1 - y, x),        // u = sh-1-y, v = x
            Self::Transverse => (sh - 1 - y, sw - 1 - x),      // u = sh-1-y, v = sw-1-x
            Self::Rotate90Counterclockwise => (y, sw - 1 - x), // u = y, v = sw-1-x
        }
    }
}

/// 半开像素矩形 `[x, x+width) × [y, y+height)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionError {
    /// 宽或高为 0。
    Empty,
    /// 起点已在图外。
    OriginOutside { x: u32, y: u32, bounds: (u32, u32) },
    /// 右／下边界超出图像（半开区间意义下 `x+width > bounds.0`）。
    ExtendsOutside {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        bounds: (u32, u32),
    },
}

impl fmt::Display for RegionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("区域宽高不得为 0"),
            Self::OriginOutside { x, y, bounds } => {
                write!(f, "区域起点 ({x},{y}) 超出图像 {bounds:?}")
            }
            Self::ExtendsOutside {
                x,
                y,
                width,
                height,
                bounds,
            } => write!(
                f,
                "区域 [{x},{}) × [{y},{}) 超出图像 {bounds:?}",
                x + width,
                y + height
            ),
        }
    }
}

impl std::error::Error for RegionError {}

impl PixelRegion {
    /// 校验区域完整落在 `bounds` 内；不做静默裁剪（非法矩形必须明确报错，V12）。
    ///
    /// # Errors
    ///
    /// 空区域、起点越界或边界溢出时报错。
    pub fn validate(self, bounds: (u32, u32)) -> Result<Self, RegionError> {
        if self.width == 0 || self.height == 0 {
            return Err(RegionError::Empty);
        }
        if self.x >= bounds.0 || self.y >= bounds.1 {
            return Err(RegionError::OriginOutside {
                x: self.x,
                y: self.y,
                bounds,
            });
        }
        let right = self
            .x
            .checked_add(self.width)
            .ok_or(RegionError::ExtendsOutside {
                x: self.x,
                y: self.y,
                width: self.width,
                height: self.height,
                bounds,
            })?;
        let bottom = self
            .y
            .checked_add(self.height)
            .ok_or(RegionError::ExtendsOutside {
                x: self.x,
                y: self.y,
                width: self.width,
                height: self.height,
                bounds,
            })?;
        if right > bounds.0 || bottom > bounds.1 {
            return Err(RegionError::ExtendsOutside {
                x: self.x,
                y: self.y,
                width: self.width,
                height: self.height,
                bounds,
            });
        }
        Ok(self)
    }

    /// 半开区间的右／下界（用于断言"末位不属于本区域"）。
    #[must_use]
    pub const fn end(self) -> (u32, u32) {
        (self.x + self.width, self.y + self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CW: u32 = 320;
    const CH: u32 = 192;
    const ALL: [Orientation; 8] = [
        Orientation::Normal,
        Orientation::FlipHorizontal,
        Orientation::Rotate180,
        Orientation::FlipVertical,
        Orientation::Transpose,
        Orientation::Rotate90Clockwise,
        Orientation::Transverse,
        Orientation::Rotate90Counterclockwise,
    ];

    #[test]
    fn exif_roundtrip_and_axes() {
        for o in ALL {
            assert_eq!(Orientation::from_exif(o.exif_value()).unwrap(), o);
        }
        assert_eq!(
            Orientation::from_exif(0),
            Err(OrientationError::InvalidExif(0))
        );
        assert_eq!(
            Orientation::from_exif(9),
            Err(OrientationError::InvalidExif(9))
        );
        assert_eq!(
            Orientation::from_exif(256),
            Err(OrientationError::InvalidExif(256))
        );
        let swapping: Vec<u16> = ALL
            .iter()
            .filter(|o| o.swaps_axes())
            .map(|o| o.exif_value())
            .collect();
        assert_eq!(swapping, vec![5, 6, 7, 8]);
        let mirrored: Vec<u16> = ALL
            .iter()
            .filter(|o| o.includes_mirror())
            .map(|o| o.exif_value())
            .collect();
        assert_eq!(mirrored, vec![2, 4, 5, 7]);
    }

    /// 核心不变量：两个方向的映射必须互为逆，且在整个网格上逐像素成立。
    #[test]
    fn canonical_and_stored_are_inverses_over_whole_grid() {
        for o in ALL {
            let (sw, sh) = if o.swaps_axes() { (CH, CW) } else { (CW, CH) };
            assert_eq!(
                o.oriented_size(sw, sh),
                (CW, CH),
                "方向 {:?}",
                o.exif_value()
            );
            for v in 0..CH {
                for u in 0..CW {
                    let (x, y) = o.canonical_to_stored(u, v, CW, CH);
                    assert!(
                        x < sw && y < sh,
                        "方向 {} 存储坐标越界 {:?}",
                        o.exif_value(),
                        (x, y)
                    );
                    assert_eq!(
                        o.stored_to_canonical(x, y, sw, sh),
                        (u, v),
                        "方向 {} 在 ({u},{v}) 往返不恒等",
                        o.exif_value()
                    );
                }
            }
        }
    }

    /// 旋转 90° 的两个方向必须把整幅网格铺满（双射），否则会有像素丢失或重复。
    #[test]
    fn mappings_are_bijections_over_whole_grid() {
        for o in ALL {
            let (sw, sh) = if o.swaps_axes() { (CH, CW) } else { (CW, CH) };
            let mut seen = vec![false; (sw as usize) * (sh as usize)];
            for v in 0..CH {
                for u in 0..CW {
                    let (x, y) = o.canonical_to_stored(u, v, CW, CH);
                    let i = (y as usize) * (sw as usize) + (x as usize);
                    assert!(
                        !seen[i],
                        "方向 {} 出现重复映射 {:?}",
                        o.exif_value(),
                        (x, y)
                    );
                    seen[i] = true;
                }
            }
            assert!(
                seen.iter().all(|s| *s),
                "方向 {} 有存储像素无人认领",
                o.exif_value()
            );
        }
    }

    /// 四角必须被一一置换：这样"只看元数据不改像素"的实现无法蒙过关。
    #[test]
    fn corners_are_permuted_distinctly() {
        let corners = [(0u32, 0u32), (CW - 1, 0), (CW - 1, CH - 1), (0, CH - 1)];
        for o in ALL {
            let mapped: Vec<(u32, u32)> = corners
                .iter()
                .map(|&(u, v)| o.canonical_to_stored(u, v, CW, CH))
                .collect();
            let mut sorted = mapped.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(
                sorted.len(),
                4,
                "方向 {} 的四角映射出现重合",
                o.exif_value()
            );
        }
    }

    /// 与 `fixtures/expected/c03_direction_table.json` 的登记值对齐的黄金向量。
    /// 这些数由 Python 侧按 EXIF 定义独立生成并经"显示变换后逐像素回到规范图"验证；
    /// 若本模块与夹具表哪天各走一边，这条测试会先响。
    #[test]
    fn matches_fixture_table_golden_vectors() {
        type Case = (u16, (u32, u32), (u32, u32));
        type BrCase = (u16, (u32, u32));
        // (canonical_u, canonical_v) = (8, 8) 与 (312, 184)
        let cases: [Case; 5] = [
            (2, (8, 8), (311, 8)),
            (5, (8, 8), (8, 8)),
            (6, (8, 8), (8, 311)),
            (7, (8, 8), (183, 311)),
            (8, (8, 8), (183, 8)),
        ];
        for (tag, canon, stored) in cases {
            let o = Orientation::from_exif(tag).unwrap();
            assert_eq!(
                o.canonical_to_stored(canon.0, canon.1, CW, CH),
                stored,
                "方向 {tag} 的 canonical→stored 与夹具表不符"
            );
        }
        let br: [BrCase; 5] = [
            (2, (7, 184)),
            (5, (184, 312)),
            (6, (184, 7)),
            (7, (7, 7)),
            (8, (7, 312)),
        ];
        for (tag, stored) in br {
            let o = Orientation::from_exif(tag).unwrap();
            assert_eq!(
                o.canonical_to_stored(312, 184, CW, CH),
                stored,
                "方向 {tag} 的 corner_BR 与夹具表不符"
            );
        }
    }

    #[test]
    fn mirror_only_directions_differ_from_rotation_only() {
        // 方向 2（水平镜像）与方向 3（180°）在同一个角上必须给出不同结果，
        // 否则夹具无法区分"镜像"与"旋转"
        let a = Orientation::FlipHorizontal.canonical_to_stored(0, 0, CW, CH);
        let b = Orientation::Rotate180.canonical_to_stored(0, 0, CW, CH);
        assert_ne!(a, b);
        // 方向 5 与 6 都交换宽高，但镜像分量不同
        assert!(Orientation::Transpose.swaps_axes() && Orientation::Rotate90Clockwise.swaps_axes());
        assert_ne!(
            Orientation::Transpose.canonical_to_stored(3, 7, CW, CH),
            Orientation::Rotate90Clockwise.canonical_to_stored(3, 7, CW, CH)
        );
    }

    #[test]
    fn region_is_half_open() {
        let r = PixelRegion {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        assert_eq!(r.validate((10, 10)).unwrap().end(), (4, 4));
        // 末位不属于区域：取 x=3 合法，x=4 越界
        assert!(r.validate((4, 4)).is_ok());
        assert!(
            PixelRegion {
                x: 4,
                y: 0,
                width: 1,
                height: 1,
            }
            .validate((4, 4))
            .is_err()
        );
    }

    #[test]
    fn region_rejects_empty_and_outside_without_clamping() {
        assert_eq!(
            PixelRegion {
                x: 0,
                y: 0,
                width: 0,
                height: 5
            }
            .validate((10, 10)),
            Err(RegionError::Empty)
        );
        // 比原图更大的框：报错，不裁成原图
        assert!(matches!(
            PixelRegion {
                x: 5,
                y: 5,
                width: 10,
                height: 10
            }
            .validate((8, 8)),
            Err(RegionError::ExtendsOutside { .. })
        ));
        assert!(matches!(
            PixelRegion {
                x: 99,
                y: 0,
                width: 1,
                height: 1
            }
            .validate((10, 10)),
            Err(RegionError::OriginOutside { .. })
        ));
    }

    #[test]
    fn region_overflow_does_not_wrap() {
        // x + width 溢出 u32 时必须报错而不是回绕成合法区域
        assert!(matches!(
            PixelRegion {
                x: u32::MAX - 1,
                y: 0,
                width: 4,
                height: 1,
            }
            .validate((u32::MAX, 10)),
            Err(RegionError::ExtendsOutside { .. })
        ));
    }
}
