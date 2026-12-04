//! 构图回执：G/O 尺寸、映射参数与构图身份（C06 T07，设计 §D1／§D4）。
//!
//! 前端不重算旋转：它拿这份回执取片、钳 100% 裁片、把指针落回源坐标、画覆盖层。
//! `composition_id` 是这条链路唯一的对齐锚点——帧、映射与取片请求必须带同一个值，
//! 任何一项变了（切图、改角、改裁框、换观察配方）就必须重新取尺寸，旧帧与旧映射一起作废。

use lumicraft_core::{CropRect, Extent, FrameGeometry, Framing};
use serde::{Deserialize, Serialize};

use crate::preview::Observation;

/// 尺寸（物理像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeWire {
    pub width: u32,
    pub height: u32,
}

impl SizeWire {
    #[must_use]
    pub const fn of(extent: Extent) -> Self {
        Self {
            width: extent.width,
            height: extent.height,
        }
    }
}

/// 裁框（G 上的整数半开区间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CropWire {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl From<CropRect> for CropWire {
    fn from(crop: CropRect) -> Self {
        Self {
            x: crop.x,
            y: crop.y,
            width: crop.width,
            height: crop.height,
        }
    }
}

/// 构图角。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FramingWire {
    pub quarter_turns: u8,
    pub angle_tenths: i16,
}

impl From<Framing> for FramingWire {
    fn from(framing: Framing) -> Self {
        Self {
            quarter_turns: framing.quarter_turns % 4,
            angle_tenths: framing.angle_tenths,
        }
    }
}

/// 一份可直接消费的构图回执。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompositionWire {
    /// 编辑代次：这份回执属于哪一代文档（与帧的 `editGeneration` 同口径）。
    pub edit_generation: u64,
    /// 观察配方（`after`／`before`／`crop-view`）：同一文档在工具视图里的几何不同。
    pub observation: String,
    /// 构图身份：源尺寸 + 构图角 + G 尺寸 + 裁框的唯一摘要。
    pub composition_id: String,
    pub source: SizeWire,
    /// 四分之一转后的整数基准网格 B。
    pub base: SizeWire,
    /// 未裁构图网格 G。
    pub grid: SizeWire,
    /// 成片网格 O（裁框尺寸；无裁框时等于 G）。
    pub output: SizeWire,
    pub crop: Option<CropWire>,
    pub framing: FramingWire,
    /// 有效源四边形在 G 中的四角（顺时针），供覆盖层画源范围。
    pub quad: [[f64; 2]; 4],
    /// 细转余弦／正弦（屏幕坐标，y 向下）。
    pub cos: f64,
    pub sin: f64,
}

impl CompositionWire {
    /// 中性构图的回执：源尺寸就是 G 与 O，无细转。测试与诊断用它搭最小帧。
    ///
    /// # Panics
    ///
    /// 只在 [`Framing::NEUTRAL`] 自身非法时发生——那是常量定义出错，不是输入问题。
    #[must_use]
    pub fn neutral(source: (u32, u32), edit_generation: u64) -> Self {
        let extent = Extent::new(source.0, source.1);
        let geometry =
            FrameGeometry::grid_of(extent, Framing::NEUTRAL).expect("零构图角与非零尺寸必然合法");
        Self::of(&geometry, edit_generation, Observation::After)
    }

    #[must_use]
    pub fn of(geometry: &FrameGeometry, edit_generation: u64, observation: Observation) -> Self {
        let quad = geometry.quad().map(|point| [point.x, point.y]);
        Self {
            edit_generation,
            observation: observation.as_str().to_string(),
            composition_id: geometry.composition_id(),
            source: SizeWire::of(geometry.source()),
            base: SizeWire::of(geometry.base()),
            grid: SizeWire::of(geometry.grid()),
            output: SizeWire::of(geometry.output()),
            crop: geometry.crop().map(CropWire::from),
            framing: FramingWire::from(geometry.framing()),
            quad,
            cos: geometry.cos(),
            sin: geometry.sin(),
        }
    }
}
