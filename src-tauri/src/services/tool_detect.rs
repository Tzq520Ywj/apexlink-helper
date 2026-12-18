use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::models::{InstallCommand, ToolInfo};
use crate::services::paths;
use crate::services::proc::NoWindowExt;

const CLAUDE_PS: &str = "irm https://claude.ai/install.ps1 | iex";
const CLAUDE_NPM: &str = "npm install -g @anthropic-ai/claude-code@latest";
const CODEX_PS: &str = "irm https://chatgpt.com/codex/install.ps1 | iex";
const CODEX_NPM: &str = "npm install -g @openai/codex";

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var(var).ok().map(PathBuf::from)
}

fn find_claude() -> Option<PathBuf> {
    if let Ok(p) = which::which("claude") {
        return Some(p);
    }
    let mut candidates = vec![
        paths::home_dir().join(".local").join("bin").join("claude.exe"),
        paths::home_dir().join(".local").join("bin").join("claude"),
    ];
    if let Some(appdata) = env_path("APPDATA") {
        candidates.push(appdata.join("npm").join("claude.cmd"));
    }
    if let Some(local) = env_path("LOCALAPPDATA") {
        candidates.push(local.join("Programs").join("claude").join("claude.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn find_codex() -> Option<PathBuf> {
    if let Ok(p) = which::which("codex") {
        return Some(p);
    }
    let mut candidates = vec![
        paths::home_dir().join(".local").join("bin").join("codex.exe"),
        paths::home_dir().join(".local").join("bin").join("codex"),
    ];
    if let Some(appdata) = env_path("APPDATA") {
        candidates.push(appdata.join("npm").join("codex.cmd"));
    }
    if let Some(local) = env_path("LOCALAPPDATA") {
        candidates.push(local.join("Programs").join("codex").join("codex.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn run_version(bin: &PathBuf) -> Option<String> {
    let ext = bin
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let mut cmd = if ext == "cmd" || ext == "bat" {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(bin);
        c
    } else {
        Command::new(bin)
    };
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.hide();
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => return None,
        }
    }
    let output = child.wait_with_output().ok()?;
    let text = if output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stderr).to_string()
    } else {
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    let first_line = text.lines().map(|l| l.trim()).find(|l| !l.is_empty())?;
    Some(first_line.to_string())
}

fn tool_info(
    id: &str,
    name: &str,
    found: Option<PathBuf>,
    config_dir_exists: bool,
    commands: Vec<InstallCommand>,
) -> ToolInfo {
    let (installed, path, version) = match found {
        Some(p) => {
            let version = run_version(&p);
            (true, Some(p.to_string_lossy().to_string()), version)
        }
        None => (false, None, None),
    };
    ToolInfo {
        id: id.to_string(),
        name: name.to_string(),
        installed,
        path,
        version,
        config_dir_exists,
        install_commands: commands,
    }
}

pub fn detect_all() -> Vec<ToolInfo> {
    let claude = tool_info(
        "claude_code",
        "Claude Code",
        find_claude(),
        paths::claude_dir().exists(),
        vec![
            InstallCommand {
                label: "PowerShell 官方安装".into(),
                command: CLAUDE_PS.into(),
            },
            InstallCommand {
                label: "npm 安装".into(),
                command: CLAUDE_NPM.into(),
            },
        ],
    );
    let codex = tool_info(
        "codex",
        "Codex",
        find_codex(),
        paths::codex_dir().exists(),
        vec![
            InstallCommand {
                label: "PowerShell 官方安装".into(),
                command: format!("powershell -ExecutionPolicy ByPass -c \"{CODEX_PS}\""),
            },
            InstallCommand {
                label: "npm 安装".into(),
                command: CODEX_NPM.into(),
            },
        ],
    );
    vec![claude, codex]
}

/// 后台静默运行固定的官方安装命令（不接受任意输入，不弹出任何窗口）
pub fn run_install(tool_id: &str) -> Result<(), crate::error::AppError> {
    let snippet = match tool_id {
        "claude_code" => CLAUDE_PS,
        "codex" => CODEX_PS,
        _ => {
            return Err(crate::error::AppError::new(
                "unsupported",
                "不支持的工具。",
            ))
        }
    };
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", snippet]);
    cmd.detached();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| crate::error::AppError::io("无法启动安装任务", e))?;
    Ok(())
}
