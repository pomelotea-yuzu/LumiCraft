//! V3-25 · `OpenAI` GPT Image 适配：生成／编辑请求组包、受限响应解析与结果取回。
//!
//! 密钥、描述、照片与原始响应只进入配置文件或独占临时文件，不进日志、错误文本与
//! 进程参数；提交只发往 `api.openai.com`，不跟随重定向。响应错误按「明确未受理」
//! 与「可能已受理计费」分类，前者不进未知状态，后者可查询、取消或重新确认重试。

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::Value;

use crate::generative::{
    GENERATIVE_API_BASE, GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome,
    validate_result_url,
};
use crate::generative_net::CurlGenerativeTransport;
use crate::generative_temp::PayloadSet;

const MAX_RESPONSE_BYTES: u64 = 96 * 1024 * 1024;
const MAX_HEADER_BYTES: u64 = 64 * 1024;
const REQUEST_TIMEOUT_SECS: u32 = 300;
/// multipart 边界唯一序号；只用于组包，不涉及文件命名。
static BOUNDARY_SEQ: AtomicU64 = AtomicU64::new(0);

/// 组包结果：端点、内容类型与请求体字节。
#[derive(Debug)]
pub(crate) struct RequestBody {
    pub endpoint: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// 按是否有图像选择纯文本生成或图像编辑接口，并生成冻结请求体。
///
/// # Errors
///
/// 请求字段缺失、非法或序列化失败。
pub(crate) fn build_request_body(request: &GenerativeRequest) -> Result<RequestBody, &'static str> {
    validate_request(request)?;
    match (request.image_png.as_ref(), request.mask_png.as_ref()) {
        (None, None) => {
            let payload = serde_json::json!({
                "model": request.model,
                "prompt": request.prompt,
                "size": request.size,
                "quality": request.quality,
                "n": 1,
                "output_format": "png",
            });
            let bytes = serde_json::to_vec(&payload).map_err(|_| "encode_body")?;
            Ok(RequestBody {
                endpoint: format!("{GENERATIVE_API_BASE}/images/generations"),
                content_type: "application/json".to_string(),
                bytes,
            })
        }
        (Some(image), mask) => {
            let seq = BOUNDARY_SEQ.fetch_add(1, Ordering::SeqCst);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let boundary = format!("----lumicraft{nanos:x}{seq:x}");
            let mut body = Vec::new();
            for (name, value) in [
                ("model", request.model.as_str()),
                ("prompt", request.prompt.as_str()),
                ("size", request.size.as_str()),
                ("quality", request.quality.as_str()),
                ("output_format", "png"),
            ] {
                append_text_part(&mut body, &boundary, name, value);
            }
            append_file_part(&mut body, &boundary, "image[]", "image.png", image);
            if let Some(mask_bytes) = mask {
                append_file_part(&mut body, &boundary, "mask", "mask.png", mask_bytes);
            }
            body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            Ok(RequestBody {
                endpoint: format!("{GENERATIVE_API_BASE}/images/edits"),
                content_type: format!("multipart/form-data; boundary={boundary}"),
                bytes: body,
            })
        }
        (None, Some(_)) => Err("mask_without_image"),
    }
}

fn validate_request(request: &GenerativeRequest) -> Result<(), &'static str> {
    if request.api_key.is_empty() || request.model.is_empty() || request.prompt.is_empty() {
        return Err("request_invalid");
    }
    if request.size.len() > 32
        || request.quality.len() > 32
        || request.model.len() > 128
        || request.prompt.len() > 128 * 1024
    {
        return Err("request_invalid");
    }
    if request
        .api_key
        .bytes()
        .any(|byte| byte == b'\r' || byte == b'\n' || byte == 0)
    {
        return Err("request_invalid");
    }
    if request.image_png.as_ref().is_some_and(Vec::is_empty)
        || request.mask_png.as_ref().is_some_and(Vec::is_empty)
    {
        return Err("request_invalid");
    }
    Ok(())
}

fn append_text_part(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(value.as_bytes());
    body.extend_from_slice(b"\r\n");
}

fn append_file_part(body: &mut Vec<u8>, boundary: &str, name: &str, filename: &str, bytes: &[u8]) {
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
}

fn quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 构造提交用 curl 配置：只 HTTPS、拒绝重定向，密钥与请求体路径经 stdin 配置传递。
pub(crate) fn build_curl_config(
    endpoint: &str,
    content_type: &str,
    api_key: &str,
    body_path: &Path,
    reply_path: &Path,
    header_path: &Path,
) -> String {
    format!(
        "url = \"{}\"\nrequest = \"POST\"\nheader = \"Authorization: Bearer {}\"\nheader = \"Content-Type: {}\"\nheader = \"Accept: application/json\"\ndata-binary = \"@{}\"\noutput = \"{}\"\ndump-header = \"{}\"\nsilent\nshow-error\nmax-redirs = \"0\"\nconnect-timeout = \"15\"\nmax-time = \"{}\"\n",
        quote(endpoint),
        quote(api_key),
        quote(content_type),
        quote(&body_path.to_string_lossy()),
        quote(&reply_path.to_string_lossy()),
        quote(&header_path.to_string_lossy()),
        REQUEST_TIMEOUT_SECS
    )
}

/// 提交用载荷文件组：body（请求体）、reply（响应体）、head（响应头）。
/// 全部位于本机用户专用暂存目录，独占创建并由守卫统一清理。
pub(crate) struct SubmitPayloads {
    pub body_path: PathBuf,
    pub reply_path: PathBuf,
    pub header_path: PathBuf,
    _guard: PayloadSet,
}

impl SubmitPayloads {
    /// 独占创建三份载荷；任何一步失败即整体失败且不遗留半成品。
    pub(crate) fn create(body_bytes: &[u8]) -> Result<Self, &'static str> {
        let guard = PayloadSet::create(&["body", "reply", "head"]).map_err(|_| "provider_spawn")?;
        let paths = guard.paths().to_vec();
        let Some(body_path) = paths.first().cloned() else {
            return Err("provider_spawn");
        };
        let Some(reply_path) = paths.get(1).cloned() else {
            return Err("provider_spawn");
        };
        let Some(header_path) = paths.get(2).cloned() else {
            return Err("provider_spawn");
        };
        if std::fs::write(&body_path, body_bytes).is_err() {
            return Err("provider_spawn");
        }
        Ok(Self {
            body_path,
            reply_path,
            header_path,
            _guard: guard,
        })
    }
}

/// 提交一次生成请求；取消时立即结束本机等待并尽力终止子进程。
#[allow(
    clippy::too_many_lines,
    reason = "提交、等待与状态分类集中在一个适配入口"
)]
pub(crate) fn submit(
    request: &GenerativeRequest,
    cancel: &dyn Fn() -> bool,
) -> GenerativeSubmitOutcome {
    let body = match build_request_body(request) {
        Ok(body) => body,
        Err(code) => {
            return GenerativeSubmitOutcome::Rejected {
                code: code.to_string(),
            };
        }
    };
    let payloads = match SubmitPayloads::create(&body.bytes) {
        Ok(payloads) => payloads,
        Err(code) => {
            return GenerativeSubmitOutcome::Rejected {
                code: code.to_string(),
            };
        }
    };
    let body_path = &payloads.body_path;
    let reply_path = &payloads.reply_path;
    let header_path = &payloads.header_path;
    let config = build_curl_config(
        &body.endpoint,
        &body.content_type,
        &request.api_key,
        body_path,
        reply_path,
        header_path,
    );
    let Ok(mut child) = Command::new("/usr/bin/curl")
        .args(["--config", "-", "--no-progress-meter"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return GenerativeSubmitOutcome::Rejected {
            code: "provider_spawn".to_string(),
        };
    };
    if let Some(mut stdin) = child.stdin.take()
        && stdin.write_all(config.as_bytes()).is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        return GenerativeSubmitOutcome::Rejected {
            code: "provider_spawn".to_string(),
        };
    }
    let exit = loop {
        if cancel() {
            let _ = child.kill();
            let _ = child.wait();
            return GenerativeSubmitOutcome::Cancelled {
                remote_cancelled: false,
            };
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return GenerativeSubmitOutcome::Unknown {
                    code: "provider_wait".to_string(),
                    request_id: String::new(),
                };
            }
        }
    };
    let mut stdout = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(1024).read_to_string(&mut stdout);
    }
    let request_id = read_request_id(header_path);
    let Some(status) = exit else {
        return GenerativeSubmitOutcome::Unknown {
            code: "provider_wait".to_string(),
            request_id,
        };
    };
    if !status.success() {
        return match status.code().unwrap_or(-1) {
            6 | 7 | 35 | 51 | 60 => GenerativeSubmitOutcome::Rejected {
                code: "provider_unreachable".to_string(),
            },
            63 => GenerativeSubmitOutcome::Unknown {
                code: "provider_response_too_large".to_string(),
                request_id,
            },
            _ => GenerativeSubmitOutcome::Unknown {
                code: "provider_unknown".to_string(),
                request_id,
            },
        };
    }
    let http_status: Option<u16> = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| line.trim().parse().ok());
    let Some(http_status) = http_status else {
        return GenerativeSubmitOutcome::Unknown {
            code: "provider_bad_response".to_string(),
            request_id,
        };
    };
    interpret_http(http_status, reply_path, &request_id)
}

fn interpret_http(
    http_status: u16,
    reply_path: &Path,
    request_id: &str,
) -> GenerativeSubmitOutcome {
    match http_status {
        200..=299 => parse_success_reply(reply_path, request_id),
        401 | 403 => GenerativeSubmitOutcome::Rejected {
            code: "provider_unauthorized".to_string(),
        },
        402 => GenerativeSubmitOutcome::Rejected {
            code: "provider_quota".to_string(),
        },
        429 => GenerativeSubmitOutcome::Rejected {
            code: "provider_rate_limited".to_string(),
        },
        300..=399 => GenerativeSubmitOutcome::Rejected {
            code: "provider_redirect".to_string(),
        },
        400 | 404 | 409 | 413 | 422 => GenerativeSubmitOutcome::Rejected {
            code: "provider_rejected".to_string(),
        },
        400..=499 => GenerativeSubmitOutcome::Rejected {
            code: "provider_http".to_string(),
        },
        500..=599 => GenerativeSubmitOutcome::Unknown {
            code: "provider_unavailable".to_string(),
            request_id: request_id.to_string(),
        },
        _ => GenerativeSubmitOutcome::Unknown {
            code: "provider_http".to_string(),
            request_id: request_id.to_string(),
        },
    }
}

fn parse_success_reply(reply_path: &Path, request_id: &str) -> GenerativeSubmitOutcome {
    let len = fs::metadata(reply_path).map_or(u64::MAX, |meta| meta.len());
    if len > MAX_RESPONSE_BYTES {
        return GenerativeSubmitOutcome::Unknown {
            code: "provider_response_too_large".to_string(),
            request_id: request_id.to_string(),
        };
    }
    let Ok(file) = fs::File::open(reply_path) else {
        return GenerativeSubmitOutcome::Unknown {
            code: "provider_bad_response".to_string(),
            request_id: request_id.to_string(),
        };
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_RESPONSE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_RESPONSE_BYTES
    {
        return GenerativeSubmitOutcome::Unknown {
            code: "provider_bad_response".to_string(),
            request_id: request_id.to_string(),
        };
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return GenerativeSubmitOutcome::Unknown {
            code: "provider_bad_response".to_string(),
            request_id: request_id.to_string(),
        };
    };
    let item = value.get("data").and_then(|data| data.get(0));
    if let Some(encoded) = item
        .and_then(|item| item.get("b64_json"))
        .and_then(Value::as_str)
    {
        let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(encoded.trim()) else {
            return GenerativeSubmitOutcome::Unknown {
                code: "provider_bad_image".to_string(),
                request_id: request_id.to_string(),
            };
        };
        if decoded.is_empty() {
            return GenerativeSubmitOutcome::Unknown {
                code: "provider_bad_image".to_string(),
                request_id: request_id.to_string(),
            };
        }
        return GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: decoded,
            request_id: request_id.to_string(),
        });
    }
    if let Some(url) = item
        .and_then(|item| item.get("url"))
        .and_then(Value::as_str)
    {
        if validate_result_url(url).is_err() {
            return GenerativeSubmitOutcome::Unknown {
                code: "provider_result_host".to_string(),
                request_id: request_id.to_string(),
            };
        }
        return match CurlGenerativeTransport::download_inner(url) {
            Ok(image_bytes) if !image_bytes.is_empty() => {
                GenerativeSubmitOutcome::Ready(GenerativeReply {
                    image_bytes,
                    request_id: request_id.to_string(),
                })
            }
            _ => GenerativeSubmitOutcome::Unknown {
                code: "provider_download_failed".to_string(),
                request_id: request_id.to_string(),
            },
        };
    }
    if value.get("error").is_some() {
        return GenerativeSubmitOutcome::Rejected {
            code: "provider_rejected".to_string(),
        };
    }
    GenerativeSubmitOutcome::Unknown {
        code: "provider_bad_response".to_string(),
        request_id: request_id.to_string(),
    }
}

fn read_request_id(header_path: &Path) -> String {
    let mut bytes = Vec::new();
    let Ok(file) = fs::File::open(header_path) else {
        return String::new();
    };
    if file.take(MAX_HEADER_BYTES).read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("x-request-id")
        {
            let value = value.trim();
            if !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            {
                return value.to_string();
            }
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn request(with_mask: bool) -> GenerativeRequest {
        GenerativeRequest {
            operation: crate::generative::GenerativeOperation::Replace,
            prompt: "a red apple".to_string(),
            model: "gpt-image-2.5-sunburst".to_string(),
            quality: "medium".to_string(),
            size: "1024x1024".to_string(),
            image_png: Some(vec![1, 2, 3]),
            mask_png: with_mask.then(|| vec![4, 5, 6]),
            api_key: "sk-proj-testkey".to_string(),
        }
    }

    #[test]
    fn background_request_is_text_only_json_to_generations() {
        let mut req = request(false);
        req.image_png = None;
        req.mask_png = None;
        let body = build_request_body(&req).unwrap();
        assert_eq!(
            body.endpoint,
            "https://api.openai.com/v1/images/generations"
        );
        assert_eq!(body.content_type, "application/json");
        let json: Value = serde_json::from_slice(&body.bytes).unwrap();
        assert_eq!(json["model"], "gpt-image-2.5-sunburst");
        assert_eq!(json["prompt"], "a red apple");
        assert_eq!(json["size"], "1024x1024");
        assert_eq!(json["quality"], "medium");
        assert_eq!(json["n"], 1);
        assert_eq!(json["output_format"], "png");
        assert!(json.get("image").is_none() && json.get("mask").is_none());
    }

    #[test]
    fn edit_request_is_multipart_with_image_and_mask() {
        let body = build_request_body(&request(true)).unwrap();
        assert_eq!(body.endpoint, "https://api.openai.com/v1/images/edits");
        assert!(
            body.content_type
                .starts_with("multipart/form-data; boundary=")
        );
        let boundary = body
            .content_type
            .split("boundary=")
            .nth(1)
            .unwrap()
            .to_string();
        let text = String::from_utf8_lossy(&body.bytes);
        assert!(text.contains(&format!("--{boundary}\r\n")));
        for field in ["model", "prompt", "size", "quality", "output_format"] {
            assert!(text.contains(&format!("name=\"{field}\"")));
        }
        assert!(text.contains("name=\"image[]\"; filename=\"image.png\""));
        assert!(text.contains("name=\"mask\"; filename=\"mask.png\""));
        assert!(text.contains("a red apple"));
        assert!(text.contains(&format!("--{boundary}--\r\n")));
        // 蒙版可选：只有图像时仍使用编辑接口且无 mask 段。
        let without_mask = build_request_body(&request(false)).unwrap();
        let text = String::from_utf8_lossy(&without_mask.bytes);
        assert!(!text.contains("name=\"mask\""));
        // 有蒙版无图像被拒。
        let mut bad = request(true);
        bad.image_png = None;
        assert_eq!(build_request_body(&bad).unwrap_err(), "mask_without_image");
    }

    #[test]
    fn curl_config_keeps_secrets_out_of_argv_and_blocks_redirects() {
        let config = build_curl_config(
            "https://api.openai.com/v1/images/edits",
            "multipart/form-data; boundary=abc",
            "sk-proj-testkey",
            Path::new("/tmp/body.bin"),
            Path::new("/tmp/reply.json"),
            Path::new("/tmp/head.txt"),
        );
        assert!(config.contains("url = \"https://api.openai.com/v1/images/edits\""));
        assert!(config.contains("Authorization: Bearer sk-proj-testkey"));
        assert!(config.contains("max-redirs = \"0\""));
        assert!(config.contains("data-binary = \"@/tmp/body.bin\""));
        assert!(config.contains("output = \"/tmp/reply.json\""));
        assert!(config.contains("dump-header = \"/tmp/head.txt\""));
        // 描述与像素不在配置里，而在请求体文件。
        assert!(!config.contains("a red apple"));
    }

    #[test]
    fn request_validation_rejects_missing_or_injected_fields() {
        let mut empty_prompt = request(true);
        empty_prompt.prompt = String::new();
        assert_eq!(
            build_request_body(&empty_prompt).unwrap_err(),
            "request_invalid"
        );
        let mut newline_key = request(true);
        newline_key.api_key = "sk-proj\nbad".to_string();
        assert_eq!(
            build_request_body(&newline_key).unwrap_err(),
            "request_invalid"
        );
        let mut huge_prompt = request(true);
        huge_prompt.prompt = "a".repeat(128 * 1024 + 1);
        assert_eq!(
            build_request_body(&huge_prompt).unwrap_err(),
            "request_invalid"
        );
    }

    #[test]
    fn http_status_classification_separates_rejected_and_unknown() {
        let missing = Path::new("/nonexistent/lc-reply.json");
        assert!(matches!(
            interpret_http(401, missing, "r1"),
            GenerativeSubmitOutcome::Rejected { code } if code == "provider_unauthorized"
        ));
        assert!(matches!(
            interpret_http(429, missing, "r1"),
            GenerativeSubmitOutcome::Rejected { code } if code == "provider_rate_limited"
        ));
        assert!(matches!(
            interpret_http(302, missing, "r1"),
            GenerativeSubmitOutcome::Rejected { code } if code == "provider_redirect"
        ));
        assert!(matches!(
            interpret_http(400, missing, "r1"),
            GenerativeSubmitOutcome::Rejected { code } if code == "provider_rejected"
        ));
        assert!(matches!(
            interpret_http(500, missing, "r1"),
            GenerativeSubmitOutcome::Unknown { code, request_id } if code == "provider_unavailable" && request_id == "r1"
        ));
    }

    #[test]
    fn success_reply_decodes_b64_and_rejects_bad_payloads() {
        let dir = std::env::temp_dir().join(format!("lc-v325-openai-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let reply = dir.join("reply.json");
        fs::write(&reply, r#"{"data":[{"b64_json":"AQID"}]}"#).unwrap();
        match parse_success_reply(&reply, "req-1") {
            GenerativeSubmitOutcome::Ready(reply) => {
                assert_eq!(reply.image_bytes, vec![1, 2, 3]);
                assert_eq!(reply.request_id, "req-1");
            }
            other => panic!("expected ready, got {other:?}"),
        }
        fs::write(&reply, r#"{"data":[{"url":"https://evil.example/a.png"}]}"#).unwrap();
        assert!(matches!(
            parse_success_reply(&reply, "req-1"),
            GenerativeSubmitOutcome::Unknown { code, .. } if code == "provider_result_host"
        ));
        fs::write(&reply, "not json").unwrap();
        assert!(matches!(
            parse_success_reply(&reply, "req-1"),
            GenerativeSubmitOutcome::Unknown { code, .. } if code == "provider_bad_response"
        ));
        fs::write(&reply, r#"{"error":{"message":"blocked"}}"#).unwrap();
        assert!(matches!(
            parse_success_reply(&reply, "req-1"),
            GenerativeSubmitOutcome::Rejected { code } if code == "provider_rejected"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_id_header_is_sanitized() {
        let dir = std::env::temp_dir().join(format!("lc-v325-head-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let head = dir.join("head.txt");
        fs::write(
            &head,
            "HTTP/2 200\r\ncontent-type: application/json\r\nX-Request-Id: req_abc-123\r\n",
        )
        .unwrap();
        assert_eq!(read_request_id(&head), "req_abc-123");
        fs::write(&head, "x-request-id: bad value!\r\n").unwrap();
        assert_eq!(read_request_id(&head), "");
        let _ = fs::remove_dir_all(&dir);
    }
}
