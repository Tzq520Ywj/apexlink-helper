import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { cmpVersion } from "./version";

export interface UpdateCheck {
  available: boolean;
  version?: string;
  notes?: string;
  date?: string;
  currentVersion?: string;
  /** 安装包大小（字节）；来自 updater.json 顶层或 platforms.windows-x86_64.size */
  size?: number | null;
  /** 强制更新：来自 updater.json 顶层 force 字段（配合远程配置 minVersion 判定） */
  force?: boolean;
  error?: string;
}

let pending: Update | null = null;

const SKIP_KEY = "apexlink_skip_update";
/** 更新检查间隔：24 小时 */
export const UPDATE_CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000;

export function skippedVersion(): string | null {
  try {
    return localStorage.getItem(SKIP_KEY);
  } catch {
    return null;
  }
}

export function skipVersion(v: string): void {
  try {
    localStorage.setItem(SKIP_KEY, v);
  } catch {
    // 忽略持久化失败
  }
}

export function clearSkipped(): void {
  try {
    localStorage.removeItem(SKIP_KEY);
  } catch {
    // 忽略
  }
}

/** 上次自动检查更新的时间戳（localStorage 持久化，跨启动） */
const LAST_CHECK_KEY = "apexlink_update_last_check";

export function lastCheckAt(): number {
  try {
    const v = localStorage.getItem(LAST_CHECK_KEY);
    return v ? parseInt(v, 10) || 0 : 0;
  } catch {
    return 0;
  }
}

function markCheckedNow(): void {
  try {
    localStorage.setItem(LAST_CHECK_KEY, String(Date.now()));
  } catch {
    // 忽略
  }
}

/** 是否到了该自动检查的时间（距上次成功检查 ≥ 24h，或从未检查过） */
export function shouldAutoCheck(): boolean {
  return Date.now() - lastCheckAt() >= UPDATE_CHECK_INTERVAL_MS;
}

export function formatBytes(n?: number | null): string {
  if (n == null || Number.isNaN(n) || n <= 0) return "未知大小";
  if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${n} B`;
}

export async function checkForUpdate(): Promise<UpdateCheck> {
  try {
    const u = await check({ timeout: 15000 });
    markCheckedNow();
    if (!u) {
      pending = null;
      return { available: false };
    }
    // 服务端版本必须严格高于当前版本才算可用
    const newer = cmpVersion(u.version, u.currentVersion) > 0;
    if (!newer) {
      pending = null;
      return { available: false, currentVersion: u.currentVersion, version: u.version };
    }
    pending = u;
    const rawSize =
      typeof u.rawJson?.size === "number"
        ? u.rawJson.size
        : typeof (u.rawJson?.platforms as Record<string, { size?: number }> | undefined)?.[
            "windows-x86_64"
          ]?.size === "number"
          ? (u.rawJson.platforms as Record<string, { size?: number }>)["windows-x86_64"].size
          : null;
    const rawForce = u.rawJson?.force === true;
    return {
      available: true,
      version: u.version,
      notes: u.body ?? undefined,
      date: u.date ?? undefined,
      currentVersion: u.currentVersion,
      size: rawSize,
      force: rawForce,
    };
  } catch (e) {
    pending = null;
    const msg = e instanceof Error ? e.message : typeof e === "string" ? e : "检查更新失败";
    return { available: false, error: msg };
  }
}

export type UpdateStage = "downloading" | "verifying" | "installing" | "restarting";

export async function installPendingUpdate(
  onProgress?: (pct: number) => void,
  onStage?: (stage: UpdateStage) => void,
): Promise<void> {
  if (!pending) {
    throw new Error("没有待安装的更新，请先检查更新。");
  }
  let total = 0;
  let got = 0;
  onStage?.("downloading");
  await pending.downloadAndInstall((event) => {
    if (event.event === "Started") {
      total = event.data.contentLength ?? 0;
      got = 0;
      onStage?.("downloading");
    } else if (event.event === "Progress") {
      got += event.data.chunkLength;
      if (total > 0 && onProgress) {
        onProgress(Math.min(99, Math.round((got / total) * 100)));
      }
    } else if (event.event === "Finished") {
      // 下载完成 → 插件侧已验签（minisign），进入安装
      onProgress?.(100);
      onStage?.("verifying");
    }
  });
  onStage?.("installing");
  try {
    onStage?.("restarting");
    await relaunch();
  } catch {
    // Windows 安装器会自动重启应用；relaunch 失败不视为更新失败
  }
}
