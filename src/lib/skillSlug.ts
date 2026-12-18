/**
 * 技能名称 -> 安全落盘目录名（slug）。
 * 显示名可以是中文，但目录名只用小写字母、数字和连字符，
 * 避免中文名直接当目录名在不同工具/系统上出问题。
 * 前端把 name（显示名）与 slug（目录名）分开传给后端，
 * 后端应以 slug 落盘、以 name 展示；旧后端忽略多余的 slug 参数。
 */

const RESERVED = new Set([
  "con", "prn", "aux", "nul",
  "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
  "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
]);

/** 纯中文等无 ASCII 字符时，用名称的稳定哈希生成 slug，同一名称每次结果一致 */
function hashSlug(name: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < name.length; i++) {
    h ^= name.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return `skill-${h.toString(36)}`;
}

export function skillSlugFromName(name: string): string {
  const ascii = name
    .trim()
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/-+$/g, "");
  if (ascii && !RESERVED.has(ascii)) return ascii;
  if (ascii) return `${ascii}-skill`;
  return hashSlug(name.trim());
}

/** 校验显示名：返回错误文案，null 表示通过。空名允许（后端用 SKILL.md 里的 name） */
export function validateSkillName(name: string): string | null {
  const v = name.trim();
  if (!v) return null;
  if (v.length > 64) return "技能名称太长，请控制在 64 个字符以内。";
  if (/[\\/:*?"<>|\u0000-\u001f]/.test(v)) {
    return "技能名称不能包含 \\ / : * ? \" < > | 等路径符号。";
  }
  if (/^\.+$/.test(v) || v.startsWith(".")) return "技能名称不能以点开头。";
  if (RESERVED.has(v.toLowerCase())) return "这个名称是系统保留名，请换一个。";
  return null;
}

/** 从 SKILL.md 的 YAML frontmatter 里取 name（仅用于 slug 预览与校验） */
export function skillNameFromContent(content: string): string | null {
  const m = content.match(/^---\s*\r?\n([\s\S]*?)\r?\n---/);
  if (!m) return null;
  const line = m[1].split(/\r?\n/).find((l) => /^\s*name\s*:/.test(l));
  if (!line) return null;
  const v = line.replace(/^\s*name\s*:\s*/, "").trim().replace(/^["']|["']$/g, "");
  return v || null;
}

/** 文件导入：文件名主体转安全 slug，保留扩展名，避免中文文件名直接落盘 */
export function safeSkillFileName(fileName: string): string {
  const dot = fileName.lastIndexOf(".");
  const base = dot > 0 ? fileName.slice(0, dot) : fileName;
  const ext = dot > 0 ? fileName.slice(dot).toLowerCase() : "";
  const safeExt = /^\.[a-z0-9]+$/.test(ext) ? ext : "";
  // SKILL.md 这类通用名保持原样，后端靠内容识别
  if (/^skill$/i.test(base.trim())) return `SKILL${safeExt || ".md"}`;
  return `${skillSlugFromName(base)}${safeExt}`;
}
