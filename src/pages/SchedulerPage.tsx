import { CalendarClock } from "lucide-react";
import { EmptyState, ErrorBanner, Loading, Panel } from "@/components/ui";
import { useQuery } from "@/hooks/useQuery";
import { api } from "@/services/api";
import { formatDateTime } from "@/services/format";
import { useAppStore } from "@/store/appStore";
import type { ScheduleView } from "@/types";

const STATE_TONE: Record<ScheduleView["state"], string> = {
  upcoming: "text-accent bg-accent/10",
  due: "text-success bg-success/10",
  expired: "text-faint bg-white/5",
  disabled: "text-faint bg-white/5",
};

export function SchedulerPage() {
  const revision = useAppStore((s) => s.revisions.downloads);
  const { data, error, loading, reload } = useQuery(api.schedules, [revision]);

  if (error) return <ErrorBanner message={error} onRetry={reload} />;
  if (loading && !data) return <Loading />;
  if (!data?.length) {
    return (
      <div className="panel">
        <EmptyState icon={CalendarClock} title="No scheduled downloads" description="Downloads planned to start at a specific time will be listed here." />
      </div>
    );
  }
  return (
    <Panel title="Scheduled downloads">
      <ul className="divide-y divide-line">
        {data.map((s) => (
          <li key={s.id} className="flex items-center gap-4 py-3 text-[13px]">
            <CalendarClock className="size-4 text-muted" />
            <span className="flex-1 truncate font-medium">{s.filename}</span>
            <span className="text-xs text-muted capitalize">{s.recurrence}</span>
            <span className="tabular w-36 text-xs text-muted">{formatDateTime(s.nextRun ?? s.startAt)}</span>
            <span className={`rounded-md px-2 py-0.5 text-[11px] font-medium capitalize ${STATE_TONE[s.state]}`}>{s.state}</span>
          </li>
        ))}
      </ul>
    </Panel>
  );
}
