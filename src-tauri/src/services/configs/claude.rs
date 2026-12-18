use std::path::Path;

use serde_json::{json, Value};

use crate::error::AppError;
use crate::models::{ConfigFileStatus, FieldStatus};
use crate::services::api::mask_key;

/// Claude Code `env` 中与模型/接口/鉴权相关的托管字段（固定字段）。
/// 另外所有以 `ANTHROPIC_DEFAULT_` / `ANTHROPIC_MODEL_` / `CLAUDE_CODE_SUBAGENT_MODEL` 开头的变体字段
/// （含 `*_MODEL_NAME`、`*_MODEL_DESCRIPTION`、`ANTHROPIC_DEFAULT_FABLE_MODEL` 等旧服务商残留）
/// 也会在写入时一并清理，避免旧模型名/旧服务商描述残留。
pub const MANAGED_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_MODEL_DESCRIPTION",
    "ANTHROPIC_PROVIDER",
    "ANTHROPIC_PROVIDER_NAME",
    "CLAUDE_CODE_PROVIDER",
    "CLAUDE_CODE_SUBAGENT_MODEL",
];

/// 写入后仍应保留的 env 字段（其余托管字段出现即视为旧残留）
pub const KEPT_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_MODEL",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
];

/// 残留字段展示值：密钥/令牌/自定义头一律打码，绝不把原值带进状态与日志
fn residual_display(key: &str, val: &Value) -> String {
    let upper = key.to_ascii_uppercase();
    if upper.contains("KEY") || upper.contains("TOKEN") || upper.contains("HEADER") {
        let raw = val.as_str().unwrap_or("");
        return format!("{key}={}", if raw.is_empty() { "已设置".to_string() } else { mask_key(raw) });
    }
    let sv = val
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| val.to_string());
    format!("{key}={sv}")
}

/// 判断某个 env 键是否属于本软件托管的模型/鉴权字段（含各种别名/描述变体）
pub fn is_managed_env_key(k: &str) -> bool {
    if MANAGED_ENV_KEYS.contains(&k) {
        return true;
    }
    k.starts_with("ANTHROPIC_DEFAULT_")
        || k.starts_with("ANTHROPIC_MODEL_")
        || k.starts_with("CLAUDE_CODE_SUBAGENT_MODEL")
        || k.ends_with("_MODEL_NAME")
        || k.ends_with("_MODEL_DESCRIPTION")
}

/// 旧服务商残留的顶层模型字段（非 env 标准字段），写入时清理。
/// `keep_value` 为当前生效主模型：顶层字段值与之一致时不算残留（状态检查用）；
/// 渲染时传 None 表示全部清理后由 env 统一生效。
fn stale_top_level_keys(root: &Value, keep_value: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(obj) = root.as_object() {
        for (k, v) in obj {
            if k == "env" {
                continue;
            }
            let lk = k.to_ascii_lowercase();
            if lk.contains("model") && !v.is_null() {
                let s = match v {
                    Value::String(x) => x.clone(),
                    _ => v.to_string(),
                };
                if s.trim().is_empty() {
                    continue;
                }
                if keep_value.map(|keep| keep == s.trim()).unwrap_or(false) {
                    continue;
                }
                found.push(k.clone());
            }
        }
    }
    found
}

fn env_string(env: Option<&serde_json::Map<String, Value>>, key: &str) -> String {
    env.and_then(|e| e.get(key))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// 生成写入后的 settings.json 内容：
/// - 清理全部托管字段（含旧服务商别名/描述/子模型残留）
/// - 统一写入当前模型：主模型、Opus/Sonnet 指向主模型；Haiku/SmallFast 指向小模型；子代理模型指向主模型
/// - 保留用户的其它配置项（theme、permissions、hooks 等非模型字段）
pub fn render_settings(
    path: &Path,
    existing: Option<&str>,
    key: &str,
    model: &str,
    small_model: &str,
    base_url: &str,
) -> Result<String, AppError> {
    let path_str = path.display().to_string();
    let mut root: Value = match existing {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(text)
            .map_err(|e| AppError::config_parse(&path_str, format!("JSON 解析失败：{e}")))?,
        _ => json!({}),
    };
    // 先算旧顶层模型字段，再借 env：避免同时持有 root 的不可变借用与 env 的可变借用
    let stale_top = stale_top_level_keys(&root, None);
    let obj = root.as_object_mut().ok_or_else(|| {
        AppError::config_parse(&path_str, "配置文件顶层不是 JSON 对象")
    })?;
    // 清理旧的顶层模型字段（非 Claude Code 标准配置，通常是旧服务商残留）
    for k in stale_top {
        obj.remove(&k);
    }

    let env_val = obj.entry("env").or_insert_with(|| json!({}));
    let env = env_val.as_object_mut().ok_or_else(|| {
        AppError::config_parse(&path_str, "env 字段不是 JSON 对象，无法合并写入")
    })?;

    // 清理所有托管字段（含前缀变体：ANTHROPIC_DEFAULT_* / *_MODEL_NAME / *_MODEL_DESCRIPTION 等）
    let managed_keys: Vec<String> = env
        .keys()
        .filter(|k| is_managed_env_key(k))
        .cloned()
        .collect();
    for k in managed_keys {
        env.remove(&k);
    }

    let small = if small_model.trim().is_empty() {
        model
    } else {
        small_model
    };
    env.insert("ANTHROPIC_BASE_URL".into(), json!(base_url));
    env.insert("ANTHROPIC_AUTH_TOKEN".into(), json!(key));
    env.insert("ANTHROPIC_MODEL".into(), json!(model));
    // 模型别名全部指向当前生效模型/小模型：Claude Code 内部按别名取模型时不会回落到旧模型名
    env.insert("ANTHROPIC_DEFAULT_OPUS_MODEL".into(), json!(model));
    env.insert("ANTHROPIC_DEFAULT_SONNET_MODEL".into(), json!(model));
    env.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), json!(small));
    // 旧版 Claude Code 认 ANTHROPIC_SMALL_FAST_MODEL
    env.insert("ANTHROPIC_SMALL_FAST_MODEL".into(), json!(small));
    // 子代理模型同样指向当前主模型，避免残留旧服务商模型名
    env.insert("CLAUDE_CODE_SUBAGENT_MODEL".into(), json!(model));
    // 确保不残留备用鉴权/自定义头
    env.remove("ANTHROPIC_API_KEY");
    env.remove("ANTHROPIC_CUSTOM_HEADERS");

    serde_json::to_string_pretty(&root)
        .map(|mut s| {
            s.push('\n');
            s
        })
        .map_err(|e| AppError::new("config", format!("生成配置内容失败：{e}")))
}

pub fn status(
    path: &Path,
    key_opt: Option<&str>,
    base_url: &str,
    expected_model: Option<&str>,
    expected_small: Option<&str>,
) -> ConfigFileStatus {
    let path_str = path.display().to_string();
    let base = base_url.to_string();
    let text = match crate::services::fsutil::read_text_optional(path) {
        Ok(Some(t)) => Some(t),
        Ok(None) => None,
        Err(e) => {
            return ConfigFileStatus {
                tool: "claude_code".into(),
                path: path_str,
                exists: true,
                configured: false,
                drift: false,
                parse_error: Some(e.message),
                fields: vec![],
            }
        }
    };

    let exists = text.is_some();
    let mut fields = vec![];
    let mut configured = false;
    let mut parse_error = None;

    if let Some(t) = text {
        match serde_json::from_str::<Value>(&t) {
            Ok(v) => {
                let env = v.get("env").and_then(|e| e.as_object());
                let base_val = env_string(env, "ANTHROPIC_BASE_URL");
                let token_val = env_string(env, "ANTHROPIC_AUTH_TOKEN");
                let api_key_val = env_string(env, "ANTHROPIC_API_KEY");
                let model_val = env_string(env, "ANTHROPIC_MODEL");
                let sonnet_val = env_string(env, "ANTHROPIC_DEFAULT_SONNET_MODEL");
                let haiku_val = env_string(env, "ANTHROPIC_DEFAULT_HAIKU_MODEL");
                let opus_val = env_string(env, "ANTHROPIC_DEFAULT_OPUS_MODEL");
                let small_val = env_string(env, "ANTHROPIC_SMALL_FAST_MODEL");
                let subagent_val = env_string(env, "CLAUDE_CODE_SUBAGENT_MODEL");

                // 旧残留：env 中任何托管字段（描述/名称/其它别名）或顶层模型字段
                let mut residual: Vec<String> = Vec::new();
                if let Some(e) = env {
                    for (k, val) in e {
                        if KEPT_ENV_KEYS.contains(&k.as_str()) {
                            continue;
                        }
                        if is_managed_env_key(k) {
                            residual.push(residual_display(k, val));
                        }
                    }
                }
                let top_stale = stale_top_level_keys(&v, Some(model_val.as_str()));
                if !top_stale.is_empty() {
                    residual.push(format!("顶层: {}", top_stale.join(",")));
                }

                let base_ok = !base.is_empty() && base_val == base;
                let token_ok = if token_val.is_empty() {
                    false
                } else {
                    match key_opt {
                        Some(k) => token_val == k,
                        None => token_val.starts_with("sk-"),
                    }
                };
                let model_ok = !model_val.is_empty()
                    && expected_model.map(|m| m == model_val).unwrap_or(true);
                let small_expected = expected_small.filter(|s| !s.is_empty());
                let small_target = small_expected.unwrap_or(model_val.as_str());
                let sonnet_ok = !sonnet_val.is_empty() && sonnet_val == model_val;
                let opus_ok = !opus_val.is_empty() && opus_val == model_val;
                let haiku_ok = !haiku_val.is_empty() && haiku_val == small_target;
                let small_ok = !small_val.is_empty() && small_val == small_target;
                let subagent_ok = subagent_val.is_empty() || subagent_val == model_val;
                configured = base_ok
                    && token_ok
                    && model_ok
                    && api_key_val.is_empty()
                    && sonnet_ok
                    && opus_ok
                    && haiku_ok
                    && small_ok
                    && subagent_ok
                    && residual.is_empty();

                fields.push(FieldStatus {
                    label: "接口地址".into(),
                    value: if base_val.is_empty() {
                        "未设置".into()
                    } else {
                        base_val.clone()
                    },
                    ok: base_ok,
                });
                fields.push(FieldStatus {
                    label: "密钥".into(),
                    value: if token_val.is_empty() {
                        "未设置".into()
                    } else {
                        mask_key(&token_val)
                    },
                    ok: token_ok,
                });
                fields.push(FieldStatus {
                    label: "主模型".into(),
                    value: if model_val.is_empty() {
                        "未设置".into()
                    } else {
                        model_val.clone()
                    },
                    ok: model_ok,
                });
                fields.push(FieldStatus {
                    label: "Sonnet 模型".into(),
                    value: if sonnet_val.is_empty() {
                        "未设置".into()
                    } else {
                        sonnet_val.clone()
                    },
                    ok: sonnet_ok,
                });
                fields.push(FieldStatus {
                    label: "Opus 模型".into(),
                    value: if opus_val.is_empty() {
                        "未设置".into()
                    } else {
                        opus_val.clone()
                    },
                    ok: opus_ok,
                });
                fields.push(FieldStatus {
                    label: "Haiku 模型".into(),
                    value: if haiku_val.is_empty() {
                        "未设置".into()
                    } else {
                        haiku_val.clone()
                    },
                    ok: haiku_ok,
                });
                fields.push(FieldStatus {
                    label: "SmallFast 模型".into(),
                    value: if small_val.is_empty() {
                        "未设置".into()
                    } else {
                        small_val.clone()
                    },
                    ok: small_ok,
                });
                if !subagent_val.is_empty() {
                    fields.push(FieldStatus {
                        label: "子代理模型".into(),
                        value: subagent_val.clone(),
                        ok: subagent_ok,
                    });
                }
                if !api_key_val.is_empty() {
                    fields.push(FieldStatus {
                        label: "旧 ANTHROPIC_API_KEY".into(),
                        value: format!("残留 {}", mask_key(&api_key_val)),
                        ok: false,
                    });
                }
                if !residual.is_empty() {
                    fields.push(FieldStatus {
                        label: "旧残留字段".into(),
                        value: residual.join("; "),
                        ok: false,
                    });
                }
            }
            Err(e) => {
                parse_error = Some(format!("JSON 解析失败：{e}"));
            }
        }
    }

    ConfigFileStatus {
        tool: "claude_code".into(),
        path: path_str,
        exists,
        configured,
        drift: false,
        parse_error,
        fields,
    }
}

/// 写入后自检：重新读盘返回「实际生效」的地址、模型、子模型与残留检查
pub fn verify_effective(
    path: &Path,
    expected_base: &str,
    expected_key: &str,
    expected_model: &str,
    expected_small: &str,
) -> Result<Vec<FieldStatus>, AppError> {
    let path_str = path.display().to_string();
    let text = crate::services::fsutil::read_text_optional(path)?
        .ok_or_else(|| AppError::new("verify_failed", format!("写入后找不到配置文件：{path_str}")))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| AppError::config_parse(&path_str, format!("写入后 JSON 解析失败：{e}")))?;
    let env = v.get("env").and_then(|e| e.as_object());
    let base = env_string(env, "ANTHROPIC_BASE_URL");
    let model = env_string(env, "ANTHROPIC_MODEL");
    let haiku = env_string(env, "ANTHROPIC_DEFAULT_HAIKU_MODEL");
    let small = env_string(env, "ANTHROPIC_SMALL_FAST_MODEL");
    let subagent = env_string(env, "CLAUDE_CODE_SUBAGENT_MODEL");
    let token = env_string(env, "ANTHROPIC_AUTH_TOKEN");
    let opus = env_string(env, "ANTHROPIC_DEFAULT_OPUS_MODEL");
    let sonnet = env_string(env, "ANTHROPIC_DEFAULT_SONNET_MODEL");
    let small_target = if expected_small.is_empty() { expected_model } else { expected_small };
    let mut residual: Vec<String> = Vec::new();
    if let Some(e) = env {
        for (k, val) in e {
            if KEPT_ENV_KEYS.contains(&k.as_str()) {
                continue;
            }
            if is_managed_env_key(k) {
                residual.push(residual_display(k, val));
            }
        }
    }
    let top_stale = stale_top_level_keys(&v, Some(expected_model));
    for k in top_stale {
        residual.push(format!("顶层:{k}"));
    }
    let ok_base = !expected_base.is_empty() && base == expected_base;
    let ok_model = model == expected_model;
    let ok_small = haiku == small_target && small == small_target;
    let ok_subagent = subagent == expected_model;
    let ok_key = !expected_key.is_empty() && token == expected_key;
    let ok_alias = opus == expected_model && sonnet == expected_model;
    let ok_residual = residual.is_empty();
    Ok(vec![
        FieldStatus {
            label: "生效地址".into(),
            value: if base.is_empty() { "未设置".into() } else { base },
            ok: ok_base,
        },
        FieldStatus {
            label: "生效模型".into(),
            value: if model.is_empty() { "未设置".into() } else { model },
            ok: ok_model,
        },
        FieldStatus {
            label: "密钥".into(),
            value: if token.is_empty() { "未设置".into() } else { mask_key(&token) },
            ok: ok_key,
        },
        FieldStatus {
            label: "Opus/Sonnet 别名".into(),
            value: format!(
                "Opus={} / Sonnet={}",
                if opus.is_empty() { "未设置" } else { &opus },
                if sonnet.is_empty() { "未设置" } else { &sonnet }
            ),
            ok: ok_alias,
        },
        FieldStatus {
            label: "子模型".into(),
            value: if ok_small {
                format!("Haiku={haiku} / SmallFast={small}")
            } else {
                format!("Haiku={} / SmallFast={}", if haiku.is_empty() { "未设置" } else { &haiku }, if small.is_empty() { "未设置" } else { &small })
            },
            ok: ok_small,
        },
        FieldStatus {
            label: "子代理模型".into(),
            value: if subagent.is_empty() { "未设置".into() } else { subagent },
            ok: ok_subagent,
        },
        FieldStatus {
            label: "旧残留".into(),
            value: if residual.is_empty() { "无".into() } else { residual.join("; ") },
            ok: ok_residual,
        },
    ])
}
