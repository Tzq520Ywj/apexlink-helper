use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apexlink_helper_lib::models::ToolSelection;
use apexlink_helper_lib::services::api::{self, LoginOutcome};
use apexlink_helper_lib::services::apply;
use apexlink_helper_lib::services::backup;
use apexlink_helper_lib::models::{
    ModelCapabilities, ModelCatalog, ModelCatalogGroup, ModelInfo, ModelPricingInfo,
};
use apexlink_helper_lib::services::configs::{claude, codex, extra};
use apexlink_helper_lib::services::custom;
use apexlink_helper_lib::services::support;
use apexlink_helper_lib::services::http;
use apexlink_helper_lib::services::mcp;
use apexlink_helper_lib::services::skills;
use apexlink_helper_lib::state::{AppState, SkillRecord};
use serde_json::Value;

static ENV_LOCK: Mutex<()> = Mutex::new(());
static LAST_LOGIN_BODY: Mutex<String> = Mutex::new(String::new());
static MOCK_TURNSTILE: AtomicBool = AtomicBool::new(false);

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// ===== 本地 mock HTTP 服务 =====

struct MockServer {
    addr: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let handle = std::thread::spawn(move || loop {
            if stop2.load(Ordering::Relaxed) {
                break;
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    handle_conn(&mut stream);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn write_resp(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = if status == 200 { "OK" } else { "ERR" };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn handle_conn(stream: &mut TcpStream) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let head_end = text.find("\r\n\r\n").unwrap_or(text.len());
    let head = &text[..head_end];
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let content_len = lines
        .filter_map(|l| {
            let lower = l.to_lowercase();
            lower
                .strip_prefix("content-length:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .max()
        .unwrap_or(0);
    let mut body = text[head_end.saturating_add(4)..].to_string();
    while body.len() < content_len {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => body.push_str(&String::from_utf8_lossy(&tmp[..n])),
            Err(_) => break,
        }
    }

    let data = if path.starts_with("/api/v1/settings/public") {
        if MOCK_TURNSTILE.load(Ordering::Relaxed) {
            r#"{"code":0,"message":"success","data":{"turnstile_enabled":true,"turnstile_site_key":"site-key-test","tencent_captcha_enabled":false,"aliyun_captcha_enabled":false}}"#.to_string()
        } else {
            r#"{"code":0,"message":"success","data":{"turnstile_enabled":false,"tencent_captcha_enabled":false,"aliyun_captcha_enabled":false}}"#.to_string()
        }
    } else if path.starts_with("/api/v1/auth/login/2fa") {
        r#"{"code":0,"message":"success","data":{"access_token":"at-2fa","refresh_token":"rt-2fa","expires_in":3600,"token_type":"Bearer","user":{"id":7,"email":"u@example.com","username":"tester"}}}"#.to_string()
    } else if path.starts_with("/api/v1/auth/login") && method == "POST" {
        *LAST_LOGIN_BODY.lock().unwrap_or_else(|e| e.into_inner()) = body.clone();
        if MOCK_TURNSTILE.load(Ordering::Relaxed) && !body.contains("turnstile_token") {
            write_resp(stream, 400, r#"{"code":400,"message":"turnstile verification failed","reason":"TURNSTILE_VERIFICATION_FAILED"}"#);
            return;
        }
        if body.contains("badpass") {
            write_resp(stream, 401, r#"{"code":401,"message":"invalid credentials"}"#);
            return;
        }
        r#"{"code":0,"message":"success","data":{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600,"token_type":"Bearer","user":{"id":7,"email":"u@example.com","username":"tester"}}}"#.to_string()
    } else if path.starts_with("/api/v1/auth/refresh") {
        r#"{"code":0,"message":"success","data":{"access_token":"at-2","refresh_token":"rt-2","expires_in":3600,"token_type":"Bearer"}}"#.to_string()
    } else if path.starts_with("/api/v1/groups/available") {
        r#"{"code":0,"message":"success","data":[{"id":1,"name":"GPT 分组","description":"gpt","platform":"openai","rate_multiplier":0.5},{"id":2,"name":"Claude 分组","description":"claude","platform":"anthropic","rate_multiplier":0.8}]}"#.to_string()
    } else if path.starts_with("/api/v1/keys") && method == "GET" {
        r#"{"code":0,"message":"success","data":{"items":[],"total":0,"page":1,"page_size":100,"pages":1}}"#.to_string()
    } else if path.starts_with("/api/v1/keys") && method == "POST" {
        r#"{"code":0,"message":"success","data":{"id":11,"name":"ApexLink Helper","key":"sk-test-key-123456","group_id":1,"status":"active"}}"#.to_string()
    } else if path.starts_with("/api/v1/keys/") && method == "PUT" {
        r#"{"code":0,"message":"success","data":{"id":11,"name":"ApexLink Helper","key":"sk-test-key-123456","group_id":2,"status":"active"}}"#.to_string()
    } else if path.starts_with("/v1/models") {
        r#"{"object":"list","data":[{"id":"gpt-5.6-sol"},{"id":"gpt-6-sol"},{"id":"claude-sonnet-4"}]}"#.to_string()
    } else if path.starts_with("/v1/sub2api/billing") {
        r#"{"object":"sub2api.key_billing","group_name":"GPT 分组","group_description":"gpt","group_rate_multiplier":0.5}"#.to_string()
    } else if path.starts_with("/api/v1/apexlink/catalog") {
        r#"{"code":0,"message":"success","data":{"source":"official","groups":[{"id":1,"name":"GPT 分组","description":"gpt","platform":"openai","rate_multiplier":0.5,"models":[{"name":"gpt-5.6-sol","platform":"openai","capabilities":{"chat":true,"image_generation":false,"vision":true,"video":false,"tool_calling":true},"context_length":128000,"max_output_tokens":16384,"pricing":{"billing_mode":"token","input_price":0.000001,"output_price":0.000004},"official_pricing":null}]}]}}"#.to_string()
    } else if path.starts_with("/v1/sub2api/account") {
        r#"{"object":"sub2api.account_overview","balance":12.5,"today_actual_cost":0.75,"total_actual_cost":3.25,"today_requests":10,"total_requests":50,"today_tokens":1000,"total_tokens":5000}"#.to_string()
    } else {
        write_resp(stream, 404, r#"{"code":404,"message":"not found"}"#);
        return;
    };
    write_resp(stream, 200, &data);
}

// ===== 配置渲染测试 =====

#[test]
fn claude_render_merges_and_preserves() {
    let _g = lock_env();
    let path = Path::new("settings.json");
    let existing = r#"{"theme":"dark","env":{"FOO":"bar","ANTHROPIC_BASE_URL":"https://old.example"},"permissions":{"allow":["Bash"]}}"#;
    let out = claude::render_settings(
        path,
        Some(existing),
        "sk-abc123456789",
        "claude-sonnet-4",
        "claude-haiku-4",
        &http::api_base(),
    )
    .unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["permissions"]["allow"][0], "Bash");
    assert_eq!(v["env"]["FOO"], "bar");
    assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], http::api_base());
    assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-abc123456789");
    assert_eq!(v["env"]["ANTHROPIC_MODEL"], "claude-sonnet-4");
    assert_eq!(v["env"]["ANTHROPIC_SMALL_FAST_MODEL"], "claude-haiku-4");
    assert_eq!(v["env"]["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "claude-haiku-4");
}

#[test]
fn claude_render_rejects_bad_json() {
    let _g = lock_env();
    let err = claude::render_settings(
        Path::new("settings.json"),
        Some("{not json"),
        "k",
        "m",
        "s",
        "https://api.example.com",
    )
    .unwrap_err();
    assert_eq!(err.kind, "config_parse");
}

#[test]
fn codex_render_preserves_comments_and_other_tables() {
    let _g = lock_env();
    let path = Path::new("config.toml");
    let existing = "# my comment\nmodel = \"old\"\n\n[other]\nkey = \"value\"\n";
    let out = codex::render_config(path, Some(existing), "gpt-5.6-sol", &format!("{}/v1", http::api_base())).unwrap();
    assert!(out.contains("# my comment"));
    assert!(out.contains("[other]"));
    assert!(out.contains("key = \"value\""));
    assert!(out.contains("model = \"gpt-5.6-sol\""));
    assert!(out.contains("model_provider = \"apexlink\""));
    assert!(out.contains("wire_api = \"responses\""));
    assert!(out.contains("requires_openai_auth = true"));
    assert!(out.contains(&format!("base_url = \"{}/v1\"", http::api_base())));
}

#[test]
fn codex_render_rejects_bad_toml() {
    let _g = lock_env();
    let err = codex::render_config(Path::new("config.toml"), Some("[bad"), "m", "https://api.example.com/v1").unwrap_err();
    assert_eq!(err.kind, "config_parse");
}

#[test]
fn codex_auth_merges() {
    let _g = lock_env();
    let out = codex::render_auth(Path::new("auth.json"), Some(r#"{"OTHER":"x"}"#), "sk-key-123456").unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["OTHER"], "x");
    assert_eq!(v["OPENAI_API_KEY"], "sk-key-123456");
}

// ===== 备份 / 还原 =====

#[test]
fn backup_and_restore_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let f1 = home.join("settings.json");
    let f2 = home.join("config.toml");
    let f3 = home.join("auth.json");
    std::fs::write(&f1, b"{\"a\":1}").unwrap();
    std::fs::write(&f2, b"old = true").unwrap();

    let manifest = backup::create_backup(&data, "apply-configs", &[f1.clone(), f2.clone(), f3.clone()]).unwrap();
    assert_eq!(manifest.files.len(), 3);
    assert!(manifest.files[0].existed);
    assert!(!manifest.files[2].existed);
    assert_eq!(manifest.files[0].sha256.as_deref().unwrap().len(), 64);

    // 修改原文件 + 创建原本不存在的文件
    std::fs::write(&f1, b"{\"a\":2}").unwrap();
    std::fs::remove_file(&f2).unwrap();
    std::fs::write(&f3, b"{\"OPENAI_API_KEY\":\"sk-x\"}").unwrap();

    let result = backup::restore_backup(&data, &manifest.id, true).unwrap();
    assert_eq!(std::fs::read(&f1).unwrap(), b"{\"a\":1}");
    assert_eq!(std::fs::read(&f2).unwrap(), b"old = true");
    assert!(!f3.exists());
    assert_eq!(result.files.len(), 3);
    // 还原前安全备份存在
    assert!(data.join("backups").join(&result.safety_backup_id).join("manifest.json").exists());
    // 列表按时间倒序且包含两份
    let list = backup::list_backups(&data);
    assert!(list.len() >= 2);
}

#[test]
fn backup_id_path_traversal_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let err = backup::restore_backup(tmp.path(), "../evil", true).unwrap_err();
    assert_eq!(err.kind, "backup");
}

// ===== MCP 渲染 =====

#[test]
fn mcp_render_claude_and_codex() {
    let _g = lock_env();
    let presets = mcp::load_presets(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(!presets.is_empty());
    let preset = mcp::preset_by_id(Path::new(env!("CARGO_MANIFEST_DIR")), "context7").unwrap();
    let home = Path::new("C:\\Users\\tester");

    // Claude 启用保留原有字段
    let existing = r#"{"numStartups":3,"mcpServers":{"other":{"command":"x"}}}"#;
    let out = mcp::render_claude(Path::new("claude.json"), Some(existing), &preset, home, true, false).unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["numStartups"], 3);
    assert_eq!(v["mcpServers"]["other"]["command"], "x");
    assert_eq!(v["mcpServers"]["context7"]["command"], "npx");
    // 禁用移除
    let out2 = mcp::render_claude(Path::new("claude.json"), Some(&out), &preset, home, false, true).unwrap();
    let v2: Value = serde_json::from_str(&out2).unwrap();
    assert!(v2["mcpServers"].get("context7").is_none());
    assert!(v2["mcpServers"].get("other").is_some());

    // 未托管同名冲突
    let conflict = mcp::render_claude(
        Path::new("claude.json"),
        Some(r#"{"mcpServers":{"context7":{"command":"custom"}}}"#),
        &preset,
        home,
        true,
        false,
    )
    .unwrap_err();
    assert_eq!(conflict.kind, "mcp_conflict");

    // Codex 启用 / 禁用
    let toml_existing = "# keep\nmodel = \"gpt-5.6-sol\"\n";
    let out = mcp::render_codex(Path::new("config.toml"), Some(toml_existing), &preset, home, true, false).unwrap();
    assert!(out.contains("# keep"));
    assert!(out.contains("[mcp_servers.context7]"));
    assert!(out.contains("command = \"npx\""));
    let out2 = mcp::render_codex(Path::new("config.toml"), Some(&out), &preset, home, false, true).unwrap();
    assert!(!out2.contains("context7"));
    assert!(out2.contains("model = \"gpt-5.6-sol\""));
}

// ===== 错误映射 =====

#[test]
fn error_mapping_is_human() {
    assert_eq!(http::gateway_error(401, "{}").kind, "invalid_key");
    assert_eq!(
        http::gateway_error(403, r#"{"error":{"code":"INSUFFICIENT_BALANCE","message":"insufficient balance"}}"#).kind,
        "insufficient_balance"
    );
    assert_eq!(http::gateway_error(404, "{}").kind, "model_not_allowed");
    assert_eq!(http::gateway_error(429, "{}").kind, "rate_limited");
    assert_eq!(http::gateway_error(502, "{}").kind, "server_error");
    assert_eq!(
        http::parse_console(401, r#"{"code":401,"message":"invalid credentials"}"#, "login").unwrap_err().kind,
        "invalid_credentials"
    );
    assert_eq!(
        http::parse_console(400, r#"{"code":400,"message":"turnstile verification failed"}"#, "login").unwrap_err().kind,
        "captcha"
    );
    assert_eq!(
        http::parse_console(200, "<html>oops</html>", "login").unwrap_err().kind,
        "bad_response"
    );
}

#[test]
fn login_captcha_config_and_token_forwarded() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::env::set_var("APEXLINK_HELPER_DATA_DIR", &data);

    let server = MockServer::start();
    std::env::set_var("APEXLINK_HELPER_CONSOLE_BASE", &server.addr);
    std::env::set_var("APEXLINK_HELPER_API_BASE", &server.addr);
    MOCK_TURNSTILE.store(true, Ordering::Relaxed);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let cfg = api::login_captcha_config().await.unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.provider, "turnstile");
        assert_eq!(cfg.site_key.as_deref(), Some("site-key-test"));

        // 无 token 时服务端拒绝，客户端给出明确的 captcha 错误
        let err = api::login("u@example.com", "goodpass", None).await.unwrap_err();
        assert_eq!(err.kind, "captcha");
        assert!(err.message.contains("人机验证"), "{}", err.message);

        // 带 token 时随登录请求发送
        let out = api::login("u@example.com", "goodpass", Some("tok-abc")).await.unwrap();
        match out {
            LoginOutcome::Success { access_token, .. } => assert_eq!(access_token, "at-1"),
            _ => panic!("expected success"),
        }
        let sent = LAST_LOGIN_BODY.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(sent.contains("\"turnstile_token\":\"tok-abc\""), "登录请求未带验证令牌: {sent}");
    });

    MOCK_TURNSTILE.store(false, Ordering::Relaxed);
    std::env::remove_var("APEXLINK_HELPER_CONSOLE_BASE");
    std::env::remove_var("APEXLINK_HELPER_API_BASE");
}

#[test]
fn captcha_config_provider_variants() {
    let turnstile = serde_json::json!({"code":0,"data":{"turnstile_enabled":true,"turnstile_site_key":"k1","tencent_captcha_enabled":false,"aliyun_captcha_enabled":false}});
    let cfg = api::parse_captcha_config(&turnstile);
    assert!(cfg.enabled);
    assert_eq!(cfg.provider, "turnstile");
    assert_eq!(cfg.site_key.as_deref(), Some("k1"));

    let missing_key = serde_json::json!({"data":{"turnstile_enabled":true,"turnstile_site_key":""}});
    let cfg = api::parse_captcha_config(&missing_key);
    assert!(cfg.enabled);
    assert_eq!(cfg.provider, "unsupported");
    assert!(cfg.message.is_some());

    let tencent = serde_json::json!({"data":{"turnstile_enabled":false,"tencent_captcha_enabled":true}});
    let cfg = api::parse_captcha_config(&tencent);
    assert!(cfg.enabled);
    assert_eq!(cfg.provider, "unsupported");

    let off = serde_json::json!({"data":{"turnstile_enabled":false,"tencent_captcha_enabled":false,"aliyun_captcha_enabled":false}});
    let cfg = api::parse_captcha_config(&off);
    assert!(!cfg.enabled);
    assert_eq!(cfg.provider, "none");
}

// ===== 技能库 =====

#[test]
fn skills_install_toggle_uninstall() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::env::set_var("APEXLINK_HELPER_DATA_DIR", &data);
    let res = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let mut manifest = std::collections::BTreeMap::<String, SkillRecord>::new();
    let presets = skills::load_presets(&res);
    assert!(presets.len() >= 6);
    let slug = &presets[0].slug;

    skills::install(&res, slug, &mut manifest).unwrap();
    assert!(home.join(".claude").join("skills").join(slug).join("SKILL.md").is_file());
    assert!(manifest.get(slug).unwrap().enabled);

    // 未托管同名冲突
    let mut m2 = std::collections::BTreeMap::new();
    let err = skills::install(&res, slug, &mut m2).unwrap_err();
    assert_eq!(err.kind, "skill_conflict");

    skills::set_enabled(slug, false, &mut manifest).unwrap();
    assert!(!home.join(".claude").join("skills").join(slug).join("SKILL.md").exists());
    assert!(data.join("disabled-skills").join(slug).join("SKILL.md").is_file());
    assert!(!manifest.get(slug).unwrap().enabled);

    skills::set_enabled(slug, true, &mut manifest).unwrap();
    assert!(home.join(".claude").join("skills").join(slug).join("SKILL.md").is_file());

    skills::uninstall(slug, &mut manifest).unwrap();
    assert!(!home.join(".claude").join("skills").join(slug).exists());
    assert!(manifest.get(slug).is_none());
}

// ===== 配置写入计划 / 漂移检测 =====

#[test]
fn apply_plan_execute_and_drift() {
    let _g = lock_env();
    std::env::remove_var("APEXLINK_HELPER_API_BASE");
    std::env::remove_var("APEXLINK_HELPER_CONSOLE_BASE");
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    let paths = apply::ConfigPaths {
        claude_settings: home.join(".claude").join("settings.json"),
        codex_config: home.join(".codex").join("config.toml"),
        codex_auth: home.join(".codex").join("auth.json"),
    };
    std::fs::write(&paths.claude_settings, r#"{"env":{"KEEP":"1"}}"#).unwrap();
    std::fs::write(&paths.codex_config, "# keep comment\nmodel = \"old\"\n").unwrap();

    let tools = ToolSelection {
        claude_code: true,
        codex: true,
    };
    let models = vec!["gpt-5.6-sol".to_string(), "claude-haiku-4".to_string()];
    let plan = apply::build_plan(
        &paths,
        &tools,
        "sk-test-123456",
        "gpt-5.6-sol",
        &models,
        &http::api_base(),
        &format!("{}/v1", http::api_base()),
    )
    .unwrap();
    assert_eq!(plan.entries.len(), 3);

    let mut state = AppState::default();
    let res = apply::execute(&data, &plan, &mut state).unwrap();
    assert_eq!(res.files.len(), 3);
    assert_eq!(res.files[0].action, "updated");
    assert_eq!(res.files[1].action, "updated");
    assert_eq!(res.files[2].action, "created");

    // 原有字段 / 注释保留
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&paths.claude_settings).unwrap()).unwrap();
    assert_eq!(v["env"]["KEEP"], "1");
    assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-test-123456");
    assert_eq!(v["env"]["ANTHROPIC_MODEL"], "gpt-5.6-sol");
    let cfg = std::fs::read_to_string(&paths.codex_config).unwrap();
    assert!(cfg.contains("# keep comment"));
    assert!(cfg.contains("gpt-5.6-sol"));
    let auth: Value = serde_json::from_str(&std::fs::read_to_string(&paths.codex_auth).unwrap()).unwrap();
    assert_eq!(auth["OPENAI_API_KEY"], "sk-test-123456");

    // 快照记录，无外部改动时不算漂移
    assert_eq!(state.file_snapshots.len(), 3);
    assert!(apply::drifted_paths(&plan.entries, &state).is_empty());

    // 外部手动改动 -> 检测到漂移
    std::fs::write(&paths.claude_settings, r#"{"env":{"KEEP":"2"}}"#).unwrap();
    let drifted = apply::drifted_paths(&plan.entries, &state);
    assert_eq!(drifted.len(), 1);
    assert!(drifted[0].ends_with("settings.json"));

    // 再次写入：合并保留用户改动
    let tools2 = ToolSelection {
        claude_code: true,
        codex: false,
    };
    let plan2 = apply::build_plan(
        &paths,
        &tools2,
        "sk-test-123456",
        "claude-sonnet-4",
        &models,
        &http::api_base(),
        &format!("{}/v1", http::api_base()),
    )
    .unwrap();
    apply::execute(&data, &plan2, &mut state).unwrap();
    let v2: Value = serde_json::from_str(&std::fs::read_to_string(&paths.claude_settings).unwrap()).unwrap();
    assert_eq!(v2["env"]["KEEP"], "2");
    assert_eq!(v2["env"]["ANTHROPIC_MODEL"], "claude-sonnet-4");
    assert!(apply::drifted_paths(&plan2.entries, &state).is_empty());

    // 备份至少两份（第一次一键接入 + 第二次）
    assert!(backup::list_backups(&data).len() >= 2);
}

// ===== 真实网关连通性（默认忽略，手动运行：cargo test real_gateway -- --ignored） =====

#[test]
#[ignore = "hits the real gateway; run manually"]
fn real_gateway_invalid_key_gives_human_error() {
    let _g = lock_env();
    std::env::remove_var("APEXLINK_HELPER_API_BASE");
    std::env::remove_var("APEXLINK_HELPER_CONSOLE_BASE");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let err = api::validate_key("sk-invalid-test-key-000").await.unwrap_err();
        println!("kind={} message={}", err.kind, err.message);
        assert_eq!(err.kind, "invalid_key");
        assert!(err.message.contains("密钥无效"), "文案应为中文人话：{}", err.message);
    });
}

#[test]
#[ignore = "real site login; requires APEXLINK_TEST_EMAIL / APEXLINK_TEST_PASSWORD"]
fn real_login_and_auto_key_flow() {
    let _g = lock_env();
    std::env::remove_var("APEXLINK_HELPER_CONSOLE_BASE");
    std::env::remove_var("APEXLINK_HELPER_API_BASE");
    let email = std::env::var("APEXLINK_TEST_EMAIL").expect("APEXLINK_TEST_EMAIL");
    let password = std::env::var("APEXLINK_TEST_PASSWORD").expect("APEXLINK_TEST_PASSWORD");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let out = api::login(email.trim(), &password, None).await.unwrap();
        let (access, refresh, user) = match out {
            LoginOutcome::Success { access_token, refresh_token, user } => (access_token, refresh_token, user),
            LoginOutcome::TwoFa { .. } => panic!("unexpected 2FA"),
        };
        assert_eq!(user.email, email.trim());
        let groups = api::available_groups(&access).await.unwrap();
        assert!(!groups.is_empty(), "no available groups");
        let keys = api::list_keys(&access).await.unwrap();
        let existing = keys.into_iter().find(|k| {
            k.name == "ApexLink Helper"
                && k.status.as_deref().map(|s| s != "disabled" && s != "inactive").unwrap_or(true)
        });
        let key = match existing {
            Some(k) => k.key,
            None => {
                let gid = groups.first().and_then(|g| g.id);
                api::create_key(&access, "ApexLink Helper", gid).await.unwrap().key
            }
        };
        let v = api::validate_key(&key).await.unwrap();
        assert!(v.valid);
        let (a2, _) = api::refresh_tokens(&refresh).await.unwrap();
        assert!(!a2.is_empty());
        println!(
            "REAL FLOW OK: user={} groups={} key={} models={} group={}",
            user.email,
            groups.len(),
            api::mask_key(&key),
            v.models.len(),
            v.group.as_ref().map(|g| g.name.clone()).unwrap_or_default()
        );
    });
}

// ===== 本地 mock 全链路 =====

#[test]
fn mock_api_full_flow() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::env::set_var("APEXLINK_HELPER_DATA_DIR", &data);

    let server = MockServer::start();
    std::env::set_var("APEXLINK_HELPER_CONSOLE_BASE", &server.addr);
    std::env::set_var("APEXLINK_HELPER_API_BASE", &server.addr);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        // 登录失败分支
        let bad = api::login("u@example.com", "badpass", None).await.unwrap_err();
        assert_eq!(bad.kind, "invalid_credentials");

        // 登录成功
        let out = api::login("u@example.com", "goodpass", None).await.unwrap();
        let (access, refresh, user) = match out {
            LoginOutcome::Success { access_token, refresh_token, user } => (access_token, refresh_token, user),
            _ => panic!("expected success"),
        };
        assert_eq!(access, "at-1");
        assert_eq!(refresh, "rt-1");
        assert_eq!(user.email, "u@example.com");

        // 分组列表
        let groups = api::available_groups(&access).await.unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "GPT 分组");

        // 密钥列表为空 -> 创建
        let keys = api::list_keys(&access).await.unwrap();
        assert!(keys.is_empty());
        let created = api::create_key(&access, "ApexLink Helper", Some(1)).await.unwrap();
        assert_eq!(created.id, 11);
        assert_eq!(created.key, "sk-test-key-123456");

        // 切换分组
        let updated = api::update_key_group(&access, 11, 2).await.unwrap();
        assert_eq!(updated.group_id, Some(2));

        // 验证密钥：模型 + 分组名
        let v = api::validate_key("sk-test-key-123456").await.unwrap();
        assert!(v.valid);
        assert_eq!(v.models.len(), 3);
        assert_eq!(v.group.as_ref().unwrap().name, "GPT 分组");

        // 刷新令牌
        let (a2, r2) = api::refresh_tokens(&refresh).await.unwrap();
        assert_eq!(a2, "at-2");
        assert_eq!(r2, "rt-2");

        // 模型选择
        assert_eq!(
            api::pick_default_model(&v.models, Some("openai")).as_deref(),
            Some("gpt-5.6-sol")
        );
        assert_eq!(
            api::pick_default_model(&v.models, Some("anthropic")).as_deref(),
            Some("claude-sonnet-4")
        );
        let models_claude = vec!["claude-sonnet-4".to_string(), "claude-haiku-4".to_string()];
        assert_eq!(api::pick_small_model(&models_claude, "claude-sonnet-4"), "claude-haiku-4");
    });

    std::env::remove_var("APEXLINK_HELPER_CONSOLE_BASE");
    std::env::remove_var("APEXLINK_HELPER_API_BASE");
}

// ===== v1.0.3 新增功能测试 =====

#[test]
fn custom_skill_installs_to_claude_and_codex() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::env::set_var("APEXLINK_HELPER_DATA_DIR", &data);
    let res = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let mut manifest = std::collections::BTreeMap::new();
    let slug = skills::install_custom(
        "演示技能",
        "# 演示\n\n这是一个测试技能。",
        &["claude".to_string(), "codex".to_string()],
        &mut manifest,
    )
    .unwrap();
    assert!(home.join(".claude").join("skills").join(&slug).join("SKILL.md").is_file());
    assert!(home.join(".codex").join("skills").join(&slug).join("SKILL.md").is_file());
    let text = std::fs::read_to_string(home.join(".codex").join("skills").join(&slug).join("SKILL.md")).unwrap();
    assert!(text.contains("name: 演示技能"));

    let list = skills::list(&res, &manifest);
    let view = list.iter().find(|v| v.slug == slug).unwrap();
    assert!(view.custom && view.installed && view.enabled);
    assert_eq!(view.targets.len(), 2);

    skills::set_enabled(&slug, false, &mut manifest).unwrap();
    assert!(!home.join(".claude").join("skills").join(&slug).exists());
    assert!(!home.join(".codex").join("skills").join(&slug).exists());
    assert!(data.join("disabled-skills").join(&slug).join("SKILL.md").is_file());

    skills::set_enabled(&slug, true, &mut manifest).unwrap();
    assert!(home.join(".codex").join("skills").join(&slug).join("SKILL.md").is_file());

    skills::uninstall(&slug, &mut manifest).unwrap();
    assert!(!home.join(".claude").join("skills").join(&slug).exists());
    assert!(!home.join(".codex").join("skills").join(&slug).exists());
}

#[test]
fn custom_skill_from_zip_file() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::env::set_var("APEXLINK_HELPER_DATA_DIR", &data);

    // 构造最小 zip：把 SKILL.md 用 Stored 方式写入
    let content = "---\nname: 压缩包技能\ndescription: 来自 zip\n---\n\n# zip skill\n";
    let mut zip_bytes = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut zip_bytes);
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file("demo/SKILL.md", opts).unwrap();
        use std::io::Write;
        writer.write_all(content.as_bytes()).unwrap();
        writer.finish().unwrap();
    }
    let mut manifest = std::collections::BTreeMap::new();
    let slug = skills::install_from_file_bytes("skill.zip", &zip_bytes, &["claude".to_string()], &mut manifest).unwrap();
    assert!(slug.starts_with("skill-"), "slug={slug}");
    let cached = std::fs::read_to_string(home.join(".claude").join("skills").join(&slug).join("SKILL.md")).unwrap();
    assert!(cached.contains("来自 zip"));
}

#[test]
fn mcp_parse_and_add_config() {
    let _g = lock_env();
    let cfg = r#"{"mcpServers":{"fs":{"command":"npx","args":["-y","@modelcontextprotocol/server-filesystem","D:/work"],"env":{"NODE_ENV":"production"}}}}"#;
    let parsed = mcp::parse_mcp_config(cfg).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "fs");
    assert_eq!(parsed[0].command, "npx");
    assert_eq!(parsed[0].args.len(), 3);
    assert_eq!(parsed[0].env.get("NODE_ENV").map(|s| s.as_str()), Some("production"));

    let bad = mcp::parse_mcp_config(r#"{"mcpServers":{"remote":{"url":"https://example.com/mcp"}}}"#);
    assert!(bad.is_err());

    let empty = mcp::parse_mcp_config("{}");
    assert!(empty.is_err());
}

#[test]
fn mcp_test_connection_handshake_with_node() {
    if which::which("node").is_err() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("mock_mcp.js");
    let script = r#"process.stdin.once('data',()=>{console.log(JSON.stringify({jsonrpc:'2.0',id:1,result:{protocolVersion:'2024-11-05',capabilities:{},serverInfo:{name:'mock-mcp',version:'9.9'}}}));setTimeout(()=>process.exit(0),300);});"#;
    std::fs::write(&script_path, script).unwrap();
    let res = mcp::test_connection("node", &[script_path.to_string_lossy().to_string()], &std::collections::BTreeMap::new());
    assert!(res.ok, "message={}", res.message);
    assert_eq!(res.server_name.as_deref(), Some("mock-mcp"));
    assert_eq!(res.server_version.as_deref(), Some("9.9"));
}

#[test]
fn crypto_roundtrip_and_tamper() {
    let plain = b"secret state payload";
    let enc = apexlink_helper_lib::services::crypto::encrypt(plain);
    assert!(apexlink_helper_lib::services::crypto::is_encrypted(&enc));
    assert_ne!(&enc[..], &plain[..]);
    let dec = apexlink_helper_lib::services::crypto::decrypt(&enc).unwrap();
    assert_eq!(dec, plain);
    let mut bad = enc.clone();
    let last = bad.len() - 1;
    bad[last] ^= 0xff;
    assert!(apexlink_helper_lib::services::crypto::decrypt(&bad).is_err());
}

#[test]
fn request_signature_headers_present() {
    let headers = apexlink_helper_lib::services::security::sign_headers("POST", "/api/v1/auth/login", b"{\"email\":\"a\"}");
    let map: std::collections::BTreeMap<String, String> = headers.into_iter().collect();
    assert!(map.get("X-ApexLink-Timestamp").map(|v| !v.is_empty()).unwrap_or(false));
    assert!(map.get("X-ApexLink-Nonce").map(|v| v.len() == 32).unwrap_or(false));
    assert!(map.get("X-ApexLink-Signature").map(|v| v.len() == 64).unwrap_or(false));
}

#[test]
fn remote_config_rejects_bad_signature() {
    let envelope = r#"{"payload":"eyJzZXEiOjF9","signature":"00"}"#;
    let err = apexlink_helper_lib::services::remote_config::verify_envelope(envelope).unwrap_err();
    assert_eq!(err.kind, "remote_config");
}

#[test]
#[ignore = "reads signed config produced by scripts/pack-remote-config.mjs"]
fn real_remote_config_signature_verifies() {
    let path = std::env::var("APEXLINK_TEST_SIGNED_CONFIG").expect("APEXLINK_TEST_SIGNED_CONFIG");
    let text = std::fs::read_to_string(&path).unwrap();
    let payload = apexlink_helper_lib::services::remote_config::verify_envelope(&text).unwrap();
    assert_eq!(payload.seq, 1);
    assert!(!payload.support_quick_questions.unwrap_or_default().is_empty());
    // 篡改一个字符后必须验签失败
    let tampered = text.replacen("payload", "payloaX", 1);
    assert!(apexlink_helper_lib::services::remote_config::verify_envelope(&tampered).is_err());
}


// ===== v1.0.5 整改测试：自定义接口 / 低价客服模型 / 模型目录 =====

#[test]
fn custom_url_normalization_and_paths() {
    assert_eq!(
        custom::normalize_base_url(" https://api.example.com/v1/ ").unwrap(),
        "https://api.example.com/v1"
    );
    assert_eq!(
        custom::normalize_base_url("http://127.0.0.1:8080").unwrap(),
        "http://127.0.0.1:8080"
    );
    assert!(custom::normalize_base_url("ftp://example.com").is_err());
    assert!(custom::normalize_base_url("https://example.com/v1?x=1").is_err());
    assert!(custom::normalize_base_url("https://user:pass@example.com").is_err());
    assert!(custom::normalize_base_url("").is_err());

    assert_eq!(custom::models_url("https://api.example.com"), "https://api.example.com/v1/models");
    assert_eq!(custom::models_url("https://api.example.com/v1"), "https://api.example.com/v1/models");
    assert_eq!(custom::openai_base_url("https://api.example.com"), "https://api.example.com/v1");
    assert_eq!(custom::openai_base_url("https://api.example.com/v1/"), "https://api.example.com/v1");
    assert_eq!(custom::anthropic_base_url("https://api.example.com/v1"), "https://api.example.com");
    assert_eq!(custom::anthropic_base_url("https://api.example.com/v1/"), "https://api.example.com");
    assert_eq!(custom::anthropic_base_url("https://api.example.com"), "https://api.example.com");
}

fn test_catalog() -> ModelCatalog {
    ModelCatalog {
        source: "official".into(),
        groups: vec![ModelCatalogGroup {
            id: 1,
            name: "测试分组".into(),
            models: vec![
                ModelInfo {
                    name: "expensive-model".into(),
                    pricing: Some(ModelPricingInfo {
                        billing_mode: Some("token".into()),
                        input_price: Some(10.0),
                        output_price: Some(50.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ModelInfo {
                    name: "cheap-model".into(),
                    pricing: Some(ModelPricingInfo {
                        billing_mode: Some("token".into()),
                        input_price: Some(0.1),
                        output_price: Some(0.2),
                        ..Default::default()
                    }),
                    capabilities: Some(ModelCapabilities {
                        chat: Some(true),
                        tool_calling: Some(true),
                        ..Default::default()
                    }),
                    context_length: Some(128000),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
    }
}

#[test]
fn support_picks_cheapest_available_model() {
    let cat = test_catalog();
    let available = vec![
        "expensive-model".to_string(),
        "cheap-model".to_string(),
        "unknown-model".to_string(),
    ];
    assert_eq!(
        support::pick_support_model(None, &available, Some(&cat)).as_deref(),
        Some("cheap-model")
    );
    assert_eq!(
        support::pick_support_model(Some("expensive-model"), &available, Some(&cat)).as_deref(),
        Some("expensive-model")
    );
    assert_eq!(
        support::pick_support_model(Some("not-in-group"), &available, Some(&cat)).as_deref(),
        Some("cheap-model")
    );
    assert_eq!(
        support::pick_support_model(None, &["gpt-6-sol".to_string(), "glm-5.3-flash".to_string()], None).as_deref(),
        Some("glm-5.3-flash")
    );
    assert_eq!(support::pick_support_model(None, &[], Some(&cat)), None);
}

#[test]
fn model_catalog_and_key_account_endpoints() {
    let _g = lock_env();
    let server = MockServer::start();
    std::env::set_var("APEXLINK_HELPER_CONSOLE_BASE", &server.addr);
    std::env::set_var("APEXLINK_HELPER_API_BASE", &server.addr);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let cat = api::fetch_model_catalog(None).await.unwrap();
        assert_eq!(cat.source, "official");
        assert_eq!(cat.groups.len(), 1);
        let m = &cat.groups[0].models[0];
        assert_eq!(m.name, "gpt-5.6-sol");
        assert_eq!(m.context_length, Some(128000));
        assert_eq!(m.max_output_tokens, Some(16384));
        let caps = m.capabilities.as_ref().unwrap();
        assert_eq!(caps.chat, Some(true));
        assert_eq!(caps.vision, Some(true));
        assert_eq!(caps.tool_calling, Some(true));
        assert_eq!(m.pricing.as_ref().unwrap().input_price, Some(0.000001));

        let ov = api::fetch_key_account_overview("sk-test").await.unwrap();
        assert_eq!(ov.status, "ok");
        assert_eq!(ov.balance_usd, Some(12.5));
        assert_eq!(ov.today_cost_usd, Some(0.75));
        assert_eq!(ov.total_cost_usd, Some(3.25));
        assert_eq!(ov.today_requests, Some(10));
        assert_eq!(ov.total_requests, Some(50));
    });
    std::env::remove_var("APEXLINK_HELPER_CONSOLE_BASE");
    std::env::remove_var("APEXLINK_HELPER_API_BASE");
}


#[test]
fn claude_render_cleans_stale_model_fields() {
    let path = Path::new("settings.json");
    let existing = r#"{
      "env": {
        "ANTHROPIC_BASE_URL": "https://old-relay.example",
        "ANTHROPIC_API_KEY": "sk-old-provider-key",
        "ANTHROPIC_MODEL": "old-model-name",
        "ANTHROPIC_DEFAULT_SONNET_MODEL": "old-sonnet",
        "ANTHROPIC_DEFAULT_OPUS_MODEL": "old-opus",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL": "old-haiku",
        "ANTHROPIC_SMALL_FAST_MODEL": "old-fast",
        "ANTHROPIC_CUSTOM_HEADERS": "x-old: 1",
        "ANTHROPIC_MODEL_DESCRIPTION": "上一家服务商模型",
        "KEEP_ME": "yes"
      },
      "permissions": {"allow": ["Bash"]}
    }"#;
    let out = claude::render_settings(
        path,
        Some(existing),
        "sk-new-key-123456",
        "new-model",
        "new-small",
        "https://ai.jishuakeji.top",
    )
    .unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    let env = &v["env"];
    assert_eq!(env["ANTHROPIC_BASE_URL"], "https://ai.jishuakeji.top");
    assert_eq!(env["ANTHROPIC_AUTH_TOKEN"], "sk-new-key-123456");
    assert_eq!(env["ANTHROPIC_MODEL"], "new-model");
    assert_eq!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "new-model");
    assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "new-model");
    assert_eq!(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "new-small");
    assert_eq!(env["ANTHROPIC_SMALL_FAST_MODEL"], "new-small");
    assert_eq!(env["KEEP_ME"], "yes");
    assert!(env.get("ANTHROPIC_API_KEY").is_none());
    assert!(env.get("ANTHROPIC_CUSTOM_HEADERS").is_none());
    assert!(env.get("ANTHROPIC_MODEL_DESCRIPTION").is_none());
    assert_eq!(v["permissions"]["allow"][0], "Bash");
}

#[test]
fn codex_render_cleans_stale_provider_and_catalog() {
    let path = Path::new("config.toml");
    let existing = r#"# keep comment
model = "old-model"
model_provider = "old-custom"
model_catalog_json = "C:/old/catalog.json"
model_context_window = 999999
review_model = "old-review"
profile = "old-profile"

[model_providers.old-custom]
name = "Old"
base_url = "https://old.example/v1"
wire_api = "chat"

[mcp_servers.demo]
command = "npx"
"#;
    let out = codex::render_config(path, Some(existing), "gpt-5.6-sol", "https://ai.jishuakeji.top/v1").unwrap();
    assert!(out.contains("model = \"gpt-5.6-sol\""));
    assert!(out.contains("model_provider = \"apexlink\""));
    assert!(!out.contains("model_catalog_json"));
    assert!(!out.contains("model_context_window"));
    assert!(!out.contains("review_model"));
    assert!(!out.contains("profile = "));
    assert!(out.contains("[model_providers.apexlink]"));
    assert!(out.contains("base_url = \"https://ai.jishuakeji.top/v1\""));
    assert!(out.contains("[mcp_servers.demo]"));
    assert!(out.contains("# keep comment") || out.contains("keep comment"));
}

#[tokio::test]
async fn access_token_recovers_from_refresh_when_missing() {
    use std::cell::RefCell;

    // 场景一：访问令牌缺失、刷新令牌可用 → 自动续期拿到新令牌
    let stored = RefCell::new(None::<String>);
    let got = apexlink_helper_lib::commands::debug_ensure_access_token_tokens(
        || stored.borrow().clone(),
        true,
        |v| *stored.borrow_mut() = Some(v.to_string()),
        || Some("new-access-from-refresh".to_string()),
    )
    .await;
    assert_eq!(got.as_deref(), Some("new-access-from-refresh"));
    assert_eq!(stored.borrow().as_deref(), Some("new-access-from-refresh"));

    // 场景二：访问令牌缺失且无刷新令牌 → 不凭空生成
    let stored2 = RefCell::new(None::<String>);
    let got2 = apexlink_helper_lib::commands::debug_ensure_access_token_tokens(
        || stored2.borrow().clone(),
        false,
        |v| *stored2.borrow_mut() = Some(v.to_string()),
        || None,
    )
    .await;
    assert!(got2.is_none());
    assert!(stored2.borrow().is_none());
}

/// 刷新接口返回 401 invalid refresh token 时必须归类为 session_expired（需要重新登录），
/// 而不是网络错误；这样界面才能给出准确提示。
#[test]
fn refresh_invalid_token_maps_to_session_expired() {
    let body = r#"{"code":401,"message":"invalid refresh token","reason":"REFRESH_INVALID"}"#;
    let err = apexlink_helper_lib::services::http::parse_console(401, body, "session")
        .expect_err("401 应返回错误");
    assert_eq!(err.kind, "session_expired");

    // 网络类错误不应被误判为登录过期（保持 network/timeout 语义）
    let net = apexlink_helper_lib::services::http::parse_console(500, r#"{"code":500,"message":"boom"}"#, "session")
        .expect_err("500 应返回错误");
    assert_eq!(net.kind, "server_error");
}

// ===== v1.0.10 后端配置引擎修复测试 =====

const TEST_KEY: &str = "sk-test-123456789";
const TEST_BASE: &str = "https://api.example.com/v1";
const TEST_MODEL: &str = "test-model-1";

fn write_tmp(dir: &Path, name: &str, content: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&p, content).unwrap();
    p
}

#[test]
fn extra_tools_render_and_check_roundtrip() {
    let _g = lock_env();
    std::env::set_var("APEXLINK_SKIP_USER_ENV", "1");
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();

    // Claude Desktop：传入带 /v1 的地址也要落根地址，顶层 model 同步，旧残留清掉
    let out = extra::render_claude_desktop(
        Some(r#"{"mcpServers":{},"env":{"ANTHROPIC_API_KEY":"sk-old","ANTHROPIC_DEFAULT_FABLE_MODEL":"old","KEEP":"1"}}"#),
        TEST_BASE, TEST_KEY, TEST_MODEL, "small-1",
    ).unwrap();
    let p = write_tmp(d, "desktop.json", &out);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], "https://api.example.com");
    assert_eq!(v["env"]["ANTHROPIC_MODEL"], TEST_MODEL);
    assert_eq!(v["model"], TEST_MODEL);
    assert_eq!(v["env"]["KEEP"], "1");
    assert!(v["env"].get("ANTHROPIC_API_KEY").is_none());
    assert!(extra::check_claude_desktop(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // Gemini CLI：裸密钥（无 Bearer），旧 GOOGLE_API_KEY 清理，.env 与 settings 双一致
    let settings = extra::render_gemini(
        Some(r#"{"GOOGLE_API_KEY":"old","GEMINI_API_KEY":"Bearer sk-old"}"#),
        TEST_BASE, TEST_KEY, TEST_MODEL,
    ).unwrap();
    assert!(!settings.contains("Bearer"));
    assert!(!settings.contains("GOOGLE_API_KEY"));
    let env_text = extra::render_dotenv_with_removals(
        Some("GOOGLE_API_KEY=old\nGEMINI_API_KEY=Bearer sk-old\nKEEP=1\n"),
        &[("GEMINI_API_KEY", TEST_KEY), ("GOOGLE_GEMINI_BASE_URL", TEST_BASE), ("GEMINI_MODEL", TEST_MODEL)],
        &["GOOGLE_API_KEY"],
    );
    assert!(env_text.contains(&format!("GEMINI_API_KEY={TEST_KEY}")));
    assert!(!env_text.contains("Bearer"));
    assert!(env_text.contains("KEEP=1"));
    let sp = write_tmp(d, "gemini/settings.json", &settings);
    let ep = write_tmp(d, "gemini/.env", &env_text);
    assert!(extra::check_gemini(&sp, &ep, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // Grok Build：旧模型条目清理，default/session_summary 指向当前
    let out = extra::render_grok(
        Some("[models]\ndefault = \"old\"\n\n[model.old]\nmodel = \"old\"\nbase_url = \"https://old.example/v1\"\napi_key = \"sk-old\"\n"),
        TEST_BASE, TEST_KEY, TEST_MODEL,
    ).unwrap();
    assert!(!out.contains("sk-old"));
    let p = write_tmp(d, "grok.toml", &out);
    assert!(extra::check_grok(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // Kimi Code：旧 providers/models 清理
    let out = extra::render_kimi(
        Some("default_model = \"old/m\"\n\n[providers.old]\nbase_url = \"https://old.example/v1\"\ntype = \"openai\"\napi_key = \"sk-old\"\n\n[models.\"old/m\"]\nprovider = \"old\"\nmodel = \"m\"\n"),
        TEST_BASE, TEST_KEY, TEST_MODEL,
    ).unwrap();
    assert!(!out.contains("sk-old"));
    let p = write_tmp(d, "kimi.toml", &out);
    assert!(extra::check_kimi(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // OpenCode：默认字段双写，旧 provider 清理
    let out = extra::render_opencode(
        Some(r#"{"provider":{"old":{"options":{"baseURL":"https://old.example/v1","apiKey":"sk-old"}}},"model":"old/m","small_model":"old/s"}"#),
        TEST_BASE, TEST_KEY, TEST_MODEL,
    ).unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["model"], format!("apexlink/{TEST_MODEL}"));
    assert_eq!(v["small_model"], format!("apexlink/{TEST_MODEL}"));
    assert!(v["provider"].get("old").is_none());
    let p = write_tmp(d, "opencode.json", &out);
    assert!(extra::check_opencode(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // OpenClaw：JSON5 输入可解析，默认 primary 写入，其它 provider 保留
    let existing = "{\n  // comment\n  models: { providers: { other: { baseUrl: 'https://other.example/v1', apiKey: 'sk-other', api: 'openai-completions', models: [{id:'m'}], }, }, },\n  agents: { defaults: { model: { primary: 'other/m' } } },\n}\n";
    let out = extra::render_openclaw(Some(existing), TEST_BASE, TEST_KEY, TEST_MODEL).unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["agents"]["defaults"]["model"]["primary"], format!("apexlink/{TEST_MODEL}"));
    assert!(v["models"]["providers"].get("other").is_some());
    let p = write_tmp(d, "openclaw.json", &out);
    assert!(extra::check_openclaw(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // Hermes：重复顶层键修复为单一结构，其它字段保留
    let dup_yaml = "custom_providers:\n  - name: old\n    base_url: https://old.example/v1\ncustom_providers:\n  - name: older\n    base_url: https://older.example/v1\nfoo: bar\n";
    let out = extra::render_hermes(Some(dup_yaml), TEST_BASE, TEST_KEY, TEST_MODEL).unwrap();
    assert_eq!(out.matches("custom_providers:").count(), 1);
    assert!(out.contains("foo: bar"));
    let p = write_tmp(d, "hermes.yaml", &out);
    assert!(extra::check_hermes(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);
    let dup_path = write_tmp(d, "hermes-dup.yaml", dup_yaml);
    assert!(!extra::check_hermes(&dup_path, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // DeepSeek Harness：保持通过
    let out = extra::render_dsh(Some(r#"{"providers":{"other":{}}}"#), TEST_BASE, TEST_KEY, TEST_MODEL).unwrap();
    let p = write_tmp(d, "dsh.json", &out);
    assert!(extra::check_dsh(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // ZCode：重复 apexlink 条目去重、其它供应商保留、密钥精确校验
    let existing = r#"{"schemaVersion":1,"config":{"providerOrder":["other","apexlink"],"providerConfigRules":{"providerRules":[{"providerId":"apexlink","config":{"access":{"type":"api-key","apiKey":"sk-old"},"api":{"type":"openai-chat-completions","baseUrl":"https://old.example/v1"}}},{"providerId":"other","config":{}},{"providerId":"apexlink","config":{}}]},"defaultModelSelection":{"providerId":"other","modelId":"m"}}}"#;
    let out = extra::render_zcode(Some(existing), TEST_BASE, TEST_KEY, TEST_MODEL).unwrap();
    let v: Value = serde_json::from_str(&out).unwrap();
    let rules = v["config"]["providerConfigRules"]["providerRules"].as_array().unwrap();
    assert_eq!(rules.iter().filter(|r| r["providerId"] == "apexlink").count(), 1);
    assert!(rules.iter().any(|r| r["providerId"] == "other"));
    assert_eq!(v["config"]["providerOrder"][0], "apexlink");
    assert_eq!(v["config"]["defaultModelSelection"]["modelId"], TEST_MODEL);
    let p = write_tmp(d, "zcode.json", &out);
    assert!(extra::check_zcode(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);
    assert!(!extra::check_zcode(&p, TEST_BASE, Some("sk-wrong-key"), TEST_MODEL).configured);

    // Pi：models + settings 双文件
    let models = extra::render_pi_models(Some(r#"{"providers":{"other":{}}}"#), TEST_BASE, TEST_KEY, TEST_MODEL).unwrap();
    let settings = extra::render_pi_settings(Some(r#"{"theme":"dark"}"#), TEST_MODEL).unwrap();
    let mp = write_tmp(d, "pi/models.json", &models);
    let sp2 = write_tmp(d, "pi/settings.json", &settings);
    assert!(extra::check_pi(&mp, &sp2, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // MiniMax Code：旧 custom_provider 清理，默认模型格式
    let out = extra::render_minimax(
        Some("custom_provider:\n  old:\n    options:\n      baseURL: https://old.example/v1\n      apiKey: sk-old\ndefaultModel: custom_provider:old/m\n"),
        TEST_BASE, TEST_KEY, TEST_MODEL,
    ).unwrap();
    assert!(!out.contains("sk-old"));
    let p = write_tmp(d, "minimax.yaml", &out);
    assert!(extra::check_minimax(&p, TEST_BASE, Some(TEST_KEY), TEST_MODEL).configured);

    // Antigravity：settings 落盘；环境变量备份 written 更新、原值保留
    let out = extra::render_antigravity(Some("{}"), "https://api.example.com", TEST_MODEL).unwrap();
    let p = write_tmp(d, "antigravity.json", &out);
    assert!(extra::check_antigravity(&p, "https://api.example.com", Some(TEST_KEY), TEST_MODEL).configured);
    let backup1 = extra::antigravity_env_backup_value(None, "sk-first-key", "https://api.example.com");
    let backup2 = extra::antigravity_env_backup_value(Some(&backup1), TEST_KEY, "https://api.example.com");
    let bv: Value = serde_json::from_str(&backup2).unwrap();
    assert_eq!(bv["written"]["GEMINI_API_KEY"], TEST_KEY);

    std::env::remove_var("APEXLINK_SKIP_USER_ENV");
}

#[test]
fn codex_render_cleans_profile_and_oauth_residue() {
    let existing = "model = \"old\"\nprofile = \"old-profile\"\nopenai_base_url = \"https://old.example/v1\"\n\n[profiles.old-profile]\nmodel = \"old\"\n\n[model_providers.apexlink]\nname = \"Old\"\nbase_url = \"https://old.example/v1\"\nenv_key = \"OLD_KEY\"\n";
    let out = codex::render_config(Path::new("config.toml"), Some(existing), TEST_MODEL, TEST_BASE).unwrap();
    assert!(!out.contains("profile"));
    assert!(!out.contains("env_key"));
    assert!(!out.contains("openai_base_url"));
    let auth = codex::render_auth(
        Path::new("auth.json"),
        Some(r#"{"auth_mode":"chatgpt","tokens":{"access_token":"x"},"OTHER":"keep"}"#),
        TEST_KEY,
    ).unwrap();
    let v: Value = serde_json::from_str(&auth).unwrap();
    assert_eq!(v["auth_mode"], "apikey");
    assert!(v.get("tokens").is_none());
    assert_eq!(v["OTHER"], "keep");
}

#[test]
fn apply_execute_rolls_back_on_verify_failure() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let settings = home.join(".claude").join("settings.json");
    std::fs::write(&settings, r#"{"env":{"KEEP":"original"}}"#).unwrap();
    let paths = apply::ConfigPaths {
        claude_settings: settings.clone(),
        codex_config: home.join(".codex").join("config.toml"),
        codex_auth: home.join(".codex").join("auth.json"),
    };
    let tools = ToolSelection { claude_code: true, codex: false };
    let models = vec![TEST_MODEL.to_string()];
    let mut plan = apply::build_plan(&paths, &tools, TEST_KEY, TEST_MODEL, &models, "https://api.example.com", TEST_BASE).unwrap();
    // 篡改计划内容制造读盘校验失败：模型与期望不一致
    plan.entries[0].content = plan.entries[0].content.replace(TEST_MODEL, "wrong-model");
    let mut state = AppState::default();
    let err = apply::execute(&data, &plan, &mut state).unwrap_err();
    assert_eq!(err.kind, "verify_failed");
    // 已回滚到原文件，快照未更新
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), r#"{"env":{"KEEP":"original"}}"#);
    assert!(state.file_snapshots.is_empty());
}

#[test]
fn apply_execute_openclaw_end_to_end() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(home.join(".openclaw")).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::fs::write(
        home.join(".openclaw").join("openclaw.json"),
        "{\n  agents: { defaults: { model: { primary: 'old/m' } } },\n}\n",
    ).unwrap();
    let paths = apply::ConfigPaths {
        claude_settings: home.join(".claude").join("settings.json"),
        codex_config: home.join(".codex").join("config.toml"),
        codex_auth: home.join(".codex").join("auth.json"),
    };
    let tools = ToolSelection { claude_code: false, codex: false };
    let models = vec![TEST_MODEL.to_string()];
    let mut plan = apply::build_plan(&paths, &tools, TEST_KEY, TEST_MODEL, &models, "https://api.example.com", TEST_BASE).unwrap();
    plan.extras = apply::build_extra_plans(&["openclaw".to_string()], TEST_KEY, TEST_BASE, TEST_MODEL, TEST_MODEL).unwrap();
    let mut state = AppState::default();
    let res = apply::execute(&data, &plan, &mut state).unwrap();
    assert_eq!(res.files.len(), 1);
    let text = std::fs::read_to_string(home.join(".openclaw").join("openclaw.json")).unwrap();
    assert!(text.contains(&format!("apexlink/{TEST_MODEL}")));
    assert!(state.applied_extra_tools.iter().any(|x| x == "openclaw"));
    // 备份可还原到写入前
    let restored = backup::restore_backup(&data, &res.backup_id, true).unwrap();
    assert_eq!(restored.files.len(), 1);
    let text2 = std::fs::read_to_string(home.join(".openclaw").join("openclaw.json")).unwrap();
    assert!(text2.contains("old/m"));
}

#[test]
fn custom_skill_chinese_name_slug_and_orphan_uninstall() {
    let _g = lock_env();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("APEXLINK_HELPER_HOME", &home);
    std::env::set_var("APEXLINK_HELPER_DATA_DIR", &data);
    let mut manifest = std::collections::BTreeMap::new();
    let slug = skills::install_custom(
        "代码审查123",
        "# 代码审查\n\n检查代码。",
        &["claude".to_string()],
        &mut manifest,
    ).unwrap();
    // 目录名不能只剩数字，必须带稳定哈希后缀
    assert!(!slug.chars().all(|c| c.is_ascii_digit()), "slug={slug}");
    assert!(slug.starts_with("skill-"), "slug={slug}");
    let dir = home.join(".claude").join("skills").join(&slug);
    assert!(dir.join("SKILL.md").is_file());
    assert!(dir.join(skills::SKILL_META_FILE).is_file());
    assert_eq!(manifest.get(&slug).unwrap().name.as_deref(), Some("代码审查123"));
    // manifest 丢失时靠元数据仍能列出并卸载
    let mut empty_manifest = std::collections::BTreeMap::new();
    let res = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let list = skills::list(&res, &empty_manifest);
    let view = list.iter().find(|v| v.slug == slug).expect("孤儿技能应可列出");
    assert_eq!(view.name, "代码审查123");
    skills::uninstall(&slug, &mut empty_manifest).unwrap();
    assert!(!dir.exists());
}
