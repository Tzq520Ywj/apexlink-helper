use std::time::Instant;

use serde_json::{json, Value};

use crate::error::AppError;
use crate::models::{AccountInfo, AccountOverview, GroupInfo, KeyValidation, LoginCaptchaConfig, ModelCatalog, ModelCatalogGroup};
use crate::services::http::{self, gateway_error, parse_console};

#[derive(Debug, Clone)]
pub struct ApiKeyDto {
    pub id: i64,
    pub name: String,
    pub key: String,
    pub group_id: Option<i64>,
    pub status: Option<String>,
}

#[derive(Debug, Clone)]
pub enum LoginOutcome {
    Success {
        access_token: String,
        refresh_token: String,
        user: AccountInfo,
    },
    TwoFa {
        temp_token: String,
        email_masked: String,
    },
}

pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 10 {
        return "••••••••".to_string();
    }
    let head: String = chars.iter().take(5).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}••••{tail}")
}

pub fn models_from_json(v: &Value) -> Vec<String> {
    let arr = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.as_array());
    let mut out = Vec::new();
    if let Some(items) = arr {
        for item in items {
            let id = item
                .as_str()
                .map(|s| s.to_string())
                .or_else(|| item.get("id").and_then(|i| i.as_str()).map(|s| s.to_string()));
            if let Some(id) = id {
                if !id.is_empty() && !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    out
}

fn group_from_json(v: &Value) -> GroupInfo {
    GroupInfo {
        id: v.get("id").and_then(|i| i.as_i64()),
        name: v
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string(),
        description: v
            .get("description")
            .and_then(|d| d.as_str())
            .map(|s| s.to_string()),
        platform: v
            .get("platform")
            .and_then(|p| p.as_str())
            .map(|s| s.to_string()),
        rate_multiplier: v.get("rate_multiplier").and_then(|r| r.as_f64()),
    }
}

fn parse_api_key(v: &Value) -> Option<ApiKeyDto> {
    let id = v.get("id")?.as_i64()?;
    let key = v.get("key")?.as_str()?.to_string();
    Some(ApiKeyDto {
        id,
        name: v
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string(),
        key,
        group_id: v.get("group_id").and_then(|g| g.as_i64()),
        status: v
            .get("status")
            .and_then(|s| s.as_str())
            .map(|s| s.to_string()),
    })
}

fn console_request(
    method: reqwest::Method,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> reqwest::RequestBuilder {
    let url = format!("{}{}", http::console_base(), path);
    http::signed_request(method, &url, token, body)
}

/// GET https://ai.jishuakeji.top/v1/models（Bearer sk）
pub async fn fetch_models(key: &str) -> Result<Vec<String>, AppError> {
    let raw = http::send_api(|base| {
        http::signed_request(
            reqwest::Method::GET,
            &format!("{base}/v1/models"),
            Some(key),
            None,
        )
    })
    .await?;
    if raw.status != 200 {
        return Err(gateway_error(raw.status, &raw.body));
    }
    let json: Value = serde_json::from_str(&raw.body).map_err(|_| {
        AppError::new(
            "bad_response",
            "接口返回了无法识别的内容（不是 JSON）。可能是网络劫持或站点维护，请稍后重试。",
        )
        .with_detail(http::truncate(&raw.body))
    })?;
    let models = models_from_json(&json);
    if models.is_empty() {
        return Err(AppError::new(
            "empty_models",
            "密钥验证通过，但当前分组没有返回任何可用模型。请到控制台确认密钥所属分组是否已配置模型。",
        ));
    }
    Ok(models)
}

/// GET /v1/sub2api/billing?include=group —— 仅用于粘贴密钥模式显示当前分组名，不取余额
pub async fn fetch_current_group(key: &str) -> Option<GroupInfo> {
    let raw = http::send_api(|base| {
        http::signed_request(
            reqwest::Method::GET,
            &format!("{base}/v1/sub2api/billing?include=group"),
            Some(key),
            None,
        )
    })
    .await
    .ok()?;
    if raw.status != 200 {
        return None;
    }
    let v: Value = serde_json::from_str(&raw.body).ok()?;
    let name = v
        .get("group_name")
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    if name.is_empty() {
        return None;
    }
    Some(GroupInfo {
        id: None,
        name,
        description: v
            .get("group_description")
            .and_then(|d| d.as_str())
            .map(|s| s.to_string()),
        platform: None,
        rate_multiplier: v.get("group_rate_multiplier").and_then(|r| r.as_f64()),
    })
}

/// 验证密钥：返回可用模型 + 所属分组 + 耗时；无效时返回带 kind 的人话错误
pub async fn validate_key(key: &str) -> Result<KeyValidation, AppError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::new(
            "invalid_key",
            "请先填写密钥（通常以 sk- 开头）。",
        ));
    }
    let started = Instant::now();
    let models = fetch_models(key).await?;
    let group = fetch_current_group(key).await;
    let latency_ms = started.elapsed().as_millis() as u64;
    Ok(KeyValidation {
        valid: true,
        models,
        group,
        latency_ms,
        message: "密钥有效".to_string(),
    })
}

/// 从站点公开设置解析人机验证配置（不硬编码 site key，也不绕过站点校验）。
pub fn parse_captcha_config(json: &Value) -> LoginCaptchaConfig {
    let data = json.get("data").unwrap_or(json);
    let flag = |name: &str| data.get(name).and_then(|v| v.as_bool()).unwrap_or(false);
    let turnstile = flag("turnstile_enabled");
    let tencent = flag("tencent_captcha_enabled");
    let aliyun = flag("aliyun_captcha_enabled");
    if turnstile {
        let site_key = data
            .get("turnstile_site_key")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if site_key.is_empty() {
            return LoginCaptchaConfig {
                enabled: true,
                provider: "unsupported".to_string(),
                site_key: None,
                message: Some(
                    "站点已开启人机验证，但公开设置未返回站点密钥。请稍后重试，或改用「粘贴密钥」接入。"
                        .to_string(),
                ),
            };
        }
        return LoginCaptchaConfig {
            enabled: true,
            provider: "turnstile".to_string(),
            site_key: Some(site_key),
            message: None,
        };
    }
    if tencent || aliyun {
        return LoginCaptchaConfig {
            enabled: true,
            provider: "unsupported".to_string(),
            site_key: None,
            message: Some(
                "站点当前启用了腾讯/阿里云人机验证，本版本暂不支持账号登录。请改用「粘贴密钥」接入，或到控制台完成登录。"
                    .to_string(),
            ),
        };
    }
    LoginCaptchaConfig {
        enabled: false,
        provider: "none".to_string(),
        site_key: None,
        message: None,
    }
}

/// GET /api/v1/settings/public -> 读取站点人机验证开关与 Turnstile site key
pub async fn login_captcha_config() -> Result<LoginCaptchaConfig, AppError> {
    let path = "/api/v1/settings/public";
    let raw = http::send(console_request(reqwest::Method::GET, path, None, None))
        .await
        .map_err(|e| AppError::new("captcha_config", "无法读取站点人机验证配置，请检查网络后重试。").with_detail(e.detail.unwrap_or(e.message)))?;
    if raw.status != 200 {
        return Err(AppError::new(
            "captcha_config",
            "无法读取站点人机验证配置，请检查网络后重试。",
        )
        .with_detail(format!("HTTP {}", raw.status)));
    }
    let json: Value = serde_json::from_str(&raw.body).map_err(|_| {
        AppError::new(
            "captcha_config",
            "站点返回了无法识别的人机验证配置，请稍后重试。",
        )
        .with_detail(http::truncate(&raw.body))
    })?;
    Ok(parse_captcha_config(&json))
}

/// 站点不同接口对注册时间的字段名不统一，按常见命名依次取值
fn pick_created_at(v: &Value) -> Option<String> {
    for k in [
        "created_at",
        "createdAt",
        "register_time",
        "registered_at",
        "created",
        "join_time",
    ] {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            let s = s.trim();
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn parse_login_data(data: &Value) -> Result<LoginOutcome, AppError> {
    if data
        .get("requires_2fa")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Ok(LoginOutcome::TwoFa {
            temp_token: data
                .get("temp_token")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            email_masked: data
                .get("user_email_masked")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    let access_token = data
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let refresh_token = data
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if access_token.is_empty() {
        return Err(AppError::new(
            "bad_response",
            "登录成功但站点没有返回登录令牌，请稍后重试或改用密钥粘贴。",
        ));
    }
    let user = data.get("user").cloned().unwrap_or(Value::Null);
    let account = AccountInfo {
        email: user
            .get("email")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        username: user
            .get("username")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        user_id: user.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
        created_at: pick_created_at(&user),
    };
    Ok(LoginOutcome::Success {
        access_token,
        refresh_token,
        user: account,
    })
}

/// POST /api/v1/auth/login
/// turnstile_token 来自登录页嵌入的 Turnstile 组件；站点开启验证时由服务端校验。
pub async fn login(
    email: &str,
    password: &str,
    turnstile_token: Option<&str>,
) -> Result<LoginOutcome, AppError> {
    let token = turnstile_token.unwrap_or("").trim();
    let mut body = json!({ "email": email.trim(), "password": password });
    if !token.is_empty() {
        body["turnstile_token"] = json!(token);
    }
    let raw = http::send(console_request(
        reqwest::Method::POST,
        "/api/v1/auth/login",
        None,
        Some(&body),
    ))
    .await?;
    drop(body);
    let data = parse_console(raw.status, &raw.body, "login")?;
    parse_login_data(&data)
}

/// POST /api/v1/auth/login/2fa
pub async fn login_2fa(temp_token: &str, totp_code: &str) -> Result<LoginOutcome, AppError> {
    let body = json!({
        "temp_token": temp_token,
        "totp_code": totp_code.trim()
    });
    let raw = http::send(console_request(
        reqwest::Method::POST,
        "/api/v1/auth/login/2fa",
        None,
        Some(&body),
    ))
    .await?;
    drop(body);
    let data = parse_console(raw.status, &raw.body, "login")?;
    parse_login_data(&data)
}

/// POST /api/v1/auth/refresh
pub async fn refresh_tokens(refresh_token: &str) -> Result<(String, String), AppError> {
    let body = json!({ "refresh_token": refresh_token });
    let raw = http::send(console_request(
        reqwest::Method::POST,
        "/api/v1/auth/refresh",
        None,
        Some(&body),
    ))
    .await?;
    drop(body);
    let data = parse_console(raw.status, &raw.body, "session")?;
    let access = data
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let refresh = data
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .unwrap_or(refresh_token)
        .to_string();
    if access.is_empty() {
        return Err(AppError::new(
            "session_expired",
            "登录状态已失效，请重新登录。",
        ));
    }
    Ok((access, refresh))
}

/// GET /api/v1/groups/available
pub async fn available_groups(token: &str) -> Result<Vec<GroupInfo>, AppError> {
    let raw = http::send(console_request(
        reqwest::Method::GET,
        "/api/v1/groups/available",
        Some(token),
        None,
    ))
    .await?;
    let data = parse_console(raw.status, &raw.body, "groups")?;
    let arr = data.as_array().cloned().unwrap_or_default();
    Ok(arr.iter().map(group_from_json).collect())
}

/// GET /api/v1/keys?page=1&page_size=100
pub async fn list_keys(token: &str) -> Result<Vec<ApiKeyDto>, AppError> {
    let raw = http::send(console_request(
        reqwest::Method::GET,
        "/api/v1/keys?page=1&page_size=100",
        Some(token),
        None,
    ))
    .await?;
    let data = parse_console(raw.status, &raw.body, "keys")?;
    let items = data
        .get("items")
        .and_then(|i| i.as_array())
        .cloned()
        .or_else(|| data.as_array().cloned())
        .unwrap_or_default();
    Ok(items.iter().filter_map(parse_api_key).collect())
}

/// POST /api/v1/keys
pub async fn create_key(
    token: &str,
    name: &str,
    group_id: Option<i64>,
) -> Result<ApiKeyDto, AppError> {
    let body = json!({ "name": name, "group_id": group_id });
    let raw = http::send(console_request(
        reqwest::Method::POST,
        "/api/v1/keys",
        Some(token),
        Some(&body),
    ))
    .await?;
    let data = parse_console(raw.status, &raw.body, "keys")?;
    parse_api_key(&data).ok_or_else(|| {
        AppError::new(
            "bad_response",
            "密钥创建成功但返回格式异常，请到控制台确认后重试。",
        )
    })
}

/// PUT /api/v1/keys/{id} 切换分组
pub async fn update_key_group(
    token: &str,
    key_id: i64,
    group_id: i64,
) -> Result<ApiKeyDto, AppError> {
    let path = format!("/api/v1/keys/{key_id}");
    let body = json!({ "group_id": group_id });
    let raw = http::send(console_request(
        reqwest::Method::PUT,
        &path,
        Some(token),
        Some(&body),
    ))
    .await?;
    let data = parse_console(raw.status, &raw.body, "keys")?;
    parse_api_key(&data).ok_or_else(|| {
        AppError::new(
            "bad_response",
            "切换分组成功但返回格式异常，请到控制台确认后重试。",
        )
    })
}

/// 默认模型选择：Codex 组按既有优先级，Claude 组取首个 claude-*，其余取首个
pub fn pick_default_model(models: &[String], platform: Option<&str>) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let is_claude = platform
        .map(|p| p.to_lowercase().contains("anthropic") || p.to_lowercase().contains("claude"))
        .unwrap_or(false)
        || models
            .iter()
            .all(|m| m.to_lowercase().contains("claude"));
    if is_claude {
        if let Some(m) = models.iter().find(|m| {
            let l = m.to_lowercase();
            l.contains("sonnet") && !l.contains("haiku")
        }) {
            return Some(m.clone());
        }
        if let Some(m) = models.iter().find(|m| m.to_lowercase().contains("claude")) {
            return Some(m.clone());
        }
        return Some(models[0].clone());
    }
    for preferred in ["gpt-5.6-sol", "gpt-6-sol", "gpt-5.5", "gpt-6-astra"] {
        if let Some(m) = models.iter().find(|m| m.as_str() == preferred) {
            return Some(m.clone());
        }
    }
    if let Some(m) = models.iter().find(|m| m.starts_with("gpt-")) {
        return Some(m.clone());
    }
    Some(models[0].clone())
}

/// 给 Claude Code 挑一个小模型（用于 ANTHROPIC_SMALL_FAST_MODEL），没有就退回主模型
pub fn pick_small_model(models: &[String], main_model: &str) -> String {
    for key in ["haiku", "small", "flash", "mini"] {
        if let Some(m) = models
            .iter()
            .find(|m| m.to_lowercase().contains(key) && m.as_str() != main_model)
        {
            return m.clone();
        }
    }
    main_model.to_string()
}


/// GET /api/v1/user/profile + GET /api/v1/usage/dashboard/stats（账号登录模式）
pub async fn fetch_account_overview(token: &str) -> Result<AccountOverview, AppError> {
    let raw = http::send(console_request(
        reqwest::Method::GET,
        "/api/v1/user/profile",
        Some(token),
        None,
    ))
    .await?;
    let profile = parse_console(raw.status, &raw.body, "profile")?;
    if profile.is_null() {
        return Err(AppError::new("bad_response", "站点没有返回账户资料。"));
    }
    let balance = profile.get("balance").and_then(|v| v.as_f64());
    let email = profile
        .get("email")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let username = profile
        .get("username")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let user_id = profile.get("id").and_then(|v| v.as_i64());
    let created_at = pick_created_at(&profile);
    let raw2 = http::send(console_request(
        reqwest::Method::GET,
        "/api/v1/usage/dashboard/stats",
        Some(token),
        None,
    ))
    .await?;
    let stats = parse_console(raw2.status, &raw2.body, "usage")?;
    let f = |k: &str| stats.get(k).and_then(|v| v.as_f64());
    let i = |k: &str| stats.get(k).and_then(|v| v.as_i64());
    Ok(AccountOverview {
        status: "ok".to_string(),
        balance_usd: balance,
        today_cost_usd: f("today_actual_cost"),
        total_cost_usd: f("total_actual_cost"),
        today_requests: i("today_requests"),
        total_requests: i("total_requests"),
        today_tokens: i("today_tokens"),
        total_tokens: i("total_tokens"),
        email,
        username,
        user_id,
        created_at,
        note: String::new(),
    })
}

/// 站点模型目录：GET /api/v1/apexlink/catalog（可选 JWT，用于包含登录用户可见分组）
pub async fn fetch_model_catalog(token: Option<&str>) -> Result<ModelCatalog, AppError> {
    let raw = http::send(console_request(
        reqwest::Method::GET,
        "/api/v1/apexlink/catalog",
        token,
        None,
    ))
    .await?;
    if raw.status != 200 {
        return Err(AppError::new(
            "catalog_unavailable",
            "站点暂未提供模型目录数据。",
        )
        .with_detail(format!("HTTP {}", raw.status)));
    }
    let json: Value = serde_json::from_str(&raw.body).map_err(|_| {
        AppError::new("catalog_unavailable", "站点模型目录返回格式异常。")
            .with_detail(http::truncate(&raw.body))
    })?;
    let data = json.get("data").cloned().unwrap_or(Value::Null);
    let groups: Vec<ModelCatalogGroup> = data
        .get("groups")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    if groups.is_empty() {
        return Err(AppError::new(
            "catalog_unavailable",
            "站点模型目录为空或尚未启用。",
        ));
    }
    Ok(ModelCatalog {
        source: data
            .get("source")
            .and_then(|v| v.as_str())
            .unwrap_or("official")
            .to_string(),
        groups,
    })
}


/// GET {api}/v1/sub2api/account —— 粘贴官方密钥模式读取该密钥所属用户的余额与用量
pub async fn fetch_key_account_overview(key: &str) -> Result<AccountOverview, AppError> {
    let raw = http::send_api(|base| {
        http::signed_request(
            reqwest::Method::GET,
            &format!("{base}/v1/sub2api/account"),
            Some(key),
            None,
        )
    })
    .await?;
    if raw.status == 404 {
        return Err(AppError::new(
            "endpoint_unavailable",
            "站点暂未提供密钥级余额接口。",
        ));
    }
    if raw.status != 200 {
        return Err(gateway_error(raw.status, &raw.body));
    }
    let v: Value = serde_json::from_str(&raw.body).map_err(|_| {
        AppError::new("bad_response", "站点返回了无法识别的余额数据。")
            .with_detail(http::truncate(&raw.body))
    })?;
    let f = |k: &str| v.get(k).and_then(|x| x.as_f64());
    let i = |k: &str| v.get(k).and_then(|x| x.as_i64());
    Ok(AccountOverview {
        status: "ok".to_string(),
        balance_usd: f("balance"),
        today_cost_usd: f("today_actual_cost"),
        total_cost_usd: f("total_actual_cost"),
        today_requests: i("today_requests"),
        total_requests: i("total_requests"),
        today_tokens: i("today_tokens"),
        total_tokens: i("total_tokens"),
        email: None,
        username: None,
        user_id: None,
        created_at: None,
        note: String::new(),
    })
}

/// 申请一次性短时效免登票据：POST /api/v1/auth/console-ticket（需要登录态 access token）。
/// 若站点未实现该接口（404/405/501 或返回非 JSON），返回 kind = ticket_unsupported，供前端如实说明。
pub async fn create_console_ticket(access_token: &str) -> Result<String, AppError> {
    let raw = http::send(console_request(
        reqwest::Method::POST,
        "/api/v1/auth/console-ticket",
        Some(access_token),
        Some(&json!({})),
    ))
    .await?;
    if raw.status == 404 || raw.status == 405 || raw.status == 501 {
        return Err(AppError::new(
            "ticket_unsupported",
            "站点暂未开放一次性免登票据接口。",
        ));
    }
    let data = parse_console(raw.status, &raw.body, "ticket")?;
    let ticket = data
        .get("ticket")
        .or_else(|| data.get("token"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if ticket.is_empty() {
        return Err(AppError::new(
            "ticket_unsupported",
            "站点返回的票据为空。",
        ));
    }
    Ok(ticket)
}
