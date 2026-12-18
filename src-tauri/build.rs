use std::env;
use std::fs;
use std::path::PathBuf;

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "")
}

fn get(v: &serde_json::Value, section: &str, key: &str) -> String {
    v.get(section)
        .and_then(|s| s.get(key))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn main() {
    // 品牌配置（白标）：优先 APEXLINK_BRAND_CONFIG 环境变量，其次 ../brand.config.json（本地真实配置，不入库），
    // 最后回退 ../brand.config.example.json（占位域名 example.com，保证公开仓库可干净构建）。
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = manifest.parent().map(|p| p.to_path_buf()).unwrap_or(manifest.clone());
    let local = root.join("brand.config.json");
    let example = root.join("brand.config.example.json");
    let cfg_path = match env::var("APEXLINK_BRAND_CONFIG") {
        Ok(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ if local.exists() => local.clone(),
        _ => example.clone(),
    };
    println!("cargo:rerun-if-changed={}", cfg_path.display());
    println!("cargo:rerun-if-changed={}", local.display());
    println!("cargo:rerun-if-env-changed=APEXLINK_BRAND_CONFIG");

    let text = fs::read_to_string(&cfg_path).unwrap_or_else(|_| "{}".to_string());
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));

    let mut out = String::new();
    out.push_str("// 由 build.rs 根据 brand.config.json / brand.config.example.json 生成，请勿手改\n");
    out.push_str(&format!("pub const PRODUCT_NAME: &str = \"{}\";\n", esc(&get(&v, "brand", "productName"))));
    out.push_str(&format!("pub const PRODUCT_NAME_EN: &str = \"{}\";\n", esc(&get(&v, "brand", "productNameEn"))));
    out.push_str(&format!("pub const COMPANY_NAME: &str = \"{}\";\n", esc(&get(&v, "brand", "companyName"))));
    out.push_str(&format!("pub const OFFICIAL_ZONE_LABEL: &str = \"{}\";\n", esc(&get(&v, "brand", "officialZoneLabel"))));
    out.push_str(&format!("pub const SUPPORT_NAME: &str = \"{}\";\n", esc(&get(&v, "brand", "supportName"))));
    out.push_str(&format!("pub const DEFAULT_SUPPORT_MODEL: &str = \"{}\";\n", esc(&get(&v, "brand", "defaultSupportModel"))));
    out.push_str(&format!("pub const CONSOLE_HOST: &str = \"{}\";\n", esc(&get(&v, "endpoints", "consoleHost"))));
    out.push_str(&format!("pub const API_HOST: &str = \"{}\";\n", esc(&get(&v, "endpoints", "apiHost"))));
    out.push_str(&format!("pub const FALLBACK_API_HOST: &str = \"{}\";\n", esc(&get(&v, "endpoints", "fallbackApiHost"))));
    out.push_str(&format!("pub const UPDATE_PATH: &str = \"{}\";\n", esc(&get(&v, "endpoints", "updatePath"))));
    out.push_str(&format!("pub const REMOTE_CONFIG_URL: &str = \"{}\";\n", esc(&get(&v, "endpoints", "remoteConfigUrl"))));
    out.push_str(&format!("pub const UPDATER_URL: &str = \"{}\";\n", esc(&get(&v, "endpoints", "updaterUrl"))));
    out.push_str(&format!("pub const CONFIG_SIGNING_PUBKEY_HEX: &str = \"{}\";\n", esc(&get(&v, "security", "configSigningPublicKeyHex"))));
    out.push_str(&format!("pub const REQUEST_SIGNING_SALT_HEX: &str = \"{}\";\n", esc(&get(&v, "security", "requestSigningSaltHex"))));

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let dest = out_dir.join("brand_generated.rs");
    fs::write(&dest, out).expect("write brand_generated.rs");

    tauri_build::build()
}
