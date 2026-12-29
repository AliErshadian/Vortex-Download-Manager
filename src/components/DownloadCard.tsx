import { useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  Clock,
  Flag,
  Info,
  ShieldCheck,
  Trash2,
  ExternalLink,
  FolderOpen,
  Gauge,
  Network,
  Pause,
  Play,
  X,
} from "lucide-react";
import type { DownloadActions } from "@/hooks/useDownloadActions";
import { formatBytes, formatDuration, formatSpeed } from "@/services/format";
import type { Category, DownloadView, SegmentView } from "@/types";
import { DownloadDetails } from "./DownloadDetails";
import { FileIcon } from "./FileIcon";
import { ProgressBar, StatusBadge } from "./ui";

interface Props {
  download: DownloadView;
  category?: Category;
  actions: DownloadActions;
}

export function DownloadCard({ download: d, category, actions }: Props) {
  const [details, setDetails] = useState(false);
  const running = d.status === "downloading" || d.status === "connecting";
  const queued = d.status === "queued";
  const resumable = d.status === "paused" || d.status === "failed";
  const finished = d.status === "completed" || d.status === "cancelled";
  const pct = d.progress == null ? "—" : `${Math.round(d.progress * 100)}%`;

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
            {d.sha256Verified && (
              <ShieldCheck className="size-3.5 shrink-0 text-success" aria-label="Checksum verified" />
            )}
          </div>
          <p className="mt-0.5 truncate text-xs text-faint" title={d.url}>
            {d.url}
          </p>
        </div>
        <div className="flex shrink-0 items-center">
          <button
            className="icon-btn"
            onClick={() => setDetails((v) => !v)}
            title="Details"
            aria-label="Details"
            aria-expanded={details}
          >
            <Info className="size-4" />
          </button>
          {resumable ? (
            <button
              className="icon-btn"
              onClick={() => actions.resume(d.id)}
              title={d.status === "failed" ? "Retry" : "Resume"}
              aria-label="Resume"
            >
              <Play className="size-4" />
            </button>
          ) : (
            <button
              className="icon-btn"
              disabled={!running && !queued}
              onClick={() => actions.pause(d.id)}
              title={queued ? "Remove from queue" : "Pause"}
              aria-label="Pause"
            >
              <Pause className="size-4" />
            </button>
          )}
          <button
            className="icon-btn"
            disabled={finished}
            onClick={() => actions.cancel(d.id)}
            title="Cancel"
            aria-label="Cancel"
          >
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
          <button
            className="icon-btn"
            onClick={() => actions.openFolder(d.id)}
            title="Open folder"
            aria-label="Open folder"
          >
            <FolderOpen className="size-4" />
          </button>
          {!running && !queued && (
            <button
              className="icon-btn hover:text-danger"
              onClick={() => actions.remove(d.id)}
              title="Remove from list"
              aria-label="Remove from list"
            >
              <Trash2 className="size-4" />
            </button>
          )}
        </div>
      </div>

      <div className="mt-4 flex items-center gap-3">
        <div className="flex-1">
          {d.segments.length > 1 && d.totalBytes ? (
            <SegmentBar segments={d.segments} total={d.totalBytes} paused={!running} value={d.progress} />
          ) : (
            <ProgressBar value={d.progress} status={d.status} />
          )}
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
          value={`${d.activeConnections} ${d.activeConnections === 1 ? "connection" : "connections"}${d.segments.length > 1 ? ` · ${d.segments.length} segments` : ""}`}
        />
      </dl>
      {(queued || resumable) && (
        <div className="mt-3 flex items-center gap-2 border-t border-line pt-2.5 text-xs text-muted">
          <Flag className="size-3.5 text-faint" />
          <label className="flex items-center gap-2">
            Priority
            <select
              className="rounded-md border border-line bg-canvas px-1.5 py-0.5 text-xs text-ink outline-none"
              value={d.priority}
              onChange={(e) => actions.setPriority(d.id, Number(e.target.value))}
            >
              <option value={1}>High</option>
              <option value={0}>Normal</option>
              <option value={-1}>Low</option>
            </select>
          </label>
          {queued && (
            <span className="ml-auto flex">
              <button
                className="icon-btn size-6"
                onClick={() => actions.move(d.id, true)}
                title="Move up"
                aria-label="Move up"
              >
                <ChevronUp className="size-4" />
              </button>
              <button
                className="icon-btn size-6"
                onClick={() => actions.move(d.id, false)}
                title="Move down"
                aria-label="Move down"
              >
                <ChevronDown className="size-4" />
              </button>
            </span>
          )}
        </div>
      )}
      {d.errorMessage && <p className={`mt-2 text-xs ${running ? "text-warning" : "text-danger"}`}>{d.errorMessage}</p>}
      {details && <DownloadDetails download={d} />}
    </article>
  );
}

function SegmentBar({
  segments,
  total,
  paused,
  value,
}: {
  segments: SegmentView[];
  total: number;
  paused: boolean;
  value: number | null;
}) {
  return (
    <div
      className="relative h-1.5 overflow-hidden rounded-full bg-white/5"
      role="progressbar"
      aria-label={`${segments.length} segments`}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value == null ? undefined : Math.round(value * 100)}
      title={`${segments.length} segments`}
    >
      {segments.map((s) => {
        const len = s.end - s.start + 1;
        return (
          <div
            key={s.start}
            className="absolute inset-y-0 border-r border-surface last:border-r-0"
            style={{ left: `${(s.start / total) * 100}%`, width: `${(len / total) * 100}%` }}
          >
            <div
              className={`h-full transition-[width] duration-300 ${paused ? "bg-warning" : "bg-gradient-to-r from-accent to-accent-2"}`}
              style={{ width: `${(s.downloaded / len) * 100}%` }}
            />
          </div>
        );
      })}
    </div>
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
