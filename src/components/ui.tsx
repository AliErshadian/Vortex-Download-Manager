import type { ReactNode } from "react";
import { LoaderCircle, TriangleAlert, type LucideIcon } from "lucide-react";
import type { DownloadStatus } from "@/types";

export function Panel({
  title,
  subtitle,
  action,
  children,
  className = "",
}: {
  title?: string;
  subtitle?: string;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`panel flex flex-col p-5 ${className}`}>
      {title && (
        <header className="mb-4 flex items-start justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold tracking-tight">{title}</h2>
            {subtitle && <p className="mt-0.5 text-xs text-muted">{subtitle}</p>}
          </div>
          {action}
        </header>
      )}
      {children}
    </section>
  );
}

export function EmptyState({
  icon: Icon,
  title,
  description,
  action,
  compact = false,
}: {
  icon: LucideIcon;
  title: string;
  description: string;
  action?: ReactNode;
  compact?: boolean;
}) {
  return (
    <div className={`flex flex-1 flex-col items-center justify-center text-center ${compact ? "py-8" : "py-16"}`}>
      <div className="mb-4 flex size-12 items-center justify-center rounded-2xl border border-line bg-raised text-muted">
        <Icon className="size-5" strokeWidth={1.75} />
      </div>
      <p className="text-sm font-medium">{title}</p>
      <p className="mt-1 max-w-sm text-xs leading-relaxed text-muted">{description}</p>
      {action && <div className="mt-5">{action}</div>}
    </div>
  );
}

export function Loading() {
  return (
    <div className="flex flex-1 items-center justify-center py-16 text-muted" role="status">
      <LoaderCircle className="size-5 animate-spin" />
    </div>
  );
}

export function ErrorBanner({ message, onRetry }: { message: string; onRetry?: () => void }) {
  return (
    <div role="alert" className="flex items-center gap-3 rounded-xl border border-danger/25 bg-danger/10 px-4 py-3 text-[13px] text-danger">
      <TriangleAlert className="size-4 shrink-0" />
      <span className="flex-1">{message}</span>
      {onRetry && (
        <button className="font-medium underline-offset-2 hover:underline" onClick={onRetry}>
          Retry
        </button>
      )}
    </div>
  );
}

const STATUS: Record<DownloadStatus, { label: string; tone: string }> = {
  queued: { label: "Queued", tone: "text-muted bg-white/5" },
  connecting: { label: "Connecting", tone: "text-accent-2 bg-accent-2/10" },
  downloading: { label: "Downloading", tone: "text-accent bg-accent/10" },
  paused: { label: "Paused", tone: "text-warning bg-warning/10" },
  completed: { label: "Completed", tone: "text-success bg-success/10" },
  failed: { label: "Failed", tone: "text-danger bg-danger/10" },
  cancelled: { label: "Cancelled", tone: "text-faint bg-white/5" },
};

export function StatusBadge({ status }: { status: DownloadStatus }) {
  const s = STATUS[status];
  return <span className={`rounded-md px-2 py-0.5 text-[11px] font-medium ${s.tone}`}>{s.label}</span>;
}

export function ProgressBar({ value, status }: { value: number | null; status: DownloadStatus }) {
  const pct = Math.round((value ?? 0) * 100);
  const fill =
    status === "completed"
      ? "bg-success"
      : status === "failed"
        ? "bg-danger"
        : status === "paused"
          ? "bg-warning"
          : "bg-gradient-to-r from-accent to-accent-2";
  return (
    <div
      className="h-1.5 overflow-hidden rounded-full bg-white/5"
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value == null ? undefined : pct}
    >
      <div className={`h-full rounded-full transition-[width] duration-500 ${fill}`} style={{ width: `${pct}%` }} />
    </div>
  );
}

export function Toggle({ label, hint, checked, onChange }: { label: string; hint: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="flex cursor-pointer items-center justify-between gap-4">
      <span>
        <span className="block text-[13px]">{label}</span>
        <span className="block text-xs text-faint">{hint}</span>
      </span>
      <input type="checkbox" role="switch" className="size-4 shrink-0 accent-accent" checked={checked} onChange={(e) => onChange(e.target.checked)} />
    </label>
  );
}
