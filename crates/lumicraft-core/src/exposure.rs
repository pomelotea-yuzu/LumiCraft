//! 曝光的按源编译（任务 3.5）。
//!
//! 一条硬规则：**同一份快照里，用户曝光只能生效一次**。普通图落在工作图上的一次线性增益，
//! RAW 落在显影参数里——两者不能同时出现，否则同一档 EV 被算了两次（V08、V09）。
//!
//! 这里只编译曝光这一件事；完整的 `RenderPlan` 由 4.1 定义并把本模块并进去。之所以现在就
//! 分开，是因为"RAW 不再叠同一增益 op"是 **输入契约**的一部分，等到接桌面再补就只能靠肉眼
//! 发现重复变亮了。

use crate::SourceKind;
use crate::work::WorkingImage;

/// 曝光被施加的位置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExposureStep {
    /// 不做任何事（EV 为 0 且两轴未动时的正常结果）。
    None,
    /// 普通图：工作图上**恰好一次**线性增益 `× 2^EV`。
    WorkingLinearGain { ev: f32 },
    /// RAW：交给显影后端的 `exposure` 旋钮，工作图上不得再有增益步骤。
    RawDevelop { ev: f32 },
}

impl ExposureStep {
    /// 会改动像素的步骤名。审计与阶段追踪都以它为准，一个计划里最多出现一次。
    #[must_use]
    pub const fn stage(&self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::WorkingLinearGain { .. } => Some("working.linear_gain"),
            Self::RawDevelop { .. } => Some("raw_develop.exposure"),
        }
    }
}

/// 已编译的曝光计划。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExposurePlan {
    pub source: SourceKind,
    pub ev: f32,
    pub step: ExposureStep,
}

/// 同一份快照里曝光被算了两次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoubleExposure {
    pub first: &'static str,
    pub second: &'static str,
}

/// 审计结论：漏调或双调。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExposureAudit {
    /// 请求了非零 EV，却没有任何步骤负责施加。
    Missing { ev: f32 },
    /// 两段步骤都会改曝光。
    Double(DoubleExposure),
}

impl core::fmt::Display for ExposureAudit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            // 不带 EV 原文：日志里要的是"哪一步漏了/重了"，不是用户数值
            Self::Missing { .. } => write!(f, "exposure.missing"),
            Self::Double(d) => write!(f, "exposure.double ({} + {})", d.first, d.second),
        }
    }
}

impl ExposureAudit {
    /// 给 `IoError` 用的静态说明：对外只暴露"哪一类审计失败"，不带用户数值。
    #[must_use]
    pub const fn note(self) -> &'static str {
        match self {
            Self::Missing { .. } => "曝光漏调",
            Self::Double(_) => "曝光被算了两次",
        }
    }
}

impl std::error::Error for ExposureAudit {}

impl ExposurePlan {
    /// 按源类型编译。
    ///
    /// `ev` 应由调用方按 [`crate::ParamSpec`] 校验过；这里再挡一次非有限值，
    /// 免得绕过校验的 `NaN` 变成"整幅变黑"这种看起来像成功的结果。
    #[must_use]
    pub fn compile(source: SourceKind, ev: f32) -> Self {
        if !ev.is_finite() || ev == 0.0 {
            return Self {
                source,
                ev: if ev.is_finite() { ev } else { 0.0 },
                step: ExposureStep::None,
            };
        }
        let step = match source {
            SourceKind::Ordinary => ExposureStep::WorkingLinearGain { ev },
            SourceKind::Raw => ExposureStep::RawDevelop { ev },
        };
        Self { source, ev, step }
    }

    /// 需要交显影后端的 EV（RAW 才有）。普通图恒为 `None`。
    #[must_use]
    pub const fn develop_exposure(&self) -> Option<f32> {
        match self.step {
            ExposureStep::RawDevelop { ev } => Some(ev),
            _ => None,
        }
    }

    /// 需要在工作图上施加的 EV（普通图才有）。RAW 恒为 `None`——这就是"不再叠同一增益 op"。
    #[must_use]
    pub const fn working_gain_ev(&self) -> Option<f32> {
        match self.step {
            ExposureStep::WorkingLinearGain { ev } => Some(ev),
            _ => None,
        }
    }

    /// 阶段追踪：本计划会碰曝光的步骤名，最多一个。
    #[must_use]
    pub fn stages(&self) -> Vec<&'static str> {
        self.step.stage().into_iter().collect()
    }

    /// 检出漏调与双调。
    ///
    /// - 请求了非零 EV 却没有任何步骤 ⇒ 漏调。
    /// - 两个步骤都碰曝光由 [`Self::audit_chain`] 负责：本类型只能持有一个步骤，
    ///   真正的双调来自调用方把两段计划接在一起。
    ///
    /// # Errors
    ///
    /// 请求了非零有限 EV 却没有曝光步骤时返回 [`ExposureAudit::Missing`]。
    #[allow(
        clippy::float_cmp,
        reason = "0.0 是「没请求曝光」的哨兵值，必须逐位相等才不算漏调"
    )]
    pub const fn audit(&self, requested_ev: f32) -> Result<(), ExposureAudit> {
        if requested_ev != 0.0 && requested_ev.is_finite() && self.step.stage().is_none() {
            return Err(ExposureAudit::Missing { ev: requested_ev });
        }
        Ok(())
    }

    /// 串联多段计划时的审计：只要有两段都碰曝光就判双调。
    ///
    /// # Errors
    ///
    /// 出现两个曝光步骤时返回首尾步骤名。
    pub fn audit_chain(steps: &[ExposureStep]) -> Result<(), ExposureAudit> {
        let mut seen: Option<&'static str> = None;
        for step in steps {
            if let Some(name) = step.stage() {
                if let Some(first) = seen {
                    return Err(ExposureAudit::Double(DoubleExposure {
                        first,
                        second: name,
                    }));
                }
                seen = Some(name);
            }
        }
        Ok(())
    }

    /// 把普通图那一步真正落到工作像素上，返回是否施加了。
    ///
    /// 返回值不是装饰：调用方与测试都靠它断言"RAW 计划在这里一次都没动像素"。
    pub fn apply_working(&self, image: &mut WorkingImage) -> bool {
        match self.working_gain_ev() {
            Some(ev) => {
                image.apply_linear_gain(2f32.powf(ev));
                true
            }
            None => false,
        }
    }
}

/// 线性增益的倍率，供测试与诊断复用同一份算式（避免测试自己写一遍 `2^EV` 而与实际脱钩）。
#[must_use]
pub fn gain_for(ev: f32) -> f32 {
    2f32.powf(ev)
}

#[cfg(test)]
mod tests {
    use super::{ExposureAudit, ExposurePlan, ExposureStep, gain_for};
    use crate::{SourceKind, WorkingImage};

    /// 均匀灰块：线性 0.25，作为"倍率"判据的参考像素。
    fn gray_block(w: u32, h: u32, v: f32) -> WorkingImage {
        let mut img = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                img.set_pixel(x, y, [v, v, v, 1.0]);
            }
        }
        img
    }

    #[test]
    fn ordinary_source_gets_exactly_one_working_gain() {
        let p = ExposurePlan::compile(SourceKind::Ordinary, 1.0);
        assert_eq!(p.working_gain_ev(), Some(1.0));
        assert_eq!(p.develop_exposure(), None, "普通图不得走显影旋钮");
        assert_eq!(p.stages(), vec!["working.linear_gain"]);
        p.audit(1.0).unwrap();
    }

    #[test]
    fn raw_source_never_adds_a_working_gain_step() {
        // 这就是"RAW 不再入同一增益 op"：计划层面就不产生第二个增益
        let p = ExposurePlan::compile(SourceKind::Raw, 2.0);
        assert_eq!(p.develop_exposure(), Some(2.0));
        assert_eq!(p.working_gain_ev(), None);
        assert_eq!(p.stages(), vec!["raw_develop.exposure"]);
        let mut img = gray_block(8, 8, 0.25);
        let before = img.data().to_vec();
        assert!(
            !p.apply_working(&mut img),
            "RAW 计划在工作图上施加了增益，等于把 EV 算了两遍"
        );
        assert_eq!(img.data(), &before, "RAW 计划不得改动工作像素");
    }

    #[test]
    fn gray_block_scales_by_exactly_two_to_the_ev() {
        // 参考像素判据：0.25 灰块在 +1EV 后必须是 0.5，-2EV 后必须是 0.0625
        for (ev, want) in [(1.0f32, 0.5f32), (-2.0, 0.0625), (3.0, 2.0)] {
            let mut img = gray_block(4, 4, 0.25);
            let p = ExposurePlan::compile(SourceKind::Ordinary, ev);
            assert!(p.apply_working(&mut img));
            for y in 0..4 {
                for x in 0..4 {
                    let px = img.pixel(x, y).unwrap();
                    assert!((px[0] - want).abs() < 1e-6, "{ev}EV 处 ({x},{y}) = {px:?}");
                    assert_eq!(px[3], 1.0, "增益不得动 alpha");
                }
            }
        }
    }

    #[test]
    fn gain_stays_extended_and_can_exceed_one() {
        // V06 的前置：普通图的高光必须活到共享输出，不能在这里被夹掉
        let mut img = gray_block(2, 2, 0.8);
        let p = ExposurePlan::compile(SourceKind::Ordinary, 2.0);
        p.apply_working(&mut img);
        assert!(img.rgb_range().1 > 1.0, "增益后应保留扩展值");
        assert_eq!(img.pixel(0, 0).unwrap()[0], 0.8 * gain_for(2.0));
    }

    #[test]
    fn zero_and_non_finite_ev_do_nothing_but_are_still_auditable() {
        let p = ExposurePlan::compile(SourceKind::Ordinary, 0.0);
        assert_eq!(p.step, ExposureStep::None);
        assert_eq!(p.stages(), Vec::<&'static str>::new());
        p.audit(0.0).unwrap();
        // 请求了非零却没有任何步骤 → 漏调
        let broken = ExposurePlan {
            source: SourceKind::Ordinary,
            ev: 1.0,
            step: ExposureStep::None,
        };
        assert_eq!(broken.audit(1.0), Err(ExposureAudit::Missing { ev: 1.0 }));
        // NaN 不得绕过：编译成"不做任何事"，而不是把整幅变成 NaN
        let nan = ExposurePlan::compile(SourceKind::Ordinary, f32::NAN);
        assert_eq!(nan.step, ExposureStep::None);
        nan.audit(f32::NAN).unwrap();
    }

    #[test]
    fn chain_audit_catches_double_application() {
        let single = ExposurePlan::compile(SourceKind::Ordinary, 1.0);
        let raw = ExposurePlan::compile(SourceKind::Raw, 1.0);
        // 正常：一条链里只有一个曝光步骤
        ExposurePlan::audit_chain(&[single.step]).unwrap();
        ExposurePlan::audit_chain(&[raw.step]).unwrap();
        ExposurePlan::audit_chain(&[ExposureStep::None, raw.step]).unwrap();
        // 双调：既走显影又叠增益
        let e = ExposurePlan::audit_chain(&[raw.step, single.step]).unwrap_err();
        assert_eq!(
            e,
            ExposureAudit::Double(super::DoubleExposure {
                first: "raw_develop.exposure",
                second: "working.linear_gain",
            })
        );
        // 两次普通图增益同样是双调
        assert_eq!(
            ExposurePlan::audit_chain(&[single.step, single.step]).unwrap_err(),
            ExposureAudit::Double(super::DoubleExposure {
                first: "working.linear_gain",
                second: "working.linear_gain",
            })
        );
    }
}
