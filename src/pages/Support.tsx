import { useEffect, useRef, useState } from "react";
import { api, ApiError, openExternal } from "../lib/api";
import type { Bootstrap, ChatMessage } from "../lib/types";
import type { Page } from "../lib/nav";
import { isConnected, zoneOf } from "../lib/zone";
import { Notice } from "../components/Notice";
import { GuidePrompt } from "../components/GuidePrompt";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
  onNavigate: (p: Page) => void;
  onSwitchZone: (z: "official" | "custom") => Promise<void>;
}

const DEFAULT_QUICK = ["怎么充值", "分组倍率怎么选", "密钥在哪里看", "转人工客服"];

const WELCOME: ChatMessage = {
  role: "assistant",
  content: "你好，我是极衡科技智能客服。接入配置、分组倍率、充值到账、工具报错，问我就行。",
};

// 对话历史持久化到本地存储：离开客服页再回来（或切区重挂载）不丢。
// 按账号隔离，换账号登录不会看到上一个账号的对话；只存本机，不上传。
const HISTORY_KEY = "apexlink_support_history_v1";
const HISTORY_MAX = 100;

interface StoredHistory {
  owner: string;
  messages: ChatMessage[];
  showHuman: boolean;
  lastModel: string | null;
}

function ownerOf(boot: Bootstrap): string {
  const s = boot.state;
  return s.accountUserId != null
    ? `uid:${s.accountUserId}`
    : s.accountEmail
      ? `mail:${s.accountEmail}`
      : "anon";
}

function loadHistory(owner: string): StoredHistory | null {
  try {
    const raw = localStorage.getItem(HISTORY_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as StoredHistory;
    if (parsed.owner !== owner || !Array.isArray(parsed.messages)) return null;
    const messages = parsed.messages.filter(
      (m) =>
        m &&
        (m.role === "user" || m.role === "assistant") &&
        typeof m.content === "string",
    );
    if (messages.length === 0) return null;
    return {
      owner,
      messages: messages.slice(-HISTORY_MAX),
      showHuman: !!parsed.showHuman,
      lastModel: typeof parsed.lastModel === "string" ? parsed.lastModel : null,
    };
  } catch {
    return null;
  }
}

export function Support({ boot, notify, onNavigate, onSwitchZone }: Props) {
  const zone = zoneOf(boot);
  const connected = isConnected(boot);
  const owner = ownerOf(boot);
  const initialOwnerRef = useRef(owner);
  const [messages, setMessages] = useState<ChatMessage[]>(
    () => loadHistory(owner)?.messages ?? [WELCOME],
  );
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [showHuman, setShowHuman] = useState<boolean>(
    () => loadHistory(owner)?.showHuman ?? false,
  );
  const [lastModel, setLastModel] = useState<string | null>(
    () => loadHistory(owner)?.lastModel ?? null,
  );
  const [switching, setSwitching] = useState(false);
  const msgsRef = useRef<HTMLDivElement | null>(null);

  const quick =
    boot.remoteConfig.supportQuickQuestions.length > 0
      ? boot.remoteConfig.supportQuickQuestions
      : DEFAULT_QUICK;

  useEffect(() => {
    msgsRef.current?.scrollTo({ top: msgsRef.current.scrollHeight, behavior: "smooth" });
  }, [messages, busy]);

  useEffect(() => {
    if (owner !== initialOwnerRef.current) return;
    try {
      const payload: StoredHistory = {
        owner,
        messages: messages.slice(-HISTORY_MAX),
        showHuman,
        lastModel,
      };
      localStorage.setItem(HISTORY_KEY, JSON.stringify(payload));
    } catch {
      // 存储不可用时静默降级为仅本次会话保留
    }
  }, [owner, messages, showHuman, lastModel]);

  function clearHistory() {
    setMessages([WELCOME]);
    setShowHuman(false);
    setLastModel(null);
    setError(null);
    try {
      localStorage.removeItem(HISTORY_KEY);
    } catch {
      // 忽略
    }
    notify("已清空智能客服对话历史");
  }

  if (zone === "custom") {
    return (
      <div className="glass panel pad">
        <div className="guide-prompt-head">
          <div>
            <h3>「我的接口」模式不使用极衡官方智能客服</h3>
            <p>
              当前生效区域是「我的接口（自定义）」，自定义接口的配置、密钥与官方客服体系完全分开。智能客服只回答极衡官方接入、分组、计费与报错问题。
            </p>
          </div>
        </div>
        <div className="btn-row" style={{ marginTop: 16 }}>
          <button
            className="btn btn-primary"
            disabled={switching}
            onClick={async () => {
              setSwitching(true);
              try {
                await onSwitchZone("official");
              } catch (e) {
                notify(e instanceof ApiError ? e.message : "切换失败", "err");
              } finally {
                setSwitching(false);
              }
            }}
          >
            {switching ? "切换中..." : "切换到极衡官方"}
          </button>
          <button onClick={() => onNavigate("my_apis")}>管理我的接口</button>
          <button onClick={() => onNavigate("overview")}>返回总览</button>
        </div>
      </div>
    );
  }

  if (!connected) {
    return (
      <GuidePrompt
        title="尚未接入极衡官方"
        desc="智能客服会用你自己的极衡官方密钥调用本站接口，接入后才能使用。"
        actionLabel="去接入引导"
        onAction={() => onNavigate("overview")}
      />
    );
  }

  function goHuman() {
    setShowHuman(true);
    setMessages((m) => [
      ...m,
      {
        role: "assistant",
        content:
          "这个问题需要人工客服处理。请点击下方「打开人工客服（工单中心）」提交工单，或直接在控制台 /tickets 留言，站长看到后会回复你。",
      },
    ]);
  }

  async function send(text: string) {
    const question = text.trim();
    if (!question || busy) return;
    setError(null);
    if (/转人工|人工客服/.test(question)) {
      setInput("");
      setMessages((m) => [...m, { role: "user", content: question }]);
      goHuman();
      return;
    }
    const next: ChatMessage[] = [...messages, { role: "user", content: question }];
    setMessages(next);
    setInput("");
    setBusy(true);
    try {
      const reply = await api.chatSupport(next);
      setLastModel(reply.model);
      setMessages((m) => [...m, { role: "assistant", content: reply.content }]);
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "客服暂时不可用，请稍后再试";
      setError(msg);
      notify(msg, "err");
      setMessages((m) => [
        ...m,
        {
          role: "assistant",
          content: `抱歉，暂时没能回答这个问题（${msg}）。你可以点击「转人工客服」提交工单，由人工客服处理。`,
        },
      ]);
      setShowHuman(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="glass chatbox">
      <div className="chathead">
        <img src="/mascot-black.png" alt="极衡吉祥物" className="mascot m-black" />
        <img src="/mascot-white.png" alt="极衡吉祥物" className="mascot m-white" />
        <div className="chathead-main">
          <b>极衡智能客服</b>
          <span>
            接入、充值、报错问题都能问 · 自动选用当前分组内的低价客服模型
            {lastModel ? `（本次：${lastModel}）` : "（不使用你当前的高倍率模型）"}
          </span>
        </div>
        {messages.length > 1 && (
          <button className="btn btn-sm" onClick={clearHistory} disabled={busy}>
            清空对话
          </button>
        )}
      </div>

      <div className="msgs" ref={msgsRef}>
        {messages.map((m, i) => (
          <div key={i} className={`msg ${m.role === "user" ? "me" : "bot"}`}>
            {m.content}
          </div>
        ))}
        {busy && <div className="msg bot">正在思考...</div>}
      </div>

      {showHuman && (
        <div style={{ padding: "0 20px 12px" }}>
          <div className="btn-row">
            <button
              className="btn btn-primary"
              onClick={() => void openExternal(`${boot.consoleUrl}/tickets`)}
            >
              打开人工客服（工单中心）
            </button>
            <button onClick={() => void openExternal(boot.consoleUrl)}>打开控制台</button>
          </div>
        </div>
      )}

      {error && (
        <div style={{ padding: "0 20px 12px" }}>
          <Notice kind="error">{error}</Notice>
        </div>
      )}

      <div className="quick">
        {quick.map((q) => (
          <button key={q} className="btn btn-sm" onClick={() => void send(q)} disabled={busy}>
            {q}
          </button>
        ))}
      </div>

      <div className="chatinput">
        <input
          placeholder="输入你的问题"
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") void send(input);
          }}
        />
        <button className="btn btn-primary" onClick={() => void send(input)} disabled={busy || !input.trim()}>
          发送
        </button>
      </div>
    </div>
  );
}
