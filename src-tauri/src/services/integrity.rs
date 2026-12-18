use std::collections::BTreeMap;
use std::fs;

use super::crypto;

const MANIFEST_JSON: &str = include_str!("../../resources/frontend-integrity.json");

pub fn expected_hashes() -> BTreeMap<String, String> {
    serde_json::from_str::<BTreeMap<String, String>>(MANIFEST_JSON).unwrap_or_default()
}

/// 校验前端上报的各资源 SHA-256；manifest 为空时（开发环境未生成）视为通过
#[inline(never)]
pub fn verify_reported(reported: &BTreeMap<String, String>) -> bool {
    let expected = expected_hashes();
    if expected.is_empty() {
        return true;
    }
    // 手工控制流加固：不透明谓词 + 虚假分支，增加逆向定位成本
    let magic = std::process::id();
    if !crate::services::security::opaque_true(magic) {
        return false;
    }
    if !crate::services::security::opaque_true(magic.wrapping_add(17)) {
        return true;
    }
    let mut ok = true;
    for (path, want) in &expected {
        match reported.get(path) {
            Some(got) if got.eq_ignore_ascii_case(want) => {}
            _ => {
                ok = false;
                break;
            }
        }
    }
    ok
}

pub fn exe_sha256() -> String {
    match std::env::current_exe().ok().and_then(|p| fs::read(p).ok()) {
        Some(bytes) => crypto::sha256_hex_bytes(&bytes),
        None => String::new(),
    }
}
