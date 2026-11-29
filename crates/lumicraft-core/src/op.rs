/// 渲染 op：只描述"做什么"，不绑定具体纹理。
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// 通用卷积（模糊核、锐化核）。
    Convolve { kernel: String, edge: EdgeMode },
    /// 高斯模糊，核由半径与 sigma 生成。
    Gaussian { sigma: f32, radius: u32 },
    /// 中值滤波，用于斑点/纹理处理。
    Median { radius: u32 },
    /// 曲线 + LUT 调色。
    Grade {
        curve: Option<String>,
        lut: Option<String>,
        strength: f32,
    },
    /// HSL 分段调整。
    Hsl { ranges: Vec<HslRange> },
    /// 蒙版生成或加工。
    Mask {
        kind: String,
        feather: f32,
        invert: bool,
    },
    /// 网格变形（液化、脸型）。
    Warp { mesh: String, strength: f32 },
    /// 合成：按混合模式与蒙版叠加。
    Composite {
        blend: BlendMode,
        mask: Option<String>,
        opacity: f32,
    },
    /// 缩放。
    Resize {
        width: u32,
        height: u32,
        filter: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMode {
    Clamp,
    Reflect,
    Wrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    LinearDodge,
    LinearBurn,
}

/// HSL 分段：色相区间与重映射参数。
#[derive(Debug, Clone, PartialEq)]
pub struct HslRange {
    pub hue: f32,
    pub hue_width: f32,
    pub saturation: f32,
    pub lightness: f32,
}
