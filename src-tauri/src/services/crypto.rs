use std::sync::OnceLock;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};

use crate::error::AppError;
use crate::services::secret_store::SecretStore;

pub const KEY_LOCAL_DATA: &str = "local_data_key";
const MAGIC: &[u8; 6] = b"ALENC1";

static LOCAL_KEY: OnceLock<[u8; 32]> = OnceLock::new();

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char).to_digit(16)?;
        let lo = (bytes[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

/// 初始化本地数据主密钥：36 字节随机数经 Windows 凭据管理器保存
pub fn init_with_secrets(secrets: &dyn SecretStore) -> Result<(), AppError> {
    if LOCAL_KEY.get().is_some() {
        return Ok(());
    }
    let existing = secrets.get(KEY_LOCAL_DATA)?;
    let key = match existing.as_deref().and_then(hex_decode).and_then(|v| {
        if v.len() == 32 {
            let mut a = [0u8; 32];
            a.copy_from_slice(&v);
            Some(a)
        } else {
            None
        }
    }) {
        Some(k) => k,
        None => {
            let mut k = [0u8; 32];
            getrandom::getrandom(&mut k)
                .map_err(|e| AppError::new("crypto", format!("生成本地加密密钥失败：{e}")))?;
            secrets.set(KEY_LOCAL_DATA, &hex_encode(&k))?;
            k
        }
    };
    let _ = LOCAL_KEY.set(key);
    Ok(())
}

/// 测试用固定主密钥（仅 debug 构建测试）
pub fn init_for_tests(key: [u8; 32]) {
    let _ = LOCAL_KEY.set(key);
}

fn key() -> [u8; 32] {
    // 未初始化（仅单元测试场景）时使用固定回退，发布版在 setup 阶段一定先初始化
    LOCAL_KEY.get().copied().unwrap_or([0x5a; 32])
}

pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.len() >= MAGIC.len() + 12 && bytes.starts_with(MAGIC)
}

pub fn encrypt(bytes: &[u8]) -> Vec<u8> {
    let k = key();
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&k));
    let mut nonce_bytes = [0u8; 12];
    let _ = getrandom::getrandom(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    match cipher.encrypt(nonce, bytes) {
        Ok(ct) => {
            let mut out = Vec::with_capacity(MAGIC.len() + 12 + ct.len());
            out.extend_from_slice(MAGIC);
            out.extend_from_slice(&nonce_bytes);
            out.extend_from_slice(&ct);
            out
        }
        Err(_) => bytes.to_vec(),
    }
}

pub fn decrypt(bytes: &[u8]) -> Result<Vec<u8>, AppError> {
    if !is_encrypted(bytes) {
        // 兼容旧版明文文件（启动后会以密文重写）
        return Ok(bytes.to_vec());
    }
    let k = key();
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&k));
    let nonce_bytes = &bytes[MAGIC.len()..MAGIC.len() + 12];
    let ct = &bytes[MAGIC.len() + 12..];
    let nonce = Nonce::from_slice(nonce_bytes);
    cipher
        .decrypt(nonce, ct)
        .map_err(|_| AppError::new("crypto", "本地数据解密失败（密钥可能已更换或文件被篡改）"))
}

pub fn encrypt_text(text: &str) -> Vec<u8> {
    encrypt(text.as_bytes())
}

pub fn decrypt_text(bytes: &[u8]) -> Result<String, AppError> {
    let plain = decrypt(bytes)?;
    String::from_utf8(plain).map_err(|_| AppError::new("crypto", "本地数据不是有效的 UTF-8 文本"))
}

pub fn random_hex(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    let _ = getrandom::getrandom(&mut buf);
    hex_encode(&buf)
}

pub fn sha256_hex_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex_encode(&h.finalize())
}
