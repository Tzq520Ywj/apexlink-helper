import { useState } from "react";
import { api, ApiError } from "../lib/api";
import type { Bootstrap, ConnectionTestResult } from "../lib/types";
import type { Page } from "../lib/nav";
import { activeCustomProfile, isConnected, zoneOf } from "../lib/zone";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onRefreshLine: () => Promise<void>;
  onNavigate: (p: Page) => void;
}

export function ConnectionTest({
  boot,
  notify,
  onRefresh,
  onRefreshLine,
  onNavigate,
}: Props) {
  const s = boot.state;
  const zone = zoneOf(boot);
  const profile = activeCustomProfile(boot);
  const connected = isConnected(boot);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<ConnectionTestResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!connected) {
    return zone === "custom" ? (
      <GuidePrompt
        title="尚未接入「我的接口」"
        desc="请先在「我的接口」添加并选择自定义接口配置，保存密钥后才能做连接测试。"
        actionLabel="去我的接口"
        onAction={() => onNavigate("my_apis")}
      />
    ) : (
      <GuidePrompt
        title="尚未接入极衡官方"
        desc="完成账号登录或粘贴密钥后，可以发送不计费请求验证线路与密钥是否可用。"
        actionLabel="去接入引导"
        onAction={() => onNavigate("overview")}
      />
    );
  }

  async function run() {
    setBusy(true);
    setError(null);
    try {
      const r = await api.testConnection();
      setResult(r);
      await onRefresh();
      await onRefreshLine();
      notify(r.ok ? "连接测试通过" : r.message, r.ok ? "ok" : "err");
    } catch (e) {
      setResult(null);
      const msg = e instanceof ApiError ? e.message : "测试失败，请重试";
      setError(msg);
      notify(msg, "err");
      await onRefreshLine();
    } finally {
      setBusy(false);
    }
  }

  return (
    <div>
      <div className={`glass panel pad zone-banner ${zone}`}>
        <div className="zone-banner-row">
          <div style={{ minWidth: 0 }}>
            <div className="zone-banner-title">
              <span className={`zone-badge ${zone}`}>
                <i />
                测试对象：{zone === "custom" ? "我的接口（自定义）" : "极衡官方"}
              </span>
            </div>
            <div className="kv-list" style={{ marginTop: 10 }}>
              <div className="kv">
                <span className="k">接口地址</span>
                <span className="v mono small">
                  {zone === "custom" ? profile?.baseUrl ?? "—" : boot.apiUrl}
                </span>
              </div>
              <div className="kv">
                <span className="k">密钥</span>
                <span className="v mono small">{s.keyMasked ?? "—"}</span>
              </div>
              <div className="kv">
                <span className="k">当前模型</span>
                <span className="v mono small">{s.currentModel ?? "—"}</span>
              </div>
            </div>
          </div>
        </div>
      </div>

      <p className="desc" style={{ marginTop: 14 }}>
        {zone === "custom"
          ? "对当前自定义接口的模型列表地址连续发送 3 次不计费请求，验证 Base URL 与密钥是否可用；不会调用极衡官方接口。"
          : "发送一个不计费的测试请求，确认线路和密钥可用。主线路连接失败时会自动切换到备用线路重试。"}
      </p>
      <button className="btn btn-primary btn-big" onClick={() => void run()} disabled={busy}>
        {busy ? "测试中..." : "开始测试"}
      </button>

      {error && (
        <div style={{ marginTop: 16 }}>
          <Notice kind="error">{error}</Notice>
        </div>
      )}

      {result && (
        <>
          <div style={{ marginTop: 16 }}>
            <Notice kind={result.ok ? "ok" : "error"}>{result.message}</Notice>
          </div>
          <div className="glass panel" style={{ marginTop: 12 }}>
            {result.attempts.map((a, i) => (
              <div className="row" key={i}>
                <b>第 {i + 1} 次测试</b>
                <span className="mono">{a.error ?? "模型列表接口 /v1/models"}</span>
                <em className={a.ok ? "ok" : "warn-text"}>
                  {a.ok ? `通过 · ${a.totalMs} 毫秒` : `失败${a.status ? ` · HTTP ${a.status}` : ""}`}
                </em>
                <em className="small num">首包 {a.ttfbMs} ms</em>
              </div>
            ))}
            {result.ok && (
              <div className="row">
                <b>可用模型</b>
                <span>共获取 {result.modelCount} 个可用模型</span>
                <em className="ok">正常</em>
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
}
