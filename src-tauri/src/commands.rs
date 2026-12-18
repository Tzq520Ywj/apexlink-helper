use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use tauri::State;

use crate::error::AppError;
use crate::models::*;
use crate::services::account;
use crate::services::api::{self, mask_key, LoginOutcome};
use crate::services::backup;
use crate::services::configs::{claude, codex, extra};
use crate::services::custom;
use crate::services::fsutil::{atomic_write, read_text_optional, sha256_hex};
use crate::services::http;
use crate::services::mcp;
use crate::services::paths;
use crate::services::secret_store::{KEY_ACCESS_TOKEN, KEY_API_KEY, KEY_REFRESH_TOKEN};
use crate::services::{integrity, remote_config, security, skills, support, tool_detect};
use crate::state::{save_state, AppState, FileSnapshot, StateView};
use crate::AppCtx;

const KEY_NAME: &str = "ApexLink Helper";

fn state_view(ctx: &AppCtx) -> StateView {
    ctx.state_view()
}

fn remote_config_view() -> RemoteConfigView {
    let p = remote_config::snapshot();
    RemoteConfigView {
        seq: p.seq,
        version: p.version,
        min_version: p.min_version,
        update_base: remote_config::update_base(),
        announcement: p.announcement,
        announcement_version: p.announcement_version,
        group_rates: p.group_rates,
        support_quick_questions: remote_config::support_quick_questions().unwrap_or_default(),
        support_model: remote_config::support_model(),
        anti_debug: remote_config::anti_debug_enabled(),
    }
}

/// 控制台会话调用：遇到 401 自动刷新令牌并重试一次
async fn with_session<T, F, Fut>(ctx: &AppCtx, f: F) -> Result<T, AppError>
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = Result<T, AppError>>,
{
    // 取访问令牌；若访问令牌缺失但仍有刷新令牌，先静默续期一次再继续，
    // 避免重启/异常后“登录态其实还有效却提示重新登录、余额也刷不出来”。
    let mut token = ctx
        .secrets
        .get(KEY_ACCESS_TOKEN)?
        .filter(|t| !t.trim().is_empty());
    if token.is_none() {
        let has_refresh = ctx
            .secrets
            .get(KEY_REFRESH_TOKEN)?
            .map(|r| !r.trim().is_empty())
            .unwrap_or(false);
        if has_refresh && try_refresh_session(ctx).await {
            token = ctx
                .secrets
                .get(KEY_ACCESS_TOKEN)?
                .filter(|t| !t.trim().is_empty());
        }
    }
    let token = token
        .ok_or_else(|| AppError::new("need_login", "请先使用账号登录，或改用粘贴密钥接入。"))?;
    match f(token).await {
        Err(e) if e.kind == "session_expired" => {
            let refresh = ctx.secrets.get(KEY_REFRESH_TOKEN)?.unwrap_or_default();
            if refresh.is_empty() {
                mark_session_expired(ctx);
                return Err(AppError::new(
                    "session_expired",
                    "登录状态已过期，请点击「重新登录」重新验证账号，或改用「粘贴密钥」接入。",
                ));
            }
            let (new_access, new_refresh) = match api::refresh_tokens(&refresh).await {
                Ok(v) => v,
                Err(re) => {
                    if re.kind == "session_expired" {
                        mark_session_expired(ctx);
                        return Err(AppError::new(
                            "session_expired",
                            "登录状态已过期，请点击「重新登录」重新验证账号，或改用「粘贴密钥」接入。",
                        ));
                    }
                    return Err(re);
                }
            };
            ctx.secrets.set(KEY_ACCESS_TOKEN, &new_access)?;
            ctx.secrets.set(KEY_REFRESH_TOKEN, &new_refresh)?;
            let retried = f(new_access).await;
            if let Err(e) = &retried {
                if e.kind == "session_expired" {
                    mark_session_expired(ctx);
                }
            }
            retried
        }
        other => other,
    }
}

fn mark_session_expired(ctx: &AppCtx) {
    let _ = ctx.update_state(|s| {
        s.official_session_expired = true;
    });
}

/// 主动续期：用 refresh_token 静默换新令牌，成功返回新 access，失败返回 false。
/// 用于「打开网页控制台」前、以及定时/启动时保证令牌尽量新鲜，避免无故掉线。
async fn try_refresh_session(ctx: &AppCtx) -> bool {
    let refresh = match ctx.secrets.get(KEY_REFRESH_TOKEN) {
        Ok(v) => v.unwrap_or_default(),
        Err(_) => return false,
    };
    if refresh.is_empty() {
        return false;
    }
    match api::refresh_tokens(&refresh).await {
        Ok((new_access, new_refresh)) => {
            let _ = ctx.secrets.set(KEY_ACCESS_TOKEN, &new_access);
            let _ = ctx.secrets.set(KEY_REFRESH_TOKEN, &new_refresh);
            let _ = ctx.update_state(|s| {
                s.official_session_expired = false;
            });
            true
        }
        Err(e) => {
            if e.kind == "session_expired" {
                mark_session_expired(ctx);
            }
            false
        }
    }
}

/// 测试用：验证「访问令牌缺失但刷新令牌可用时自动续期」的分支逻辑
pub async fn debug_ensure_access_token_tokens<G, S, R>(
    get: G,
    refresh_ok: bool,
    set: S,
    refresh: R,
) -> Option<String>
where
    G: Fn() -> Option<String>,
    S: Fn(&str),
    R: Fn() -> Option<String>,
{
    if let Some(t) = get().filter(|t| !t.trim().is_empty()) {
        return Some(t);
    }
    if refresh_ok {
        if let Some(new_token) = refresh().filter(|t| !t.trim().is_empty()) {
            set(&new_token);
            return Some(new_token);
        }
    }
    None
}

fn is_drifted(path: &Path, snapshots: &BTreeMap<String, FileSnapshot>) -> bool {
    let key = path.to_string_lossy().to_string();
    match snapshots.get(&key) {
        Some(snap) => match fs::read(path) {
            Ok(bytes) => sha256_hex(&bytes) != snap.sha256,
            Err(_) => true,
        },
        None => false,
    }
}

fn clear_session_secrets(ctx: &AppCtx) {
    let _ = ctx.secrets.delete(KEY_ACCESS_TOKEN);
    let _ = ctx.secrets.delete(KEY_REFRESH_TOKEN);
    let _ = ctx.secrets.delete(KEY_API_KEY);
}

fn normalize_zone(zone: &str) -> &'static str {
    if zone == "custom" {
        "custom"
    } else {
        "official"
    }
}

fn custom_key_name(id: &str) -> String {
    format!("custom_api_key:{id}")
}

fn active_custom_profile(ctx: &AppCtx) -> Option<CustomProfile> {
    let s = ctx.state_snapshot();
    if normalize_zone(&s.zone) != "custom" {
        return None;
    }
    let id = s.custom_active_id.as_deref()?;
    s.custom_profiles.iter().find(|p| p.id == id).cloned()
}

struct ActiveTarget {
    zone: &'static str,
    key: zeroize::Zeroizing<String>,
    base_url: String,
    model: String,
    models: Vec<String>,
}

/// 解析当前生效区的写入/测试目标：官方区走官方密钥与分组模型；我的接口区走当前自定义配置。
fn resolve_active_target(ctx: &AppCtx) -> Result<ActiveTarget, AppError> {
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        let id = snapshot.custom_active_id.as_deref().ok_or_else(|| {
            AppError::new(
                "need_profile",
                "请先在「我的接口」添加并选择一个自定义接口配置。",
            )
        })?;
        let profile = snapshot
            .custom_profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| {
                AppError::new(
                    "need_profile",
                    "当前选择的自定义接口配置不存在，请到「我的接口」重新选择。",
                )
            })?;
        let key = ctx
            .secrets
            .get(&custom_key_name(id))?
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "need_key",
                    "该自定义接口还没有保存密钥，请在「我的接口」编辑并填写密钥。",
                )
            })?;
        let model = profile
            .current_model
            .clone()
            .or_else(|| profile.models.first().cloned())
            .ok_or_else(|| {
                AppError::new(
                    "need_models",
                    "该自定义接口还没有可用模型，请先在「我的接口」刷新模型列表。",
                )
            })?;
        return Ok(ActiveTarget {
            zone: "custom",
            key: zeroize::Zeroizing::new(key),
            base_url: profile.base_url.clone(),
            model,
            models: profile.models.clone(),
        });
    }

    let key = ctx
        .key()
        .ok_or_else(|| AppError::not_ready("还没有可用的密钥，请先完成密钥接入。"))?;
    let model = snapshot
        .current_model
        .clone()
        .or_else(|| {
            api::pick_default_model(
                &snapshot.models,
                snapshot
                    .current_group
                    .as_ref()
                    .and_then(|g| g.platform.as_deref()),
            )
        })
        .ok_or_else(|| AppError::not_ready("还没有选择模型，请先到「分组与模型」选择模型。"))?;
    Ok(ActiveTarget {
        zone: "official",
        key,
        base_url: http::api_base(),
        model,
        models: snapshot.models.clone(),
    })
}

/// 写入工具配置时使用的 base URL（Claude Code 与 Codex 规则不同）。
fn target_config_bases(zone: &str, base_url: &str) -> (String, String) {
    if zone == "custom" {
        (
            custom::anthropic_base_url(base_url),
            custom::openai_base_url(base_url),
        )
    } else {
        let base = base_url.trim_end_matches('/').to_string();
        (base.clone(), format!("{base}/v1"))
    }
}

fn upsert_profile_models(ctx: &AppCtx, id: &str, models: Vec<String>) -> Result<CustomProfile, AppError> {
    let mut updated: Option<CustomProfile> = None;
    ctx.update_state(|s| {
        if let Some(pos) = s.custom_profiles.iter().position(|p| p.id == id) {
            let p = &mut s.custom_profiles[pos];
            let keep = p
                .current_model
                .as_ref()
                .filter(|m| models.iter().any(|x| x == *m))
                .cloned();
            p.models = models.clone();
            p.current_model = keep.or_else(|| api::pick_default_model(&models, None));
            p.updated_at = Some(crate::services::fsutil::now_iso());
            updated = Some(p.clone());
        }
    })?;
    updated.ok_or_else(|| AppError::new("not_found", "找不到该自定义接口配置。"))
}

// ===================== 引导 / 登录 / 密钥 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn get_bootstrap(ctx: State<'_, AppCtx>) -> Result<Bootstrap, AppError> {
    let ctx = ctx.inner();
    let tools = tauri::async_runtime::spawn_blocking(tool_detect::detect_all)
        .await
        .map_err(|e| AppError::new("internal", format!("检测工具失败：{e}")))?;
    Ok(Bootstrap {
        state: state_view(ctx),
        tools,
        version: env!("CARGO_PKG_VERSION").to_string(),
        console_url: http::console_base(),
        api_url: http::api_base(),
        fallback_api_url: http::api_base_for(&http::Line::Fallback),
        data_dir: ctx.data_dir.to_string_lossy().to_string(),
        backups_count: backup::list_backups(&ctx.data_dir).len(),
        remote_config: remote_config_view(),
    })
}

async fn finish_login(
    ctx: &AppCtx,
    access: String,
    refresh: String,
    user: AccountInfo,
) -> Result<AuthOutcome, AppError> {
    ctx.secrets.set(KEY_ACCESS_TOKEN, &access)?;
    if !refresh.is_empty() {
        ctx.secrets.set(KEY_REFRESH_TOKEN, &refresh)?;
    }

    let groups = with_session(ctx, |t| async move { api::available_groups(&t).await }).await?;
    let keys = with_session(ctx, |t| async move { api::list_keys(&t).await }).await?;
    let existing = keys.into_iter().find(|k| {
        k.name == KEY_NAME
            && k.status
                .as_deref()
                .map(|s| s != "disabled" && s != "inactive")
                .unwrap_or(true)
    });

    let mut key_dto = match existing {
        Some(k) => k,
        None => {
            let group_id = groups.first().and_then(|g| g.id);
            if group_id.is_none() {
                return Err(AppError::new(
                    "no_group",
                    "你的账号目前没有可用的模型分组，无法创建密钥。请先到控制台确认分组权限或联系站长。",
                ));
            }
            with_session(ctx, |t| async move { api::create_key(&t, KEY_NAME, group_id).await })
                .await?
        }
    };

    // 旧密钥未绑分组时补绑到第一个可用分组
    if key_dto.group_id.is_none() {
        if let Some(first_group_id) = groups.first().and_then(|g| g.id) {
            if let Ok(updated) = with_session(ctx, |t| async move {
                api::update_key_group(&t, key_dto.id, first_group_id).await
            })
            .await
            {
                key_dto = updated;
            }
        }
    }

    let validation = api::validate_key(&key_dto.key).await?;
    let group = groups
        .iter()
        .find(|g| g.id == key_dto.group_id)
        .cloned()
        .or_else(|| validation.group.clone())
        .or_else(|| groups.first().cloned());
    let model = api::pick_default_model(
        &validation.models,
        group.as_ref().and_then(|g| g.platform.as_deref()),
    );

    ctx.secrets.set(KEY_API_KEY, &key_dto.key)?;
    let key_masked = mask_key(&key_dto.key);
    let key_info = KeyInfo {
        key_id: Some(key_dto.id),
        name: key_dto.name.clone(),
        masked: key_masked.clone(),
        group_id: key_dto.group_id,
    };
    let user_email = user.email.clone();
    let user_id = user.user_id;

    ctx.update_state(|s| {
        s.zone = "official".into();
        s.official_session_expired = false;
        s.auth_mode = Some("account".into());
        s.account_email = Some(user_email);
        s.account_user_id = Some(user_id);
        s.key_id = Some(key_dto.id);
        s.key_name = Some(key_dto.name.clone());
        s.key_masked = Some(key_masked);
        s.current_group = group.clone();
        s.current_model = model.clone();
        s.models = validation.models.clone();
    })?;

    Ok(AuthOutcome {
        requires_2fa: false,
        temp_token: None,
        email_masked: None,
        account: Some(user),
        key: Some(key_info),
        groups,
        validation: Some(validation),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_login_captcha() -> Result<LoginCaptchaConfig, AppError> {
    api::login_captcha_config().await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn login_account(
    ctx: State<'_, AppCtx>,
    email: String,
    password: String,
    turnstile_token: Option<String>,
) -> Result<AuthOutcome, AppError> {
    if email.trim().is_empty() || password.is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "请填写邮箱和密码。",
        ));
    }
    match api::login(&email, &password, turnstile_token.as_deref()).await? {
        LoginOutcome::TwoFa {
            temp_token,
            email_masked,
        } => Ok(AuthOutcome {
            requires_2fa: true,
            temp_token: Some(temp_token),
            email_masked: Some(email_masked),
            account: None,
            key: None,
            groups: vec![],
            validation: None,
        }),
        LoginOutcome::Success {
            access_token,
            refresh_token,
            user,
        } => finish_login(ctx.inner(), access_token, refresh_token, user).await,
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn login_2fa(
    ctx: State<'_, AppCtx>,
    temp_token: String,
    code: String,
) -> Result<AuthOutcome, AppError> {
    if code.trim().len() < 6 {
        return Err(AppError::new("invalid_input", "请输入 6 位动态验证码。"));
    }
    match api::login_2fa(&temp_token, &code).await? {
        LoginOutcome::TwoFa { .. } => Err(AppError::new(
            "auth",
            "两步验证未通过，请检查验证码后重试。",
        )),
        LoginOutcome::Success {
            access_token,
            refresh_token,
            user,
        } => finish_login(ctx.inner(), access_token, refresh_token, user).await,
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn paste_key(ctx: State<'_, AppCtx>, key: String) -> Result<KeyValidation, AppError> {
    let ctx = ctx.inner();
    let key = key.trim().to_string();
    let validation = api::validate_key(&key).await?;
    ctx.secrets.set(KEY_API_KEY, &key)?;
    let _ = ctx.secrets.delete(KEY_ACCESS_TOKEN);
    let _ = ctx.secrets.delete(KEY_REFRESH_TOKEN);

    let model = api::pick_default_model(
        &validation.models,
        validation.group.as_ref().and_then(|g| g.platform.as_deref()),
    );
    let masked = mask_key(&key);
    ctx.update_state(|s| {
        s.zone = "official".into();
        s.official_session_expired = false;
        s.auth_mode = Some("key".into());
        s.account_email = None;
        s.account_user_id = None;
        s.key_id = None;
        s.key_name = Some("粘贴的密钥".into());
        s.key_masked = Some(masked);
        s.current_group = validation.group.clone();
        s.current_model = model;
        s.models = validation.models.clone();
    })?;
    Ok(validation)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh_models(ctx: State<'_, AppCtx>) -> Result<KeyValidation, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        let profile = active_custom_profile(ctx).ok_or_else(|| {
            AppError::new(
                "need_profile",
                "请先在「我的接口」添加并选择一个自定义接口配置。",
            )
        })?;
        let key = ctx
            .secrets
            .get(&custom_key_name(&profile.id))?
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| AppError::new("need_key", "该自定义接口还没有保存密钥。"))?;
        let started = std::time::Instant::now();
        let models = custom::fetch_models(&profile.base_url, &key).await?;
        let latency_ms = started.elapsed().as_millis() as u64;
        upsert_profile_models(ctx, &profile.id, models.clone())?;
        return Ok(KeyValidation {
            valid: true,
            models,
            group: None,
            latency_ms,
            message: "自定义接口可用".to_string(),
        });
    }

    let key = ctx
        .key()
        .ok_or_else(|| AppError::not_ready("还没有可用的密钥，请先完成密钥接入。"))?;
    let validation = api::validate_key(&key).await?;
    let group = validation.group.clone();
    let model = api::pick_default_model(
        &validation.models,
        group.as_ref().and_then(|g| g.platform.as_deref()),
    );
    ctx.update_state(|s| {
        if group.is_some() {
            s.current_group = group.clone();
        }
        s.current_model = model.clone();
        s.models = validation.models.clone();
    })?;
    Ok(validation)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn logout_account(ctx: State<'_, AppCtx>) -> Result<StateView, AppError> {
    let ctx = ctx.inner();
    // 只清官方登录态、官方令牌与官方密钥；「我的接口」配置及其密钥保持不动
    clear_session_secrets(ctx);
    ctx.update_state(|s| {
        s.auth_mode = None;
        s.account_email = None;
        s.account_user_id = None;
        s.key_id = None;
        s.key_name = None;
        s.key_masked = None;
        s.current_group = None;
        s.current_model = None;
        s.models.clear();
        s.official_session_expired = false;
        // 保留当前生效区域：官方区退出后停在官方接入引导；自定义区退出官方登录不影响正在使用的我的接口
    })?;
    Ok(state_view(ctx))
}

fn delete_all_custom_secrets(ctx: &AppCtx) {
    let profiles = ctx.state_snapshot().custom_profiles;
    for p in profiles {
        let _ = ctx.secrets.delete(&custom_key_name(&p.id));
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn clear_all_data(ctx: State<'_, AppCtx>) -> Result<StateView, AppError> {
    let ctx = ctx.inner();
    clear_session_secrets(ctx);
    delete_all_custom_secrets(ctx);
    ctx.update_state(|s| {
        *s = AppState::default();
        s.onboarded = false;
        s.zone = "official".into();
    })?;
    Ok(state_view(ctx))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn reset_onboarding(ctx: State<'_, AppCtx>) -> Result<StateView, AppError> {
    let ctx = ctx.inner();
    ctx.update_state(|s| {
        s.onboarded = false;
    })?;
    Ok(state_view(ctx))
}

// ===================== 官方 / 我的接口 分区与自定义接口 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn set_zone(ctx: State<'_, AppCtx>, zone: String) -> Result<StateView, AppError> {
    let ctx = ctx.inner();
    let z = normalize_zone(&zone);
    ctx.update_state(|s| {
        s.zone = z.to_string();
        if z == "custom" && s.custom_active_id.is_none() {
            if let Some(first) = s.custom_profiles.first() {
                s.custom_active_id = Some(first.id.clone());
            }
        }
    })?;
    Ok(state_view(ctx))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_custom_profile(
    ctx: State<'_, AppCtx>,
    id: Option<String>,
    name: String,
    base_url: String,
    api_key: Option<String>,
) -> Result<CustomProfile, AppError> {
    let ctx = ctx.inner();
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::new("invalid_input", "请填写配置名称。"));
    }
    if name.chars().count() > 40 {
        return Err(AppError::new("invalid_input", "配置名称不能超过 40 个字符。"));
    }
    let base_url = custom::normalize_base_url(&base_url)?;
    // 用户常把 "Bearer xxx" 整段粘进来：只存裸密钥，写入各工具时格式才统一
    let key_raw = api_key.unwrap_or_default();
    let key_trimmed = key_raw.trim();
    let key_in = if key_trimmed
        .get(..7)
        .map(|p| p.eq_ignore_ascii_case("bearer "))
        .unwrap_or(false)
    {
        key_trimmed[7..].trim().to_string()
    } else {
        key_trimmed.to_string()
    };
    let now = crate::services::fsutil::now_iso();
    let snapshot = ctx.state_snapshot();
    let existing = id
        .as_deref()
        .and_then(|pid| snapshot.custom_profiles.iter().find(|p| p.id == pid).cloned());
    if id.as_deref().map(|v| !v.is_empty()).unwrap_or(false) && existing.is_none() {
        return Err(AppError::new("not_found", "找不到要编辑的自定义接口配置。"));
    }

    let pid = match &existing {
        Some(p) => p.id.clone(),
        None => format!("cp{}", crate::services::crypto::random_hex(6)),
    };

    if !key_in.is_empty() {
        ctx.secrets.set(&custom_key_name(&pid), &key_in)?;
    } else {
        let has_saved = ctx
            .secrets
            .get(&custom_key_name(&pid))?
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false);
        if existing.is_none() || !has_saved {
            return Err(AppError::new("invalid_input", "请填写接口密钥。"));
        }
    }

    let mut profile = existing.clone().unwrap_or_default();
    let base_changed = existing.as_ref().map(|p| p.base_url != base_url).unwrap_or(false);
    let key_changed = !key_in.is_empty();
    profile.id = pid.clone();
    profile.name = name;
    profile.base_url = base_url;
    if key_changed {
        profile.key_masked = mask_key(&key_in);
    }
    if profile.created_at.is_none() {
        profile.created_at = Some(now.clone());
    }
    if base_changed || key_changed {
        profile.models.clear();
        profile.current_model = None;
    }
    profile.updated_at = Some(now);

    let profile2 = profile.clone();
    ctx.update_state(|s| {
        if let Some(pos) = s.custom_profiles.iter().position(|p| p.id == pid) {
            s.custom_profiles[pos] = profile2.clone();
        } else {
            s.custom_profiles.push(profile2.clone());
        }
        if s.custom_active_id.is_none() {
            s.custom_active_id = Some(pid.clone());
        }
    })?;
    Ok(profile)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn delete_custom_profile(
    ctx: State<'_, AppCtx>,
    id: String,
) -> Result<StateView, AppError> {
    let ctx = ctx.inner();
    let _ = ctx.secrets.delete(&custom_key_name(&id));
    ctx.update_state(|s| {
        s.custom_profiles.retain(|p| p.id != id);
        if s.custom_active_id.as_deref() == Some(id.as_str()) {
            s.custom_active_id = None;
        }
    })?;
    Ok(state_view(ctx))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn select_custom_profile(
    ctx: State<'_, AppCtx>,
    id: String,
) -> Result<StateView, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    let exists = snapshot.custom_profiles.iter().any(|p| p.id == id);
    if !exists {
        return Err(AppError::new("not_found", "找不到该自定义接口配置。"));
    }
    let has_key = ctx
        .secrets
        .get(&custom_key_name(&id))?
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false);
    if !has_key {
        return Err(AppError::new(
            "need_key",
            "该自定义接口还没有保存密钥，请先编辑并填写密钥。",
        ));
    }
    ctx.update_state(|s| {
        s.custom_active_id = Some(id.clone());
        s.zone = "custom".into();
    })?;
    Ok(state_view(ctx))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh_custom_models(
    ctx: State<'_, AppCtx>,
    id: Option<String>,
) -> Result<KeyValidation, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    let pid = id
        .filter(|v| !v.is_empty())
        .or_else(|| snapshot.custom_active_id.clone())
        .ok_or_else(|| AppError::new("need_profile", "请先选择或保存一个自定义接口配置。"))?;
    let profile = snapshot
        .custom_profiles
        .iter()
        .find(|p| p.id == pid)
        .cloned()
        .ok_or_else(|| AppError::new("not_found", "找不到该自定义接口配置。"))?;
    let key = ctx
        .secrets
        .get(&custom_key_name(&pid))?
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| AppError::new("need_key", "该自定义接口还没有保存密钥。"))?;
    let started = std::time::Instant::now();
    let models = custom::fetch_models(&profile.base_url, &key).await?;
    let latency_ms = started.elapsed().as_millis() as u64;
    upsert_profile_models(ctx, &pid, models.clone())?;
    Ok(KeyValidation {
        valid: true,
        models,
        group: None,
        latency_ms,
        message: "自定义接口可用".to_string(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_custom_profile(
    ctx: State<'_, AppCtx>,
    id: String,
) -> Result<ConnectionTestResult, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    let profile = snapshot
        .custom_profiles
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or_else(|| AppError::new("not_found", "找不到该自定义接口配置。"))?;
    let key = ctx
        .secrets
        .get(&custom_key_name(&id))?
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| AppError::new("need_key", "该自定义接口还没有保存密钥。"))?;
    let (res, models) = custom::run_test(&profile.base_url, &key).await;
    if let Some(ms) = models {
        let _ = upsert_profile_models(ctx, &id, ms);
    }
    Ok(res)
}

// ===================== 分组 / 模型 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn list_groups(ctx: State<'_, AppCtx>) -> Result<Vec<GroupInfo>, AppError> {
    let ctx = ctx.inner();
    if normalize_zone(&ctx.state_snapshot().zone) == "custom" {
        return Err(AppError::new(
            "custom_zone",
            "自定义接口模式不提供极衡官方分组列表。",
        ));
    }
    with_session(ctx, |t| async move { api::available_groups(&t).await }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn switch_group(
    ctx: State<'_, AppCtx>,
    group_id: i64,
    apply_configs: bool,
    acknowledge_drift: bool,
) -> Result<SwitchResult, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        return Err(AppError::new(
            "custom_zone",
            "自定义接口模式不支持切换官方分组，请在「我的接口」切换配置。",
        ));
    }
    if snapshot.auth_mode.as_deref() != Some("account") {
        return Err(AppError::new(
            "need_login",
            "切换分组需要先使用账号登录。粘贴的密钥只能绑定一个分组，请在「接入配置」改用账号登录后再切换。",
        ));
    }
    let key_id = snapshot
        .key_id
        .ok_or_else(|| AppError::new("need_login", "当前没有可切换的账号密钥，请重新登录。"))?;
    let key = ctx
        .key()
        .ok_or_else(|| AppError::not_ready("还没有可用的密钥，请先完成密钥接入。"))?;

    let group = with_session(ctx, |t| async move {
        let groups = api::available_groups(&t).await?;
        groups
            .into_iter()
            .find(|g| g.id == Some(group_id))
            .ok_or_else(|| AppError::new("not_found", "找不到该分组，请刷新后重试。"))
    })
    .await?;

    let _ = with_session(ctx, |t| async move {
        api::update_key_group(&t, key_id, group_id).await
    })
    .await?;

    let models = api::fetch_models(&key).await?;
    let default_model = api::pick_default_model(&models, group.platform.as_deref());
    ctx.update_state(|s| {
        s.current_group = Some(group.clone());
        s.models = models.clone();
        s.current_model = default_model.clone();
    })?;

    let apply = if apply_configs {
        let snap = ctx.state_snapshot();
        let tools = snap.tools;
        let extras = snap.applied_extra_tools;
        if tools.claude_code || tools.codex || !extras.is_empty() {
            Some(apply_inner(ctx, tools, extras, acknowledge_drift).await?)
        } else {
            None
        }
    } else {
        None
    };

    Ok(SwitchResult {
        group: Some(group),
        models,
        default_model,
        apply,
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn select_model(
    ctx: State<'_, AppCtx>,
    model: String,
    apply_configs: bool,
    acknowledge_drift: bool,
) -> Result<Option<ApplyResult>, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        let pid = snapshot
            .custom_active_id
            .clone()
            .ok_or_else(|| AppError::new("need_profile", "请先在「我的接口」选择一个配置。"))?;
        let profile = snapshot
            .custom_profiles
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| AppError::new("not_found", "找不到该自定义接口配置。"))?;
        if !profile.models.iter().any(|m| m == &model) {
            return Err(AppError::new(
                "invalid_model",
                "该模型不在当前自定义接口的模型列表中，请先刷新模型列表。",
            ));
        }
        ctx.update_state(|s| {
            if let Some(p) = s.custom_profiles.iter_mut().find(|p| p.id == pid) {
                p.current_model = Some(model.clone());
                p.updated_at = Some(crate::services::fsutil::now_iso());
            }
        })?;
    } else {
        if !snapshot.models.iter().any(|m| m == &model) {
            return Err(AppError::new(
                "invalid_model",
                "该模型不在当前分组的可用模型列表中，请刷新模型列表后重试。",
            ));
        }
        ctx.update_state(|s| {
            s.current_model = Some(model.clone());
        })?;
    }

    if apply_configs {
        let snap = ctx.state_snapshot();
        let tools = snap.tools;
        let extras = snap.applied_extra_tools;
        if tools.claude_code || tools.codex || !extras.is_empty() {
            return Ok(Some(apply_inner(ctx, tools, extras, acknowledge_drift).await?));
        }
    }
    Ok(None)
}

// ===================== 一键配置 =====================

/// 解析工具 ID 列表。claude_code/codex 走 ToolSelection；
/// 其它 Full 能力工具（含 v1.0.10 新增的 zcode / pi / minimax_code / antigravity）收集到 extra_ids。
fn tool_selection_from_list(tools: &[String]) -> Result<(ToolSelection, Vec<String>), AppError> {
    let mut sel = ToolSelection::default();
    let mut extra_ids: Vec<String> = Vec::new();
    for t in tools {
        match t.as_str() {
            "claude_code" => sel.claude_code = true,
            "codex" => sel.codex = true,
            // Full 能力的其它工具
            "claude_desktop" | "gemini_cli" | "grok_build" | "opencode" | "openclaw"
            | "hermes" | "kimi_code" | "dsh" | "zcode" | "pi" | "minimax_code"
            | "antigravity" => {
                if !extra_ids.iter().any(|x| x == t) {
                    extra_ids.push(t.to_string());
                }
            }
            other => {
                return Err(AppError::new(
                    "unsupported",
                    format!("不支持的工具：{other}"),
                ));
            }
        }
    }
    if !sel.claude_code && !sel.codex && extra_ids.is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "请至少勾选一个要接入的工具。",
        ));
    }
    Ok((sel, extra_ids))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn apply_configs(
    ctx: State<'_, AppCtx>,
    tools: Vec<String>,
    acknowledge_drift: bool,
) -> Result<ApplyResult, AppError> {
    let (sel, extra_ids) = tool_selection_from_list(&tools)?;
    apply_inner(ctx.inner(), sel, extra_ids, acknowledge_drift).await
}

async fn apply_inner(
    ctx: &AppCtx,
    tools: ToolSelection,
    extra_ids: Vec<String>,
    acknowledge_drift: bool,
) -> Result<ApplyResult, AppError> {
    let snapshot = ctx.state_snapshot();
    let target = resolve_active_target(ctx)?;
    let mut plan = build_apply_plan(
        tools,
        &target.key,
        &target.model,
        &target.models,
        target.zone,
        &target.base_url,
    )?;

    // 其它工具（Full 能力）写入计划：统一使用 OpenAI 兼容地址（以 /v1 结尾，如 https://api.example.com/v1）
    if !extra_ids.is_empty() {
        let (_, openai_base) = target_config_bases(target.zone, &target.base_url);
        let small = api::pick_small_model(&target.models, &target.model);
        let extras = crate::services::apply::build_extra_plans(
            &extra_ids,
            &target.key,
            &openai_base,
            &target.model,
            &small,
        )?;
        plan.extras = extras;
        plan.extra_key = target.key.to_string();
        plan.extra_base_url = openai_base;
        plan.extra_model = target.model.clone();
    }

    // 外部改动检测：发现漂移先拒绝写入，由前端确认后再带 ack 重试
    let mut drifted = crate::services::apply::drifted_paths(&plan.entries, &snapshot);
    for (_, p, _) in &plan.extras {
        if is_drifted(p, &snapshot.file_snapshots) {
            drifted.push(p.to_string_lossy().to_string());
        }
    }
    if !drifted.is_empty() && !acknowledge_drift {
        return Err(AppError::new(
            "drift",
            "检测到配置文件被其他程序修改过。继续写入会先备份当前文件，并只更新本软件管理的字段，保留你的其它修改。",
        )
        .with_detail(drifted.join("、")));
    }

    let result = {
        let mut guard = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        let r = crate::services::apply::execute(&ctx.data_dir, &plan, &mut guard)?;
        guard.onboarded = true;
        guard.touch();
        save_state(&ctx.data_dir, &guard)?;
        r
    };
    Ok(result)
}

fn build_apply_plan(
    tools: ToolSelection,
    key: &str,
    model: &str,
    models: &[String],
    zone: &str,
    base_url: &str,
) -> Result<crate::services::apply::ApplyPlan, AppError> {
    let paths = crate::services::apply::ConfigPaths {
        claude_settings: paths::claude_settings_path(),
        codex_config: paths::codex_config_path(),
        codex_auth: paths::codex_auth_path(),
    };
    let (claude_base, codex_base) = target_config_bases(zone, base_url);
    crate::services::apply::build_plan(
        &paths,
        &tools,
        key,
        model,
        models,
        &claude_base,
        &codex_base,
    )
}

// ===================== 统一的工具配置状态评估（单一事实来源） =====================
//
// 总览、一键配置、工具检测三处全部消费 `evaluate_tool_statuses` 的结果，
// `get_config_status` 也从同一结果派生，确保三处显示完全一致。

struct EvalContext {
    zone: &'static str,
    key: Option<String>,
    /// OpenAI 兼容地址（以 /v1 结尾）
    openai_base: String,
    claude_base: String,
    codex_base: String,
    model: Option<String>,
    small: Option<String>,
}

fn eval_context(ctx: &AppCtx) -> EvalContext {
    let snapshot = ctx.state_snapshot();
    let zone = normalize_zone(&snapshot.zone);
    let (base_url, key): (String, Option<String>) = if zone == "custom" {
        match active_custom_profile(ctx) {
            Some(p) => {
                let k = ctx
                    .secrets
                    .get(&custom_key_name(&p.id))
                    .ok()
                    .flatten()
                    .filter(|v| !v.trim().is_empty());
                let model = p
                    .current_model
                    .clone()
                    .or_else(|| p.models.first().cloned());
                let (claude_base, codex_base) = target_config_bases(zone, &p.base_url);
                return EvalContext {
                    zone,
                    key: k,
                    openai_base: codex_base.clone(),
                    claude_base,
                    codex_base,
                    small: model.clone(),
                    model,
                };
            }
            None => (String::new(), None),
        }
    } else {
        (http::api_base(), ctx.key().map(|k| k.to_string()))
    };
    let (claude_base, codex_base) = target_config_bases(zone, &base_url);
    let models = snapshot.models.clone();
    let model = snapshot
        .current_model
        .clone()
        .or_else(|| api::pick_default_model(&models, None));
    let small = model
        .as_ref()
        .map(|m| api::pick_small_model(&models, m));
    EvalContext {
        zone,
        key,
        openai_base: codex_base.clone(),
        claude_base,
        codex_base,
        model,
        small,
    }
}

/// 统一评估 14 个工具的安装/配置状态（唯一事实来源）
pub fn evaluate_tool_statuses(ctx: &AppCtx) -> Vec<ToolStatus> {
    let snapshot = ctx.state_snapshot();
    let ec = eval_context(ctx);
    let key_opt = ec.key.as_deref();
    let model = ec.model.clone().unwrap_or_default();
    let defs = crate::services::tools_registry::all_tools();
    let mut out = Vec::new();
    for def in defs {
        let installed_path = def
            .binaries
            .iter()
            .find_map(|b| which::which(b).ok())
            .map(|p| p.to_string_lossy().to_string());
        let installed = installed_path.is_some()
            || def
                .config_dirs
                .iter()
                .any(|d| !d.is_empty() && std::path::Path::new(d).exists());
        let cfg_path = def.config_paths.first().cloned().unwrap_or_default();
        let cfg_dir = def.config_dirs.first().cloned().unwrap_or_default();
        let config_exists = def
            .config_paths
            .iter()
            .any(|p| !p.is_empty() && std::path::Path::new(p).exists());

        let (configured, fields, parse_error, mut note, paths_used): (
            bool,
            Vec<FieldStatus>,
            Option<String>,
            Option<String>,
            Vec<std::path::PathBuf>,
        ) = match def.id.as_str() {
            "claude_code" => {
                let p = paths::claude_settings_path();
                let st = claude::status(
                    &p,
                    key_opt,
                    &ec.claude_base,
                    ec.model.as_deref(),
                    ec.small.as_deref(),
                );
                (st.configured, st.fields, st.parse_error, None, vec![p])
            }
            "codex" => {
                let cfg = paths::codex_config_path();
                let auth = paths::codex_auth_path();
                let st = codex::status(&cfg, &auth, key_opt, &ec.codex_base, ec.model.as_deref());
                (st.configured, st.fields, st.parse_error, None, vec![cfg, auth])
            }
            "claude_desktop" => match paths::claude_desktop_config_path() {
                Some(p) => {
                    let c = extra::check_claude_desktop(&p, &ec.openai_base, key_opt, &model);
                    (c.configured, c.fields, c.parse_error, c.note, vec![p])
                }
                None => (false, vec![], None, Some("无法定位配置目录（缺少 APPDATA）".into()), vec![]),
            },
            "gemini_cli" => {
                let s = paths::gemini_settings_path();
                let e = paths::gemini_env_path();
                let c = extra::check_gemini(&s, &e, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![s, e])
            }
            "grok_build" => {
                let p = paths::grok_config_path();
                let c = extra::check_grok(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "opencode" => {
                let p = paths::opencode_config_path();
                let c = extra::check_opencode(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "openclaw" => {
                let p = paths::openclaw_config_path();
                let c = extra::check_openclaw(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "hermes" => match paths::hermes_config_path() {
                Some(p) => {
                    let c = extra::check_hermes(&p, &ec.openai_base, key_opt, &model);
                    (c.configured, c.fields, c.parse_error, c.note, vec![p])
                }
                None => (false, vec![], None, Some("无法定位配置目录（缺少 LOCALAPPDATA）".into()), vec![]),
            },
            "kimi_code" => {
                let p = paths::kimi_config_path();
                let c = extra::check_kimi(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "dsh" => {
                let p = paths::dsh_settings_path();
                let c = extra::check_dsh(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "zcode" => {
                let p = paths::zcode_provider_config_path();
                let c = extra::check_zcode(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "pi" => {
                let m = paths::pi_models_path();
                let s = paths::pi_settings_path();
                let c = extra::check_pi(&m, &s, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![m, s])
            }
            "minimax_code" => {
                let p = paths::minimax_config_path();
                let c = extra::check_minimax(&p, &ec.openai_base, key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            "antigravity" => {
                let p = paths::antigravity_settings_path();
                let c = extra::check_antigravity(&p, &extra::root_url(&ec.openai_base), key_opt, &model);
                (c.configured, c.fields, c.parse_error, c.note, vec![p])
            }
            _ => (false, vec![], None, None, vec![]),
        };

        let drift = paths_used
            .iter()
            .any(|p| is_drifted(p, &snapshot.file_snapshots));
        let status = if !installed && !config_exists {
            "not_installed".to_string()
        } else if configured {
            if ec.zone == "custom" {
                "configured_custom".to_string()
            } else {
                "configured_official".to_string()
            }
        } else {
            "installed_unconfigured".to_string()
        };
        if note.is_none() && config_exists && !configured && parse_error.is_none() {
            note = Some("配置文件已存在，但未通过当前生效区校验（地址/密钥/模型不一致或仍有旧服务商残留）".into());
        }
        out.push(ToolStatus {
            id: def.id.clone(),
            name: def.name.clone(),
            purpose: def.purpose.clone(),
            icon: def.icon.clone(),
            accent: def.accent.clone(),
            status,
            can_configure: def.supports_apply,
            supports_apply: def.supports_apply,
            config_path: cfg_path,
            config_paths: def.config_paths.clone(),
            config_dir: cfg_dir,
            config_exists,
            installed,
            installed_path,
            version: None,
            drift,
            parse_error,
            configured,
            source_zone: if configured { ec.zone.to_string() } else { "none".to_string() },
            note,
            install_commands: def
                .install_commands
                .iter()
                .map(|c| InstallCommand {
                    label: c.label.clone(),
                    command: c.command.clone(),
                })
                .collect(),
            fields,
        });
    }
    out
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_config_status(
    ctx: State<'_, AppCtx>,
) -> Result<Vec<ConfigFileStatus>, AppError> {
    let ctx = ctx.inner();
    let statuses = evaluate_tool_statuses(ctx);
    let mut out = Vec::new();
    for id in ["claude_code", "codex"] {
        if let Some(s) = statuses.iter().find(|t| t.id == id) {
            out.push(ConfigFileStatus {
                tool: s.id.clone(),
                path: s.config_path.clone(),
                exists: s.config_exists,
                configured: s.configured,
                drift: s.drift,
                parse_error: s.parse_error.clone(),
                fields: s.fields.clone(),
            });
        }
    }
    Ok(out)
}

// ===================== 连接测试 / 工具检测 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn test_connection(ctx: State<'_, AppCtx>) -> Result<ConnectionTestResult, AppError> {
    let ctx = ctx.inner();
    let target = resolve_active_target(ctx)?;
    if target.zone == "custom" {
        let (res, models) = custom::run_test(&target.base_url, &target.key).await;
        if let Some(ms) = models {
            if let Some(id) = ctx.state_snapshot().custom_active_id {
                let _ = upsert_profile_models(ctx, &id, ms);
            }
        }
        return Ok(res);
    }
    Ok(account::run(&target.key).await)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_line_status(ctx: State<'_, AppCtx>) -> Result<LineStatus, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    let zone = normalize_zone(&snapshot.zone);
    if zone == "custom" {
        let Some(profile) = active_custom_profile(ctx) else {
            return Ok(LineStatus {
                zone: "custom".into(),
                configured: false,
                connected: false,
                active_line: "none".into(),
                primary: LineProbe::default(),
                fallback: None,
                message: Some("尚未选择我的接口配置".into()),
            });
        };
        let key = ctx
            .secrets
            .get(&custom_key_name(&profile.id))?
            .filter(|k| !k.trim().is_empty());
        let Some(key) = key else {
            return Ok(LineStatus {
                zone: "custom".into(),
                configured: false,
                connected: false,
                active_line: "none".into(),
                primary: LineProbe {
                    url: profile.base_url.clone(),
                    ..Default::default()
                },
                fallback: None,
                message: Some("该自定义接口还没有保存密钥".into()),
            });
        };
        let p1 = custom::probe_custom(&profile.base_url, &key).await;
        let connected = p1.ok;
        let message = if connected {
            None
        } else {
            Some(
                p1.error
                    .clone()
                    .unwrap_or_else(|| "自定义接口连接失败".into()),
            )
        };
        return Ok(LineStatus {
            zone: "custom".into(),
            configured: true,
            connected,
            active_line: if connected { "custom".into() } else { "none".into() },
            primary: p1,
            fallback: None,
            message,
        });
    }

    let Some(key) = ctx.key() else {
        return Ok(LineStatus {
            zone: "official".into(),
            configured: false,
            connected: false,
            active_line: "none".into(),
            primary: LineProbe::default(),
            fallback: None,
            message: Some("尚未接入极衡官方".into()),
        });
    };
    let primary_base = http::api_base_for(&http::Line::Primary);
    let fallback_base = http::api_base_for(&http::Line::Fallback);
    let (p1, p2) = account::probe_official_lines(&primary_base, &fallback_base, &key).await;
    let (active, connected, message) = if p1.ok {
        http::set_active_line(http::Line::Primary);
        ("primary".to_string(), true, None)
    } else if p2.ok {
        http::set_active_line(http::Line::Fallback);
        ("fallback".to_string(), true, None)
    } else {
        (
            "none".to_string(),
            false,
            Some("主线路与备用线路均不可用".to_string()),
        )
    };
    Ok(LineStatus {
        zone: "official".into(),
        configured: true,
        connected,
        active_line: active,
        primary: p1,
        fallback: Some(p2),
        message,
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn detect_tools() -> Result<Vec<ToolInfo>, AppError> {
    tauri::async_runtime::spawn_blocking(tool_detect::detect_all)
        .await
        .map_err(|e| AppError::new("internal", format!("检测工具失败：{e}")))
}

/// v1.0.7：全部工具的注册表元数据（供界面图标化列表渲染，配置驱动）
#[tauri::command(rename_all = "snake_case")]
pub async fn list_tool_defs() -> Result<Vec<crate::services::tools_registry::ToolDef>, AppError> {
    Ok(crate::services::tools_registry::all_tools())
}

/// v1.0.7：检测某个工具是否安装（命令是否在 PATH / 配置目录是否存在）
#[tauri::command(rename_all = "snake_case")]
pub async fn probe_tool(id: String) -> Result<ToolInfo, AppError> {
    let defs = crate::services::tools_registry::all_tools();
    let def = defs
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| AppError::new("not_found", format!("未知工具：{id}")))?;
    let installed = def
        .binaries
        .iter()
        .any(|b| which::which(b).is_ok())
        || def.config_dirs.iter().any(|d| !d.is_empty() && std::path::Path::new(d).exists());
    Ok(ToolInfo {
        id: def.id.clone(),
        name: def.name.clone(),
        installed,
        path: None,
        version: None,
        config_dir_exists: def
            .config_dirs
            .iter()
            .any(|d| !d.is_empty() && std::path::Path::new(d).exists()),
        install_commands: def
            .install_commands
            .iter()
            .map(|c| crate::models::InstallCommand {
                label: c.label.clone(),
                command: c.command.clone(),
            })
            .collect(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn run_install(tool_id: String) -> Result<(), AppError> {
    tool_detect::run_install(&tool_id)
}

// ===================== 备份 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn list_backups(ctx: State<'_, AppCtx>) -> Result<Vec<BackupManifest>, AppError> {
    Ok(backup::list_backups(&ctx.data_dir))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn restore_backup(
    ctx: State<'_, AppCtx>,
    id: String,
    remove_created: bool,
) -> Result<RestoreResult, AppError> {
    let ctx = ctx.inner();
    let result = backup::restore_backup(&ctx.data_dir, &id, remove_created)?;
    // Antigravity：若还原的备份里包含环境变量备份文件，同步还原用户环境变量（GEMINI_API_KEY / GOOGLE_GEMINI_BASE_URL）
    let env_backup_path = paths::antigravity_env_backup_path().to_string_lossy().to_string();
    for f in &result.files {
        if f.path == env_backup_path {
            if let Ok(Some(text)) = read_text_optional(std::path::Path::new(&env_backup_path)) {
                extra::restore_antigravity_env_from_backup(&text);
            }
        }
    }
    let restored_paths: Vec<String> = result.files.iter().map(|f| f.path.clone()).collect();
    ctx.update_state(|s| {
        for p in &restored_paths {
            s.file_snapshots.remove(p);
        }
    })?;
    Ok(result)
}

// ===================== 技能库 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn list_skills(ctx: State<'_, AppCtx>) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let manifest = ctx.state_snapshot().skills_manifest;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn install_skill(
    ctx: State<'_, AppCtx>,
    slug: String,
) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let mut manifest = ctx.state_snapshot().skills_manifest;
    skills::install(&ctx.resource_dir, &slug, &mut manifest)?;
    let m2 = manifest.clone();
    ctx.update_state(|s| s.skills_manifest = m2)?;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_skill_enabled(
    ctx: State<'_, AppCtx>,
    slug: String,
    enabled: bool,
) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let mut manifest = ctx.state_snapshot().skills_manifest;
    skills::set_enabled(&slug, enabled, &mut manifest)?;
    let m2 = manifest.clone();
    ctx.update_state(|s| s.skills_manifest = m2)?;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn uninstall_skill(
    ctx: State<'_, AppCtx>,
    slug: String,
) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let mut manifest = ctx.state_snapshot().skills_manifest;
    skills::uninstall(&slug, &mut manifest)?;
    let m2 = manifest.clone();
    ctx.update_state(|s| s.skills_manifest = m2)?;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

// ===================== MCP =====================

fn read_mcp_texts() -> (Option<String>, Option<String>) {
    let claude_text = read_text_optional(&paths::claude_global_json_path())
        .ok()
        .flatten();
    let codex_text = read_text_optional(&paths::codex_config_path())
        .ok()
        .flatten();
    (claude_text, codex_text)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_mcp(ctx: State<'_, AppCtx>) -> Result<Vec<McpView>, AppError> {
    let ctx = ctx.inner();
    let (claude_text, codex_text) = read_mcp_texts();
    let custom = ctx.state_snapshot().custom_mcp;
    Ok(mcp::list(
        &ctx.resource_dir,
        &custom,
        claude_text.as_deref(),
        codex_text.as_deref(),
    ))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_mcp(
    ctx: State<'_, AppCtx>,
    id: String,
    target: String,
    enabled: bool,
) -> Result<Vec<McpView>, AppError> {
    let ctx = ctx.inner();
    if target != "claude" && target != "codex" {
        return Err(AppError::new("unsupported", "不支持的目标工具。"));
    }
    let snapshot = ctx.state_snapshot();
    let (preset, _builtin) = mcp::resolve_def(&ctx.resource_dir, &id, &snapshot.custom_mcp)?;
    let managed = snapshot
        .mcp_managed
        .get(&id)
        .map(|v| v.iter().any(|t| t == &target))
        .unwrap_or(false);

    let (path, new_content) = if target == "claude" {
        let path = paths::claude_global_json_path();
        let existing = read_text_optional(&path)?;
        let content = mcp::render_claude(
            &path,
            existing.as_deref(),
            &preset,
            &ctx.home_dir,
            enabled,
            managed,
        )?;
        (path, content)
    } else {
        let path = paths::codex_config_path();
        let existing = read_text_optional(&path)?;
        let content = mcp::render_codex(
            &path,
            existing.as_deref(),
            &preset,
            &ctx.home_dir,
            enabled,
            managed,
        )?;
        (path, content)
    };

    let existing_now = read_text_optional(&path)?;
    let changed = match (&existing_now, new_content.trim().is_empty()) {
        (None, true) => false,
        (Some(old), _) => old != &new_content,
        (None, false) => true,
    };

    if changed {
        // 改配置前先备份
        let _ = backup::create_backup(&ctx.data_dir, "mcp-config", &[path.clone()])?;
        atomic_write(&path, new_content.as_bytes())?;
        let digest = sha256_hex(new_content.as_bytes());
        let now = crate::services::fsutil::now_iso();
        let path_str = path.to_string_lossy().to_string();
        ctx.update_state(|s| {
            s.file_snapshots.insert(
                path_str.clone(),
                FileSnapshot {
                    sha256: digest.clone(),
                    written_at: now.clone(),
                },
            );
        })?;
    }

    let id2 = id.clone();
    let target2 = target.clone();
    ctx.update_state(|s| {
        let entry = s.mcp_managed.entry(id2).or_default();
        if enabled {
            if !entry.iter().any(|t| t == &target2) {
                entry.push(target2);
            }
        } else {
            entry.retain(|t| t != &target2);
        }
    })?;

    let (claude_text, codex_text) = read_mcp_texts();
    let custom = ctx.state_snapshot().custom_mcp;
    Ok(mcp::list(
        &ctx.resource_dir,
        &custom,
        claude_text.as_deref(),
        codex_text.as_deref(),
    ))
}

// ===================== 自定义技能 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn add_skill_custom(
    ctx: State<'_, AppCtx>,
    name: String,
    content: String,
    targets: Vec<String>,
) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let mut manifest = ctx.state_snapshot().skills_manifest;
    skills::install_custom(&name, &content, &targets, &mut manifest)?;
    let m2 = manifest.clone();
    ctx.update_state(|s| s.skills_manifest = m2)?;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_skill_file(
    ctx: State<'_, AppCtx>,
    file_name: String,
    data: Vec<u8>,
    targets: Vec<String>,
) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let mut manifest = ctx.state_snapshot().skills_manifest;
    skills::install_from_file_bytes(&file_name, &data, &targets, &mut manifest)?;
    let m2 = manifest.clone();
    ctx.update_state(|s| s.skills_manifest = m2)?;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_skill_url(
    ctx: State<'_, AppCtx>,
    url: String,
    targets: Vec<String>,
) -> Result<Vec<SkillView>, AppError> {
    let ctx = ctx.inner();
    let content = skills::fetch_skill_from_url(&url).await?;
    let mut manifest = ctx.state_snapshot().skills_manifest;
    skills::install_custom("", &content, &targets, &mut manifest)?;
    let m2 = manifest.clone();
    ctx.update_state(|s| s.skills_manifest = m2)?;
    Ok(skills::list(&ctx.resource_dir, &manifest))
}

// ===================== 自定义 MCP =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn parse_mcp_config(text: String) -> Result<Vec<ParsedMcp>, AppError> {
    mcp::parse_mcp_config(&text)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_mcp_connection(
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
) -> Result<TestMcpResult, AppError> {
    tauri::async_runtime::spawn_blocking(move || mcp::test_connection(&command, &args, &env))
        .await
        .map_err(|e| AppError::new("internal", format!("测试连接失败：{e}")))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_mcp(
    ctx: State<'_, AppCtx>,
    name: String,
    description: String,
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    targets: Vec<String>,
) -> Result<Vec<McpView>, AppError> {
    let ctx = ctx.inner();
    let name = name.trim().to_string();
    let command = command.trim().to_string();
    if name.is_empty() {
        return Err(AppError::new("invalid_input", "请填写 MCP 名称。"));
    }
    if command.is_empty() {
        return Err(AppError::new("invalid_input", "请填写启动命令。"));
    }
    let mut valid_targets: Vec<String> = Vec::new();
    for target in &targets {
        if target == "claude" || target == "codex" {
            if !valid_targets.contains(target) {
                valid_targets.push(target.clone());
            }
        } else {
            return Err(AppError::new("unsupported", "不支持写入该目标工具。"));
        }
    }
    if valid_targets.is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "请至少选择一个写入目标（Claude Code 或 Codex）。",
        ));
    }

    let snapshot = ctx.state_snapshot();
    let mut ids: Vec<String> = mcp::load_presets(&ctx.resource_dir)
        .into_iter()
        .map(|p| p.id)
        .collect();
    ids.extend(snapshot.custom_mcp.keys().cloned());
    let id = mcp::slugify_id(&name, &ids);
    let preset = mcp::McpPreset {
        id: id.clone(),
        name: name.clone(),
        description: description.trim().to_string(),
        command,
        args,
        env,
    };

    // 先在内存里算出所有目标文件的新内容，任何解析失败都不落盘
    let mut writes: Vec<(std::path::PathBuf, String)> = Vec::new();
    for target in &valid_targets {
        if target == "claude" {
            let path = paths::claude_global_json_path();
            let existing = read_text_optional(&path)?;
            let content =
                mcp::render_claude(&path, existing.as_deref(), &preset, &ctx.home_dir, true, false)?;
            writes.push((path, content));
        } else {
            let path = paths::codex_config_path();
            let existing = read_text_optional(&path)?;
            let content =
                mcp::render_codex(&path, existing.as_deref(), &preset, &ctx.home_dir, true, false)?;
            writes.push((path, content));
        }
    }
    let target_paths: Vec<std::path::PathBuf> = writes.iter().map(|(p, _)| p.clone()).collect();
    let _ = backup::create_backup(&ctx.data_dir, "mcp-config", &target_paths)?;
    let now = crate::services::fsutil::now_iso();
    for (path, content) in &writes {
        atomic_write(path, content.as_bytes())?;
        let digest = sha256_hex(content.as_bytes());
        let path_str = path.to_string_lossy().to_string();
        let now2 = now.clone();
        ctx.update_state(|s| {
            s.file_snapshots.insert(
                path_str.clone(),
                FileSnapshot {
                    sha256: digest.clone(),
                    written_at: now2.clone(),
                },
            );
        })?;
    }
    let custom_def = crate::state::CustomMcp {
        name: name.clone(),
        description: Some(description.trim().to_string()),
        command: preset.command.clone(),
        args: preset.args.clone(),
        env: preset.env.clone(),
    };
    let id_for_state = id.clone();
    let targets_for_state = valid_targets.clone();
    ctx.update_state(|s| {
        s.custom_mcp.insert(id_for_state.clone(), custom_def);
        s.mcp_managed
            .insert(id_for_state.clone(), targets_for_state.clone());
    })?;

    let (claude_text, codex_text) = read_mcp_texts();
    let custom = ctx.state_snapshot().custom_mcp;
    Ok(mcp::list(
        &ctx.resource_dir,
        &custom,
        claude_text.as_deref(),
        codex_text.as_deref(),
    ))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_custom_mcp(
    ctx: State<'_, AppCtx>,
    id: String,
) -> Result<Vec<McpView>, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if !snapshot.custom_mcp.contains_key(&id) {
        return Err(AppError::new("not_found", "找不到该自定义 MCP。"));
    }
    let (preset, _) = mcp::resolve_def(&ctx.resource_dir, &id, &snapshot.custom_mcp)?;
    let managed_targets = snapshot.mcp_managed.get(&id).cloned().unwrap_or_default();
    let mut writes: Vec<(std::path::PathBuf, String)> = Vec::new();
    for target in &managed_targets {
        if target == "claude" {
            let path = paths::claude_global_json_path();
            let existing = read_text_optional(&path)?;
            let content =
                mcp::render_claude(&path, existing.as_deref(), &preset, &ctx.home_dir, false, true)?;
            writes.push((path, content));
        } else if target == "codex" {
            let path = paths::codex_config_path();
            let existing = read_text_optional(&path)?;
            let content =
                mcp::render_codex(&path, existing.as_deref(), &preset, &ctx.home_dir, false, true)?;
            writes.push((path, content));
        }
    }
    if !writes.is_empty() {
        let paths_vec: Vec<std::path::PathBuf> = writes.iter().map(|(p, _)| p.clone()).collect();
        let _ = backup::create_backup(&ctx.data_dir, "mcp-config", &paths_vec)?;
        let now = crate::services::fsutil::now_iso();
        for (path, content) in &writes {
            atomic_write(path, content.as_bytes())?;
            let digest = sha256_hex(content.as_bytes());
            let path_str = path.to_string_lossy().to_string();
            let now2 = now.clone();
            ctx.update_state(|s| {
                s.file_snapshots.insert(
                    path_str.clone(),
                    FileSnapshot {
                        sha256: digest.clone(),
                        written_at: now2.clone(),
                    },
                );
            })?;
        }
    }
    let id2 = id.clone();
    ctx.update_state(|s| {
        s.custom_mcp.remove(&id2);
        s.mcp_managed.remove(&id2);
    })?;
    let (claude_text, codex_text) = read_mcp_texts();
    let custom = ctx.state_snapshot().custom_mcp;
    Ok(mcp::list(
        &ctx.resource_dir,
        &custom,
        claude_text.as_deref(),
        codex_text.as_deref(),
    ))
}

// ===================== 智能客服 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn chat_support(
    ctx: State<'_, AppCtx>,
    messages: Vec<ChatMessage>,
) -> Result<ChatReply, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        return Err(AppError::new(
            "custom_zone",
            "自定义接口模式不使用极衡官方智能客服，请切换到「极衡官方」后使用。",
        ));
    }
    let key = ctx
        .key()
        .ok_or_else(|| AppError::not_ready("还没有可用的密钥，请先完成密钥接入后再使用智能客服。"))?;
    let models = snapshot.models.clone();
    if models.is_empty() {
        return Err(AppError::not_ready(
            "当前分组还没有可用模型，请先到「分组与模型」刷新模型列表。",
        ));
    }
    let token_opt = if snapshot.auth_mode.as_deref() == Some("account") {
        ctx.secrets
            .get(KEY_ACCESS_TOKEN)?
            .filter(|t| !t.is_empty())
    } else {
        None
    };
    let catalog = match token_opt {
        Some(_) => match with_session(ctx, |tok| async move {
            api::fetch_model_catalog(Some(&tok)).await
        })
        .await
        {
            Ok(c) => Some(c),
            Err(_) => api::fetch_model_catalog(None).await.ok(),
        },
        None => api::fetch_model_catalog(None).await.ok(),
    };
    let configured = remote_config::support_model();
    let model = support::pick_support_model(configured.as_deref(), &models, catalog.as_ref())
        .ok_or_else(|| AppError::not_ready("当前分组没有可用模型，无法使用智能客服。"))?;
    support::chat(&key, &model, &messages).await
}

// ===================== 模型目录 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn get_model_catalog(ctx: State<'_, AppCtx>) -> Result<ModelCatalog, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        return Ok(ModelCatalog {
            source: "custom".into(),
            groups: vec![],
        });
    }
    let has_session = ctx
        .secrets
        .get(KEY_ACCESS_TOKEN)?
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    if has_session {
        match with_session(ctx, |tok| async move {
            api::fetch_model_catalog(Some(&tok)).await
        })
        .await
        {
            Ok(c) => Ok(c),
            Err(_) => api::fetch_model_catalog(None).await,
        }
    } else {
        api::fetch_model_catalog(None).await
    }
}

// ===================== 远程配置 / 安全状态 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn get_remote_config() -> Result<RemoteConfigView, AppError> {
    Ok(remote_config_view())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh_remote_config(ctx: State<'_, AppCtx>) -> Result<RemoteConfigView, AppError> {
    let ctx = ctx.inner();
    let _ = remote_config::fetch_and_apply(&ctx.data_dir).await?;
    Ok(remote_config_view())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn report_frontend_integrity(
    ctx: State<'_, AppCtx>,
    hashes: BTreeMap<String, String>,
) -> Result<bool, AppError> {
    let ctx = ctx.inner();
    let ok = integrity::verify_reported(&hashes);
    ctx.integrity_ok
        .store(ok, std::sync::atomic::Ordering::Relaxed);
    if !ok {
        security::log_security(&ctx.data_dir, "frontend asset integrity check failed");
    }
    Ok(ok)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_security_status(ctx: State<'_, AppCtx>) -> Result<SecurityStatus, AppError> {
    let ctx = ctx.inner();
    let anti_enabled = remote_config::anti_debug_enabled();
    let debugger_detected = anti_enabled && security::anti_debug_detected();
    if debugger_detected {
        security::log_security(&ctx.data_dir, "debugger detected at runtime");
    }
    let exe_sha256 = integrity::exe_sha256();
    let mut warning: Option<String> = None;
    if debugger_detected {
        warning = Some("检测到调试器运行环境，部分安全功能已降级。".into());
    }
    if let Some(expected) = remote_config::snapshot().expected_exe_sha256 {
        if !expected.trim().is_empty() && !exe_sha256.eq_ignore_ascii_case(expected.trim()) {
            warning = Some("客户端文件校验不一致，请重新安装官方版本。".into());
        }
    }
    let integrity_ok = ctx
        .integrity_ok
        .load(std::sync::atomic::Ordering::Relaxed);
    if !integrity_ok {
        warning = Some("前端资源完整性校验失败，客户端可能被篡改，请重新安装。".into());
    }
    Ok(SecurityStatus {
        debugger_detected,
        anti_debug_enabled: anti_enabled,
        pinning_active: http::pinning_active(),
        local_encryption: true,
        integrity_ok,
        exe_sha256,
        warning,
    })
}

// ===================== 余额 / 目录 =====================

#[tauri::command(rename_all = "snake_case")]
pub async fn get_account_overview(ctx: State<'_, AppCtx>) -> Result<AccountOverview, AppError> {
    let ctx = ctx.inner();
    let snapshot = ctx.state_snapshot();
    if normalize_zone(&snapshot.zone) == "custom" {
        return Ok(AccountOverview {
            status: "custom_zone".into(),
            note: "当前为「我的接口」自定义模式，不显示极衡官方余额与用量。".into(),
            ..Default::default()
        });
    }
    let mut has_session = ctx
        .secrets
        .get(KEY_ACCESS_TOKEN)?
        .map(|t| !t.trim().is_empty())
        .unwrap_or(false);
    // 与 with_session 一致：访问令牌缺失但还有刷新令牌时，先尝试续期，避免误判为“需重新登录”
    if !has_session && snapshot.auth_mode.as_deref() == Some("account") {
        let has_refresh = ctx
            .secrets
            .get(KEY_REFRESH_TOKEN)?
            .map(|r| !r.trim().is_empty())
            .unwrap_or(false);
        if has_refresh && try_refresh_session(ctx).await {
            has_session = true;
        }
    }
    if snapshot.auth_mode.as_deref() == Some("account") && has_session {
        match with_session(ctx, |tok| async move {
            api::fetch_account_overview(&tok).await
        })
        .await
        {
            Ok(ov) => Ok(ov),
            Err(e) if e.kind == "session_expired" => {
                mark_session_expired(ctx);
                Ok(AccountOverview {
                    status: "session_expired".into(),
                    note: "登录状态已过期，请点击「重新登录」重新验证账号；也可以改用粘贴密钥接入。".into(),
                    ..Default::default()
                })
            }
            Err(e) => Ok(AccountOverview {
                status: "error".into(),
                note: format!("读取余额与用量失败：{}", e.message),
                ..Default::default()
            }),
        }
    } else if let Some(key) = ctx.key() {
        match api::fetch_key_account_overview(&key).await {
            Ok(ov) => Ok(ov),
            Err(e) if e.kind == "endpoint_unavailable" => Ok(AccountOverview {
                status: "need_login".into(),
                note: "站点暂未提供密钥级余额接口，粘贴密钥模式无法读取余额与用量；请使用账号登录查看余额，或到控制台查看用量。".into(),
                ..Default::default()
            }),
            Err(e) => Ok(AccountOverview {
                status: "error".into(),
                note: format!("读取余额与用量失败：{}", e.message),
                ..Default::default()
            }),
        }
    } else {
        Ok(AccountOverview {
            status: "not_connected".into(),
            note: "尚未接入极衡官方账号或密钥。".into(),
            ..Default::default()
        })
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn open_folder(ctx: State<'_, AppCtx>) -> Result<(), AppError> {
    let dir = ctx.data_dir.clone();
    let _ = fs::create_dir_all(&dir);
    open_in_explorer(&dir)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn open_backup_folder(ctx: State<'_, AppCtx>, id: String) -> Result<(), AppError> {
    let dir = backup::backup_dir(&ctx.data_dir, &id)?;
    if !dir.exists() {
        return Err(AppError::new("not_found", "找不到该备份目录。"));
    }
    open_in_explorer(&dir)
}

fn open_in_explorer(dir: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "windows")]
    {
        use crate::services::proc::NoWindowExt;
        std::process::Command::new("explorer")
            .arg(dir)
            .detached()
            .spawn()
            .map_err(|e| AppError::io("无法打开资源管理器", e))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
        Err(AppError::new("unsupported", "当前系统暂不支持直接打开目录。"))
    }
}

// ===================== 登录态同步：打开网页控制台 / 手动刷新会话 =====================

/// 申请一次性免登票据并返回打开网页控制台的地址。
/// 站点若未提供票据接口（404/501），返回 `ticket_unsupported=true` 与普通控制台地址，
/// 由前端如实说明「当前站点暂不支持免登，已打开普通控制台」。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleLaunch {
    pub ok: bool,
    /// 最终要打开的地址（普通地址或带一次性票据的地址）
    pub url: String,
    /// 是否成功带上免登票据
    pub sso: bool,
    /// 说明：失败原因/替代方案
    pub message: String,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn build_console_launch(ctx: State<'_, AppCtx>) -> Result<ConsoleLaunch, AppError> {
    let ctx = ctx.inner();
    let base = http::console_base();
    // 无会话时直接给普通控制台地址
    let has_session = ctx
        .secrets
        .get(KEY_ACCESS_TOKEN)?
        .filter(|t| !t.is_empty())
        .is_some();
    if !has_session {
        return Ok(ConsoleLaunch {
            ok: true,
            url: base,
            sso: false,
            message: "未登录，已打开普通控制台地址。".into(),
        });
    }

    // 尝试让令牌新鲜一点
    let access = match ctx.secrets.get(KEY_ACCESS_TOKEN)? {
        Some(t) if !t.is_empty() => t,
        _ => String::new(),
    };

    // 1) 用当前登录态的 access token 换取一次性票据（站点一次性票据接口：POST /api/v1/auth/console-ticket）
    let ticket = api::create_console_ticket(&access).await;
    match ticket {
        Ok(t) => {
            let sep = if base.contains('?') { '&' } else { '?' };
            let url = format!("{base}{sep}apexlink_ticket={}", urlencoding_encode(&t));
            Ok(ConsoleLaunch {
                ok: true,
                url,
                sso: true,
                message: "已携带一次性短时效登录票据，免登直达控制台。".into(),
            })
        }
        Err(e) if e.kind == "ticket_unsupported" => {
            // 站点尚未开放一次性票据：如实说明，不假装同步
            Ok(ConsoleLaunch {
                ok: true,
                url: base,
                sso: false,
                message: "当前站点暂未开放「一次性免登票据」接口（/api/v1/auth/console-ticket），因此无法免登直达；已为你打开普通控制台地址，登录状态仍与助手共用同一账号体系（余额/分组/令牌在两端同源）。".into(),
            })
        }
        Err(e) => Ok(ConsoleLaunch {
            ok: true,
            url: base,
            sso: false,
            message: format!("获取一次性免登票据失败（{}），已打开普通控制台地址。", e.message),
        }),
    }
}

/// 超简单 URL 编码（票据为 base64url/hex 字符集，通常无需编码，这里保守处理）
fn urlencoding_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[tauri::command(rename_all = "snake_case")]
pub async fn refresh_session_now(ctx: State<'_, AppCtx>) -> Result<bool, AppError> {
    let ctx = ctx.inner();
    Ok(try_refresh_session(ctx).await)
}

// ===================== v1.0.7：多工具状态总览 =====================

/// 汇总全部工具的安装/配置状态（单一事实来源：与 get_config_status / 总览 / 一键配置一致）
#[tauri::command(rename_all = "snake_case")]
pub async fn get_tool_statuses(ctx: State<'_, AppCtx>) -> Result<Vec<ToolStatus>, AppError> {
    Ok(evaluate_tool_statuses(ctx.inner()))
}
/// 启动时静默续期：仅在“有刷新令牌”时尝试，结果只影响过期标记，不打扰用户。
/// 返回 true = 续期成功；false = 无刷新令牌或刷新失败（由界面按实际情况提示）。
pub async fn startup_refresh_session(ctx: &AppCtx) -> bool {
    let has_refresh = ctx
        .secrets
        .get(KEY_REFRESH_TOKEN)
        .ok()
        .flatten()
        .map(|r| !r.trim().is_empty())
        .unwrap_or(false);
    if !has_refresh {
        return false;
    }
    try_refresh_session(ctx).await
}
