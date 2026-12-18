use std::collections::BTreeMap;
use std::path::Path;

use crate::error::AppError;

pub const SERVICE_NAME: &str = "top.apexlink.helper";
pub const KEY_API_KEY: &str = "api_key";
pub const KEY_ACCESS_TOKEN: &str = "access_token";
pub const KEY_REFRESH_TOKEN: &str = "refresh_token";

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, AppError>;
    fn set(&self, name: &str, value: &str) -> Result<(), AppError>;
    fn delete(&self, name: &str) -> Result<(), AppError>;
}

/// 生产环境：Windows 凭据管理器（DPAPI 保护）
pub struct KeyringStore;

impl SecretStore for KeyringStore {
    fn get(&self, name: &str) -> Result<Option<String>, AppError> {
        let entry = keyring::Entry::new(SERVICE_NAME, name)
            .map_err(|e| AppError::new("secret", format!("无法访问本机凭据存储：{e}")))?;
        match entry.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::new("secret", format!("读取本机凭据失败：{e}"))),
        }
    }

    fn set(&self, name: &str, value: &str) -> Result<(), AppError> {
        let entry = keyring::Entry::new(SERVICE_NAME, name)
            .map_err(|e| AppError::new("secret", format!("无法访问本机凭据存储：{e}")))?;
        entry
            .set_password(value)
            .map_err(|e| AppError::new("secret", format!("保存到本机凭据失败：{e}")))
    }

    fn delete(&self, name: &str) -> Result<(), AppError> {
        let entry = keyring::Entry::new(SERVICE_NAME, name)
            .map_err(|e| AppError::new("secret", format!("无法访问本机凭据存储：{e}")))?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::new("secret", format!("清除本机凭据失败：{e}"))),
        }
    }
}

/// 仅测试模式使用（APEXLINK_HELPER_TEST_MODE=1）：把测试密钥存到隔离的数据目录，不碰真实凭据管理器
pub struct FileSecretStore {
    path: std::path::PathBuf,
}

impl FileSecretStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("test-secrets.json"),
        }
    }

    fn load(&self) -> BTreeMap<String, String> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, map: &BTreeMap<String, String>) -> Result<(), AppError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::io("创建测试数据目录失败", e))?;
        }
        let text = serde_json::to_string_pretty(map).unwrap_or_else(|_| "{}".into());
        crate::services::fsutil::atomic_write(&self.path, text.as_bytes())
    }
}

impl SecretStore for FileSecretStore {
    fn get(&self, name: &str) -> Result<Option<String>, AppError> {
        Ok(self.load().get(name).cloned())
    }

    fn set(&self, name: &str, value: &str) -> Result<(), AppError> {
        let mut map = self.load();
        map.insert(name.to_string(), value.to_string());
        self.save(&map)
    }

    fn delete(&self, name: &str) -> Result<(), AppError> {
        let mut map = self.load();
        map.remove(name);
        self.save(&map)
    }
}

pub fn create_secret_store(data_dir: &Path) -> Box<dyn SecretStore> {
    // 仅调试构建允许文件凭据模式（配合 APEXLINK_HELPER_* 测试环境变量），
    // 发布版一律走 Windows 凭据管理器，避免密钥明文落盘。
    #[cfg(debug_assertions)]
    {
        if std::env::var("APEXLINK_HELPER_TEST_MODE").map(|v| v == "1").unwrap_or(false) {
            return Box::new(FileSecretStore::new(data_dir));
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = data_dir;
    Box::new(KeyringStore)
}
