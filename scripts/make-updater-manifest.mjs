// 生成 Tauri updater 静态清单 updater.json
// 用法：node scripts/make-updater-manifest.mjs <version> <notes> <installer.exe> <installer.exe.sig> <baseUrl> <outFile>
// 例：node scripts/make-updater-manifest.mjs 1.0.4 "修复若干问题" \
//   src-tauri/target/release/bundle/nsis/极衡助手_1.0.4_x64-setup.exe \
//   src-tauri/target/release/bundle/nsis/极衡助手_1.0.4_x64-setup.exe.sig \
//   https://api.jishuakeji.top/apexlink-helper updater.json
import fs from "node:fs";
import path from "node:path";

const [,, version, notes = "", installer, sig, baseUrl, outFile = "updater.json"] = process.argv;
if (!version || !installer || !sig || !baseUrl) {
  console.error("用法：node scripts/make-updater-manifest.mjs <version> <notes> <installer> <sig> <baseUrl> <outFile>");
  process.exit(1);
}
const signature = fs.readFileSync(sig, "utf8");
const filename = path.basename(installer);
const url = `${baseUrl.replace(/\/+$/, "")}/${encodeURIComponent(filename)}`;
const size = fs.statSync(installer).size;
const manifest = {
  version,
  notes,
  size,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": { signature, url, size },
  },
};
fs.writeFileSync(outFile, JSON.stringify(manifest, null, 2), "utf8");
console.log(`已生成 ${outFile}：${url}`);
