import { Clock, ExternalLink, FolderOpen, Gauge, Network, Pause, Play, X } from "lucide-react";
import type { DownloadActions } from "@/hooks/useDownloadActions";
import { formatBytes, formatDuration, formatSpeed } from "@/services/format";
import type { Category, DownloadView, EngineCapabilities } from "@/types";
import { FileIcon } from "./FileIcon";
import { ProgressBar, StatusBadge } from "./ui";

interface Props {
  download: DownloadView;
  category?: Category;
  capabilities: EngineCapabilities;
  actions: DownloadActions;
}

export function DownloadCard({ download: d, category, capabilities, actions }: Props) {
  const running = d.status === "downloading" || d.status === "connecting";
  const resumable = d.status === "paused" || d.status === "failed";
  const finished = d.status === "completed" || d.status === "failed" || d.status === "cancelled";
  const pct = d.progress == null ? "—" : `${Math.round(d.progress * 100)}%`;
  const transferHint = capabilities.transfers ? undefined : "Transfers are not enabled in this version";

  return (
    <article className="panel p-4 transition-colors duration-200 hover:border-line-strong">
      <div className="flex items-start gap-3">
        <FileIcon category={category} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <h3 className="truncate text-[13px] font-medium" title={d.filename}>
              {d.filename}
            </h3>
            <StatusBadge status={d.status} />
          </div>
          <p className="mt-0.5 truncate text-xs text-faint" title={d.url}>
            {d.url}
          </p>
        </div>
        <div className="flex shrink-0 items-center">
          {resumable ? (
            <button
              className="icon-btn"
              disabled={!capabilities.transfers || !actions.resume}
              onClick={() => actions.resume?.(d.id)}
              title={transferHint ?? "Resume"}
              aria-label="Resume"
            >
              <Play className="size-4" />
            </button>
          ) : (
            <button
              className="icon-btn"
              disabled={!capabilities.transfers || !running || !actions.pause}
              onClick={() => actions.pause?.(d.id)}
              title={transferHint ?? "Pause"}
              aria-label="Pause"
            >
              <Pause className="size-4" />
            </button>
          )}
          <button className="icon-btn" disabled={finished} onClick={() => actions.cancel(d.id)} title="Cancel" aria-label="Cancel">
            <X className="size-4" />
          </button>
          <button
            className="icon-btn"
            disabled={d.status !== "completed"}
            onClick={() => actions.openFile(d.id)}
            title="Open file"
            aria-label="Open file"
          >
            <ExternalLink className="size-4" />
          </button>
          <button className="icon-btn" onClick={() => actions.openFolder(d.id)} title="Open folder" aria-label="Open folder">
            <FolderOpen className="size-4" />
          </button>
        </div>
      </div>

      <div className="mt-4 flex items-center gap-3">
        <div className="flex-1">
          <ProgressBar value={d.progress} status={d.status} />
        </div>
        <span className="tabular w-10 text-right text-xs font-medium">{pct}</span>
      </div>

      <dl className="tabular mt-3 flex flex-wrap items-center gap-x-5 gap-y-1.5 text-xs text-muted">
        <div>
          <dt className="sr-only">Size</dt>
          <dd className="text-ink">
            {formatBytes(d.downloadedBytes)} <span className="text-faint">/ {formatBytes(d.totalBytes)}</span>
          </dd>
        </div>
        <Meta icon={Gauge} label="Speed" value={formatSpeed(d.speed)} />
        <Meta icon={Clock} label="ETA" value={formatDuration(d.etaSeconds)} />
        <Meta
          icon={Network}
          label="Connections"
          value={`${d.activeConnections} ${d.activeConnections === 1 ? "connection" : "connections"}`}
        />
      </dl>
      {d.errorMessage && <p className="mt-2 text-xs text-danger">{d.errorMessage}</p>}
    </article>
  );
}

function Meta({ icon: Icon, label, value }: { icon: typeof Gauge; label: string; value: string }) {
  return (
    <div className="flex items-center gap-1.5" title={label}>
      <Icon className="size-3.5 text-faint" />
      <dt className="sr-only">{label}</dt>
      <dd>{value}</dd>
    </div>
  );
}
