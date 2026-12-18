use std::path::PathBuf;

/// 测试 / 高级用法可通过环境变量重定向用户目录，避免污染真实 ~/.claude、~/.codex
pub fn home_dir() -> PathBuf {
    if let Ok(v) = std::env::var("APEXLINK_HELPER_HOME") {
        let v = v.trim();
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("APEXLINK_HELPER_DATA_DIR") {
        let v = v.trim();
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
        .join("ApexLinkHelper")
}

pub fn claude_dir() -> PathBuf {
    home_dir().join(".claude")
}

pub fn claude_settings_path() -> PathBuf {
    claude_dir().join("settings.json")
}

pub fn claude_global_json_path() -> PathBuf {
    home_dir().join(".claude.json")
}

pub fn claude_skills_dir() -> PathBuf {
    claude_dir().join("skills")
}

pub fn codex_dir() -> PathBuf {
    home_dir().join(".codex")
}

pub fn codex_config_path() -> PathBuf {
    codex_dir().join("config.toml")
}

pub fn codex_auth_path() -> PathBuf {
    codex_dir().join("auth.json")
}

pub fn codex_skills_dir() -> PathBuf {
    codex_dir().join("skills")
}

pub fn skills_dir_for(target: &str) -> PathBuf {
    if target == "codex" {
        codex_skills_dir()
    } else {
        claude_skills_dir()
    }
}

pub fn backups_dir(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("backups")
}

pub fn disabled_skills_dir(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("disabled-skills")
}

// ===================== v1.0.7 多工具适配路径 =====================

pub fn gemini_dir() -> PathBuf {
    home_dir().join(".gemini")
}

pub fn gemini_settings_path() -> PathBuf {
    gemini_dir().join("settings.json")
}

pub fn grok_dir() -> PathBuf {
    home_dir().join(".grok")
}

pub fn grok_config_path() -> PathBuf {
    grok_dir().join("config.toml")
}

pub fn opencode_dir() -> PathBuf {
    home_dir().join(".config").join("opencode")
}

pub fn opencode_config_path() -> PathBuf {
    opencode_dir().join("opencode.json")
}

pub fn openclaw_dir() -> PathBuf {
    home_dir().join(".openclaw")
}

pub fn openclaw_config_path() -> PathBuf {
    openclaw_dir().join("openclaw.json")
}

pub fn kimi_dir() -> PathBuf {
    home_dir().join(".kimi-code")
}

pub fn kimi_config_path() -> PathBuf {
    kimi_dir().join("config.toml")
}

pub fn dsh_dir() -> PathBuf {
    home_dir().join(".dsh")
}

pub fn dsh_settings_path() -> PathBuf {
    dsh_dir().join("settings.json")
}

pub fn claude_desktop_config_path() -> Option<PathBuf> {
    std::env::var("APPDATA")
        .ok()
        .map(|v| PathBuf::from(v).join("Claude").join("claude_desktop_config.json"))
}

pub fn hermes_config_path() -> Option<PathBuf> {
    if let Ok(v) = std::env::var("HERMES_CONFIG_PATH") {
        let v = v.trim();
        if !v.is_empty() {
            return Some(PathBuf::from(v));
        }
    }
    std::env::var("LOCALAPPDATA").ok().map(|v| {
        PathBuf::from(v)
            .join("hermes")
            .join("config.yaml")
    })
}

// ===================== v1.0.10：原「仅检测」工具的真实配置路径 =====================

/// ZCode 桌面端自定义供应商配置：实测位于 `~/.zcode/v2/.zcode/v2/provider_config.json`
/// （dataBaseDir 为 `~/.zcode/v2`，其下再拼 `.zcode/v2/provider_config.json`）；
/// 兼容扁平布局 `~/.zcode/v2/provider_config.json`。
pub fn zcode_v2_dir() -> PathBuf {
    home_dir().join(".zcode").join("v2")
}

pub fn zcode_provider_config_path() -> PathBuf {
    let nested = zcode_v2_dir()
        .join(".zcode")
        .join("v2")
        .join("provider_config.json");
    let flat = zcode_v2_dir().join("provider_config.json");
    if nested.exists() {
        nested
    } else if flat.exists() {
        flat
    } else {
        nested
    }
}

pub fn pi_agent_dir() -> PathBuf {
    home_dir().join(".pi").join("agent")
}

pub fn pi_models_path() -> PathBuf {
    pi_agent_dir().join("models.json")
}

pub fn pi_settings_path() -> PathBuf {
    pi_agent_dir().join("settings.json")
}

/// MiniMax Code：`$MINIMAX_DATA_DIR/config.yaml`，默认 `~/.minimax/config.yaml`
pub fn minimax_config_path() -> PathBuf {
    if let Ok(v) = std::env::var("MINIMAX_DATA_DIR") {
        let v = v.trim();
        if !v.is_empty() {
            return PathBuf::from(v).join("config.yaml");
        }
    }
    home_dir().join(".minimax").join("config.yaml")
}

/// Antigravity CLI：`~/.gemini/antigravity-cli/settings.json`
pub fn antigravity_cli_dir() -> PathBuf {
    home_dir().join(".gemini").join("antigravity-cli")
}

pub fn antigravity_settings_path() -> PathBuf {
    antigravity_cli_dir().join("settings.json")
}

/// Antigravity 环境变量备份文件（写入 HKCU\Environment 前保存原值，还原时回写/删除）
pub fn antigravity_env_backup_path() -> PathBuf {
    antigravity_cli_dir().join(".apexlink-env-backup.json")
}

/// Gemini CLI 官方读取 `~/.gemini/.env` 的 GEMINI_API_KEY / GOOGLE_GEMINI_BASE_URL / GEMINI_MODEL
pub fn gemini_env_path() -> PathBuf {
    gemini_dir().join(".env")
}
