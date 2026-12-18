use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::models::{CustomProfile, GroupInfo, ToolSelection};
use crate::services::crypto;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FileSnapshot {
    pub sha256: String,
    pub written_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillRecord {
    pub enabled: bool,
    pub installed_at: String,
    pub version: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub custom: Option<bool>,
    pub targets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomMcp {
    pub name: String,
    pub description: Option<String>,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppState {
    pub onboarded: bool,
    pub auth_mode: Option<String>,
    pub account_email: Option<String>,
    pub account_user_id: Option<i64>,
    pub key_id: Option<i64>,
    pub key_name: Option<String>,
    pub key_masked: Option<String>,
    pub current_group: Option<GroupInfo>,
    pub current_model: Option<String>,
    pub models: Vec<String>,
    pub tools: ToolSelection,
    /// 已一键配置过的其它工具 id（claude_code/codex 之外），切模型/分组时一并重写，避免旧模型残留
    pub applied_extra_tools: Vec<String>,
    /// 本软件上次写入后的文件哈希，用于检测外部改动
    pub file_snapshots: BTreeMap<String, FileSnapshot>,
    pub skills_manifest: BTreeMap<String, SkillRecord>,
    /// preset id / 自定义 MCP id -> 已由本软件写入的目标列表（"claude" / "codex"）
    pub mcp_managed: BTreeMap<String, Vec<String>>,
    pub custom_mcp: BTreeMap<String, CustomMcp>,
    /// "official" | "custom"（空字符串按 official 处理，兼容旧版状态文件）
    pub zone: String,
    pub custom_profiles: Vec<CustomProfile>,
    pub custom_active_id: Option<String>,
    /// 官方登录态失效标记（会话过期且刷新失败时置 true，重新登录或退出登录时清除）
    pub official_session_expired: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateView {
    pub onboarded: bool,
    pub auth_mode: Option<String>,
    pub account_email: Option<String>,
    pub account_user_id: Option<i64>,
    pub key_id: Option<i64>,
    pub key_name: Option<String>,
    pub key_masked: Option<String>,
    pub current_group: Option<GroupInfo>,
    pub current_model: Option<String>,
    pub models: Vec<String>,
    pub tools: ToolSelection,
    pub has_session: bool,
    pub has_key: bool,
    pub zone: String,
    pub custom_profiles: Vec<CustomProfile>,
    pub custom_active_id: Option<String>,
    pub session_expired: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl AppState {
    pub fn touch(&mut self) {
        self.updated_at = Some(crate::services::fsutil::now_iso());
        if self.created_at.is_none() {
            self.created_at = self.updated_at.clone();
        }
    }
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state.json")
}

pub fn load_state(data_dir: &Path) -> AppState {
    let path = state_path(data_dir);
    match fs::read(&path) {
        Ok(bytes) => {
            let text = match crypto::decrypt_text(&bytes) {
                Ok(t) => t,
                Err(_) => {
                    let bad = data_dir.join(format!(
                        "state.json.corrupt-{}",
                        chrono::Local::now().format("%Y%m%d-%H%M%S")
                    ));
                    let _ = fs::rename(&path, bad);
                    return AppState::default();
                }
            };
            match serde_json::from_str::<AppState>(&text) {
                Ok(s) => {
                    // 旧版明文 -> 自动升级为加密存储
                    if !crypto::is_encrypted(&bytes) {
                        let _ = save_state(data_dir, &s);
                    }
                    s
                }
                Err(_) => {
                    let bad = data_dir.join(format!(
                        "state.json.corrupt-{}",
                        chrono::Local::now().format("%Y%m%d-%H%M%S")
                    ));
                    let _ = fs::rename(&path, bad);
                    AppState::default()
                }
            }
        }
        Err(_) => AppState::default(),
    }
}

pub fn save_state(data_dir: &Path, state: &AppState) -> Result<(), AppError> {
    fs::create_dir_all(data_dir).map_err(|e| AppError::io("创建应用数据目录失败", e))?;
    let text = serde_json::to_string_pretty(state)
        .map_err(|e| AppError::new("state", format!("保存状态失败：{e}")))?;
    let enc = crypto::encrypt_text(&text);
    crate::services::fsutil::atomic_write(&state_path(data_dir), &enc)
}
