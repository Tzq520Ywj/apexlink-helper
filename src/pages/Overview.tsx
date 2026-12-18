import { Megaphone, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { api, openExternal } from "../lib/api";
import type {
  AccountOverview,
  Bootstrap,
  ConfigFileStatus,
  LineProbe,
  LineStatus,
  SecurityStatus,
  ToolStatus,
} from "../lib/types";
import { sortTools, summarizeTools, toolSourceLabel } from "../lib/toolStatus";
import type { Page } from "../lib/nav";
import {
  activeCustomProfile,
  formatLatency,
  formatTokens,
  formatUsd,
  isConnected,
  stripScheme,
  zoneOf,
  type Zone,
} from "../lib/zone";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";

interface Props {
  boot: Bootstrap;
  configStatus: ConfigFileStatus[];
  /** App 持有的工具状态单一事实来源，与工具页 / 一键配置页共用 */
  toolStatuses: ToolStatus[];
  toolStatusesLoading?: boolean;
  /** App 持有的账号摘要，与侧栏账号区共用，不在本页另拉一份 */
  acctOverview: AccountOverview | null;
  acctOverviewLoading?: boolean;
  onRefreshAcctOverview: () => void;
  onRefreshAnnouncement: () => Promise<void>;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onNavigate: (p: Page) => void;
  security?: SecurityStatus | null;
  lineStatus: LineStatus | null;
  lineLoading: boolean;
  lineError: string | null;
  onRefreshLine: () => Promise<void>;
  onSwitchZone: (z: Zone) => Promise<void>;
  onRelogin: () => Promise<void>;
  reloginBusy?: boolean;
  onOpenConsole?: () => Promise<void>;
  consoleBusy?: boolean;
}

function probeStatus(p: LineProbe): string {
  if (p.ok) return `可用 · ${formatLatency(p.latencyMs)}`;
  const parts: string[] = ["不可用"];
  if (p.status != null) parts.push(`HTTP ${p.status}`);
  if (p.error) parts.push(p.error);
  if (p.latencyMs != null) parts.push(formatLatency(p.latencyMs));
  return parts.join(" · ");
}

export function Overview({
  boot,
  configStatus,
  toolStatuses,
  toolStatusesLoading,
  acctOverview: overview,
  acctOverviewLoading: ovLoading,
  onRefreshAcctOverview,
  onRefreshAnnouncement,
  notify,
  onRefresh,
  onNavigate,
  security,
  lineStatus,
  lineLoading,
  lineError,
  onRefreshLine,
  onSwitchZone,
  onRelogin,
  reloginBusy,
  onOpenConsole,
  consoleBusy,
}: Props) {
  const s = boot.state;
  const rc = boot.remoteConfig;
  const zone = zoneOf(boot);
  const profile = activeCustomProfile(boot);
  const connected = isConnected(boot);
  const [busy, setBusy] = useState(false);
  const [annBusy, setAnnBusy] = useState(false);
  const [annError, setAnnError] = useState<string | null>(null);

  // 工具计数只从单一事实来源派生；工具状态未拉到时才退回配置文件状态
  const toolSummary = summarizeTools(toolStatuses);
  const configuredTools = sortTools(toolStatuses).filter((t) => t.configured);
  const driftTools =
    toolStatuses.length > 0
      ? toolStatuses.filter((t) => t.drift)
      : configStatus.filter((c) => c.drift).map((c) => ({
          id: c.tool,
          name: c.tool === "claude_code" ? "Claude Code" : c.tool === "codex" ? "Codex" : c.tool,
        }));

  // 余额接口发现登录过期时刷新全局状态，显示「重新登录」横幅
  useEffect(() => {
    if (zone === "official" && overview?.status === "session_expired" && !s.sessionExpired) {
      void onRefresh().catch(() => {});
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [overview?.status, zone]);

  async function refreshAnnouncement() {
    setAnnBusy(true);
    setAnnError(null);
    try {
      await onRefreshAnnouncement();
    } catch (e) {
      setAnnError(e instanceof Error ? e.message : "公告刷新失败，请稍后再试");
    } finally {
      setAnnBusy(false);
    }
  }

  async function refreshModels() {
    setBusy(true);
    try {
      await api.refreshModels();
      await onRefresh();
      notify(zone === "custom" ? "已刷新我的接口模型" : "已刷新分组与模型");
    } catch (e) {
      notify(e instanceof Error ? e.message : "刷新失败", "err");
    } finally {
      setBusy(false);
    }
  }

  if (zone === "custom" && !connected) {
    return (
      <GuidePrompt
        title="还没有接入「我的接口」"
        desc="「我的接口」与极衡官方完全分开：填写你自己的 Base URL 与密钥，只用于一键配置和连接测试，不显示官方分组倍率与余额，也不走官方客服。"
        steps={[
          "进入「我的接口」，填写配置名称、接口地址（Base URL）与密钥",
          "密钥只保存在本机 Windows 凭据管理器",
          "保存后点击「设为当前」，再刷新模型并做连接测试",
          "确认无误后到「一键配置」写入 Claude Code / Codex",
        ]}
        actionLabel="去我的接口添加配置"
        onAction={() => onNavigate("my_apis")}
        secondaryLabel="切回极衡官方"
        onSecondary={() => void onSwitchZone("official")}
      />
    );
  }

  const group = s.currentGroup;
  const override =
    (group?.id != null ? rc.groupRates[String(group.id)] : undefined) ??
    (group?.name ? rc.groupRates[group.name] : undefined);
  const rate = override ?? group?.rateMultiplier ?? null;
  const rateText = rate != null ? `倍率 ${Number(rate).toFixed(2).replace(/0$/, "")}×` : "倍率 —";


  const ovOk = overview?.status === "ok";
  const sessionExpired =
    zone === "official" && (s.sessionExpired === true || overview?.status === "session_expired");
  const activeLineLabel =
    lineStatus?.activeLine === "fallback"
      ? "备用线路"
      : lineStatus?.activeLine === "custom"
        ? "我的接口"
        : lineStatus?.activeLine === "primary"
          ? "主线路"
          : "无";

  const announcement = (rc.announcement ?? "").trim();

  return (
    <div>
      {/* 公告区：内容来自远程配置 announcement 字段，后端下发什么显示什么，不编造；
          字段为空时显示优雅空状态，可手动刷新远程配置 */}
      <div className="glass panel announcement-panel">
        <div className="announcement-head">
          <b>
            <Megaphone size={14} /> 公告
          </b>
          <button className="btn btn-sm" onClick={() => void refreshAnnouncement()} disabled={annBusy}>
            <RefreshCw size={12} className={annBusy ? "spin-icon" : ""} />
            {annBusy ? "刷新中..." : "刷新公告"}
          </button>
        </div>
        {announcement ? (
          <div className="announcement-body">{announcement}</div>
        ) : (
          <div className="announcement-empty">
            暂无公告。公告由远程配置下发，发布后会显示在这里。
          </div>
        )}
        {annError && <div className="announcement-error">{annError}</div>}
      </div>

      {driftTools.length > 0 && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="warn">
            检测到{" "}
            {driftTools.map((t) => t.name).join("、")}{" "}
            配置文件被其他程序修改过。
            <button
              className="btn-link"
              style={{ marginLeft: 6 }}
              onClick={() => onNavigate("config")}
            >
              去查看
            </button>
          </Notice>
        </div>
      )}

      {sessionExpired && (
        <div className="glass panel session-banner" style={{ marginBottom: 14 }}>
          <div className="session-banner-row">
            <div style={{ minWidth: 0 }}>
              <b>登录状态已过期</b>
              <div className="small muted" style={{ marginTop: 4, lineHeight: 1.7 }}>
                当前账号的登录态已失效，余额与分组数据无法刷新。客户端会在启动与每次打开页面时自动尝试续期；
                若打开「我的接口」等页面后仍显示本提示，说明该登录的续期凭证也已失效（站点侧通常有有效期上限），
                需要重新登录一次才能建立新的可续期会话。重新登录只清官方登录态与官方密钥，不影响「我的接口」。
              </div>
            </div>
            <button
              className="btn btn-primary"
              onClick={() => void onRelogin()}
              disabled={reloginBusy}
            >
              {reloginBusy ? "正在退出..." : "重新登录"}
            </button>
          </div>
        </div>
      )}

      {zone === "official" && !s.onboarded && connected && (
        <div style={{ marginBottom: 14 }}>
          <Notice>
            账号或密钥已接入，但还没有把配置写入 Claude Code / Codex。
            <button
              className="btn-link"
              style={{ marginLeft: 6 }}
              onClick={() => onNavigate("config")}
            >
              去一键配置
            </button>
          </Notice>
        </div>
      )}

      {zone === "official" ? (
        ovLoading ? (
          <div className="glass panel pad">
            <span className="flex">
              <span className="spinner" /> 正在读取账户余额与用量...
            </span>
          </div>
        ) : ovOk ? (
          <div className="hero">
            <div className="glass card">
              <small>账户余额</small>
              <strong className="num">{formatUsd(overview?.balanceUsd)}</strong>
              <span>来自站点账户接口 · 单位 USD</span>
            </div>
            <div className="glass card">
              <small>今日用量</small>
              <strong className="num">{formatUsd(overview?.todayCostUsd)}</strong>
              <span>
                {overview?.todayRequests ?? "未知"} 次请求 ·{" "}
                {formatTokens(overview?.todayTokens)} tokens
              </span>
            </div>
            <div className="glass card">
              <small>累计用量</small>
              <strong className="num">{formatUsd(overview?.totalCostUsd)}</strong>
              <span>
                {overview?.totalRequests ?? "未知"} 次请求 ·{" "}
                {formatTokens(overview?.totalTokens)} tokens
              </span>
            </div>
          </div>
        ) : (
          <div className="glass panel pad">
            <div className="flex-between" style={{ gap: 16 }}>
              <div style={{ minWidth: 0 }}>
                <b>余额与用量</b>
                <div className="small muted" style={{ marginTop: 6, lineHeight: 1.7 }}>
                  {overview?.note ?? "暂时无法读取余额与用量。"}
                </div>
              </div>
              <div className="btn-row">
                {overview?.status === "session_expired" ? (
                  <button
                    className="btn-primary btn"
                    onClick={() => void onRelogin()}
                    disabled={reloginBusy}
                  >
                    {reloginBusy ? "正在退出..." : "重新登录"}
                  </button>
                ) : (
                  <button onClick={onRefreshAcctOverview}>重试</button>
                )}
                {overview?.status === "need_login" && (
                  <button className="btn-primary btn" onClick={() => onNavigate("settings")}>
                    查看登录方式
                  </button>
                )}
              </div>
            </div>
          </div>
        )
      ) : (
        <div className="hero">
          <div className="glass card">
            <small>当前接口</small>
            <strong style={{ fontSize: 20 }}>{profile?.name ?? "未选择"}</strong>
            <span className="mono" title={profile?.baseUrl}>
              {profile?.baseUrl ?? "请到「我的接口」添加配置"}
            </span>
          </div>
          <div className="glass card">
            <small>当前模型</small>
            <strong style={{ fontSize: 20 }} className="mono">
              {s.currentModel ?? "未选择"}
            </strong>
            <span>{s.models.length} 个模型可用</span>
          </div>
          <div className="glass card">
            <small>密钥</small>
            <strong className="mono" style={{ fontSize: 20 }}>
              {s.keyMasked ?? "未保存"}
            </strong>
            <span>已存入 Windows 凭据管理器</span>
          </div>
        </div>
      )}

      <div className="glass panel" style={{ marginTop: 14 }}>
        {zone === "official" ? (
          <>
            <div className="row">
              <b>当前分组</b>
              <span>{group?.name ?? "未接入分组"}</span>
              <em className={group ? "ok" : ""}>{group ? rateText : "—"}</em>
              <em className="small">{s.models.length} 个模型可用</em>
            </div>
            <div className="row">
              <b>密钥</b>
              <span className="mono">{s.keyMasked ?? "未接入"}</span>
              <em className="small">Windows 凭据管理器</em>
            </div>
            <div className="row">
              <b>当前模型</b>
              <span className="mono">{s.currentModel ?? "—"}</span>
              <em className={connected ? "ok" : ""}>{connected ? "已接入" : "未接入"}</em>
            </div>
          </>
        ) : (
          <>
            <div className="row">
              <b>配置名称</b>
              <span>{profile?.name ?? "未选择"}</span>
              <em className="ok">我的接口</em>
            </div>
            <div className="row">
              <b>接口地址</b>
              <span className="mono" title={profile?.baseUrl}>
                {profile?.baseUrl ?? "—"}
              </span>
            </div>
            <div className="row">
              <b>密钥</b>
              <span className="mono">{s.keyMasked ?? "未保存"}</span>
              <em className="small">仅存本机凭据管理器</em>
            </div>
            <div className="row">
              <b>可用模型</b>
              <span>{s.models.length} 个</span>
              <em className={connected ? "ok" : ""}>{connected ? "已接入" : "未接入"}</em>
            </div>
          </>
        )}
      </div>

      {zone === "custom" && (
        <div style={{ marginTop: 12 }}>
          <Notice>
            当前为「我的接口」自定义模式：配置与密钥和极衡官方分开存储，不显示官方分组倍率与余额，也不使用官方智能客服；只提供一键配置与连接测试。
          </Notice>
        </div>
      )}

      <h2>已接入工具</h2>
      <div className="glass panel">
        <div className="row">
          <b>已配置</b>
          <span>
            {toolStatuses.length > 0
              ? `${toolSummary.configured} / ${toolSummary.total} 个工具已配置` +
                `（极衡官方 ${toolSummary.configuredOfficial} · 我的接口 ${toolSummary.configuredCustom}）` +
                `，可一键配置 ${toolSummary.canConfigure} 个`
              : toolStatusesLoading
                ? "正在检测工具状态..."
                : "工具状态暂未读取到"}
          </span>
          <button onClick={() => onNavigate("tools")}>查看全部工具</button>
          <button onClick={() => onNavigate("config")}>一键配置</button>
        </div>
        {configuredTools.map((t) => (
          <div className="row" key={t.id}>
            <b>{t.name}</b>
            <span className="mono" title={t.configPath}>
              {t.configPath || t.purpose}
            </span>
            <em className={t.drift ? "warn-text" : "ok"}>
              {t.drift ? "外部改动" : `已配置 · ${toolSourceLabel(t)}`}
            </em>
            <button onClick={() => onNavigate("config")}>重新配置</button>
          </div>
        ))}
        {toolStatuses.length > 0 && configuredTools.length === 0 && (
          <div className="row">
            <b>暂无已配置工具</b>
            <span>到「一键配置」把当前生效区写入工具，或到「工具检测」查看全部 {toolSummary.total} 个工具</span>
            <button className="btn btn-primary btn-sm" onClick={() => onNavigate("config")}>
              去一键配置
            </button>
          </div>
        )}
        <div className="row">
          <b>当前模型</b>
          <span className="mono">{s.currentModel ?? "—"}</span>
          <em className={connected ? "ok" : "warn-text"}>{connected ? "已接入" : "未接入"}</em>
          <button onClick={() => void refreshModels()} disabled={busy || !connected}>
            <RefreshCw size={13} />
            {busy ? "刷新中..." : "刷新模型"}
          </button>
        </div>
      </div>

      <h2>线路状态</h2>
      <div className="glass panel">
        {lineLoading ? (
          <div className="line-row">
            <b>线路检测</b>
            <span className="flex">
              <span className="spinner" /> 正在向当前生效线路发送真实请求...
            </span>
          </div>
        ) : lineError ? (
          <div className="line-row">
            <b>线路检测</b>
            <span className="warn-text">检测失败：{lineError}</span>
            <button onClick={() => void onRefreshLine()}>重新检测</button>
          </div>
        ) : !lineStatus ? (
          <div className="line-row">
            <b>线路检测</b>
            <span>尚未检测</span>
            <button onClick={() => void onRefreshLine()}>重新检测</button>
          </div>
        ) : zone === "custom" ? (
          <>
            <div className="line-row">
              <b>我的接口</b>
              <span className="mono">{lineStatus.primary.url || profile?.baseUrl || "—"}</span>
              <em className={lineStatus.primary.ok ? "ok" : "warn-text"}>
                {lineStatus.configured ? probeStatus(lineStatus.primary) : "未配置"}
              </em>
              <em className={lineStatus.connected ? "ok" : "warn-text"}>
                {lineStatus.connected ? "当前生效" : "未连接"}
              </em>
              <button onClick={() => void onRefreshLine()}>重新检测</button>
            </div>
            {lineStatus.message && (
              <div className="line-row">
                <b>说明</b>
                <span className="warn-text">{lineStatus.message}</span>
              </div>
            )}
          </>
        ) : (
          <>
            <div className="line-row">
              <b>主线路</b>
              <span className="mono">
                {stripScheme(lineStatus.primary.url || boot.apiUrl)}
              </span>
              <em className={lineStatus.primary.ok ? "ok" : "warn-text"}>
                {lineStatus.configured ? probeStatus(lineStatus.primary) : "未接入"}
              </em>
              <em className={lineStatus.activeLine === "primary" ? "ok" : "small"}>
                {lineStatus.activeLine === "primary" ? "当前生效" : "待命"}
              </em>
            </div>
            <div className="line-row">
              <b>备用线路</b>
              <span className="mono">
                {stripScheme(lineStatus.fallback?.url || boot.fallbackApiUrl)}
              </span>
              <em className={lineStatus.fallback?.ok ? "ok" : "warn-text"}>
                {lineStatus.configured && lineStatus.fallback
                  ? probeStatus(lineStatus.fallback)
                  : "未接入"}
              </em>
              <em className={lineStatus.activeLine === "fallback" ? "ok" : "small"}>
                {lineStatus.activeLine === "fallback" ? "当前生效" : "待命"}
              </em>
              <button onClick={() => void onRefreshLine()}>重新检测</button>
            </div>
            <div className="line-row">
              <b>当前生效线路</b>
              <span>
                {activeLineLabel}
                {lineStatus.connected && lineStatus.message ? ` · ${lineStatus.message}` : ""}
                {!lineStatus.connected && lineStatus.message
                  ? ` · ${lineStatus.message}`
                  : ""}
              </span>
              <em className={lineStatus.connected ? "ok" : "warn-text"}>
                {lineStatus.connected ? "已验证连通" : "未连接"}
              </em>
              <em className="small">
                {security?.pinningActive ? "证书锁定已启用" : "HTTPS 证书校验"}
              </em>
            </div>
          </>
        )}
      </div>

      <h2>快捷操作</h2>
      <div className="glass panel">
        <div className="row">
          <div className="btn-row">
            {zone === "custom" ? (
              <>
                <button className="btn-primary btn" onClick={() => onNavigate("my_apis")}>
                  管理我的接口
                </button>
                <button onClick={() => onNavigate("config")}>一键配置</button>
                <button onClick={() => onNavigate("test")}>连接测试</button>
              </>
            ) : (
              <>
                <button className="btn-primary btn" onClick={() => onNavigate("config")}>
                  一键配置
                </button>
                <button onClick={() => onNavigate("test")}>连接测试</button>
                <button onClick={() => onNavigate("groups")}>分组与模型</button>
                <button
                  onClick={() => (onOpenConsole ? void onOpenConsole() : void openExternal(boot.consoleUrl))}
                  disabled={consoleBusy}
                  title="打开网页控制台（登录后带一次性免登票据）"
                >
                  {consoleBusy ? "正在打开..." : "打开控制台"}
                </button>
                <button onClick={() => void openExternal(`${boot.consoleUrl}/docs`)}>
                  查看教程
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
