use serde::{Deserialize, Serialize};

// ===== 站点实体 =====

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupInfo {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub rate_multiplier: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub email: String,
    pub username: String,
    pub user_id: i64,
    /// 注册时间（站点 user 对象中的 created_at / created_at 等字段，未知为 None）
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub key_id: Option<i64>,
    pub name: String,
    pub masked: String,
    pub group_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyValidation {
    pub valid: bool,
    pub models: Vec<String>,
    pub group: Option<GroupInfo>,
    pub latency_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginCaptchaConfig {
    /// 站点是否开启了人机验证（从 /api/v1/settings/public 实时读取）
    pub enabled: bool,
    /// "turnstile" | "unsupported" | "none"
    pub provider: String,
    /// Turnstile site key（仅 provider == "turnstile" 时返回，不硬编码）
    pub site_key: Option<String>,
    /// 无法直接支持时的提示文案
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthOutcome {
    pub requires_2fa: bool,
    pub temp_token: Option<String>,
    pub email_masked: Option<String>,
    pub account: Option<AccountInfo>,
    pub key: Option<KeyInfo>,
    pub groups: Vec<GroupInfo>,
    pub validation: Option<KeyValidation>,
}

// ===== 工具检测 =====

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallCommand {
    pub label: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub config_dir_exists: bool,
    pub install_commands: Vec<InstallCommand>,
}

// ===== 配置状态 =====

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldStatus {
    pub label: String,
    pub value: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFileStatus {
    pub tool: String,
    pub path: String,
    pub exists: bool,
    pub configured: bool,
    pub drift: bool,
    pub parse_error: Option<String>,
    pub fields: Vec<FieldStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileResult {
    pub path: String,
    pub action: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub backup_id: String,
    pub files: Vec<FileResult>,
    pub tools: ToolSelection,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolSelection {
    pub claude_code: bool,
    pub codex: bool,
}

// ===== 备份 =====

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFileEntry {
    pub original_path: String,
    pub backup_name: String,
    pub existed: bool,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub safety_backup_id: String,
    pub restored_from: String,
    pub files: Vec<FileResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub id: String,
    pub created_at: String,
    pub reason: String,
    pub files: Vec<BackupFileEntry>,
}

// ===== 连接测试 =====

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestAttempt {
    pub ok: bool,
    pub status: Option<u16>,
    pub ttfb_ms: u64,
    pub total_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub model_count: usize,
    pub attempts: Vec<TestAttempt>,
    pub message: String,
}

// ===== 技能 / MCP =====

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillView {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub installed: bool,
    pub enabled: bool,
    pub custom: bool,
    pub targets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub command_display: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    pub claude: bool,
    pub codex: bool,
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedMcp {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestMcpResult {
    pub ok: bool,
    pub message: String,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatReply {
    pub content: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfigView {
    pub seq: u64,
    pub version: Option<String>,
    pub min_version: Option<String>,
    pub update_base: String,
    pub announcement: Option<String>,
    pub announcement_version: Option<String>,
    pub group_rates: std::collections::BTreeMap<String, f64>,
    pub support_quick_questions: Vec<String>,
    pub support_model: Option<String>,
    pub anti_debug: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityStatus {
    pub debugger_detected: bool,
    pub anti_debug_enabled: bool,
    pub pinning_active: bool,
    pub local_encryption: bool,
    pub integrity_ok: bool,
    pub exe_sha256: String,
    pub warning: Option<String>,
}

// ===== 状态总览 / 自定义接口 / 线路状态 / 模型目录 =====

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomProfile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub key_masked: String,
    pub models: Vec<String>,
    pub current_model: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountOverview {
    /// "ok" | "need_login" | "custom_zone" | "not_connected" | "error" | "session_expired"
    pub status: String,
    pub balance_usd: Option<f64>,
    pub today_cost_usd: Option<f64>,
    pub total_cost_usd: Option<f64>,
    pub today_requests: Option<i64>,
    pub total_requests: Option<i64>,
    pub today_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    /// 账户资料（来自 /api/v1/user/profile，用于头像用户面板）
    pub email: Option<String>,
    pub username: Option<String>,
    pub user_id: Option<i64>,
    pub created_at: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LineProbe {
    pub url: String,
    pub ok: bool,
    pub status: Option<u16>,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LineStatus {
    /// "official" | "custom"
    pub zone: String,
    pub configured: bool,
    pub connected: bool,
    /// "primary" | "fallback" | "custom" | "none"
    pub active_line: String,
    pub primary: LineProbe,
    pub fallback: Option<LineProbe>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelCapabilities {
    pub chat: Option<bool>,
    #[serde(alias = "image_generation")]
    pub image_generation: Option<bool>,
    pub vision: Option<bool>,
    pub video: Option<bool>,
    #[serde(alias = "tool_calling")]
    pub tool_calling: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelPricingInfo {
    #[serde(alias = "billing_mode")]
    pub billing_mode: Option<String>,
    #[serde(alias = "input_price")]
    pub input_price: Option<f64>,
    #[serde(alias = "output_price")]
    pub output_price: Option<f64>,
    #[serde(alias = "per_request_price")]
    pub per_request_price: Option<f64>,
    #[serde(alias = "image_input_price")]
    pub image_input_price: Option<f64>,
    #[serde(alias = "image_output_price")]
    pub image_output_price: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelInfo {
    pub name: String,
    pub platform: Option<String>,
    pub capabilities: Option<ModelCapabilities>,
    #[serde(alias = "context_length")]
    pub context_length: Option<i64>,
    #[serde(alias = "max_output_tokens")]
    pub max_output_tokens: Option<i64>,
    pub pricing: Option<ModelPricingInfo>,
    #[serde(alias = "official_pricing")]
    pub official_pricing: Option<ModelPricingInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelCatalogGroup {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub platform: Option<String>,
    #[serde(alias = "rate_multiplier")]
    pub rate_multiplier: Option<f64>,
    pub models: Vec<ModelInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelCatalog {
    pub source: String,
    pub groups: Vec<ModelCatalogGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub state: crate::state::StateView,
    pub tools: Vec<ToolInfo>,
    pub version: String,
    pub console_url: String,
    pub api_url: String,
    pub fallback_api_url: String,
    pub data_dir: String,
    pub backups_count: usize,
    pub remote_config: RemoteConfigView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchResult {
    pub group: Option<GroupInfo>,
    pub models: Vec<String>,
    pub default_model: Option<String>,
    pub apply: Option<ApplyResult>,
}

// ===== v1.0.7：多工具状态 =====

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolStatus {
    pub id: String,
    pub name: String,
    pub purpose: String,
    pub icon: String,
    pub accent: String,
    /// "not_installed" | "installed_unconfigured" | "configured_official" | "configured_custom" | "probe_only"
    pub status: String,
    /// 是否支持一键配置（Full）
    pub can_configure: bool,
    /// can_configure 的同义字段（前端约定名 supportsApply），两值恒等
    pub supports_apply: bool,
    pub config_path: String,
    /// 全部配置文件路径（多文件工具如 Pi/Gemini 有两条）
    pub config_paths: Vec<String>,
    pub config_dir: String,
    pub config_exists: bool,
    pub installed: bool,
    pub installed_path: Option<String>,
    pub version: Option<String>,
    pub drift: bool,
    pub parse_error: Option<String>,
    /// 是否已配置（无论官方/自定义）
    pub configured: bool,
    /// 配置来源：official / custom / none
    pub source_zone: String,
    pub note: Option<String>,
    pub install_commands: Vec<InstallCommand>,
    /// 逐字段读盘校验结果（地址/密钥/模型/残留），三处界面共用同一份结果
    pub fields: Vec<FieldStatus>,
}
