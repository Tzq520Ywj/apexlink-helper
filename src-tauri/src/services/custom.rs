use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::AppError;
use crate::models::{ConnectionTestResult, LineProbe, TestAttempt};
use crate::services::api::models_from_json;
use crate::services::http;

/// 规范化用户填写的 Base URL：只接受 http/https、不带查询参数与片段，去掉末尾斜杠。
pub fn normalize_base_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::new("invalid_input", "请填写接口地址（Base URL）。"));
    }
    let mut url = reqwest::Url::parse(trimmed).map_err(|_| {
        AppError::new(
            "invalid_input",
            "接口地址格式不正确，请填写完整 URL，例如 https://api.example.com/v1。",
        )
    })?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(AppError::new(
            "invalid_input",
            "接口地址只支持 http:// 或 https://。",
        ));
    }
    if url.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err(AppError::new("invalid_input", "接口地址缺少域名或主机名。"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(AppError::new(
            "invalid_input",
            "接口地址不能包含 ? 查询参数或 # 片段。",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::new(
            "invalid_input",
            "接口地址中不要填写账号密码，请把密钥填在密钥栏。",
        ));
    }
    let path = url.path().trim_end_matches('/').to_string();
    url.set_path(&path);
    let mut out = url.to_string();
    while out.ends_with('/') {
        out.pop();
    }
    Ok(out)
}

pub fn has_v1_suffix(base: &str) -> bool {
    base.trim_end_matches('/')
        .to_ascii_lowercase()
        .ends_with("/v1")
}

/// OpenAI 兼容的模型列表地址：Base URL 给根域名时自动补 /v1/models。
pub fn models_url(base: &str) -> String {
    let b = base.trim_end_matches('/');
    if has_v1_suffix(b) {
        format!("{b}/models")
    } else {
        format!("{b}/v1/models")
    }
}

/// 写入 Codex 的 base_url：OpenAI 兼容接口统一到 .../v1。
pub fn openai_base_url(base: &str) -> String {
    let b = base.trim_end_matches('/');
    if has_v1_suffix(b) {
        b.to_string()
    } else {
        format!("{b}/v1")
    }
}

/// 写入 Claude Code 的 ANTHROPIC_BASE_URL：SDK 自己会拼 /v1/messages，因此去掉末尾 /v1。
pub fn anthropic_base_url(base: &str) -> String {
    let b = base.trim_end_matches('/');
    if has_v1_suffix(b) {
        b[..b.len() - 3].trim_end_matches('/').to_string()
    } else {
        b.to_string()
    }
}

fn extract_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(m) = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .or_else(|| v.get("message").and_then(|m| m.as_str()))
        {
            return m.trim().to_string();
        }
    }
    String::new()
}

fn custom_http_error(status: u16, body: &str) -> AppError {
    let msg = extract_message(body);
    let detail = if msg.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}：{msg}")
    };
    match status {
        401 | 403 => AppError::new(
            "invalid_key",
            "自定义接口鉴权失败：密钥无效或无权限。请检查密钥是否填写正确、是否需要 Bearer 认证。",
        )
        .with_detail(detail),
        404 => AppError::new(
            "model_not_allowed",
            "自定义接口返回 404：请检查 Base URL 是否正确（OpenAI 兼容接口通常以 /v1 结尾）。",
        )
        .with_detail(detail),
        429 => AppError::new("rate_limited", "自定义接口限流（HTTP 429），请稍后重试。")
            .with_detail(detail),
        s if s >= 500 => AppError::new(
            "server_error",
            "自定义接口暂时不可用（5xx），请稍后重试。",
        )
        .with_detail(detail),
        _ => AppError::new("api", format!("自定义接口请求失败（HTTP {status}）。"))
            .with_detail(detail),
    }
}

/// 调用自定义接口的 GET /v1/models（或 /models），返回模型 id 列表。
pub async fn fetch_models(base_url: &str, key: &str) -> Result<Vec<String>, AppError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::new("invalid_key", "请填写接口密钥。"));
    }
    let url = models_url(base_url);
    let req = http::client()
        .request(reqwest::Method::GET, &url)
        .header("Accept", "application/json")
        .header("Accept-Language", "zh-CN")
        .bearer_auth(key)
        .timeout(Duration::from_secs(20));
    let resp = req
        .send()
        .await
        .map_err(|e| http::map_reqwest_error(&e))?;
    let status = resp.status().as_u16();
    let body = resp
        .text()
        .await
        .map_err(|e| http::map_reqwest_error(&e))?;
    if status != 200 {
        return Err(custom_http_error(status, &body));
    }
    let json: Value = serde_json::from_str(&body).map_err(|_| {
        AppError::new(
            "bad_response",
            "自定义接口返回了无法识别的内容（不是 JSON），请检查 Base URL 是否正确。",
        )
        .with_detail(http::truncate(&body))
    })?;
    let models = models_from_json(&json);
    if models.is_empty() {
        return Err(AppError::new(
            "empty_models",
            "接口连通但未返回任何模型。请确认 Base URL 指向 OpenAI 兼容的 /v1 接口。",
        )
        .with_detail(http::truncate(&body)));
    }
    Ok(models)
}

/// 对自定义接口 /v1/models 连测 3 次（不产生计费请求）。
pub async fn run_test(base_url: &str, key: &str) -> (ConnectionTestResult, Option<Vec<String>>) {
    let mut attempts = Vec::new();
    let mut model_count = 0usize;
    let mut last_models: Option<Vec<String>> = None;
    let mut last_error: Option<String> = None;
    let url = models_url(base_url);

    for _ in 0..3 {
        let started = Instant::now();
        let req = http::client()
            .request(reqwest::Method::GET, &url)
            .header("Accept", "application/json")
            .bearer_auth(key.trim())
            .timeout(Duration::from_secs(15));
        match req.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let ttfb_ms = started.elapsed().as_millis() as u64;
                match resp.text().await {
                    Ok(body) => {
                        let total_ms = started.elapsed().as_millis() as u64;
                        if status == 200 {
                            if let Ok(v) = serde_json::from_str::<Value>(&body) {
                                let ms = models_from_json(&v);
                                if !ms.is_empty() {
                                    model_count = ms.len();
                                    last_models = Some(ms);
                                }
                            }
                            attempts.push(TestAttempt {
                                ok: true,
                                status: Some(status),
                                ttfb_ms,
                                total_ms,
                                error: None,
                            });
                        } else {
                            let err = custom_http_error(status, &body);
                            last_error = Some(err.message.clone());
                            attempts.push(TestAttempt {
                                ok: false,
                                status: Some(status),
                                ttfb_ms,
                                total_ms,
                                error: Some(err.message),
                            });
                        }
                    }
                    Err(e) => {
                        let err = http::map_reqwest_error(&e);
                        let total_ms = started.elapsed().as_millis() as u64;
                        last_error = Some(err.message.clone());
                        attempts.push(TestAttempt {
                            ok: false,
                            status: Some(status),
                            ttfb_ms,
                            total_ms,
                            error: Some(err.message),
                        });
                    }
                }
            }
            Err(e) => {
                let elapsed = started.elapsed().as_millis() as u64;
                let err = http::map_reqwest_error(&e);
                last_error = Some(err.message.clone());
                attempts.push(TestAttempt {
                    ok: false,
                    status: None,
                    ttfb_ms: elapsed,
                    total_ms: elapsed,
                    error: Some(err.message),
                });
            }
        }
    }

    let ok_count = attempts.iter().filter(|a| a.ok).count();
    let ok = ok_count > 0;
    let message = if ok_count == attempts.len() {
        format!("自定义接口连接正常，已获取 {model_count} 个可用模型。")
    } else if ok_count > 0 {
        format!(
            "自定义接口可连通（{ok_count}/{} 次成功），已获取 {model_count} 个可用模型；偶发失败请查看下方详情。",
            attempts.len()
        )
    } else {
        last_error.unwrap_or_else(|| "自定义接口连接失败，请检查 Base URL、密钥与网络。".to_string())
    };

    (
        ConnectionTestResult {
            ok,
            model_count,
            attempts,
            message,
        },
        last_models,
    )
}

/// 探测一条线路的 /v1/models：200 视为可用，返回真实延迟；其它状态/错误都如实记录。
pub async fn probe_custom(base_url: &str, key: &str) -> LineProbe {
    let url = models_url(base_url);
    let started = Instant::now();
    let req = http::client()
        .request(reqwest::Method::GET, &url)
        .header("Accept", "application/json")
        .bearer_auth(key.trim())
        .timeout(Duration::from_secs(8));
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let latency = started.elapsed().as_millis() as u64;
            let ok = status == 200;
            let error = if ok {
                None
            } else {
                Some(format!("HTTP {status}"))
            };
            LineProbe {
                url: base_url.to_string(),
                ok,
                status: Some(status),
                latency_ms: Some(latency),
                error,
            }
        }
        Err(e) => {
            let err = http::map_reqwest_error(&e);
            LineProbe {
                url: base_url.to_string(),
                ok: false,
                status: None,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                error: Some(err.message),
            }
        }
    }
}
