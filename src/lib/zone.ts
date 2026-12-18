import type { Bootstrap, CustomProfile } from "./types";
import { OFFICIAL_LABEL } from "./brand";

export type Zone = "official" | "custom";

export function zoneOf(boot: Bootstrap): Zone {
  return boot.state.zone === "custom" ? "custom" : "official";
}

export function zoneLabel(zone: Zone): string {
  return zone === "custom" ? "我的接口" : OFFICIAL_LABEL;
}

/** 当前生效区对应的配置（仅自定义区返回） */
export function activeCustomProfile(boot: Bootstrap): CustomProfile | null {
  const s = boot.state;
  if (zoneOf(boot) !== "custom") return null;
  return s.customProfiles.find((p) => p.id === s.customActiveId) ?? null;
}

/** 后端 state_view 已按当前生效区返回 hasKey，这里直接沿用 */
export function isConnected(boot: Bootstrap): boolean {
  return boot.state.hasKey;
}

export function stripScheme(url: string): string {
  return url.replace(/^https?:\/\//, "").replace(/\/$/, "");
}

/** 自定义接口写入 Claude Code 的 base（SDK 自行拼 /v1/messages，去掉末尾 /v1） */
export function anthropicBase(baseUrl: string): string {
  return baseUrl.trim().replace(/\/+$/, "").replace(/\/v1$/i, "");
}

/** 自定义接口写入 Codex 的 base（OpenAI 兼容统一到 /v1） */
export function openaiBase(baseUrl: string): string {
  const b = baseUrl.trim().replace(/\/+$/, "");
  return /\/v1$/i.test(b) ? b : `${b}/v1`;
}

export function formatLatency(ms?: number | null): string {
  if (ms == null) return "延迟未知";
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)} s`;
  return `${ms} ms`;
}

export function formatUsd(v?: number | null, digits = 2): string {
  if (v == null || Number.isNaN(v)) return "未知";
  const n = Math.abs(v) >= 1 ? v.toFixed(digits) : v.toFixed(4);
  return `$${n}`;
}

export function formatInt(v?: number | null): string {
  if (v == null || Number.isNaN(v)) return "未知";
  return v.toLocaleString("zh-CN");
}

export function formatTokens(v?: number | null): string {
  if (v == null || Number.isNaN(v)) return "未知";
  if (v >= 1_000_000) return `${(v / 1_000_000).toFixed(2)}M`;
  if (v >= 1_000) return `${(v / 1_000).toFixed(1)}K`;
  return String(v);
}

export function formatContext(v?: number | null): string {
  if (v == null || Number.isNaN(v) || v <= 0) return "未知";
  if (v >= 1_000_000) {
    const n = v / 1_000_000;
    return `${Number.isInteger(n) ? n : n.toFixed(2)}M tokens`;
  }
  if (v >= 1_000) {
    const n = v / 1_000;
    return `${Number.isInteger(n) ? n : n.toFixed(1)}K tokens`;
  }
  return `${v} tokens`;
}
