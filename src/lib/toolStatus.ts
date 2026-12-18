import type { ToolStatus } from "./types";

/**
 * 工具状态的单一事实来源派生逻辑。
 * 总览、工具检测、一键配置三页共用 App 持有的一份 ToolStatus[]，
 * 计数与「能否一键配置」只在这里算，避免各页各算一份互相矛盾。
 */

/**
 * 能否一键配置：只看后端返回的能力字段，不写死工具名单。
 * 优先级：capabilities.configure > canConfigure > support > status。
 * 后端给 ZCode / Antigravity / MiniMax Code / Pi 补齐一键配置后，
 * 只要把对应字段置为可用，前端三页会自动出现入口，无需改前端名单。
 */
export function toolCanConfigure(t: ToolStatus): boolean {
  if (typeof t.capabilities?.configure === "boolean") return t.capabilities.configure;
  if (typeof t.canConfigure === "boolean") return t.canConfigure;
  if (t.support) return t.support === "full";
  return t.status !== "probe_only";
}

/** 不能一键配置时的原因文案：优先后端给的说明，不编造具体原因 */
export function toolConfigureBlockReason(t: ToolStatus): string {
  return (
    t.configureNote?.trim() ||
    t.note?.trim() ||
    "后端尚未开放该工具的一键配置，当前仅做状态检测"
  );
}

export interface ToolSummary {
  total: number;
  configured: number;
  configuredOfficial: number;
  configuredCustom: number;
  installed: number;
  canConfigure: number;
  probeOnly: number;
  drift: number;
}

export function summarizeTools(tools: ToolStatus[]): ToolSummary {
  return {
    total: tools.length,
    configured: tools.filter((t) => t.configured).length,
    configuredOfficial: tools.filter((t) => t.configured && t.sourceZone === "official").length,
    configuredCustom: tools.filter((t) => t.configured && t.sourceZone === "custom").length,
    installed: tools.filter((t) => t.installed).length,
    canConfigure: tools.filter((t) => toolCanConfigure(t)).length,
    probeOnly: tools.filter((t) => !toolCanConfigure(t)).length,
    drift: tools.filter((t) => t.drift).length,
  };
}

/** 已配置排前面，其余按名称；返回新数组不改原数据 */
export function sortTools(tools: ToolStatus[]): ToolStatus[] {
  return [...tools].sort((a, b) => {
    const ac = a.configured ? 0 : 1;
    const bc = b.configured ? 0 : 1;
    if (ac !== bc) return ac - bc;
    return a.name.localeCompare(b.name, "zh-CN");
  });
}

export function toolStatusLabel(t: ToolStatus): string {
  switch (t.status) {
    case "configured_official":
      return "已配置 · 极衡官方";
    case "configured_custom":
      return "已配置 · 我的接口";
    case "installed_unconfigured":
      return "已安装 · 未配置";
    case "not_installed":
      return "未检测到";
    case "probe_only":
      return toolCanConfigure(t) ? "可一键配置" : "仅检测";
    default:
      return t.configured ? "已配置" : "未配置";
  }
}

export function toolSourceLabel(t: ToolStatus): string {
  if (!t.configured) return "未配置";
  if (t.sourceZone === "official") return "极衡官方";
  if (t.sourceZone === "custom") return "我的接口";
  return "已配置";
}
