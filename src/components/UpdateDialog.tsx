import { AlertTriangle, Download, RefreshCw } from "lucide-react";
import type { UpdateCheck } from "../lib/updater";
import { formatBytes, type UpdateStage } from "../lib/updater";
import { Notice } from "./Notice";

interface Props {
  info: UpdateCheck;
  busy: boolean;
  progress: number;
  stage: UpdateStage | null;
  error: string | null;
  force: boolean;
  onInstall: () => void;
  onLater: () => void;
  onSkip: () => void;
  onRetryCheck: () => void;
}

const STAGE_TEXT: Record<UpdateStage, string> = {
  downloading: "正在下载更新包...",
  verifying: "正在校验签名...",
  installing: "正在安装更新...",
  restarting: "正在自动重启...",
};

export function UpdateDialog({
  info,
  busy,
  progress,
  stage,
  error,
  force,
  onInstall,
  onLater,
  onSkip,
  onRetryCheck,
}: Props) {
  return (
    <div className="modal-mask" onClick={busy || force ? undefined : onLater}>
      <div className="modal upd-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-title">发现新版本 v{info.version}</div>
        <div className="modal-body">
          <div className="upd-grid">
            <div className="kv">
              <span className="k">新版本</span>
              <span className="v mono">v{info.version}</span>
            </div>
            <div className="kv">
              <span className="k">当前版本</span>
              <span className="v mono">v{info.currentVersion ?? "—"}</span>
            </div>
            <div className="kv">
              <span className="k">安装包大小</span>
              <span className="v">{formatBytes(info.size)}</span>
            </div>
            {info.date ? (
              <div className="kv">
                <span className="k">发布时间</span>
                <span className="v">{info.date}</span>
              </div>
            ) : null}
          </div>

          {info.notes ? (
            <div className="upd-notes">
              <div className="upd-notes-label">更新日志</div>
              <div className="upd-notes-body">{info.notes}</div>
            </div>
          ) : null}

          {busy && (
            <div className="upd-progress-wrap">
              <div className="upd-progress-bar">
                <div
                  className="upd-progress-fill"
                  style={{ width: `${Math.max(4, Math.min(100, progress))}%` }}
                />
              </div>
              <div className="small muted upd-stage-text">
                {stage ? STAGE_TEXT[stage] : "准备中..."} {progress}%
                {stage === "verifying" ? " · 签名校验通过后才会安装" : ""}
              </div>
            </div>
          )}

          {force && !busy && (
            <Notice kind="warn">
              这是强制更新版本：当前版本低于站点要求的最低可用版本，必须更新后才能继续使用。
            </Notice>
          )}

          {error ? (
            <div className="upd-error">
              <Notice kind="error" detail={error}>
                <span className="flex" style={{ gap: 6 }}>
                  <AlertTriangle size={14} />
                  更新失败，点击「重试」重新检查并安装。
                </span>
                <button
                  className="btn btn-sm"
                  style={{ marginLeft: 8 }}
                  onClick={onRetryCheck}
                  disabled={busy}
                >
                  <RefreshCw size={13} />
                  重试
                </button>
              </Notice>
            </div>
          ) : null}

          <div className="small muted upd-security">
            <Download size={12} style={{ verticalAlign: "-2px", marginRight: 4 }} />
            更新包经 HTTPS 下载并由 minisign 签名校验，校验失败会自动丢弃，不会安装。
          </div>
        </div>

        <div className="modal-actions upd-actions">
          {!force && (
            <button className="btn btn-ghost" onClick={onSkip} disabled={busy}>
              跳过此版本
            </button>
          )}
          {!force && (
            <button className="btn" onClick={onLater} disabled={busy}>
              稍后提醒
            </button>
          )}
          <button className="btn btn-primary" onClick={onInstall} disabled={busy}>
            {busy ? (stage ? STAGE_TEXT[stage] : `更新中 ${progress}%`) : "立即更新并重启"}
          </button>
        </div>
      </div>
    </div>
  );
}
