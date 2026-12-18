import { useEffect, useRef, useState } from "react";
import { api, ApiError } from "../lib/api";
import type { SkillView } from "../lib/types";
import {
  safeSkillFileName,
  skillNameFromContent,
  skillSlugFromName,
  validateSkillName,
} from "../lib/skillSlug";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { Notice } from "../components/Notice";

interface Props {
  notify: (msg: string, kind?: "ok" | "err") => void;
}

type AddTab = "paste" | "file" | "link";

export function Skills({ notify }: Props) {
  const [skills, setSkills] = useState<SkillView[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [pendingUninstall, setPendingUninstall] = useState<SkillView | null>(null);

  const [showForm, setShowForm] = useState(false);
  const [tab, setTab] = useState<AddTab>("paste");
  const [name, setName] = useState("");
  const [content, setContent] = useState("");
  const [url, setUrl] = useState("");
  const [fileName, setFileName] = useState("");
  const [fileData, setFileData] = useState<number[] | null>(null);
  const [targetClaude, setTargetClaude] = useState(true);
  const [targetCodex, setTargetCodex] = useState(true);
  const [saving, setSaving] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  async function load() {
    setLoading(true);
    setError(null);
    try {
      setSkills(await api.listSkills());
    } catch (e) {
      setError(e instanceof ApiError ? e.message : "读取技能列表失败");
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  async function act(slug: string, fn: () => Promise<SkillView[]>, okMsg: string) {
    setBusy(slug);
    setError(null);
    try {
      const list = await fn();
      setSkills(list);
      notify(okMsg);
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "操作失败";
      setError(msg);
      notify(msg, "err");
    } finally {
      setBusy(null);
    }
  }

  function resetForm() {
    setName("");
    setContent("");
    setUrl("");
    setFileName("");
    setFileData(null);
    setFormError(null);
    setTab("paste");
    setTargetClaude(true);
    setTargetCodex(true);
  }

  async function readFile(file: File) {
    if (file.size > 2 * 1024 * 1024) {
      setFormError("文件过大（超过 2MB）。");
      return;
    }
    setFileName(file.name);
    const buf = await file.arrayBuffer();
    setFileData(Array.from(new Uint8Array(buf)));
    setFormError(null);
  }

  async function saveSkill() {
    setFormError(null);
    const targets: string[] = [];
    if (targetClaude) targets.push("claude");
    if (targetCodex) targets.push("codex");
    if (targets.length === 0) {
      setFormError("请至少选择一个安装目标（Claude Code 或 Codex）。");
      return;
    }
    if (tab === "paste" && !content.trim()) {
      setFormError("请粘贴 SKILL.md 内容。");
      return;
    }
    if (tab === "paste") {
      const err = validateSkillName(name) ?? validateSkillName(effectiveName);
      if (err) {
        setFormError(err);
        return;
      }
      if (!effectiveName) {
        setFormError("请填写技能名称，或在 SKILL.md 的 frontmatter 里写 name。");
        return;
      }
      if (slugTaken) {
        setFormError(`目录名「${slugPreview}」已被已有技能占用，请换一个名称。`);
        return;
      }
    }
    if (tab === "file" && (!fileData || fileData.length === 0)) {
      setFormError("请先选择 SKILL.md 文件或技能压缩包。");
      return;
    }
    if (tab === "link" && !url.trim()) {
      setFormError("请填写 GitHub / Gitee 链接。");
      return;
    }
    setSaving(true);
    try {
      let list: SkillView[];
      if (tab === "paste") {
        list = await api.addSkillCustom(effectiveName, slugPreview, content, targets);
      } else if (tab === "file") {
        list = await api.addSkillFile(safeSkillFileName(fileName), fileData as number[], targets);
      } else {
        list = await api.addSkillUrl(url.trim(), targets);
      }
      setSkills(list);
      setShowForm(false);
      resetForm();
      notify("技能已添加并启用");
    } catch (e) {
      const msg = e instanceof ApiError ? e.message : "添加技能失败";
      setFormError(msg);
    } finally {
      setSaving(false);
    }
  }

  // 显示名可中文；落盘目录名用安全 slug，单独传给后端，不把中文名直接当目录名
  const effectiveName = name.trim() || skillNameFromContent(content) || "";
  const slugPreview = effectiveName ? skillSlugFromName(effectiveName) : "";
  const nameError = validateSkillName(name);
  const slugTaken =
    !!slugPreview && skills.some((sk) => sk.slug === slugPreview);

  const filtered = skills.filter((sk) => {
    const q = search.trim().toLowerCase();
    if (!q) return true;
    return (
      sk.name.toLowerCase().includes(q) ||
      sk.slug.toLowerCase().includes(q) ||
      sk.description.toLowerCase().includes(q)
    );
  });

  return (
    <div>
      <div className="toolbar">
        <input
          className="search"
          placeholder="搜索技能"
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
          ＋ 添加技能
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
          <div className="empty">没有找到技能</div>
        ) : (
          filtered.map((sk) => (
            <div className="row" key={sk.slug}>
              <b>
                {sk.name}
                {sk.custom && (
                  <span className="small muted" style={{ fontWeight: 400, marginLeft: 6 }}>
                    自定义
                  </span>
                )}
              </b>
              <span>{sk.description || sk.slug}</span>
              <em className={sk.enabled ? "ok" : ""}>
                {!sk.installed ? "未安装" : sk.enabled ? "已启用" : "已停用"}
              </em>
              <div className="row-actions">
                {!sk.installed ? (
                  <button
                    className="btn btn-primary"
                    disabled={busy === sk.slug}
                    onClick={() =>
                      void act(sk.slug, () => api.installSkill(sk.slug), `已安装技能「${sk.name}」`)
                    }
                  >
                    安装
                  </button>
                ) : (
                  <>
                    <button
                      className="btn"
                      disabled={busy === sk.slug}
                      onClick={() =>
                        void act(
                          sk.slug,
                          () => api.setSkillEnabled(sk.slug, !sk.enabled),
                          sk.enabled ? `已停用技能「${sk.name}」` : `已启用技能「${sk.name}」`,
                        )
                      }
                    >
                      {sk.enabled ? "停用" : "启用"}
                    </button>
                    <button
                      className="btn btn-danger"
                      disabled={busy === sk.slug}
                      onClick={() => setPendingUninstall(sk)}
                    >
                      卸载
                    </button>
                  </>
                )}
              </div>
            </div>
          ))
        )}
      </div>

      {showForm && (
        <div className="glass form">
          <h3>添加技能</h3>
          <div className="tabs">
            <button className={`tab ${tab === "paste" ? "active" : ""}`} onClick={() => setTab("paste")}>
              粘贴内容
            </button>
            <button className={`tab ${tab === "file" ? "active" : ""}`} onClick={() => setTab("file")}>
              从文件导入
            </button>
            <button className={`tab ${tab === "link" ? "active" : ""}`} onClick={() => setTab("link")}>
              从链接导入
            </button>
          </div>

          {tab === "paste" && (
            <div>
              <label>
                技能名称
                <input
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="例如：代码审查（留空则用 SKILL.md 里的 name）"
                  aria-invalid={!!nameError}
                />
                {nameError ? (
                  <span className="field-error">{nameError}</span>
                ) : slugPreview ? (
                  <span className="field-hint">
                    显示名保留「{effectiveName}」，落盘目录名将使用安全名称「{slugPreview}」
                    {slugTaken ? "（已被已有技能占用，请换一个名称）" : ""}
                  </span>
                ) : (
                  <span className="field-hint">
                    名称可以是中文；落盘目录名会自动转成安全的英文/数字名称，不会用中文名直接建目录。
                  </span>
                )}
              </label>
              <label>
                技能内容
                <textarea
                  rows={6}
                  value={content}
                  onChange={(e) => setContent(e.target.value)}
                  placeholder="粘贴 SKILL.md 内容（支持 YAML frontmatter 的 name / description）"
                />
              </label>
            </div>
          )}

          {tab === "file" && (
            <div>
              <div
                className="drop"
                onClick={() => fileInputRef.current?.click()}
                onDragOver={(e) => e.preventDefault()}
                onDrop={(e) => {
                  e.preventDefault();
                  const f = e.dataTransfer.files?.[0];
                  if (f) void readFile(f);
                }}
              >
                把 SKILL.md 或技能压缩包拖到这里
                <br />
                {fileName ? (
                  <span className="ok">
                    已选择：{fileName}（{fileData?.length ?? 0} 字节）
                  </span>
                ) : (
                  <button
                    className="btn btn-sm"
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      fileInputRef.current?.click();
                    }}
                  >
                    选择文件
                  </button>
                )}
                <input
                  ref={fileInputRef}
                  type="file"
                  accept=".md,.txt,.zip"
                  style={{ display: "none" }}
                  onChange={(e) => {
                    const f = e.target.files?.[0];
                    if (f) void readFile(f);
                  }}
                />
              </div>
            </div>
          )}

          {tab === "link" && (
            <div>
              <label>
                链接
                <input
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                  placeholder="粘贴 GitHub / Gitee 仓库或 SKILL.md 文件链接"
                />
              </label>
            </div>
          )}

          <label>
            安装到
            <span className="checks">
              <label>
                <input
                  type="checkbox"
                  checked={targetClaude}
                  onChange={(e) => setTargetClaude(e.target.checked)}
                />
                Claude Code（~/.claude/skills）
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={targetCodex}
                  onChange={(e) => setTargetCodex(e.target.checked)}
                />
                Codex（~/.codex/skills）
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
            <button className="btn btn-primary" onClick={() => void saveSkill()} disabled={saving}>
              {saving ? "正在写入..." : "添加并启用"}
            </button>
          </div>
        </div>
      )}

      <div style={{ marginTop: 14 }}>
        <Notice>
          预置技能与自定义技能都会真实写入对应技能目录（~/.claude/skills/&lt;目录名&gt;/SKILL.md 或 ~/.codex/skills/&lt;目录名&gt;/SKILL.md），目录名使用安全 slug（中文显示名不会直接当目录名），重启对应工具后生效。停用会把技能移到本软件数据目录，卸载会删除技能文件。
        </Notice>
      </div>

      <ConfirmDialog
        open={!!pendingUninstall}
        title={`卸载技能「${pendingUninstall?.name ?? ""}」？`}
        confirmLabel="确认卸载"
        danger
        busy={busy === pendingUninstall?.slug}
        onCancel={() => setPendingUninstall(null)}
        onConfirm={() => {
          if (!pendingUninstall) return;
          const sk = pendingUninstall;
          void act(sk.slug, () => api.uninstallSkill(sk.slug), `已卸载技能「${sk.name}」`).then(() =>
            setPendingUninstall(null),
          );
        }}
      >
        <div>
          将从对应技能目录删除技能「{pendingUninstall?.slug}」。如果只是暂时不用，建议选择「停用」。此操作只影响本软件管理的技能。
        </div>
      </ConfirmDialog>
    </div>
  );
}
