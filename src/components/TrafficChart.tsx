import { Bar, BarChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { formatBytes, formatWeekday } from "@/services/format";
import type { DailyTraffic } from "@/types";
import { byteTicks } from "./SpeedChart";

export function TrafficChart({ traffic }: { traffic: DailyTraffic[] }) {
  const peak = traffic.reduce((m, t) => Math.max(m, t.downloaded, t.uploaded), 0);
  const ticks = byteTicks(peak || 1024 * 1024);
  return (
    <div className="h-40 w-full">
      <ResponsiveContainer width="100%" height="100%">
        <BarChart data={traffic} margin={{ top: 4, right: 4, bottom: 0, left: 0 }} barGap={2}>
          <CartesianGrid stroke="rgba(255,255,255,0.05)" vertical={false} />
          <XAxis dataKey="day" tickFormatter={formatWeekday} tick={{ fill: "#5c6478", fontSize: 11 }} axisLine={false} tickLine={false} />
          <YAxis
            width={60}
            domain={[0, ticks[4]]}
            ticks={ticks}
            tickFormatter={(v: number) => formatBytes(v)}
            tick={{ fill: "#5c6478", fontSize: 11 }}
            axisLine={false}
            tickLine={false}
          />
          <Tooltip
            cursor={{ fill: "rgba(255,255,255,0.03)" }}
            contentStyle={{ background: "#181c26", border: "1px solid rgba(255,255,255,0.1)", borderRadius: 10, fontSize: 12 }}
            labelStyle={{ color: "#8b93a7" }}
            labelFormatter={(v) => formatWeekday(Number(v))}
            formatter={(v, name) => [formatBytes(Number(v)), name === "downloaded" ? "Downloaded" : "Uploaded"]}
          />
          <Bar dataKey="downloaded" fill="#8b7cff" radius={[4, 4, 0, 0]} maxBarSize={14} />
          <Bar dataKey="uploaded" fill="#22d3ee" radius={[4, 4, 0, 0]} maxBarSize={14} />
        </BarChart>
      </ResponsiveContainer>
    </div>
  );
}
