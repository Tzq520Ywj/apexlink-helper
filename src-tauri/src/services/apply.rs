use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::AppError;
use crate::models::{ApplyResult, FileResult, ToolSelection};
use crate::services::api::mask_key;
use crate::services::backup;
use crate::services::configs::{claude, codex, extra};
use crate::services::fsutil::{atomic_write, read_optional, read_text_optional, sha256_hex};
use crate::state::{AppState, FileSnapshot};

/// 一次写入计划：目标文件 + 计算好的新内容
pub struct PlanEntry {
    pub path: PathBuf,
    pub content: String,
    pub existed: bool,
}

pub struct ApplyPlan {
    pub tools: ToolSelection,
    pub entries: Vec<PlanEntry>,
    pub model: String,
    pub claude_base_url: String,
    pub codex_base_url: String,
    pub claude_model: String,
    pub codex_model: String,
    pub claude_small_model: String,
    pub claude_settings: Option<PathBuf>,
    pub codex_config: Option<PathBuf>,
    /// 其它工具（工具 id, 路径, 新内容），与 claude/codex 共用同一套备份/回滚链。
    /// 同一工具可有多条（例如 Pi 的 models.json + settings.json）。
    pub extras: Vec<(String, PathBuf, String)>,
    /// 其它工具用于读盘自检的期望值（openai 兼容 base，以 /v1 结尾）与主模型
    pub extra_key: String,
    pub extra_base_url: String,
    pub extra_model: String,
}

/// 检测目标文件是否在软件上次写入后被改动
pub fn drifted_paths(entries: &[PlanEntry], state: &AppState) -> Vec<String> {
    let mut out = Vec::new();
    for e in entries {
        let key = e.path.to_string_lossy().to_string();
        if let Some(snap) = state.file_snapshots.get(&key) {
            let changed = match fs::read(&e.path) {
                Ok(bytes) => sha256_hex(&bytes) != snap.sha256,
                Err(_) => true,
            };
            if changed {
                out.push(key);
            }
        }
    }
    out
}

pub struct ConfigPaths {
    pub claude_settings: PathBuf,
    pub codex_config: PathBuf,
    pub codex_auth: PathBuf,
}

/// 生成写入计划（纯内存计算，任何解析失败都不落盘）
pub fn build_plan(
    paths: &ConfigPaths,
    tools: &ToolSelection,
    key: &str,
    model: &str,
    models: &[String],
    claude_base_url: &str,
    codex_base_url: &str,
) -> Result<ApplyPlan, AppError> {
    if key.trim().is_empty() || model.trim().is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "密钥或模型为空，无法生成一键配置。请先完成接入并选择模型。",
        ));
    }
    let mut entries = Vec::new();
    let small = crate::services::api::pick_small_model(models, model);

    if tools.claude_code {
        let existing = read_text_optional(&paths.claude_settings)?;
        let content = claude::render_settings(
            &paths.claude_settings,
            existing.as_deref(),
            key,
            model,
            &small,
            claude_base_url,
        )?;
        entries.push(PlanEntry {
            path: paths.claude_settings.clone(),
            content,
            existed: existing.is_some(),
        });
    }

    if tools.codex {
        let existing_cfg = read_text_optional(&paths.codex_config)?;
        let content_cfg = codex::render_config(&paths.codex_config, existing_cfg.as_deref(), model, codex_base_url)?;
        entries.push(PlanEntry {
            path: paths.codex_config.clone(),
            content: content_cfg,
            existed: existing_cfg.is_some(),
        });

        let existing_auth = read_text_optional(&paths.codex_auth)?;
        let content_auth = codex::render_auth(&paths.codex_auth, existing_auth.as_deref(), key)?;
        entries.push(PlanEntry {
            path: paths.codex_auth.clone(),
            content: content_auth,
            existed: existing_auth.is_some(),
        });
    }

    Ok(ApplyPlan {
        tools: tools.clone(),
        entries,
        model: model.to_string(),
        claude_base_url: claude_base_url.to_string(),
        codex_base_url: codex_base_url.to_string(),
        claude_model: model.to_string(),
        codex_model: model.to_string(),
        claude_small_model: small,
        claude_settings: if tools.claude_code {
            Some(paths.claude_settings.clone())
        } else {
            None
        },
        codex_config: if tools.codex {
            Some(paths.codex_config.clone())
        } else {
            None
        },
        extras: Vec::new(),
        extra_key: key.to_string(),
        extra_base_url: codex_base_url.to_string(),
        extra_model: model.to_string(),
    })
}

/// 执行写入：备份 → 原子写 → 读盘校验关键字段 → 任一失败回滚并报错。
/// 校验不通过绝不返回成功（旧版只把「未生效」写进结果文案仍返回 Ok，是静默失败来源）。
pub fn execute(
    data_dir: &Path,
    plan: &ApplyPlan,
    state: &mut AppState,
) -> Result<ApplyResult, AppError> {
    let mut targets: Vec<PathBuf> = plan.entries.iter().map(|e| e.path.clone()).collect();
    for (_, p, _) in &plan.extras {
        targets.push(p.clone());
    }
    let manifest = backup::create_backup(data_dir, "apply-configs", &targets)?;
    let existed_map: BTreeMap<String, bool> = manifest
        .files
        .iter()
        .map(|f| (f.original_path.clone(), f.existed))
        .collect();

    // Antigravity：写入用户环境变量（GEMINI_API_KEY / GOOGLE_GEMINI_BASE_URL），备份文件已在上面生成
    let mut env_restore: Option<String> = None;
    for (tool_id, path, content) in &plan.extras {
        if tool_id == "antigravity" && path == &crate::services::paths::antigravity_env_backup_path() {
            env_restore = Some(content.clone());
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(content) {
                if let Some(w) = v.get("written") {
                    let key = w.get("GEMINI_API_KEY").and_then(|x| x.as_str()).unwrap_or("");
                    let base = w.get("GOOGLE_GEMINI_BASE_URL").and_then(|x| x.as_str()).unwrap_or("");
                    if let Err(e) = extra::write_user_env("GEMINI_API_KEY", Some(key))
                        .and_then(|_| extra::write_user_env("GOOGLE_GEMINI_BASE_URL", Some(base)))
                    {
                        let rb = rollback(data_dir, &manifest.id, &manifest.files);
                        // 环境变量可能已写了一半，必须同步还原
                        if let Some(backup_text) = &env_restore {
                            extra::restore_antigravity_env_from_backup(backup_text);
                        }
                        return Err(with_rollback_note(e, &rb));
                    }
                }
            }
        }
    }

    let mut results = Vec::new();
    for entry in &plan.entries {
        if let Err(e) = atomic_write(&entry.path, entry.content.as_bytes()) {
            let rb = rollback(data_dir, &manifest.id, &manifest.files);
            if let Some(backup_text) = &env_restore {
                extra::restore_antigravity_env_from_backup(backup_text);
            }
            return Err(with_rollback_note(e, &rb));
        }
        results.push(FileResult {
            path: entry.path.to_string_lossy().to_string(),
            action: if entry.existed { "updated" } else { "created" }.into(),
            message: if entry.existed {
                "已更新（原文件已备份）".into()
            } else {
                "已创建（新建文件）".into()
            },
        });
    }

    for (tool_id, path, content) in &plan.extras {
        if let Err(e) = atomic_write(path, content.as_bytes()) {
            let rb = rollback(data_dir, &manifest.id, &manifest.files);
            if let Some(backup_text) = &env_restore {
                extra::restore_antigravity_env_from_backup(backup_text);
            }
            return Err(with_rollback_note(e, &rb));
        }
        let existed = existed_map
            .get(&path.to_string_lossy().to_string())
            .copied()
            .unwrap_or(true);
        results.push(FileResult {
            path: path.to_string_lossy().to_string(),
            action: if existed { "updated" } else { "created" }.into(),
            message: format!("已写入 {tool_id}（原文件已备份，只覆盖托管字段，保留其它配置）"),
        });
    }

    // 写入后读盘校验：地址/模型/密钥存在性与残留，任一字段未生效即回滚报错
    let mut verify_map: BTreeMap<String, Vec<crate::models::FieldStatus>> = BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    if let Some(claude_path) = &plan.claude_settings {
        match claude::verify_effective(
            claude_path,
            &plan.claude_base_url,
            &plan.extra_key,
            &plan.claude_model,
            &plan.claude_small_model,
        ) {
            Ok(fields) => {
                collect_failures("claude_code", &fields, &mut failures);
                verify_map.insert(claude_path.to_string_lossy().to_string(), fields);
            }
            Err(e) => failures.push(format!("claude_code 读盘校验失败：{}", e.message)),
        }
    }
    if let Some(codex_config) = &plan.codex_config {
        let auth_path = plan
            .entries
            .iter()
            .map(|e| e.path.clone())
            .find(|p| p.file_name().map(|n| n == "auth.json").unwrap_or(false))
            .unwrap_or_else(|| crate::services::paths::codex_auth_path());
        match codex::verify_effective(
            codex_config,
            &auth_path,
            &plan.codex_base_url,
            &plan.extra_key,
            &plan.codex_model,
        ) {
            Ok(fields) => {
                collect_failures("codex", &fields, &mut failures);
                verify_map.insert(codex_config.to_string_lossy().to_string(), fields);
            }
            Err(e) => failures.push(format!("codex 读盘校验失败：{}", e.message)),
        }
    }
    let mut extra_done: Vec<String> = Vec::new();
    for (tool_id, path, _) in &plan.extras {
        if extra_done.iter().any(|x| x == tool_id) {
            continue;
        }
        extra_done.push(tool_id.clone());
        match verify_tool_detailed(tool_id, &plan.extra_base_url, &plan.extra_key, &plan.extra_model) {
            Some(check) => {
                if let Some(pe) = &check.parse_error {
                    failures.push(format!("{tool_id} 写入后解析失败：{pe}"));
                }
                if !check.configured {
                    collect_failures(tool_id, &check.fields, &mut failures);
                    if check.fields.iter().all(|f| f.ok) && check.parse_error.is_none() {
                        failures.push(format!("{tool_id} 写入后未通过生效校验"));
                    }
                }
                verify_map.insert(path.to_string_lossy().to_string(), check.fields);
            }
            None => failures.push(format!("{tool_id} 缺少读盘校验实现，已拒绝假报成功")),
        }
    }
    if !failures.is_empty() {
        let rb = rollback(data_dir, &manifest.id, &manifest.files);
        if let Some(backup_text) = &env_restore {
            extra::restore_antigravity_env_from_backup(backup_text);
        }
        let mut detail = failures.join("；");
        if !rb.is_empty() {
            detail = format!("{detail}；回滚异常：{}", rb.join("；"));
        }
        return Err(AppError::new(
            "verify_failed",
            format!(
                "配置已写入但读盘校验未通过，已回滚到写入前状态（备份 {}）。请检查对应工具是否正在运行并锁定配置文件，或手动查看该文件。",
                manifest.id
            ),
        )
        .with_detail(detail));
    }

    // 校验通过后才更新快照与已应用工具记录
    let now = crate::services::fsutil::now_iso();
    for entry in &plan.entries {
        state.file_snapshots.insert(
            entry.path.to_string_lossy().to_string(),
            FileSnapshot {
                sha256: sha256_hex(entry.content.as_bytes()),
                written_at: now.clone(),
            },
        );
    }
    for (tool_id, path, content) in &plan.extras {
        if !state.applied_extra_tools.iter().any(|x| x == tool_id) {
            state.applied_extra_tools.push(tool_id.clone());
        }
        state.file_snapshots.insert(
            path.to_string_lossy().to_string(),
            FileSnapshot {
                sha256: sha256_hex(content.as_bytes()),
                written_at: now.clone(),
            },
        );
    }
    state.tools = plan.tools.clone();

    for r in &mut results {
        if let Some(fields) = verify_map.get(&r.path) {
            let summary: Vec<String> = fields
                .iter()
                .map(|f| format!("{}: {}{}", f.label, f.value, if f.ok { "" } else { "（未生效）" }))
                .collect();
            r.message = format!("{}；读盘校验通过：{}", r.message, summary.join("，"));
        }
    }

    Ok(ApplyResult {
        backup_id: manifest.id,
        files: results,
        tools: plan.tools.clone(),
    })
}

fn collect_failures(tool_id: &str, fields: &[crate::models::FieldStatus], failures: &mut Vec<String>) {
    for f in fields.iter().filter(|f| !f.ok) {
        failures.push(format!("{tool_id} {}={} 未生效", f.label, f.value));
    }
}

fn with_rollback_note(e: AppError, rollback_errors: &[String]) -> AppError {
    if rollback_errors.is_empty() {
        e
    } else {
        let detail = format!("回滚异常：{}", rollback_errors.join("；"));
        match e.detail.clone() {
            Some(d) => e.with_detail(format!("{d}；{detail}")),
            None => e.with_detail(detail),
        }
    }
}

/// 回滚到备份状态；返回回滚过程中的异常列表（空 = 全部还原成功）
fn rollback(data_dir: &Path, backup_id: &str, files: &[crate::models::BackupFileEntry]) -> Vec<String> {
    let dir = crate::services::paths::backups_dir(data_dir).join(backup_id);
    let mut errors = Vec::new();
    for entry in files {
        let original = PathBuf::from(&entry.original_path);
        if entry.existed {
            match fs::read(dir.join(&entry.backup_name)) {
                Ok(bytes) => match crate::services::crypto::decrypt(&bytes) {
                    Ok(plain) => {
                        if let Err(e) = atomic_write(&original, &plain) {
                            errors.push(format!("{} 还原失败：{}", entry.original_path, e.message));
                        }
                    }
                    Err(_) => errors.push(format!("{} 备份解密失败", entry.original_path)),
                },
                Err(e) => errors.push(format!("{} 备份读取失败：{e}", entry.original_path)),
            }
        } else if original.exists() {
            if let Err(e) = fs::remove_file(&original) {
                errors.push(format!("{} 删除新建文件失败：{e}", entry.original_path));
            }
        }
    }
    errors
}

/// 文件内容哈希，用于测试与状态比较
pub fn content_digest(content: &str) -> String {
    sha256_hex(content.as_bytes())
}

/// 只读快照：用于判断配置文件是否存在
pub fn file_exists(path: &Path) -> bool {
    read_optional(path).ok().flatten().is_some()
}

#[allow(dead_code)]
pub fn mask(key: &str) -> String {
    mask_key(key)
}

#[allow(dead_code)]
pub fn snapshots_of(state: &AppState) -> &BTreeMap<String, FileSnapshot> {
    &state.file_snapshots
}

/// Antigravity 使用的根地址（去掉末尾 /v1；Gemini 原生接口由 CLI 自行拼路径）
fn root_url(openai_base: &str) -> String {
    let b = openai_base.trim().trim_end_matches('/');
    if let Some(rest) = b.strip_suffix("/v1") {
        rest.trim_end_matches('/').to_string()
    } else {
        b.to_string()
    }
}

/// 为 Full 能力的其它工具生成写入计划（纯内存计算，不落盘）。
/// `base_url` 为 OpenAI 兼容地址（以 /v1 结尾，如 https://api.example.com/v1）。
pub fn build_extra_plans(
    tool_ids: &[String],
    key: &str,
    base_url: &str,
    model: &str,
    small_model: &str,
) -> Result<Vec<(String, PathBuf, String)>, AppError> {
    if key.trim().is_empty() || model.trim().is_empty() || base_url.trim().is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "密钥、模型或接口地址为空，无法生成一键配置。请先完成接入并选择模型。",
        ));
    }
    let mut out = Vec::new();
    for id in tool_ids {
        match id.as_str() {
            "claude_code" | "codex" => continue, // 由 build_plan 处理
            "claude_desktop" => {
                let path = crate::services::paths::claude_desktop_config_path()
                    .ok_or_else(|| AppError::new("unsupported", "无法定位 Claude Desktop 配置目录（缺少 APPDATA）。"))?;
                let existing = read_text_optional(&path)?;
                let content = extra::render_claude_desktop(existing.as_deref(), base_url, key, model, small_model)?;
                out.push((id.clone(), path, content));
            }
            "gemini_cli" => {
                let path = crate::services::paths::gemini_settings_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_gemini(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
                let env_path = crate::services::paths::gemini_env_path();
                let env_existing = read_text_optional(&env_path)?;
                let env_content = extra::render_dotenv_with_removals(
                    env_existing.as_deref(),
                    &[
                        ("GEMINI_API_KEY", key.trim()),
                        ("GOOGLE_GEMINI_BASE_URL", base_url),
                        ("GEMINI_MODEL", model),
                    ],
                    &["GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI", "GOOGLE_GENAI_USE_GCA"],
                );
                out.push((id.clone(), env_path, env_content));
            }
            "grok_build" => {
                let path = crate::services::paths::grok_config_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_grok(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "opencode" => {
                let path = crate::services::paths::opencode_config_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_opencode(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "openclaw" => {
                let path = crate::services::paths::openclaw_config_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_openclaw(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "hermes" => {
                let path = crate::services::paths::hermes_config_path()
                    .ok_or_else(|| AppError::new("unsupported", "无法定位 Hermes 配置目录（缺少 LOCALAPPDATA）。"))?;
                let existing = read_text_optional(&path)?;
                let content = extra::render_hermes(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "kimi_code" => {
                let path = crate::services::paths::kimi_config_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_kimi(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "dsh" => {
                let path = crate::services::paths::dsh_settings_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_dsh(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "zcode" => {
                let path = crate::services::paths::zcode_provider_config_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_zcode(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "pi" => {
                let models_path = crate::services::paths::pi_models_path();
                let existing = read_text_optional(&models_path)?;
                let content = extra::render_pi_models(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), models_path, content));
                let settings_path = crate::services::paths::pi_settings_path();
                let s_existing = read_text_optional(&settings_path)?;
                let s_content = extra::render_pi_settings(s_existing.as_deref(), model)?;
                out.push((id.clone(), settings_path, s_content));
            }
            "minimax_code" => {
                let path = crate::services::paths::minimax_config_path();
                let existing = read_text_optional(&path)?;
                let content = extra::render_minimax(existing.as_deref(), base_url, key, model)?;
                out.push((id.clone(), path, content));
            }
            "antigravity" => {
                let path = crate::services::paths::antigravity_settings_path();
                let existing = read_text_optional(&path)?;
                let base_root = root_url(base_url);
                let content = extra::render_antigravity(existing.as_deref(), &base_root, model)?;
                out.push((id.clone(), path, content));
                let backup_path = crate::services::paths::antigravity_env_backup_path();
                let backup_existing = read_text_optional(&backup_path)?;
                let backup_content = extra::antigravity_env_backup_value(
                    backup_existing.as_deref(),
                    key,
                    &base_root,
                );
                out.push((id.clone(), backup_path, backup_content));
            }
            other => {
                return Err(AppError::new(
                    "unsupported",
                    format!("不支持的工具：{other}"),
                ))
            }
        }
    }
    Ok(out)
}

/// 对某个其它工具做写入后的读盘校验（字段级结果；未知工具返回 None）
pub fn verify_tool(
    tool_id: &str,
    base_url: &str,
    key: &str,
    model: &str,
) -> Option<Vec<crate::models::FieldStatus>> {
    verify_tool_detailed(tool_id, base_url, key, model).map(|c| c.fields)
}

/// 同 verify_tool，但返回完整检查结果（configured / parse_error），供 execute 判失败回滚
pub fn verify_tool_detailed(
    tool_id: &str,
    base_url: &str,
    key: &str,
    model: &str,
) -> Option<extra::ExtraCheck> {
    let key_opt = Some(key);
    let check = match tool_id {
        "claude_desktop" => {
            let path = crate::services::paths::claude_desktop_config_path()?;
            extra::check_claude_desktop(&path, base_url, key_opt, model)
        }
        "gemini_cli" => extra::check_gemini(
            &crate::services::paths::gemini_settings_path(),
            &crate::services::paths::gemini_env_path(),
            base_url,
            key_opt,
            model,
        ),
        "grok_build" => extra::check_grok(
            &crate::services::paths::grok_config_path(),
            base_url,
            key_opt,
            model,
        ),
        "opencode" => extra::check_opencode(
            &crate::services::paths::opencode_config_path(),
            base_url,
            key_opt,
            model,
        ),
        "openclaw" => extra::check_openclaw(
            &crate::services::paths::openclaw_config_path(),
            base_url,
            key_opt,
            model,
        ),
        "hermes" => {
            let path = crate::services::paths::hermes_config_path()?;
            extra::check_hermes(&path, base_url, key_opt, model)
        }
        "kimi_code" => extra::check_kimi(
            &crate::services::paths::kimi_config_path(),
            base_url,
            key_opt,
            model,
        ),
        "dsh" => extra::check_dsh(
            &crate::services::paths::dsh_settings_path(),
            base_url,
            key_opt,
            model,
        ),
        "zcode" => extra::check_zcode(
            &crate::services::paths::zcode_provider_config_path(),
            base_url,
            key_opt,
            model,
        ),
        "pi" => extra::check_pi(
            &crate::services::paths::pi_models_path(),
            &crate::services::paths::pi_settings_path(),
            base_url,
            key_opt,
            model,
        ),
        "minimax_code" => extra::check_minimax(
            &crate::services::paths::minimax_config_path(),
            base_url,
            key_opt,
            model,
        ),
        "antigravity" => extra::check_antigravity(
            &crate::services::paths::antigravity_settings_path(),
            &root_url(base_url),
            key_opt,
            model,
        ),
        _ => return None,
    };
    Some(check)
}
