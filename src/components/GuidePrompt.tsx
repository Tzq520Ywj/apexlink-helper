import type { ReactNode } from "react";

interface Props {
  title: string;
  desc?: string;
  steps?: string[];
  actionLabel?: string;
  onAction?: () => void;
  secondaryLabel?: string;
  onSecondary?: () => void;
  icon?: ReactNode;
}

export function GuidePrompt({
  title,
  desc,
  steps,
  actionLabel,
  onAction,
  secondaryLabel,
  onSecondary,
  icon,
}: Props) {
  return (
    <div className="glass panel guide-prompt">
      <div className="guide-prompt-head">
        {icon ? <div className="guide-prompt-icon">{icon}</div> : null}
        <div>
          <h3>{title}</h3>
          {desc ? <p>{desc}</p> : null}
        </div>
      </div>
      {steps && steps.length > 0 ? (
        <ol className="guide-steps">
          {steps.map((s, i) => (
            <li key={i}>{s}</li>
          ))}
        </ol>
      ) : null}
      {actionLabel || secondaryLabel ? (
        <div className="btn-row" style={{ marginTop: 16 }}>
          {actionLabel && onAction ? (
            <button className="btn btn-primary" onClick={onAction}>
              {actionLabel}
            </button>
          ) : null}
          {secondaryLabel && onSecondary ? (
            <button className="btn btn-ghost" onClick={onSecondary}>
              {secondaryLabel}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
