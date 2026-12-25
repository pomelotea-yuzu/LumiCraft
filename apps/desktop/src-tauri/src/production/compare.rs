// C26 D5 · 同图方案并排的比较会话命令。
use super::*;
use lumicraft_service::{RenderTarget, VariantRequest};

/// C22 D2：同组两张不同照片的只读比较开场。逐侧返回身份与可用性。
#[tauri::command]
pub fn prod_photo_compare_open(
    state: State<'_, ProdState>,
    workspace_id: String,
    left_photo_id: String,
    right_photo_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .compare_open_photos(&workspace_id, &left_photo_id, &right_photo_id)
        .map_err(|e| state.fail(e))
        .map(|open| serde_json::to_value(open).unwrap_or(serde_json::Value::Null))
}

/// V4-12：临时「看直出」只读比较会话。服务按当前工作区与已确认配对解析两侧输入。
#[tauri::command]
pub fn prod_photo_compare_direct(
    state: State<'_, ProdState>,
    workspace_id: String,
    raw_photo_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .compare_open_direct(&workspace_id, &raw_photo_id)
        .map_err(|e| state.fail(e))
        .map(|open| serde_json::to_value(open).unwrap_or(serde_json::Value::Null))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareFrameReq {
    pub session_id: u64,
    pub side: usize,
    pub intent: u64,
    pub mode: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub x: u32,
    #[serde(default)]
    pub y: u32,
    /// V4-08/4.2：自定倍率的取样成片矩形尺寸（原点仍是 x/y）；width/height 是呈现像素。
    #[serde(default)]
    pub region_width: u32,
    #[serde(default)]
    pub region_height: u32,
    /// V3-03/3.4：发起时固定的送显目标（"srgb" | "display-p3"）。未知值回退 sRGB。
    #[serde(default)]
    pub display_target: String,
    /// V3-03/3.4：发起时固定的显示环境代次。
    #[serde(default)]
    pub display_generation: u64,
}

#[tauri::command]
pub fn prod_variant_compare_open(
    state: State<'_, ProdState>,
    left_variant_id: String,
    right_variant_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .compare_open(&left_variant_id, &right_variant_id)
        .map_err(|e| state.fail(e))
        .map(|open| serde_json::to_value(open).unwrap_or(serde_json::Value::Null))
}

/// V3-03/2.2：同图「当前 vs 原图/修改前」分割对照开场。
/// base="original" | "before"；帧与关闭复用现有 prod_variant_compare_* 命令。
#[tauri::command]
pub fn prod_self_compare_open(
    state: State<'_, ProdState>,
    base: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .compare_open_self(&base)
        .map_err(|e| state.fail(e))
        .map(|open| serde_json::to_value(open).unwrap_or(serde_json::Value::Null))
}

#[tauri::command]
pub fn prod_variant_compare_frame(
    state: State<'_, ProdState>,
    req: CompareFrameReq,
) -> Result<Response, String> {
    // C31/T08：与画布帧共用同一实例隔离门，未应答后不再接纳比较帧。
    if state.service.frames_quarantined() {
        return Err(state.fail(ServiceError::FrameQuarantined));
    }
    if req.width == 0 || req.height == 0 || req.width > 16_384 || req.height > 16_384 {
        return Err(state.fail(ServiceError::Fault("invalid_viewport")));
    }
    let target = match req.mode.as_str() {
        "fit" => RenderTarget::Fit {
            width: req.width,
            height: req.height,
        },
        "full100" => RenderTarget::Region(lumicraft_core::PixelRegion {
            x: req.x,
            y: req.y,
            width: req.width,
            height: req.height,
        }),
        // V4-08/4.2：自定倍率回执按实际区域与呈现尺寸映射，复用 RenderTarget::Scaled。
        "scaled" => {
            if req.region_width == 0 || req.region_height == 0 {
                return Err(state.fail(ServiceError::Fault("invalid_scaled_region")));
            }
            RenderTarget::Scaled {
                region: lumicraft_core::PixelRegion {
                    x: req.x,
                    y: req.y,
                    width: req.region_width,
                    height: req.region_height,
                },
                width: req.width,
                height: req.height,
            }
        }
        _ => return Err(state.fail(ServiceError::Fault("unknown_view_mode"))),
    };
    let display = lumicraft_service::DisplayTarget::from_wire(&req.display_target);
    let bytes = state
        .service
        .compare_frame_with_display(
            req.session_id,
            req.side,
            req.intent,
            target,
            display,
            req.display_generation,
        )
        .map_err(|e| state.fail(e))?;
    Ok(Response::new(bytes))
}

#[tauri::command]
pub fn prod_variant_compare_close(state: State<'_, ProdState>, session_id: u64) -> bool {
    let was_open = state.service.compare_active(session_id);
    state.service.compare_close(session_id);
    was_open
}

/// 选一侧续修：必须先关会话，再走普通方案切换入口。
#[tauri::command]
pub fn prod_variant_compare_continue(
    state: State<'_, ProdState>,
    session_id: u64,
    side: usize,
) -> Result<serde_json::Value, String> {
    // V4-08/4.4：核对比较开场仍激活、目标版与实际所见修订 token；
    // 与切版接纳在同一次事务判定中衔接，失败保留当前编辑与会话。
    let (target, revision_token) = state
        .service
        .compare_continue_target(session_id, side)
        .ok_or_else(|| state.fail(ServiceError::Stale("compare_session")))?;
    let group = state
        .service
        .workspace_snapshot()
        .ok_or_else(|| state.fail(ServiceError::Fault("workspace.none")))?;
    let req = VariantRequest {
        workspace_id: group.id,
        photo_id: group
            .current
            .ok_or_else(|| state.fail(ServiceError::Fault("workspace.photo")))?,
        activation_id: state.service.activation_id(),
        variant_id: state.service.variant_info().map(|v| v.variant_id),
        name: None,
        abandon: false,
        target_variant_id: Some(target),
    };
    let result = state
        .service
        .variant_switch_checked(req, Some(&revision_token))
        .map_err(|e| state.fail(e))?;
    state.service.compare_close(session_id);
    Ok(json!({
        "variant": result.variant,
        "activationId": result.activation_id,
        "editContext": result.edit_context,
        "revision": result.revision,
    }))
}
