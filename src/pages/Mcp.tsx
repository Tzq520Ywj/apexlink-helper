import { useEffect, useState } from "react";
import { api, ApiError } from "../lib/api";
import type { McpView, ParsedMcp, TestMcpResult } from "../lib/types";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";

interface Props {
  notify: (msg: string, kind?: "ok" | "err") => void;
}

interface PendingRemove {
  view: McpView;
  target: "claude" | "codex";
}

function splitArgs(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function splitEnv(text: string): { env: Record<string, string>; error?: string } {
  const env: Record<string, string> = {};
  for (const line of text.split(/\r?\n/)) {
    const s = line.trim();
    if (!s) continue;
    const idx = s.indexOf("=");
    if (idx <= 0) return { env, error: `环境变量格式应为 KEY=VALUE：${s}` };
    env[s.slice(0, idx).trim()] = s.slice(idx + 1).trim();
  }
  return { env };
}

export function Mcp({ notify }: Props) {
  const [list, setList] = useState<McpView[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [pendingRemove, setPendingRemove] = useState<PendingRemove | null>(null);
  const [pendingDelete, setPendingDelete] = useState<McpView | null>(null);
  const [search, setSearch] = useState("");

  const [showForm, setShowForm] = useState(false);
  const [tab, setTab] = useState<"form" | "paste">("form");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [envText, setEnvText] = useState("");
  const [targetClaude, setTargetClaude] = useState(true);
  const [targetCodex, setTargetCodex] = useState(true);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<TestMcpResult | null>(null);
  const [configText, setConfigText] = useState("");
  const [parsed, setParsed] = useState<ParsedMcp[]>([]);
  const [parseError, setParseError] = useState<string | null>(null);
  const [parsing, setParsing] = useState(false);

  async function load() {
    setLoading(true);
    setError(null);
    try {
      setList(await api.listMcp());
    } catch (e) {
      setError(e instanceof ApiError ? e.message : "读取 MCP 列表失败");
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  async function setOne(view: McpView, target: "claude" | "codex", enabled: boolean) {
    setBusy(`${view.id}:${target}`);
    setError(null);
    try {
      const next = await api.setMcp(view.id, target, enabled);
      setList(next);
      notify(
        enabled
          ? `已把「${view.name}」写入 ${target === "claude" ? "Claude Code" : "Codex"} 配置（已备份）`
          : `已从 ${target === "claude" ? "Claude Code" : "Codex"} 配置移除「${view.name}」（已备份）`,
      );
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "操作失败";
      setError(msg);
      notify(msg, "err");
    } finally {
      setBusy(null);
    }
  }

  function onToggle(view: McpView, target: "claude" | "codex", next: boolean) {
    if (!next) {
      setPendingRemove({ view, target });
      return;
    }
    void setOne(view, target, true);
  }

  function resetForm() {
    setName("");
    setDescription("");
    setCommand("");
    setArgsText("");
    setEnvText("");
    setConfigText("");
    setParsed([]);
    setParseError(null);
    setFormError(null);
    setTestResult(null);
    setTab("form");
    setTargetClaude(true);
    setTargetCodex(true);
  }

  function fillFromParsed(item: ParsedMcp) {
    setName(item.name);
    setCommand(item.command);
    setArgsText(item.args.join("\n"));
    setEnvText(
      Object.entries(item.env)
        .map(([k, v]) => `${k}=${v}`)
        .join("\n"),
    );
    setTestResult(null);
  }

  async function parseConfig() {
    setParseError(null);
    setParsed([]);
    if (!configText.trim()) {
      setParseError("请粘贴 mcpServers 配置内容。");
      return;
    }
    setParsing(true);
    try {
      const items = await api.parseMcpConfig(configText);
      setParsed(items);
      if (items.length > 0) {
        fillFromParsed(items[0]);
        notify(
          items.length > 1
            ? `识别到 ${items.length} 个 MCP，已填入第一个，可在上方切换`
            : `已识别 MCP「${items[0].name}」，已填入表单`,
        );
      }
    } catch (e) {
      setParseError(e instanceof ApiError ? e.message : "配置识别失败");
    } finally {
      setParsing(false);
    }
  }

  async function testConnection() {
    setFormError(null);
    setTestResult(null);
    if (!command.trim()) {
      setFormError("请先填写启动命令。");
      return;
    }
    const { env, error: envErr } = splitEnv(envText);
    if (envErr) {
      setFormError(envErr);
      return;
    }
    setTesting(true);
    try {
      const r = await api.testMcpConnection(command.trim(), splitArgs(argsText), env);
      setTestResult(r);
    } catch (e) {
      setFormError(e instanceof ApiError ? e.message : "测试连接失败");
    } finally {
      setTesting(false);
    }
  }

  async function saveMcp() {
    setFormError(null);
    const targets: string[] = [];
    if (targetClaude) targets.push("claude");
    if (targetCodex) targets.push("codex");
    if (targets.length === 0) {
      setFormError("请至少选择一个写入目标（Claude Code 或 Codex）。");
      return;
    }
    if (!name.trim()) {
      setFormError("请填写 MCP 名称。");
      return;
    }
    if (!command.trim()) {
      setFormError("请填写启动命令。");
      return;
    }
    const { env, error: envErr } = splitEnv(envText);
    if (envErr) {
      setFormError(envErr);
      return;
    }
    setSaving(true);
    try {
      const next = await api.addMcp(
        name.trim(),
        description.trim(),
        command.trim(),
        splitArgs(argsText),
        env,
        targets,
      );
      setList(next);
      setShowForm(false);
      resetForm();
      notify("MCP 已添加并写入配置（已备份）");
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "添加 MCP 失败";
      setFormError(msg);
    } finally {
      setSaving(false);
    }
  }

  const filtered = list.filter((m) => {
    const q = search.trim().toLowerCase();
    if (!q) return true;
    return (
      m.name.toLowerCase().includes(q) ||
      m.id.toLowerCase().includes(q) ||
      m.description.toLowerCase().includes(q) ||
      m.commandDisplay.toLowerCase().includes(q)
    );
  });

  return (
    <div>
      <div className="toolbar">
        <input
          className="search"
          placeholder="搜索 MCP 服务器"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <button
          className="btn btn-primary"
          onClick={() => {
            setShowForm((v) => !v);
            setFormError(null);
          }}
        >
          ＋ 添加 MCP
        </button>
      </div>

      {error && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="error">{error}</Notice>
        </div>
      )}

      <div className="glass panel">
        {loading ? (
          <div className="empty">加载中...</div>
        ) : filtered.length === 0 ? (
          <div className="empty">没有找到 MCP 服务器</div>
        ) : (
          filtered.map((v) => {
            const running = v.claude || v.codex;
            return (
              <div className="row" key={v.id}>
                <b>
                  {v.name}
                  {!v.builtin && (
                    <span className="small muted" style={{ fontWeight: 400, marginLeft: 6 }}>
                      自定义
                    </span>
                  )}
                </b>
                <span className="mono">{v.commandDisplay}</span>
                <em className={running ? "ok" : ""}>{running ? "运行中" : "已停用"}</em>
                <div className="row-actions">
                  <label className="checkbox" title="写入 Claude Code（~/.claude.json）">
                    <input
                      type="checkbox"
                      checked={v.claude}
                      disabled={busy === `${v.id}:claude`}
                      onChange={(e) => onToggle(v, "claude", e.target.checked)}
                    />
                    Claude Code
                  </label>
                  <label className="checkbox" title="写入 Codex（~/.codex/config.toml）">
                    <input
                      type="checkbox"
                      checked={v.codex}
                      disabled={busy === `${v.id}:codex`}
                      onChange={(e) => onToggle(v, "codex", e.target.checked)}
                    />
                    Codex
                  </label>
                  {!v.builtin && (
                    <button className="btn btn-danger btn-sm" onClick={() => setPendingDelete(v)}>
                      删除
                    </button>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>

      {showForm && (
        <div className="glass form">
          <h3>添加 MCP 服务器</h3>
          <div className="tabs">
            <button className={`tab ${tab === "form" ? "active" : ""}`} onClick={() => setTab("form")}>
              表单填写
            </button>
            <button className={`tab ${tab === "paste" ? "active" : ""}`} onClick={() => setTab("paste")}>
              粘贴配置
            </button>
          </div>

          {tab === "paste" && (
            <div>
              <label>
                配置内容
                <textarea
                  rows={6}
                  className="mono"
                  value={configText}
                  onChange={(e) => setConfigText(e.target.value)}
                  placeholder='粘贴 {"mcpServers": {"name": {"command": "npx", "args": ["-y", "pkg"], "env": {}}}} 格式配置，自动识别'
                />
              </label>
              <div className="btn-row" style={{ marginBottom: 14 }}>
                <button className="btn" onClick={() => void parseConfig()} disabled={parsing}>
                  {parsing ? "识别中..." : "识别配置并填入表单"}
                </button>
                {parsed.length > 1 && (
                  <select
                    className="input"
                    style={{ maxWidth: 240 }}
                    onChange={(e) => {
                      const idx = Number(e.target.value);
                      if (parsed[idx]) fillFromParsed(parsed[idx]);
                    }}
                  >
                    {parsed.map((p, i) => (
                      <option key={i} value={i}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                )}
              </div>
              {parseError && (
                <div style={{ marginBottom: 12 }}>
                  <Notice kind="error">{parseError}</Notice>
                </div>
              )}
            </div>
          )}

          <div>
            <label>
              名称
              <input
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="例如：文件系统"
              />
            </label>
            <label>
              说明（可选）
              <input
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                placeholder="这个 MCP 用来做什么"
              />
            </label>
            <label>
              启动命令
              <input
                className="mono"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
                placeholder="npx -y @modelcontextprotocol/server-filesystem"
              />
            </label>
            <label>
              参数
              <textarea
                rows={3}
                className="mono"
                value={argsText}
                onChange={(e) => setArgsText(e.target.value)}
                placeholder={"每个参数一行，例如：\n-y\n@modelcontextprotocol/server-filesystem\nD:\\项目"}
              />
            </label>
            <label>
              环境变量
              <textarea
                rows={2}
                className="mono"
                value={envText}
                onChange={(e) => setEnvText(e.target.value)}
                placeholder={"KEY=VALUE，每行一个，可留空"}
              />
            </label>
          </div>

          <label>
            写入到
            <span className="checks">
              <label>
                <input
                  type="checkbox"
                  checked={targetClaude}
                  onChange={(e) => setTargetClaude(e.target.checked)}
                />
                Claude Code（~/.claude.json）
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={targetCodex}
                  onChange={(e) => setTargetCodex(e.target.checked)}
                />
                Codex（~/.codex/config.toml）
              </label>
            </span>
          </label>

          {formError && (
            <div style={{ marginBottom: 12 }}>
              <Notice kind="error">{formError}</Notice>
            </div>
          )}
          <div className="actions">
            <button
              className="btn"
              onClick={() => {
                setShowForm(false);
                resetForm();
              }}
              disabled={saving}
            >
              取消
            </button>
            <button className="btn" onClick={() => void testConnection()} disabled={testing}>
              {testing ? "测试中..." : "测试连接"}
            </button>
            <button className="btn btn-primary" onClick={() => void saveMcp()} disabled={saving}>
              {saving ? "正在写入..." : "添加并启用"}
            </button>
          </div>
          {testResult && (
            <p className={`hint ${testResult.ok ? "" : "err"}`}>
              {testResult.message}
              {testResult.serverName ? ` · ${testResult.serverName}` : ""}
              {testResult.serverVersion ? ` ${testResult.serverVersion}` : ""} · {testResult.elapsedMs}ms
            </p>
          )}
        </div>
      )}

      <div style={{ marginTop: 14 }}>
        <Notice>
          Claude Code 的 MCP 写在 ~/.claude.json 的 mcpServers，Codex 写在 ~/.codex/config.toml 的 [mcp_servers.&lt;name&gt;]。首次使用会通过 npx 下载对应 MCP 包，需要本机已安装 Node.js；每次改动前自动备份，重启对应工具生效。
        </Notice>
      </div>

      <ConfirmDialog
        open={!!pendingRemove}
        title={`移除 MCP「${pendingRemove?.view.name ?? ""}」？`}
        confirmLabel="确认移除"
        danger
        busy={!!busy}
        onCancel={() => setPendingRemove(null)}
        onConfirm={() => {
          if (!pendingRemove) return;
          const p = pendingRemove;
          void setOne(p.view, p.target, false).then(() => setPendingRemove(null));
        }}
      >
        <div>
          将从 {pendingRemove?.target === "claude" ? "Claude Code（~/.claude.json）" : "Codex（~/.codex/config.toml）"}{" "}
          中删除该 MCP 条目。删除前会先备份配置文件；仅移除本软件写入的条目。
        </div>
      </ConfirmDialog>

      <ConfirmDialog
        open={!!pendingDelete}
        title={`删除自定义 MCP「${pendingDelete?.name ?? ""}」？`}
        confirmLabel="确认删除"
        danger
        busy={!!busy}
        onCancel={() => setPendingDelete(null)}
        onConfirm={() => {
          if (!pendingDelete) return;
          const m = pendingDelete;
          setBusy(m.id);
          void api
            .removeCustomMcp(m.id)
            .then((next) => {
              setList(next);
              notify(`已删除自定义 MCP「${m.name}」`);
            })
            .catch((e) => {
              const msg = e instanceof ApiError ? e.message : "删除失败";
              setError(msg);
              notify(msg, "err");
            })
            .finally(() => {
              setBusy(null);
              setPendingDelete(null);
            });
        }}
      >
        <div>将从 Claude Code / Codex 配置中移除该 MCP 条目并删除本地定义，修改前会自动备份配置文件。</div>
      </ConfirmDialog>
    </div>
  );
}
