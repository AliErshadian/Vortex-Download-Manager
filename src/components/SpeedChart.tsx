import { Area, AreaChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { formatSpeed } from "@/services/format";
import type { SpeedSample } from "@/types";

const WINDOW_MS = 60_000;

/** Four evenly spaced ticks ending on a round binary value. */
export function byteTicks(peak: number): number[] {
  let top = 1024;
  while (top < peak) top *= 2;
  return [0, 1, 2, 3, 4].map((i) => (top / 4) * i);
}

export function SpeedChart({ samples }: { samples: SpeedSample[] }) {
  const peak = samples.reduce((m, s) => Math.max(m, s.download), 0);
  const end = samples[samples.length - 1]?.timestamp ?? Date.now();
  const start = end - WINDOW_MS;
  const yTicks = byteTicks(peak || 1024 * 1024);
  const xTicks = [0, 15, 30, 45, 60].map((s) => start + s * 1000);
  return (
    <div className="h-56 w-full">
      <ResponsiveContainer width="100%" height="100%">
        <AreaChart data={samples} margin={{ top: 8, right: 16, bottom: 0, left: 0 }}>
          <defs>
            <linearGradient id="speedFill" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="#8b7cff" stopOpacity={0.35} />
              <stop offset="100%" stopColor="#8b7cff" stopOpacity={0} />
            </linearGradient>
          </defs>
          <CartesianGrid stroke="rgba(255,255,255,0.05)" vertical={false} />
          <XAxis
            dataKey="timestamp"
            type="number"
            domain={[start, end]}
            ticks={xTicks}
            allowDataOverflow
            tickFormatter={(v: number) => (v === end ? "now" : `-${Math.round((end - v) / 1000)}s`)}
            tick={{ fill: "#5c6478", fontSize: 11 }}
            axisLine={false}
            tickLine={false}
          />
          <YAxis
            width={72}
            domain={[0, yTicks[4]]}
            ticks={yTicks}
            tickFormatter={(v: number) => formatSpeed(v)}
            tick={{ fill: "#5c6478", fontSize: 11 }}
            axisLine={false}
            tickLine={false}
          />
          <Tooltip
            contentStyle={{ background: "#181c26", border: "1px solid rgba(255,255,255,0.1)", borderRadius: 10, fontSize: 12 }}
            labelStyle={{ color: "#8b93a7" }}
            labelFormatter={(v) => new Date(Number(v)).toLocaleTimeString()}
            formatter={(v) => [formatSpeed(Number(v)), "Download"]}
          />
          <Area
            type="monotone"
            dataKey="download"
            stroke="#8b7cff"
            strokeWidth={2}
            fill="url(#speedFill)"
            isAnimationActive={false}
            dot={false}
          />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}
