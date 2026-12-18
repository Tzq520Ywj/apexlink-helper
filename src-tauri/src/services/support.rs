use serde_json::json;

use crate::error::AppError;
use crate::models::{ChatMessage, ChatReply, ModelCatalog};
use crate::services::http::{self, gateway_error};
use crate::services::remote_config;

/// 默认客服提示词使用运行时配置的域名，避免多处写死域名文案。
pub fn default_system_prompt() -> String {
    let api_host = http::api_base()
        .replace("https://", "")
        .replace("http://", "");
    let console_host = http::console_base()
        .replace("https://", "")
        .replace("http://", "");
    let company = crate::brand::COMPANY_NAME;
    let product = crate::brand::PRODUCT_NAME;
    let official = crate::brand::OFFICIAL_ZONE_LABEL;
    format!(
        r#"你是{company}的智能客服。你只回答与{company} API 中转站相关的问题：
- 接入配置：Claude Code、Codex、{product}客户端、密钥、接口地址 {api_host}、控制台 {console_host}、分组与模型选择
- 账户与计费：充值、到账、余额、订阅套餐、分组倍率、额度与限流
- 常见报错：401 密钥无效、403 无权限、404 模型不在分组、429 限流、5xx、超时、响应慢
- 技能库、MCP 配置、备份还原等客户端使用问题
- 自定义接口（我的接口）：用户自填 Base URL 与密钥，仅支持一键配置和连接测试，不走{official}客服
规则：
1. 对不属于上述范围的问题（闲聊、写代码、通用知识、其他产品）礼貌拒绝，并说明你只负责{company}接入与使用问题。
2. 回答简洁、具体、可操作；不编造不存在的功能、价格、接口或活动；不确定时明确说明不确定。
3. 涉及账号异常、退款、投诉、需要人工核实的问题，或你无法解决时，明确引导用户点击页面上的「转人工客服」按钮或到控制台 /tickets 提交工单。
4. 用中文回答，不要输出 Markdown 表格，尽量用短句和步骤。"#
    )
}

/// 兜底的低价模型优先级（按已知单价从低到高排列，只在用户分组可用模型里选择）。
const CHEAP_MODEL_PRIORITY: &[&str] = &[
    "deepseek-v4.1-flash",
    "glm-5.3-flash",
    "minimax-m3.1-flash",
    "hy4flash",
    "claude-haiku-5-5",
    "codex-auto-review",
    "gpt-5.6-sol",
    "glm-5.3",
    "minimax-m4",
    "gpt-6-sol",
];

fn model_price_score(catalog: &ModelCatalog, model: &str) -> Option<f64> {
    let mut best: Option<f64> = None;
    for g in &catalog.groups {
        for m in &g.models {
            if m.name != model {
                continue;
            }
            let p = m.pricing.as_ref().or(m.official_pricing.as_ref());
            if let Some(p) = p {
                let inp = p.input_price.unwrap_or(0.0);
                let out = p.output_price.unwrap_or(0.0);
                if inp > 0.0 || out > 0.0 {
                    let score = inp + out;
                    if best.map(|b| score < b).unwrap_or(true) {
                        best = Some(score);
                    }
                }
            }
        }
    }
    best
}

/// 选择客服使用的低价模型：
/// 1) 远程配置指定的 supportModel（必须在当前可用模型中）；
/// 2) 模型目录中当前可用模型里输入+输出单价最低的；
/// 3) 已知低价模型优先级列表里第一个可用的；
/// 4) 当前可用模型列表第一个。
/// 永远不会默认使用用户当前所选的高倍率模型。
pub fn pick_support_model(
    configured: Option<&str>,
    available_models: &[String],
    catalog: Option<&ModelCatalog>,
) -> Option<String> {
    if available_models.is_empty() {
        return configured
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if let Some(cfg) = configured.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if available_models.iter().any(|m| m == cfg) {
            return Some(cfg.to_string());
        }
    }
    if let Some(cat) = catalog {
        let mut best: Option<(f64, String)> = None;
        for m in available_models {
            if let Some(score) = model_price_score(cat, m) {
                if best.as_ref().map(|(b, _)| score < *b).unwrap_or(true) {
                    best = Some((score, m.clone()));
                }
            }
        }
        if let Some((_, m)) = best {
            return Some(m);
        }
    }
    for pref in CHEAP_MODEL_PRIORITY {
        if let Some(m) = available_models.iter().find(|m| m.as_str() == *pref) {
            return Some(m.clone());
        }
    }
    available_models.first().cloned()
}

/// 用用户自己的密钥调用本站 /v1/chat/completions（非流式，简单可靠），模型由调用方指定为低价客服模型。
pub async fn chat(
    key: &str,
    model: &str,
    history: &[ChatMessage],
) -> Result<ChatReply, AppError> {
    if model.trim().is_empty() {
        return Err(AppError::not_ready(
            "当前还没有可用模型，请先完成密钥接入并选择分组。",
        ));
    }
    let system_prompt = remote_config::support_system_prompt()
        .unwrap_or_else(default_system_prompt);

    let mut msgs = vec![json!({ "role": "system", "content": system_prompt })];
    // 只带最近 12 条上下文，避免超长
    let start = history.len().saturating_sub(12);
    for m in &history[start..] {
        let role = if m.role == "assistant" { "assistant" } else { "user" };
        let content: String = m.content.chars().take(4000).collect();
        if !content.trim().is_empty() {
            msgs.push(json!({ "role": role, "content": content }));
        }
    }
    if msgs.len() == 1 {
        return Err(AppError::new("invalid_input", "请输入你的问题。"));
    }

    let body = json!({
        "model": model,
        "messages": msgs,
        "max_tokens": 600,
        "temperature": 0.3,
        "stream": false
    });
    let raw = http::send_api(|base| {
        http::signed_request(
            reqwest::Method::POST,
            &format!("{base}/v1/chat/completions"),
            Some(key),
            Some(&body),
        )
    })
    .await?;
    if raw.status != 200 {
        return Err(gateway_error(raw.status, &raw.body));
    }
    let v: serde_json::Value = serde_json::from_str(&raw.body).map_err(|_| {
        AppError::new(
            "bad_response",
            "客服接口返回了无法识别的内容，请稍后重试。",
        )
        .with_detail(http::truncate(&raw.body))
    })?;
    let content = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if content.is_empty() {
        return Err(AppError::new(
            "empty_reply",
            "客服没有返回内容，请稍后再试，或点击「转人工客服」提交工单。",
        ));
    }
    Ok(ChatReply {
        content,
        model: model.to_string(),
    })
}
