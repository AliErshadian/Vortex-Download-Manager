import type { LucideIcon } from "lucide-react";

export function StatCard({
  label,
  value,
  hint,
  icon: Icon,
  tone,
}: {
  label: string;
  value: string;
  hint: string;
  icon: LucideIcon;
  tone: string;
}) {
  return (
    <div className="panel relative overflow-hidden p-5">
      <div
        className="pointer-events-none absolute -top-10 -right-10 size-28 rounded-full opacity-[0.08] blur-2xl"
        style={{ backgroundColor: tone }}
      />
      <div className="flex items-center justify-between">
        <p className="text-xs font-medium text-muted">{label}</p>
        <div className="flex size-8 items-center justify-center rounded-lg" style={{ backgroundColor: `${tone}1a`, color: tone }}>
          <Icon className="size-4" strokeWidth={1.9} />
        </div>
      </div>
      <p className="tabular mt-3 text-2xl font-semibold tracking-tight">{value}</p>
      <p className="mt-1 truncate text-xs text-faint">{hint}</p>
    </div>
  );
}
