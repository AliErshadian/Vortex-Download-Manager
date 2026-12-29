import { useState } from "react";
import { History, Search, Trash2 } from "lucide-react";
import { EmptyState, ErrorBanner, Loading, Panel } from "@/components/ui";
import { useQuery } from "@/hooks/useQuery";
import { api, errorMessage } from "@/services/api";
import { formatBytes, formatDateTime } from "@/services/format";
import { useAppStore } from "@/store/appStore";

const TONE: Record<string, string> = {
  completed: "text-success bg-success/10",
  failed: "text-danger bg-danger/10",
  retry: "text-warning bg-warning/10",
  paused: "text-warning bg-warning/10",
  interrupted: "text-warning bg-warning/10",
  started: "text-accent bg-accent/10",
};

export function HistoryPage() {
  const revision = useAppStore((s) => s.revisions.downloads);
  const notify = useAppStore((s) => s.notify);
  const { data, error, loading, reload } = useQuery(api.history, [revision]);
  const [search, setSearch] = useState("");

  if (error) return <ErrorBanner message={error} onRetry={reload} />;
  if (loading && !data) return <Loading />;
  if (!data?.length) {
    return (
      <div className="panel">
        <EmptyState icon={History} title="No history yet" description="Download activity is recorded here, even after downloads are removed from the list." />
      </div>
    );
  }
  const q = search.trim().toLowerCase();
  const rows = data.filter((h) => !q || h.filename.toLowerCase().includes(q) || h.event.includes(q));

  return (
    <div className="space-y-4">
      <div className="flex gap-2">
        <div className="relative max-w-sm flex-1">
          <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
          <input className="input pl-9" placeholder="Search history" aria-label="Search history" value={search} onChange={(e) => setSearch(e.target.value)} />
        </div>
        <button className="btn-ghost ml-auto" onClick={() => void api.clearHistory().catch((e) => notify(errorMessage(e)))}>
          <Trash2 className="size-4" />
          Clear history
        </button>
      </div>
      <Panel>
        <ul className="divide-y divide-line">
          {rows.map((h) => (
            <li key={h.id} className="flex items-center gap-4 py-2.5 text-[13px]">
              <span className={`w-28 shrink-0 rounded-md px-2 py-0.5 text-center text-[11px] font-medium capitalize ${TONE[h.event] ?? "bg-white/5 text-muted"}`}>{h.event}</span>
              <div className="min-w-0 flex-1">
                <p className="truncate">{h.filename}</p>
                {h.detail && <p className="truncate text-xs text-faint">{h.detail}</p>}
              </div>
              <span className="tabular w-20 text-right text-xs text-muted">{h.bytes ? formatBytes(h.bytes) : ""}</span>
              <span className="tabular w-32 text-right text-xs text-faint">{formatDateTime(h.createdAt)}</span>
            </li>
          ))}
        </ul>
      </Panel>
    </div>
  );
}
