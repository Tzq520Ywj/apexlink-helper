use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::services::crypto;

// 接口域名、更新地址与签名盐全部来自构建期品牌配置（brand.config.json / brand.config.example.json，
// 由 build.rs 生成到 crate::brand）。源码中不再硬编码任何站点域名或密钥，便于公开仓库白标构建。
fn hex_decode(s: &str) -> Vec<u8> {
    let s = s.trim();
    let mut out = Vec::with_capacity(s.len() / 2);
    let b = s.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        let hi = (b[i] as char).to_digit(16);
        let lo = (b[i + 1] as char).to_digit(16);
        if let (Some(h), Some(l)) = (hi, lo) {
            out.push(((h << 4) | l) as u8);
        }
        i += 2;
    }
    out
}

pub fn console_host() -> String {
    crate::brand::CONSOLE_HOST.to_string()
}

pub fn gateway_host() -> String {
    crate::brand::API_HOST.to_string()
}

pub fn gateway_fallback_host() -> String {
    crate::brand::FALLBACK_API_HOST.to_string()
}

pub fn default_update_base() -> String {
    let host = console_host();
    let path = crate::brand::UPDATE_PATH;
    if host.is_empty() {
        String::new()
    } else {
        format!("https://{}{}", host, path)
    }
}

fn signing_key() -> Zeroizing<Vec<u8>> {
    Zeroizing::new(hex_decode(crate::brand::REQUEST_SIGNING_SALT_HEX))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 客户端请求签名头：时间戳 + 随机数 + HMAC-SHA256 防重放/防篡改。
/// 签名串：`ts\nnonce\nMETHOD\npath_and_query\nsha256(body_hex)`（与服务端中间件约定一致）。
pub fn sign_headers(method: &str, path_and_query: &str, body: &[u8]) -> Vec<(String, String)> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        .to_string();
    let nonce = crypto::random_hex(16);
    let body_hash = crypto::sha256_hex_bytes(body);
    let canonical = format!(
        "{}\n{}\n{}\n{}\n{}",
        ts,
        nonce,
        method.to_uppercase(),
        path_and_query,
        body_hash
    );
    let key = signing_key();
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("hmac accepts any key size");
    mac.update(canonical.as_bytes());
    let sig = hex(&mac.finalize().into_bytes());
    vec![
        ("X-ApexLink-Timestamp".to_string(), ts),
        ("X-ApexLink-Nonce".to_string(), nonce),
        ("X-ApexLink-Signature".to_string(), sig),
        ("X-ApexLink-Client".to_string(), "ApexLinkHelper".to_string()),
    ]
}

/// 反调试检测（Windows）。返回 true 表示检测到调试器 / 远程调试器。
/// 可通过环境变量 APEXLINK_DISABLE_ANTI_DEBUG=1 或远程配置关闭，避免误伤。
pub fn anti_debug_detected() -> bool {
    if std::env::var("APEXLINK_DISABLE_ANTI_DEBUG").map(|v| v == "1").unwrap_or(false) {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn IsDebuggerPresent() -> i32;
            fn CheckRemoteDebuggerPresent(h: *mut core::ffi::c_void, pb: *mut i32) -> i32;
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
        }
        unsafe {
            if IsDebuggerPresent() != 0 {
                return true;
            }
            let mut present: i32 = 0;
            if CheckRemoteDebuggerPresent(GetCurrentProcess(), &mut present) != 0 && present != 0 {
                return true;
            }
        }
    }
    false
}

/// 记录安全事件（不包含密钥/密码/请求体）
pub fn log_security(data_dir: &std::path::Path, msg: &str) {
    let path = data_dir.join("security.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(f, "[{}] {}", crate::services::fsutil::now_iso(), msg);
    }
}

/// 关键校验逻辑的手工控制流加固：不透明谓词 + 强制内联
#[inline(always)]
pub fn opaque_true(x: u32) -> bool {
    ((x.wrapping_mul(0x9e3779b1) ^ 0xa5a5a5a5) & 1) == ((x & 1) ^ 1)
}
