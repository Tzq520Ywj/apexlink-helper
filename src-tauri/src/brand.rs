//! 品牌与站点参数（白标化）。
//! 真实值来自仓库根目录 brand.config.json（本地忽略，不入公开仓库），
//! 公开仓库默认回退 brand.config.example.json（占位域名 example.com）。
//! 由 src-tauri/build.rs 在编译期生成常量，源码中不得再硬编码站点名称/域名/密钥。

include!(concat!(env!("OUT_DIR"), "/brand_generated.rs"));

/// 品牌配置完整性自检：build.rs 对缺失字段生成空字符串，启动时列出缺项便于定位，
/// 不阻断启动（公开仓库示例配置的 security 段可为空，故不在此列）。
pub fn missing_fields() -> Vec<&'static str> {
    let fields: [(&str, &str); 8] = [
        ("brand.productName", PRODUCT_NAME),
        ("brand.companyName", COMPANY_NAME),
        ("brand.officialZoneLabel", OFFICIAL_ZONE_LABEL),
        ("brand.supportName", SUPPORT_NAME),
        ("endpoints.consoleHost", CONSOLE_HOST),
        ("endpoints.apiHost", API_HOST),
        ("endpoints.fallbackApiHost", FALLBACK_API_HOST),
        ("endpoints.updatePath", UPDATE_PATH),
    ];
    fields
        .into_iter()
        .filter(|(_, v)| v.trim().is_empty())
        .map(|(name, _)| name)
        .collect()
}
