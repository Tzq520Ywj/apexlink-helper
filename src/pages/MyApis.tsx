import { Check, Pencil, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { api, ApiError } from "../lib/api";
import type { Bootstrap, ConnectionTestResult, CustomProfile } from "../lib/types";
import type { Page } from "../lib/nav";
import { zoneLabel, zoneOf } from "../lib/zone";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";
import { validateApiKey, validateBaseUrl } from "../lib/ux";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onRefreshLine: () => Promise<void>;
  onNavigate: (p: Page) => void;
}

interface ErrState {
  message: string;
  detail?: string;
}

function errOf(e: unknown): ErrState {
  if (e instanceof ApiError) return { message: e.message, detail: e.detail };
  return { message: e instanceof Error ? e.message : "操作失败" };
}

export function MyApis({ boot, notify, onRefresh, onRefreshLine, onNavigate }: Props) {
  const s = boot.state;
  const zone = zoneOf(boot);
  const profiles = s.customProfiles;
  const activeId = s.customActiveId;

  const [formOpen, setFormOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [formError, setFormError] = useState<ErrState | null>(null);
  const [saving, setSaving] = useState(false);
  // 前置校验：输入即校验，不等提交
  const [urlErr, setUrlErr] = useState<string | null>(null);
  const [keyErr, setKeyErr] = useState<string | null>(null);

  const [busyId, setBusyId] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<CustomProfile | null>(null);
  const [testResult, setTestResult] = useState<{ id: string; res: ConnectionTestResult } | null>(
    null,
  );
  const [actionError, setActionError] = useState<ErrState | null>(null);

  function openNew() {
    setEditingId(null);
    setName("");
    setBaseUrl("");
    setApiKey("");
    setFormError(null);
    setFormOpen(true);
  }

  function openEdit(p: CustomProfile) {
    setEditingId(p.id);
    setName(p.name);
    setBaseUrl(p.baseUrl);
    setApiKey("");
    setFormError(null);
    setFormOpen(true);
  }

  async function save() {
    setFormError(null);
    const ue = baseUrl.trim() ? validateBaseUrl(baseUrl) : "请填写接口地址（Base URL）。";
    if (ue) {
      setFormError({ message: ue });
      return;
    }
    const ke = editingId
      ? null
      : apiKey.trim()
        ? validateApiKey(apiKey)
        : "请填写接口密钥。";
    if (ke) {
      setFormError({ message: ke });
      return;
    }
    if (!name.trim()) {
      setFormError({ message: "请填写配置名称。" });
      return;
    }
    setSaving(true);
    try {
      await api.saveCustomProfile(
        editingId,
        name.trim(),
        baseUrl.trim(),
        apiKey.trim() ? apiKey.trim() : null,
      );
      const b = await onRefresh();
      setFormOpen(false);
      setEditingId(null);
      setApiKey("");
      notify("已保存自定义接口配置");
      if (zone === "custom" && b.state.customActiveId) {
        void onRefreshLine();
      }
    } catch (e) {
      setFormError(errOf(e));
    } finally {
      setSaving(false);
    }
  }

  async function select(p: CustomProfile) {
    setActionError(null);
    setBusyId(p.id);
    try {
      await api.selectCustomProfile(p.id);
      await onRefresh();
      await onRefreshLine();
      notify(`已切换到我的接口：${p.name}`);
    } catch (e) {
      setActionError(errOf(e));
    } finally {
      setBusyId(null);
    }
  }

  async function refreshModels(p: CustomProfile) {
    setActionError(null);
    setBusyId(p.id);
    try {
      const v = await api.refreshCustomModels(p.id);
      await onRefresh();
      if (zone === "custom" && activeId === p.id) void onRefreshLine();
      notify(`已获取 ${v.models.length} 个模型（${p.name}）`);
    } catch (e) {
      setActionError(errOf(e));
    } finally {
      setBusyId(null);
    }
  }

  async function testProfile(p: CustomProfile) {
    setActionError(null);
    setBusyId(p.id);
    setTestResult(null);
    try {
      const res = await api.testCustomProfile(p.id);
      setTestResult({ id: p.id, res });
      await onRefresh();
      if (zone === "custom" && activeId === p.id) void onRefreshLine();
      notify(res.ok ? "连接测试通过" : res.message, res.ok ? "ok" : "err");
    } catch (e) {
      setActionError(errOf(e));
    } finally {
      setBusyId(null);
    }
  }

  async function remove(p: CustomProfile) {
    setActionError(null);
    setBusyId(p.id);
    try {
      await api.deleteCustomProfile(p.id);
      setConfirmDelete(null);
      if (testResult?.id === p.id) setTestResult(null);
      await onRefresh();
      await onRefreshLine();
      notify(`已删除自定义接口：${p.name}`);
    } catch (e) {
      setActionError(errOf(e));
    } finally {
      setBusyId(null);
    }
  }

  return (
    <div>
      <div className="glass panel pad zone-banner">
        <div className="zone-banner-row">
          <div style={{ minWidth: 0 }}>
            <div className="zone-banner-title">
              <span className={`zone-badge ${zone}`}>
                <i />
                当前生效：{zoneLabel(zone)}
              </span>
              <b>自定义接口配置</b>
            </div>
            <div className="small muted" style={{ marginTop: 6, lineHeight: 1.7 }}>
              自定义接口与「极衡官方」完全分开：配置、密钥和模型分开存储，只用于一键配置与连接测试，不显示官方分组倍率与余额，也不使用官方智能客服。
            </div>
          </div>
          <div className="btn-row">
            <button className="btn-primary btn" onClick={openNew}>
              <Plus size={14} />
              添加配置
            </button>
            <button onClick={() => onNavigate("config")} disabled={!s.hasKey}>
              去一键配置
            </button>
            <button onClick={() => onNavigate("test")} disabled={!s.hasKey}>
              连接测试
            </button>
          </div>
        </div>
      </div>

      {actionError && (
        <div style={{ marginTop: 12 }}>
          <Notice kind="error" detail={actionError.detail}>
            {actionError.message}
          </Notice>
        </div>
      )}

      {formOpen && (
        <div className="glass panel profile-form">
          <h3>{editingId ? "编辑自定义接口配置" : "添加自定义接口配置"}</h3>
          <div className="field">
            <label className="field-label">配置名称</label>
            <input
              className="input"
              placeholder="例如：我的自建中转"
              value={name}
              maxLength={40}
              onChange={(e) => setName(e.target.value)}
            />
          </div>
          <div className="field">
            <label className="field-label">接口地址（Base URL）</label>
            <input
              className="input mono"
              placeholder="https://api.example.com/v1"
              value={baseUrl}
              autoCapitalize="none"
              spellCheck={false}
              onChange={(e) => {
                setBaseUrl(e.target.value);
                setUrlErr(e.target.value.trim() ? validateBaseUrl(e.target.value) : null);
              }}
            />
            {urlErr ? (
              <div className="field-error">{urlErr}</div>
            ) : (
              <div className="small muted">
                OpenAI 兼容接口通常以 /v1 结尾；只支持 http:// 或 https://，不能包含查询参数或账号密码。
              </div>
            )}
          </div>
          <div className="field">
            <label className="field-label">接口密钥</label>
            <input
              className="input mono"
              type="password"
              placeholder={editingId ? "已保存，留空则不修改" : "填写你的接口密钥"}
              value={apiKey}
              autoComplete="new-password"
              spellCheck={false}
              onChange={(e) => {
                setApiKey(e.target.value);
                // 编辑时留空=不修改，不算错误
                setKeyErr(!editingId && e.target.value.trim() ? validateApiKey(e.target.value) : null);
              }}
            />
            {keyErr ? (
              <div className="field-error">{keyErr}</div>
            ) : (
              <div className="small muted">
                密钥只保存在本机 Windows 凭据管理器，不写入状态文件，也不会上传到极衡官方。
              </div>
            )}
          </div>
          {formError && (
            <div style={{ marginBottom: 12 }}>
              <Notice kind="error" detail={formError.detail}>
                {formError.message}
              </Notice>
            </div>
          )}
          <div className="btn-row">
            <button className="btn-primary btn" onClick={() => void save()} disabled={saving}>
              {saving ? "保存中..." : "保存配置"}
            </button>
            <button
              className="btn btn-ghost"
              onClick={() => {
                setFormOpen(false);
                setEditingId(null);
                setFormError(null);
              }}
              disabled={saving}
            >
              取消
            </button>
          </div>
        </div>
      )}

      {profiles.length === 0 && !formOpen ? (
        <div style={{ marginTop: 14 }}>
          <GuidePrompt
            title="还没有自定义接口配置"
            desc="你可以保存多个自定义接口配置并随时切换，每个配置的密钥单独存放在 Windows 凭据管理器。"
            steps={[
              "点击「添加配置」，填写配置名称、接口地址（Base URL）和密钥",
              "保存后点击「刷新模型」获取该接口的模型列表",
              "点击「设为当前」切换到我的接口，再测试连接或一键配置",
            ]}
            actionLabel="添加配置"
            onAction={openNew}
          />
        </div>
      ) : (
        <div style={{ marginTop: 14 }}>
          {profiles.map((p) => {
            const isActive = activeId === p.id;
            const isEffective = isActive && zone === "custom";
            const busy = busyId === p.id;
            const res = testResult?.id === p.id ? testResult.res : null;
            return (
              <div className="glass panel profile-card" key={p.id}>
                <div className="profile-head">
                  <div className="profile-title">
                    <b>{p.name}</b>
                    {isEffective ? (
                      <span className="tag on">当前生效</span>
                    ) : isActive ? (
                      <span className="tag">已选中 · 未生效</span>
                    ) : null}
                  </div>
                  <div className="btn-row">
                    <button
                      className={isEffective ? "btn btn-sm" : "btn btn-primary btn-sm"}
                      disabled={busy || isEffective}
                      onClick={() => void select(p)}
                    >
                      <Check size={13} />
                      {isEffective ? "使用中" : "设为当前"}
                    </button>
                    <button
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => openEdit(p)}
                    >
                      <Pencil size={13} />
                      编辑
                    </button>
                    <button
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => void refreshModels(p)}
                    >
                      <RefreshCw size={13} />
                      刷新模型
                    </button>
                    <button
                      className="btn btn-sm"
                      disabled={busy}
                      onClick={() => void testProfile(p)}
                    >
                      连接测试
                    </button>
                    <button
                      className="btn btn-sm btn-danger"
                      disabled={busy}
                      onClick={() => setConfirmDelete(p)}
                    >
                      <Trash2 size={13} />
                      删除
                    </button>
                  </div>
                </div>
                <div className="profile-info">
                  <div className="profile-kv">
                    <span className="meta-k">接口地址</span>
                    <span className="mono profile-url" title={p.baseUrl}>
                      {p.baseUrl}
                    </span>
                  </div>
                  <div className="profile-kv">
                    <span className="meta-k">密钥</span>
                    <span className="mono">{p.keyMasked || "未保存"}</span>
                  </div>
                  <div className="profile-kv">
                    <span className="meta-k">模型</span>
                    <span>
                      {p.models.length > 0
                        ? `${p.models.length} 个 · 当前 ${p.currentModel ?? p.models[0]}`
                        : "尚未获取，点击「刷新模型」"}
                    </span>
                  </div>
                </div>
                {res && (
                  <div className="profile-test">
                    <Notice kind={res.ok ? "ok" : "error"}>{res.message}</Notice>
                    {res.attempts.length > 0 && (
                      <div className="test-attempts">
                        {res.attempts.map((a, i) => (
                          <div className="attempt-row" key={i}>
                            <span>第 {i + 1} 次</span>
                            <span className={a.ok ? "ok" : "warn-text"}>
                              {a.ok ? "通过" : "失败"}
                            </span>
                            <span className="mono">{a.status ? `HTTP ${a.status}` : "网络错误"}</span>
                            <span className="mono">{a.totalMs} ms</span>
                            <span className="small muted">{a.error ?? "/v1/models"}</span>
                          </div>
                        ))}
                      </div>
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
          说明：自定义接口的模型能力、上下文长度与价格取决于你使用的服务商，客户端不会编造；我的接口模式下仅提供一键配置与连接测试，不显示极衡官方分组倍率与余额，也不使用官方智能客服。
        </Notice>
      </div>

      <ConfirmDialog
        open={!!confirmDelete}
        title={`删除自定义接口「${confirmDelete?.name ?? ""}」？`}
        confirmLabel="确认删除"
        danger
        busy={busyId === confirmDelete?.id}
        onCancel={() => setConfirmDelete(null)}
        onConfirm={() => confirmDelete && void remove(confirmDelete)}
      >
        <div>
          将删除该配置以及保存在 Windows 凭据管理器中的接口密钥，且无法恢复。已写入 Claude Code / Codex 的配置不会被修改。
        </div>
      </ConfirmDialog>
    </div>
  );
}
