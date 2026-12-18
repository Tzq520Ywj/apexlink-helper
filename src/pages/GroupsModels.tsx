import { useEffect, useMemo, useState } from "react";
import { api, ApiError } from "../lib/api";
import type {
  Bootstrap,
  GroupInfo,
  ModelCapabilities,
  ModelCatalog,
  ModelCatalogGroup,
  ModelInfo,
} from "../lib/types";
import type { Page } from "../lib/nav";
import {
  activeCustomProfile,
  formatContext,
  isConnected,
  zoneOf,
} from "../lib/zone";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onNavigate: (p: Page) => void;
  onRelogin: () => Promise<void>;
  reloginBusy?: boolean;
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

const CAPS: { key: keyof ModelCapabilities; label: string }[] = [
  { key: "chat", label: "对话" },
  { key: "imageGeneration", label: "生图" },
  { key: "vision", label: "看图" },
  { key: "video", label: "视频" },
  { key: "toolCalling", label: "工具调用" },
];

function capInfo(c?: ModelCapabilities | null): { labels: string[]; known: boolean } {
  if (!c) return { labels: [], known: false };
  const known = CAPS.some((x) => c[x.key] !== null && c[x.key] !== undefined);
  if (!known) return { labels: [], known: false };
  return {
    labels: CAPS.filter((x) => c[x.key] === true).map((x) => x.label),
    known: true,
  };
}

/** 与站点一致：per-token 价格展示为 $/1M，按次/按图不缩放 */
function fmtScaledPrice(v?: number | null, scale = 1_000_000): string {
  if (v == null || Number.isNaN(v)) return "未知";
  const scaled = Number((v * scale).toPrecision(10));
  let s = scaled.toString();
  if (!s.includes("e")) {
    const dot = s.indexOf(".");
    const digits = dot === -1 ? 0 : s.length - dot - 1;
    if (digits < 2) s = (dot === -1 ? `${s}.` : s) + "0".repeat(2 - digits);
  }
  return `$${s}`;
}

function priceLines(m: ModelInfo): { k: string; v: string }[] {
  const p = m.pricing ?? m.officialPricing;
  if (!p) return [{ k: "价格", v: "未知" }];
  const mode = (p.billingMode ?? "token").toLowerCase();
  if (mode === "per_request") {
    return [{ k: "按次", v: `${fmtScaledPrice(p.perRequestPrice, 1)} / 次` }];
  }
  if (mode === "image") {
    const parts: string[] = [];
    if (p.imageInputPrice != null) parts.push(`输入 ${fmtScaledPrice(p.imageInputPrice, 1)}`);
    if (p.imageOutputPrice != null) parts.push(`输出 ${fmtScaledPrice(p.imageOutputPrice, 1)}`);
    if (parts.length === 0 && p.perRequestPrice != null) {
      parts.push(`${fmtScaledPrice(p.perRequestPrice, 1)} / 次`);
    }
    return [{ k: "图片价", v: parts.length > 0 ? parts.join(" · ") : "未知" }];
  }
  return [
    { k: "输入价", v: `${fmtScaledPrice(p.inputPrice)} / 1M` },
    { k: "输出价", v: `${fmtScaledPrice(p.outputPrice)} / 1M` },
  ];
}

export function GroupsModels({
  boot,
  notify,
  onRefresh,
  onNavigate,
  onRelogin,
  reloginBusy,
}: Props) {
  const s = boot.state;
  const rc = boot.remoteConfig;
  const zone = zoneOf(boot);
  const profile = activeCustomProfile(boot);
  const connected = isConnected(boot);

  const [groups, setGroups] = useState<GroupInfo[]>([]);
  const [loadingGroups, setLoadingGroups] = useState(false);
  const [groupsError, setGroupsError] = useState<ErrState | null>(null);
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [catalogLoading, setCatalogLoading] = useState(false);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [caps, setCaps] = useState<Set<keyof ModelCapabilities>>(new Set());
  const [busy, setBusy] = useState(false);
  const [pendingGroup, setPendingGroup] = useState<GroupInfo | null>(null);
  const [pendingModel, setPendingModel] = useState<string | null>(null);
  const [applyOnSwitch, setApplyOnSwitch] = useState(true);
  const [drift, setDrift] = useState<ErrState | null>(null);
  const [actionError, setActionError] = useState<ErrState | null>(null);

  const isAccount = s.authMode === "account" && s.hasSession;
  const hasTools = s.tools.claudeCode || s.tools.codex;

  async function loadGroups() {
    if (!isAccount || zone !== "official") {
      setGroups([]);
      setGroupsError(null);
      return;
    }
    setLoadingGroups(true);
    setGroupsError(null);
    try {
      const g = await api.listGroups();
      setGroups(g);
    } catch (e) {
      setGroupsError(errOf(e));
    } finally {
      setLoadingGroups(false);
    }
  }

  async function loadCatalog() {
    if (zone === "custom") {
      setCatalog(null);
      setCatalogError(null);
      setCatalogLoading(false);
      return;
    }
    setCatalogLoading(true);
    setCatalogError(null);
    try {
      const c = await api.getModelCatalog();
      setCatalog(c);
    } catch (e) {
      setCatalog(null);
      setCatalogError(e instanceof Error ? e.message : "站点模型目录暂不可用");
    } finally {
      setCatalogLoading(false);
    }
  }

  useEffect(() => {
    void loadGroups();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isAccount, zone, s.currentGroup?.id]);

  useEffect(() => {
    void loadCatalog();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [zone, s.hasSession, s.accountEmail]);

  async function refreshModels() {
    setBusy(true);
    setActionError(null);
    try {
      await api.refreshModels();
      await onRefresh();
      await loadGroups();
      await loadCatalog();
      notify(zone === "custom" ? "已刷新我的接口模型" : "已刷新分组与模型");
    } catch (e) {
      setActionError(errOf(e));
    } finally {
      setBusy(false);
    }
  }

  async function doSwitch(group: GroupInfo, apply: boolean, ack: boolean) {
    if (group.id == null) return;
    setBusy(true);
    setActionError(null);
    try {
      await api.switchGroup(group.id, apply && hasTools, ack);
      setPendingGroup(null);
      setDrift(null);
      await onRefresh();
      await loadCatalog();
      notify(`已切换到分组「${group.name}」`);
    } catch (e) {
      const err = errOf(e);
      if (err.kind === "drift" && !ack) {
        setActionError(err);
        setDrift(err);
      } else {
        setActionError(err);
        setPendingGroup(null);
      }
    } finally {
      setBusy(false);
    }
  }

  async function doSelectModel(model: string, apply: boolean, ack: boolean) {
    setBusy(true);
    setActionError(null);
    try {
      await api.selectModel(model, apply && hasTools, ack);
      setPendingModel(null);
      setDrift(null);
      await onRefresh();
      notify(`已切换模型为 ${model}`);
    } catch (e) {
      const err = errOf(e);
      if (err.kind === "drift" && !ack) {
        setActionError(err);
        setDrift(err);
      } else {
        setActionError(err);
        setPendingModel(null);
      }
    } finally {
      setBusy(false);
    }
  }

  const currentGroupId = s.currentGroup?.id ?? null;
  const rateOf = (g: { id?: number | null; name: string; rateMultiplier?: number | null }): string => {
    const ov =
      (g.id != null ? rc.groupRates[String(g.id)] : undefined) ?? rc.groupRates[g.name];
    const r = ov ?? g.rateMultiplier ?? null;
    return r != null ? `倍率 ${Number(r).toFixed(2).replace(/0$/, "")}×` : "倍率 —";
  };

  const displayGroups: ModelCatalogGroup[] = useMemo(() => {
    if (catalog && catalog.groups.length > 0) return catalog.groups;
    if (zone === "custom") {
      return [
        {
          id: 0,
          name: profile?.name ?? "我的接口",
          models: s.models.map((name) => ({ name })),
        },
      ];
    }
    if (groups.length > 0) {
      return groups.map((g) => ({
        id: g.id ?? 0,
        name: g.name,
        description: g.description,
        platform: g.platform,
        rateMultiplier: g.rateMultiplier,
        models:
          g.id != null && g.id === currentGroupId
            ? s.models.map((name) => ({ name }))
            : [],
      }));
    }
    if (s.models.length > 0) {
      return [
        {
          id: 0,
          name: s.currentGroup?.name ?? "当前分组",
          models: s.models.map((name) => ({ name })),
        },
      ];
    }
    return [];
  }, [catalog, zone, profile?.name, groups, currentGroupId, s.models, s.currentGroup?.name]);

  const q = query.trim().toLowerCase();
  const activeCaps = useMemo(() => Array.from(caps), [caps]);

  const filteredGroups = useMemo(() => {
    const filtering = q.length > 0 || activeCaps.length > 0;
    return displayGroups
      .map((g) => ({
        ...g,
        models: g.models.filter((m) => {
          if (activeCaps.length > 0) {
            const c = m.capabilities;
            if (!c || activeCaps.some((k) => c[k] !== true)) return false;
          }
          if (!q) return true;
          return m.name.toLowerCase().includes(q) || g.name.toLowerCase().includes(q);
        }),
      }))
      .filter((g) => (filtering ? g.models.length > 0 : true));
  }, [displayGroups, q, activeCaps]);

  const totalModels = displayGroups.reduce((n, g) => n + g.models.length, 0);
  const shownModels = filteredGroups.reduce((n, g) => n + g.models.length, 0);

  function toggleCap(k: keyof ModelCapabilities) {
    setCaps((prev) => {
      const next = new Set(prev);
      if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });
  }

  if (!connected) {
    return zone === "custom" ? (
      <GuidePrompt
        title="尚未接入「我的接口」"
        desc="请先在「我的接口」添加并选择一个自定义接口配置，才能查看与切换模型。"
        actionLabel="去我的接口"
        onAction={() => onNavigate("my_apis")}
      />
    ) : (
      <GuidePrompt
        title="尚未接入极衡官方"
        desc="完成接入后可以查看站点分组、每个分组包含的模型，以及模型的能力、上下文长度与输入输出价格。"
        actionLabel="去接入引导"
        onAction={() => onNavigate("overview")}
      />
    );
  }

  const sessionExpired =
    zone === "official" &&
    (s.sessionExpired === true || groupsError?.kind === "session_expired");

  return (
    <div>
      {sessionExpired && (
        <div className="glass panel session-banner" style={{ marginBottom: 14 }}>
          <div className="session-banner-row">
            <div style={{ minWidth: 0 }}>
              <b>登录状态已过期</b>
              <div className="small muted" style={{ marginTop: 4, lineHeight: 1.7 }}>
                无法刷新账号可用分组。点击「重新登录」重新验证账号（只清官方登录态与官方密钥，不影响「我的接口」）。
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
      {actionError && !drift && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="error" detail={actionError.detail}>
            {actionError.message}
          </Notice>
        </div>
      )}

      {zone === "official" && !isAccount && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="warn">
            当前是「粘贴密钥」模式：密钥只绑定一个分组，无法在此切换分组。
            <button
              className="btn-link"
              style={{ marginLeft: 6 }}
              onClick={() => onNavigate("settings")}
            >
              去设置改用账号登录
            </button>
          </Notice>
        </div>
      )}

      {zone === "custom" && (
        <div style={{ marginBottom: 14 }}>
          <Notice>
            当前为「我的接口」自定义模式：这里只展示你填写的接口返回的模型 ID，不显示极衡官方分组倍率，模型能力、上下文与价格信息未知。
          </Notice>
        </div>
      )}

      {zone === "official" && isAccount && (
        <div className="glass panel">
          {groupsError && groupsError.kind !== "session_expired" && (
            <div style={{ padding: 14 }}>
              <Notice kind="error" detail={groupsError.detail}>
                {groupsError.message}
              </Notice>
            </div>
          )}
          {groupsError?.kind === "session_expired" && (
            <div className="empty">登录状态已过期，请点击上方「重新登录」后刷新分组。</div>
          )}
          {!groupsError && groups.length === 0 && !loadingGroups && (
            <div className="empty">没有可用分组</div>
          )}
          {groups.map((g) => {
            const current = g.id != null && g.id === currentGroupId;
            return (
              <div className="row" key={g.id ?? g.name}>
                <b>{g.name}</b>
                <span>
                  {rateOf(g)}
                  {g.description ? ` · ${g.description}` : ""}
                </span>
                <em className={current ? "ok" : ""}>{current ? "使用中" : "可用"}</em>
                <button
                  disabled={current || busy || g.id == null}
                  onClick={() => {
                    setActionError(null);
                    setDrift(null);
                    setPendingGroup(g);
                  }}
                >
                  {current ? "使用中" : "切换"}
                </button>
              </div>
            );
          })}
        </div>
      )}

      <div className="glass panel" style={{ marginTop: 14 }}>
        <div className="row">
          <b>{zone === "custom" ? "当前接口" : "当前分组"}</b>
          <span>{zone === "custom" ? profile?.name ?? "—" : s.currentGroup?.name ?? "—"}</span>
          <em className="ok">{s.currentModel ? `模型 ${s.currentModel}` : "未选择模型"}</em>
          <button onClick={() => void refreshModels()} disabled={busy}>
            {busy ? "刷新中..." : "刷新"}
          </button>
        </div>
        <div style={{ padding: "12px 18px 16px" }}>
          {s.models.length === 0 ? (
            <div className="empty">暂无模型，请先完成密钥接入或点击刷新</div>
          ) : (
            <div className="chip-grid">
              {s.models.map((m) => (
                <button
                  key={m}
                  className={`model-chip ${m === s.currentModel ? "active" : ""}`}
                  disabled={busy}
                  onClick={() => {
                    if (m === s.currentModel) return;
                    setActionError(null);
                    setDrift(null);
                    setPendingModel(m);
                  }}
                >
                  {m}
                </button>
              ))}
            </div>
          )}
          <div className="small muted" style={{ marginTop: 10 }}>
            {zone === "custom"
              ? "模型列表来自你填写的自定义接口；点击模型可切换当前模型。"
              : "模型列表由当前密钥所在分组决定；切换分组后会自动重新获取该分组的模型。"}
          </div>
        </div>
      </div>

      <h2>{zone === "custom" ? "接口模型" : "站点分组与模型目录"}</h2>

      {zone === "official" && catalogError && (
        <div style={{ marginBottom: 12 }}>
          <Notice kind="warn">
            站点模型目录暂不可用（{catalogError}）。以下仅显示已知模型名称，能力、上下文长度与价格显示为未知。
            <button
              className="btn-link"
              style={{ marginLeft: 6 }}
              onClick={() => void loadCatalog()}
            >
              重试
            </button>
          </Notice>
        </div>
      )}
      {zone === "official" && catalogLoading && (
        <div className="glass panel pad" style={{ marginBottom: 12 }}>
          <span className="flex">
            <span className="spinner" /> 正在读取站点模型目录...
          </span>
        </div>
      )}

      <div className="model-toolbar">
        <input
          className="search"
          type="search"
          aria-label="搜索模型或分组名称"
          placeholder="搜索模型或分组名称"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {zone === "official" && (
          <div className="cap-filter">
            {CAPS.map((c) => (
              <button
                key={c.key}
                className={`cap-chip ${caps.has(c.key) ? "active" : ""}`}
                onClick={() => toggleCap(c.key)}
                aria-pressed={caps.has(c.key)}
              >
                {c.label}
              </button>
            ))}
            {(caps.size > 0 || query.trim()) && (
              <button
                className="btn-link small"
                onClick={() => {
                  setCaps(new Set());
                  setQuery("");
                }}
              >
                清除筛选
              </button>
            )}
          </div>
        )}
      </div>
      <div className="small muted" style={{ margin: "0 4px 12px" }}>
        共 {totalModels} 个模型
        {(q || activeCaps.length > 0) && ` · 筛选后 ${shownModels} 个`}
      </div>

      {filteredGroups.length === 0 && !catalogLoading ? (
        <div className="glass panel">
          <div className="empty">
            {displayGroups.length === 0
              ? "暂无可展示的模型目录数据"
              : "没有符合搜索或能力筛选的模型"}
          </div>
        </div>
      ) : (
        filteredGroups.map((g) => {
          const current =
            zone === "official" &&
            ((currentGroupId != null && g.id === currentGroupId) ||
              (s.currentGroup?.name && g.name === s.currentGroup.name));
          return (
            <div className="glass panel group-block" key={`${g.id}-${g.name}`}>
              <div className="group-head">
                <div style={{ minWidth: 0 }}>
                  <div className="group-title">
                    <b>{g.name}</b>
                    {current && <span className="tag on">当前分组</span>}
                    {g.platform && <span className="tag">{g.platform}</span>}
                  </div>
                  {g.description && <div className="small muted">{g.description}</div>}
                </div>
                <div className="group-meta">
                  {zone === "official" && <span>{rateOf(g)}</span>}
                  <span>{g.models.length} 个模型</span>
                </div>
              </div>
              {g.models.length === 0 ? (
                <div className="empty">该分组暂无模型数据</div>
              ) : (
                <div className="model-grid">
                  {g.models.map((m) => {
                    const ci = capInfo(m.capabilities);
                    const prices = priceLines(m);
                    const available = s.models.includes(m.name);
                    const isCurrent = m.name === s.currentModel;
                    return (
                      <div className="model-card" key={`${g.id}-${m.name}`}>
                        <div className="model-card-head">
                          <span className="mono model-name" title={m.name}>
                            {m.name}
                          </span>
                          {isCurrent ? (
                            <span className="tag on">当前模型</span>
                          ) : available ? (
                            <button
                              className="btn btn-ghost btn-sm"
                              disabled={busy}
                              onClick={() => {
                                setActionError(null);
                                setDrift(null);
                                setPendingModel(m.name);
                              }}
                            >
                              设为当前
                            </button>
                          ) : null}
                        </div>
                        <div className="tag-row">
                          {ci.known ? (
                            ci.labels.length > 0 ? (
                              ci.labels.map((l) => (
                                <span className="tag" key={l}>
                                  {l}
                                </span>
                              ))
                            ) : (
                              <span className="tag unknown">无标注能力</span>
                            )
                          ) : (
                            <span className="tag unknown">能力未知</span>
                          )}
                        </div>
                        <div className="model-meta">
                          <div>
                            <span className="meta-k">上下文</span>
                            <span className="meta-v">
                              {formatContext(m.contextLength)}
                            </span>
                          </div>
                          <div>
                            <span className="meta-k">最大输出</span>
                            <span className="meta-v">
                              {formatContext(m.maxOutputTokens)}
                            </span>
                          </div>
                          {prices.map((p) => (
                            <div key={p.k}>
                              <span className="meta-k">{p.k}</span>
                              <span className="meta-v mono">{p.v}</span>
                            </div>
                          ))}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          );
        })
      )}

      <ConfirmDialog
        open={!!pendingGroup}
        title={`切换到分组「${pendingGroup?.name ?? ""}」？`}
        confirmLabel="确认切换"
        busy={busy}
        onCancel={() => setPendingGroup(null)}
        onConfirm={() => pendingGroup && void doSwitch(pendingGroup, applyOnSwitch, false)}
      >
        <div>
          将把本软件的专用密钥改绑到该分组，并重新获取该分组的模型列表。
          {pendingGroup?.description ? `分组说明：${pendingGroup.description}` : ""}
        </div>
        {hasTools && (
          <label className="checkbox" style={{ marginTop: 12, display: "flex" }}>
            <input
              type="checkbox"
              checked={applyOnSwitch}
              onChange={(e) => setApplyOnSwitch(e.target.checked)}
            />
            <span>同时把新分组的默认模型写入已接入的工具配置（写入前自动备份）</span>
          </label>
        )}
      </ConfirmDialog>

      <ConfirmDialog
        open={!!pendingModel}
        title={`切换模型为 ${pendingModel ?? ""}？`}
        confirmLabel="确认切换"
        busy={busy}
        onCancel={() => setPendingModel(null)}
        onConfirm={() => pendingModel && void doSelectModel(pendingModel, applyOnSwitch, false)}
      >
        <div>
          将把当前模型更新为该模型（写入区域：{zone === "custom" ? "我的接口（自定义）" : "极衡官方"}）。
        </div>
        {hasTools && (
          <label className="checkbox" style={{ marginTop: 12, display: "flex" }}>
            <input
              type="checkbox"
              checked={applyOnSwitch}
              onChange={(e) => setApplyOnSwitch(e.target.checked)}
            />
            <span>同时写入已接入的工具配置（写入前自动备份）</span>
          </label>
        )}
      </ConfirmDialog>

      <ConfirmDialog
        open={!!drift}
        title="检测到配置文件被其他程序修改"
        confirmLabel="备份并合并写入"
        busy={busy}
        onCancel={() => {
          setDrift(null);
          setPendingGroup(null);
          setPendingModel(null);
        }}
        onConfirm={() => {
          if (pendingGroup) void doSwitch(pendingGroup, applyOnSwitch, true);
          else if (pendingModel) void doSelectModel(pendingModel, applyOnSwitch, true);
        }}
      >
        <div>
          配置已随分组/模型切换更新，但目标配置文件在本软件上次写入后发生了变化。继续会先备份当前文件，并只更新本软件管理的字段。
        </div>
        {drift?.detail ? <div className="notice-detail">{drift.detail}</div> : null}
      </ConfirmDialog>
    </div>
  );
}
