import { useEffect, useState } from "react";
import { api, ApiError } from "../lib/api";
import type { ApplyResult, Bootstrap, ConfigFileStatus, ToolStatus } from "../lib/types";
import {
  sortTools,
  summarizeTools,
  toolCanConfigure,
  toolConfigureBlockReason,
  toolStatusLabel,
} from "../lib/toolStatus";
import type { Page } from "../lib/nav";
import { activeCustomProfile, isConnected, zoneOf } from "../lib/zone";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";

interface Props {
  boot: Bootstrap;
  configStatus: ConfigFileStatus[];
  /** App 持有的工具状态单一事实来源，与总览 / 工具页共用 */
  toolStatuses: ToolStatus[];
  toolStatusesLoading?: boolean;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onNavigate: (p: Page) => void;
  /** 从工具页带过来的目标工具 id */
  pendingToolId?: string | null;
  onClearPendingTool?: () => void;
}

interface ErrState {
  message: string;
  detail?: string;
  kind: string;
}

function errOf(e: unknown): ErrState {
  if (e instanceof ApiError) return { message: e.message, detail: e.detail, kind: e.kind };
  return { message: e instanceof Error ? e.message : "操作失败", kind: "unknown" };
}

const TOOL_LABEL: Record<string, string> = {
  claude_code: "Claude Code",
  codex: "Codex",
};

export function ConfigSetup({
  boot,
  configStatus,
  toolStatuses,
  toolStatusesLoading,
  notify,
  onRefresh,
  onNavigate,
  pendingToolId,
  onClearPendingTool,
}: Props) {
  const s = boot.state;
  const zone = zoneOf(boot);
  const profile = activeCustomProfile(boot);
  const connected = isConnected(boot);
  const zoneName = zone === "custom" ? "我的接口（自定义）" : "极衡官方";
  const targetBase = zone === "custom" ? profile?.baseUrl ?? "—" : boot.apiUrl;
  const targetKey = s.keyMasked ?? "未保存";
  const targetModel = s.currentModel ?? "—";
  const targetGroup = zone === "official" ? s.currentGroup?.name ?? "—" : "不适用（自定义接口）";

  // 统一勾选集合：14 个工具同一套入口，能否勾选只看后端能力字段
  const [selected, setSelected] = useState<string[]>(() => {
    const init: string[] = [];
    if (s.tools.claudeCode) init.push("claude_code");
    if (s.tools.codex) init.push("codex");
    return init;
  });
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<ApplyResult | null>(null);
  const [error, setError] = useState<ErrState | null>(null);
  const [confirmWrite, setConfirmWrite] = useState(false);
  const [driftConfirm, setDriftConfirm] = useState(false);

  const tools = sortTools(toolStatuses);
  const summary = summarizeTools(toolStatuses);
  const toolById = new Map(tools.map((t) => [t.id, t]));
  // 工具状态未拉到时的兜底：至少 Claude Code / Codex 可选，不让页面空白
  const fallbackTools: ToolStatus[] =
    tools.length > 0
      ? []
      : (["claude_code", "codex"] as const).map((id) => ({
          id,
          name: TOOL_LABEL[id],
          purpose: id === "claude_code" ? "写入 ~/.claude/settings.json" : "写入 ~/.codex/config.toml 与 auth.json",
          icon: id === "claude_code" ? "tool-claude.svg" : "tool-codex.svg",
          accent: "",
          status: "installed_unconfigured" as const,
          canConfigure: true,
          configPath: "",
          configDir: "",
          configExists: false,
          installed: false,
          drift: false,
          configured: false,
          sourceZone: "none",
          installCommands: [],
        }));
  const displayTools = tools.length > 0 ? tools : fallbackTools;
  const selectableIds = new Set(displayTools.filter((t) => toolCanConfigure(t)).map((t) => t.id));
  const effectiveSelected = selected.filter((id) => selectableIds.has(id));

  // 从工具页带过来的目标工具：预勾选（不可配置的工具不预勾选）
  useEffect(() => {
    if (!pendingToolId) return;
    setSelected((prev) => (prev.includes(pendingToolId) ? prev : [...prev, pendingToolId]));
    onClearPendingTool?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pendingToolId]);

  function toggleTool(id: string, checked: boolean) {
    setSelected((prev) =>
      checked ? (prev.includes(id) ? prev : [...prev, id]) : prev.filter((x) => x !== id),
    );
  }

  async function apply(ack: boolean) {
    setError(null);
    setBusy(true);
    try {
      const tools: string[] = [...effectiveSelected];
      if (tools.length === 0) {
        setError({ kind: "input", message: "请至少勾选一个工具。" });
        setBusy(false);
        return;
      }
      const r = await api.applyConfigs(tools, ack);
      setResult(r);
      setDriftConfirm(false);
      setConfirmWrite(false);
      await onRefresh();
      notify(`已写入${zoneName}配置，原配置已备份`);
    } catch (e) {
      const err = errOf(e);
      if (err.kind === "drift" && !ack) {
        setError(err);
        setConfirmWrite(false);
        setDriftConfirm(true);
      } else {
        setError(err);
      }
    } finally {
      setBusy(false);
    }
  }

  function requestApply() {
    setError(null);
    if (effectiveSelected.length === 0) {
      setError({ kind: "input", message: "请至少勾选一个工具。" });
      return;
    }
    setConfirmWrite(true);
  }

  if (!connected) {
    return zone === "custom" ? (
      <GuidePrompt
        title="尚未接入「我的接口」"
        desc="请先在「我的接口」添加并选择自定义接口配置，保存密钥并刷新模型后，才能写入工具配置。"
        actionLabel="去我的接口"
        onAction={() => onNavigate("my_apis")}
      />
    ) : (
      <GuidePrompt
        title="尚未接入极衡官方"
        desc="完成账号登录或粘贴密钥后，才能把极衡官方线路一键写入 Claude Code / Codex。"
        actionLabel="去接入引导"
        onAction={() => onNavigate("overview")}
      />
    );
  }

  const targetCount = effectiveSelected.length;
  const selectedTools = effectiveSelected.map((id) => {
    const t = toolById.get(id);
    if (t) return `${t.name}（${t.configPath || t.purpose}）`;
    return TOOL_LABEL[id] ?? id;
  });

  return (
    <div>
      <div className={`glass panel pad zone-banner ${zone}`}>
        <div className="zone-banner-row">
          <div style={{ minWidth: 0 }}>
            <div className="zone-banner-title">
              <span className={`zone-badge ${zone}`}>
                <i />
                写入目标：{zoneName}
              </span>
            </div>
            <div className="small muted" style={{ marginTop: 6, lineHeight: 1.7 }}>
              {zone === "custom"
                ? "以下操作会把「我的接口」当前配置的接口地址、密钥和模型写入所选工具配置；不会使用极衡官方分组或余额。"
                : "以下操作会把「极衡官方」当前线路的接口地址、密钥和模型写入所选工具配置；不会使用我的接口配置。"}
            </div>
          </div>
          <div className="btn-row">
            {zone === "custom" && (
              <button onClick={() => onNavigate("my_apis")}>管理我的接口</button>
            )}
            <button onClick={() => onNavigate("groups")}>切换模型 / 分组</button>
          </div>
        </div>
        <div className="kv-list" style={{ marginTop: 12 }}>
          <div className="kv">
            <span className="k">接口地址</span>
            <span className="v mono small">{targetBase}</span>
          </div>
          <div className="kv">
            <span className="k">密钥</span>
            <span className="v mono small">{targetKey}</span>
          </div>
          <div className="kv">
            <span className="k">当前模型</span>
            <span className="v mono small">{targetModel}</span>
          </div>
          <div className="kv">
            <span className="k">{zone === "custom" ? "分组" : "当前分组"}</span>
            <span className="v small">{targetGroup}</span>
          </div>
        </div>
      </div>

      <p className="desc" style={{ marginTop: 14 }}>
        选择要写入的工具，点击「开始配置」后会先弹出确认，写清本次写入的是「{zoneName}」。写入前自动备份原配置，可随时还原。
        {tools.length > 0 &&
          `全部 ${summary.total} 个工具中已配置 ${summary.configured} 个、可一键配置 ${summary.canConfigure} 个，与总览和工具检测页一致。`}
        {tools.length === 0 && (toolStatusesLoading ? "正在检测工具状态..." : "工具状态暂未读取到，先显示 Claude Code / Codex。")}
      </p>
      <div className="cards extra-cards">
        {displayTools.map((t) => {
          const canConfigure = toolCanConfigure(t);
          const checked = canConfigure && selected.includes(t.id);
          return (
            <label
              className={`glass card pick extra-pick ${canConfigure ? "" : "pick-disabled"}`}
              key={t.id}
              title={canConfigure ? t.purpose : toolConfigureBlockReason(t)}
            >
              <input
                type="checkbox"
                checked={checked}
                disabled={!canConfigure}
                onChange={(e) => toggleTool(t.id, e.target.checked)}
              />
              <span className="extra-pick-head">
                <img src={`/${t.icon}`} alt="" className="tool-icon" />
                <b>{t.name}</b>
                <span className={`tag ${t.configured ? "on" : ""}`}>{toolStatusLabel(t)}</span>
              </span>
              <span className="extra-pick-desc">
                {canConfigure ? t.purpose : `暂不支持一键配置：${toolConfigureBlockReason(t)}`}
              </span>
            </label>
          );
        })}
      </div>

      <div className="glass bar">
        <span>
          已选 {targetCount} 个工具，写入前自动备份原配置，保留你的其它配置项
        </span>
        <div className="btn-row">
          <button onClick={() => onNavigate("backups")}>查看备份</button>
          <button
            className="btn-primary btn big"
            onClick={requestApply}
            disabled={busy || !connected || effectiveSelected.length === 0}
          >
            {busy ? "正在写入..." : "开始配置"}
          </button>
        </div>
      </div>

      {error && !driftConfirm && (
        <div style={{ marginTop: 14 }}>
          <Notice kind="error" detail={error.detail}>
            {error.message}
          </Notice>
        </div>
      )}
      {result && (
        <div style={{ marginTop: 14 }}>
          <Notice kind="ok">
            已写入「{zoneName}」配置，备份编号 {result.backupId}
          </Notice>
          <div className="glass panel pad" style={{ marginTop: 10 }}>
            {result.files.map((f) => (
              <div className="kv" key={f.path} style={{ marginBottom: 6 }}>
                <span className="k mono small">{f.path}</span>
                <span className="v small">{f.message}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {configStatus.map((st) => (
        <div className="glass panel" key={st.tool} style={{ marginTop: 14 }}>
          <div className="row">
            <b>{TOOL_LABEL[st.tool] ?? st.tool}</b>
            <span className="mono">{st.path}</span>
            <em
              className={
                st.configured ? "ok" : st.drift ? "warn-text" : st.exists ? "warn-text" : ""
              }
            >
              {st.configured ? "已配置" : st.drift ? "外部改动" : st.exists ? "配置未完成" : "未配置"}
            </em>
          </div>
          {st.parseError && (
            <div style={{ padding: "10px 18px" }}>
              <Notice kind="error">{st.parseError}</Notice>
            </div>
          )}
          {st.drift && (
            <div style={{ padding: "10px 18px" }}>
              <Notice kind="warn">
                该配置文件在本软件上次写入后被其他程序修改过。再次点击「开始配置」会先备份当前文件并合并写入，保留你的其它修改。
              </Notice>
            </div>
          )}
          {st.fields.length > 0 ? (
            <div style={{ padding: "4px 18px 14px" }}>
              <div className="kv-list">
                {st.fields.map((f) => (
                  <div className="kv" key={f.label}>
                    <span className="k">{f.label}</span>
                    <span className="v flex" style={{ justifyContent: "flex-end" }}>
                      <span className="mono small">{f.value}</span>
                      <span className={`status-dot ${f.ok ? "ok" : "err"}`} />
                    </span>
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <div className="empty">还没有写入过配置</div>
          )}
        </div>
      ))}

      {tools.filter((t) => t.id !== "claude_code" && t.id !== "codex").length > 0 && (
        <div className="glass panel" style={{ marginTop: 14 }}>
          {tools
            .filter((t) => t.id !== "claude_code" && t.id !== "codex")
            .map((t) => (
              <div className="row" key={t.id}>
                <b>{t.name}</b>
                <span className="mono" title={t.configPath}>
                  {t.configPath || t.purpose}
                </span>
                <em className={t.configured ? "ok" : t.drift ? "warn-text" : ""}>
                  {toolStatusLabel(t)}
                </em>
              </div>
            ))}
        </div>
      )}

      <ConfirmDialog
        open={confirmWrite}
        title="确认写入工具配置？"
        confirmLabel={busy ? "正在写入..." : "确认写入"}
        busy={busy}
        onCancel={() => setConfirmWrite(false)}
        onConfirm={() => void apply(false)}
      >
        <div className={`confirm-zone ${zone}`}>
          本次写入区域：<b>{zoneName}</b>
        </div>
        <div className="kv-list" style={{ marginTop: 12 }}>
          <div className="kv">
            <span className="k">接口地址</span>
            <span className="v mono small">{targetBase}</span>
          </div>
          <div className="kv">
            <span className="k">密钥</span>
            <span className="v mono small">{targetKey}</span>
          </div>
          <div className="kv">
            <span className="k">模型</span>
            <span className="v mono small">{targetModel}</span>
          </div>
          <div className="kv">
            <span className="k">{zone === "custom" ? "分组" : "当前分组"}</span>
            <span className="v small">{targetGroup}</span>
          </div>
          {selectedTools.length === 0 ? (
            <div className="kv">
              <span className="k">写入工具</span>
              <span className="v small">未选择</span>
            </div>
          ) : (
            selectedTools.map((t, i) => (
              <div className="kv" key={t}>
                <span className="k">{i === 0 ? "写入工具" : ""}</span>
                <span className="v small">{t}</span>
              </div>
            ))
          )}
        </div>
        <div style={{ marginTop: 12 }}>
          写入前会自动备份原配置到本机备份目录，只更新本软件管理的字段，不删除你的其它配置项。
        </div>
        {error?.detail ? <div className="notice-detail">{error.detail}</div> : null}
      </ConfirmDialog>

      <ConfirmDialog
        open={driftConfirm}
        title="检测到配置文件被其他程序修改"
        confirmLabel="备份并合并写入"
        busy={busy}
        onCancel={() => setDriftConfirm(false)}
        onConfirm={() => void apply(true)}
      >
        <div>
          写入前发现目标配置文件在本软件上次写入后发生了变化。继续会先备份当前文件，并只更新本软件管理的字段，保留你的其它修改。
          <div style={{ marginTop: 8 }}>
            本次写入区域仍为：<b>{zoneName}</b>
          </div>
        </div>
        {error?.detail ? <div className="notice-detail">{error.detail}</div> : null}
      </ConfirmDialog>
    </div>
  );
}
