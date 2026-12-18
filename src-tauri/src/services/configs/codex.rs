use std::path::Path;

use serde_json::{json, Value};
use toml_edit::{value, DocumentMut, Item, Table};

use crate::error::AppError;
use crate::models::{ConfigFileStatus, FieldStatus};
use crate::services::api::mask_key;

/// Codex 顶层与模型/provider 选择相关的托管字段。
/// 写入时全部覆盖或清理，避免残留上一家服务商的模型名、旧 custom provider 或旧的 model_catalog_json。
pub const MANAGED_ROOT_KEYS: &[&str] = &[
    "model",
    "model_provider",
    "model_catalog_json",
    "model_context_window",
    "model_max_output_tokens",
    "model_reasoning_effort",
    "model_reasoning_summary",
    "model_verbosity",
    "model_supports_reasoning_summaries",
    "review_model",
    "profile",
    "openai_base_url",
    "chatgpt_base_url",
];

/// [model_providers.apexlink] 内只保留的托管字段，其余（旧 env_key / http_headers 等）写入时清理
pub const MANAGED_PROVIDER_KEYS: &[&str] = &["name", "base_url", "wire_api", "requires_openai_auth"];

fn ensure_table<'a>(
    parent: &'a mut Table,
    key: &str,
    ctx: &str,
) -> Result<&'a mut Table, AppError> {
    if !parent.contains_key(key) {
        parent.insert(key, Item::Table(Table::new()));
    }
    let item = parent.get_mut(key).unwrap();
    if item.as_table().is_none() {
        if let Some(inline) = item.as_inline_table() {
            let mut t = Table::new();
            for (k, v) in inline.iter() {
                t.insert(k, Item::Value(v.clone()));
            }
            *item = Item::Table(t);
        } else {
            return Err(AppError::config_parse(
                ctx,
                format!("{key} 不是 TOML 表，无法合并写入"),
            ));
        }
    }
    Ok(item.as_table_mut().unwrap())
}

/// 写值但保留原条目前后的注释与空白装饰，避免把用户的注释冲掉
fn insert_keep_decor(table: &mut Table, key: &str, new_item: Item) {
    if let Some(existing) = table.get_mut(key) {
        if let (Some(old_val), Item::Value(new_val)) = (existing.as_value(), new_item.clone()) {
            let mut new_val = new_val;
            new_val.decor_mut().clone_from(old_val.decor());
            *existing = Item::Value(new_val);
            return;
        }
    }
    table.insert(key, new_item);
}


/// 生成写入后的 config.toml：
/// - 覆盖 model / model_provider 为当前生效值
/// - 清理旧的 model_catalog_json、上下文推断、review_model、profile 等模型相关字段
/// - 写入/更新 [model_providers.apexlink]
/// - 清理 [model_providers.*] 中其它旧服务商条目，保证生效配置唯一清晰（原文件已备份，可还原）
/// - 保留注释与用户其它配置（mcp_servers 等）
pub fn render_config(
    path: &Path,
    existing: Option<&str>,
    model: &str,
    base_url: &str,
) -> Result<String, AppError> {
    let ctx = path.display().to_string();
    let mut doc: DocumentMut = match existing {
        Some(t) if !t.trim().is_empty() => t
            .parse()
            .map_err(|e| AppError::config_parse(&ctx, format!("TOML 解析失败：{e}")))?,
        _ => DocumentMut::new(),
    };

    // 清理托管字段：删除条目本身（避免旧字段残留）。
    // toml_edit 把紧贴字段上方的用户注释存放在该键的 Key::leaf_decor（前缀）里，
    // 直接 remove 会把注释一起删掉；这里先把托管字段的注释前缀收集起来，
    // 重新生成 model/model_provider 后再挂回去，保留用户的注释。
    let mut carried: String = String::new();
    for key in MANAGED_ROOT_KEYS {
        if let Some((k, _)) = doc.as_table().get_key_value(key) {
            if let Some(c) = k.leaf_decor().prefix().and_then(|p| p.as_str()) {
                carried.push_str(c);
            }
        }
        doc.as_table_mut().remove(key);
    }

    let root = doc.as_table_mut();
    insert_keep_decor(root, "model", value(model));
    insert_keep_decor(root, "model_provider", value("apexlink"));
    if !carried.is_empty() {
        // 把托管字段原有的注释前缀挂回 model 键上（toml_edit 渲染键装饰在值之前）
        if let Some((mut k, _)) = root.get_key_value_mut("model") {
            let cur = k
                .leaf_decor()
                .prefix()
                .and_then(|p| p.as_str())
                .unwrap_or_default()
                .to_string();
            k.leaf_decor_mut().set_prefix(format!("{carried}{cur}"));
        }
    }
    // 旧 [profiles.*] 一并清理：profile 键已删，残留表只会让人生疑（原文件已备份，可还原）
    root.remove("profiles");
    let providers = ensure_table(root, "model_providers", &ctx)?;
    // 清理旧服务商条目：只保留 apexlink，避免未生效旧条目继续留在配置中造成混淆
    let stale_providers: Vec<String> = providers
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| k != "apexlink")
        .collect();
    for name in stale_providers {
        providers.remove(&name);
    }
    let provider = ensure_table(providers, "apexlink", &ctx)?;
    let stale_provider_keys: Vec<String> = provider
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| !MANAGED_PROVIDER_KEYS.contains(&k.as_str()))
        .collect();
    for k in stale_provider_keys {
        provider.remove(&k);
    }
    insert_keep_decor(provider, "name", value(crate::brand::COMPANY_NAME));
    insert_keep_decor(provider, "base_url", value(base_url));
    insert_keep_decor(provider, "wire_api", value("responses"));
    insert_keep_decor(provider, "requires_openai_auth", value(true));

    Ok(doc.to_string())
}

pub fn render_auth(path: &Path, existing: Option<&str>, key: &str) -> Result<String, AppError> {
    let ctx = path.display().to_string();
    let mut root: Value = match existing {
        Some(t) if !t.trim().is_empty() => serde_json::from_str(t)
            .map_err(|e| AppError::config_parse(&ctx, format!("JSON 解析失败：{e}")))?,
        _ => json!({}),
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| AppError::config_parse(&ctx, "配置文件顶层不是 JSON 对象"))?;
    // 明确切到密钥模式：残留的 ChatGPT OAuth tokens 会让 Codex 忽略 OPENAI_API_KEY（原文件已备份）
    obj.insert("auth_mode".into(), json!("apikey"));
    obj.remove("tokens");
    obj.remove("last_refresh");
    obj.insert("OPENAI_API_KEY".into(), json!(key));
    serde_json::to_string_pretty(&root)
        .map(|mut s| {
            s.push('\n');
            s
        })
        .map_err(|e| AppError::new("config", format!("生成配置内容失败：{e}")))
}

fn list_provider_names(doc: &DocumentMut) -> Vec<String> {
    doc.get("model_providers")
        .and_then(|i| i.as_table())
        .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
        .unwrap_or_default()
}

pub fn status(
    config_path: &Path,
    auth_path: &Path,
    key_opt: Option<&str>,
    base_url: &str,
    expected_model: Option<&str>,
) -> ConfigFileStatus {
    let path_str = config_path.display().to_string();
    let expected_base = base_url.to_string();
    let mut fields = Vec::new();
    let mut parse_error: Option<String> = None;

    let config_text = match crate::services::fsutil::read_text_optional(config_path) {
        Ok(t) => t,
        Err(e) => {
            return ConfigFileStatus {
                tool: "codex".into(),
                path: path_str,
                exists: true,
                configured: false,
                drift: false,
                parse_error: Some(e.message),
                fields,
            }
        }
    };
    let auth_text = match crate::services::fsutil::read_text_optional(auth_path) {
        Ok(t) => t,
        Err(e) => {
            return ConfigFileStatus {
                tool: "codex".into(),
                path: path_str,
                exists: true,
                configured: false,
                drift: false,
                parse_error: Some(e.message),
                fields,
            }
        }
    };

    let exists = config_text.is_some() || auth_text.is_some();
    let mut base_ok = false;
    let mut provider_ok = false;
    let mut model_val = String::new();
    let mut provider_name = String::new();
    let mut base_val = String::new();
    let mut stale_fields: Vec<String> = Vec::new();
    let mut old_providers: Vec<String> = Vec::new();

    if let Some(t) = config_text {
        match t.parse::<DocumentMut>() {
            Ok(doc) => {
                model_val = doc
                    .get("model")
                    .and_then(|i| i.as_str())
                    .unwrap_or("")
                    .to_string();
                provider_name = doc
                    .get("model_provider")
                    .and_then(|i| i.as_str())
                    .unwrap_or("")
                    .to_string();
                provider_ok = provider_name == "apexlink";

                for k in MANAGED_ROOT_KEYS {
                    if *k == "model" || *k == "model_provider" {
                        continue;
                    }
                    if doc.get(*k).is_some() {
                        stale_fields.push((*k).to_string());
                    }
                }

                if doc.get("profiles").is_some() {
                    stale_fields.push("profiles".to_string());
                }
                if let Some(pt) = doc
                    .get("model_providers")
                    .and_then(|i| i.as_table())
                    .and_then(|t| t.get("apexlink"))
                    .and_then(|i| i.as_table())
                {
                    for (k, _) in pt.iter() {
                        if !MANAGED_PROVIDER_KEYS.contains(&k) {
                            stale_fields.push(format!("model_providers.apexlink.{k}"));
                        }
                    }
                }
                let all_providers = list_provider_names(&doc);
                old_providers = all_providers
                    .iter()
                    .filter(|n| n.as_str() != "apexlink")
                    .cloned()
                    .collect();

                let provider = doc
                    .get("model_providers")
                    .and_then(|i| i.as_table())
                    .and_then(|t| t.get("apexlink"))
                    .and_then(|i| i.as_table());
                base_val = provider
                    .and_then(|t| t.get("base_url"))
                    .and_then(|i| i.as_str())
                    .unwrap_or("")
                    .to_string();
                let wire = provider
                    .and_then(|t| t.get("wire_api"))
                    .and_then(|i| i.as_str())
                    .unwrap_or("");
                let requires_auth = provider
                    .and_then(|t| t.get("requires_openai_auth"))
                    .and_then(|i| i.as_bool())
                    .unwrap_or(false);

                base_ok = !expected_base.is_empty() && base_val == expected_base && wire == "responses" && requires_auth;
                let model_ok = !model_val.is_empty()
                    && expected_model.map(|m| m == model_val).unwrap_or(true);

                fields.push(FieldStatus {
                    label: "生效模型".into(),
                    value: if model_val.is_empty() {
                        "未设置".into()
                    } else {
                        model_val.clone()
                    },
                    ok: model_ok,
                });
                fields.push(FieldStatus {
                    label: "生效 provider".into(),
                    value: if provider_name.is_empty() {
                        "未设置".into()
                    } else {
                        provider_name.clone()
                    },
                    ok: provider_ok,
                });
                fields.push(FieldStatus {
                    label: "生效地址".into(),
                    value: if base_val.is_empty() {
                        "未设置".into()
                    } else {
                        base_val.clone()
                    },
                    ok: base_ok,
                });
                if !stale_fields.is_empty() {
                    fields.push(FieldStatus {
                        label: "旧模型字段残留".into(),
                        value: stale_fields.join(", "),
                        ok: false,
                    });
                }
                if !old_providers.is_empty() {
                    fields.push(FieldStatus {
                        label: "旧 provider 残留".into(),
                        value: old_providers.join(", "),
                        ok: false,
                    });
                }
            }
            Err(e) => {
                parse_error = Some(format!("TOML 解析失败：{e}"));
            }
        }
    }

    let mut auth_ok = false;
    let mut auth_display = "未设置".to_string();
    if let Some(t) = auth_text {
        match serde_json::from_str::<Value>(&t) {
            Ok(v) => {
                let token = v
                    .get("OPENAI_API_KEY")
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                if !token.is_empty() {
                    auth_display = mask_key(token);
                    auth_ok = match key_opt {
                        Some(k) => token == k,
                        None => token.starts_with("sk-"),
                    };
                }
                let auth_mode = v.get("auth_mode").and_then(|x| x.as_str()).unwrap_or("");
                if v.get("tokens").is_some() || (!auth_mode.is_empty() && auth_mode != "apikey") {
                    auth_ok = false;
                    auth_display = format!("{auth_display}（残留 OAuth 登录态）");
                }
            }
            Err(e) => {
                if parse_error.is_none() {
                    parse_error = Some(format!("auth.json 解析失败：{e}"));
                }
            }
        }
    }
    fields.push(FieldStatus {
        label: "密钥".into(),
        value: auth_display,
        ok: auth_ok,
    });

    let configured = parse_error.is_none()
        && base_ok
        && provider_ok
        && auth_ok
        && !model_val.is_empty()
        && expected_model.map(|m| m == model_val).unwrap_or(true)
        && stale_fields.is_empty()
        && old_providers.is_empty();
    ConfigFileStatus {
        tool: "codex".into(),
        path: path_str,
        exists,
        configured,
        drift: false,
        parse_error,
        fields,
    }
}

/// 写入后自检：返回「实际生效」的地址、模型、provider
pub fn verify_effective(
    config_path: &Path,
    auth_path: &Path,
    expected_base: &str,
    expected_key: &str,
    expected_model: &str,
) -> Result<Vec<FieldStatus>, AppError> {
    let path_str = config_path.display().to_string();
    let text = crate::services::fsutil::read_text_optional(config_path)?
        .ok_or_else(|| AppError::new("verify_failed", format!("写入后找不到配置文件：{path_str}")))?;
    let doc: DocumentMut = text
        .parse()
        .map_err(|e| AppError::config_parse(&path_str, format!("写入后 TOML 解析失败：{e}")))?;
    let model = doc.get("model").and_then(|i| i.as_str()).unwrap_or("").to_string();
    let provider = doc
        .get("model_provider")
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let base = doc
        .get("model_providers")
        .and_then(|i| i.as_table())
        .and_then(|t| t.get("apexlink"))
        .and_then(|i| i.as_table())
        .and_then(|t| t.get("base_url"))
        .and_then(|i| i.as_str())
        .unwrap_or("")
        .to_string();
    let ok_base = !expected_base.is_empty() && base == expected_base;
    let ok_model = model == expected_model;
    let ok_provider = provider == "apexlink";
    let mut others: Vec<String> = list_provider_names(&doc)
        .into_iter()
        .filter(|n| n != "apexlink")
        .collect();
    for k in MANAGED_ROOT_KEYS {
        if *k != "model" && *k != "model_provider" && doc.get(*k).is_some() {
            others.push((*k).to_string());
        }
    }
    if doc.get("profiles").is_some() {
        others.push("profiles".to_string());
    }
    // auth.json 读盘校验：密钥必须与本次写入一致且为 apikey 模式、无 OAuth 残留
    let auth_text = crate::services::fsutil::read_text_optional(auth_path)?
        .ok_or_else(|| AppError::new("verify_failed", format!("写入后找不到密钥文件：{}", auth_path.display())))?;
    let auth_v: Value = serde_json::from_str(&auth_text)
        .map_err(|e| AppError::config_parse(&auth_path.display().to_string(), format!("写入后 auth.json 解析失败：{e}")))?;
    let token = auth_v.get("OPENAI_API_KEY").and_then(|x| x.as_str()).unwrap_or("");
    let ok_key = !expected_key.is_empty()
        && token == expected_key
        && auth_v.get("auth_mode").and_then(|x| x.as_str()) == Some("apikey")
        && auth_v.get("tokens").is_none();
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
            label: "生效 provider".into(),
            value: if provider.is_empty() { "未设置".into() } else { provider },
            ok: ok_provider,
        },
        FieldStatus {
            label: "密钥".into(),
            value: if token.is_empty() { "未设置".into() } else { mask_key(token) },
            ok: ok_key,
        },
        FieldStatus {
            label: "旧 provider / 字段残留".into(),
            value: if others.is_empty() { "无".into() } else { others.join(", ") },
            ok: others.is_empty(),
        },
    ])
}
