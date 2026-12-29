import { useEffect } from "react";
import { Activity, ArrowDown, ArrowUp, Download, Gauge, HardDrive, Inbox, List } from "lucide-react";
import { DownloadCard } from "@/components/DownloadCard";
import { FileIcon } from "@/components/FileIcon";
import { SpeedChart } from "@/components/SpeedChart";
import { StatCard } from "@/components/StatCard";
import { TrafficChart } from "@/components/TrafficChart";
import { EmptyState, ErrorBanner, Loading, Panel, StatusBadge } from "@/components/ui";
import { useDownloadActions } from "@/hooks/useDownloadActions";
import { formatBytes, formatDateTime, formatSpeed } from "@/services/format";
import { useAppStore, withProgress } from "@/store/appStore";

export function DashboardPage() {
  const dashboard = useAppStore((s) => s.dashboard);
  const error = useAppStore((s) => s.error);
  const reload = useAppStore((s) => s.loadDashboard);
  const speed = useAppStore((s) => s.currentSpeed);
  const history = useAppStore((s) => s.speedHistory);
  const categories = useAppStore((s) => s.categories);
  const navigate = useAppStore((s) => s.navigate);
  const progress = useAppStore((s) => s.progress);
  const actions = useDownloadActions();
  const transferring = (dashboard?.counts.active ?? 0) > 0;

  // Keep the traffic totals current while data is arriving.
  useEffect(() => {
    if (!transferring) return;
    const t = setInterval(() => void reload(), 3000);
    return () => clearInterval(t);
  }, [transferring, reload]);

  if (!dashboard) return error ? <ErrorBanner message={error} onRetry={() => void reload()} /> : <Loading />;

  const { counts } = dashboard;
  const liveDelta = dashboard.active.reduce(
    (sum, d) => sum + (withProgress(d, progress[d.id]).downloadedBytes - d.downloadedBytes),
    0,
  );
  const traffic = dashboard.traffic.map((t, i, all) =>
    i === all.length - 1 ? { ...t, downloaded: t.downloaded + Math.max(0, liveDelta) } : t,
  );
  const categoryOf = (id: string | null) => categories.find((c) => c.id === id);
  const peak = history.reduce((m, s) => Math.max(m, s.download), 0);
  const weekDown = traffic.reduce((sum, t) => sum + t.downloaded, 0);
  const weekUp = traffic.reduce((sum, t) => sum + t.uploaded, 0);

  return (
    <div className="space-y-5">
      {error && <ErrorBanner message={error} onRetry={() => void reload()} />}
      <div className="grid grid-cols-2 gap-4 xl:grid-cols-4">
        <StatCard
          label="Total Downloads"
          value={counts.total.toLocaleString()}
          hint={`${counts.completed} completed · ${counts.failed} failed`}
          icon={List}
          tone="#8b7cff"
        />
        <StatCard
          label="Active Downloads"
          value={counts.active.toLocaleString()}
          hint={`${counts.queued} queued · ${counts.paused} paused`}
          icon={Activity}
          tone="#22d3ee"
        />
        <StatCard
          label="Downloaded Data"
          value={formatBytes(Math.max(0, counts.downloadedBytes + liveDelta))}
          hint="Across all downloads"
          icon={HardDrive}
          tone="#34d399"
        />
        <StatCard
          label="Current Download Speed"
          value={formatSpeed(speed)}
          hint={`Peak ${formatSpeed(peak)} in the last minute`}
          icon={Gauge}
          tone="#fbbf24"
        />
      </div>

      <div className="grid gap-5 xl:grid-cols-3">
        <Panel
          className="xl:col-span-2"
          title="Live Speed"
          subtitle="Download throughput over the last 60 seconds"
          action={
            <span className="tabular rounded-md bg-accent/10 px-2 py-1 text-xs font-medium text-accent">
              {formatSpeed(speed)}
            </span>
          }
        >
          <SpeedChart samples={history} />
        </Panel>
        <Panel title="Upload / Download" subtitle="Network traffic over the last 7 days">
          <div className="mb-4 grid grid-cols-2 gap-3">
            <TrafficStat icon={ArrowDown} label="Downloaded" value={weekDown} color="#8b7cff" />
            <TrafficStat icon={ArrowUp} label="Uploaded" value={weekUp} color="#22d3ee" />
          </div>
          <TrafficChart traffic={traffic} />
        </Panel>
      </div>

      <div className="grid gap-5 xl:grid-cols-3">
        <section className="flex flex-col xl:col-span-2">
          <div className="mb-3 flex items-center justify-between">
            <h2 className="text-sm font-semibold tracking-tight">Active Downloads</h2>
            <button className="text-xs text-muted transition-colors hover:text-ink" onClick={() => navigate("active")}>
              View all
            </button>
          </div>
          {dashboard.active.length === 0 ? (
            <div className="panel flex flex-1">
              <EmptyState
                compact
                icon={Download}
                title="No active downloads"
                description="Downloads in progress will appear here with their speed, progress and connections."
              />
            </div>
          ) : (
            <div className="space-y-3">
              {dashboard.active.map((d) => (
                <DownloadCard
                  key={d.id}
                  download={withProgress(d, progress[d.id])}
                  category={categoryOf(d.categoryId)}
                  actions={actions}
                />
              ))}
            </div>
          )}
        </section>
        <Panel
          title="Recent Downloads"
          action={
            <button className="text-xs text-muted transition-colors hover:text-ink" onClick={() => navigate("all")}>
              View all
            </button>
          }
        >
          {dashboard.recent.length === 0 ? (
            <EmptyState
              compact
              icon={Inbox}
              title="Nothing downloaded yet"
              description="Your most recent downloads will be listed here."
            />
          ) : (
            <ul className="-mx-2 space-y-1">
              {dashboard.recent
                .map((r) => withProgress(r, progress[r.id]))
                .map((d) => (
                  <li
                    key={d.id}
                    className="flex items-center gap-3 rounded-xl px-2 py-2 transition-colors hover:bg-white/[0.03]"
                  >
                    <FileIcon category={categoryOf(d.categoryId)} />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[13px] font-medium">{d.filename}</p>
                      <p className="tabular text-xs text-faint">
                        {formatBytes(d.totalBytes ?? d.downloadedBytes)} · {formatDateTime(d.createdAt)}
                      </p>
                    </div>
                    <StatusBadge status={d.status} />
                  </li>
                ))}
            </ul>
          )}
        </Panel>
      </div>
    </div>
  );
}

function TrafficStat({
  icon: Icon,
  label,
  value,
  color,
}: {
  icon: typeof ArrowDown;
  label: string;
  value: number;
  color: string;
}) {
  return (
    <div className="rounded-xl border border-line bg-canvas/60 px-3 py-2.5">
      <p className="flex items-center gap-1.5 text-[11px] text-muted">
        <Icon className="size-3" style={{ color }} />
        {label}
      </p>
      <p className="tabular mt-1 text-base font-semibold">{formatBytes(value)}</p>
    </div>
  );
}
