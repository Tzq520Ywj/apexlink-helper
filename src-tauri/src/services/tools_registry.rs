//! 多工具适配注册表（v1.0.7）
//! 集中维护每个工具的元数据：名称、说明、检测路径、安装命令、配置文件路径、写入能力。
//! 后续加工具只改本文件（+ 对应渲染器），不改界面代码。
//!
//! 写入能力分级（`ConfigSupport`）：
//! - Full：有可靠的官方配置格式，支持一键配置与还原
//! - Probe：只做安装检测与状态展示，不提供一键配置（格式未确认，写清原因，绝不猜路径乱写）

use serde::{Deserialize, Serialize};

use crate::services::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSupport {
    /// 支持一键配置（配置格式已核实）
    Full,
    /// 只检测安装状态，不支持一键配置（格式未核实，避免写坏用户配置）
    Probe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDef {
    pub id: String,
    pub name: String,
    /// 一句话用途（悬停说明卡）
    pub purpose: String,
    /// 配置能力分级
    pub support: ConfigSupport,
    /// 是否支持一键配置（前端约定名 supportsApply；与 support==Full 恒等）
    pub supports_apply: bool,
    /// 可执行文件/命令名（用于 PATH 检测）
    pub binaries: Vec<String>,
    /// 配置文件路径说明（展示用；Full 工具为真实路径）
    pub config_paths: Vec<String>,
    /// 配置目录是否存在即算"已安装目录"
    pub config_dirs: Vec<String>,
    /// 安装命令（官方）；Probe 工具可以为空
    pub install_commands: Vec<InstallCmd>,
    /// 图标（前端资源路径，本地打包）
    pub icon: String,
    /// 主题色（图标底色，前端用令牌或给定色值）
    pub accent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallCmd {
    pub label: String,
    pub command: String,
}

fn appdata() -> Option<std::path::PathBuf> {
    std::env::var("APPDATA").ok().map(std::path::PathBuf::from)
}

fn localappdata() -> Option<std::path::PathBuf> {
    std::env::var("LOCALAPPDATA").ok().map(std::path::PathBuf::from)
}

/// 全部工具定义（顺序即界面展示顺序；已配置排前面由前端处理）
pub fn all_tools() -> Vec<ToolDef> {
    let claude_desktop_cfg = appdata()
        .map(|p| p.join("Claude").join("claude_desktop_config.json"))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let hermes_cfg = localappdata()
        .map(|p| p.join("hermes").join("config.yaml"))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let tools = vec![
        ToolDef {
            id: "claude_code".into(),
            name: "Claude Code".into(),
            purpose: "终端里的 Claude 编程助手（Anthropic 官方 CLI）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["claude".into()],
            config_paths: vec![paths::claude_settings_path()
                .to_string_lossy()
                .to_string()],
            config_dirs: vec![paths::claude_dir().to_string_lossy().to_string()],
            install_commands: vec![
                InstallCmd {
                    label: "PowerShell 官方安装".into(),
                    command: "irm https://claude.ai/install.ps1 | iex".into(),
                },
                InstallCmd {
                    label: "npm 安装".into(),
                    command: "npm install -g @anthropic-ai/claude-code@latest".into(),
                },
            ],
            icon: "tool-claude.svg".into(),
            accent: "#d97757".into(),
        },
        ToolDef {
            id: "codex".into(),
            name: "Codex".into(),
            purpose: "OpenAI 官方终端编程助手".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["codex".into()],
            config_paths: vec![
                paths::codex_config_path().to_string_lossy().to_string(),
                paths::codex_auth_path().to_string_lossy().to_string(),
            ],
            config_dirs: vec![paths::codex_dir().to_string_lossy().to_string()],
            install_commands: vec![
                InstallCmd {
                    label: "PowerShell 官方安装".into(),
                    command: "irm https://chatgpt.com/codex/install.ps1 | iex".into(),
                },
                InstallCmd {
                    label: "npm 安装".into(),
                    command: "npm install -g @openai/codex".into(),
                },
            ],
            icon: "tool-codex.svg".into(),
            accent: "#10a37f".into(),
        },
        ToolDef {
            id: "claude_desktop".into(),
            name: "Claude Desktop".into(),
            purpose: "Claude 桌面客户端（读取同一套 env 配置）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["claude".into()],
            config_paths: vec![claude_desktop_cfg],
            config_dirs: vec![appdata()
                .map(|p| p.join("Claude").to_string_lossy().to_string())
                .unwrap_or_default()],
            install_commands: vec![InstallCmd {
                label: "官网下载".into(),
                command: "https://claude.ai/download".into(),
            }],
            icon: "tool-claude.svg".into(),
            accent: "#d97757".into(),
        },
        ToolDef {
            id: "gemini_cli".into(),
            name: "Gemini CLI".into(),
            purpose: "Google Gemini 官方终端助手".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["gemini".into()],
            config_paths: vec![paths::gemini_settings_path()
                .to_string_lossy()
                .to_string()],
            config_dirs: vec![paths::gemini_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g @google/gemini-cli".into(),
            }],
            icon: "tool-gemini.svg".into(),
            accent: "#4285f4".into(),
        },
        ToolDef {
            id: "grok_build".into(),
            name: "Grok Build".into(),
            purpose: "xAI Grok 编程助手".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["grok".into()],
            config_paths: vec![paths::grok_config_path().to_string_lossy().to_string()],
            config_dirs: vec![paths::grok_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g @vibe-kit/grok-cli".into(),
            }],
            icon: "tool-grok.svg".into(),
            accent: "#1a1a1a".into(),
        },
        ToolDef {
            id: "opencode".into(),
            name: "OpenCode".into(),
            purpose: "开源终端 AI 编程代理".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["opencode".into()],
            config_paths: vec![paths::opencode_config_path()
                .to_string_lossy()
                .to_string()],
            config_dirs: vec![paths::opencode_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g opencode-ai".into(),
            }],
            icon: "tool-opencode.svg".into(),
            accent: "#0f172a".into(),
        },
        ToolDef {
            id: "openclaw".into(),
            name: "OpenClaw".into(),
            purpose: "开源终端编程代理（OpenCode 分支）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["openclaw".into()],
            config_paths: vec![paths::openclaw_config_path()
                .to_string_lossy()
                .to_string()],
            config_dirs: vec![paths::openclaw_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g openclaw".into(),
            }],
            icon: "tool-openclaw.svg".into(),
            accent: "#7c3aed".into(),
        },
        ToolDef {
            id: "hermes".into(),
            name: "Hermes".into(),
            purpose: "终端 AI 编程代理（custom_providers YAML 配置）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["hermes".into()],
            config_paths: vec![hermes_cfg],
            config_dirs: vec![localappdata()
                .map(|p| p.join("hermes").to_string_lossy().to_string())
                .unwrap_or_default()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g @adr/hermes".into(),
            }],
            icon: "tool-hermes.svg".into(),
            accent: "#f59e0b".into(),
        },
        ToolDef {
            id: "kimi_code".into(),
            name: "Kimi Code".into(),
            purpose: "月之暗面 Kimi 编程助手".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["kimi".into(), "kimi-code".into()],
            config_paths: vec![paths::kimi_config_path().to_string_lossy().to_string()],
            config_dirs: vec![paths::kimi_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g @moonshotai/kimi-cli".into(),
            }],
            icon: "tool-kimi.svg".into(),
            accent: "#111111".into(),
        },
        ToolDef {
            id: "dsh".into(),
            name: "DeepSeek Harness".into(),
            purpose: "DeepSeek 官方 Harness 编程环境（settings.json 配置）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["dsh".into()],
            config_paths: vec![paths::dsh_settings_path().to_string_lossy().to_string()],
            config_dirs: vec![paths::dsh_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "官网下载".into(),
                command: "https://platform.deepseek.com".into(),
            }],
            icon: "tool-dsh.svg".into(),
            accent: "#4d6bfe".into(),
        },
        ToolDef {
            id: "zcode".into(),
            name: "ZCode".into(),
            purpose: "AI 编程工作台（provider_config.json 自定义供应商）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["zcode".into()],
            config_paths: vec![paths::zcode_provider_config_path()
                .to_string_lossy()
                .to_string()],
            config_dirs: vec![paths::zcode_v2_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "官网下载".into(),
                command: "https://zcode.dev".into(),
            }],
            icon: "tool-zcode.svg".into(),
            accent: "#5b6676".into(),
        },
        ToolDef {
            id: "pi".into(),
            name: "Pi".into(),
            purpose: "终端 AI 助手（models.json + settings.json 配置）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["pi".into()],
            config_paths: vec![
                paths::pi_models_path().to_string_lossy().to_string(),
                paths::pi_settings_path().to_string_lossy().to_string(),
            ],
            config_dirs: vec![paths::pi_agent_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g @mariozechner/pi-coding-agent".into(),
            }],
            icon: "tool-pi.svg".into(),
            accent: "#0ea5e9".into(),
        },
        ToolDef {
            id: "minimax_code".into(),
            name: "MiniMax Code".into(),
            purpose: "MiniMax 编程助手（config.yaml custom_provider）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["mcode".into(), "minimax".into(), "mini-max".into()],
            config_paths: vec![paths::minimax_config_path().to_string_lossy().to_string()],
            config_dirs: vec![paths::minimax_config_path()
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default()],
            install_commands: vec![InstallCmd {
                label: "npm 安装".into(),
                command: "npm install -g @minimax-ai/code".into(),
            }],
            icon: "tool-minimax.svg".into(),
            accent: "#ef4444".into(),
        },
        ToolDef {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            purpose: "Google Antigravity CLI（settings.json + 用户环境变量；仅 CLI 生效）".into(),
            support: ConfigSupport::Full,
            supports_apply: true,
            binaries: vec!["agy".into(), "antigravity".into()],
            config_paths: vec![paths::antigravity_settings_path()
                .to_string_lossy()
                .to_string()],
            config_dirs: vec![paths::antigravity_cli_dir().to_string_lossy().to_string()],
            install_commands: vec![InstallCmd {
                label: "官方安装说明".into(),
                command: "https://antigravity.google/docs/install".into(),
            }],
            icon: "tool-antigravity.svg".into(),
            accent: "#22c55e".into(),
        },
    ];
    debug_assert!(tools
        .iter()
        .all(|t| t.supports_apply == (t.support == ConfigSupport::Full)));
    tools
}

pub fn find_tool(id: &str) -> Option<ToolDef> {
    all_tools().into_iter().find(|t| t.id == id)
}
