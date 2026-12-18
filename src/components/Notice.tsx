import { AlertCircle, CheckCircle2, Info } from "lucide-react";
import type { ReactNode } from "react";

interface Props {
  kind?: "info" | "ok" | "error" | "warn";
  children: ReactNode;
  detail?: string;
}

export function Notice({ kind = "info", children, detail }: Props) {
  const Icon = kind === "error" ? AlertCircle : kind === "ok" ? CheckCircle2 : Info;
  return (
    <div className={`notice ${kind === "info" ? "" : kind}`}>
      <Icon />
      <div>
        <div>{children}</div>
        {detail ? <div className="notice-detail">{detail}</div> : null}
      </div>
    </div>
  );
}
