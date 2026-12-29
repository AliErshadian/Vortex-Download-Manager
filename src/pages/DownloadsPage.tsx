import { useMemo, useState } from "react";
import { Search } from "lucide-react";
import { DownloadCard } from "@/components/DownloadCard";
import { EmptyState, ErrorBanner, Loading } from "@/components/ui";
import { useDownloadActions } from "@/hooks/useDownloadActions";
import { useQuery } from "@/hooks/useQuery";
import { NAV_ITEMS } from "@/layouts/navigation";
import { api } from "@/services/api";
import { useAppStore } from "@/store/appStore";
import type { DownloadFilter } from "@/types";

const EMPTY: Record<DownloadFilter, [string, string]> = {
  all: ["No downloads yet", "Downloads you add will be stored here and restored after a restart."],
  active: ["No active downloads", "Downloads that are running or paused will appear here."],
  queued: ["The queue is empty", "Downloads waiting for a free slot will appear here in order."],
  completed: ["No completed downloads", "Finished files will be listed here so you can open them quickly."],
  failed: ["No failed downloads", "Downloads that stop with an error will appear here."],
};

export function DownloadsPage({ filter }: { filter: DownloadFilter }) {
  const revision = useAppStore((s) => s.revisions.downloads);
  const categories = useAppStore((s) => s.categories);
  const capabilities = useAppStore((s) => s.dashboard?.capabilities) ?? { transfers: false };
  const actions = useDownloadActions();
  const { data, error, loading, reload } = useQuery(() => api.downloads(filter), [filter, revision]);
  const [search, setSearch] = useState("");
  const nav = NAV_ITEMS.find((i) => i.id === filter)!;

  const visible = useMemo(() => {
    const q = search.trim().toLowerCase();
    return (data ?? []).filter((d) => !q || d.filename.toLowerCase().includes(q) || d.url.toLowerCase().includes(q));
  }, [data, search]);

  if (error) return <ErrorBanner message={error} onRetry={reload} />;
  if (loading && !data) return <Loading />;

  if (!data?.length) {
    const [title, description] = EMPTY[filter];
    return (
      <div className="panel">
        <EmptyState icon={nav.icon} title={title} description={description} />
      </div>
    );
  }

  return (
    <div className="space-y-4">
      <div className="relative max-w-sm">
        <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
        <input className="input pl-9" placeholder="Search downloads" value={search} onChange={(e) => setSearch(e.target.value)} />
      </div>
      {visible.length === 0 ? (
        <div className="panel">
          <EmptyState compact icon={Search} title="No matches" description="Try a different search term." />
        </div>
      ) : (
        <div className="grid gap-3 2xl:grid-cols-2">
          {visible.map((d) => (
            <DownloadCard
              key={d.id}
              download={d}
              category={categories.find((c) => c.id === d.categoryId)}
              capabilities={capabilities}
              actions={actions}
            />
          ))}
        </div>
      )}
    </div>
  );
}
