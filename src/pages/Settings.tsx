import { useState } from "react";
import { api, ApiError, openExternal } from "../lib/api";
import type { Bootstrap } from "../lib/types";
import type { Page } from "../lib/nav";
import { zoneLabel, zoneOf } from "../lib/zone";
import type { ThemeMode } from "../App";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";
import { checkForUpdate, installPendingUpdate, skipVersion, type UpdateCheck } from "../lib/updater";
import { UpdateDialog } from "../components/UpdateDialog";
import { cmpVersion } from "../lib/version";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  themeMode: ThemeMode;
  setThemeMode: (m: ThemeMode) => void;
  updateInfo: UpdateCheck | null;
  onNavigate: (p: Page) => void;
}

export function Settings({
  boot,
  notify,
  onRefresh,
  themeMode,
  setThemeMode,
  updateInfo,
  onNavigate,
}: Props) {
  const s = boot.state;
  const rc = boot.remoteConfig;
  const zone = zoneOf(boot);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearStep, setClearStep] = useState(1);
  const [confirmLogout, setConfirmLogout] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const [update, setUpdate] = useState<UpdateCheck | null>(null);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState(0);

  async function replayOnboarding() {
    setBusy(true);
    setError(null);
    try {
      await api.resetOnboarding();
      await onRefresh();
    } catch (e) {
      setError(e instanceof ApiError ? e.message : "操作失败");
    } finally {
      setBusy(false);
    }
  }

  async function logoutOfficial() {
    setBusy(true);
    setError(null);
    try {
      await api.logoutAccount();
      setConfirmLogout(false);
      await onRefresh();
      const n = boot.state.customProfiles.length;
      notify(
        n > 0
          ? `已退出极衡官方登录，我的接口 ${n} 个配置与密钥已保留`
          : "已退出极衡官方登录",
      );
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "退出登录失败";
      setError(msg);
      notify(msg, "err");
    } finally {
      setBusy(false);
    }
  }

  async function clearLocal() {
    if (clearStep < 2) {
      setClearStep(2);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api.clearAllData();
      setConfirmClear(false);
      setClearStep(1);
      await onRefresh();
      notify("已清除全部本机数据（含我的接口配置与密钥）");
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "清除失败";
      setError(msg);
      notify(msg, "err");
    } finally {
      setBusy(false);
    }
  }

  async function onCheckUpdate() {
    setChecking(true);
    setError(null);
    try {
      const info = await checkForUpdate();
      if (info.error) {
        notify(`检查更新失败：${info.error}`, "err");
      } else if (info.available && info.version && cmpVersion(info.version, boot.version) > 0) {
        setUpdate(info);
      } else {
        notify("当前已是最新版本");
      }
    } finally {
      setChecking(false);
    }
  }

  async function doUpdate() {
    setInstalling(true);
    setProgress(0);
    try {
      await installPendingUpdate((p) => setProgress(p));
    } catch (e) {
      notify(e instanceof Error ? e.message : typeof e === "string" ? e : "更新失败", "err");
      setInstalling(false);
    }
  }

  const themes: { id: ThemeMode; label: string }[] = [
    { id: "system", label: "跟随系统" },
    { id: "light", label: "浅色" },
    { id: "dark", label: "深色" },
  ];

  return (
    <div>
      {error && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="error">{error}</Notice>
        </div>
      )}

      <div className="glass panel">
        <div className="row">
          <b>外观主题</b>
          <span>默认跟随 Windows 系统主题，可手动指定</span>
          <div className="row-actions">
            {themes.map((t) => (
              <button
                key={t.id}
                className={themeMode === t.id ? "btn btn-primary btn-sm" : "btn btn-sm"}
                onClick={() => setThemeMode(t.id)}
              >
                {t.label}
              </button>
            ))}
          </div>
        </div>
        <div className="row">
          <b>线路自动切换</b>
          <span>主线路连接失败时自动切换到备用线路 {boot.fallbackApiUrl.replace("https://", "")}</span>
          <em className="ok">开启</em>
        </div>
        <div className="row">
          <b>当前生效区域</b>
          <span>
            {zoneLabel(zone)}
            {zone === "custom"
              ? " · 使用我的接口配置，不显示官方余额与分组倍率，不走官方客服"
              : " · 使用极衡官方账号/密钥"}
          </span>
          <button onClick={() => onNavigate("my_apis")}>管理我的接口</button>
        </div>
        <div className="row">
          <b>退出官方登录</b>
          <span>只清除极衡官方登录状态与官方密钥，保留「我的接口」全部配置与密钥</span>
          <button
            className="btn"
            onClick={() => setConfirmLogout(true)}
            disabled={busy || (!s.hasSession && !s.hasKey && !s.accountEmail)}
          >
            退出官方登录
          </button>
        </div>
        <div className="row">
          <b>清除全部本机数据</b>
          <span>删除官方登录与密钥、我的接口全部配置与密钥、软件状态（需二次确认）</span>
          <button
            className="btn btn-danger"
            onClick={() => {
              setClearStep(1);
              setConfirmClear(true);
            }}
            disabled={busy}
          >
            清除全部本机数据
          </button>
        </div>
      </div>

      <h2>客户端更新</h2>
      <div className="glass panel">
        <div className="row">
          <b>当前版本</b>
          <span className="mono">v{boot.version}{rc.minVersion ? ` · 最低可用 v${rc.minVersion}` : ""}</span>
          <em className={updateInfo?.available ? "warn-text" : "ok"}>
            {updateInfo?.available ? `发现 v${updateInfo.version}` : "已是最新"}
          </em>
          <button onClick={() => void onCheckUpdate()} disabled={checking}>
            {checking ? "检查中..." : "检查更新"}
          </button>
        </div>
        <div className="row">
          <b>更新源</b>
          <span className="mono">{rc.updateBase}</span>
          <em className="small">更新包与远程配置均需签名验证</em>
        </div>
      </div>

      <h2>本机数据</h2>
      <div className="glass panel">
        <div className="row">
          <b>数据目录</b>
          <span className="mono">{boot.dataDir}</span>
          <button onClick={() => void api.openFolder()}>打开目录</button>
        </div>
        <div className="row">
          <b>密钥存放</b>
          <span>
            {s.hasKey
              ? `Windows 凭据管理器 · ${s.keyMasked ?? ""}（${zoneLabel(zone)}）`
              : "尚未保存密钥"}
          </span>
          <em className="ok">本地加密</em>
        </div>
        <div className="row">
          <b>我的接口配置</b>
          <span>{s.customProfiles.length} 个配置，密钥分别保存在 Windows 凭据管理器</span>
          <button onClick={() => onNavigate("my_apis")}>管理</button>
        </div>
        <div className="row">
          <b>备份数量</b>
          <span>{boot.backupsCount} 份（加密存储）</span>
          <button onClick={() => void replayOnboarding()} disabled={busy}>
            重新查看引导
          </button>
        </div>
      </div>

      <h2>关于</h2>
      <div className="glass panel">
        <div className="row">
          <b>极衡科技 ApexLink</b>
          <span>一个密钥，接入主流模型 · 极速接入，衡稳调度</span>
          <div className="row-actions">
            <button onClick={() => void openExternal(boot.consoleUrl)}>打开控制台</button>
            <button onClick={() => void openExternal(`${boot.consoleUrl}/docs`)}>查看教程</button>
          </div>
        </div>
        <div className="row">
          <b>接口地址</b>
          <span className="mono">{boot.apiUrl}</span>
          <em className="small">备用 {boot.fallbackApiUrl.replace("https://", "")}</em>
        </div>
      </div>

      <div style={{ marginTop: 14 }}>
        <Notice>
          本软件只处理你自己的密钥：密钥保存在本机 Windows 凭据管理器，配置、缓存与备份文件在本机加密存储。极衡官方模式下请求仅发往极衡科技域名；我的接口模式下请求发往你自行填写的接口地址，不经过极衡官方。客户端加密用于提高盗用门槛，真正的防盗依赖站点侧鉴权、额度与风控。
        </Notice>
      </div>

      <ConfirmDialog
        open={confirmLogout}
        title="退出极衡官方登录？"
        confirmLabel="确认退出"
        busy={busy}
        onCancel={() => setConfirmLogout(false)}
        onConfirm={() => void logoutOfficial()}
      >
        <div>
          只清除极衡官方登录状态与官方密钥，不会删除「我的接口」的 {s.customProfiles.length} 个配置与密钥，也不会改动已写入的 Claude Code / Codex 配置文件。
        </div>
      </ConfirmDialog>

      <ConfirmDialog
        open={confirmClear}
        title={clearStep === 1 ? "清除全部本机数据？" : "再次确认：清除全部本机数据"}
        confirmLabel={busy ? "清除中..." : clearStep === 1 ? "继续" : "确认彻底清除"}
        cancelLabel="取消"
        danger
        busy={busy}
        onCancel={() => {
          setConfirmClear(false);
          setClearStep(1);
        }}
        onConfirm={() => void clearLocal()}
      >
        {clearStep === 1 ? (
          <div>
            将删除本机保存的极衡官方登录状态与密钥、我的接口全部配置及其密钥、软件状态，下次打开会重新进入引导。已写入的 Claude Code / Codex 配置文件不会被删除；如需回退配置，请先到「备份还原」还原。
          </div>
        ) : (
          <div>
            这是二次确认：清除后「我的接口」的 {s.customProfiles.length} 个配置与密钥、官方登录态都无法恢复，需要重新填写。确定继续？
          </div>
        )}
      </ConfirmDialog>

      {update && (
        <UpdateDialog
          info={update}
          busy={installing}
          progress={progress}
          stage={null}
          error={null}
          force={false}
          onInstall={() => void doUpdate()}
          onLater={() => setUpdate(null)}
          onSkip={() => {
            if (update?.version) skipVersion(update.version);
            setUpdate(null);
          }}
          onRetryCheck={() => void onCheckUpdate()}
        />
      )}
    </div>
  );
}
