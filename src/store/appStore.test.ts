import { describe, expect, it } from "vitest";
import { mergeHistory, SPEED_HISTORY_LEN, useAppStore } from "./appStore";

describe("appStore", () => {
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
