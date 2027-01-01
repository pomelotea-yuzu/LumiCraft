//! V4-23：公共 JSON 信封、稳定状态与退出编码。

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Failed,
    InvalidRequest,
    Partial,
}

impl Status {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::InvalidRequest => "invalid_request",
            Self::Partial => "partial",
        }
    }

    #[must_use]
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Failed => 1,
            Self::InvalidRequest => 2,
            Self::Partial => 3,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl ErrorBody {
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    #[must_use]
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub schema_version: u32,
    pub command: Option<String>,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Envelope {
    #[must_use]
    pub fn new(
        command: Option<&str>,
        status: Status,
        result: Option<Value>,
        error: Option<ErrorBody>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            command: command.map(str::to_owned),
            status: status.as_str(),
            result,
            error,
            extra: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with_extra(mut self, key: &str, value: Value) -> Self {
        self.extra.insert(key.to_owned(), value);
        self
    }

    #[must_use]
    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            json!({
                "schemaVersion": SCHEMA_VERSION,
                "command": self.command,
                "status": Status::Failed.as_str(),
                "error": {"code": "json.encode_failed", "message": "信封无法序列化"}
            })
            .to_string()
        })
    }
}

#[derive(Debug)]
pub struct Outcome {
    pub status: Status,
    pub result: Option<Value>,
    pub error: Option<ErrorBody>,
    pub human: String,
    pub diagnostics: String,
    pub extra: Vec<(&'static str, Value)>,
}

impl Outcome {
    #[must_use]
    pub fn ok(result: Value) -> Self {
        Self {
            status: Status::Ok,
            result: Some(result),
            error: None,
            human: String::new(),
            diagnostics: String::new(),
            extra: Vec::new(),
        }
    }

    #[must_use]
    pub fn failed(code: &str, message: impl Into<String>) -> Self {
        Self {
            status: Status::Failed,
            result: None,
            error: Some(ErrorBody::new(code, message)),
            human: String::new(),
            diagnostics: String::new(),
            extra: Vec::new(),
        }
    }

    #[must_use]
    pub fn invalid(code: &str, message: impl Into<String>) -> Self {
        let mut out = Self::failed(code, message);
        out.status = Status::InvalidRequest;
        out
    }

    #[must_use]
    pub fn into_envelope(self, command: Option<&str>) -> Envelope {
        let mut env = Envelope::new(command, self.status, self.result, self.error);
        for (k, v) in self.extra {
            env.extra.insert(k.to_owned(), v);
        }
        env
    }
}

/// 统一输出：JSON 模式 stdout 只有一个对象（诊断走 stderr），普通模式输出人读文本。
#[must_use]
pub fn emit(
    json_mode: bool,
    envelope: &Envelope,
    human: &str,
    diagnostics: &str,
) -> std::process::ExitCode {
    let code = Status::from_str(envelope.status)
        .unwrap_or(Status::Failed)
        .exit_code();
    if json_mode {
        println!("{}", envelope.to_json_string());
        if !diagnostics.trim().is_empty() {
            eprint!("{diagnostics}");
        }
    } else if code == 0 {
        print!("{human}");
        if !diagnostics.trim().is_empty() {
            eprint!("{diagnostics}");
        }
    } else {
        let text: &str = if human.trim().is_empty() {
            diagnostics
        } else {
            human
        };
        eprint!("{text}");
        if !human.trim().is_empty() && !diagnostics.trim().is_empty() {
            eprint!("{diagnostics}");
        }
    }
    std::process::ExitCode::from(code)
}

impl Status {
    #[must_use]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "ok" => Some(Self::Ok),
            "failed" => Some(Self::Failed),
            "invalid_request" => Some(Self::InvalidRequest),
            "partial" => Some(Self::Partial),
            _ => None,
        }
    }
}
