import { useMemo, useState } from "react";
import {
  CheckCircle2,
  CircleAlert,
  FolderOpen,
  Info,
  Pencil,
  RefreshCw,
  Search,
} from "lucide-react";
import { api, ApiError } from "../lib/api";
import { copyText } from "../lib/clipboard";
import type { ToolStatus } from "../lib/types";
import {
  sortTools,
  summarizeTools,
  toolCanConfigure,
  toolConfigureBlockReason,
  toolStatusLabel,
} from "../lib/toolStatus";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";

interface Props {
  /** App 持有的工具状态单一事实来源，与总览 / 一键配置共用 */
  toolStatuses: ToolStatus[];
  toolStatusesLoading?: boolean;
  toolStatusesError?: string | null;
  onRefreshTools: () => Promise<ToolStatus[] | null>;
  notify: (msg: string, kind?: "ok" | "err") => void;
  /** 带工具 id 跳到一键配置 */
  onConfigureTool?: (toolId: string) => void;
}

const STATUS_META: Record<
  ToolStatus["status"],
  { label: string; cls: string; hint: string }
> = {
  configured_official: { label: "已配置 · 极衡官方", cls: "ok", hint: "配置已指向极衡官方线路" },
  configured_custom: { label: "已配置 · 我的接口", cls: "warn", hint: "配置已指向你的自定义接口" },
  installed_unconfigured: { label: "已安装 · 未配置", cls: "", hint: "已安装但还没有接入极衡" },
  not_installed: { label: "未检测到", cls: "muted", hint: "本机未检测到该工具，可先安装" },
  probe_only: { label: "仅检测", cls: "muted", hint: "后端尚未开放一键配置，仅展示状态" },
};

const FILTERS: { key: "all" | ToolStatus["status"]; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "configured_official", label: "已配置官方" },
  { key: "configured_custom", label: "已配置我的接口" },
  { key: "installed_unconfigured", label: "未配置" },
  { key: "not_installed", label: "未安装" },
  { key: "probe_only", label: "仅检测" },
];

export function Tools({ toolStatuses, toolStatusesLoading, toolStatusesError, onRefreshTools, notify, onConfigureTool }: Props) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<(typeof FILTERS)[number]["key"]>("all");
  const [hover, setHover] = useState<string | null>(null);
  const [probeBusy, setProbeBusy] = useState<string | null>(null);

  const tools = useMemo(() => sortTools(toolStatuses), [toolStatuses]);
  const loading = !!toolStatusesLoading && tools.length === 0;
  const error = toolStatusesError ?? null;

  async function load() {
    await onRefreshTools();
  }

  async function reprobe(id: string) {
    setProbeBusy(id);
    try {
      await api.probeTool(id);
      await onRefreshTools();
      notify("已重新检测");
    } catch (e) {
      notify(e instanceof ApiError ? e.message : "检测失败", "err");
    } finally {
      setProbeBusy(null);
    }
  }

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return tools.filter((t) => {
      if (filter === "probe_only") {
        if (toolCanConfigure(t)) return false;
      } else if (filter !== "all" && t.status !== filter) return false;
      if (!q) return true;
      return (
        t.name.toLowerCase().includes(q) ||
        t.purpose.toLowerCase().includes(q) ||
        t.id.toLowerCase().includes(q)
      );
    });
  }, [tools, query, filter]);

  const summary = summarizeTools(tools);
  const configuredCount = summary.configured;

  async function copyConfigPath(t: ToolStatus) {
    try {
      const ok = await copyText(t.configPath);
      notify(
        ok
          ? "已复制配置文件路径（可直接粘贴到资源管理器）"
          : "该工具没有配置文件路径",
        ok ? "ok" : "err",
      );
    } catch {
      notify("复制失败", "err");
    }
  }

  return (
    <div>
      <div className="page-head">
        <p className="desc" style={{ marginBottom: 0 }}>
          一处管理全部 AI 编程工具的接入：已配置 {configuredCount} / {tools.length}，
          可一键配置 {summary.canConfigure} 个。悬停卡片查看说明，点「一键配置」写入当前生效区。
        </p>
        <button onClick={() => void load()} disabled={toolStatusesLoading}>
          <RefreshCw size={13} className={toolStatusesLoading ? "spin-icon" : ""} />
          {toolStatusesLoading ? "检测中..." : "重新检测"}
        </button>
      </div>

      {error && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="error">{error}</Notice>
        </div>
      )}

      <div className="toolbar">
        <div className="search-wrap">
          <Search size={14} className="search-icon" />
          <input
            className="search with-icon"
            placeholder="搜索工具名称或用途..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <div className="cap-filter">
          {FILTERS.filter((f) => f.key !== "probe_only" || summary.probeOnly > 0).map((f) => (
            <button
              key={f.key}
              className={`cap-chip ${filter === f.key ? "active" : ""}`}
              onClick={() => setFilter(f.key)}
            >
              {f.label}
            </button>
          ))}
        </div>
      </div>

      {loading ? (
        <div className="glass panel">
          <div className="empty">
            <span className="flex">
              <span className="spinner" /> 正在检测本机工具...
            </span>
          </div>
        </div>
      ) : filtered.length === 0 ? (
        <GuidePrompt
          title="没有匹配的工具"
          desc="换个关键词或筛选条件试试；也可以点「重新检测」刷新安装状态。"
        />
      ) : (
        <div className="tool-grid">
          {filtered.map((t) => {
            const meta = STATUS_META[t.status] ?? STATUS_META.installed_unconfigured;
            const canConfigure = toolCanConfigure(t);
            const statusLabel = toolStatusLabel(t);
            const badgeCls =
              t.status === "configured_official"
                ? "ok"
                : t.status === "configured_custom"
                  ? "warn"
                  : "";
            return (
              <div
                key={t.id}
                className="glass panel tool-card"
                onMouseEnter={() => setHover(t.id)}
                onMouseLeave={() => setHover((h) => (h === t.id ? null : h))}
                onClick={() => canConfigure && onConfigureTool?.(t.id)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && canConfigure) onConfigureTool?.(t.id);
                }}
              >
                <div className="tool-card-head">
                  <span className="tool-icon-wrap" style={{ background: `${t.accent}1a` }}>
                    <img src={`/${t.icon}`} alt={t.name} className="tool-icon" />
                  </span>
                  <div className="tool-card-title">
                    <b>{t.name}</b>
                    <span className={`tool-status-tag ${meta.cls}`}>
                      {badgeCls && <i />}
                      {statusLabel}
                    </span>
                  </div>
                  {t.configured && <CheckCircle2 size={15} className="tool-check" />}
                </div>
                <div className="tool-card-desc">{t.purpose}</div>
                {t.note ? <div className="tool-card-note">{t.note}</div> : null}
                {t.drift ? (
                  <div className="tool-card-note warn">
                    <CircleAlert size={12} /> 配置文件被外部修改过，重新写入会保留你的其它修改
                  </div>
                ) : null}

                <div className="tool-card-actions">
                  {canConfigure ? (
                    <button
                      className="btn btn-sm btn-primary"
                      onClick={(e) => {
                        e.stopPropagation();
                        onConfigureTool?.(t.id);
                      }}
                    >
                      <Pencil size={12} />
                      {t.configured ? "重新配置" : "一键配置"}
                    </button>
                  ) : (
                    <button
                      className="btn btn-sm"
                      disabled
                      title={toolConfigureBlockReason(t)}
                      onClick={(e) => e.stopPropagation()}
                    >
                      <Info size={12} />
                      一键配置（暂不支持）
                    </button>
                  )}
                  <button
                    className="btn btn-sm"
                    onClick={(e) => {
                      e.stopPropagation();
                      void copyConfigPath(t);
                    }}
                    disabled={!t.configPath}
                    title={t.configPath}
                  >
                    <FolderOpen size={12} />
                    配置路径
                  </button>
                  <button
                    className="btn btn-sm"
                    onClick={(e) => {
                      e.stopPropagation();
                      void reprobe(t.id);
                    }}
                    disabled={probeBusy === t.id}
                  >
                    <RefreshCw size={12} className={probeBusy === t.id ? "spin-icon" : ""} />
                    {probeBusy === t.id ? "检测中" : "检测"}
                  </button>
                </div>

                {hover === t.id && (
                  <div className="tool-pop">
                    <b>{t.name}</b>
                    <span>{t.purpose}</span>
                    <span className="tool-pop-status">
                      状态：{statusLabel} · {meta.hint}
                    </span>
                    {t.configPath ? (
                      <span className="tool-pop-path mono" title={t.configPath}>
                        {t.configPath}
                      </span>
                    ) : (
                      <span className="tool-pop-path">配置由该工具官方界面管理</span>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      <div style={{ marginTop: 14 }}>
        <Notice>
          写入规则：每个工具只覆盖本软件托管的连接字段（接口地址 / 密钥 / 模型），写入前自动备份，
          保留你手动改过的其它配置。官方区与我的接口区写入时在确认弹窗标注来源，互不覆盖对方字段。
          {summary.probeOnly > 0
            ? `当前有 ${summary.probeOnly} 个工具后端尚未开放一键配置（仅检测），不会猜测写入，避免写坏配置；后端开放后入口会自动出现。`
            : "全部工具均已开放一键配置。"}
        </Notice>
      </div>
    </div>
  );
}
