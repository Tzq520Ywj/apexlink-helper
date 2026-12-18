import { useEffect, useState } from "react";
import { api, ApiError } from "../lib/api";
import type { BackupManifest, Bootstrap, RestoreResult } from "../lib/types";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";

interface Props {
  boot: Bootstrap;
  notify: (msg: string, kind?: "ok" | "err") => void;
  onRefresh: () => Promise<Bootstrap>;
}

const REASON_LABEL: Record<string, string> = {
  "apply-configs": "配置前自动备份",
  "restore-safety": "还原前安全备份",
  "mcp-config": "MCP 配置备份",
};

export function Backups({ notify, onRefresh }: Props) {
  const [backups, setBackups] = useState<BackupManifest[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<BackupManifest | null>(null);
  const [removeCreated, setRemoveCreated] = useState(true);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<RestoreResult | null>(null);

  async function load() {
    setLoading(true);
    setError(null);
    try {
      setBackups(await api.listBackups());
    } catch (e) {
      setError(e instanceof ApiError ? e.message : "读取备份列表失败");
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  async function doRestore(b: BackupManifest) {
    setBusy(true);
    setError(null);
    try {
      const r = await api.restoreBackup(b.id, removeCreated);
      setResult(r);
      setPending(null);
      await load();
      await onRefresh();
      notify("已还原所选备份（还原前的文件也已自动备份）");
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "还原失败";
      setError(msg);
      notify(msg, "err");
    } finally {
      setBusy(false);
    }
  }

  const missingCount = pending?.files.filter((f) => !f.existed).length ?? 0;

  return (
    <div>
      <p className="desc">
        每次修改配置前都会把原文件加密备份到本软件数据目录，可随时查看与一键还原。
      </p>
      <div className="toolbar">
        <span className="grow small muted" style={{ alignSelf: "center" }}>
          备份文件已本地加密存储，仅保存在本机
        </span>
        <button onClick={() => void api.openFolder()}>打开备份目录</button>
      </div>

      {error && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="error">{error}</Notice>
        </div>
      )}
      {result && (
        <div style={{ marginBottom: 14 }}>
          <Notice kind="ok">
            已从备份 {result.restoredFrom} 还原；还原前的当前文件已另存为备份 {result.safetyBackupId}。
          </Notice>
        </div>
      )}

      <div className="glass panel">
        {loading ? (
          <div className="empty">加载中...</div>
        ) : backups.length === 0 ? (
          <div className="empty">还没有备份。执行「一键配置」或修改 MCP 配置时会自动创建。</div>
        ) : (
          backups.map((b) => (
            <div className="row" key={b.id}>
              <b className="num">{b.createdAt}</b>
              <span>
                {REASON_LABEL[b.reason] ?? b.reason} · {b.files.length} 个文件 ·{" "}
                {b.files.map((f) => f.originalPath.split(/[\\/]/).pop()).join("、")}
              </span>
              <em className="mono small">{b.id}</em>
              <div className="row-actions">
                <button className="btn btn-sm" onClick={() => void api.openBackupFolder(b.id)}>
                  目录
                </button>
                <button
                  className="btn btn-sm"
                  onClick={() => {
                    setResult(null);
                    setRemoveCreated(true);
                    setPending(b);
                  }}
                >
                  还原
                </button>
              </div>
            </div>
          ))
        )}
      </div>

      <div style={{ marginTop: 14 }}>
        <Notice>
          备份文件内容与当时的配置文件一致（可能包含密钥），已使用本机密钥加密，仅存放在本机，不会上传。
        </Notice>
      </div>

      <ConfirmDialog
        open={!!pending}
        title={`还原备份 ${pending?.id ?? ""}？`}
        confirmLabel="确认还原"
        busy={busy}
        onCancel={() => setPending(null)}
        onConfirm={() => pending && void doRestore(pending)}
      >
        <div>
          将用该备份覆盖以下文件，并把当前文件先另存一份安全备份（{pending?.id} 对应的{" "}
          {pending?.files.length ?? 0} 个文件）：
          <div style={{ marginTop: 8 }}>
            {pending?.files.map((f) => (
              <div key={f.originalPath} className="mono small" style={{ wordBreak: "break-all" }}>
                {f.originalPath}（{f.existed ? "恢复备份内容" : "原本不存在"}）
              </div>
            ))}
          </div>
        </div>
        {missingCount > 0 && (
          <label className="checkbox" style={{ marginTop: 12, display: "flex" }}>
            <input
              type="checkbox"
              checked={removeCreated}
              onChange={(e) => setRemoveCreated(e.target.checked)}
            />
            <span>同时删除原本不存在、后来由本软件创建的文件（共 {missingCount} 个）</span>
          </label>
        )}
      </ConfirmDialog>
    </div>
  );
}
