import { useMemo, useState } from "react";
import { Download, Eraser, Pause, Play, RotateCcw, Search, Upload } from "lucide-react";
import { DownloadCard } from "@/components/DownloadCard";
import { EmptyState, ErrorBanner, Loading } from "@/components/ui";
import { useDownloadActions } from "@/hooks/useDownloadActions";
import { useQuery } from "@/hooks/useQuery";
import { NAV_ITEMS } from "@/layouts/navigation";
import { api, errorMessage } from "@/services/api";
import { describeBatch } from "@/services/format";
import { useAppStore, withProgress } from "@/store/appStore";
import type { DownloadFilter, DownloadView } from "@/types";

const EMPTY: Record<DownloadFilter, [string, string]> = {
  all: ["No downloads yet", "Downloads you add will be stored here and restored after a restart."],
  active: ["No active downloads", "Downloads that are running or paused will appear here."],
  queued: ["The queue is empty", "Downloads waiting for a free slot will appear here in order."],
  completed: ["No completed downloads", "Finished files will be listed here so you can open them quickly."],
  failed: ["No failed downloads", "Downloads that stop with an error will appear here."],
};

export type SortKey = "default" | "name" | "size" | "newest" | "oldest";

export function filterAndSort(list: DownloadView[], search: string, category: string, sort: SortKey): DownloadView[] {
  const q = search.trim().toLowerCase();
  const out = list.filter(
    (d) =>
      (!q || d.filename.toLowerCase().includes(q) || d.url.toLowerCase().includes(q)) &&
      (!category || (category === "none" ? d.categoryId == null : d.categoryId === category)),
  );
  const size = (d: DownloadView) => d.totalBytes ?? d.downloadedBytes;
  switch (sort) {
    case "name":
      return out.sort((a, b) => a.filename.localeCompare(b.filename));
    case "size":
      return out.sort((a, b) => size(b) - size(a));
    case "newest":
      return out.sort((a, b) => b.createdAt - a.createdAt);
    case "oldest":
      return out.sort((a, b) => a.createdAt - b.createdAt);
    default:
      return out;
  }
}

export function DownloadsPage({ filter }: { filter: DownloadFilter }) {
  const revision = useAppStore((s) => s.revisions.downloads);
  const categories = useAppStore((s) => s.categories);
  const progress = useAppStore((s) => s.progress);
  const notify = useAppStore((s) => s.notify);
  const counts = useAppStore((s) => s.dashboard?.counts);
  const actions = useDownloadActions();
  const { data, error, loading, reload } = useQuery(() => api.downloads(filter), [filter, revision]);
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState("");
  const [sort, setSort] = useState<SortKey>("default");
  const nav = NAV_ITEMS.find((i) => i.id === filter)!;

  const visible = useMemo(() => filterAndSort(data ?? [], search, category, sort), [data, search, category, sort]);

  const bulk = async (op: () => Promise<string | null>) => {
    try {
      const msg = await op();
      if (msg) notify(msg);
    } catch (err) {
      notify(errorMessage(err));
    }
  };

  if (error) return <ErrorBanner message={error} onRetry={reload} />;
  if (loading && !data) return <Loading />;

  const importButton = (
    <button
      className="btn-ghost h-8 px-2.5 text-xs"
      onClick={() =>
        void bulk(async () => {
          const r = await api.importDownloads();
          return r ? describeBatch(r) : null;
        })
      }
    >
      <Download className="size-4" />
      Import
    </button>
  );

  if (!data?.length) {
    const [title, description] = EMPTY[filter];
    return (
      <div className="panel">
        <EmptyState
          icon={nav.icon}
          title={title}
          description={description}
          action={filter === "all" ? importButton : undefined}
        />
      </div>
    );
  }

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2">
        <div className="relative min-w-0 flex-1">
          <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
          <input
            className="input pl-9"
            placeholder="Search downloads"
            aria-label="Search downloads"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>
        <select
          className="input w-40 shrink-0"
          aria-label="Filter by category"
          value={category}
          onChange={(e) => setCategory(e.target.value)}
        >
          <option value="">All categories</option>
          {categories.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
          <option value="none">Uncategorized</option>
        </select>
        <select
          className="input w-36 shrink-0"
          aria-label="Sort"
          value={sort}
          onChange={(e) => setSort(e.target.value as SortKey)}
        >
          <option value="default">Default order</option>
          <option value="name">Name</option>
          <option value="size">Size</option>
          <option value="newest">Newest</option>
          <option value="oldest">Oldest</option>
        </select>
      </div>
      <div className="flex flex-wrap items-center gap-2" role="toolbar" aria-label="Download actions">
        <p className="mr-auto text-xs text-faint">
          Showing {visible.length} of {data.length}
        </p>
        {(filter === "all" || filter === "active") && (
          <>
            <button
              className="btn-ghost h-8 px-2.5 text-xs"
              disabled={!counts || counts.active + counts.queued === 0}
              onClick={() => void bulk(async () => `Paused ${await api.pauseAll()}`)}
            >
              <Pause className="size-4" />
              Pause all
            </button>
            <button
              className="btn-ghost h-8 px-2.5 text-xs"
              disabled={!counts?.paused}
              onClick={() => void bulk(async () => `Resumed ${await api.resumeAll()}`)}
            >
              <Play className="size-4" />
              Resume all
            </button>
          </>
        )}
        {(filter === "all" || filter === "failed") && (
          <button
            className="btn-ghost h-8 px-2.5 text-xs"
            disabled={!counts?.failed}
            onClick={() => void bulk(async () => `Retrying ${await api.retryFailed()}`)}
          >
            <RotateCcw className="size-4" />
            Retry failed
          </button>
        )}
        {(filter === "all" || filter === "completed") && (
          <button
            className="btn-ghost h-8 px-2.5 text-xs"
            disabled={!counts || counts.completed + counts.cancelled === 0}
            onClick={() => void bulk(async () => `Cleared ${await api.clearFinished()} from the list`)}
          >
            <Eraser className="size-4" />
            Clear finished
          </button>
        )}
        {filter === "all" && (
          <>
            {importButton}
            <button
              className="btn-ghost h-8 px-2.5 text-xs"
              onClick={() =>
                void bulk(async () => {
                  const n = await api.exportDownloads();
                  return n == null ? null : `Exported ${n} downloads`;
                })
              }
            >
              <Upload className="size-4" />
              Export
            </button>
          </>
        )}
      </div>
      {visible.length === 0 ? (
        <div className="panel">
          <EmptyState compact icon={Search} title="No matches" description="Try a different search or category." />
        </div>
      ) : (
        <div className="grid gap-3 2xl:grid-cols-2">
          {visible.map((d) => (
            <DownloadCard
              key={d.id}
              download={withProgress(d, progress[d.id])}
              category={categories.find((c) => c.id === d.categoryId)}
              actions={actions}
            />
          ))}
        </div>
      )}
    </div>
  );
}
