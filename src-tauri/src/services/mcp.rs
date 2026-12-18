use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use crate::services::proc::NoWindowExt;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use toml_edit::{value, Array, DocumentMut, Item, Table};

use crate::error::AppError;
use crate::models::{McpView, ParsedMcp, TestMcpResult};
use crate::state::CustomMcp;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

fn find_presets_file(resource_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        resource_dir.join("resources").join("mcp-presets.json"),
        resource_dir.join("mcp-presets.json"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("mcp-presets.json"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

pub fn load_presets(resource_dir: &Path) -> Vec<McpPreset> {
    let Some(path) = find_presets_file(resource_dir) else {
        return vec![];
    };
    let text = fs::read_to_string(path).unwrap_or_default();
    serde_json::from_str::<Vec<McpPreset>>(&text).unwrap_or_default()
}

pub fn preset_by_id(resource_dir: &Path, id: &str) -> Result<McpPreset, AppError> {
    load_presets(resource_dir)
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::new("mcp", "找不到该 MCP 预设。"))
}

/// 统一解析预设与自定义 MCP 定义
pub fn resolve_def(
    resource_dir: &Path,
    id: &str,
    custom: &BTreeMap<String, CustomMcp>,
) -> Result<(McpPreset, bool), AppError> {
    if let Some(c) = custom.get(id) {
        return Ok((
            McpPreset {
                id: id.to_string(),
                name: c.name.clone(),
                description: c.description.clone().unwrap_or_default(),
                command: c.command.clone(),
                args: c.args.clone(),
                env: c.env.clone(),
            },
            false,
        ));
    }
    let p = preset_by_id(resource_dir, id)?;
    Ok((p, true))
}

pub fn expand_args(args: &[String], home: &Path) -> Vec<String> {
    let home_str = home.to_string_lossy().to_string();
    args.iter()
        .map(|a| a.replace("{home}", &home_str))
        .collect()
}

fn claude_server_json(preset: &McpPreset, home: &Path) -> Value {
    let mut obj = Map::new();
    obj.insert("command".into(), json!(preset.command));
    obj.insert("args".into(), json!(expand_args(&preset.args, home)));
    if !preset.env.is_empty() {
        obj.insert("env".into(), json!(preset.env));
    }
    Value::Object(obj)
}

fn claude_status_from_text(text: Option<&str>, id: &str) -> Result<bool, AppError> {
    let Some(t) = text else { return Ok(false) };
    if t.trim().is_empty() {
        return Ok(false);
    }
    let v: Value = serde_json::from_str(t)
        .map_err(|e| AppError::config_parse("~/.claude.json", format!("JSON 解析失败：{e}")))?;
    Ok(v.get("mcpServers")
        .and_then(|s| s.as_object())
        .map(|s| s.contains_key(id))
        .unwrap_or(false))
}

fn codex_status_from_text(text: Option<&str>, id: &str) -> Result<bool, AppError> {
    let Some(t) = text else { return Ok(false) };
    if t.trim().is_empty() {
        return Ok(false);
    }
    let doc: DocumentMut = t
        .parse()
        .map_err(|e| AppError::config_parse("~/.codex/config.toml", format!("TOML 解析失败：{e}")))?;
    Ok(doc
        .get("mcp_servers")
        .and_then(|i| i.as_table())
        .map(|t| t.contains_key(id))
        .unwrap_or(false))
}

pub fn list(
    resource_dir: &Path,
    custom: &BTreeMap<String, CustomMcp>,
    claude_text: Option<&str>,
    codex_text: Option<&str>,
) -> Vec<McpView> {
    let mut defs = load_presets(resource_dir);
    for (id, c) in custom {
        defs.push(McpPreset {
            id: id.clone(),
            name: c.name.clone(),
            description: c.description.clone().unwrap_or_default(),
            command: c.command.clone(),
            args: c.args.clone(),
            env: c.env.clone(),
        });
    }
    defs.into_iter()
        .map(|p| {
            let claude_available = claude_status_from_text(claude_text, &p.id).unwrap_or(false);
            let codex_available = codex_status_from_text(codex_text, &p.id).unwrap_or(false);
            let display = if p.args.is_empty() {
                p.command.clone()
            } else {
                format!("{} {}", p.command, p.args.join(" "))
            };
            let builtin = resource_dir_has_preset(resource_dir, &p.id);
            McpView {
                id: p.id,
                name: p.name,
                description: p.description,
                command_display: display,
                command: p.command,
                args: p.args,
                env: p.env,
                claude: claude_available,
                codex: codex_available,
                builtin,
            }
        })
        .collect()
}

fn resource_dir_has_preset(resource_dir: &Path, id: &str) -> bool {
    resource_dir
        .join("resources")
        .join("mcp-presets.json")
        .is_file()
        && load_presets(resource_dir).iter().any(|p| p.id == id)
}

/// 生成写入后的 ~/.claude.json 内容（保留其它字段）
pub fn render_claude(
    path: &Path,
    existing: Option<&str>,
    preset: &McpPreset,
    home: &Path,
    enabled: bool,
    managed: bool,
) -> Result<String, AppError> {
    let ctx = path.display().to_string();
    let mut root: Value = match existing {
        Some(t) if !t.trim().is_empty() => serde_json::from_str(t)
            .map_err(|e| AppError::config_parse(&ctx, format!("JSON 解析失败：{e}")))?,
        _ => json!({}),
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| AppError::config_parse(&ctx, "配置文件顶层不是 JSON 对象"))?;
    if !obj.contains_key("mcpServers") && enabled {
        obj.insert("mcpServers".into(), json!({}));
    }
    if let Some(servers_val) = obj.get_mut("mcpServers") {
        let servers = servers_val
            .as_object_mut()
            .ok_or_else(|| AppError::config_parse(&ctx, "mcpServers 不是 JSON 对象"))?;
        let exists = servers.contains_key(&preset.id);
        if enabled {
            let expected = claude_server_json(preset, home);
            if exists && !managed {
                let same = servers.get(&preset.id).map(|v| v == &expected).unwrap_or(false);
                if !same {
                    return Err(AppError::new(
                        "mcp_conflict",
                        format!(
                            "Claude Code 配置里已存在同名 MCP「{}」，但不是本软件写入的。为避免覆盖你的配置，请先手动处理。",
                            preset.id
                        ),
                    ));
                }
            }
            servers.insert(preset.id.clone(), expected);
        } else {
            if exists && !managed {
                return Err(AppError::new(
                    "mcp_conflict",
                    format!(
                        "MCP「{}」不是本软件写入的，为避免误删未做修改。",
                        preset.id
                    ),
                ));
            }
            servers.remove(&preset.id);
        }
    } else if !enabled {
        return Ok(existing.map(|s| s.to_string()).unwrap_or_default());
    }

    serde_json::to_string_pretty(&root)
        .map(|mut s| {
            s.push('\n');
            s
        })
        .map_err(|e| AppError::new("mcp", format!("生成配置内容失败：{e}")))
}

/// 生成写入后的 ~/.codex/config.toml 内容（保留其它内容）
pub fn render_codex(
    path: &Path,
    existing: Option<&str>,
    preset: &McpPreset,
    home: &Path,
    enabled: bool,
    managed: bool,
) -> Result<String, AppError> {
    let ctx = path.display().to_string();
    let mut doc: DocumentMut = match existing {
        Some(t) if !t.trim().is_empty() => t
            .parse()
            .map_err(|e| AppError::config_parse(&ctx, format!("TOML 解析失败：{e}")))?,
        _ => DocumentMut::new(),
    };
    let root = doc.as_table_mut();

    if !root.contains_key("mcp_servers") && enabled {
        root.insert("mcp_servers", Item::Table(Table::new()));
    }
    if let Some(item) = root.get_mut("mcp_servers") {
        if item.as_table().is_none() {
            return Err(AppError::config_parse(
                &ctx,
                "mcp_servers 不是 TOML 表，无法合并写入",
            ));
        }
        let servers = item.as_table_mut().unwrap();
        let exists = servers.contains_key(&preset.id);
        if enabled {
            if exists && !managed {
                return Err(AppError::new(
                    "mcp_conflict",
                    format!(
                        "Codex 配置里已存在同名 MCP「{}」，但不是本软件写入的。为避免覆盖你的配置，请先手动处理。",
                        preset.id
                    ),
                ));
            }
            if !exists {
                servers.insert(&preset.id, Item::Table(Table::new()));
            }
            let server = servers.get_mut(&preset.id).unwrap();
            if server.as_table().is_none() {
                *server = Item::Table(Table::new());
            }
            let table = server.as_table_mut().unwrap();
            table.insert("command", value(preset.command.as_str()));
            let mut arr = Array::new();
            for a in expand_args(&preset.args, home) {
                arr.push(a);
            }
            table.insert("args", value(arr));
            if !preset.env.is_empty() {
                let mut env_table = Table::new();
                for (k, v) in &preset.env {
                    env_table.insert(k, value(v.as_str()));
                }
                table.insert("env", Item::Table(env_table));
            } else if table.contains_key("env") {
                table.remove("env");
            }
        } else {
            if exists && !managed {
                return Err(AppError::new(
                    "mcp_conflict",
                    format!(
                        "MCP「{}」不是本软件写入的，为避免误删未做修改。",
                        preset.id
                    ),
                ));
            }
            servers.remove(&preset.id);
        }
    } else if !enabled {
        return Ok(existing.unwrap_or("").to_string());
    }

    Ok(doc.to_string())
}

/// 解析粘贴的 mcpServers 配置（支持 {"mcpServers": {...}} 或直接 {"name": {...}}）
pub fn parse_mcp_config(text: &str) -> Result<Vec<ParsedMcp>, AppError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AppError::new("invalid_input", "请粘贴 MCP 配置内容。"));
    }
    let v: Value = serde_json::from_str(text)
        .map_err(|e| AppError::new("invalid_input", format!("配置不是有效的 JSON：{e}")))?;
    let obj = v
        .as_object()
        .ok_or_else(|| AppError::new("invalid_input", "配置顶层应为 JSON 对象。"))?;
    let servers = if let Some(inner) = obj.get("mcpServers") {
        inner
            .as_object()
            .ok_or_else(|| AppError::new("invalid_input", "mcpServers 应为 JSON 对象。"))?
    } else {
        obj
    };
    let mut out = Vec::new();
    for (name, val) in servers {
        let Some(entry) = val.as_object() else { continue };
        if entry.contains_key("url") && !entry.contains_key("command") {
            return Err(AppError::new(
                "invalid_input",
                format!("MCP「{name}」是远程 url 类型，当前版本仅支持本地命令启动（command/args/env）。"),
            ));
        }
        let Some(command) = entry.get("command").and_then(|c| c.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let args = entry
            .get("args")
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let mut env = BTreeMap::new();
        if let Some(env_obj) = entry.get("env").and_then(|e| e.as_object()) {
            for (k, val) in env_obj {
                if let Some(s) = val.as_str() {
                    env.insert(k.clone(), s.to_string());
                }
            }
        }
        out.push(ParsedMcp {
            name: name.clone(),
            command,
            args,
            env,
        });
    }
    if out.is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "没有识别到有效的 MCP 条目（需要 command 字段）。",
        ));
    }
    Ok(out)
}

pub fn slugify_id(name: &str, existing: &[String]) -> String {
    let mut base = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !base.is_empty() {
            base.push('-');
            last_dash = true;
        }
    }
    while base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() {
        use sha2::{Digest, Sha256};
        let d = Sha256::digest(name.as_bytes());
        let mut hex = String::new();
        for b in d.iter().take(4) {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        base = format!("mcp-{hex}");
    }
    let mut id = base.clone();
    let mut n = 2;
    while existing.iter().any(|e| e == &id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn build_command(command: &str, args: &[String], env: &BTreeMap<String, String>) -> Command {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(command);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = Command::new(command);
    for a in args {
        cmd.arg(a);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.hide();
    cmd
}

/// 真实启动 MCP 进程并发送 initialize 握手，验证命令/参数/环境变量是否可用
pub fn test_connection(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> TestMcpResult {
    let started = Instant::now();
    if command.trim().is_empty() {
        return TestMcpResult {
            ok: false,
            message: "请先填写启动命令。".into(),
            server_name: None,
            server_version: None,
            elapsed_ms: 0,
        };
    }
    let mut cmd = build_command(command.trim(), args, env);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return TestMcpResult {
                ok: false,
                message: format!("无法启动命令「{command}」：{e}。请确认命令已安装并在 PATH 中。"),
                server_name: None,
                server_version: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
            }
        }
    };

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "ApexLinkHelper", "version": env!("CARGO_PKG_VERSION")}
        }
    });
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{}", init_req);
        let _ = stdin.flush();
        // stdin 保持打开直到握手完成，让部分服务器不提前退出
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(16));
            drop(stdin);
        });
    }

    let stdout = child.stdout.take();
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(out) = stdout {
        std::thread::spawn(move || {
            let reader = BufReader::new(out);
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut server_name = None;
    let mut server_version = None;
    let mut ok = false;
    let mut message = String::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            message = "测试超时：MCP 服务器 15 秒内没有完成握手。请检查命令/参数是否正确、依赖是否已下载、网络是否可用。".into();
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                    if v.get("id").and_then(|i| i.as_i64()) == Some(1) || v.get("result").is_some() {
                        if let Some(err) = v.get("error") {
                            message = format!(
                                "服务器返回错误：{}",
                                err.get("message")
                                    .and_then(|m| m.as_str())
                                    .unwrap_or("未知错误")
                            );
                            break;
                        }
                        if let Some(info) = v
                            .get("result")
                            .and_then(|r| r.get("serverInfo"))
                        {
                            server_name = info
                                .get("name")
                                .and_then(|n| n.as_str())
                                .map(|s| s.to_string());
                            server_version = info
                                .get("version")
                                .and_then(|n| n.as_str())
                                .map(|s| s.to_string());
                        }
                        ok = true;
                        message = "测试通过 · 服务器响应正常".into();
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                message = "测试超时：MCP 服务器 15 秒内没有完成握手。请检查命令/参数是否正确、依赖是否已下载、网络是否可用。".into();
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let status = child.try_wait().ok().flatten().map(|s| s.to_string());
                message = format!(
                    "MCP 服务器在握手完成前退出{}。请检查命令/参数/环境变量是否正确。",
                    status.map(|s| format!("（{s}）")).unwrap_or_default()
                );
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    TestMcpResult {
        ok,
        message,
        server_name,
        server_version,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}
