//! V3-25/1.2 · 生成式偏好：归档配置、凭据接口、启动静默与受限结果下载。
#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lumicraft_service::generative::{
    FailingCredentialStore, GenerativeOperation, GenerativeRequest, GenerativeSubmitOutcome,
    GenerativeTransport, MemoryCredentialStore, validate_result_url,
};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-prefs-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn key() -> String {
    format!("sk-proj-{}", "k".repeat(32))
}

#[derive(Debug, Default)]
struct FakeTransport {
    urls: Mutex<Vec<String>>,
    reply: Mutex<Option<Result<Vec<u8>, String>>>,
}

impl FakeTransport {
    fn calls(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }
}

impl GenerativeTransport for FakeTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        GenerativeSubmitOutcome::Rejected {
            code: "test".to_string(),
        }
    }

    fn download(&self, url: &str) -> Result<Vec<u8>, ServiceError> {
        self.urls.lock().unwrap().push(url.to_string());
        match self.reply.lock().unwrap().clone() {
            Some(Ok(bytes)) => Ok(bytes),
            Some(Err(code)) => Err(ServiceError::Generative(code)),
            None => Err(ServiceError::Generative("download_failed".to_string())),
        }
    }
}

#[test]
fn default_disabled_reports_missing_credential_and_requires_all_configuration() {
    let root = dir("defaults");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let store = Arc::new(MemoryCredentialStore::new());
    service.set_generative_credential_store(store.clone());
    assert_eq!(store.calls(), 0, "安装凭据接口不得读取钥匙串");
    assert!(!service.has_generative_transport());

    let view = service.generative_preferences().unwrap();
    assert_eq!(view.service, "openai");
    assert_eq!(view.provider, "OpenAI GPT Image API");
    assert_eq!(view.model, "gpt-image-2.5-sunburst");
    assert!(!view.enabled);
    assert!(!view.configured);
    assert_eq!(view.credential_reason, Some("credential_missing"));
    assert_eq!(view.operations.len(), 4);
    assert_eq!(
        view.operations
            .iter()
            .map(|op| op.operation)
            .collect::<Vec<_>>(),
        GenerativeOperation::ALL.to_vec()
    );
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("disabled"))
    );
    assert!(view.pricing.note.contains("失败"));

    // 启用但无密钥：逐操作不可用，原因是缺凭据。
    let view = service.generative_set_enabled(true).unwrap();
    assert!(view.enabled);
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("credential_missing"))
    );

    // 非法密钥不触碰凭据存储。
    let calls = store.calls();
    let error = service.generative_set_credential("short").unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.key_length");
    let bad = format!("sk-proj-{} space", "a".repeat(24));
    let error = service.generative_set_credential(&bad).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.key_characters");
    assert_eq!(store.calls(), calls);

    // 配置密钥后四项可用；改凭据推进确认代次。
    let epoch = service.generative_confirmation_epoch().unwrap();
    let view = service.generative_set_credential(&key()).unwrap();
    assert!(view.configured);
    assert_eq!(view.credential_reason, None);
    assert!(
        view.operations
            .iter()
            .all(|op| op.available && op.reason.is_none())
    );
    assert_eq!(store.secret().as_deref(), Some(key().as_str()));
    assert!(service.generative_confirmation_epoch().unwrap() > epoch);

    // 停用后不可用并推进确认代次。
    let epoch = service.generative_confirmation_epoch().unwrap();
    let view = service.generative_set_enabled(false).unwrap();
    assert!(!view.enabled);
    assert!(view.configured);
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("disabled"))
    );
    assert!(service.generative_confirmation_epoch().unwrap() > epoch);

    // 移除密钥后缺凭据，并推进确认代次。
    let epoch = service.generative_confirmation_epoch().unwrap();
    let view = service.generative_remove_credential().unwrap();
    assert!(!view.configured);
    assert_eq!(view.credential_reason, Some("credential_missing"));
    assert_eq!(store.secret(), None);
    assert!(service.generative_confirmation_epoch().unwrap() > epoch);
}

#[test]
fn unavailable_keychain_is_reported_and_save_fails_without_panic() {
    let root = dir("broken");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.set_generative_credential_store(Arc::new(FailingCredentialStore));

    let view = service.generative_set_enabled(true).unwrap();
    assert!(!view.configured);
    assert_eq!(view.credential_reason, Some("credential_unavailable"));
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("credential_unavailable"))
    );

    let error = service.generative_set_credential(&key()).unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.credential_unavailable"
    );
    let error = service.generative_remove_credential().unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.credential_unavailable"
    );
}

#[test]
fn config_persists_and_reopen_never_touches_credentials_or_network() {
    let root = dir("persist");
    let workspace = root.join("workspace");
    {
        let service = EditorService::new();
        service.attach_archive(&workspace).unwrap();
        service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
        let view = service.generative_set_enabled(true).unwrap();
        assert!(view.enabled);
        service.close_archive().unwrap();
    }

    let store = Arc::new(MemoryCredentialStore::new());
    let transport = Arc::new(FakeTransport::default());
    let service = EditorService::new();
    service.set_generative_credential_store(store.clone());
    service.set_generative_transport(transport.clone());
    service.attach_archive(&workspace).unwrap();
    assert_eq!(store.calls(), 0, "重启接档不得读取钥匙串");
    assert!(transport.calls().is_empty(), "重启接档不得联网");
    assert!(service.has_generative_credential_store());
    assert!(service.has_generative_transport());

    let view = service.generative_preferences().unwrap();
    assert!(view.enabled, "启用状态应随档库恢复");
    assert_eq!(view.model, "gpt-image-2.5-sunburst");
    assert!(view.updated_at > 0);
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("credential_missing"))
    );
}

#[test]
fn restricted_download_requires_verified_url_and_drops_auth() {
    let root = dir("download");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let transport = Arc::new(FakeTransport::default());
    service.set_generative_transport(transport.clone());

    // 未授权链接在调用传输前拒绝，不透传任何内容。
    for (url, code) in [
        (
            "http://api.openai.com/v1/out.png",
            "service.generative.result_url_https",
        ),
        (
            "https://evil.example/out.png",
            "service.generative.result_url_host_unverified",
        ),
        (
            "https://api.openai.com:8443/out.png",
            "service.generative.result_url_host_unverified",
        ),
        (
            "https://user@api.openai.com/out.png",
            "service.generative.result_url_host_unverified",
        ),
    ] {
        let error = service.generative_download_result(url).unwrap_err();
        assert_eq!(error.stable_code(), code);
        assert!(!error.stable_code().contains("api.openai.com"));
    }
    assert_eq!(transport.calls().len(), 0);
    assert!(validate_result_url("https://api.openai.com/v1/out.png?sig=ok").is_ok());

    let url = "https://api.openai.com/v1/out.png?sig=ok";
    *transport.reply.lock().unwrap() = Some(Ok(vec![1, 2, 3]));
    assert_eq!(
        service.generative_download_result(url).unwrap(),
        vec![1, 2, 3]
    );
    assert_eq!(transport.calls(), vec![url.to_string()]);

    // 传输失败按稳定码返回，不在错误文本里带链接或签名。
    *transport.reply.lock().unwrap() = Some(Err("download_redirect".to_string()));
    let error = service.generative_download_result(url).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.download_redirect");
    assert!(!error.stable_code().contains("sig="));
    assert!(!error.stable_code().contains("api.openai.com"));
}

#[test]
fn missing_transport_or_archive_is_reported_explicitly() {
    let detached = EditorService::new();
    let error = detached.generative_preferences().unwrap_err();
    assert_eq!(error.stable_code(), "service.session.none");
    let error = detached
        .generative_download_result("https://api.openai.com/out.png")
        .unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.transport_unavailable"
    );

    let root = dir("no-transport");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let error = service
        .generative_download_result("https://api.openai.com/out.png")
        .unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.transport_unavailable"
    );
    let error = service.generative_set_credential(&key()).unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.credential_store_unavailable"
    );
}
