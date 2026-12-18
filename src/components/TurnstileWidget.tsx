import { useEffect, useRef, useState } from "react";
import { RotateCw } from "lucide-react";

declare global {
  interface Window {
    turnstile?: {
      render: (container: HTMLElement, options: Record<string, unknown>) => string;
      reset: (widgetId?: string) => void;
      remove: (widgetId?: string) => void;
    };
  }
}

const SCRIPT_SRC = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
let scriptPromise: Promise<void> | null = null;

function loadTurnstileScript(): Promise<void> {
  if (typeof window === "undefined") return Promise.reject(new Error("no window"));
  if (window.turnstile) return Promise.resolve();
  if (scriptPromise) return scriptPromise;

  scriptPromise = new Promise<void>((resolve, reject) => {
    const fail = () => {
      scriptPromise = null;
      document.querySelector<HTMLScriptElement>("script[data-apexlink-turnstile]")?.remove();
      reject(new Error("turnstile script load failed"));
    };

    const existing = document.querySelector<HTMLScriptElement>("script[data-apexlink-turnstile]");
    if (existing) {
      if (existing.dataset.loaded === "1") {
        resolve();
        return;
      }
      existing.addEventListener(
        "load",
        () => {
          existing.dataset.loaded = "1";
          resolve();
        },
        { once: true },
      );
      existing.addEventListener("error", fail, { once: true });
      return;
    }

    const script = document.createElement("script");
    script.src = SCRIPT_SRC;
    script.async = true;
    script.defer = true;
    script.dataset.apexlinkTurnstile = "1";
    script.addEventListener(
      "load",
      () => {
        script.dataset.loaded = "1";
        resolve();
      },
      { once: true },
    );
    script.addEventListener("error", fail, { once: true });
    document.head.appendChild(script);
  });
  return scriptPromise;
}

type Status = "loading" | "checking" | "ok" | "expired" | "error";

interface Props {
  /** 由站点公开设置接口下发的 Turnstile site key */
  siteKey: string;
  /** 验证成功拿到 token，或过期/失败时传 null */
  onToken: (token: string | null) => void;
  /** 每次变化都会销毁重建组件（用于登录失败/过期后重新验证） */
  resetSignal?: number;
}

export function TurnstileWidget({ siteKey, onToken, resetSignal = 0 }: Props) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const onTokenRef = useRef(onToken);
  onTokenRef.current = onToken;
  const [status, setStatus] = useState<Status>("loading");
  const [errorCode, setErrorCode] = useState<string>("");
  const [attempt, setAttempt] = useState(0);

  const lastResetRef = useRef(resetSignal);
  useEffect(() => {
    if (lastResetRef.current !== resetSignal) {
      lastResetRef.current = resetSignal;
      setAttempt((n) => n + 1);
    }
  }, [resetSignal]);

  useEffect(() => {
    let cancelled = false;
    let widgetId: string | null = null;
    setStatus("loading");
    setErrorCode("");
    onTokenRef.current(null);

    loadTurnstileScript()
      .then(() => {
        if (cancelled) return;
        if (!window.turnstile || !containerRef.current) {
          setStatus("error");
          setErrorCode("script");
          return;
        }
        widgetId = window.turnstile.render(containerRef.current, {
          sitekey: siteKey,
          theme: "auto",
          language: "zh-cn",
          appearance: "always",
          callback: (token: string) => {
            if (cancelled) return;
            setStatus("ok");
            onTokenRef.current(token);
          },
          "expired-callback": () => {
            if (cancelled) return;
            setStatus("expired");
            onTokenRef.current(null);
          },
          "timeout-callback": () => {
            if (cancelled) return;
            setStatus("expired");
            onTokenRef.current(null);
          },
          "error-callback": (code: unknown) => {
            if (cancelled) return;
            setStatus("error");
            setErrorCode(code === undefined || code === null ? "" : String(code));
            onTokenRef.current(null);
          },
        });
        setStatus("checking");
      })
      .catch(() => {
        if (cancelled) return;
        setStatus("error");
        setErrorCode("script");
        onTokenRef.current(null);
      });

    return () => {
      cancelled = true;
      if (widgetId && window.turnstile) {
        try {
          window.turnstile.remove(widgetId);
        } catch {
          // ignore cleanup errors
        }
      }
    };
  }, [siteKey, attempt]);

  function retry() {
    setAttempt((n) => n + 1);
  }

  return (
    <div className="turnstile-box">
      <div ref={containerRef} className="turnstile-slot" />
      {status === "checking" && (
        <div className="small muted turnstile-hint">完成人机验证后即可登录。</div>
      )}
      {status === "ok" && <div className="small muted turnstile-hint">人机验证通过。</div>}
      {status === "expired" && (
        <div className="turnstile-status warn">
          <span>人机验证已过期，请重新验证后再登录。</span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={retry}>
            <RotateCw size={13} />
            重新验证
          </button>
        </div>
      )}
      {status === "error" && (
        <div className="turnstile-status err">
          <span>
            人机验证加载失败
            {errorCode && errorCode !== "script" ? `（错误码 ${errorCode}）` : ""}
            ，请检查网络后重试。
          </span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={retry}>
            <RotateCw size={13} />
            重试
          </button>
        </div>
      )}
    </div>
  );
}
