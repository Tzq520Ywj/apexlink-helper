use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use crate::error::AppError;
use crate::models::SkillView;
use crate::services::fsutil::{atomic_write, now_iso};
use crate::services::paths;
use crate::state::SkillRecord;

pub struct SkillPreset {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub skill_md: PathBuf,
}

fn find_skills_root(resource_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        resource_dir.join("resources").join("skills"),
        resource_dir.join("skills"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("skills"),
    ];
    candidates.into_iter().find(|p| p.is_dir())
}

fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut description = None;
    let mut lines = text.lines();
    if lines.next().map(|l| l.trim()) != Some("---") {
        return (name, description);
    }
    for line in lines {
        let l = line.trim();
        if l == "---" {
            break;
        }
        if let Some(v) = l.strip_prefix("name:") {
            name = Some(v.trim().trim_matches('"').trim_matches('\'').to_string());
        } else if let Some(v) = l.strip_prefix("description:") {
            description = Some(v.trim().trim_matches('"').trim_matches('\'').to_string());
        }
    }
    (name, description)
}

fn body_summary(text: &str) -> String {
    let mut in_fm = false;
    for (i, line) in text.lines().enumerate() {
        let l = line.trim();
        if i == 0 && l == "---" {
            in_fm = true;
            continue;
        }
        if in_fm {
            if l == "---" {
                in_fm = false;
            }
            continue;
        }
        if !l.is_empty() && !l.starts_with('#') {
            let s: String = l.chars().take(80).collect();
            return s;
        }
    }
    "自定义技能".to_string()
}

pub fn load_presets(resource_dir: &Path) -> Vec<SkillPreset> {
    let Some(root) = find_skills_root(resource_dir) else {
        return vec![];
    };
    let mut presets = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for entry in rd.flatten() {
            let dir = entry.path();
            let skill_md = dir.join("SKILL.md");
            if !skill_md.is_file() {
                continue;
            }
            let slug = match dir.file_name().and_then(|n| n.to_str()) {
                Some(s) => s.to_string(),
                None => continue,
            };
            let text = fs::read_to_string(&skill_md).unwrap_or_default();
            let (name, description) = parse_frontmatter(&text);
            presets.push(SkillPreset {
                slug: slug.clone(),
                name: name.unwrap_or_else(|| slug.clone()),
                description: description.unwrap_or_default(),
                skill_md,
            });
        }
    }
    presets.sort_by(|a, b| a.slug.cmp(&b.slug));
    presets
}

fn record_targets(rec: &SkillRecord) -> Vec<String> {
    if rec.targets.is_empty() {
        vec!["claude".to_string()]
    } else {
        rec.targets.clone()
    }
}

fn target_has_file(target: &str, slug: &str) -> bool {
    paths::skills_dir_for(target)
        .join(slug)
        .join("SKILL.md")
        .is_file()
}

pub fn list(resource_dir: &Path, manifest: &BTreeMap<String, SkillRecord>) -> Vec<SkillView> {
    let disabled_dir = paths::disabled_skills_dir(&paths::data_dir());
    let presets = load_presets(resource_dir);
    let mut out = Vec::new();
    let mut seen = BTreeMap::new();

    for p in presets {
        let rec = manifest.get(&p.slug);
        let targets = rec.map(record_targets).unwrap_or_else(|| vec!["claude".into()]);
        let active = targets.iter().any(|t| target_has_file(t, &p.slug))
            || target_has_file("claude", &p.slug);
        let disabled = disabled_dir.join(&p.slug).join("SKILL.md").is_file();
        let installed = active || (rec.is_some() && disabled) || (rec.is_some() && active);
        let enabled = active && rec.map(|r| r.enabled).unwrap_or(true);
        seen.insert(p.slug.clone(), true);
        out.push(SkillView {
            slug: p.slug,
            name: p.name,
            description: p.description,
            installed,
            enabled,
            custom: false,
            targets,
        });
    }

    let mut customs: Vec<(&String, &SkillRecord)> = manifest
        .iter()
        .filter(|(slug, r)| {
            !seen.contains_key(*slug)
                && (r.custom == Some(true) || !seen.contains_key(*slug))
        })
        .collect();
    customs.sort_by(|a, b| a.1.installed_at.cmp(&b.1.installed_at));
    for (slug, rec) in customs {
        let mut targets = record_targets(rec);
        // 自定义技能若在任选目标目录中存在即视为已安装
        let disabled = disabled_dir.join(slug).join("SKILL.md").is_file();
        if targets.is_empty() {
            targets = vec!["claude".into()];
        }
        let active = targets.iter().any(|t| target_has_file(t, slug));
        let installed = active || disabled;
        out.push(SkillView {
            slug: slug.clone(),
            name: rec
                .name
                .clone()
                .unwrap_or_else(|| slug_to_title(slug)),
            description: rec.description.clone().unwrap_or_default(),
            installed,
            enabled: rec.enabled && active,
            custom: true,
            targets,
        });
    }

    // 孤儿目录：manifest 丢失但目录内有本软件元数据文件的技能，仍列出以便卸载/停用
    let known: std::collections::BTreeSet<String> = out.iter().map(|v| v.slug.clone()).collect();
    for target in ["claude", "codex"] {
        let root = paths::skills_dir_for(target);
        if let Ok(rd) = fs::read_dir(&root) {
            for entry in rd.flatten() {
                let dir = entry.path();
                let Some(slug) = dir.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else {
                    continue;
                };
                if known.contains(&slug) || out.iter().any(|v| v.slug == slug) {
                    continue;
                }
                if !dir.join("SKILL.md").is_file() {
                    continue;
                }
                if let Some(rec) = read_skill_meta(&dir) {
                    let mut targets = record_targets(&rec);
                    if targets.is_empty() {
                        targets = vec![target.to_string()];
                    }
                    out.push(SkillView {
                        slug: slug.clone(),
                        name: rec.name.clone().unwrap_or_else(|| slug_to_title(&slug)),
                        description: rec.description.clone().unwrap_or_default(),
                        installed: true,
                        enabled: true,
                        custom: rec.custom.unwrap_or(true),
                        targets,
                    });
                }
            }
        }
    }
    out
}

fn slug_to_title(slug: &str) -> String {
    slug.replace('-', " ")
}

/// 目录名 slug：纯英文名保持原样（兼容已装技能）；
/// 含中文等非 ASCII 字符时拼稳定哈希后缀，避免「代码审查123」只剩数字「123」、
/// 纯中文名彼此撞名。显示名另存 manifest 与目录内元数据文件，不靠目录名承载。
fn slugify(name: &str) -> String {
    let mut ascii_part = String::new();
    let mut last_dash = false;
    let mut has_non_ascii_word = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            ascii_part.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else {
            if ch.is_alphanumeric() {
                has_non_ascii_word = true;
            }
            if !last_dash && !ascii_part.is_empty() {
                ascii_part.push('-');
                last_dash = true;
            }
        }
    }
    while ascii_part.ends_with('-') {
        ascii_part.pop();
    }
    let digits_only = !ascii_part.is_empty() && ascii_part.chars().all(|c| c.is_ascii_digit());
    if !has_non_ascii_word && !ascii_part.is_empty() && !digits_only {
        let mut out = ascii_part;
        if out.len() > 48 {
            out.truncate(48);
            while out.ends_with('-') {
                out.pop();
            }
        }
        return out;
    }
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(name.trim().as_bytes());
    let mut hex = String::new();
    for b in d.iter().take(4) {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    let base = if ascii_part.is_empty() || digits_only {
        "skill".to_string()
    } else {
        let mut b = ascii_part;
        if b.len() > 39 {
            b.truncate(39);
            while b.ends_with('-') {
                b.pop();
            }
        }
        b
    };
    format!("{base}-{hex}")
}

/// 技能目录内元数据文件名：manifest 丢失时靠它找回显示名与归属，卸载能定位
pub const SKILL_META_FILE: &str = ".apexlink-skill.json";

fn write_skill_meta(dir: &Path, slug: &str, rec: &SkillRecord) {
    let meta = serde_json::json!({
        "slug": slug,
        "name": rec.name,
        "description": rec.description,
        "custom": rec.custom,
        "targets": rec.targets,
        "installedAt": rec.installed_at,
    });
    let _ = atomic_write(
        &dir.join(SKILL_META_FILE),
        serde_json::to_string_pretty(&meta).unwrap_or_default().as_bytes(),
    );
}

fn read_skill_meta(dir: &Path) -> Option<SkillRecord> {
    let text = fs::read_to_string(dir.join(SKILL_META_FILE)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(SkillRecord {
        enabled: true,
        installed_at: v.get("installedAt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        version: "1".into(),
        name: v.get("name").and_then(|x| x.as_str()).map(|s| s.to_string()),
        description: v.get("description").and_then(|x| x.as_str()).map(|s| s.to_string()),
        custom: v.get("custom").and_then(|x| x.as_bool()),
        targets: v
            .get("targets")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default(),
    })
}

/// manifest 没有时，从各目标目录的元数据文件找回记录（证明是本软件安装的）
fn find_record(slug: &str, manifest: &BTreeMap<String, SkillRecord>) -> Option<SkillRecord> {
    if let Some(rec) = manifest.get(slug) {
        return Some(rec.clone());
    }
    for target in ["claude", "codex"] {
        let dir = paths::skills_dir_for(target).join(slug);
        if let Some(rec) = read_skill_meta(&dir) {
            return Some(rec);
        }
    }
    let disabled = paths::disabled_skills_dir(&paths::data_dir()).join(slug);
    read_skill_meta(&disabled)
}

fn unique_slug(base: &str, manifest: &BTreeMap<String, SkillRecord>) -> String {
    let mut slug = base.to_string();
    let mut n = 2;
    loop {
        let taken_manifest = manifest.contains_key(&slug);
        let taken_fs = paths::skills_dir_for("claude").join(&slug).exists()
            || paths::skills_dir_for("codex").join(&slug).exists();
        if !taken_manifest && !taken_fs {
            return slug;
        }
        slug = format!("{base}-{n}");
        n += 1;
    }
}

fn ensure_frontmatter(content: &str, name: &str, description: &str) -> String {
    let trimmed = content.trim_start();
    if trimmed.starts_with("---") {
        let has_close = trimmed
            .lines()
            .skip(1)
            .any(|l| l.trim() == "---");
        if has_close {
            return content.to_string();
        }
    }
    let desc = description.replace('\n', " ");
    format!(
        "---\nname: {name}\ndescription: {desc}\n---\n\n{}",
        content.trim()
    )
}

pub fn install(
    resource_dir: &Path,
    slug: &str,
    manifest: &mut BTreeMap<String, SkillRecord>,
) -> Result<(), AppError> {
    let preset = load_presets(resource_dir)
        .into_iter()
        .find(|p| p.slug == slug)
        .ok_or_else(|| AppError::new("skill", "找不到该技能。"))?;
    let target_dir = paths::skills_dir_for("claude").join(slug);
    let target_md = target_dir.join("SKILL.md");
    let disabled_dir = paths::disabled_skills_dir(&paths::data_dir());
    let disabled_md = disabled_dir.join(slug).join("SKILL.md");

    if target_md.is_file() && !manifest.contains_key(slug) {
        return Err(AppError::new(
            "skill_conflict",
            format!(
                "技能目录里已存在同名技能「{slug}」，但不是本软件安装的。为避免覆盖你的内容，请先手动处理。"
            ),
        ));
    }

    let body = fs::read(&preset.skill_md)
        .map_err(|e| AppError::io("读取内置技能文件失败", e))?;

    if disabled_md.is_file() && manifest.contains_key(slug) {
        fs::create_dir_all(&target_dir).map_err(|e| AppError::io("创建技能目录失败", e))?;
        atomic_write(&target_md, &body)?;
        let _ = fs::remove_dir_all(disabled_dir.join(slug));
    } else {
        if target_dir.exists() && !manifest.contains_key(slug) {
            return Err(AppError::new(
                "skill_conflict",
                format!("技能目录里已存在同名目录「{slug}」，但不是本软件安装的，未做覆盖。"),
            ));
        }
        atomic_write(&target_md, &body)?;
    }

    let prev = manifest.get(slug).cloned();
    let rec = SkillRecord {
        enabled: true,
        installed_at: prev
            .as_ref()
            .map(|p| p.installed_at.clone())
            .unwrap_or_else(now_iso),
        version: "1".into(),
        name: Some(preset.name),
        description: Some(preset.description),
        custom: Some(false),
        targets: vec!["claude".into()],
    };
    write_skill_meta(&target_dir, slug, &rec);
    manifest.insert(slug.to_string(), rec);
    Ok(())
}

/// 安装用户自定义技能（粘贴 / 文件 / 链接最终都走这里）
pub fn install_custom(
    name_hint: &str,
    content: &str,
    targets: &[String],
    manifest: &mut BTreeMap<String, SkillRecord>,
) -> Result<String, AppError> {
    let content = content.trim();
    if content.is_empty() {
        return Err(AppError::new("invalid_input", "技能内容不能为空，请粘贴 SKILL.md 内容。"));
    }
    let mut valid_targets: Vec<String> = Vec::new();
    for t in targets {
        if t == "claude" || t == "codex" {
            if !valid_targets.contains(t) {
                valid_targets.push(t.clone());
            }
        } else {
            return Err(AppError::new("invalid_input", format!("不支持的安装目标：{t}")));
        }
    }
    if valid_targets.is_empty() {
        return Err(AppError::new(
            "invalid_input",
            "请至少选择一个安装目标（Claude Code 或 Codex）。",
        ));
    }

    let (fm_name, fm_desc) = parse_frontmatter(content);
    let name = {
        let hinted = name_hint.trim();
        if !hinted.is_empty() {
            hinted.to_string()
        } else if let Some(n) = fm_name.clone().filter(|s| !s.trim().is_empty()) {
            n
        } else {
            "自定义技能".to_string()
        }
    };
    let description = fm_desc
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| body_summary(content));

    let body = if fm_name.is_none() {
        ensure_frontmatter(content, &name, &description)
    } else {
        content.to_string()
    };

    let slug = unique_slug(&slugify(&name), manifest);

    for t in &valid_targets {
        let dir = paths::skills_dir_for(t).join(&slug);
        atomic_write(&dir.join("SKILL.md"), body.as_bytes())?;
    }
    let disabled_dir = paths::disabled_skills_dir(&paths::data_dir()).join(&slug);
    if disabled_dir.exists() {
        let _ = fs::remove_dir_all(&disabled_dir);
    }

    let rec = SkillRecord {
        enabled: true,
        installed_at: now_iso(),
        version: "1".into(),
        name: Some(name),
        description: Some(description),
        custom: Some(true),
        targets: valid_targets.clone(),
    };
    for t in &valid_targets {
        write_skill_meta(&paths::skills_dir_for(t).join(&slug), &slug, &rec);
    }
    manifest.insert(slug.clone(), rec);
    Ok(slug)
}

/// 从上传的文件内容导入：支持 SKILL.md / .md / .txt / .zip（取其中的 SKILL.md 或首个 .md）
pub fn install_from_file_bytes(
    file_name: &str,
    bytes: &[u8],
    targets: &[String],
    manifest: &mut BTreeMap<String, SkillRecord>,
) -> Result<String, AppError> {
    if bytes.is_empty() {
        return Err(AppError::new("invalid_input", "文件内容为空。"));
    }
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(AppError::new("invalid_input", "文件过大（超过 2MB）。"));
    }
    let lower = file_name.to_lowercase();
    let is_zip = lower.ends_with(".zip") || bytes.starts_with(b"PK\x03\x04");
    if is_zip {
        let reader = Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(reader)
            .map_err(|e| AppError::new("invalid_input", format!("压缩包无法解析：{e}")))?;
        let mut chosen: Option<(usize, String)> = None;
        for i in 0..archive.len() {
            if let Ok(entry) = archive.by_index(i) {
                let name = entry.name().to_string();
                let l = name.to_lowercase();
                if l.ends_with("skill.md") || (l.ends_with(".md") && !l.ends_with("/readme.md")) {
                    let priority = if l.ends_with("skill.md") { 0 } else { 1 };
                    if chosen.as_ref().map(|(p, _)| priority < *p).unwrap_or(true) {
                        chosen = Some((priority, name));
                    }
                }
            }
        }
        let Some((_, entry_name)) = chosen else {
            return Err(AppError::new(
                "invalid_input",
                "压缩包里没有找到 SKILL.md 或 .md 技能文件。",
            ));
        };
        let mut entry = archive
            .by_name(&entry_name)
            .map_err(|e| AppError::new("invalid_input", format!("读取压缩包条目失败：{e}")))?;
        let mut text = String::new();
        entry
            .read_to_string(&mut text)
            .map_err(|e| AppError::new("invalid_input", format!("读取技能文件失败：{e}")))?;
        let hint = "";
        return install_custom(hint, &text, targets, manifest);
    }

    let text = String::from_utf8(bytes.to_vec())
        .map_err(|_| AppError::new("invalid_input", "文件不是有效的 UTF-8 文本（请上传 SKILL.md）。"))?;
    let hint = if lower.ends_with("skill.md") {
        ""
    } else {
        file_name
            .trim_end_matches(".md")
            .trim_end_matches(".txt")
            .trim()
    };
    install_custom(hint, &text, targets, manifest)
}

pub fn set_enabled(
    slug: &str,
    enabled: bool,
    manifest: &mut BTreeMap<String, SkillRecord>,
) -> Result<(), AppError> {
    let rec = find_record(slug, manifest)
        .ok_or_else(|| AppError::new("not_ready", "该技能尚未安装，请先安装。"))?;
    let targets = record_targets(&rec);
    let disabled_root = paths::disabled_skills_dir(&paths::data_dir());
    let disabled_dir = disabled_root.join(slug);
    let disabled_md = disabled_dir.join("SKILL.md");

    if enabled {
        if targets.iter().any(|t| target_has_file(t, slug)) {
            if let Some(r) = manifest.get_mut(slug) {
                r.enabled = true;
            }
            return Ok(());
        }
        if !disabled_md.is_file() {
            return Err(AppError::new("not_ready", "找不到该技能的已停用文件，请重新安装。"));
        }
        let bytes = fs::read(&disabled_md).map_err(|e| AppError::io("读取已停用技能失败", e))?;
        for t in &targets {
            let dir = paths::skills_dir_for(t).join(slug);
            atomic_write(&dir.join("SKILL.md"), &bytes)?;
            write_skill_meta(&dir, slug, &rec);
        }
        let _ = fs::remove_dir_all(&disabled_dir);
    } else {
        if !targets.iter().any(|t| target_has_file(t, slug)) {
            if let Some(r) = manifest.get_mut(slug) {
                r.enabled = false;
            }
            return Ok(());
        }
        // 备份一份到停用目录，再从各目标目录移除
        let mut content: Option<Vec<u8>> = None;
        for t in &targets {
            let md = paths::skills_dir_for(t).join(slug).join("SKILL.md");
            if md.is_file() {
                if content.is_none() {
                    content = fs::read(&md).ok();
                }
            }
        }
        if let Some(bytes) = content {
            atomic_write(&disabled_md, &bytes)?;
            write_skill_meta(&disabled_dir, slug, &rec);
        }
        for t in &targets {
            let dir = paths::skills_dir_for(t).join(slug);
            if dir.exists() {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }

    match manifest.get_mut(slug) {
        Some(r) => r.enabled = enabled,
        None => {
            let mut r = rec.clone();
            r.enabled = enabled;
            manifest.insert(slug.to_string(), r);
        }
    }
    Ok(())
}

pub fn uninstall(
    slug: &str,
    manifest: &mut BTreeMap<String, SkillRecord>,
) -> Result<(), AppError> {
    let rec = find_record(slug, manifest)
        .ok_or_else(|| AppError::new("not_ready", "该技能不是本软件安装的，未做删除。"))?;
    let mut targets = record_targets(&rec);
    // 元数据证明是本软件装的，两个目标目录都扫一遍，避免 targets 记录不全时删不干净
    for t in ["claude", "codex"] {
        let dir = paths::skills_dir_for(t).join(slug);
        if dir.join(SKILL_META_FILE).is_file() && !targets.iter().any(|x| x == t) {
            targets.push(t.to_string());
        }
    }
    for t in &targets {
        let dir = paths::skills_dir_for(t).join(slug);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| AppError::io("删除技能失败", e))?;
        }
    }
    let disabled_dir = paths::disabled_skills_dir(&paths::data_dir()).join(slug);
    if disabled_dir.exists() {
        fs::remove_dir_all(&disabled_dir).map_err(|e| AppError::io("删除停用技能失败", e))?;
    }
    manifest.remove(slug);
    Ok(())
}

/// 从 GitHub / Gitee 链接抓取 SKILL.md 内容（仅允许白名单域名，https）
pub async fn fetch_skill_from_url(url: &str) -> Result<String, AppError> {
    let raw = url.trim();
    if raw.is_empty() {
        return Err(AppError::new("invalid_input", "请填写链接。"));
    }
    if !raw.starts_with("https://") {
        return Err(AppError::new("invalid_input", "只支持 https:// 链接。"));
    }
    let u = reqwest::Url::parse(raw)
        .map_err(|_| AppError::new("invalid_input", "链接格式不正确。"))?;
    let host = u.host_str().unwrap_or("").to_lowercase();
    let candidates = match host.as_str() {
        "raw.githubusercontent.com" => vec![raw.to_string()],
        "github.com" => github_candidates(&u),
        "gitee.com" => gitee_candidates(&u),
        "raw.giteeusercontent.com" => vec![raw.to_string()],
        _ => {
            return Err(AppError::new(
                "invalid_input",
                "目前仅支持 GitHub / Gitee 的仓库或文件链接（raw.githubusercontent.com、github.com、gitee.com）。",
            ))
        }
    };
    let mut last_err: Option<String> = None;
    for candidate in candidates {
        let resp = crate::services::http::client()
            .get(&candidate)
            .header("Accept", "text/plain, */*")
            .send()
            .await;
        match resp {
            Ok(r) => {
                let status = r.status().as_u16();
                if status == 200 {
                    let text = r.text().await.unwrap_or_default();
                    if text.len() > 512 * 1024 {
                        return Err(AppError::new("invalid_input", "链接内容过大（超过 512KB）。"));
                    }
                    if text.trim().is_empty() || text.trim_start().starts_with("<!DOCTYPE") || text.trim_start().starts_with("<html") {
                        last_err = Some("链接返回的不是技能文件（可能是网页）".into());
                        continue;
                    }
                    return Ok(text);
                }
                last_err = Some(format!("HTTP {status}"));
            }
            Err(e) => last_err = Some(e.to_string()),
        }
    }
    Err(AppError::new(
        "fetch_failed",
        "链接导入失败：没有取到 SKILL.md 内容。请确认仓库公开可见、链接指向 SKILL.md 或包含 SKILL.md 的目录。",
    )
    .with_detail(last_err.unwrap_or_default()))
}

fn github_candidates(u: &reqwest::Url) -> Vec<String> {
    let segs: Vec<&str> = u.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return vec![];
    }
    let owner = segs[0];
    let repo = segs[1];
    if segs.len() == 2 {
        return vec![
            format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/SKILL.md"),
            format!("https://raw.githubusercontent.com/{owner}/{repo}/main/SKILL.md"),
            format!("https://raw.githubusercontent.com/{owner}/{repo}/master/SKILL.md"),
        ];
    }
    if segs.len() >= 4 {
        match segs[2] {
            "blob" => {
                let rest = segs[3..].join("/");
                return vec![format!("https://raw.githubusercontent.com/{owner}/{repo}/{rest}")];
            }
            "tree" => {
                let branch = segs[3];
                let rest = segs[4..].join("/");
                let base = format!("https://raw.githubusercontent.com/{owner}/{repo}/{branch}");
                if rest.ends_with(".md") || rest.to_lowercase().ends_with("skill.md") {
                    return vec![format!("{base}/{rest}")];
                }
                return vec![
                    format!("{base}/{rest}/SKILL.md"),
                    format!("{base}/{rest}.md"),
                ];
            }
            _ => {}
        }
    }
    vec![]
}

fn gitee_candidates(u: &reqwest::Url) -> Vec<String> {
    let segs: Vec<&str> = u.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return vec![];
    }
    let owner = segs[0];
    let repo = segs[1];
    if segs.len() == 2 {
        return vec![
            format!("https://gitee.com/{owner}/{repo}/raw/HEAD/SKILL.md"),
            format!("https://gitee.com/{owner}/{repo}/raw/master/SKILL.md"),
            format!("https://gitee.com/{owner}/{repo}/raw/main/SKILL.md"),
        ];
    }
    if segs.len() >= 4 {
        match segs[2] {
            "blob" => {
                let rest = segs[3..].join("/");
                return vec![format!("https://gitee.com/{owner}/{repo}/raw/{rest}")];
            }
            "tree" => {
                let branch = segs[3];
                let rest = segs[4..].join("/");
                let base = format!("https://gitee.com/{owner}/{repo}/raw/{branch}");
                if rest.ends_with(".md") {
                    return vec![format!("{base}/{rest}")];
                }
                return vec![format!("{base}/{rest}/SKILL.md")];
            }
            _ => {}
        }
    }
    vec![]
}

#[allow(dead_code)]
pub fn preset_paths_for_test() -> PathBuf {
    paths::claude_skills_dir()
}
