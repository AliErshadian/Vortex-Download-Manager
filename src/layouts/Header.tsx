import { ArrowDownToLine, Plus } from "lucide-react";
import { formatSpeed } from "@/services/format";
import { useAppStore } from "@/store/appStore";
import { NAV_ITEMS } from "./navigation";

export function SpeedIndicator() {
  const speed = useAppStore((s) => s.currentSpeed);
  const connections = useAppStore((s) => s.activeConnections);
  const live = speed > 0;
  return (
    <div
      className="flex h-9 items-center gap-2.5 rounded-lg border border-line bg-surface px-3"
      title={`${connections} active connections`}
      aria-label={`Current download speed ${formatSpeed(speed)}`}
    >
      <span className="relative flex size-2">
        {live && <span className="absolute inline-flex size-full animate-ping rounded-full bg-success opacity-60" />}
        <span className={`relative inline-flex size-2 rounded-full ${live ? "bg-success" : "bg-faint"}`} />
      </span>
      <ArrowDownToLine className="size-3.5 text-muted" />
      <span className="tabular min-w-[64px] text-[13px] font-medium">{formatSpeed(speed)}</span>
    </div>
  );
}

export function Header({ onAdd }: { onAdd: () => void }) {
  const page = useAppStore((s) => s.page);
  const item = NAV_ITEMS.find((i) => i.id === page)!;
  return (
    <header className="flex h-16 shrink-0 items-center justify-between gap-4 border-b border-line bg-canvas/80 px-6 backdrop-blur">
      <div className="min-w-0">
        <h1 className="truncate text-[15px] font-semibold tracking-tight">{item.label}</h1>
        <p className="truncate text-xs text-muted">{item.description}</p>
      </div>
      <div className="flex items-center gap-2.5">
        <SpeedIndicator />
        <button className="btn-primary" onClick={onAdd} title="New download (Ctrl+N)">
          <Plus className="size-4" />
          New download
        </button>
      </div>
    </header>
  );
}
