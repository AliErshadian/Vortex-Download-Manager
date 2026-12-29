import { useState, type FormEvent } from "react";
import { CalendarClock, CalendarPlus, Trash2 } from "lucide-react";
import { defaultDraft, draftToInput, ScheduleFields } from "@/components/ScheduleFields";
import { EmptyState, ErrorBanner, Loading, Panel, StatusBadge } from "@/components/ui";
import { useQuery } from "@/hooks/useQuery";
import { api, errorMessage } from "@/services/api";
import { formatDateTime } from "@/services/format";
import { useAppStore } from "@/store/appStore";
import type { ScheduleView } from "@/types";

const STATE_TONE: Record<ScheduleView["state"], string> = {
  upcoming: "text-accent bg-accent/10",
  due: "text-accent-2 bg-accent-2/10",
  running: "text-success bg-success/10",
  expired: "text-faint bg-white/5",
  disabled: "text-faint bg-white/5",
};

export function SchedulerPage() {
  const revision = useAppStore((s) => s.revisions.downloads);
  const schedules = useQuery(api.schedules, [revision]);
  const downloads = useQuery(() => api.downloads("all"), [revision]);
  const [open, setOpen] = useState(false);
  const [target, setTarget] = useState("");
  const [draft, setDraft] = useState(defaultDraft);
  const [error, setError] = useState<string | null>(null);

  const candidates = (downloads.data ?? []).filter((d) => d.status !== "completed" && d.status !== "cancelled");

  const act = async (p: Promise<ScheduleView[]>) => {
    setError(null);
    try {
      schedules.setData(await p);
      return true;
    } catch (err) {
      setError(errorMessage(err));
      return false;
    }
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await act(api.scheduleDownload(target || candidates[0]?.id || "", draftToInput(draft)))) {
      setOpen(false);
      setTarget("");
      setDraft(defaultDraft());
    }
  };

  if (schedules.error) return <ErrorBanner message={schedules.error} onRetry={schedules.reload} />;
  if (schedules.loading && !schedules.data) return <Loading />;
  const list = schedules.data ?? [];

  return (
    <div className="space-y-5">
      <div className="flex items-center justify-between">
        <p className="text-[13px] text-muted">
          Scheduled downloads start automatically and pause when their window ends.
        </p>
        <button
          className="btn-ghost"
          onClick={() => setOpen((o) => !o)}
          disabled={candidates.length === 0}
          title={candidates.length ? undefined : "Add a download first"}
        >
          <CalendarPlus className="size-4" />
          New schedule
        </button>
      </div>
      {error && <ErrorBanner message={error} />}
      {open && candidates.length > 0 && (
        <Panel title="New schedule" className="animate-fade-in">
          <form onSubmit={submit} className="space-y-4">
            <label className="block space-y-1.5">
              <span className="label">Download</span>
              <select className="input" value={target || candidates[0].id} onChange={(e) => setTarget(e.target.value)}>
                {candidates.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.filename} ({d.status})
                  </option>
                ))}
              </select>
            </label>
            <ScheduleFields value={draft} onChange={setDraft} />
            <div className="flex justify-end">
              <button className="btn-primary">Save schedule</button>
            </div>
          </form>
        </Panel>
      )}
      {list.length === 0 ? (
        <div className="panel">
          <EmptyState
            icon={CalendarClock}
            title="No scheduled downloads"
            description="Choose “Schedule for later” when adding a download, or schedule an unfinished one here."
          />
        </div>
      ) : (
        <Panel title="Scheduled downloads">
          <ul className="divide-y divide-line">
            {list.map((s) => (
              <li key={s.id} className="flex flex-wrap items-center gap-4 py-3 text-[13px]">
                <CalendarClock className="size-4 text-muted" />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium">{s.filename}</p>
                  <p className="tabular mt-0.5 text-xs text-muted">
                    {formatDateTime(s.startAt)}
                    {s.stopAt ? ` – ${formatDateTime(s.stopAt)}` : ""} ·{" "}
                    <span className="capitalize">{s.recurrence}</span>
                    {s.nextRun && s.state === "upcoming" ? ` · next ${formatDateTime(s.nextRun)}` : ""}
                  </p>
                </div>
                <StatusBadge status={s.downloadStatus} />
                <span className={`rounded-md px-2 py-0.5 text-[11px] font-medium capitalize ${STATE_TONE[s.state]}`}>
                  {s.state}
                </span>
                <label className="flex cursor-pointer items-center gap-1.5 text-xs text-muted">
                  <input
                    type="checkbox"
                    className="size-4 accent-accent"
                    checked={s.enabled}
                    onChange={(e) => void act(api.setScheduleEnabled(s.id, e.target.checked))}
                  />
                  On
                </label>
                <button
                  className="icon-btn hover:text-danger"
                  onClick={() => void act(api.deleteSchedule(s.id))}
                  aria-label={`Delete schedule for ${s.filename}`}
                >
                  <Trash2 className="size-4" />
                </button>
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </div>
  );
}
