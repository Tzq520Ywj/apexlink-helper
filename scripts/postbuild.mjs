import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import JavaScriptObfuscator from "javascript-obfuscator";

const root = path.resolve(import.meta.dirname, "..");
const dist = path.join(root, "dist");

function walk(dir) {
  let out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, entry.name);
    if (entry.isDirectory()) out = out.concat(walk(p));
    else out.push(p);
  }
  return out;
}

function sha256(file) {
  const buf = fs.readFileSync(file);
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function obfuscate(file) {
  const code = fs.readFileSync(file, "utf8");
  const result = JavaScriptObfuscator.obfuscate(code, {
    compact: true,
    controlFlowFlattening: false,
    deadCodeInjection: false,
    stringArray: true,
    stringArrayThreshold: 0.75,
    stringArrayEncoding: ["base64"],
    stringArrayRotate: true,
    stringArrayShuffle: true,
    splitStrings: false,
    identifierNamesGenerator: "mangled",
    renameGlobals: false,
    selfDefending: false,
    debugProtection: false,
    disableConsoleOutput: true,
    simplify: true,
    sourceMap: false,
    unicodeEscapeSequence: false,
    target: "browser",
  });
  fs.writeFileSync(file, result.getObfuscatedCode(), "utf8");
}

if (!fs.existsSync(dist)) {
  console.error("dist directory not found");
  process.exit(1);
}

// 1) 前端 JS 再混淆：字符串数组编码 + 变量名混淆 + 去 console（Vite 构建已关 sourcemap）
const jsFiles = walk(dist).filter((f) => f.endsWith(".js"));
for (const f of jsFiles) {
  try {
    obfuscate(f);
  } catch (e) {
    console.warn("obfuscate skipped for", path.relative(dist, f), e?.message ?? e);
  }
}

// 2) 生成前端资源完整性清单（内嵌进 Rust，运行时校验加载的资源哈希）
const manifest = {};
for (const file of walk(dist).sort()) {
  const rel = path.relative(dist, file).split(path.sep).join("/");
  // 只校验打包产物（assets/*.js/*.css）；入口页由 Tauri 内嵌托管，图片等素材不参与运行时校验
  if (!rel.startsWith("assets/")) continue;
  manifest[rel] = sha256(file);
}
const target = path.join(root, "src-tauri", "resources", "frontend-integrity.json");
fs.mkdirSync(path.dirname(target), { recursive: true });
fs.writeFileSync(target, JSON.stringify(manifest, null, 2), "utf8");
console.log(`postbuild: obfuscated ${jsFiles.length} js files, wrote integrity manifest (${Object.keys(manifest).length} files)`);
