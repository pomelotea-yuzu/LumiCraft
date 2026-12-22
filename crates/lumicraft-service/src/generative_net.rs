//! V3-25 · 受限结果下载：仅 HTTPS、仅核验主机、拒绝重定向、不继承提交密钥、有界读取。
//!
//! curl 配置经标准输入传入，签名链接与将来可能加入的请求头不出现在进程参数里；
//! 下载请求不带认证头，响应体写入独占临时文件并按状态行与长度上限核对。

use std::fs;
use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::ServiceError;
use crate::generative::{
    GenerativeQueryOutcome, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    MAX_RESULT_BYTES, parse_download_status, validate_download_reply, validate_result_url,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 走系统 curl 的生成式结果传输；仅用于 macOS／Linux 桌面构建。
#[derive(Debug, Default)]
pub struct CurlGenerativeTransport;

impl CurlGenerativeTransport {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// 构造下载用 curl 配置：只用 HTTPS、不跟随重定向、限时限额、不附认证头。
    #[must_use]
    pub fn download_config(url: &str, output_path: &str) -> String {
        format!(
            "url = \"{url}\"\nprotocol = \"=https\"\nmax-redirs = \"0\"\nconnect-timeout = \"15\"\nmax-time = \"120\"\nmax-filesize = \"{MAX_RESULT_BYTES}\"\nsilent\nshow-error\nwrite-out = \"\\n%{{http_code}} %{{content_type}}\"\noutput = \"{output_path}\"\n"
        )
    }

    pub(crate) fn download_inner(url: &str) -> Result<Vec<u8>, ServiceError> {
        validate_result_url(url).map_err(|code| ServiceError::Generative(code.to_string()))?;
        let seq = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "lumicraft-generative-result-{}-{seq}.bin",
            std::process::id()
        ));
        let output = path.to_string_lossy().to_string();
        let config = Self::download_config(url, &output);
        let mut child = Command::new("/usr/bin/curl")
            .args(["--config", "-", "--no-progress-meter"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ServiceError::Generative("download_spawn".to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(config.as_bytes())
                .map_err(|_| ServiceError::Generative("download_spawn".to_string()))?;
        }
        let reply = child
            .wait_with_output()
            .map_err(|_| ServiceError::Generative("download_wait".to_string()))?;
        let stdout = String::from_utf8_lossy(&reply.stdout);
        let Some((status, content_type)) = parse_download_status(&stdout) else {
            let _ = fs::remove_file(&path);
            return Err(ServiceError::Generative("download_failed".to_string()));
        };
        if let Err(code) = validate_download_reply(status, &content_type, file_len(&path)) {
            let _ = fs::remove_file(&path);
            return Err(ServiceError::Generative(code.to_string()));
        }
        let bytes = read_bounded(&path);
        let _ = fs::remove_file(&path);
        let bytes = bytes?;
        validate_download_reply(status, &content_type, bytes.len() as u64)
            .map_err(|code| ServiceError::Generative(code.to_string()))?;
        Ok(bytes)
    }
}

fn file_len(path: &std::path::Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn read_bounded(path: &std::path::Path) -> Result<Vec<u8>, ServiceError> {
    let file = fs::File::open(path)
        .map_err(|_| ServiceError::Generative("download_missing".to_string()))?;
    let mut bytes = Vec::new();
    file.take(MAX_RESULT_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ServiceError::Generative("download_read".to_string()))?;
    Ok(bytes)
}

impl GenerativeTransport for CurlGenerativeTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        crate::generative_openai::submit(request, cancel)
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        // OpenAI Images API 为同步返回，不提供按请求 ID 查询状态的接口。
        GenerativeQueryOutcome::Unsupported
    }

    fn download(&self, url: &str) -> Result<Vec<u8>, ServiceError> {
        Self::download_inner(url)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn download_config_is_https_only_and_carries_no_auth_header() {
        let config = CurlGenerativeTransport::download_config(
            "https://api.openai.com/v1/images/out.png?sig=abc",
            "/tmp/out.bin",
        );
        assert!(config.contains("url = \"https://api.openai.com/v1/images/out.png?sig=abc\""));
        assert!(config.contains("protocol = \"=https\""));
        assert!(config.contains("max-redirs = \"0\""));
        assert!(config.contains("max-filesize = \"67108864\""));
        assert!(!config.to_ascii_lowercase().contains("authorization"));
        assert!(!config.to_ascii_lowercase().contains("x-key"));
        assert!(!config.to_ascii_lowercase().contains("bearer"));
    }

    #[test]
    fn transport_rejects_unverified_url_without_spawning_curl() {
        let transport = CurlGenerativeTransport::new();
        let error = transport
            .download("http://api.openai.com/a.png")
            .unwrap_err();
        assert_eq!(error.stable_code(), "service.generative.result_url_https");
        let error = transport
            .download("https://evil.example/a.png")
            .unwrap_err();
        assert_eq!(
            error.stable_code(),
            "service.generative.result_url_host_unverified"
        );
    }
}
