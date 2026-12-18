import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ExternalLink, LogOut, RefreshCw, UserRound, AlertTriangle } from "lucide-react";
import { api, ApiError, openExternal } from "../lib/api";
import type { AccountOverview, Bootstrap } from "../lib/types";
import { zoneOf } from "../lib/zone";

interface Props {
  boot: Bootstrap;
  overview: AccountOverview | null;
  overviewLoading: boolean;
  onRefresh: () => Promise<Bootstrap>;
  onRefreshOverview: () => void;
  onRelogin: () => Promise<void>;
  reloginBusy?: boolean;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onNavigateSupport?: () => void;
}

function fmtUsd(v?: number | null): string {
  if (v == null || Number.isNaN(v)) return "—";
  const n = Math.abs(v) >= 1 ? v.toFixed(2) : v.toFixed(4);
  return `$${n}`;
}

function fmtDate(v?: string | null): string {
  if (!v) return "未知";
  const s = String(v).trim();
  if (!s) return "未知";
  // 站点可能返回 RFC3339 / 日期字符串
  const d = new Date(s);
  if (Number.isNaN(d.getTime())) return s;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function avatarInitial(name: string): string {
  const t = name.trim();
  if (!t) return "?";
  const ch = t[0];
  return /[a-z]/.test(ch) ? ch.toUpperCase() : ch;
}

export function AccountPanel({
  boot,
  overview,
  overviewLoading,
  onRefresh,
  onRefreshOverview,
  onRelogin,
  reloginBusy,
  notify,
}: Props) {
  const s = boot.state;
  const zone = zoneOf(boot);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [consoleBusy, setConsoleBusy] = useState(false);
  const [consoleNote, setConsoleNote] = useState<string | null>(null);
  const [confirmLogout, setConfirmLogout] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  const btnRef = useRef<HTMLButtonElement | null>(null);
  const [popPos, setPopPos] = useState<{ left: number; top: number } | null>(null);

  // 弹出面板用 fixed 定位：按触发按钮位置计算，避免被侧栏 overflow 裁剪
  useEffect(() => {
    if (!open) {
      setPopPos(null);
      return;
    }
    const compute = () => {
      const r = btnRef.current?.getBoundingClientRect();
      if (!r) return;
      const w = 340;
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const left = Math.min(Math.max(8, r.right + 10), vw - w - 8);
      // 面板高度约 480，尽量放在按钮上方；上方不够则放下方
      const estH = 480;
      let top = r.bottom - estH;
      if (top < 8) top = Math.min(r.top + 8, vh - estH - 8);
      setPopPos({ left, top: Math.max(8, top) });
    };
    compute();
    window.addEventListener("resize", compute);
    window.addEventListener("scroll", compute, true);
    return () => {
      window.removeEventListener("resize", compute);
      window.removeEventListener("scroll", compute, true);
    };
  }, [open]);

  // 点击外部关闭
  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      const t = e.target as Node;
      const inside =
        (rootRef.current && rootRef.current.contains(t)) ||
        (popRef.current && popRef.current.contains(t));
      if (!inside) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDoc);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const isAccount = s.authMode === "account";
  const isCustom = zone === "custom";
  const name =
    (isAccount ? overview?.username || s.accountEmail : null) ||
    (s.accountEmail ?? null) ||
    (isCustom ? "我的接口" : null) ||
    "未登录";
  const sub = isAccount
    ? s.accountEmail ?? ""
    : s.keyMasked && !isCustom
      ? s.keyMasked
      : isCustom
        ? "自定义接口"
        : "暂未接入";
  const expired = !isCustom && (s.sessionExpired === true || overview?.status === "session_expired");
  const groupName = s.currentGroup?.name ?? (isCustom ? "自定义接口" : "—");
  const balanceText =
    isCustom
      ? "不适用"
      : overview?.status === "ok"
        ? fmtUsd(overview?.balanceUsd)
        : overviewLoading
          ? "读取中..."
          : "—";

  async function openConsole() {
    setConsoleBusy(true);
    setConsoleNote(null);
    try {
      const launch = await api.buildConsoleLaunch();
      setConsoleNote(launch.message);
      await openExternal(launch.url);
      if (launch.sso) {
        notify("已生成一次性免登票据并打开网页控制台");
      }
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "打开控制台失败", "err");
    } finally {
      setConsoleBusy(false);
    }
  }

  async function doLogout() {
    setBusy(true);
    try {
      await api.logoutAccount();
      setConfirmLogout(false);
      setOpen(false);
      await onRefresh();
      onRefreshOverview();
      const n = boot.state.customProfiles.length;
      notify(
        n > 0
          ? `已退出极衡官方登录，我的接口 ${n} 个配置与密钥已保留`
          : "已退出极衡官方登录",
      );
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "退出登录失败", "err");
    } finally {
      setBusy(false);
    }
  }

  async function refreshOverviewNow() {
    setBusy(true);
    try {
      const ok = await api.refreshSessionNow();
      onRefreshOverview();
      if (!isCustom && isAccount) {
        await onRefresh();
      }
      notify(ok ? "会话令牌已刷新生效" : "已重新读取账号状态");
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "刷新失败", "err");
    } finally {
      setBusy(false);
    }
  }

  // 注意 hasKey/hasSession 是当前生效区的状态：自定义区有密钥不等于官方已登录
  const canLogout =
    !expired &&
    (isAccount || !!s.accountEmail || (!isCustom && (s.hasSession || s.hasKey)));

  const usageRows = [
    { k: "当前余额", v: isCustom ? "不适用" : fmtUsd(overview?.balanceUsd) },
    {
      k: "今日用量",
      v:
        overview?.status === "ok"
          ? `${fmtUsd(overview?.todayCostUsd)} · ${overview?.todayRequests ?? 0} 次`
          : "—",
    },
    {
      k: "累计用量",
      v:
        overview?.status === "ok"
          ? `${fmtUsd(overview?.totalCostUsd)} · ${overview?.totalRequests ?? 0} 次`
          : "—",
    },
    { k: "当前分组", v: groupName },
    {
      k: "分组倍率",
      v: s.currentGroup?.rateMultiplier != null ? `${s.currentGroup.rateMultiplier}×` : "—",
    },
  ];

  return (
    <div className="acct-wrap" ref={rootRef}>
      <div className={`acct-card ${open ? "open" : ""} ${expired ? "expired" : ""}`}>
        <button
          ref={btnRef}
          type="button"
          className="acct-avatar-btn"
          onClick={() => setOpen((v) => !v)}
          aria-haspopup="menu"
          aria-expanded={open}
          title="点击头像查看用户详情"
          aria-label="查看用户详情"
        >
          <span className={`acct-avatar ${expired ? "expired" : ""}`} aria-hidden="true">
            {isAccount ? avatarInitial(name) : isCustom ? "我" : <UserRound size={16} />}
            <i className={`acct-dot ${expired ? "err" : s.hasKey ? "ok" : ""}`} />
          </span>
        </button>
        <button
          type="button"
          className="acct-main"
          onClick={() => setOpen((v) => !v)}
          aria-haspopup="menu"
          aria-expanded={open}
          title="点击查看账号详情"
        >
          <b className="acct-name" title={expired ? "登录已过期" : name}>
            {expired ? "登录已过期" : name}
          </b>
          <span className="acct-sub" title={expired ? "点击重新登录" : sub}>
            {expired ? "点击重新登录" : sub || "—"}
          </span>
          <span className="acct-meta-line" title={`${balanceText} · ${groupName}`}>
            <span className="acct-balance">{balanceText}</span>
            <span className="acct-group">{groupName}</span>
          </span>
        </button>
      </div>

      {expired ? (
        <button
          className="acct-relogin btn btn-primary btn-sm"
          onClick={() => void onRelogin()}
          disabled={reloginBusy}
        >
          {reloginBusy ? "正在退出..." : "一键重新登录"}
        </button>
      ) : canLogout ? (
        <button
          type="button"
          className="acct-logout"
          onClick={() => setConfirmLogout((v) => !v)}
          disabled={busy}
          aria-expanded={confirmLogout}
        >
          <LogOut size={14} />
          退出登录
        </button>
      ) : null}

      {confirmLogout && !open && (
        <div className="acct-confirm">
          <div className="acct-confirm-title">退出极衡官方登录？</div>
          <div className="acct-confirm-body">
            只清除官方登录状态与官方密钥，保留「我的接口」的 {s.customProfiles.length} 个配置与密钥，也不会改动已写入的工具配置。
          </div>
          <div className="acct-confirm-actions">
            <button className="btn btn-sm" onClick={() => setConfirmLogout(false)} disabled={busy}>
              取消
            </button>
            <button className="btn btn-sm btn-danger" onClick={() => void doLogout()} disabled={busy}>
              {busy ? "正在退出..." : "确认退出"}
            </button>
          </div>
        </div>
      )}

      {open &&
        createPortal(
          <div
            ref={popRef}
            className="acct-pop"
            role="menu"
            style={popPos ? { left: popPos.left, top: popPos.top } : { left: 230, top: 120 }}
          >
          <div className="acct-pop-head">
            <span className={`acct-avatar big ${expired ? "expired" : ""}`}>
              {isAccount ? avatarInitial(name) : isCustom ? "我" : <UserRound size={20} />}
            </span>
            <div style={{ minWidth: 0 }}>
              <div className="acct-pop-name">{name}</div>
              <div className="acct-pop-mail">
                {isAccount ? s.accountEmail ?? overview?.email ?? "—" : isCustom ? "「我的接口」模式" : "尚未登录"}
              </div>
            </div>
          </div>

          {expired && (
            <div className="acct-pop-expired">
              <AlertTriangle size={14} />
              <span>登录状态已过期。客户端已自动尝试续期；仍失败时需重新登录一次。</span>
            </div>
          )}

          {!isCustom && (
            <div className="acct-detail">
              <div className="kv">
                <span className="k">用户编号</span>
                <span className="v mono">
                  {overview?.userId ?? s.accountUserId ?? "—"}
                </span>
              </div>
              <div className="kv">
                <span className="k">注册时间</span>
                <span className="v">{fmtDate(overview?.createdAt)}</span>
              </div>
              {usageRows.map((r) => (
                <div className="kv" key={r.k}>
                  <span className="k">{r.k}</span>
                  <span className="v">{r.v}</span>
                </div>
              ))}
            </div>
          )}

          {isCustom && (
            <div className="acct-detail">
              <div className="kv">
                <span className="k">当前接口</span>
                <span className="v">{s.customProfiles.find((p) => p.id === s.customActiveId)?.name ?? "—"}</span>
              </div>
              <div className="kv">
                <span className="k">当前模型</span>
                <span className="v mono">{s.currentModel ?? "—"}</span>
              </div>
              <div className="kv">
                <span className="k">说明</span>
                <span className="v">自定义接口不使用官方账号与余额</span>
              </div>
            </div>
          )}

          {consoleNote && <div className="acct-note">{consoleNote}</div>}

          <div className="acct-actions">
            <button className="btn btn-sm" onClick={() => void refreshOverviewNow()} disabled={busy}>
              <RefreshCw size={13} />
              刷新账号信息
            </button>
            <button className="btn btn-sm" onClick={() => void openConsole()} disabled={consoleBusy}>
              <ExternalLink size={13} />
              {consoleBusy ? "正在打开..." : "打开网页控制台"}
            </button>
            {isAccount && !expired && (
              <button className="btn btn-sm" onClick={() => void onRelogin()} disabled={reloginBusy}>
                <RefreshCw size={13} />
                切换账号
              </button>
            )}
            {canLogout && (
              <button
                className="btn btn-sm btn-danger"
                onClick={() => setConfirmLogout(true)}
                disabled={busy}
              >
                <LogOut size={13} />
                退出登录
              </button>
            )}
          </div>

          {confirmLogout && (
            <div className="acct-confirm">
              <div className="acct-confirm-title">退出极衡官方登录？</div>
              <div className="acct-confirm-body">
                只清除官方登录状态与官方密钥，保留「我的接口」的 {s.customProfiles.length} 个配置与密钥，也不会改动已写入的工具配置。
              </div>
              <div className="acct-confirm-actions">
                <button className="btn btn-sm" onClick={() => setConfirmLogout(false)} disabled={busy}>
                  取消
                </button>
                <button className="btn btn-sm btn-danger" onClick={() => void doLogout()} disabled={busy}>
                  {busy ? "正在退出..." : "确认退出"}
                </button>
              </div>
            </div>
          )}
          </div>,
          document.body,
        )}
    </div>
  );
}

