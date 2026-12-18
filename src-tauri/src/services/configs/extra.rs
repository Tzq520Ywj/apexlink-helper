//! 其它工具（除 Claude Code / Codex 外）的配置渲染与状态校验。
//!
//! 规矩：
//! - **合并写入**：只覆盖本软件托管的连接字段（地址 / 密钥 / 模型），保留用户其它配置项；
//! - **旧服务商清理**：旧服务商条目（provider / model 项）写入时一并清理或不再作为默认，避免残留干扰；
//! - 写入前统一由 apply 层备份，写入后统一读盘自检；
//! - 格式来源均为官方配置文件/官方文档核实（见各函数注释），不猜测字段。

use serde_json::{json, Map, Value};

use crate::error::AppError;
use crate::models::FieldStatus;
use crate::services::api::mask_key;

/// 单个工具的读盘检查结果
#[derive(Debug, Clone, Default)]
pub struct ExtraCheck {
    pub exists: bool,
    pub configured: bool,
    pub fields: Vec<FieldStatus>,
    pub parse_error: Option<String>,
    pub note: Option<String>,
}

// ============================================================
// 通用解析工具
// ============================================================

/// 把 JSON5（无引号键、单引号字符串、// 与 /* */ 注释、尾逗号）规范成标准 JSON 文本。
/// 处理失败时返回 None（调用方按原始文本尝试解析）。
pub fn json5_to_json_text(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0;
    let n = chars.len();
    while i < n {
        let c = chars[i];
        if c == '\u{feff}' {
            i += 1;
            continue;
        }
        // 字符串（单引号或双引号）→ 统一输出双引号 JSON 字符串
        if c == '"' || c == '\'' {
            let quote = c;
            out.push('"');
            i += 1;
            while i < n {
                let ch = chars[i];
                if ch == '\\' && i + 1 < n {
                    let next = chars[i + 1];
                    match next {
                        '"' => out.push_str("\\\""),
                        '\'' => out.push('\''),
                        '\\' => out.push_str("\\\\"),
                        'n' => out.push_str("\\n"),
                        'r' => out.push_str("\\r"),
                        't' => out.push_str("\\t"),
                        'u' => {
                            out.push_str("\\u");
                            i += 1;
                        }
                        other => {
                            // JSON5 允许 \xNN 或行续接；保守地输出字符本身
                            if other == '\n' {
                                // 续行：忽略
                            } else {
                                out.push(other);
                            }
                        }
                    }
                    i += 2;
                    continue;
                }
                if ch == quote {
                    i += 1;
                    break;
                }
                if ch == '"' {
                    out.push_str("\\\"");
                } else if ch == '\n' || ch == '\r' {
                    // JSON5 字符串里不允许裸换行，跳过
                } else {
                    out.push(ch);
                }
                i += 1;
            }
            out.push('"');
            continue;
        }
        // 注释
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < n && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        // 标识符：可能是无引号键（后面跟 :）或 true/false/null
        if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < n
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$' || chars[i] == '-')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            // 向后看非空白字符
            let mut j = i;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            if j < n && chars[j] == ':' && !matches!(word.as_str(), "true" | "false" | "null") {
                out.push('"');
                out.push_str(&word);
                out.push('"');
            } else if matches!(word.as_str(), "undefined" | "Infinity" | "NaN") {
                out.push_str("null");
            } else {
                out.push_str(&word);
            }
            continue;
        }
        // 尾逗号：后面第一个非空白是 } 或 ] 就跳过
        if c == ',' {
            let mut j = i + 1;
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            if j < n && (chars[j] == '}' || chars[j] == ']') {
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    Some(out)
}

/// 解析 JSON 或 JSON5 为对象；两者都失败才报错（不覆盖用户文件）
pub fn parse_json_or_empty(existing: Option<&str>) -> Result<Map<String, Value>, AppError> {
    match existing {
        Some(t) if !t.trim().is_empty() => {
            if let Ok(v) = serde_json::from_str::<Value>(t) {
                if let Some(obj) = v.as_object() {
                    return Ok(obj.clone());
                }
            }
            if let Some(norm) = json5_to_json_text(t) {
                if let Ok(v) = serde_json::from_str::<Value>(&norm) {
                    if let Some(obj) = v.as_object() {
                        return Ok(obj.clone());
                    }
                }
            }
            Err(AppError::new(
                "config_parse",
                "配置文件格式无法解析（不是合法 JSON/JSON5），为避免破坏你的内容，本次没有写入。请手动检查该文件后重试。",
            ))
        }
        _ => Ok(Map::new()),
    }
}

fn parse_json_text_or_empty(existing: Option<&str>, what: &str) -> Result<Map<String, Value>, AppError> {
    match existing {
        Some(t) if !t.trim().is_empty() => {
            let v: Value = serde_json::from_str(t)
                .map_err(|e| AppError::new("config_parse", format!("{what} JSON 解析失败：{e}")))?;
            let obj = v
                .as_object()
                .ok_or_else(|| AppError::new("config_parse", format!("{what} 顶层不是 JSON 对象")))?;
            Ok(obj.clone())
        }
        _ => Ok(Map::new()),
    }
}

/// 检测并修复 YAML 顶层重复键（旧版 Hermes 文本追加写出两个 custom_providers）。
/// 按顶层键切块，重复键只保留最后一块；返回 (修复后文本, 重复键名列表)。
pub fn dedupe_yaml_top_level(text: &str) -> (String, Vec<String>) {
    let mut blocks: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let key = top_level_yaml_key(line);
        match key {
            Some(k) => blocks.push((Some(k), vec![line.to_string()])),
            None => match blocks.last_mut() {
                Some((_, lines)) => lines.push(line.to_string()),
                None => blocks.push((None, vec![line.to_string()])),
            },
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let mut dups: Vec<String> = Vec::new();
    for (k, _) in blocks.iter().rev() {
        if let Some(k) = k {
            if seen.contains(k) {
                if !dups.contains(k) {
                    dups.push(k.clone());
                }
            } else {
                seen.push(k.clone());
            }
        }
    }
    if dups.is_empty() {
        return (text.to_string(), dups);
    }
    let mut kept_seen: Vec<String> = Vec::new();
    let mut keep: Vec<bool> = vec![false; blocks.len()];
    for idx in (0..blocks.len()).rev() {
        match &blocks[idx].0 {
            Some(k) => {
                if !kept_seen.contains(k) {
                    kept_seen.push(k.clone());
                    keep[idx] = true;
                }
            }
            None => keep[idx] = true,
        }
    }
    let mut out = String::new();
    for (idx, (_, lines)) in blocks.iter().enumerate() {
        if keep[idx] {
            for l in lines {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    (out, dups)
}

fn top_level_yaml_key(line: &str) -> Option<String> {
    if line.starts_with(|c: char| c.is_whitespace()) || line.starts_with('#') || line.starts_with('-') {
        return None;
    }
    let (k, rest) = line.split_once(':')?;
    let k = k.trim();
    if k.is_empty()
        || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        || !(rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()))
    {
        return None;
    }
    Some(k.to_string())
}

fn parse_yaml_or_empty(existing: Option<&str>, what: &str) -> Result<Map<String, Value>, AppError> {
    match existing {
        Some(t) if !t.trim().is_empty() => {
            let (fixed, _dups) = dedupe_yaml_top_level(t);
            let v: Value = serde_yaml::from_str(&fixed)
                .map_err(|e| AppError::new("config_parse", format!("{what} YAML 解析失败：{e}")))?;
            if v.is_null() {
                return Ok(Map::new());
            }
            let obj = v
                .as_object()
                .ok_or_else(|| AppError::new("config_parse", format!("{what} 顶层不是 YAML 映射")))?;
            Ok(obj.clone())
        }
        _ => Ok(Map::new()),
    }
}

fn to_string_pretty(root: Value) -> String {
    serde_json::to_string_pretty(&root)
        .map(|mut s| {
            s.push('\n');
            s
        })
        .unwrap_or_else(|_| "{}\n".into())
}

fn to_yaml(root: &Value, what: &str) -> Result<String, AppError> {
    serde_yaml::to_string(root)
        .map_err(|e| AppError::new("config_parse", format!("生成 {what} YAML 失败：{e}")))
}

// ============================================================
// 状态比对通用工具
// ============================================================

/// 规范化地址：小写、去协议、去末尾斜杠、去末尾 /v1
fn norm_base(s: &str) -> String {
    let mut v = s.trim().trim_end_matches('/').to_lowercase();
    if let Some(rest) = v.strip_prefix("https://") {
        v = rest.to_string();
    } else if let Some(rest) = v.strip_prefix("http://") {
        v = rest.to_string();
    }
    v = v.trim_end_matches('/').to_string();
    if let Some(rest) = v.strip_suffix("/v1") {
        v = rest.trim_end_matches('/').to_string();
    }
    v
}

fn base_matches(actual: &str, expected: &str) -> bool {
    !expected.trim().is_empty() && !actual.trim().is_empty() && norm_base(actual) == norm_base(expected)
}

fn key_matches(actual: &str, key_opt: Option<&str>) -> bool {
    let a = actual.trim();
    if a.is_empty() {
        return false;
    }
    match key_opt {
        // 精确相等：带 Bearer 前缀的残留必须判未生效，不能被校验放行
        Some(k) => a == k.trim(),
        None => a.starts_with("sk-") || a.len() >= 8,
    }
}

fn field(label: &str, value: impl Into<String>, ok: bool) -> FieldStatus {
    FieldStatus {
        label: label.to_string(),
        value: value.into(),
        ok,
    }
}

/// 把 OpenAI 兼容地址（…/v1）还原为根地址（去掉末尾 /v1）
pub fn root_url(openai_base: &str) -> String {
    let b = openai_base.trim().trim_end_matches('/');
    if let Some(rest) = b.strip_suffix("/v1") {
        rest.trim_end_matches('/').to_string()
    } else {
        b.to_string()
    }
}

// ============================================================
// Claude Desktop：%APPDATA%/Claude/claude_desktop_config.json（顶层 env 合并）
// ============================================================

pub fn render_claude_desktop(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
    small_model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    let env_val = root.entry("env".to_string()).or_insert_with(|| json!({}));
    let env = env_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "claude_desktop_config.json 的 env 不是对象"))?;
    let managed: Vec<String> = env
        .keys()
        .filter(|k| crate::services::configs::claude::is_managed_env_key(k))
        .cloned()
        .collect();
    for k in managed {
        env.remove(&k);
    }
    let small = if small_model.trim().is_empty() { model } else { small_model };
    // ANTHROPIC_BASE_URL 必须是根地址（SDK 自行拼 /v1/messages）；传入带 /v1 时在这里剥掉，
    // 避免写成 …/v1 后请求变成 …/v1/v1/messages
    env.insert("ANTHROPIC_BASE_URL".into(), json!(root_url(base_url)));
    env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(key));
    env.insert("ANTHROPIC_MODEL".into(), json!(model));
    env.insert("ANTHROPIC_DEFAULT_OPUS_MODEL".into(), json!(model));
    env.insert("ANTHROPIC_DEFAULT_SONNET_MODEL".into(), json!(model));
    env.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), json!(small));
    env.insert("ANTHROPIC_SMALL_FAST_MODEL".into(), json!(small));
    env.insert("CLAUDE_CODE_SUBAGENT_MODEL".into(), json!(model));
    // 顶层 model 同步落盘：只写 env 时桌面端模型字段为空、界面仍显示旧模型
    if !model.is_empty() {
        root.insert("model".into(), json!(model));
    }
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_claude_desktop(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("JSON 解析失败：{e}"));
            return out;
        }
    };
    let env = v.get("env").and_then(|e| e.as_object());
    let get = |k: &str| -> String {
        env.and_then(|e| e.get(k))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let base = get("ANTHROPIC_BASE_URL");
    let token = get("ANTHROPIC_AUTH_TOKEN");
    let model_val = get("ANTHROPIC_MODEL");
    let haiku = get("ANTHROPIC_DEFAULT_HAIKU_MODEL");
    let small = get("ANTHROPIC_SMALL_FAST_MODEL");
    // 地址必须精确等于根地址：带 /v1 的旧写法判未生效（base_matches 会把 /v1 抹掉、掩盖问题）
    let base_ok = !base.is_empty()
        && base.trim().trim_end_matches('/') == root_url(base_url).trim_end_matches('/');
    let token_ok = key_matches(&token, key_opt);
    let top_model = v.get("model").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let model_ok = !model.is_empty() && model_val == model && top_model == model;
    let sub_ok = !haiku.is_empty() && haiku == small;
    let residual: Vec<String> = env
        .map(|e| {
            e.keys()
                .filter(|k| {
                    crate::services::configs::claude::is_managed_env_key(k)
                        && !crate::services::configs::claude::KEPT_ENV_KEYS.contains(&k.as_str())
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if token.is_empty() { "未设置".into() } else { mask_key(&token) },
        token_ok,
    ));
    out.fields.push(field(
        "模型",
        format!(
            "env={} / 顶层={}",
            if model_val.is_empty() { "未设置" } else { &model_val },
            if top_model.is_empty() { "未设置" } else { &top_model }
        ),
        model_ok,
    ));
    out.fields.push(field(
        "子模型",
        format!(
            "Haiku={} / SmallFast={}",
            if haiku.is_empty() { "未设置" } else { &haiku },
            if small.is_empty() { "未设置" } else { &small }
        ),
        sub_ok,
    ));
    out.fields.push(field(
        "旧残留字段",
        if residual.is_empty() { "无".into() } else { residual.join(", ") },
        residual.is_empty(),
    ));
    out.configured = base_ok && token_ok && model_ok && sub_ok && residual.is_empty();
    out
}

// ============================================================
// Gemini CLI：~/.gemini/settings.json + ~/.gemini/.env
// 官方源码（gemini-cli packages/cli/src/config/settings.ts）读取 ~/.gemini/.env 的
// GEMINI_API_KEY / GOOGLE_GEMINI_BASE_URL / GEMINI_MODEL；API Key 以 x-goog-api-key 发送，**不带 Bearer 前缀**。
// settings.json 里同时保留同名兼容字段与 model.name。
// ============================================================

pub fn render_gemini(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    // 清理会抢占鉴权的旧字段（GOOGLE_API_KEY / Vertex 开关）
    root.remove("GOOGLE_API_KEY");
    root.remove("GOOGLE_GENAI_USE_VERTEXAI");
    root.remove("GOOGLE_GENAI_USE_GCA");
    // 裸密钥（旧版写入的 "Bearer xxx" 会被覆盖掉；官方以 x-goog-api-key 发送，不带 Bearer）
    root.insert("GEMINI_API_KEY".into(), json!(key.trim().trim_start_matches("Bearer ").trim()));
    root.insert("GOOGLE_GEMINI_BASE_URL".into(), json!(base_url));
    if !model.is_empty() {
        root.insert("GEMINI_MODEL".into(), json!(model));
    }
    if !model.is_empty() {
        match root.get_mut("model") {
            Some(Value::Object(m)) => {
                m.insert("name".into(), json!(model));
            }
            _ => {
                root.insert("model".into(), json!({ "name": model }));
            }
        }
    }
    Ok(to_string_pretty(Value::Object(root)))
}

/// 合并写入 dotenv 文本：保留其它行，替换/追加指定键，并删除 remove_keys 中的旧键
pub fn render_dotenv(existing: Option<&str>, pairs: &[(&str, &str)]) -> String {
    render_dotenv_with_removals(existing, pairs, &[])
}

pub fn render_dotenv_with_removals(
    existing: Option<&str>,
    pairs: &[(&str, &str)],
    remove_keys: &[&str],
) -> String {
    let mut lines: Vec<String> = existing
        .unwrap_or("")
        .lines()
        .map(|l| l.to_string())
        .filter(|l| {
            let tt = l.trim_start().strip_prefix("export ").unwrap_or(l.trim_start());
            !remove_keys.iter().any(|rk| tt.starts_with(&format!("{rk}=")))
        })
        .collect();
    for (k, v) in pairs {
        let prefix = format!("{k}=");
        // 值含空格/# 时加引号，避免 dotenv 解析截断
        let rendered = if v.chars().any(|c| c.is_whitespace() || c == '#') {
            format!("\"{}\"", v.replace('"', ""))
        } else {
            v.to_string()
        };
        let new_line = format!("{k}={rendered}");
        let mut replaced = false;
        for line in lines.iter_mut() {
            let t = line.trim_start();
            if t.starts_with(&prefix) || t.starts_with(&format!("export {prefix}")) {
                if !replaced {
                    *line = new_line.clone();
                    replaced = true;
                } else {
                    // 重复键清理（替换为空行）
                    *line = String::new();
                }
            }
        }
        if !replaced {
            lines.push(new_line);
        }
    }
    let mut s = lines.join("\n");
    if !s.ends_with('\n') {
        s.push('\n');
    }
    // 折叠连续空行
    while s.contains("\n\n\n") {
        s = s.replace("\n\n\n", "\n\n");
    }
    s
}

fn parse_dotenv(text: &str) -> Map<String, Value> {
    let mut m = Map::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let t = t.strip_prefix("export ").unwrap_or(t);
        if let Some((k, v)) = t.split_once('=') {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            m.insert(k.trim().to_string(), json!(v));
        }
    }
    m
}

pub fn check_gemini(
    settings_path: &std::path::Path,
    env_path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(settings_path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let env_text = crate::services::fsutil::read_text_optional(env_path)
        .ok()
        .flatten()
        .unwrap_or_default();
    let env_map = parse_dotenv(&env_text);
    let Some(t) = text else {
        out.exists = !env_text.is_empty();
        return out;
    };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("JSON 解析失败：{e}"));
            return out;
        }
    };
    // .env（官方来源）与 settings.json（兼容字段）必须同时一致，任一处残留旧值都判未生效
    let env_get = |k: &str| -> String {
        env_map.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
    };
    let set_get = |k: &str| -> String {
        v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
    };
    let key_val = env_get("GEMINI_API_KEY");
    let set_key = set_get("GEMINI_API_KEY");
    let base = env_get("GOOGLE_GEMINI_BASE_URL");
    let set_base = set_get("GOOGLE_GEMINI_BASE_URL");
    let model_val = env_get("GEMINI_MODEL");
    let stale_auth = env_map.contains_key("GOOGLE_API_KEY")
        || v.get("GOOGLE_API_KEY").is_some()
        || v.get("GOOGLE_GENAI_USE_VERTEXAI").is_some();
    let model_name = v
        .get("model")
        .and_then(|m| m.get("name"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let no_bearer = !key_val.trim_start().to_ascii_lowercase().starts_with("bearer ")
        && !set_key.trim_start().to_ascii_lowercase().starts_with("bearer ");
    let key_ok = no_bearer && key_matches(&key_val, key_opt) && key_matches(&set_key, key_opt) && !stale_auth;
    let base_ok = base_matches(&base, base_url) && base_matches(&set_base, base_url);
    let model_ok = !model.is_empty() && model_val == model && model_name == model;
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() {
            "未设置".into()
        } else if no_bearer {
            mask_key(&key_val)
        } else {
            format!("格式错误（带 Bearer 前缀）：{}", mask_key(&key_val))
        },
        key_ok,
    ));
    out.fields.push(field(
        "接口地址",
        format!(
            ".env={} / settings={}",
            if base.is_empty() { "未设置" } else { &base },
            if set_base.is_empty() { "未设置" } else { &set_base }
        ),
        base_ok,
    ));
    out.fields.push(field(
        "模型",
        format!(
            ".env={} / settings={}",
            if model_val.is_empty() { "未设置" } else { &model_val },
            if model_name.is_empty() { "未设置" } else { &model_name }
        ),
        model_ok,
    ));
    if stale_auth {
        out.fields.push(field("旧鉴权字段残留", "GOOGLE_API_KEY / Vertex 开关仍存在", false));
    }
    out.configured = key_ok && base_ok && model_ok;
    out
}

// ============================================================
// OpenCode：~/.config/opencode/opencode.json
// 官方 schema（https://opencode.ai/config.json）顶层 `model` 字段格式 "provider/model" 即默认模型。
// ============================================================

pub fn render_opencode(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    // 清理旧服务商 provider 条目，只保留 apexlink
    let mut providers = Map::new();
    providers.insert("apexlink".into(), json!({}));
    root.insert("provider".into(), Value::Object(providers));
    let providers = root
        .get_mut("provider")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| AppError::new("config_parse", "opencode.json 的 provider 不是对象"))?;
    let entry = providers
        .get_mut("apexlink")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| AppError::new("config_parse", "provider.apexlink 不是对象"))?;
    entry.insert("npm".into(), json!("@ai-sdk/openai-compatible"));
    entry.insert("name".into(), json!(crate::brand::COMPANY_NAME));
    let mut options = Map::new();
    options.insert("baseURL".into(), json!(base_url));
    options.insert("apiKey".into(), json!(key));
    entry.insert("options".into(), Value::Object(options));
    let mut models = Map::new();
    if !model.is_empty() {
        models.insert(model.to_string(), json!({ "name": model }));
    }
    entry.insert("models".into(), Value::Object(models));
    if !model.is_empty() {
        // 默认字段双写：model 与 small_model 都指向当前条目，切换默认可读盘证实，
        // 不残留指向旧服务商/旧模型的小模型
        root.insert("model".into(), json!(format!("apexlink/{model}")));
        root.insert("small_model".into(), json!(format!("apexlink/{model}")));
    }
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_opencode(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("JSON 解析失败：{e}"));
            return out;
        }
    };
    let entry = v.get("provider").and_then(|p| p.get("apexlink"));
    let base = entry
        .and_then(|e| e.get("options"))
        .and_then(|o| o.get("baseURL"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("options"))
        .and_then(|o| o.get("apiKey"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let default_model = v.get("model").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let expected_model = if model.is_empty() {
        String::new()
    } else {
        format!("apexlink/{model}")
    };
    let small_model = v.get("small_model").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let key_ok = key_matches(&key_val, key_opt);
    let base_ok = base_matches(&base, base_url);
    let model_ok = !expected_model.is_empty()
        && default_model == expected_model
        && small_model == expected_model;
    let others: Vec<String> = v
        .get("provider")
        .and_then(|p| p.as_object())
        .map(|m| m.keys().filter(|k| k.as_str() != "apexlink").cloned().collect())
        .unwrap_or_default();
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "默认模型",
        format!(
            "model={} / small_model={}",
            if default_model.is_empty() { "未设置" } else { &default_model },
            if small_model.is_empty() { "未设置" } else { &small_model }
        ),
        model_ok,
    ));
    out.fields.push(field(
        "旧 provider 残留",
        if others.is_empty() { "无".into() } else { others.join(", ") },
        others.is_empty(),
    ));
    out.configured = base_ok && key_ok && model_ok && others.is_empty();
    out
}

// ============================================================
// OpenClaw：~/.openclaw/openclaw.json（JSON5：无引号键/尾逗号，合并 models.providers）
// ============================================================

pub fn render_openclaw(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    let models_val = root.entry("models".to_string()).or_insert_with(|| json!({}));
    let models_obj = models_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "openclaw.json 的 models 不是对象"))?;
    if !models_obj.contains_key("mode") {
        models_obj.insert("mode".into(), json!("merge"));
    }
    // 保留策略：其它 provider 条目保留（可能是用户自备的兜底），只替换 apexlink 条目；
    // 是否生效由 agents.defaults.model.primary 指向 apexlink/<model> 证实。
    // 旧版只写 provider、不写默认模型，OpenClaw 仍用旧默认，看起来像「点了没反应」。
    let providers_val = models_obj.entry("providers".to_string()).or_insert_with(|| json!({}));
    let providers = providers_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "openclaw.json 的 models.providers 不是对象，无法合并写入"))?;
    providers.insert("apexlink".into(), json!({}));
    let entry = providers
        .get_mut("apexlink")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| AppError::new("config_parse", "providers.apexlink 不是对象"))?;
    entry.insert("baseUrl".into(), json!(base_url));
    entry.insert("apiKey".into(), json!(key));
    entry.insert("api".into(), json!("openai-completions"));
    let mut list: Vec<Value> = Vec::new();
    if !model.is_empty() {
        list.push(json!({ "id": model, "name": model }));
    }
    entry.insert("models".into(), Value::Array(list));
    if !model.is_empty() {
        let agents_val = root.entry("agents".to_string()).or_insert_with(|| json!({}));
        let agents = agents_val
            .as_object_mut()
            .ok_or_else(|| AppError::new("config_parse", "openclaw.json 的 agents 不是对象，无法写入默认模型"))?;
        let defaults_val = agents.entry("defaults".to_string()).or_insert_with(|| json!({}));
        let defaults = defaults_val
            .as_object_mut()
            .ok_or_else(|| AppError::new("config_parse", "openclaw.json 的 agents.defaults 不是对象，无法写入默认模型"))?;
        let model_val = defaults.entry("model".to_string()).or_insert_with(|| json!({}));
        // agents.defaults.model 可能是字符串简写，统一升级为 {primary, fallbacks} 对象
        if !model_val.is_object() {
            *model_val = json!({});
        }
        let model_obj = model_val
            .as_object_mut()
            .ok_or_else(|| AppError::new("config_parse", "openclaw.json 的 agents.defaults.model 不是对象"))?;
        model_obj.insert("primary".into(), json!(format!("apexlink/{model}")));
        if let Some(fb) = model_obj.get_mut("fallbacks").and_then(|v| v.as_array_mut()) {
            fb.retain(|x| {
                x.as_str()
                    .map(|s| !s.starts_with("apexlink/"))
                    .unwrap_or(true)
            });
        }
    }
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_openclaw(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let root = match parse_json_or_empty(Some(&t)) {
        Ok(m) => Value::Object(m),
        Err(e) => {
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let provs = root
        .get("models")
        .and_then(|m| m.get("providers"))
        .and_then(|p| p.as_object());
    let entry = provs.and_then(|p| p.get("apexlink"));
    let base = entry
        .and_then(|e| e.get("baseUrl"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("apiKey"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let has_model = entry
        .and_then(|e| e.get("models"))
        .and_then(|m| m.as_array())
        .map(|a| a.iter().any(|m| m.get("id").and_then(|x| x.as_str()) == Some(model)))
        .unwrap_or(false);
    let others: Vec<String> = provs
        .map(|p| p.keys().filter(|k| k.as_str() != "apexlink").cloned().collect())
        .unwrap_or_default();
    let primary = root
        .get("agents")
        .and_then(|a| a.get("defaults"))
        .and_then(|d| d.get("model"))
        .and_then(|m| m.get("primary"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let expected_primary = if model.is_empty() { String::new() } else { format!("apexlink/{model}") };
    let default_ok = !expected_primary.is_empty() && primary == expected_primary;
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "模型",
        if has_model { model.to_string() } else { "未设置".into() },
        has_model,
    ));
    out.fields.push(field(
        "默认模型 primary",
        if primary.is_empty() { "未设置".into() } else { primary.clone() },
        default_ok,
    ));
    // 保留策略：其它 provider 保留不算残留，生效与否看 primary
    out.fields.push(field(
        "其它 provider（保留）",
        if others.is_empty() { "无".into() } else { others.join(", ") },
        true,
    ));
    out.configured = base_ok && key_ok && has_model && default_ok;
    out
}

// ============================================================
// Hermes：%LOCALAPPDATA%/hermes/config.yaml（custom_providers YAML 列表，结构化合并）
// 旧版实现只按文本追加导致出现两个同名顶层 custom_providers 键；现改为 YAML 解析 → 合并 → 序列化。
// ============================================================

fn hermes_entry(base_url: &str, key: &str, model: &str) -> Value {
    let mut models = Map::new();
    if !model.is_empty() {
        models.insert(model.to_string(), json!({ "name": model }));
    }
    json!({
        "name": "apexlink",
        "base_url": base_url,
        "api_key": key,
        "api_mode": "chat_completions",
        "models": Value::Object(models),
        "model": model
    })
}

pub fn render_hermes(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_yaml_or_empty(existing, "hermes config.yaml")?;
    // 清理旧服务商条目，仅保留/写入 apexlink 一条
    root.insert(
        "custom_providers".into(),
        Value::Array(vec![hermes_entry(base_url, key, model)]),
    );
    if !root.contains_key("mcp_servers") {
        root.insert("mcp_servers".into(), json!({}));
    }
    to_yaml(&Value::Object(root), "hermes config.yaml")
}

pub fn check_hermes(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    // 重复顶层键必须先于 YAML 解析检测：重复键时解析器可能直接报错或只认最后一块，
    // 旧代码把检测写在解析之后，永远走不到。检测后用修复文本继续读字段。
    let (fixed, dup_keys) = dedupe_yaml_top_level(&t);
    let dup = if dup_keys.iter().any(|k| k == "custom_providers") { 2 } else { 1 };
    let root: Value = match serde_yaml::from_str(&fixed) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("YAML 解析失败：{e}"));
            return out;
        }
    };
    let list = root.get("custom_providers").and_then(|v| v.as_array());
    let entry = list.and_then(|a| {
        a.iter()
            .find(|e| e.get("name").and_then(|n| n.as_str()) == Some("apexlink"))
    });
    let base = entry
        .and_then(|e| e.get("base_url"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("api_key"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let model_val = entry
        .and_then(|e| e.get("model"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let total = list.map(|a| a.len()).unwrap_or(0);
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    let model_ok = !model.is_empty() && model_val == model;
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "模型",
        if model_val.is_empty() { "未设置".into() } else { model_val.clone() },
        model_ok,
    ));
    out.fields.push(field(
        "旧条目/重复键",
        if dup <= 1 && total <= 1 {
            "无".into()
        } else {
            format!("顶层 custom_providers 出现 {dup} 次，条目 {total} 个")
        },
        dup <= 1 && total <= 1,
    ));
    out.configured = base_ok && key_ok && model_ok && dup <= 1 && total <= 1;
    out
}

// ============================================================
// Grok Build：~/.grok/config.toml（[models] default + [model."<id>"]）
// 清理其它 [model.*] 旧条目；default/session_summary 统一指向当前模型。
// ============================================================

pub fn render_grok(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    use toml_edit::{value, DocumentMut, Item, Table};
    let mut doc: DocumentMut = match existing {
        Some(t) if !t.trim().is_empty() => t
            .parse()
            .map_err(|e| AppError::new("config_parse", format!("grok config.toml 解析失败：{e}")))?,
        _ => DocumentMut::new(),
    };
    let model_id = if model.is_empty() { "apexlink-default".to_string() } else { model.to_string() };

    {
        let models_tbl = match doc.get_mut("models") {
            Some(item) if item.as_table().is_some() => item.as_table_mut().unwrap(),
            _ => {
                doc.insert("models", Item::Table(Table::new()));
                doc.get_mut("models").unwrap().as_table_mut().unwrap()
            }
        };
        models_tbl.insert("default", value(model_id.as_str()));
        // session_summary 无条件指向当前模型，避免摘要仍走旧模型
        models_tbl.insert("session_summary", value(model_id.as_str()));
    }

    // 清理旧模型条目（只保留下方要写入的当前模型）
    if let Some(item) = doc.get_mut("model") {
        if let Some(tbl) = item.as_table_mut() {
            let stale: Vec<String> = tbl.iter().map(|(k, _)| k.to_string()).filter(|k| k != &model_id).collect();
            for k in stale {
                tbl.remove(&k);
            }
        } else {
            doc.remove("model");
        }
    }
    {
        let model_tbl = match doc.get_mut("model") {
            Some(item) if item.as_table().is_some() => item.as_table_mut().unwrap(),
            _ => {
                doc.insert("model", Item::Table(Table::new()));
                doc.get_mut("model").unwrap().as_table_mut().unwrap()
            }
        };
        let entry_tbl = match model_tbl.get_mut(&model_id) {
            Some(item) if item.as_table().is_some() => item.as_table_mut().unwrap(),
            _ => {
                model_tbl.insert(&model_id, Item::Table(Table::new()));
                model_tbl.get_mut(&model_id).unwrap().as_table_mut().unwrap()
            }
        };
        // 条目内旧字段（env_key / http_headers 等）清理，只留托管字段
        let stale: Vec<String> = entry_tbl
            .iter()
            .map(|(k, _)| k.to_string())
            .filter(|k| !matches!(k.as_str(), "model" | "base_url" | "name" | "api_backend" | "api_key"))
            .collect();
        for k in stale {
            entry_tbl.remove(&k);
        }
        entry_tbl.insert("model", value(model_id.as_str()));
        entry_tbl.insert("base_url", value(base_url));
        entry_tbl.insert("name", value(crate::brand::COMPANY_NAME));
        entry_tbl.insert("api_backend", value("chat_completions"));
        entry_tbl.insert("api_key", value(key));
    }
    Ok(doc.to_string())
}

pub fn check_grok(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    use toml_edit::DocumentMut;
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let doc: DocumentMut = match t.parse() {
        Ok(d) => d,
        Err(e) => {
            out.parse_error = Some(format!("TOML 解析失败：{e}"));
            return out;
        }
    };
    let default = doc
        .get("models")
        .and_then(|m| m.get("default"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let others: Vec<String> = doc
        .get("model")
        .and_then(|m| m.as_table())
        .map(|t| t.iter().map(|(k, _)| k.to_string()).filter(|k| k != &default).collect())
        .unwrap_or_default();
    let entry = doc
        .get("model")
        .and_then(|m| m.as_table())
        .and_then(|t| t.get(&default))
        .and_then(|i| i.as_table());
    let base = entry
        .and_then(|t| t.get("base_url"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|t| t.get("api_key"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let model_val = entry
        .and_then(|t| t.get("model"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let session_summary = doc
        .get("models")
        .and_then(|m| m.get("session_summary"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let default_ok = !model.is_empty() && default == model && session_summary == model;
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    let model_ok = !model.is_empty() && model_val == model;
    out.fields.push(field(
        "默认模型",
        format!(
            "default={} / session_summary={}",
            if default.is_empty() { "未设置" } else { &default },
            if session_summary.is_empty() { "未设置" } else { &session_summary }
        ),
        default_ok,
    ));
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "模型字段",
        if model_val.is_empty() { "未设置".into() } else { model_val.clone() },
        model_ok,
    ));
    out.fields.push(field(
        "旧模型条目残留",
        if others.is_empty() { "无".into() } else { others.join(", ") },
        others.is_empty(),
    ));
    out.configured = default_ok && base_ok && key_ok && model_ok && others.is_empty();
    out
}

// ============================================================
// Kimi Code：~/.kimi-code/config.toml（default_model + providers.apexlink）
// 清理其它 providers 与旧 models 条目，default_model 指向 apexlink/<model>
// ============================================================

pub fn render_kimi(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    use toml_edit::{value, DocumentMut, Item, Table};
    let mut doc: DocumentMut = match existing {
        Some(t) if !t.trim().is_empty() => t
            .parse()
            .map_err(|e| AppError::new("config_parse", format!("kimi config.toml 解析失败：{e}")))?,
        _ => DocumentMut::new(),
    };
    let model_id = if model.is_empty() { "apexlink/default".to_string() } else { format!("apexlink/{model}") };

    doc.insert("default_model", value(model_id.as_str()));

    // providers 只保留 apexlink
    doc.insert("providers", Item::Table(Table::new()));
    let providers = doc.get_mut("providers").unwrap().as_table_mut().unwrap();
    let entry = {
        providers.insert("apexlink", Item::Table(Table::new()));
        providers.get_mut("apexlink").unwrap().as_table_mut().unwrap()
    };
    entry.insert("base_url", value(base_url));
    entry.insert("type", value("openai"));
    entry.insert("api_key", value(key));

    // models 只保留 apexlink 托管条目
    doc.insert("models", Item::Table(Table::new()));
    if !model.is_empty() {
        let models = doc.get_mut("models").unwrap().as_table_mut().unwrap();
        models.insert(&model_id, Item::Table(Table::new()));
        let m = models.get_mut(&model_id).unwrap().as_table_mut().unwrap();
        m.insert("provider", value("apexlink"));
        m.insert("model", value(model));
        m.insert("display_name", value(model));
    }
    Ok(doc.to_string())
}

pub fn check_kimi(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    use toml_edit::DocumentMut;
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let doc: DocumentMut = match t.parse() {
        Ok(d) => d,
        Err(e) => {
            out.parse_error = Some(format!("TOML 解析失败：{e}"));
            return out;
        }
    };
    let default_model = doc
        .get("default_model")
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let others: Vec<String> = doc
        .get("providers")
        .and_then(|p| p.as_table())
        .map(|t| t.iter().map(|(k, _)| k.to_string()).filter(|k| k != "apexlink").collect())
        .unwrap_or_default();
    let expected_id = if model.is_empty() { String::new() } else { format!("apexlink/{model}") };
    let old_models: Vec<String> = doc
        .get("models")
        .and_then(|p| p.as_table())
        .map(|t| {
            t.iter()
                .filter(|(k, item)| {
                    *k != expected_id.as_str()
                        || item
                            .as_table()
                            .and_then(|tt| tt.get("provider"))
                            .and_then(|i| i.as_str())
                            != Some("apexlink")
                        || item
                            .as_table()
                            .and_then(|tt| tt.get("model"))
                            .and_then(|i| i.as_str())
                            != Some(model)
                })
                .map(|(k, _)| k.to_string())
                .collect()
        })
        .unwrap_or_default();
    let entry = doc
        .get("providers")
        .and_then(|p| p.as_table())
        .and_then(|t| t.get("apexlink"))
        .and_then(|i| i.as_table());
    let base = entry
        .and_then(|t| t.get("base_url"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|t| t.get("api_key"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let expected_model = if model.is_empty() { String::new() } else { format!("apexlink/{model}") };
    let default_ok = !expected_model.is_empty() && default_model == expected_model;
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    out.fields.push(field(
        "默认模型",
        if default_model.is_empty() { "未设置".into() } else { default_model.clone() },
        default_ok,
    ));
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "旧 provider / 模型残留",
        if others.is_empty() && old_models.is_empty() {
            "无".into()
        } else {
            format!(
                "providers: [{}] models: [{}]",
                others.join(", "),
                old_models.join(", ")
            )
        },
        others.is_empty() && old_models.is_empty(),
    ));
    out.configured = default_ok && base_ok && key_ok && others.is_empty() && old_models.is_empty();
    out
}

// ============================================================
// DeepSeek Harness：~/.dsh/settings.json（providers.apexlink + options + defaultModel）
// ============================================================

pub fn render_dsh(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    let providers_val = root.entry("providers".to_string()).or_insert_with(|| json!({}));
    let providers = providers_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "settings.json 的 providers 不是对象"))?;
    let entry_val = providers.entry("apexlink".to_string()).or_insert_with(|| json!({}));
    let entry = entry_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "providers.apexlink 不是对象"))?;
    entry.insert("name".into(), json!(crate::brand::COMPANY_NAME));
    let options_val = entry.entry("options".to_string()).or_insert_with(|| json!({}));
    let options = options_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "providers.apexlink.options 不是对象"))?;
    options.insert("baseURL".into(), json!(base_url));
    options.insert("apiKey".into(), json!(key));
    options.entry("headers".to_string()).or_insert_with(|| json!({}));
    if !model.is_empty() {
        root.insert("defaultModel".into(), json!(model));
        root.insert("defaultProvider".into(), json!("apexlink"));
    }
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_dsh(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("JSON 解析失败：{e}"));
            return out;
        }
    };
    let entry = v.get("providers").and_then(|p| p.get("apexlink"));
    let base = entry
        .and_then(|e| e.get("options"))
        .and_then(|o| o.get("baseURL"))
        .or_else(|| entry.and_then(|e| e.get("baseURL")))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("options"))
        .and_then(|o| o.get("apiKey"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let model_val = v.get("defaultModel").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let default_provider = v.get("defaultProvider").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    let model_ok = !model.is_empty() && model_val == model && default_provider == "apexlink";
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "默认模型",
        format!(
            "{}/{}",
            if default_provider.is_empty() { "未设置" } else { &default_provider },
            if model_val.is_empty() { "未设置" } else { &model_val }
        ),
        model_ok,
    ));
    out.configured = base_ok && key_ok && model_ok;
    out
}

// ============================================================
// ZCode：~/.zcode/v2/.zcode/v2/provider_config.json（官方 schemaVersion:1）
// 写入 providerRules（access.type=api-key / api.type=openai-chat-completions）+ providerOrder 首位 +
// defaultModelSelection {providerId, modelId}；保留其它供应商条目。
// ============================================================

pub fn render_zcode(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_text_or_empty(existing, "provider_config.json")?;
    root.insert("schemaVersion".into(), json!(1));
    // 结构类型不对时明确报错，不静默覆盖用户整份配置
    let mut config = match root.get("config") {
        None => Map::new(),
        Some(c) => c
            .as_object()
            .cloned()
            .ok_or_else(|| AppError::new("config_parse", "provider_config.json 的 config 不是对象，无法合并写入"))?,
    };

    // providerOrder：apexlink 放首位，去重
    let mut order: Vec<Value> = vec![json!("apexlink")];
    if let Some(arr) = config.get("providerOrder").and_then(|v| v.as_array()) {
        for v in arr {
            if let Some(s) = v.as_str() {
                if s != "apexlink" {
                    order.push(json!(s));
                }
            }
        }
    }
    config.insert("providerOrder".into(), Value::Array(order));

    // providerConfigRules.providerRules：仅替换/追加 apexlink 条目
    let mut rules_obj = match config.get("providerConfigRules") {
        None => Map::new(),
        Some(v) => v
            .as_object()
            .cloned()
            .ok_or_else(|| AppError::new("config_parse", "provider_config.json 的 providerConfigRules 不是对象，无法合并写入"))?,
    };
    let mut rules: Vec<Value> = match rules_obj.get("providerRules") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .cloned()
            .ok_or_else(|| AppError::new("config_parse", "provider_config.json 的 providerRules 不是数组，无法合并写入"))?,
    };
    let entry = json!({
        "providerId": "apexlink",
        "providerName": crate::brand::COMPANY_NAME,
        "config": {
            "group": "standard-personal",
            "access": { "type": "api-key", "apiKey": key },
            "api": { "type": "openai-chat-completions", "baseUrl": base_url },
            "personalModelIds": [model],
            "modelOrder": [model]
        }
    });
    let mut replaced = false;
    rules.retain(|r| {
        let id = r.get("providerId").and_then(|x| x.as_str()).unwrap_or("");
        if id == "apexlink" {
            if replaced {
                false
            } else {
                replaced = true;
                false // 先移除，后面追加新值保持顺序
            }
        } else {
            true
        }
    });
    rules.push(entry);
    rules_obj.insert("providerRules".into(), Value::Array(rules));
    config.insert("providerConfigRules".into(), Value::Object(rules_obj));

    // modelConfigRules 保留，没有则补空结构
    if !config.contains_key("modelConfigRules") {
        config.insert(
            "modelConfigRules".into(),
            json!({ "providerModelRules": [], "manualProviderModelRules": [] }),
        );
    }
    config.insert(
        "defaultModelSelection".into(),
        json!({ "providerId": "apexlink", "modelId": model }),
    );
    root.insert("config".into(), Value::Object(config));
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_zcode(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("JSON 解析失败：{e}"));
            return out;
        }
    };
    let rules = v
        .get("config")
        .and_then(|c| c.get("providerConfigRules"))
        .and_then(|p| p.get("providerRules"))
        .and_then(|r| r.as_array());
    let entry = rules.and_then(|a| {
        a.iter()
            .find(|r| r.get("providerId").and_then(|x| x.as_str()) == Some("apexlink"))
    });
    let base = entry
        .and_then(|e| e.get("config"))
        .and_then(|c| c.get("api"))
        .and_then(|a| a.get("baseUrl"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("config"))
        .and_then(|c| c.get("access"))
        .and_then(|a| a.get("apiKey"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let sel = v.get("config").and_then(|c| c.get("defaultModelSelection"));
    let sel_provider = sel.and_then(|s| s.get("providerId")).and_then(|x| x.as_str()).unwrap_or("");
    let sel_model = sel.and_then(|s| s.get("modelId")).and_then(|x| x.as_str()).unwrap_or("");
    let first_order = v
        .get("config")
        .and_then(|c| c.get("providerOrder"))
        .and_then(|o| o.as_array())
        .and_then(|a| a.first())
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let apex_count = rules
        .map(|a| {
            a.iter()
                .filter(|r| r.get("providerId").and_then(|x| x.as_str()) == Some("apexlink"))
                .count()
        })
        .unwrap_or(0);
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt) && apex_count == 1;
    let sel_ok = sel_provider == "apexlink" && sel_model == model && first_order == "apexlink";
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "默认模型",
        if sel_model.is_empty() {
            "未设置（defaultModelSelection）".into()
        } else {
            format!("{sel_provider}/{sel_model}")
        },
        sel_ok,
    ));
    out.fields.push(field(
        "providerOrder 首位",
        if first_order.is_empty() { "未设置".into() } else { first_order.to_string() },
        first_order == "apexlink",
    ));
    out.configured = base_ok && key_ok && sel_ok;
    out
}

// ============================================================
// Pi：~/.pi/agent/models.json（providers.<name>）+ ~/.pi/agent/settings.json（defaultProvider/defaultModel）
// 格式来源：官方包 @mariozechner/pi-coding-agent docs/models.md、docs/settings.md
// ============================================================

pub fn render_pi_models(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    let providers_val = root.entry("providers".to_string()).or_insert_with(|| json!({}));
    let providers = providers_val
        .as_object_mut()
        .ok_or_else(|| AppError::new("config_parse", "models.json 的 providers 不是对象"))?;
    let mut models = Vec::new();
    if !model.is_empty() {
        models.push(json!({
            "id": model,
            "name": model,
            "reasoning": false,
            "input": ["text"],
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
            "contextWindow": 128000,
            "maxTokens": 16384
        }));
    }
    providers.insert(
        "apexlink".into(),
        json!({
            "name": crate::brand::COMPANY_NAME,
            "baseUrl": base_url,
            "api": "openai-completions",
            "apiKey": key,
            "models": models
        }),
    );
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn render_pi_settings(existing: Option<&str>, model: &str) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    root.insert("defaultProvider".into(), json!("apexlink"));
    if !model.is_empty() {
        root.insert("defaultModel".into(), json!(model));
    }
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_pi(
    models_path: &std::path::Path,
    settings_path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(models_path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("models.json 解析失败：{e}"));
            return out;
        }
    };
    let stext = crate::services::fsutil::read_text_optional(settings_path)
        .ok()
        .flatten()
        .unwrap_or_default();
    let sv: Value = if stext.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(&stext) {
            Ok(v) => v,
            Err(e) => {
                out.parse_error = Some(format!("settings.json 解析失败：{e}"));
                json!({})
            }
        }
    };
    let entry = v.get("providers").and_then(|p| p.get("apexlink"));
    let base = entry
        .and_then(|e| e.get("baseUrl"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("apiKey"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let default_provider = sv.get("defaultProvider").and_then(|x| x.as_str()).unwrap_or("");
    let default_model = sv.get("defaultModel").and_then(|x| x.as_str()).unwrap_or("");
    let has_model = entry
        .and_then(|e| e.get("models"))
        .and_then(|m| m.as_array())
        .map(|a| a.iter().any(|m| m.get("id").and_then(|x| x.as_str()) == Some(model)))
        .unwrap_or(false);
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    let sel_ok = default_provider == "apexlink" && default_model == model;
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "默认模型",
        if default_model.is_empty() {
            "未设置".into()
        } else {
            format!("{default_provider}/{default_model}")
        },
        sel_ok && has_model,
    ));
    out.configured = base_ok && key_ok && sel_ok && has_model && out.parse_error.is_none();
    out
}

// ============================================================
// MiniMax Code：~/.minimax/config.yaml（$MINIMAX_DATA_DIR/config.yaml）
// 官方包 @minimax-ai/code README + 实现：custom_provider.<id>.options.{baseURL,apiKey}、models、defaultModel
// 默认模型格式：custom_provider:<id>/<model>
// ============================================================

pub fn render_minimax(
    existing: Option<&str>,
    base_url: &str,
    key: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_yaml_or_empty(existing, "minimax config.yaml")?;
    // 清理旧 custom_provider 条目，只保留 apexlink
    let mut providers = Map::new();
    let mut model_map = Map::new();
    if !model.is_empty() {
        model_map.insert(model.to_string(), json!({ "name": model }));
    }
    providers.insert(
        "apexlink".into(),
        json!({
            "name": crate::brand::COMPANY_NAME,
            "enabled": true,
            "api": "openai-completions",
            "options": { "baseURL": base_url, "apiKey": key },
            "models": Value::Object(model_map)
        }),
    );
    root.insert("custom_provider".into(), Value::Object(providers));
    if !model.is_empty() {
        root.insert("defaultModel".into(), json!(format!("custom_provider:apexlink/{model}")));
    }
    to_yaml(&Value::Object(root), "minimax config.yaml")
}

pub fn check_minimax(
    path: &std::path::Path,
    base_url: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let (fixed, dup_keys) = dedupe_yaml_top_level(&t);
    let root: Value = match serde_yaml::from_str(&fixed) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("YAML 解析失败：{e}"));
            return out;
        }
    };
    let providers = root.get("custom_provider").and_then(|p| p.as_object());
    let entry = providers.and_then(|p| p.get("apexlink"));
    let base = entry
        .and_then(|e| e.get("options"))
        .and_then(|o| o.get("baseURL"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let key_val = entry
        .and_then(|e| e.get("options"))
        .and_then(|o| o.get("apiKey"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let default_model = root.get("defaultModel").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let expected_model = if model.is_empty() { String::new() } else { format!("custom_provider:apexlink/{model}") };
    let others: Vec<String> = providers
        .map(|p| p.keys().filter(|k| k.as_str() != "apexlink").cloned().collect())
        .unwrap_or_default();
    let base_ok = base_matches(&base, base_url);
    let key_ok = key_matches(&key_val, key_opt);
    let model_ok = !expected_model.is_empty() && default_model == expected_model;
    out.fields.push(field("接口地址", if base.is_empty() { "未设置".into() } else { base.clone() }, base_ok));
    out.fields.push(field(
        "密钥",
        if key_val.is_empty() { "未设置".into() } else { mask_key(&key_val) },
        key_ok,
    ));
    out.fields.push(field(
        "默认模型",
        if default_model.is_empty() { "未设置".into() } else { default_model.clone() },
        model_ok,
    ));
    out.fields.push(field(
        "旧 provider 残留",
        if others.is_empty() { "无".into() } else { others.join(", ") },
        others.is_empty(),
    ));
    out.fields.push(field(
        "重复顶层键",
        if dup_keys.is_empty() { "无".into() } else { dup_keys.join(", ") },
        dup_keys.is_empty(),
    ));
    out.configured = base_ok && key_ok && model_ok && others.is_empty() && dup_keys.is_empty();
    out
}

// ============================================================
// Antigravity CLI：~/.gemini/antigravity-cli/settings.json
// 官方文档 antigravity.google/docs/install + /docs/settings：
//   - settings.json 设 modelProvider="gemini"、customModels 条目 modelName="gemini-api://<base_url>/models/<model>"
//   - 密钥与自定义端点仅通过环境变量 GEMINI_API_KEY / GOOGLE_GEMINI_BASE_URL 生效（官方说明不读取 .env）
//   - Antigravity App 桌面端官方不支持自定义端点，仅 CLI（agy）生效
// ============================================================

pub fn render_antigravity(
    existing: Option<&str>,
    base_url_root: &str,
    model: &str,
) -> Result<String, AppError> {
    let mut root = parse_json_or_empty(existing)?;
    root.insert("modelProvider".into(), json!("gemini"));
    if !model.is_empty() {
        root.insert("model".into(), json!(model));
    }
    let mut custom: Vec<Value> = root
        .get("customModels")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    custom.retain(|e| {
        e.get("label").and_then(|x| x.as_str()) != Some(model)
            && e.get("modelName").and_then(|x| x.as_str())
                != Some(format!("gemini-api://{}/models/{}", base_url_root, model).as_str())
    });
    if !model.is_empty() {
        custom.push(json!({
            "label": model,
            "modelName": format!("gemini-api://{}/models/{}", base_url_root, model)
        }));
    }
    root.insert("customModels".into(), Value::Array(custom));
    Ok(to_string_pretty(Value::Object(root)))
}

pub fn check_antigravity(
    settings_path: &std::path::Path,
    base_url_root: &str,
    key_opt: Option<&str>,
    model: &str,
) -> ExtraCheck {
    let mut out = ExtraCheck::default();
    let text = match crate::services::fsutil::read_text_optional(settings_path) {
        Ok(t) => t,
        Err(e) => {
            out.exists = true;
            out.parse_error = Some(e.message);
            return out;
        }
    };
    let Some(t) = text else { return out };
    out.exists = true;
    let v: Value = match serde_json::from_str(&t) {
        Ok(v) => v,
        Err(e) => {
            out.parse_error = Some(format!("JSON 解析失败：{e}"));
            return out;
        }
    };
    let provider = v.get("modelProvider").and_then(|x| x.as_str()).unwrap_or("");
    let model_val = v.get("model").and_then(|x| x.as_str()).unwrap_or("");
    let want_name = format!("gemini-api://{}/models/{}", base_url_root, model);
    let has_model = v
        .get("customModels")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter().any(|e| {
                e.get("modelName").and_then(|x| x.as_str()) == Some(want_name.as_str())
            })
        })
        .unwrap_or(false);
    let provider_ok = provider == "gemini";
    let model_ok = model_val == model && has_model;
    out.fields.push(field("认证方式 modelProvider", if provider.is_empty() { "未设置".into() } else { provider.to_string() }, provider_ok));
    out.fields.push(field("模型", if model_val.is_empty() { "未设置".into() } else { model_val.to_string() }, model_ok));
    out.fields.push(field("customModels", if has_model { want_name.clone() } else { "未设置".into() }, has_model));
    // 密钥与端点走用户环境变量，读注册表校验（测试跳过时不判失败）
    let skip_env = std::env::var("APEXLINK_SKIP_USER_ENV").map(|v| v == "1").unwrap_or(false);
    let env_key = read_user_env("GEMINI_API_KEY").unwrap_or_default();
    let env_base = read_user_env("GOOGLE_GEMINI_BASE_URL").unwrap_or_default();
    let env_ok = skip_env
        || (key_matches(&env_key, key_opt)
            && env_base.trim().trim_end_matches('/') == base_url_root.trim().trim_end_matches('/'));
    out.fields.push(field(
        "环境变量密钥/端点",
        if skip_env {
            "测试环境跳过".into()
        } else {
            format!(
                "GEMINI_API_KEY={} / GOOGLE_GEMINI_BASE_URL={}",
                if env_key.is_empty() { "未设置".to_string() } else { mask_key(&env_key) },
                if env_base.is_empty() { "未设置" } else { &env_base }
            )
        },
        env_ok,
    ));
    out.configured = provider_ok && model_ok && env_ok;
    out.note = Some("仅 Antigravity CLI（agy）生效；Antigravity App 官方不支持自定义端点".into());
    out
}

/// Antigravity 环境变量（GEMINI_API_KEY / GOOGLE_GEMINI_BASE_URL）备份内容
pub fn antigravity_env_backup_value(
    existing_backup: Option<&str>,
    key: &str,
    base_url_root: &str,
) -> String {
    // 已有备份则保留最初的原值（重复写入不覆盖原始备份），但 written 必须更新为本次值：
    // 旧版整份返回旧备份，第二次一键配置会把旧密钥重新写回环境变量
    if let Some(t) = existing_backup {
        if let Ok(mut v) = serde_json::from_str::<Value>(t) {
            if let Some(obj) = v.as_object_mut() {
                obj.insert(
                    "written".into(),
                    json!({ "GEMINI_API_KEY": key, "GOOGLE_GEMINI_BASE_URL": base_url_root }),
                );
                return to_string_pretty(v);
            }
        }
    }
    let prev_key = read_user_env("GEMINI_API_KEY");
    let prev_base = read_user_env("GOOGLE_GEMINI_BASE_URL");
    let backup = json!({
        "GEMINI_API_KEY": prev_key,
        "GOOGLE_GEMINI_BASE_URL": prev_base,
        "written": { "GEMINI_API_KEY": key, "GOOGLE_GEMINI_BASE_URL": base_url_root }
    });
    to_string_pretty(backup)
}

/// 读取 HKCU\Environment 用户环境变量（Windows）；非 Windows / 测试跳过返回 None
pub fn read_user_env(name: &str) -> Option<String> {
    if std::env::var("APEXLINK_SKIP_USER_ENV").map(|v| v == "1").unwrap_or(false) {
        return None;
    }
    #[cfg(target_os = "windows")]
    {
        use crate::services::proc::NoWindowExt;
        let mut cmd = std::process::Command::new("reg");
        cmd.args(["query", "HKCU\\Environment", "/v", name]);
        cmd.hide();
        let out = crate::services::proc::output_with_timeout(&mut cmd, std::time::Duration::from_secs(3)).ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with(name) {
                let parts: Vec<&str> = t.split_whitespace().collect();
                if parts.len() >= 3 {
                    return Some(parts[2..].join(" "));
                }
            }
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = name;
        None
    }
}

/// 写入/删除 HKCU\Environment 用户环境变量（Windows）。测试可设 APEXLINK_SKIP_USER_ENV=1 跳过。
pub fn write_user_env(name: &str, value: Option<&str>) -> Result<(), AppError> {
    if std::env::var("APEXLINK_SKIP_USER_ENV").map(|v| v == "1").unwrap_or(false) {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        use crate::services::proc::NoWindowExt;
        let mut cmd = std::process::Command::new("reg");
        match value {
            Some(v) if !v.trim().is_empty() => {
                cmd.args(["add", "HKCU\\Environment", "/v", name, "/t", "REG_SZ", "/d", v, "/f"]);
            }
            _ => {
                cmd.args(["delete", "HKCU\\Environment", "/v", name, "/f"]);
            }
        }
        cmd.hide();
        let out = crate::services::proc::output_with_timeout(&mut cmd, std::time::Duration::from_secs(5))
            .map_err(|e| AppError::new("io", format!("写入用户环境变量 {name} 失败：{e}")))?;
        // 删除不存在的变量会返回非 0，忽略
        if !out.status.success() && value.is_some() {
            return Err(AppError::new(
                "io",
                format!("写入用户环境变量 {name} 失败：{}", String::from_utf8_lossy(&out.stderr).trim()),
            ));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (name, value);
        Err(AppError::new("unsupported", "当前系统不支持设置用户环境变量。"))
    }
}

/// 还原 Antigravity 环境变量（backup 文件内容为 {GEMINI_API_KEY: prev|null, GOOGLE_GEMINI_BASE_URL: prev|null}）
pub fn restore_antigravity_env_from_backup(text: &str) {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        for name in ["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"] {
            match v.get(name).and_then(|x| x.as_str()) {
                Some(prev) if !prev.trim().is_empty() => {
                    let _ = write_user_env(name, Some(prev));
                }
                _ => {
                    let _ = write_user_env(name, None);
                }
            }
        }
    }
}
