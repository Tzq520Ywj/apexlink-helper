use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::RwLock;

use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::services::crypto;
use crate::services::security;

/// 远程配置签名公钥：来自构建期品牌配置（brand.config.json 的 security.configSigningPublicKeyHex），
/// 可被 APEXLINK_CONFIG_PUBKEY 编译期覆盖。公开仓库示例配置为空 → 校验失败时按错误处理，不启用远程配置。
fn config_pubkey_hex() -> String {
    match option_env!("APEXLINK_CONFIG_PUBKEY") {
        Some(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => crate::brand::CONFIG_SIGNING_PUBKEY_HEX.trim().to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CertPin {
    pub host: String,
    pub spki_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RemotePayload {
    /// 递增版本号，用于防回滚
    pub seq: u64,
    pub version: Option<String>,
    pub min_version: Option<String>,
    pub api_base: Option<String>,
    pub fallback_api_base: Option<String>,
    pub console_base: Option<String>,
    pub update_base: Option<String>,
    /// 分组倍率展示覆盖：key 可以是 group id 字符串或分组名
    pub group_rates: BTreeMap<String, f64>,
    pub announcement: Option<String>,
    /// 公告对应的版本号；客户端版本 >= 该版本时不再展示这条升级公告
    pub announcement_version: Option<String>,
    pub support_system_prompt: Option<String>,
    pub support_quick_questions: Option<Vec<String>>,
    /// 智能客服指定低价模型；未配置时由客户端按目录/兜底列表选低价模型
    pub support_model: Option<String>,
    pub anti_debug: Option<bool>,
    pub cert_pinning_enabled: Option<bool>,
    pub cert_pins: Vec<CertPin>,
    pub expected_exe_sha256: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SignedEnvelope {
    payload: String,
    signature: String,
}

static REMOTE: RwLock<Option<RemotePayload>> = RwLock::new(None);

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let b = s.as_bytes();
    for i in (0..b.len()).step_by(2) {
        let hi = (b[i] as char).to_digit(16)?;
        let lo = (b[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

pub fn snapshot() -> RemotePayload {
    REMOTE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

fn current_seq() -> u64 {
    snapshot().seq
}

fn set_payload(p: RemotePayload) {
    *REMOTE.write().unwrap_or_else(|e| e.into_inner()) = Some(p);
}

/// 校验签名信封：`{"payload":"<base64(JSON)>","signature":"<hex(ed25519)>"}`
pub fn verify_envelope(text: &str) -> Result<RemotePayload, AppError> {
    let env: SignedEnvelope = serde_json::from_str(text)
        .map_err(|e| AppError::new("remote_config", format!("远程配置格式错误：{e}")))?;
    let payload_bytes = base64::engine::general_purpose::STANDARD
        .decode(env.payload.trim())
        .map_err(|_| AppError::new("remote_config", "远程配置 payload 解码失败"))?;
    let sig_bytes = hex_decode(&env.signature)
        .ok_or_else(|| AppError::new("remote_config", "远程配置签名格式错误"))?;
    if sig_bytes.len() != 64 {
        return Err(AppError::new("remote_config", "远程配置签名长度错误"));
    }
    let pubkey_hex = config_pubkey_hex();
    if pubkey_hex.is_empty() {
        return Err(AppError::new("remote_config", "未配置远程配置签名公钥（brand.config.json），已跳过远程配置"));
    }
    let pub_bytes = hex_decode(&pubkey_hex)
        .ok_or_else(|| AppError::new("remote_config", "内置公钥配置错误"))?;
    let mut key_arr = [0u8; 32];
    if pub_bytes.len() != 32 {
        return Err(AppError::new("remote_config", "内置公钥长度错误"));
    }
    key_arr.copy_from_slice(&pub_bytes);
    let vk = VerifyingKey::from_bytes(&key_arr)
        .map_err(|_| AppError::new("remote_config", "内置公钥无效"))?;
    let mut sig_arr = [0u8; 64];
    sig_arr.copy_from_slice(&sig_bytes);
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(&payload_bytes, &sig)
        .map_err(|_| AppError::new("remote_config", "远程配置签名校验失败，已忽略"))?;

    let payload: RemotePayload = serde_json::from_slice(&payload_bytes)
        .map_err(|e| AppError::new("remote_config", format!("远程配置内容错误：{e}")))?;

    // 防回滚：seq 不得小于当前已生效版本
    let cur = current_seq();
    if payload.seq < cur {
        return Err(AppError::new("remote_config", "远程配置版本回滚，已拒绝"));
    }
    Ok(payload)
}

pub fn cache_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("remote-config.enc")
}

pub fn init_from_cache(data_dir: &Path) {
    let path = cache_path(data_dir);
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(text) = crypto::decrypt_text(&bytes) {
            match verify_envelope(&text) {
                Ok(p) => {
                    apply_payload(&p);
                }
                Err(e) => {
                    security::log_security(data_dir, &format!("remote config cache rejected: {}", e.kind));
                }
            }
        }
    }
}

pub fn apply_payload(p: &RemotePayload) {
    set_payload(p.clone());
    if let Some(enabled) = p.cert_pinning_enabled {
        if enabled && !p.cert_pins.is_empty() {
            let pins: Vec<(String, String)> = p
                .cert_pins
                .iter()
                .map(|c| (c.host.clone(), c.spki_sha256.clone()))
                .collect();
            crate::services::http::configure_pinning(&pins, true);
        }
    }
}

/// 当前生效的更新源地址（环境变量 > 远程配置 > 默认）
pub fn update_base() -> String {
    if let Ok(v) = std::env::var("APEXLINK_UPDATE_BASE") {
        let v = v.trim().trim_end_matches('/').to_string();
        if !v.is_empty() {
            return v;
        }
    }
    if let Some(b) = snapshot().update_base {
        let b = b.trim().trim_end_matches('/').to_string();
        if !b.is_empty() {
            return b;
        }
    }
    security::default_update_base()
}

/// 远程配置地址：品牌配置中的 remoteConfigUrl 优先，否则 updateBase + /config-signed.json
pub fn config_url() -> String {
    let u = crate::brand::REMOTE_CONFIG_URL.trim();
    if !u.is_empty() {
        return u.to_string();
    }
    format!("{}/config-signed.json", update_base())
}

/// 启动时拉取远程配置并缓存（失败不影响启动，继续用缓存/默认值）
pub async fn fetch_and_apply(data_dir: &Path) -> Result<RemotePayload, AppError> {
    let url = config_url();
    let req = crate::services::http::signed_request(
        reqwest::Method::GET,
        &url,
        None,
        None,
    );
    let raw = crate::services::http::send(req).await?;
    if raw.status != 200 {
        return Err(AppError::new(
            "remote_config",
            format!("远程配置拉取失败（HTTP {}）", raw.status),
        ));
    }
    let payload = verify_envelope(&raw.body)?;
    apply_payload(&payload);
    let enc = crypto::encrypt_text(&raw.body);
    let _ = fs::create_dir_all(data_dir);
    crate::services::fsutil::atomic_write(&cache_path(data_dir), &enc)?;
    Ok(payload)
}

pub fn endpoint_console() -> Option<String> {
    snapshot()
        .console_base
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| v.starts_with("https://"))
}

pub fn endpoint_api() -> Option<String> {
    snapshot()
        .api_base
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| v.starts_with("https://"))
}

pub fn endpoint_fallback() -> Option<String> {
    snapshot()
        .fallback_api_base
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| v.starts_with("https://"))
}

pub fn anti_debug_enabled() -> bool {
    if std::env::var("APEXLINK_DISABLE_ANTI_DEBUG").map(|v| v == "1").unwrap_or(false) {
        return false;
    }
    snapshot().anti_debug.unwrap_or(true)
}

pub fn support_system_prompt() -> Option<String> {
    snapshot()
        .support_system_prompt
        .filter(|s| !s.trim().is_empty())
}

pub fn support_quick_questions() -> Option<Vec<String>> {
    snapshot()
        .support_quick_questions
        .filter(|v| !v.is_empty())
}

pub fn support_model() -> Option<String> {
    snapshot()
        .support_model
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let d = crate::brand::DEFAULT_SUPPORT_MODEL.trim();
            if d.is_empty() { None } else { Some(d.to_string()) }
        })
}

pub fn group_rate_override(group_id: Option<i64>, group_name: Option<&str>) -> Option<f64> {
    let cfg = snapshot();
    if cfg.group_rates.is_empty() {
        return None;
    }
    if let Some(id) = group_id {
        if let Some(v) = cfg.group_rates.get(&id.to_string()) {
            return Some(*v);
        }
    }
    if let Some(name) = group_name {
        if let Some(v) = cfg.group_rates.get(name) {
            return Some(*v);
        }
    }
    None
}
