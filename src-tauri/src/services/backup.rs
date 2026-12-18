use std::fs;
use std::path::{Path, PathBuf};

use crate::error::AppError;
use crate::models::{BackupFileEntry, BackupManifest, FileResult, RestoreResult};
use crate::services::crypto;
use crate::services::fsutil::{atomic_write, now_iso, read_optional, sha256_hex};
use crate::services::paths;

fn backup_root(data_dir: &Path) -> PathBuf {
    paths::backups_dir(data_dir)
}

fn new_backup_id(root: &Path) -> String {
    let base = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut id = base.clone();
    let mut n = 2;
    while root.join(&id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn dedupe(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in paths {
        if !out.iter().any(|x| x == p) {
            out.push(p.clone());
        }
    }
    out
}

/// 把即将被修改的文件原样备份到数据目录 backups/<时间戳>/ 下
pub fn create_backup(
    data_dir: &Path,
    reason: &str,
    paths: &[PathBuf],
) -> Result<BackupManifest, AppError> {
    let root = backup_root(data_dir);
    fs::create_dir_all(&root).map_err(|e| AppError::io("创建备份目录失败", e))?;
    let id = new_backup_id(&root);
    let dir = root.join(&id);
    fs::create_dir_all(&dir).map_err(|e| AppError::io("创建备份目录失败", e))?;

    let mut entries = Vec::new();
    for (idx, path) in dedupe(paths).iter().enumerate() {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let backup_name = format!("{:02}-{}", idx + 1, file_name);
        let original = path.to_string_lossy().to_string();
        match read_optional(path)? {
            Some(bytes) => {
                let digest = sha256_hex(&bytes);
                atomic_write(&dir.join(&backup_name), &crypto::encrypt(&bytes))?;
                entries.push(BackupFileEntry {
                    original_path: original,
                    backup_name,
                    existed: true,
                    sha256: Some(digest),
                });
            }
            None => {
                entries.push(BackupFileEntry {
                    original_path: original,
                    backup_name,
                    existed: false,
                    sha256: None,
                });
            }
        }
    }

    let manifest = BackupManifest {
        id: id.clone(),
        created_at: now_iso(),
        reason: reason.to_string(),
        files: entries,
    };
    let manifest_text = serde_json::to_string_pretty(&manifest)
        .map_err(|e| AppError::new("backup", format!("写入备份清单失败：{e}")))?;
    atomic_write(&dir.join("manifest.json"), &crypto::encrypt_text(&manifest_text))?;
    Ok(manifest)
}

pub fn list_backups(data_dir: &Path) -> Vec<BackupManifest> {
    let root = backup_root(data_dir);
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for entry in rd.flatten() {
            let path = entry.path().join("manifest.json");
            if let Ok(bytes) = fs::read(&path) {
                if let Ok(text) = crypto::decrypt_text(&bytes) {
                    if let Ok(m) = serde_json::from_str::<BackupManifest>(&text) {
                        out.push(m);
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

fn valid_backup_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 还原备份：先全量校验（解密+哈希）再动手；先把当前文件做安全备份，然后回拷；
/// 中途失败尝试用安全备份回滚。原本不存在、现在存在的文件仅在 remove_created=true 时删除。
/// 若备份含 Antigravity 环境变量备份文件，同步还原用户环境变量。
pub fn restore_backup(
    data_dir: &Path,
    id: &str,
    remove_created: bool,
) -> Result<RestoreResult, AppError> {
    if !valid_backup_id(id) {
        return Err(AppError::new("backup", "备份编号不合法。"));
    }
    let dir = backup_root(data_dir).join(id);
    let manifest_path = dir.join("manifest.json");
    let manifest_bytes = fs::read(&manifest_path)
        .map_err(|_| AppError::new("backup", "找不到该备份或备份清单已损坏。"))?;
    let manifest_text = crypto::decrypt_text(&manifest_bytes)
        .map_err(|_| AppError::new("backup", "备份清单解密失败（可能被篡改）。"))?;
    let manifest: BackupManifest = serde_json::from_str(&manifest_text)
        .map_err(|e| AppError::new("backup", format!("备份清单无法解析：{e}")))?;

    // 预校验：全部条目先解密并核对哈希，任一损坏都不动任何文件
    let mut payloads: Vec<Option<Vec<u8>>> = Vec::new();
    for entry in &manifest.files {
        if entry.existed {
            let backup_file = dir.join(&entry.backup_name);
            let enc_bytes = fs::read(&backup_file).map_err(|e| {
                AppError::io(&format!("读取备份文件 {} 失败", backup_file.display()), e)
            })?;
            let bytes = crypto::decrypt(&enc_bytes)
                .map_err(|_| AppError::new("backup", "备份文件解密失败（可能被篡改）。"))?;
            if let Some(expected) = &entry.sha256 {
                if &sha256_hex(&bytes) != expected {
                    return Err(AppError::new(
                        "backup",
                        format!("备份文件 {} 哈希校验失败，已取消还原。", entry.original_path),
                    ));
                }
            }
            payloads.push(Some(bytes));
        } else {
            payloads.push(None);
        }
    }

    // Antigravity 环境变量：还原前先记下当前备份文件内容（删除新建文件时靠它还原原值）
    let env_backup_path = paths::antigravity_env_backup_path();
    let env_backup_before = fs::read_to_string(&env_backup_path).ok();
    let touches_env_backup = manifest
        .files
        .iter()
        .any(|f| PathBuf::from(&f.original_path) == env_backup_path);

    let current_paths: Vec<PathBuf> = manifest
        .files
        .iter()
        .map(|f| PathBuf::from(&f.original_path))
        .collect();
    let safety = create_backup(data_dir, "restore-safety", &current_paths)?;

    let mut results = Vec::new();
    let mut failure: Option<AppError> = None;
    for (entry, payload) in manifest.files.iter().zip(payloads.iter()) {
        let original = PathBuf::from(&entry.original_path);
        let original_display = entry.original_path.clone();
        match payload {
            Some(bytes) => match atomic_write(&original, bytes) {
                Ok(()) => results.push(FileResult {
                    path: original_display,
                    action: "restored".into(),
                    message: "已还原".into(),
                }),
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            },
            None if remove_created => match fs::remove_file(&original) {
                Ok(()) => results.push(FileResult {
                    path: original_display,
                    action: "removed".into(),
                    message: "原本不存在，已删除".into(),
                }),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => results.push(FileResult {
                    path: original_display,
                    action: "unchanged".into(),
                    message: "原本不存在，当前也不存在".into(),
                }),
                Err(e) => {
                    failure = Some(AppError::io(
                        &format!("删除 {} 失败", original.display()),
                        e,
                    ));
                    break;
                }
            },
            None => results.push(FileResult {
                path: original_display,
                action: "skipped".into(),
                message: "原本不存在，已保留当前文件".into(),
            }),
        }
    }

    if let Some(e) = failure {
        // 用安全备份把已动过的文件回滚，尽力而为并把结果写进错误详情
        let rb = rollback_from_manifest(data_dir, &safety);
        let detail = if rb.is_empty() {
            format!("已用安全备份 {} 回滚", safety.id)
        } else {
            format!("安全备份 {} 回滚异常：{}", safety.id, rb.join("；"))
        };
        return Err(e.with_detail(detail));
    }

    if touches_env_backup {
        // 还原后的备份文件内容优先；文件被删除（原本不存在）则用还原前内容里的原值
        let text = fs::read_to_string(&env_backup_path)
            .ok()
            .or(env_backup_before);
        if let Some(text) = text {
            crate::services::configs::extra::restore_antigravity_env_from_backup(&text);
        }
    }

    Ok(RestoreResult {
        safety_backup_id: safety.id,
        restored_from: manifest.id,
        files: results,
    })
}

fn rollback_from_manifest(data_dir: &Path, manifest: &BackupManifest) -> Vec<String> {
    let dir = backup_root(data_dir).join(&manifest.id);
    let mut errors = Vec::new();
    for entry in &manifest.files {
        let original = PathBuf::from(&entry.original_path);
        if entry.existed {
            match fs::read(dir.join(&entry.backup_name))
                .ok()
                .and_then(|b| crypto::decrypt(&b).ok())
            {
                Some(plain) => {
                    if let Err(e) = atomic_write(&original, &plain) {
                        errors.push(format!("{}：{}", entry.original_path, e.message));
                    }
                }
                None => errors.push(format!("{}：安全备份读取失败", entry.original_path)),
            }
        } else if original.exists() {
            if let Err(e) = fs::remove_file(&original) {
                errors.push(format!("{}：删除失败 {e}", entry.original_path));
            }
        }
    }
    errors
}

pub fn backup_dir(data_dir: &Path, id: &str) -> Result<PathBuf, AppError> {
    if !valid_backup_id(id) {
        return Err(AppError::new("backup", "备份编号不合法。"));
    }
    Ok(backup_root(data_dir).join(id))
}
