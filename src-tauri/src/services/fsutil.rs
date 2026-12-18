use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::AppError;

pub fn now_iso() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, AppError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AppError::io(&format!("读取 {} 失败", path.display()), e)),
    }
}

pub fn read_text_optional(path: &Path) -> Result<Option<String>, AppError> {
    match read_optional(path)? {
        Some(bytes) => match String::from_utf8(bytes) {
            // Windows 编辑器/PowerShell 常写 UTF-8 BOM，serde_json/toml 解析会直接失败；
            // 读入时剥掉，写回时统一无 BOM，避免「点确认无反应」式静默解析失败
            Ok(s) => Ok(Some(s.strip_prefix('\u{feff}').map(|x| x.to_string()).unwrap_or(s))),
            Err(e) => Err(AppError::config_parse(
                &path.display().to_string(),
                format!("文件不是有效的 UTF-8 文本：{e}"),
            )),
        },
        None => Ok(None),
    }
}

/// 同目录临时文件 + 原子替换，避免写一半损坏配置
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::io(&format!("创建目录 {} 失败", parent.display()), e))?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_name = format!(
        ".{}.{}.apexlink.tmp",
        file_name,
        std::process::id()
    );
    let tmp: PathBuf = path.with_file_name(tmp_name);
    {
        use std::io::Write;
        let mut f = fs::File::create(&tmp)
            .map_err(|e| AppError::io(&format!("创建临时文件 {} 失败", tmp.display()), e))?;
        f.write_all(bytes)
            .map_err(|e| AppError::io(&format!("写入临时文件 {} 失败", tmp.display()), e))?;
        f.sync_all().ok();
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        AppError::io(&format!("替换 {} 失败", path.display()), e)
    })?;
    Ok(())
}
