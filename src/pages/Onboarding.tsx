import { useEffect, useRef, useState } from "react";
import { ClipboardPaste, Loader2, LogIn, RefreshCw, ShieldCheck } from "lucide-react";
import { api, ApiError } from "../lib/api";
import { copyText } from "../lib/clipboard";
import type { ApplyResult, Bootstrap, LoginCaptchaConfig, ToolInfo } from "../lib/types";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";
import { TurnstileWidget } from "../components/TurnstileWidget";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onDone: () => void;
}

interface ErrState {
  message: string;
  detail?: string;
  kind: string;
}

function errOf(e: unknown): ErrState {
  if (e instanceof ApiError) return { message: e.message, detail: e.detail, kind: e.kind };
  return { message: e instanceof Error ? e.message : "操作失败，请重试", kind: "unknown" };
}

export function Onboarding({ boot, notify, onRefresh, onDone }: Props) {
  const [localBoot, setLocalBoot] = useState<Bootstrap>(boot);
  useEffect(() => setLocalBoot(boot), [boot]);

  const [step, setStep] = useState(1);
  const [mode, setMode] = useState<"account" | "key">("account");

  // 账号登录
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [loginBusy, setLoginBusy] = useState(false);
  const [loginError, setLoginError] = useState<ErrState | null>(null);
  const [twofa, setTwofa] = useState<{ tempToken: string; masked: string } | null>(null);
  const [code, setCode] = useState("");
  const [captchaCfg, setCaptchaCfg] = useState<LoginCaptchaConfig | null>(null);
  const [captchaError, setCaptchaError] = useState<string | null>(null);
  const [captchaLoading, setCaptchaLoading] = useState(false);
  const [turnstileToken, setTurnstileToken] = useState<string | null>(null);
  const [captchaAttempt, setCaptchaAttempt] = useState(0);

  async function loadCaptchaConfig() {
    setCaptchaLoading(true);
    setCaptchaError(null);
    setTurnstileToken(null);
    try {
      const cfg = await api.getLoginCaptcha();
      setCaptchaCfg(cfg);
    } catch (e) {
      setCaptchaCfg(null);
      setCaptchaError(errOf(e).message);
    } finally {
      setCaptchaLoading(false);
    }
  }

  useEffect(() => {
    if (step === 1 && mode === "account" && !twofa) {
      void loadCaptchaConfig();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [step, mode, twofa]);

  // 密钥粘贴
  const [keyInput, setKeyInput] = useState("");
  const [validating, setValidating] = useState(false);
  const [keyError, setKeyError] = useState<ErrState | null>(null);
  const [keyOk, setKeyOk] = useState(false);
  const lastChecked = useRef("");

  // 工具选择
  const [tools, setTools] = useState<ToolInfo[]>(boot.tools);
  const [selClaude, setSelClaude] = useState(true);
  const [selCodex, setSelCodex] = useState(true);
  const [detecting, setDetecting] = useState(false);

  // 完成
  const [applyBusy, setApplyBusy] = useState(false);
  const [applyError, setApplyError] = useState<ErrState | null>(null);
  const [driftConfirm, setDriftConfirm] = useState(false);
  const [applyResult, setApplyResult] = useState<ApplyResult | null>(null);

  const state = localBoot.state;

  async function refreshLocal() {
    const b = await onRefresh();
    setLocalBoot(b);
    setTools(b.tools);
    return b;
  }

  async function doLogin() {
    setLoginError(null);
    if (!email.trim() || !password) {
      setLoginError({ kind: "input", message: "请填写邮箱和密码。" });
      return;
    }
    if (captchaCfg?.enabled) {
      if (captchaCfg.provider !== "turnstile") {
        setLoginError({
          kind: "captcha",
          message:
            captchaCfg.message ??
            "站点启用了当前版本暂不支持的人机验证，请改用「粘贴密钥」接入。",
        });
        return;
      }
      if (!turnstileToken) {
        setLoginError({ kind: "input", message: "请先完成人机验证再登录。" });
        return;
      }
    }
    setLoginBusy(true);
    try {
      const out = await api.loginAccount(email.trim(), password, turnstileToken);
      if (out.requires2fa) {
        setTwofa({ tempToken: out.tempToken ?? "", masked: out.emailMasked ?? "" });
        setCode("");
        return;
      }
      await refreshLocal();
      setStep(2);
    } catch (e) {
      setLoginError(errOf(e));
    } finally {
      setLoginBusy(false);
      // Turnstile token 一次性使用；无论成功失败都清空并重置组件
      setTurnstileToken(null);
      setCaptchaAttempt((n) => n + 1);
    }
  }

  async function do2fa() {
    if (!twofa) return;
    setLoginError(null);
    if (code.trim().length < 6) {
      setLoginError({ kind: "input", message: "请输入 6 位动态验证码。" });
      return;
    }
    setLoginBusy(true);
    try {
      await api.login2fa(twofa.tempToken, code.trim());
      await refreshLocal();
      setStep(2);
    } catch (e) {
      setLoginError(errOf(e));
    } finally {
      setLoginBusy(false);
    }
  }

  async function validateKey(raw: string) {
    const k = raw.trim();
    if (!k) return;
    lastChecked.current = k;
    setValidating(true);
    setKeyError(null);
    setKeyOk(false);
    try {
      await api.pasteKey(k);
      setKeyOk(true);
      await refreshLocal();
    } catch (e) {
      setKeyError(errOf(e));
    } finally {
      setValidating(false);
    }
  }

  // 粘贴后自动验证（防抖 800ms）
  useEffect(() => {
    const k = keyInput.trim();
    if (k.length < 8) {
      setKeyOk(false);
      setKeyError(null);
      return;
    }
    if (k === lastChecked.current) return;
    const timer = window.setTimeout(() => {
      void validateKey(k);
    }, 800);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keyInput]);

  async function pasteFromClipboard() {
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        setKeyInput(text.trim());
      } else {
        notify("剪贴板里没有内容", "err");
      }
    } catch {
      notify("无法读取剪贴板，请手动粘贴（Ctrl+V）", "err");
    }
  }

  async function reDetect() {
    setDetecting(true);
    try {
      const t = await api.detectTools();
      setTools(t);
      notify("已重新检测本机工具");
    } catch (e) {
      notify(errOf(e).message, "err");
    } finally {
      setDetecting(false);
    }
  }

  async function runInstall(tool: ToolInfo) {
    try {
      await api.runInstall(tool.id);
      notify(`已开始后台静默安装 ${tool.name}，约 1~3 分钟后点击「重新检测」`);
    } catch (e) {
      notify(errOf(e).message, "err");
    }
  }

  async function doApply(ack: boolean) {
    setApplyError(null);
    setApplyBusy(true);
    try {
      const toolsList: string[] = [];
      if (selClaude) toolsList.push("claude_code");
      if (selCodex) toolsList.push("codex");
      const result = await api.applyConfigs(toolsList, ack);
      setApplyResult(result);
      setDriftConfirm(false);
      await refreshLocal();
      setStep(4);
    } catch (e) {
      const err = errOf(e);
      if (err.kind === "drift" && !ack) {
        setDriftConfirm(true);
      } else {
        setApplyError(err);
      }
    } finally {
      setApplyBusy(false);
    }
  }

  const canStep2Next = mode === "account" ? state.hasKey : keyOk;
  const stepTitle = step === 1 ? "接入密钥" : step === 2 ? "选择工具" : step === 3 ? "完成接入" : "接入完成";

  return (
    <div className="guide">
      <div className="guide-head">
        <img src="/apexlink-mark.svg" alt="ApexLink" className="guide-mark" />
        <div>
          <div className="guide-title">极衡助手 ApexLink Helper</div>
          <div className="guide-desc">一个密钥，接入主流模型 · 极速接入，衡稳调度</div>
        </div>
      </div>
      <div className="guide-step">
        步骤 {step > 3 ? 3 : step} / 3 · {stepTitle}
      </div>
      <div className="guide-content">

        {step === 1 && (
          <div>
            <div className="tabs">
              <button
                className={`tab ${mode === "account" ? "active" : ""}`}
                onClick={() => setMode("account")}
              >
                账号登录（自动建密钥）
              </button>
              <button
                className={`tab ${mode === "key" ? "active" : ""}`}
                onClick={() => setMode("key")}
              >
                粘贴密钥
              </button>
            </div>

            {mode === "account" && (
              <div>
                {!twofa ? (
                  <>
                    <div className="field">
                      <label className="field-label">邮箱</label>
                      <input
                        className="input"
                        type="email"
                        name="apexlink-login-email"
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        placeholder="登录控制台使用的邮箱"
                        value={email}
                        autoFocus
                        onChange={(e) => setEmail(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.nativeEvent.isComposing) return;
                          if (e.key === "Enter") void doLogin();
                        }}
                      />
                    </div>
                    <div className="field">
                      <label className="field-label">密码</label>
                      <input
                        className="input"
                        type="password"
                        name="apexlink-login-password"
                        autoComplete="new-password"
                        autoCapitalize="none"
                        spellCheck={false}
                        placeholder="账号密码，仅用于本次登录，不会保存在本机"
                        value={password}
                        onChange={(e) => setPassword(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.nativeEvent.isComposing) return;
                          if (e.key === "Enter") void doLogin();
                        }}
                      />
                    </div>
                    {captchaLoading && (
                      <div className="small muted" style={{ marginBottom: 12 }}>
                        正在读取站点人机验证配置...
                      </div>
                    )}
                    {captchaError && !captchaLoading && (
                      <div style={{ marginBottom: 12 }}>
                        <Notice kind="error">
                          无法读取站点人机验证配置：{captchaError}
                          <div style={{ marginTop: 8 }}>
                            <button
                              type="button"
                              className="btn btn-ghost btn-sm"
                              onClick={() => void loadCaptchaConfig()}
                            >
                              重试
                            </button>
                          </div>
                        </Notice>
                      </div>
                    )}
                    {captchaCfg?.enabled && captchaCfg.provider === "turnstile" && captchaCfg.siteKey && (
                      <div className="field">
                        <label className="field-label">人机验证</label>
                        <TurnstileWidget
                          key={captchaCfg.siteKey}
                          siteKey={captchaCfg.siteKey}
                          onToken={setTurnstileToken}
                          resetSignal={captchaAttempt}
                        />
                      </div>
                    )}
                    {captchaCfg?.enabled && captchaCfg.provider !== "turnstile" && (
                      <div style={{ marginBottom: 12 }}>
                        <Notice kind="warn">
                          {captchaCfg.message ??
                            "站点启用了当前版本暂不支持的人机验证，请改用「粘贴密钥」接入。"}
                        </Notice>
                      </div>
                    )}
                    {loginError && (
                      <div style={{ marginBottom: 12 }}>
                        <Notice kind="error" detail={loginError.detail}>
                          {loginError.message}
                        </Notice>
                      </div>
                    )}
                    <div className="btn-row">
                      <button className="btn btn-primary" onClick={() => void doLogin()} disabled={loginBusy}>
                        {loginBusy ? <Loader2 className="spin-icon" size={15} /> : <LogIn size={15} />}
                        {loginBusy ? "登录中..." : "登录并获取密钥"}
                      </button>
                      <span className="small muted">登录后自动创建或复用名为 ApexLink Helper 的密钥</span>
                    </div>
                  </>
                ) : (
                  <>
                    <Notice>
                      账号 {twofa.masked} 开启了两步验证，请输入验证器中的 6 位动态验证码。
                    </Notice>
                    <div className="field" style={{ marginTop: 14 }}>
                      <label className="field-label">动态验证码</label>
                      <input
                        className="input"
                        inputMode="numeric"
                        name="apexlink-login-2fa"
                        autoComplete="off"
                        spellCheck={false}
                        maxLength={6}
                        placeholder="6 位数字"
                        value={code}
                        autoFocus
                        onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))}
                        onKeyDown={(e) => {
                          if (e.nativeEvent.isComposing) return;
                          if (e.key === "Enter") void do2fa();
                        }}
                      />
                    </div>
                    {loginError && (
                      <div style={{ marginBottom: 12 }}>
                        <Notice kind="error" detail={loginError.detail}>
                          {loginError.message}
                        </Notice>
                      </div>
                    )}
                    <div className="btn-row">
                      <button className="btn btn-primary" onClick={() => void do2fa()} disabled={loginBusy}>
                        {loginBusy ? "验证中..." : "验证并继续"}
                      </button>
                      <button
                        className="btn btn-ghost"
                        onClick={() => {
                          setTwofa(null);
                          setLoginError(null);
                        }}
                        disabled={loginBusy}
                      >
                        返回
                      </button>
                    </div>
                  </>
                )}
              </div>
            )}

            {mode === "key" && (
              <div>
                <div className="field">
                  <label className="field-label">API 密钥（以 sk- 开头）</label>
                  <div className="input-row">
                    <input
                      className="input mono"
                      placeholder="sk-..."
                      value={keyInput}
                      autoFocus
                      onChange={(e) => setKeyInput(e.target.value)}
                      onKeyDown={(e) => e.key === "Enter" && void validateKey(keyInput)}
                    />
                    <button className="btn btn-ghost" onClick={() => void pasteFromClipboard()}>
                      <ClipboardPaste size={15} />
                      粘贴
                    </button>
                  </div>
                  <div className="small muted">
                    粘贴后会自动验证；密钥只保存在本机 Windows 凭据管理器，不会上传到任何第三方。
                  </div>
                </div>

                {validating && (
                  <Notice>
                    <span className="flex">
                      <span className="spinner" /> 正在验证密钥并获取可用模型...
                    </span>
                  </Notice>
                )}
                {keyOk && !validating && (
                  <Notice kind="ok">
                    密钥有效
                    {state.currentGroup?.name ? ` · 分组：${state.currentGroup.name}` : ""}
                    {state.models.length ? ` · ${state.models.length} 个可用模型` : ""}
                    {state.currentModel ? ` · 默认模型：${state.currentModel}` : ""}
                  </Notice>
                )}
                {keyError && !validating && (
                  <Notice kind="error" detail={keyError.detail}>
                    {keyError.message}
                  </Notice>
                )}
              </div>
            )}

            <div className="onboarding-foot">
              <button
                className="btn-link"
                onClick={() => {
                  void copyText(localBoot.consoleUrl);
                  notify("已复制控制台地址");
                }}
              >
                控制台：{localBoot.consoleUrl.replace(/^https?:\/\//, "")}（点击复制）
              </button>
              <button
                className="btn btn-primary"
                disabled={!canStep2Next}
                onClick={() => setStep(2)}
              >
                下一步
              </button>
            </div>
          </div>
        )}

        {step === 2 && (
          <div>
            <div className="onboarding-section-title">选择要一键接入的工具</div>
            <div className="space-y">
              {tools.map((t) => {
                const checked = t.id === "claude_code" ? selClaude : selCodex;
                return (
                  <div className="panel" key={t.id} style={{ padding: "14px 16px" }}>
                    <div className="flex-between">
                      <label className="checkbox">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={(e) =>
                            t.id === "claude_code"
                              ? setSelClaude(e.target.checked)
                              : setSelCodex(e.target.checked)
                          }
                        />
                        <span className="strong" style={{ color: "var(--text)", fontSize: 14 }}>
                          {t.name}
                        </span>
                      </label>
                      <span className="flex small">
                        <span className={`status-dot ${t.installed ? "ok" : ""}`} />
                        {t.installed ? (
                          <span className="muted">
                            已安装{t.version ? ` · ${t.version}` : ""}
                          </span>
                        ) : (
                          <span className="muted">未检测到安装</span>
                        )}
                      </span>
                    </div>
                    {t.installed && t.path && (
                      <div className="small muted mono" style={{ marginTop: 6 }}>
                        {t.path}
                      </div>
                    )}
                    {!t.installed && (
                      <div style={{ marginTop: 10 }}>
                        <div className="small muted" style={{ marginBottom: 6 }}>
                          没装也没关系，可以先写入配置，装好后直接生效。安装命令：
                        </div>
                        {t.installCommands.map((c) => (
                          <div className="code-line" key={c.label} style={{ marginBottom: 6 }}>
                            <span className="muted" style={{ fontFamily: "var(--font)" }}>
                              {c.label}
                            </span>
                            <code>{c.command}</code>
                            <button
                              className="btn btn-ghost btn-sm"
                              onClick={() => {
                                void copyText(c.command);
                                notify("已复制安装命令");
                              }}
                            >
                              复制
                            </button>
                          </div>
                        ))}
                        <button
                          className="btn btn-ghost btn-sm"
                          onClick={() => void runInstall(t)}
                        >
                          后台静默安装
                        </button>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
            <div className="btn-row" style={{ marginTop: 12 }}>
              <button className="btn btn-ghost btn-sm" onClick={() => void reDetect()} disabled={detecting}>
                <RefreshCw size={14} />
                {detecting ? "检测中..." : "重新检测"}
              </button>
              <span className="small muted">写入的是标准 ~/.claude 与 ~/.codex 配置，读取这两份配置的桌面端/CLI 同时生效。</span>
            </div>

            <div className="onboarding-foot">
              <button className="btn btn-ghost" onClick={() => setStep(1)}>
                上一步
              </button>
              <button
                className="btn btn-primary"
                disabled={!selClaude && !selCodex}
                onClick={() => setStep(3)}
              >
                下一步
              </button>
            </div>
          </div>
        )}

        {step === 3 && (
          <div>
            <div className="onboarding-section-title">确认接入信息</div>
            <div className="panel" style={{ padding: "14px 16px" }}>
              <div className="kv-list">
                <div className="kv">
                  <span className="k">写入区域</span>
                  <span className="v">极衡官方</span>
                </div>
                <div className="kv">
                  <span className="k">密钥</span>
                  <span className="v mono">{state.keyMasked ?? "—"}</span>
                </div>
                <div className="kv">
                  <span className="k">当前分组</span>
                  <span className="v">{state.currentGroup?.name ?? "—"}</span>
                </div>
                <div className="kv">
                  <span className="k">当前模型</span>
                  <span className="v mono">{state.currentModel ?? "—"}</span>
                </div>
                <div className="kv">
                  <span className="k">要接入的工具</span>
                  <span className="v">
                    {[selClaude ? "Claude Code" : null, selCodex ? "Codex" : null]
                      .filter(Boolean)
                      .join("、")}
                  </span>
                </div>
              </div>
            </div>
            <div style={{ marginTop: 12 }}>
              <Notice>
                点击「一键接入」后会先自动备份现有配置到本软件的数据目录，再写入托管字段；不会删除你原有的其他配置项。
              </Notice>
            </div>
            {applyError && (
              <div style={{ marginTop: 12 }}>
                <Notice kind="error" detail={applyError.detail}>
                  {applyError.message}
                </Notice>
              </div>
            )}
            <div className="onboarding-foot">
              <button className="btn btn-ghost" onClick={() => setStep(2)} disabled={applyBusy}>
                上一步
              </button>
              <button className="btn btn-primary" onClick={() => void doApply(false)} disabled={applyBusy}>
                {applyBusy ? "正在写入配置..." : "一键接入"}
              </button>
            </div>
          </div>
        )}

        {step === 4 && applyResult && (
          <div>
            <div className="flex" style={{ gap: 10, marginBottom: 12 }}>
              <ShieldCheck size={22} />
              <div className="onboarding-section-title" style={{ margin: 0 }}>
                接入完成
              </div>
            </div>
            <Notice kind="ok">
              配置文件已写入，原配置已备份（备份编号 {applyResult.backupId}）。
            </Notice>
            <div className="panel" style={{ marginTop: 12, padding: "12px 16px" }}>
              {applyResult.files.map((f) => (
                <div className="kv" key={f.path} style={{ marginBottom: 6 }}>
                  <span className="k mono" style={{ fontSize: 12 }}>
                    {f.path}
                  </span>
                  <span className="v small">{f.message}</span>
                </div>
              ))}
            </div>
            <div style={{ marginTop: 12 }}>
              <Notice>
                重新打开 Claude Code / Codex 即可生效。之后可以在「分组与模型」里随时切换分组或模型。
              </Notice>
            </div>
            <div className="onboarding-foot">
              <span />
              <button className="btn btn-primary" onClick={onDone}>
                进入总览
              </button>
            </div>
          </div>
        )}
      </div>

      <ConfirmDialog
        open={driftConfirm}
        title="检测到配置文件被其他程序修改"
        confirmLabel="备份并合并写入"
        busy={applyBusy}
        onCancel={() => setDriftConfirm(false)}
        onConfirm={() => void doApply(true)}
      >
        <div>
          写入前发现目标配置文件在本软件上次写入后发生了变化。继续会先备份当前文件，并只更新本软件管理的字段，保留你的其它修改。
        </div>
        {applyError?.detail ? <div className="notice-detail">{applyError.detail}</div> : null}
      </ConfirmDialog>
    </div>
  );
}
