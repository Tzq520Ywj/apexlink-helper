use serde::Serialize;

/// 统一错误类型：前端拿到的永远是中文人话 + 机器可读的 kind。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl AppError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        let d = detail.into();
        if !d.trim().is_empty() {
            self.detail = Some(d);
        }
        self
    }

    pub fn invalid_key(detail: impl Into<String>) -> Self {
        Self::new(
            "invalid_key",
            "密钥无效或已失效。请到控制台检查密钥是否被删除、禁用或复制不完整。",
        )
        .with_detail(detail)
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new("network", message)
    }

    pub fn io(context: &str, e: impl std::fmt::Display) -> Self {
        Self::new("io", format!("{context}：{e}"))
    }

    pub fn config_parse(path: &str, detail: impl Into<String>) -> Self {
        Self::new(
            "config_parse",
            format!("配置文件 {path} 格式无法解析，为避免破坏你的内容，本次没有写入。请手动检查该文件后重试。"),
        )
        .with_detail(detail)
    }

    pub fn not_ready(message: impl Into<String>) -> Self {
        Self::new("not_ready", message)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", format!("文件读写失败：{e}"))
    }
}
