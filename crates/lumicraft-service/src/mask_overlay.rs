//! V3-11 · 蒙版权重覆盖预览（显示用）。
//!
//! 从当前草稿的命名蒙版段编译 `CompiledMasks`，把最终有效覆盖权重渲染成一张
//! 有界 RGBA 网格，供右栏「黑白蒙版／彩色叠加」检查软边。只调用与成像同一个
//! `CompiledMasks::weight_at` 求值器，绝不引入第二套覆盖语义；不参与成像或导出。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    reason = "显示用网格取样：源尺寸/网格比例有界，权重已钳到 0..1，cast 安全；单字母为仿射矩阵惯用名"
)]

use lumicraft_core::CompiledMasks;

use crate::EditorService;
use crate::error::ServiceError;

/// 覆盖预览网格上限（源像素坐标空间里的取样分辨率，独立于成片尺寸）。
const MAX_GRID: u32 = 512;

/// 权重覆盖预览结果：紧凑 RGBA + 网格尺寸，供前端按 S→可见映射贴到画布。
#[derive(Debug, Clone)]
pub struct MaskOverlay {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl EditorService {
    /// 生成命名蒙版的最终覆盖权重预览（PNG，灰度=权重，alpha=255）。
    ///
    /// `mode`："gray" 权重→灰度；"color" 用青色叠加表示权重（画布上再与原片混合）。
    /// 无会话、无有效蒙版或档库坏对象时返回错误（fail closed，不画误导性覆盖）。
    ///
    /// # Errors
    /// 无会话、无档库、范围附件损坏或 PNG 写失败。
    pub fn mask_overlay(
        &self,
        mode: &str,
        mask_index: Option<usize>,
    ) -> Result<MaskOverlay, ServiceError> {
        let (source_size, doc) = {
            let state = crate::batch_export::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let doc = state
                .ledger
                .as_ref()
                .and_then(|l| l.draft())
                .or_else(|| {
                    state
                        .ledger
                        .as_ref()
                        .map(crate::gesture::EditLedger::confirmed)
                })
                .cloned()
                .ok_or(ServiceError::NoSession)?;
            (session.source.effective_size, doc)
        };
        let segment = doc.manual_masks.as_ref();
        let no_segment = segment.is_none_or(|s| s.masks.is_empty());
        if no_segment {
            // 无蒙版：返回一张全透明的小图，前端据此清空覆盖，不报错。
            return Ok(transparent_overlay());
        }
        let snapshot = self.snapshot_of_confirmed()?;
        let ranges =
            crate::manual_mask_range::resolve_range_bindings(self, &snapshot, source_size)?;
        let compiled = CompiledMasks::compile(segment, &ranges);

        // 网格按源比例缩到上限内；坐标取每个格中心的源像素。
        let (sw, sh) = source_size;
        let scale = (MAX_GRID as f32 / sw.max(sh) as f32).min(1.0);
        let width = ((sw as f32 * scale).round() as u32).max(1);
        let height = ((sh as f32 * scale).round() as u32).max(1);
        let mut rgba = Vec::with_capacity((width * height) as usize * 4);
        for gy in 0..height {
            for gx in 0..width {
                let x = (gx as f32 + 0.5) / width as f32 * sw as f32;
                let y = (gy as f32 + 0.5) / height as f32 * sh as f32;
                let w = match mask_index {
                    Some(i) => compiled.weight_at(i, x, y),
                    None => compiled.final_weight_at(x, y),
                }
                .clamp(0.0, 1.0);
                let v = (w * 255.0).round() as u8;
                let px = match mode {
                    "color" => {
                        let c = v.saturating_add(35);
                        [0u8, c, c, 255u8]
                    }
                    _ => [v, v, v, 255u8],
                };
                rgba.extend_from_slice(&px);
            }
        }
        Ok(MaskOverlay {
            rgba,
            width,
            height,
        })
    }
}

fn transparent_overlay() -> MaskOverlay {
    MaskOverlay {
        rgba: Vec::new(),
        width: 0,
        height: 0,
    }
}
