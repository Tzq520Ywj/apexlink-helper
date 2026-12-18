#!/usr/bin/env node
// 开源发布前密钥扫描：扫全仓文本文件，命中只报文件、行号、类别与打码片段，绝不输出密钥原值。
// 用法：node scripts/scan-secrets.mjs [--strict]
//   默认：打印全部命中（含疑似占位符，标注「疑似占位」），退出码 0。
//   --strict：存在「疑似真实」命中时退出码 1，可挂到 CI / 发布前检查。
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const strict = process.argv.includes("--strict");

const SKIP_DIRS = new Set([
  ".git", "node_modules", "dist", "target", "gen", ".tauri",
]);
const SKIP_EXT = new Set([
  ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".icns",
  ".exe", ".dll", ".zip", ".gz", ".woff", ".woff2", ".ttf", ".otf",
]);
// 锁文件只扫高危模式（sk- / 私钥 / 令牌），跳过完整性哈希造成的长十六进制误报。
const LOCK_FILES = new Set(["package-lock.json", "Cargo.lock"]);

// 每条规则：[类别, 正则（捕获组 1 为要打码的值，无捕获组则整段打码）, 是否高危]
const RULES = [
  ["API 密钥 sk-", /\b(sk-[A-Za-z0-9_-]{12,})/g, true],
  ["私钥标记", /(-----BEGIN [A-Z ]*PRIVATE KEY-----)/g, true],
  ["GitHub 令牌", /\b(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})/g, true],
  ["AWS 访问密钥", /\b(AKIA[0-9A-Z]{16})\b/g, true],
  ["Slack 令牌", /\b(xox[baprs]-[A-Za-z0-9-]{10,})/g, true],
  ["Bearer 令牌", /\bBearer\s+([A-Za-z0-9._~+/=-]{20,})/g, true],
  ["Turnstile 密钥形态", /\b(0x4AAAA[A-Za-z0-9_-]{10,})/g, true],
  ["密码/密钥字段赋值", /(?:password|passwd|pwd|secret|api[_-]?key|access[_-]?token|private[_-]?key|turnstile[_-]?(?:secret|key)|site[_-]?key)\s*["']?\s*[:=]\s*["']([^"'\s]{8,})["']/gi, true],
  ["安全字段长值", /(?:configSigningPublicKeyHex|requestSigningSaltHex)\s*["']?\s*[:=]\s*["']([0-9a-fA-F]{32,})["']/g, false],
  ["个人路径 C:\\Users\\", /[A-Za-z]:\\Users\\([^\\\s"'<>{}]+)/g, false],
  ["IPv4 地址", /\b((?:\d{1,3}\.){3}\d{1,3})\b/g, false],
  ["长十六进制串", /\b([0-9a-fA-F]{64,})\b/g, false],
];
const HIGH_ONLY = new Set(["API 密钥 sk-", "私钥标记", "GitHub 令牌", "AWS 访问密钥", "Slack 令牌", "Bearer 令牌", "Turnstile 密钥形态"]);

const PLACEHOLDER_HINTS = [
  /example/i, /your[-_ ]?/i, /xxxx/i, /placeholder/i, /占位/, /你的/, /示例/,
  /<[^>]+>/, /\$\{/, /process\.env/, /env::var/, /import\.meta\.env/,
  /^(true|false|null|undefined)$/i, /localhost/i, /^127\.0\.0\.1$/, /^0\.0\.0\.0$/,
  /^(public|default|user|username)$/i,
];

function classify(value, line, file) {
  if (PLACEHOLDER_HINTS.some((re) => re.test(value))) return "疑似占位";
  // 测试夹具常见的假值特征
  if (/(test|fake|dummy|mock|sample|1234|site-key-test|[-_]old[-_]|[-_]new[-_])/i.test(value)) return "疑似占位";
  // 私钥文件路径不是私钥本身
  if (/^[A-Za-z]:[\\/].*\.(key|pem)$/i.test(value)) return "疑似占位";
  // 完整性哈希（sha256 等）不是密钥
  if (/sha256|integrity/i.test(line) || /integrity/i.test(file)) return "疑似占位";
  if (/占位|示例|example|your[-_ ]/i.test(line) && value.length < 40) return "疑似占位";
  return "疑似真实";
}

function* walk(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(entry.name)) yield* walk(path.join(dir, entry.name));
    } else if (entry.isFile()) {
      yield path.join(dir, entry.name);
    }
  }
}

const hits = [];
const suspiciousFiles = [];

for (const file of walk(root)) {
  const rel = path.relative(root, file).split(path.sep).join("/");
  const base = path.basename(file);
  // 文件名层面的高危文件（不读内容）
  if (/\.(key|pem|p12|pfx)$/i.test(base) || /^\.env(\..+)?$/.test(base)) {
    suspiciousFiles.push(rel);
  }
  if (SKIP_EXT.has(path.extname(base).toLowerCase())) continue;
  let text;
  try {
    text = fs.readFileSync(file, "utf8");
  } catch {
    continue;
  }
  if (text.includes("\0")) continue; // 二进制
  const isLock = LOCK_FILES.has(base);
  const lines = text.split(/\r?\n/);
  lines.forEach((line, idx) => {
    for (const [category, regex] of RULES) {
      if (isLock && !HIGH_ONLY.has(category)) continue;
      regex.lastIndex = 0;
      let m;
      while ((m = regex.exec(line)) !== null) {
        const value = m[1] ?? m[0];
        hits.push({
          file: rel,
          line: idx + 1,
          category,
          verdict: classify(value, line, rel),
          masked: `***[已打码，长度 ${value.length}]`,
        });
        if (m.index === regex.lastIndex) regex.lastIndex += 1;
      }
    }
  });
}

// 同一文件同一行同一类别去重合并计数
const merged = new Map();
for (const h of hits) {
  const key = `${h.file}:${h.line}:${h.category}:${h.verdict}`;
  const prev = merged.get(key);
  if (prev) prev.count += 1;
  else merged.set(key, { ...h, count: 1 });
}
const rows = [...merged.values()].sort(
  (a, b) => a.file.localeCompare(b.file) || a.line - b.line,
);
const real = rows.filter((r) => r.verdict === "疑似真实");

console.log(`扫描根目录：${root}`);
console.log(`命中 ${rows.length} 处（疑似真实 ${real.length} 处，疑似占位 ${rows.length - real.length} 处），高危文件名 ${suspiciousFiles.length} 个。`);
for (const f of suspiciousFiles) console.log(`[高危文件名] ${f}`);
for (const r of rows) {
  console.log(`[${r.verdict}] ${r.file}:${r.line} ${r.category} x${r.count} ${r.masked}`);
}
if (strict && (real.length > 0 || suspiciousFiles.length > 0)) {
  console.error("严格模式：存在疑似真实命中或高危文件，发布前必须处理。");
  process.exit(1);
}
