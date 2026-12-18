import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, ApiError, openExternal } from "./lib/api";
import type { AccountOverview, Bootstrap, ConfigFileStatus, LineStatus, SecurityStatus, ToolStatus } from "./lib/types";
import type { Page } from "./lib/nav";
import { PAGE_TITLES } from "./lib/nav";
import { isConnected, zoneLabel, zoneOf, type Zone } from "./lib/zone";
import { PRODUCT_NAME, PRODUCT_NAME_EN, LOGO_MARK } from "./lib/brand";
import {
  checkForUpdate,
  installPendingUpdate,
  skippedVersion,
  skipVersion,
  shouldAutoCheck,
  type UpdateCheck,
  type UpdateStage,
} from "./lib/updater";
import { UpdateDialog } from "./components/UpdateDialog";
import { cmpVersion } from "./lib/version";
import { reportFrontendIntegrity } from "./lib/integrity";
import { Onboarding } from "./pages/Onboarding";
import { Overview } from "./pages/Overview";
import { MyApis } from "./pages/MyApis";
import { GroupsModels } from "./pages/GroupsModels";
import { ConfigSetup } from "./pages/ConfigSetup";
import { ConnectionTest } from "./pages/ConnectionTest";
import { Tools } from "./pages/Tools";
import { Skills } from "./pages/Skills";
import { Mcp } from "./pages/Mcp";
import { Support } from "./pages/Support";
import { Backups } from "./pages/Backups";
import { Settings } from "./pages/Settings";
import { Notice } from "./components/Notice";
import { AccountPanel } from "./components/AccountPanel";
import { loadPrefs, registerShortcuts, savePrefs } from "./lib/ux";

export type ThemeMode = "system" | "light" | "dark";

interface Toast {
  id: number;
  msg: string;
  kind: "ok" | "err";
}

const NAV: { page: Page; label: string }[] = [
  { page: "overview", label: "状态总览" },
  { page: "my_apis", label: "我的接口" },
  { page: "config", label: "一键配置" },
  { page: "groups", label: "分组与模型" },
  { page: "test", label: "连接测试" },
  { page: "tools", label: "工具检测" },
  { page: "skills", label: "技能库" },
  { page: "mcp", label: "MCP 管理" },
  { page: "support", label: "智能客服" },
  { page: "backups", label: "备份还原" },
  { page: "settings", label: "设置" },
];

function linePillInfo(
  status: LineStatus | null,
  loading: boolean,
  error: string | null,
): { text: string; cls: string; title: string } {
  if (loading) {
    return { text: "检测中...", cls: "warn", title: "正在检测当前线路" };
  }
  if (error || !status) {
    return { text: "线路未检测", cls: "warn", title: error ?? "点击重新检测线路" };
  }
  if (!status.configured) {
    return { text: "未接入", cls: "warn", title: status.message ?? "尚未接入" };
  }
  if (!status.connected) {
    return {
      text: "未连接",
      cls: "warn",
      title: status.message ?? "线路检测未通过，点击重新检测",
    };
  }
  const active = status.activeLine;
  const probe = active === "fallback" ? status.fallback : status.primary;
  const lat = probe?.latencyMs != null ? ` ${probe.latencyMs}ms` : "";
  const label =
    active === "fallback" ? "备用线路" : active === "custom" ? "我的接口" : "主线路";
  return {
    text: `已连接 · ${label}${lat}`,
    cls: "",
    title: "已通过真实请求验证，点击重新检测",
  };
}

export default function App() {
  const [boot, setBoot] = useState<Bootstrap | null>(null);
  const [configStatus, setConfigStatus] = useState<ConfigFileStatus[]>([]);
  // 工具状态单一事实来源：总览 / 工具检测 / 一键配置共用这一份，不各页自算
  const [toolStatuses, setToolStatuses] = useState<ToolStatus[]>([]);
  const [toolStatusesLoading, setToolStatusesLoading] = useState(false);
  const [toolStatusesError, setToolStatusesError] = useState<string | null>(null);
  // 区域切换代次：切区后递增，区域相关页面以此为 key 重挂载并重新拉取
  const [zoneEpoch, setZoneEpoch] = useState(0);
  const prevZoneRef = useRef<string | null>(null);
  // 偏好记忆：恢复上次停留的页面
  const [page, setPageState] = useState<Page>(() => {
    const saved = loadPrefs().lastPage as Page | undefined;
    return saved && (NAV.map((n) => n.page) as Page[]).includes(saved) ? saved : "overview";
  });
  const setPage = useCallback((p: Page) => {
    setPageState(p);
    savePrefs({ lastPage: p });
  }, []);
  const [pendingToolId, setPendingToolId] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [bootError, setBootError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [security, setSecurity] = useState<SecurityStatus | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheck | null>(null);
  const [updatePrompt, setUpdatePrompt] = useState<UpdateCheck | null>(null);
  const [updateBusy, setUpdateBusy] = useState(false);
  const [updateProgress, setUpdateProgress] = useState(0);
  const [updateStage, setUpdateStage] = useState<UpdateStage | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [lineStatus, setLineStatus] = useState<LineStatus | null>(null);
  const [lineLoading, setLineLoading] = useState(false);
  const [lineError, setLineError] = useState<string | null>(null);
  const [zoneBusy, setZoneBusy] = useState(false);
  const [acctOverview, setAcctOverview] = useState<AccountOverview | null>(null);
  const [acctOverviewLoading, setAcctOverviewLoading] = useState(false);
  const toastId = useRef(1);
  const lineSeq = useRef(0);
  const acctSeq = useRef(0);

  // ===== 主题：默认跟随系统，可在设置中手动切换，持久化到本地 localStorage =====
  const [themeMode, setThemeModeState] = useState<ThemeMode>(() => {
    const saved = localStorage.getItem("apexlink_theme");
    return saved === "light" || saved === "dark" || saved === "system" ? saved : "system";
  });
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window !== "undefined" && window.matchMedia
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
      : false,
  );
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);
  const resolvedTheme: "light" | "dark" =
    themeMode === "system" ? (systemDark ? "dark" : "light") : themeMode;
  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
    try {
      getCurrentWindow()
        .setTheme(themeMode === "system" ? null : themeMode)
        .catch(() => {});
    } catch {
      // 浏览器调试环境无 Tauri 窗口 API
    }
  }, [resolvedTheme, themeMode]);
  const setThemeMode = useCallback((m: ThemeMode) => {
    setThemeModeState(m);
    localStorage.setItem("apexlink_theme", m);
  }, []);
  const toggleTheme = useCallback(() => {
    setThemeMode(resolvedTheme === "dark" ? "light" : "dark");
  }, [resolvedTheme, setThemeMode]);

  const notify = useCallback((msg: string, kind: "ok" | "err" = "ok") => {
    const id = toastId.current++;
    setToasts((t) => [...t, { id, msg, kind }]);
    window.setTimeout(() => {
      setToasts((t) => t.filter((x) => x.id !== id));
    }, 3400);
  }, []);

  // 快捷键：Alt+1..9 切页、Ctrl+, 打开设置
  useEffect(() => {
    return registerShortcuts({
      gotoPage: (idx) => {
        if (NAV[idx]) setPage(NAV[idx].page);
      },
      openSettings: () => setPage("settings"),
    });
  }, [setPage]);

  const refreshToolStatuses = useCallback(async () => {
    setToolStatusesLoading(true);
    try {
      const list = await api.getToolStatuses();
      setToolStatuses(list);
      setToolStatusesError(null);
      return list;
    } catch (e) {
      // 拉取失败保留上一份真实数据，不清空成 0，避免与其它页数字矛盾
      setToolStatusesError(e instanceof ApiError ? e.message : "读取工具状态失败");
      return null;
    } finally {
      setToolStatusesLoading(false);
    }
  }, []);

  const refreshAll = useCallback(async () => {
    const b = await api.getBootstrap();
    // 任何路径改了生效区（侧栏切换、客服页切换、登录/退出等）都递增代次，
    // 让区域相关页面重挂载重新拉取，不出现切回官方区还停在旧数据的情况
    if (prevZoneRef.current !== null && prevZoneRef.current !== b.state.zone) {
      setZoneEpoch((n) => n + 1);
    }
    prevZoneRef.current = b.state.zone;
    setBoot(b);
    // 配置文件状态与工具状态并行刷新；失败保留旧值，不清零
    const [cfg] = await Promise.allSettled([api.getConfigStatus(), refreshToolStatuses()]);
    if (cfg.status === "fulfilled") setConfigStatus(cfg.value);
    api
      .getSecurityStatus()
      .then(setSecurity)
      .catch(() => {});
    return b;
  }, [refreshToolStatuses]);

  // 读取账号摘要（余额/分组/注册时间），供侧栏账号区与用户面板展示
  const refreshAcctOverview = useCallback(async () => {
    const seq = ++acctSeq.current;
    setAcctOverviewLoading(true);
    try {
      const ov = await api.getAccountOverview();
      if (seq === acctSeq.current) setAcctOverview(ov);
    } catch {
      if (seq === acctSeq.current) setAcctOverview(null);
    } finally {
      if (seq === acctSeq.current) setAcctOverviewLoading(false);
    }
  }, []);

  const refreshLineStatus = useCallback(async () => {
    const seq = ++lineSeq.current;
    setLineLoading(true);
    setLineError(null);
    try {
      const st = await api.getLineStatus();
      if (seq === lineSeq.current) setLineStatus(st);
    } catch (e) {
      if (seq === lineSeq.current) {
        setLineStatus(null);
        setLineError(e instanceof ApiError ? e.message : "线路检测失败");
      }
    } finally {
      if (seq === lineSeq.current) setLineLoading(false);
    }
  }, []);

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        await refreshAll();
      } catch (e) {
        if (alive) setBootError(e instanceof ApiError ? e.message : "启动失败，请重试");
      } finally {
        if (alive) setLoading(false);
      }
    })();
    return () => {
      alive = false;
    };
  }, [refreshAll]);

  // 启动后：前端资源完整性校验 + 远程配置热更新 + 自动检查更新
  useEffect(() => {
    if (!boot) return;
    let alive = true;
    reportFrontendIntegrity().then(() => {
      if (alive) api.getSecurityStatus().then(setSecurity).catch(() => {});
    });
    api
      .refreshRemoteConfig()
      .then((rc) => {
        if (!alive) return;
        setBoot((prev) => (prev ? { ...prev, remoteConfig: rc } : prev));
        return api.getBootstrap();
      })
      .then((b) => {
        if (alive && b) setBoot(b);
      })
      .catch(() => {});
    let cleanupTimer: (() => void) | null = null;
    // 更新检查：只有服务端版本严格高于当前版本才提示；用户跳过的版本不再自动弹（强制更新除外）
    checkForUpdate().then((info) => {
      if (!alive) return;
      const newer =
        info.available && info.version ? cmpVersion(info.version, boot.version) > 0 : false;
      const skipped = skippedVersion();
      const force =
        newer &&
        (!!rc.minVersion && cmpVersion(boot.version, rc.minVersion) < 0 ||
          (info.version ?? "") !== "" && cmpVersion(info.version ?? "0", rc?.minVersion ?? "0") >= 0 && cmpVersion(boot.version, rc?.minVersion ?? "0") < 0);
      const normalized: UpdateCheck = { ...info, available: newer, force };
      setUpdateInfo(normalized);
      if (newer && info.version) {
        if (force || skipped !== info.version) {
          setUpdatePrompt(normalized);
        }
      }
    });
    // 每日定时检查：每 24h 由下一次启动或已打开窗口的定时器触发
    const timer = window.setInterval(() => {
      if (!alive) return;
      if (!shouldAutoCheck()) return;
      checkForUpdate().then((info) => {
        if (!alive) return;
        if (info.available && info.version) {
          const skipped = skippedVersion();
          const force =
            !!rc.minVersion && cmpVersion(boot.version, rc.minVersion) < 0 &&
            cmpVersion(info.version, rc.minVersion) >= 0;
          const normalized: UpdateCheck = { ...info, force };
          setUpdateInfo(normalized);
          if (force || skipped !== info.version) setUpdatePrompt(normalized);
        }
      });
    }, 60 * 60 * 1000);
    cleanupTimer = () => window.clearInterval(timer);
    return () => {
      alive = false;
      cleanupTimer?.();
    };
    // 只在首次拿到 boot 时运行一次
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [!!boot]);

  // 当前生效区或接入状态变化时，重新做一次真实线路检测
  const connKey = boot
    ? `${boot.state.zone}|${boot.state.hasKey}|${boot.state.customActiveId ?? ""}|${
        boot.state.keyMasked ?? ""
      }`
    : "";
  useEffect(() => {
    if (!boot) return;
    void refreshLineStatus();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [connKey]);

  // 账号摘要随生效区/登录状态变化刷新
  useEffect(() => {
    if (!boot) return;
    void refreshAcctOverview();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [connKey, boot?.state.authMode, boot?.state.sessionExpired]);

  // 启动后先静默续期再取状态：这样即便上次退出时令牌已过期，
  // 只要刷新令牌仍有效，界面能自己恢复，而不是一直停在「登录状态已过期」。
  useEffect(() => {
    if (!boot) return;
    let alive = true;
    (async () => {
      try {
        const refreshed = await api.refreshSessionNow();
        if (!alive) return;
        if (refreshed) {
          await refreshAll();
          void refreshAcctOverview();
        }
      } catch {
        // 续期失败不打扰用户；界面会按真实状态提示
      }
    })();
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [!!boot]);

  async function switchZone(z: Zone) {
    if (!boot || zoneOf(boot) === z || zoneBusy) return;
    setZoneBusy(true);
    try {
      await api.setZone(z);
      const b = await refreshAll();
      // 切区后相关数据全部重新拉取：远程配置（含公告）、线路、账号摘要；
      // 页面本身靠 zoneEpoch 重挂载重新拉各自数据
      api
        .refreshRemoteConfig()
        .then((rc) => setBoot((prev) => (prev ? { ...prev, remoteConfig: rc } : prev)))
        .catch(() => {});
      void refreshLineStatus();
      void refreshAcctOverview();
      notify(`已切换到「${zoneLabel(z)}」`);
      if (z === "custom" && b.state.customProfiles.length === 0) {
        setPage("my_apis");
      }
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "切换区域失败", "err");
    } finally {
      setZoneBusy(false);
    }
  }

  const refreshAnnouncement = useCallback(async () => {
    const rc = await api.refreshRemoteConfig();
    setBoot((prev) => (prev ? { ...prev, remoteConfig: rc } : prev));
  }, []);

  const [consoleBusy, setConsoleBusy] = useState(false);
  async function openConsoleWithTicket() {
    if (consoleBusy) return;
    setConsoleBusy(true);
    try {
      const launch = await api.buildConsoleLaunch();
      await openExternal(launch.url);
      if (launch.sso) {
        notify("已携带一次性免登票据打开网页控制台");
      } else if (launch.message) {
        notify(launch.message);
      }
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "打开控制台失败", "err");
    } finally {
      setConsoleBusy(false);
    }
  }

  const [reloginBusy, setReloginBusy] = useState(false);
  async function handleRelogin() {
    if (reloginBusy) return;
    setReloginBusy(true);
    try {
      await api.logoutAccount();
      await refreshAll();
      setPage("overview");
      notify("已清除过期登录态，请重新登录（我的接口配置已保留）");
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "重新登录失败", "err");
    } finally {
      setReloginBusy(false);
    }
  }

  async function doInstallUpdate() {
    setUpdateBusy(true);
    setUpdateError(null);
    setUpdateProgress(0);
    setUpdateStage(null);
    try {
      await installPendingUpdate(
        (p) => setUpdateProgress(p),
        (stage) => setUpdateStage(stage),
      );
    } catch (e) {
      const msg = e instanceof Error ? e.message : typeof e === "string" ? e : "更新失败，请重试";
      setUpdateError(msg);
      setUpdateBusy(false);
      setUpdateStage(null);
    }
  }

  async function retryUpdate() {
    setUpdateError(null);
    setUpdateBusy(false);
    setUpdateStage(null);
    const info = await checkForUpdate();
    if (info.available && info.version) {
      setUpdatePrompt({ ...info });
    } else if (info.error) {
      setUpdateError(info.error);
    } else {
      setUpdatePrompt(null);
    }
  }

  function skipCurrentVersion() {
    if (updatePrompt?.version) skipVersion(updatePrompt.version);
    setUpdatePrompt(null);
  }

  function laterUpdate() {
    setUpdatePrompt(null);
    notify("已稍后提醒，可在「设置 → 客户端更新」手动检查");
  }

  if (loading) {
    return (
      <div className="center-box">
        <div className="spinner" />
        <div className="muted small">正在加载...</div>
      </div>
    );
  }

  if (bootError || !boot) {
    return (
      <div className="center-box">
        <div style={{ fontSize: 16, fontWeight: 600 }}>极衡助手启动失败</div>
        <div className="muted small">{bootError ?? "未知错误"}</div>
        <button
          className="btn btn-primary btn-sm"
          onClick={() => {
            setLoading(true);
            setBootError(null);
            refreshAll()
              .catch((e) => setBootError(e instanceof ApiError ? e.message : "启动失败"))
              .finally(() => setLoading(false));
          }}
        >
          重试
        </button>
      </div>
    );
  }

  const rc = boot.remoteConfig;
  const minBlocked = !!rc.minVersion && cmpVersion(boot.version, rc.minVersion) < 0;
  const zone = zoneOf(boot);
  const connected = isConnected(boot);
  const showOnboarding = page === "overview" && zone === "official" && !connected;
  const linePill = linePillInfo(lineStatus, lineLoading, lineError);

  const renderPage = () => {
    switch (page) {
      case "overview":
        if (showOnboarding) {
          return (
            <Onboarding
              boot={boot}
              notify={notify}
              onRefresh={refreshAll}
              onDone={() => {
                setPage("overview");
                void refreshAll();
              }}
            />
          );
        }
        return (
          <Overview
            boot={boot}
            configStatus={configStatus}
            toolStatuses={toolStatuses}
            toolStatusesLoading={toolStatusesLoading}
            acctOverview={acctOverview}
            acctOverviewLoading={acctOverviewLoading}
            onRefreshAcctOverview={() => void refreshAcctOverview()}
            onRefreshAnnouncement={refreshAnnouncement}
            notify={notify}
            onRefresh={refreshAll}
            onNavigate={setPage}
            security={security}
            lineStatus={lineStatus}
            lineLoading={lineLoading}
            lineError={lineError}
            onRefreshLine={refreshLineStatus}
            onSwitchZone={switchZone}
            onRelogin={handleRelogin}
            reloginBusy={reloginBusy}
            onOpenConsole={openConsoleWithTicket}
            consoleBusy={consoleBusy}
          />
        );
      case "my_apis":
        return (
          <MyApis
            boot={boot}
            notify={notify}
            onRefresh={refreshAll}
            onRefreshLine={refreshLineStatus}
            onNavigate={setPage}
          />
        );
      case "groups":
        return (
          <GroupsModels
            boot={boot}
            notify={notify}
            onRefresh={refreshAll}
            onNavigate={setPage}
            onRelogin={handleRelogin}
            reloginBusy={reloginBusy}
          />
        );
      case "config":
        return (
          <ConfigSetup
            key={`${pendingToolId ?? "default"}-${zone}-${zoneEpoch}`}
            pendingToolId={pendingToolId}
            onClearPendingTool={() => setPendingToolId(null)}
            boot={boot}
            configStatus={configStatus}
            toolStatuses={toolStatuses}
            toolStatusesLoading={toolStatusesLoading}
            notify={notify}
            onRefresh={refreshAll}
            onNavigate={setPage}
          />
        );
      case "test":
        return (
          <ConnectionTest
            boot={boot}
            notify={notify}
            onRefresh={refreshAll}
            onRefreshLine={refreshLineStatus}
            onNavigate={setPage}
          />
        );
      case "tools":
        return (
          <Tools
            toolStatuses={toolStatuses}
            toolStatusesLoading={toolStatusesLoading}
            toolStatusesError={toolStatusesError}
            onRefreshTools={refreshToolStatuses}
            notify={notify}
            onConfigureTool={(toolId) => {
              // 带工具 id 进入一键配置；ConfigSetup 内部支持传 toolId（见 ConfigSetup props）
              setPendingToolId(toolId);
              setPage("config");
            }}
          />
        );
      case "skills":
        return <Skills notify={notify} />;
      case "mcp":
        return <Mcp notify={notify} />;
      case "support":
        return (
          <Support boot={boot} notify={notify} onRefresh={refreshAll} onNavigate={setPage} onSwitchZone={switchZone} />
        );
      case "backups":
        return <Backups boot={boot} notify={notify} onRefresh={refreshAll} />;
      case "settings":
        return (
          <Settings
            boot={boot}
            notify={notify}
            onRefresh={refreshAll}
            themeMode={themeMode}
            setThemeMode={setThemeMode}
            updateInfo={updateInfo}
            onNavigate={setPage}
          />
        );
    }
  };

  return (
    <>
      <div className="app-shell" data-theme={resolvedTheme}>
        <img src="/apexlink-mark.svg" alt="" className="watermark" />
        <aside className="glass sidebar">
          <div className="brand">
            <img src={LOGO_MARK} alt={PRODUCT_NAME_EN} className="brand-mark" />
            <span className="brand-text">
              <b className="brand-name">{PRODUCT_NAME}</b>
              <span className="brand-sub">{PRODUCT_NAME_EN}</span>
            </span>
          </div>

          <div className="zone-switch" role="tablist" aria-label="生效区域">
            <button
              role="tab"
              aria-selected={zone === "official"}
              className={zone === "official" ? "active" : ""}
              disabled={zoneBusy}
              onClick={() => void switchZone("official")}
            >
              极衡官方
            </button>
            <button
              role="tab"
              aria-selected={zone === "custom"}
              className={zone === "custom" ? "active" : ""}
              disabled={zoneBusy}
              onClick={() => void switchZone("custom")}
            >
              我的接口
            </button>
          </div>
          {/* 导航是侧栏唯一的滚动区：11 项全部可达，吉祥物与账号区固定在底部不遮挡 */}
          <nav className="nav" aria-label="主导航">
            {NAV.map((item) => (
              <button
                key={item.page}
                className={`nav-item ${page === item.page ? "active" : ""}`}
                onClick={() => setPage(item.page)}
              >
                {item.label}
              </button>
            ))}
          </nav>
          <button
            type="button"
            className="mascotbox"
            onClick={() => {
              if (zone === "custom") {
                notify("当前为「我的接口」模式，不使用极衡官方智能客服");
              } else {
                setPage("support");
              }
            }}
            title={zone === "custom" ? "自定义接口模式不走官方客服" : "有问题问我"}
          >
            <img src="/mascot-black.png" alt="" className="mascot m-black" />
            <img src="/mascot-white.png" alt="" className="mascot m-white" />
            <span>有问题问我</span>
          </button>
          <AccountPanel
            boot={boot}
            overview={acctOverview}
            overviewLoading={acctOverviewLoading}
            onRefresh={refreshAll}
            onRefreshOverview={() => void refreshAcctOverview()}
            onRelogin={handleRelogin}
            reloginBusy={reloginBusy}
            notify={notify}
          />
          <div className="sidebar-foot">
            <span className="sidebar-foot-ver">v{boot.version} · 极衡科技 ApexLink</span>
            <a
              onClick={(e) => {
                e.preventDefault();
                void openConsoleWithTicket();
              }}
              title="打开网页控制台（登录后带一次性免登票据）"
            >
              控制台
            </a>
          </div>
        </aside>
        <main className="main">
          <header className="glass topbar">
            <h1>{showOnboarding ? "接入引导" : PAGE_TITLES[page]}</h1>
            <div className="topbar-right">
              <span className={`zone-badge ${zone}`} title="当前生效区域">
                <i />
                当前：{zoneLabel(zone)}
              </span>
              <button
                className={`pill line-pill ${linePill.cls}`}
                onClick={() => void refreshLineStatus()}
                title={linePill.title}
              >
                <i />
                {linePill.text}
              </button>
              <button className="btn btn-sm" onClick={toggleTheme}>
                {resolvedTheme === "dark" ? "浅色" : "深色"}
              </button>
            </div>
          </header>
          <div className="page">
            {security?.warning && (
              <div style={{ marginBottom: 12 }}>
                <Notice kind="error">{security.warning}</Notice>
              </div>
            )}
            {minBlocked && (
              <div style={{ marginBottom: 12 }}>
                <Notice kind="warn">
                  当前版本 v{boot.version} 低于最低可用版本 v{rc.minVersion}，请更新后再使用。
                </Notice>
              </div>
            )}
            {/* 公告只在总览页展示（见 Overview 公告区），不在每页重复横幅 */}
            <div
              key={
                ["overview", "my_apis", "config", "groups", "test", "tools", "support"].includes(page)
                  ? `${page}-${zone}-${zoneEpoch}`
                  : page
              }
            >
              {renderPage()}
            </div>
          </div>
        </main>
        <ToastHost toasts={toasts} />
      </div>

      {updatePrompt && (
        <UpdateDialog
          info={updatePrompt}
          busy={updateBusy}
          progress={updateProgress}
          stage={updateStage}
          error={updateError}
          force={!!updatePrompt.force}
          onInstall={() => void doInstallUpdate()}
          onLater={laterUpdate}
          onSkip={skipCurrentVersion}
          onRetryCheck={() => void retryUpdate()}
        />
      )}
    </>
  );
}

function ToastHost({ toasts }: { toasts: Toast[] }) {
  return (
    <div className="toast-wrap">
      {toasts.map((t) => (
        <div className={`toast ${t.kind === "err" ? "err" : ""}`} key={t.id}>
          {t.msg}
        </div>
      ))}
    </div>
  );
}
