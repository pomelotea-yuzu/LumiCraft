//! V3-21 · 景深与动态模糊的服务入口。
//!
//! 段编辑（开关/焦点/区间/笔迹/模式/范围/保护）统一由前端构造整段提交，走草稿/确认
//! 账本（[`EditPatch::PhotoBlur`]），一次手势只确认末值一步。深度估计复用分析槽，
//! 但按 [`DepthPurpose::DepthOfField`] 归属，与局部深度选区互不误取消。

use crate::EditorService;
use crate::error::ServiceError;
use crate::gesture::EditPatch;

impl EditorService {
    /// 当前方案的景深与动态模糊段；无段时为 `None`（只读投影，不写编辑）。
    #[must_use]
    pub fn photo_blur(&self) -> Option<lumicraft_core::PhotoBlurSegment> {
        self.document().and_then(|doc| doc.photo_blur)
    }

    /// 旧镜头虚化槽；面板据此标示旧版是否正在生效（只读投影）。
    #[must_use]
    pub fn lens_blur(&self) -> Option<lumicraft_core::LensBlurSlot> {
        self.document().and_then(|doc| doc.lens_blur)
    }

    /// 整体替换景深与动态模糊段；`None` 移除整段。
    ///
    /// 段内严格校验在草稿应用时完成（未知版本/越界坐标/非法笔迹不落地），
    /// 走同一撤销/重做账本。一次拖动或一次输入只提交末值一步。
    ///
    /// # Errors
    /// 无会话、冻结、坏段或令牌失效。
    pub fn set_photo_blur(
        &self,
        segment: Option<lumicraft_core::PhotoBlurSegment>,
    ) -> Result<crate::CommitOutcome, ServiceError> {
        let token = self.begin_gesture()?;
        self.draft_apply(token, &[EditPatch::PhotoBlur(segment.map(Box::new))])?;
        self.draft_commit(token)
    }

    /// 按景深用途请求一次深度估计候选；复用分析槽，带景深归属令牌。
    ///
    /// 与局部深度选区（[`DepthPurpose::DepthBand`]）共用分析槽但取消/提交只认本用途，
    /// 单靠分析键无法区分同图重试。
    ///
    /// # Errors
    /// 无会话、预算不足、代次失效或供应者不可用；业务三态由回执 `reason` 读。
    pub fn request_photo_blur_depth(&self) -> Result<crate::depth::DepthRequest, ServiceError> {
        self.request_depth_for(crate::depth::DepthPurpose::DepthOfField)
    }

    /// 只取消景深用途的候选，不动局部深度选区正在看的候选。
    ///
    /// V4-15/3：携带发起请求的代次时只结算原代次，迟到的取消不清除更新的候选；
    /// 不携带代次时取消该用途当前代次与其候选。
    ///
    /// # Errors
    /// 候选槽锁不可用时返回错误。
    pub fn cancel_photo_blur_depth(&self, request_id: Option<u64>) -> Result<bool, ServiceError> {
        let cancelled =
            self.cancel_depth_request(crate::depth::DepthPurpose::DepthOfField, request_id)?;
        if cancelled {
            // 取消生效时一并丢弃候选参数与帧凭据；迟到取消不动新候选。
            self.leave_photo_blur_candidate();
        }
        Ok(cancelled)
    }

    /// 局部深度区间选区（V3-14）的独立用途入口：与景深共用分析资源但身份分开。
    ///
    /// # Errors
    /// 同 [`EditorService::request_photo_blur_depth`]。
    pub fn request_depth_band(&self) -> Result<crate::depth::DepthRequest, ServiceError> {
        self.request_depth_for(crate::depth::DepthPurpose::DepthBand)
    }

    /// 只取消局部深度区间选区的候选；不动景深或旧镜头虚化的候选。
    ///
    /// # Errors
    /// 候选槽锁不可用时返回错误。
    pub fn cancel_depth_band(&self, request_id: Option<u64>) -> Result<bool, ServiceError> {
        self.cancel_depth_request(crate::depth::DepthPurpose::DepthBand, request_id)
    }
}
