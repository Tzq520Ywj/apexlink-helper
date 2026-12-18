pub mod brand;
pub mod commands;
pub mod error;
pub mod models;
pub mod services;
pub mod state;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use tauri::Manager;

use error::AppError;
use services::remote_config;
use services::secret_store::{create_secret_store, SecretStore, KEY_ACCESS_TOKEN, KEY_API_KEY};
use state::{load_state, save_state, AppState, StateView};

pub struct AppCtx {
    pub data_dir: PathBuf,
    pub home_dir: PathBuf,
    pub resource_dir: PathBuf,
    pub state: Mutex<AppState>,
    pub secrets: Box<dyn SecretStore>,
    pub integrity_ok: AtomicBool,
}

impl AppCtx {
    pub fn state_snapshot(&self) -> AppState {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn update_state<F: FnOnce(&mut AppState)>(&self, f: F) -> Result<AppState, AppError> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard);
        guard.touch();
        save_state(&self.data_dir, &guard)?;
        Ok(guard.clone())
    }

    /// 取出密钥时使用 Zeroizing，离开作用域后自动清零内存
    pub fn key(&self) -> Option<zeroize::Zeroizing<String>> {
        self.secrets
            .get(KEY_API_KEY)
            .ok()
            .flatten()
            .map(zeroize::Zeroizing::new)
            .filter(|k| !k.trim().is_empty())
    }

    pub fn has_session(&self) -> bool {
        self.secrets
            .get(KEY_ACCESS_TOKEN)
            .ok()
            .flatten()
            .map(|t| !t.is_empty())
            .unwrap_or(false)
    }

    pub fn state_view(&self) -> StateView {
        let s = self.state_snapshot();
        let custom_zone = s.zone == "custom";
        // 「我的接口」区生效时，对外只暴露当前自定义配置的模型/密钥信息，
        // 官方区的字段原样保留在 state 中，切回「极衡官方」后恢复。
        let active = if custom_zone {
            s.custom_active_id
                .as_deref()
                .and_then(|id| s.custom_profiles.iter().find(|p| p.id == id))
        } else {
            None
        };
        let custom_has_key = active
            .map(|p| {
                self.secrets
                    .get(&format!("custom_api_key:{}", p.id))
                    .ok()
                    .flatten()
                    .map(|k| !k.trim().is_empty())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        let (key_masked, current_group, current_model, models, has_key) = if custom_zone {
            let key_masked = active.and_then(|p| {
                if p.key_masked.trim().is_empty() {
                    None
                } else {
                    Some(p.key_masked.clone())
                }
            });
            let models = active.map(|p| p.models.clone()).unwrap_or_default();
            let current_model = active.and_then(|p| {
                p.current_model
                    .clone()
                    .or_else(|| p.models.first().cloned())
            });
            (key_masked, None, current_model, models, custom_has_key)
        } else {
            (
                s.key_masked,
                s.current_group,
                s.current_model,
                s.models,
                self.key().is_some(),
            )
        };
        // 官方登录态是否失效：标记位，或处于账号登录模式但访问令牌已不存在
        let session_expired = s.official_session_expired
            || (s.auth_mode.as_deref() == Some("account")
                && s.account_email.is_some()
                && !self.has_session());
        StateView {
            onboarded: s.onboarded,
            auth_mode: s.auth_mode,
            account_email: s.account_email,
            account_user_id: s.account_user_id,
            key_id: s.key_id,
            key_name: s.key_name,
            key_masked,
            current_group,
            current_model,
            models,
            tools: s.tools,
            has_session: self.has_session(),
            has_key,
            zone: if custom_zone { "custom".to_string() } else { "official".to_string() },
            custom_profiles: s.custom_profiles,
            custom_active_id: s.custom_active_id,
            session_expired,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

pub fn run() {
    let data_dir = services::paths::data_dir();
    let home_dir = services::paths::home_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let secrets = create_secret_store(&data_dir);
    // 必须先初始化本地加密主密钥，再读取加密的 state.json
    let _ = services::crypto::init_with_secrets(secrets.as_ref());
    let app_state = load_state(&data_dir);

    // 品牌配置缺项告警（build.rs 生成空字符串时定位用，不阻断启动）
    let missing_brand = brand::missing_fields();
    if !missing_brand.is_empty() {
        services::security::log_security(
            &data_dir,
            &format!("brand config missing fields: {}", missing_brand.join(", ")),
        );
    }

    // 启动时恢复远程签名配置（缓存解密 + 验签 + 防回滚）
    remote_config::init_from_cache(&data_dir);

    // 反调试检测（远程配置可关，防误伤）
    if remote_config::anti_debug_enabled() && services::security::anti_debug_detected() {
        services::security::log_security(&data_dir, "debugger detected at startup; continuing in degraded mode");
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let resource_dir = app
                .path()
                .resource_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let ctx = AppCtx {
                data_dir: data_dir.clone(),
                home_dir: home_dir.clone(),
                resource_dir,
                state: Mutex::new(app_state.clone()),
                secrets,
                integrity_ok: AtomicBool::new(true),
            };
            // 首次启动落一次 state，方便用户查看数据目录
            let _ = save_state(&ctx.data_dir, &ctx.state_snapshot());
            app.manage(ctx);
            // 启动时静默尝试一次令牌续期：若访问令牌已失效但刷新令牌仍有效，
            // 这里就把新令牌换回来，避免打开就显示「登录状态已过期」。
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let ctx = handle.state::<AppCtx>();
                    let _ = commands::startup_refresh_session(&ctx).await;
                });
            }
            // 后台拉取远程配置热更新（签名校验；失败沿用缓存/默认值）
            let data_dir2 = data_dir.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = remote_config::fetch_and_apply(&data_dir2).await {
                    services::security::log_security(
                        &data_dir2,
                        &format!("remote config fetch skipped: {}", e.kind),
                    );
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap,
            commands::get_login_captcha,
            commands::set_zone,
            commands::save_custom_profile,
            commands::delete_custom_profile,
            commands::select_custom_profile,
            commands::refresh_custom_models,
            commands::test_custom_profile,
            commands::get_line_status,
            commands::get_model_catalog,
            commands::login_account,
            commands::login_2fa,
            commands::paste_key,
            commands::logout_account,
            commands::clear_all_data,
            commands::list_groups,
            commands::switch_group,
            commands::select_model,
            commands::apply_configs,
            commands::get_config_status,
            commands::test_connection,
            commands::detect_tools,
            commands::run_install,
            commands::list_backups,
            commands::restore_backup,
            commands::list_skills,
            commands::install_skill,
            commands::set_skill_enabled,
            commands::uninstall_skill,
            commands::add_skill_custom,
            commands::add_skill_file,
            commands::add_skill_url,
            commands::list_mcp,
            commands::set_mcp,
            commands::parse_mcp_config,
            commands::test_mcp_connection,
            commands::add_mcp,
            commands::remove_custom_mcp,
            commands::chat_support,
            commands::get_remote_config,
            commands::refresh_remote_config,
            commands::report_frontend_integrity,
            commands::get_security_status,
            commands::get_account_overview,
            commands::open_folder,
            commands::open_backup_folder,
            commands::reset_onboarding,
            commands::refresh_models,
            commands::build_console_launch,
            commands::refresh_session_now,
            commands::list_tool_defs,
            commands::probe_tool,
            commands::get_tool_statuses,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
