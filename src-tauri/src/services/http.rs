use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use zeroize::Zeroizing;

use crate::error::AppError;
use crate::services::{pinning, remote_config, security};

/// 固定 UA：站点会话绑定按 IP + UA 计算指纹，全软件所有请求必须一致。
/// 刻意不带版本号——软件升级后 UA 不变，会话指纹不会失效。
pub fn user_agent() -> String {
    "ApexLinkHelper (Windows)".to_string()
}

/// 控制台域名。调试/测试构建可用环境变量覆盖；其次远程签名配置；默认混淆常量。
pub fn console_base() -> String {
    #[cfg(debug_assertions)]
    {
        if let Ok(v) = std::env::var("APEXLINK_HELPER_CONSOLE_BASE") {
            let v = v.trim().trim_end_matches('/').to_string();
            if !v.is_empty() {
                return v;
            }
        }
    }
    if let Some(v) = remote_config::endpoint_console() {
        return v;
    }
    format!("https://{}", security::console_host())
}

fn prod_api_base() -> String {
    format!("https://{}", security::gateway_host())
}

fn fallback_api_base() -> String {
    if let Some(v) = remote_config::endpoint_fallback() {
        return v;
    }
    format!("https://{}", security::gateway_fallback_host())
}

/// 接口域名。调试/测试构建允许覆盖。
pub fn api_base() -> String {
    #[cfg(debug_assertions)]
    {
        if let Ok(v) = std::env::var("APEXLINK_HELPER_API_BASE") {
            let v = v.trim().trim_end_matches('/').to_string();
            if !v.is_empty() {
                return v;
            }
        }
    }
    if let Some(v) = remote_config::endpoint_api() {
        return v;
    }
    prod_api_base()
}

/// 线路状态：记录当前生效的接口线路，供故障自动切换
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Primary,
    Fallback,
}

static ACTIVE_LINE: Mutex<Line> = Mutex::new(Line::Primary);

pub fn active_line() -> Line {
    ACTIVE_LINE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn set_active_line(line: Line) {
    *ACTIVE_LINE.lock().unwrap_or_else(|e| e.into_inner()) = line;
}

pub fn api_base_for(line: &Line) -> String {
    match line {
        Line::Primary => api_base(),
        Line::Fallback => fallback_api_base(),
    }
}

// ===== HTTP 客户端（含可选的证书 SPKI 锁定） =====

static CLIENT_HOLDER: OnceLock<Mutex<reqwest::Client>> = OnceLock::new();
static PINNING_ACTIVE: AtomicBool = AtomicBool::new(false);
static PINNING_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn base_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(8))
        .build()
        .expect("build http client")
}

fn client_cell() -> &'static Mutex<reqwest::Client> {
    CLIENT_HOLDER.get_or_init(|| Mutex::new(base_client()))
}

pub fn client() -> reqwest::Client {
    client_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// 预留的证书锁定开关：远程签名配置或环境变量提供 SPKI 指纹时生效
pub fn configure_pinning(pins: &[(String, String)], enabled: bool) {
    if !enabled || pins.is_empty() {
        return;
    }
    match pinning::build_pinned_client(pins, &user_agent(), 25) {
        Ok(c) => {
            *client_cell().lock().unwrap_or_else(|e| e.into_inner()) = c;
            PINNING_ACTIVE.store(true, Ordering::Relaxed);
        }
        Err(e) => {
            *PINNING_ERROR
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(e);
        }
    }
}

pub fn pinning_active() -> bool {
    PINNING_ACTIVE.load(Ordering::Relaxed)
}

pub fn pinning_error() -> Option<String> {
    PINNING_ERROR
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

// ===== 请求签名 =====

fn path_and_query(url: &str) -> Zeroizing<String> {
    match reqwest::Url::parse(url) {
        Ok(u) => {
            let mut s = u.path().to_string();
            if let Some(q) = u.query() {
                s.push('?');
                s.push_str(q);
            }
            Zeroizing::new(s)
        }
        Err(_) => Zeroizing::new(url.to_string()),
    }
}

/// 统一的带签名请求构造：时间戳+随机数+HMAC-SHA256 头，所有对外请求都走这里
pub fn signed_request(
    method: reqwest::Method,
    url: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> reqwest::RequestBuilder {
    let body_bytes: Zeroizing<Vec<u8>> = match body {
        Some(v) => Zeroizing::new(serde_json::to_vec(v).unwrap_or_default()),
        None => Zeroizing::new(Vec::new()),
    };
    let pq = path_and_query(url);
    let mut req = client()
        .request(method.clone(), url)
        .header("Accept", "application/json")
        .header("Accept-Language", "zh-CN");
    for (k, v) in security::sign_headers(method.as_str(), &pq, &body_bytes) {
        req = req.header(k, v);
    }
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    if body.is_some() {
        req = req
            .header("Content-Type", "application/json")
            .body(body_bytes.as_slice().to_vec());
    }
    req
}

pub fn map_reqwest_error(e: &reqwest::Error) -> AppError {
    let raw = e.to_string();
    let lower = raw.to_lowercase();
    if e.is_timeout() {
        return AppError::new(
            "timeout",
            "请求超时。请检查本机网络或代理是否可用；若网络正常，可能是站点或上游响应较慢，请稍后重试。",
        )
        .with_detail(raw);
    }
    if lower.contains("dns")
        || lower.contains("name or service not known")
        || lower.contains("failed to lookup")
        || lower.contains("no such host")
    {
        return AppError::new(
            "network",
            "无法解析站点域名。请检查网络连接、DNS 或代理设置后重试。",
        )
        .with_detail(raw);
    }
    if lower.contains("certificate")
        || lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("handshake")
        || lower.contains("pin")
    {
        return AppError::new(
            "network",
            "与站点的安全连接建立失败（证书校验或锁定失败）。请检查系统时间、代理或防火墙设置。",
        )
        .with_detail(raw);
    }
    if e.is_connect() {
        return AppError::new(
            "network",
            "无法连接到站点服务器。请检查网络是否畅通、是否开了代理，然后重试。",
        )
        .with_detail(raw);
    }
    AppError::new("network", "网络请求失败。请检查网络后重试。").with_detail(raw)
}

pub struct RawResponse {
    pub status: u16,
    pub body: String,
}

pub async fn send(req: reqwest::RequestBuilder) -> Result<RawResponse, AppError> {
    let resp = req.send().await.map_err(|e| map_reqwest_error(&e))?;
    let status = resp.status().as_u16();
    let body = resp.text().await.map_err(|e| map_reqwest_error(&e))?;
    Ok(RawResponse { status, body })
}

fn parse_json_body(body: &str) -> Option<Value> {
    serde_json::from_str::<Value>(body).ok()
}

fn extract_message(v: &Value) -> Option<String> {
    let err = v.get("error");
    err.and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .or_else(|| err.and_then(|e| e.as_str()))
        .or_else(|| v.get("message").and_then(|m| m.as_str()))
        .or_else(|| v.get("reason").and_then(|m| m.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 解析控制台标准信封 {code,message,reason,data}
pub fn parse_console(status: u16, body: &str, context: &str) -> Result<Value, AppError> {
    let json = match parse_json_body(body) {
        Some(v) => v,
        None => {
            return Err(AppError::new(
                "bad_response",
                "站点返回了无法识别的内容（不是 JSON）。可能是网络劫持、维护页面或域名配置异常，请稍后重试。",
            )
            .with_detail(truncate(body)));
        }
    };

    let code = json.get("code").and_then(|c| c.as_i64());
    let message = json
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let reason = json
        .get("reason")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();

    let success = status < 400 && code.map(|c| c == 0).unwrap_or(true);
    if success {
        return Ok(json.get("data").cloned().unwrap_or(Value::Null));
    }

    let lower_msg = format!("{} {}", message, reason).to_lowercase();
    let detail = if message.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}：{message}")
    };

    if lower_msg.contains("captcha")
        || lower_msg.contains("turnstile")
        || lower_msg.contains("tencent_captcha")
        || lower_msg.contains("aliyun_captcha")
        || lower_msg.contains("人机验证")
        || lower_msg.contains("验证码")
    {
        return Err(AppError::new(
            "captcha",
            "人机验证未通过或已过期，请重新完成人机验证后再试。若仍失败，可改用「粘贴密钥」接入。",
        )
        .with_detail(detail));
    }

    if status == 429 {
        return Err(AppError::new(
            "rate_limited",
            "操作太频繁，已被站点限流。请等待一分钟后再试。",
        )
        .with_detail(detail));
    }

    if context == "login" && (status == 401 || status == 400) {
        return Err(AppError::new(
            "invalid_credentials",
            "邮箱或密码不正确。请检查：邮箱是否为控制台登录邮箱；密码前后有没有多余空格；输入法是否处于英文半角状态（可点密码框右侧的眼睛图标核对实际输入）。若网页控制台能登录而这里不行，也可以改用「粘贴密钥」接入。",
        )
        .with_detail(detail));
    }

    if status == 401 {
        return Err(AppError::new(
            "session_expired",
            "登录状态已失效，请重新登录，或改用「粘贴密钥」接入。",
        )
        .with_detail(detail));
    }

    if status == 403 {
        return Err(AppError::new(
            "forbidden",
            "当前账号没有执行该操作的权限。请到控制台确认账号状态与分组权限。",
        )
        .with_detail(detail));
    }

    if status >= 500 {
        return Err(AppError::new(
            "server_error",
            "站点服务暂时不可用，请稍后重试。",
        )
        .with_detail(detail));
    }

    let friendly = if message.is_empty() {
        "操作失败，请稍后重试。".to_string()
    } else {
        format!("操作失败：{message}")
    };
    Err(AppError::new("api", friendly).with_detail(detail))
}

/// 解析网关（/v1/*）错误，返回中文人话
pub fn gateway_error(status: u16, body: &str) -> AppError {
    let json = parse_json_body(body);
    let message = json.as_ref().and_then(extract_message).unwrap_or_default();
    let code = json
        .as_ref()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("code").or_else(|| e.get("type")))
                .or_else(|| v.get("code"))
        })
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    let combined = format!("{} {}", message, code).to_lowercase();
    let detail = format!(
        "HTTP {status}{}",
        if message.is_empty() {
            String::new()
        } else {
            format!("：{message}")
        }
    );

    if status == 401 {
        return AppError::invalid_key(detail);
    }
    if combined.contains("insufficient") && (combined.contains("balance") || combined.contains("quota")) {
        return AppError::new(
            "insufficient_balance",
            "账户余额不足。请到控制台充值后再试。",
        )
        .with_detail(detail);
    }
    if status == 402 {
        return AppError::new(
            "insufficient_balance",
            "账户余额不足。请到控制台充值后再试。",
        )
        .with_detail(detail);
    }
    if status == 403 {
        return AppError::new(
            "forbidden",
            "密钥被禁用，或当前分组没有访问该资源的权限。请到控制台检查密钥状态与分组。",
        )
        .with_detail(detail);
    }
    if status == 404 {
        return AppError::new(
            "model_not_allowed",
            "接口或模型不存在（404）。最常见原因是当前分组不包含所选模型，请到「分组与模型」确认后重试。",
        )
        .with_detail(detail);
    }
    if status == 429 {
        return AppError::new(
            "rate_limited",
            "请求过于频繁或已达速率限制，请稍等片刻再试。",
        )
        .with_detail(detail);
    }
    if status >= 500 {
        return AppError::new("server_error", "站点网关暂时不可用，请稍后重试。").with_detail(detail);
    }
    AppError::new(
        "api",
        if message.is_empty() {
            "请求失败，请稍后重试。".to_string()
        } else {
            format!("请求失败：{message}")
        },
    )
    .with_detail(detail)
}

/// 按当前线路给出尝试顺序：主线路优先、失败切 aiapi 备用；已切到备用则先试备用。
/// 调试构建用环境变量指向 mock 时不启用备用线路，避免测试打到线上。
fn candidate_bases() -> Vec<(String, Line)> {
    #[cfg(debug_assertions)]
    {
        if let Ok(v) = std::env::var("APEXLINK_HELPER_API_BASE") {
            if !v.trim().is_empty() {
                return vec![(api_base(), active_line())];
            }
        }
    }
    let primary = prod_api_base();
    let fallback = fallback_api_base();
    if remote_config::endpoint_api().is_some() || remote_config::endpoint_fallback().is_some() {
        // 远程配置覆盖过的地址优先使用，仍保留另一条线路兜底
        return match active_line() {
            Line::Primary => vec![(primary, Line::Primary)],
            Line::Fallback => vec![(fallback, Line::Fallback)],
        };
    }
    match active_line() {
        Line::Primary => vec![(primary, Line::Primary), (fallback, Line::Fallback)],
        Line::Fallback => vec![(fallback, Line::Fallback), (primary, Line::Primary)],
    }
}

fn should_failover(e: &AppError) -> bool {
    e.kind == "network" || e.kind == "timeout"
}

/// 发往接口域名的请求：连接/超时/DNS/TLS 失败自动切备用线路重试一次，
/// HTTP 层错误（401/429/5xx 等）不切——线路是通的。
pub async fn send_api<F>(build: F) -> Result<RawResponse, AppError>
where
    F: Fn(&str) -> reqwest::RequestBuilder,
{
    let mut last_err: Option<AppError> = None;
    for (base, line) in candidate_bases() {
        match send(build(&base)).await {
            Ok(resp) => {
                set_active_line(line);
                return Ok(resp);
            }
            Err(e) if should_failover(&e) => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| AppError::network("网络请求失败，请检查网络后重试。")))
}

pub struct TimedResponse {
    pub status: u16,
    pub body: String,
    pub ttfb_ms: u64,
    pub total_ms: u64,
}

/// 带耗时的接口请求（连接测试用），同样支持失败自动切备用线路
pub async fn send_api_timed<F>(build: F) -> Result<TimedResponse, AppError>
where
    F: Fn(&str) -> reqwest::RequestBuilder,
{
    let mut last_err: Option<AppError> = None;
    for (base, line) in candidate_bases() {
        let started = Instant::now();
        match build(&base).send().await {
            Ok(resp) => {
                let ttfb_ms = started.elapsed().as_millis() as u64;
                let status = resp.status().as_u16();
                match resp.text().await {
                    Ok(body) => {
                        let total_ms = started.elapsed().as_millis() as u64;
                        set_active_line(line);
                        return Ok(TimedResponse {
                            status,
                            body,
                            ttfb_ms,
                            total_ms,
                        });
                    }
                    Err(e) => {
                        let err = map_reqwest_error(&e);
                        if should_failover(&err) {
                            last_err = Some(err);
                            continue;
                        }
                        return Err(err);
                    }
                }
            }
            Err(e) => {
                let err = map_reqwest_error(&e);
                if should_failover(&err) {
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| AppError::network("网络请求失败，请检查网络后重试。")))
}

pub fn truncate(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 300 {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(300).collect();
        out.push('…');
        out
    }
}
