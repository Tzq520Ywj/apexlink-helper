import { api } from "./api";

async function sha256Hex(buf: ArrayBuffer): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", buf);
  return Array.from(new Uint8Array(digest))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

/// 校验前端静态资源完整性：把已加载资源的 SHA-256 上报给 Rust 与内嵌清单比对
export async function reportFrontendIntegrity(): Promise<boolean | null> {
  if (import.meta.env.DEV) return null;
  try {
    const urls: string[] = [];
    document
      .querySelectorAll<HTMLScriptElement>("script[src]")
      .forEach((el) => urls.push(el.src));
    document
      .querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')
      .forEach((el) => urls.push(el.href));
    const hashes: Record<string, string> = {};
    for (const url of Array.from(new Set(urls))) {
      try {
        const resp = await fetch(url, { cache: "no-store" });
        if (!resp.ok) continue;
        const buf = await resp.arrayBuffer();
        const hash = await sha256Hex(buf);
        const path = new URL(url).pathname.replace(/^\/+/, "");
        hashes[path] = hash;
      } catch {
        // 单个资源失败不阻断，交由后端按清单判断
      }
    }
    return await api.reportFrontendIntegrity(hashes);
  } catch {
    return null;
  }
}
