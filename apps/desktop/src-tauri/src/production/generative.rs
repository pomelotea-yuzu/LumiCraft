//! V3-25 · 生成式处理偏好命令与 macOS 钥匙串凭据接口。
//!
//! 密钥经 `security -i` 的标准输入写入钥匙串，不出现在进程参数里；读取与删除只在
//! 用户打开偏好或执行相应操作时发生，启动与开图不触碰钥匙串。

use super::*;

use lumicraft_service::generative::{
    CredentialStore, GenerativeAdoptPresent, GenerativeAdoptedUpdate, GenerativeDraftInput,
    GenerativeOperation, GenerativeQueryOutcome, GenerativeReply, GenerativeRequest,
    GenerativeSpatialChange, GenerativeSpatialCommit, GenerativeSubmitOutcome, GenerativeTransport,
    GenerativeTrimInput,
};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const KEYCHAIN_SERVICE: &str = "com.lumicraft.generative.openai";
const KEYCHAIN_ACCOUNT: &str = "api-key";

/// 系统钥匙串凭据存储；服务标识与账户固定，不随应用数据目录变化。
#[derive(Debug, Default)]
pub struct KeychainCredentialStore;

impl KeychainCredentialStore {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

fn not_found(reply: &std::process::Output) -> bool {
    let stderr = String::from_utf8_lossy(&reply.stderr);
    stderr.contains("could not be found")
        || stderr.contains("The specified item could not be found")
}

impl CredentialStore for KeychainCredentialStore {
    fn load(&self) -> Result<Option<String>, &'static str> {
        let reply = Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-a",
                KEYCHAIN_ACCOUNT,
                "-s",
                KEYCHAIN_SERVICE,
                "-w",
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|_| "credential_unavailable")?;
        if !reply.status.success() {
            return if not_found(&reply) {
                Ok(None)
            } else {
                Err("credential_unavailable")
            };
        }
        let secret = String::from_utf8(reply.stdout).map_err(|_| "credential_unavailable")?;
        let secret = secret.trim_end_matches(['\n', '\r']).to_string();
        if secret.is_empty() {
            Ok(None)
        } else {
            Ok(Some(secret))
        }
    }

    fn save(&self, secret: &str) -> Result<(), &'static str> {
        if secret.is_empty()
            || !secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err("credential_invalid");
        }
        let mut child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "credential_save")?;
        let command = format!(
            "add-generic-password -a {KEYCHAIN_ACCOUNT} -s {KEYCHAIN_SERVICE} -w {secret} -U\n"
        );
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(command.as_bytes())
                .map_err(|_| "credential_save")?;
        }
        let status = child.wait().map_err(|_| "credential_save")?;
        if status.success() {
            Ok(())
        } else {
            Err("credential_save")
        }
    }

    fn remove(&self) -> Result<(), &'static str> {
        let reply = Command::new("/usr/bin/security")
            .args([
                "delete-generic-password",
                "-a",
                KEYCHAIN_ACCOUNT,
                "-s",
                KEYCHAIN_SERVICE,
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|_| "credential_remove")?;
        if reply.status.success() || not_found(&reply) {
            Ok(())
        } else {
            Err("credential_remove")
        }
    }
}

fn view_json(
    state: &ProdState,
    result: Result<
        lumicraft_service::generative::GenerativePreferenceView,
        lumicraft_service::ServiceError,
    >,
) -> Result<serde_json::Value, String> {
    let view = result.map_err(|error| state.fail(error))?;
    serde_json::to_value(view).map_err(|_| "service.generative.serialize".to_string())
}

/// 读取生成式处理偏好：服务状态、密钥侧状态与逐操作可用性。
#[tauri::command]
pub fn prod_generative_preferences(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    view_json(&state, state.service.generative_preferences())
}

/// 启用或停用外部生成式服务。
#[tauri::command]
pub fn prod_generative_set_enabled(
    state: State<'_, ProdState>,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    view_json(&state, state.service.generative_set_enabled(enabled))
}

/// 保存或更新 OpenAI API 密钥（写入系统钥匙串）。
#[tauri::command]
pub fn prod_generative_set_credential(
    state: State<'_, ProdState>,
    key: String,
) -> Result<serde_json::Value, String> {
    view_json(&state, state.service.generative_set_credential(&key))
}

/// 移除已保存的 OpenAI API 密钥。
#[tauri::command]
pub fn prod_generative_remove_credential(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    view_json(&state, state.service.generative_remove_credential())
}

fn draft_json<T: serde::Serialize>(
    state: &ProdState,
    result: Result<T, lumicraft_service::ServiceError>,
) -> Result<serde_json::Value, String> {
    let value = result.map_err(|error| state.fail(error))?;
    serde_json::to_value(value).map_err(|_| "service.generative.serialize".to_string())
}

/// 准备或更新生成草稿：冻结发送包并返回预览摘要与一次性确认令牌。
#[tauri::command]
pub fn prod_generative_draft_prepare(
    state: State<'_, ProdState>,
    req: GenerativeDraftInput,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_draft_prepare(req))
}

/// 读取当前草稿视图。
#[tauri::command]
pub fn prod_generative_draft_view(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_draft_view(draft_id))
}

/// 取消尚未使用的发送确认（保留草稿，旧令牌失效）。
#[tauri::command]
pub fn prod_generative_draft_cancel_confirmation(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state.service.generative_draft_cancel_confirmation(draft_id),
    )
}

/// 放弃草稿。
#[tauri::command]
pub fn prod_generative_draft_discard(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    state
        .service
        .generative_draft_discard(draft_id)
        .map_err(|error| state.fail(error))?;
    Ok(serde_json::json!({ "ok": true }))
}

/// 消费一次性确认并在后台提交，返回冻结包回执。
#[tauri::command]
pub fn prod_generative_send_confirm(
    state: State<'_, ProdState>,
    draft_id: u64,
    token: u64,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state.service.generative_send_confirm(draft_id, token),
    )
}

/// 为再次提交重新确认（失败、未知接单或已取消后签发新令牌）。
#[tauri::command]
pub fn prod_generative_draft_rearm_confirmation(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state.service.generative_draft_rearm_confirmation(draft_id),
    )
}

/// 取消本机等待或放弃未知接单请求；不保证远端已取消或不计费。
#[tauri::command]
pub fn prod_generative_request_cancel(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_request_cancel(draft_id))
}

/// 列出当前确认作品中因空间关系变更而将停用的生成项。
#[tauri::command]
pub fn prod_generative_placement_conflicts(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let conflicts = state
        .service
        .generative_placement_conflicts()
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(conflicts).map_err(|_| "service.generative.serialize".to_string())
}

/// 修边当前候选（不重新请求），推进候选代次使旧帧不能采用。
#[tauri::command]
pub fn prod_generative_draft_trim(
    state: State<'_, ProdState>,
    draft_id: u64,
    trim: GenerativeTrimInput,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_draft_trim(draft_id, trim))
}

/// 采用当前候选补片，核对实际呈现的候选代次与呈现帧凭据。
#[tauri::command]
pub fn prod_generative_adopt_patch_checked(
    state: State<'_, ProdState>,
    present: GenerativeAdoptPresent,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state.service.generative_adopt_patch_presented(&present),
    )
}

/// 采用当前背景候选，核对实际呈现的候选代次与呈现帧凭据。
#[tauri::command]
pub fn prod_generative_adopt_background_checked(
    state: State<'_, ProdState>,
    present: GenerativeAdoptPresent,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state
            .service
            .generative_adopt_background_presented(&present),
    )
}

/// 采用当前扩图候选，核对实际呈现的候选代次与呈现帧凭据。
#[tauri::command]
pub fn prod_generative_adopt_expansion_checked(
    state: State<'_, ProdState>,
    present: GenerativeAdoptPresent,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state.service.generative_adopt_expansion_presented(&present),
    )
}

/// 查询同一请求的结果，不重新提交生成。
#[tauri::command]
pub fn prod_generative_request_query(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_request_query(draft_id))
}

/// V4-24/3.1：把当前候选装配成画布呈现文档（与采用／出片同一放置融合口径），
/// 返回呈现代次；预览请求携带该代次即按候选渲染画布。
#[tauri::command]
pub fn prod_generative_candidate_present(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_candidate_present(draft_id))
}

/// V4-24/3.4：预检一次空间依据变更将影响的已采用生成项（不提交）。
#[tauri::command]
pub fn prod_generative_placement_conflicts_for_change(
    state: State<'_, ProdState>,
    change: GenerativeSpatialChange,
) -> Result<serde_json::Value, String> {
    draft_json(
        &state,
        state
            .service
            .generative_placement_conflicts_for_change(&change),
    )
}

/// V4-24/3.4：已采用生成项的本机停用、启用或移除（一步可撤销历史）。
#[tauri::command]
pub fn prod_generative_adopted_update(
    state: State<'_, ProdState>,
    req: GenerativeAdoptedUpdate,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_adopted_update(&req))
}

/// V4-24/3.4：一次确认内提交空间依据变更并随同停用受影响生成项（一步可撤销历史）。
#[tauri::command]
pub fn prod_generative_commit_spatial_change(
    state: State<'_, ProdState>,
    req: GenerativeSpatialCommit,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_commit_spatial_change(&req))
}

/// 读取已接纳任务状态（独立于当前活动草稿与照片）。
#[tauri::command]
pub fn prod_generative_task_view(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .generative_task_view()
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(view).map_err(|_| "service.generative.serialize".to_string())
}

/// 放弃已接纳任务（不改写已保存编辑或其它照片）。
#[tauri::command]
pub fn prod_generative_task_discard(
    state: State<'_, ProdState>,
    task_id: u64,
) -> Result<serde_json::Value, String> {
    state
        .service
        .generative_task_discard(task_id)
        .map_err(|error| state.fail(error))?;
    Ok(serde_json::json!({ "ok": true }))
}

/// V4-24：取消已接纳任务的本机等待或放弃未知接单；不保证远端已取消或不计费。
#[tauri::command]
pub fn prod_generative_task_cancel(
    state: State<'_, ProdState>,
    task_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_task_cancel(task_id))
}

/// V4-24：按已知服务请求编号查询已接纳任务的结果，不重新提交生成。
#[tauri::command]
pub fn prod_generative_task_query(
    state: State<'_, ProdState>,
    task_id: u64,
) -> Result<serde_json::Value, String> {
    draft_json(&state, state.service.generative_task_query(task_id))
}

/// 读取已接纳任务的候选图像字节（PNG），不依赖当前活动照片。
#[tauri::command]
pub fn prod_generative_task_candidate_image(
    state: State<'_, ProdState>,
    task_id: u64,
) -> Result<Response, String> {
    let bytes = state
        .service
        .generative_task_candidate_image(task_id)
        .map_err(|error| state.fail(error))?;
    Ok(Response::new(bytes))
}

/// 已取回的候选图像 PNG（用于候选预览）。
#[tauri::command]
pub fn prod_generative_candidate_image(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<Response, String> {
    let bytes = state
        .service
        .generative_candidate_image(draft_id)
        .map_err(|error| state.fail(error))?;
    Ok(Response::new(bytes))
}

/// 实际编码发送用的图像 PNG。
#[tauri::command]
pub fn prod_generative_preview_image(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<Response, String> {
    let bytes = state
        .service
        .generative_draft_preview_image(draft_id)
        .map_err(|error| state.fail(error))?;
    Ok(Response::new(bytes))
}

/// 实际编码发送用的蒙版 PNG。
#[tauri::command]
pub fn prod_generative_preview_mask(
    state: State<'_, ProdState>,
    draft_id: u64,
) -> Result<Response, String> {
    let bytes = state
        .service
        .generative_draft_preview_mask(draft_id)
        .map_err(|error| state.fail(error))?;
    Ok(Response::new(bytes))
}

/// V4-24/4.2 · 安装版验收专用模拟传输。
///
/// 仅在 `LUMICRAFT_AUTOTEST` 与 `LUMICRAFT_GENERATIVE_MOCK=1` 同时成立时安装：
/// 不联网、不读取密钥、不落盘请求或响应；按请求尺寸返回着色的确定性 PNG，
/// 供正式界面、服务接纳、候选复核与落盘路径的离线走查使用。
#[derive(Debug, Default)]
pub struct MockGenerativeTransport {
    submissions: AtomicU64,
}

impl MockGenerativeTransport {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl GenerativeTransport for MockGenerativeTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        if cancel() {
            return GenerativeSubmitOutcome::Cancelled {
                remote_cancelled: false,
            };
        }
        let n = self.submissions.fetch_add(1, Ordering::SeqCst) + 1;
        let (width, height) = request
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .unwrap_or((64, 64));
        let color: [u8; 3] = match request.operation {
            GenerativeOperation::Erase => [220, 70, 60],
            GenerativeOperation::Replace => [70, 180, 220],
            GenerativeOperation::Background => [90, 200, 110],
            GenerativeOperation::Outpaint => [220, 180, 60],
        };
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            let stripe = if (x / 8 + y / 8) % 2 == 1 { 12 } else { 0 };
            image::Rgba([
                color[0].saturating_add(stripe),
                color[1].saturating_add(stripe),
                color[2].saturating_add(stripe),
                255,
            ])
        });
        let mut cursor = std::io::Cursor::new(Vec::new());
        if image::DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .is_err()
        {
            return GenerativeSubmitOutcome::Rejected {
                code: "mock_encode_failed".to_string(),
            };
        }
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: cursor.into_inner(),
            request_id: format!("mock-req-{n}"),
        })
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        GenerativeQueryOutcome::Pending
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, lumicraft_service::ServiceError> {
        Err(lumicraft_service::ServiceError::Generative(
            "mock_download_unsupported".to_string(),
        ))
    }
}
