// 远程签名配置打包工具
// 用法：node scripts/pack-remote-config.mjs <config.json> <输出目录>
// config.json 字段：seq(必填，递增)、apiBase、fallbackApiBase、consoleBase、updateBase、
//   groupRates({"9":0.2})、announcement、supportSystemPrompt、supportQuickQuestions(["..."])、
//   antiDebug(bool)、certPinningEnabled(bool)、certPins([{host,spkiSha256}])、minVersion、expectedExeSha256
// 签名私钥：环境变量 APEXLINK_CONFIG_PRIVKEY_PEM 指向 PEM 文件（必填，私钥不进仓库）
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

const [,, configPath, outDirArg] = process.argv;
if (!configPath || !outDirArg) {
  console.error("用法：node scripts/pack-remote-config.mjs <config.json> <输出目录>");
  process.exit(1);
}

if (!process.env.APEXLINK_CONFIG_PRIVKEY_PEM) {
  console.error("请设置环境变量 APEXLINK_CONFIG_PRIVKEY_PEM 指向签名私钥 PEM 文件");
  process.exit(1);
}
const privPem = fs.readFileSync(process.env.APEXLINK_CONFIG_PRIVKEY_PEM);
const privKey = crypto.createPrivateKey(privPem);

const cfg = JSON.parse(fs.readFileSync(configPath, "utf8"));
if (typeof cfg.seq !== "number") {
  console.error("config.json 缺少递增的 seq 字段（防回滚）");
  process.exit(1);
}

const payload = Buffer.from(JSON.stringify(cfg), "utf8");
const signature = crypto.sign(null, payload, privKey);

const envelope = {
  payload: payload.toString("base64"),
  signature: signature.toString("hex"),
};

const outDir = path.resolve(outDirArg);
fs.mkdirSync(outDir, { recursive: true });
const out = path.join(outDir, "config-signed.json");
fs.writeFileSync(out, JSON.stringify(envelope), "utf8");
console.log(`已生成签名配置：${out}`);
console.log(`  seq=${cfg.seq} version=${cfg.version ?? "-"} minVersion=${cfg.minVersion ?? "-"}`);
console.log(`  大小 ${payload.length} 字节；公钥指纹请与客户端内置值比对后发布`);
