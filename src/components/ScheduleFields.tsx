import type { Recurrence, ScheduleInput } from "@/types";

export interface ScheduleDraft {
  start: string;
  stop: string;
  recurrence: Recurrence;
}

/** Formats a timestamp for a datetime-local input. */
export function toLocalInput(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function defaultDraft(): ScheduleDraft {
  return { start: toLocalInput(Date.now() + 60 * 60 * 1000), stop: "", recurrence: "once" };
}

export function draftToInput(d: ScheduleDraft): ScheduleInput {
  return {
    startAt: new Date(d.start).getTime(),
    stopAt: d.stop ? new Date(d.stop).getTime() : null,
    recurrence: d.recurrence,
  };
}

export function ScheduleFields({ value, onChange }: { value: ScheduleDraft; onChange: (v: ScheduleDraft) => void }) {
  return (
    <div className="grid gap-3 sm:grid-cols-3">
      <label className="block space-y-1.5">
        <span className="label">Start</span>
        <input
          className="input"
          type="datetime-local"
          required
          value={value.start}
          onChange={(e) => onChange({ ...value, start: e.target.value })}
        />
      </label>
      <div className="space-y-1.5">
        <label className="flex cursor-pointer items-center gap-1.5">
          <input
            type="checkbox"
            className="size-3.5 accent-accent"
            checked={value.stop !== ""}
            onChange={(e) => {
              const start = new Date(value.start).getTime() || Date.now();
              onChange({ ...value, stop: e.target.checked ? toLocalInput(start + 2 * 60 * 60 * 1000) : "" });
            }}
          />
          <span className="label">Stop at</span>
        </label>
        {value.stop ? (
          <input
            className="input"
            type="datetime-local"
            aria-label="Stop time"
            required
            value={value.stop}
            onChange={(e) => onChange({ ...value, stop: e.target.value })}
          />
        ) : (
          <p className="flex h-9 items-center rounded-lg border border-dashed border-line px-3 text-xs text-faint">
            Runs until finished
          </p>
        )}
      </div>
      <label className="block space-y-1.5">
        <span className="label">Repeat</span>
        <select
          className="input"
          value={value.recurrence}
          onChange={(e) => onChange({ ...value, recurrence: e.target.value as Recurrence })}
        >
          <option value="once">Once</option>
          <option value="daily">Daily</option>
          <option value="weekly">Weekly</option>
        </select>
      </label>
    </div>
  );
}
