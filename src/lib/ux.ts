/**
 * v1.0.7 人性化交互工具集
 */

/** 表单前置校验：返回错误文案（null = 通过） */
export function validateBaseUrl(url: string): string | null {
  const v = url.trim();
  if (!v) return "请填写接口地址（Base URL）。";
  if (!/^https?:\/\//i.test(v)) return "接口地址必须以 http:// 或 https:// 开头。";
  try {
    const u = new URL(v);
    if (u.username || u.password) return "接口地址不能包含账号密码，请把密钥填到「接口密钥」框。";
    if (u.search) return "接口地址不能包含查询参数（?key=value），请只填根地址。";
    if (/\s/.test(v)) return "接口地址不能包含空格。";
  } catch {
    return "接口地址格式不正确，请检查后重试。示例：https://api.example.com/v1";
  }
  return null;
}

export function validateApiKey(key: string): string | null {
  const v = key.trim();
  if (!v) return "请填写接口密钥。";
  if (/\s/.test(v)) return "密钥不能包含空格，请检查是否复制了多余字符。";
  if (v.length < 8) return "密钥长度太短，请确认复制完整。";
  return null;
}

/** 偏好记忆：窗口大小、当前页面 */
const PREFS_KEY = "apexlink_prefs_v1";

export interface Prefs {
  lastPage?: string;
  windowWidth?: number;
  windowHeight?: number;
}

export function loadPrefs(): Prefs {
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    return raw ? (JSON.parse(raw) as Prefs) : {};
  } catch {
    return {};
  }
}

export function savePrefs(patch: Partial<Prefs>): void {
  try {
    const cur = loadPrefs();
    localStorage.setItem(PREFS_KEY, JSON.stringify({ ...cur, ...patch }));
  } catch {
    // 忽略
  }
}

/** 通用快捷键注册：Alt+1..9 切页、Ctrl+, 打开设置、Ctrl+R 刷新线路 */
export function registerShortcuts(handlers: {
  gotoPage: (index: number) => void;
  openSettings: () => void;
}): () => void {
  const onKey = (e: KeyboardEvent) => {
    // 输入框内不拦截（Alt 数字仍可切页）
    if (e.altKey && e.key >= "1" && e.key <= "9") {
      const idx = parseInt(e.key, 10) - 1;
      handlers.gotoPage(idx);
      e.preventDefault();
      return;
    }
    if (e.ctrlKey && e.key === ",") {
      handlers.openSettings();
      e.preventDefault();
      return;
    }
  };
  window.addEventListener("keydown", onKey);
  return () => window.removeEventListener("keydown", onKey);
}
