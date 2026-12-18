import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import fs from "node:fs";

// 品牌白标：优先 brand.config.json（本地真实配置，不入库），回退 example 占位
function loadBrand() {
  for (const f of ["brand.config.json", "brand.config.example.json"]) {
    try { return JSON.parse(fs.readFileSync(f, "utf8")); } catch {}
  }
  return {};
}
const brandCfg = loadBrand();

// Tauri 期望固定端口，失败即报错，避免静默换端口导致窗口白屏
export default defineConfig({
  define: {
    __BRAND_PRODUCT_NAME__: JSON.stringify(brandCfg.brand?.productName ?? "极衡助手"),
    __BRAND_PRODUCT_NAME_EN__: JSON.stringify(brandCfg.brand?.productNameEn ?? "ApexLink Helper"),
    __BRAND_OFFICIAL_LABEL__: JSON.stringify(brandCfg.brand?.officialZoneLabel ?? "极衡官方"),
    __BRAND_LOGO_MARK__: JSON.stringify(brandCfg.brand?.logoMark ?? "/apexlink-mark.svg"),
  },
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "chrome105",
    minify: "esbuild",
    sourcemap: false,
  },
  esbuild: {
    drop: ["console", "debugger"],
  },
});