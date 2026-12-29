import { describe, expect, it } from "vitest";
import type { DownloadView } from "@/types";
import { mergeHistory, SPEED_HISTORY_LEN, useAppStore, withProgress } from "./appStore";

describe("appStore", () => {
  it("overlays live progress only on running downloads", () => {
    const base = { id: "a", status: "downloading", downloadedBytes: 0 } as DownloadView;
    const live = { id: "a", downloadedBytes: 50, totalBytes: 100, progress: 0.5, speed: 10, etaSeconds: 5, activeConnections: 1, segments: [] };
    expect(withProgress(base, live).downloadedBytes).toBe(50);
    const paused = { ...base, status: "paused" as const };
    expect(withProgress(paused, live)).toBe(paused);
  });

  it("keeps a bounded, ordered speed history", () => {
    let history = [] as ReturnType<typeof mergeHistory>;
    for (let i = 1; i <= SPEED_HISTORY_LEN + 10; i++) {
      history = mergeHistory(history, { timestamp: i, download: 0, upload: 0 });
    }
    expect(history).toHaveLength(SPEED_HISTORY_LEN);
    expect(mergeHistory(history, { timestamp: 1, download: 0, upload: 0 })).toBe(history);
  });

  it("reports an error when the backend is unavailable", async () => {
    await useAppStore.getState().loadDashboard();
    expect(useAppStore.getState().dashboard).toBeNull();
    expect(useAppStore.getState().error).toMatch(/desktop app/);
  });
});
