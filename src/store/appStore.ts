import { create } from "zustand";
import { api, errorMessage } from "@/services/api";
import type { AppInfo, Category, ChangeScope, DashboardSnapshot, PageId, SpeedSample, Telemetry } from "@/types";

export const SPEED_HISTORY_LEN = 60;

interface AppState {
  page: PageId;
  dashboard: DashboardSnapshot | null;
  categories: Category[];
  appInfo: AppInfo | null;
  speedHistory: SpeedSample[];
  currentSpeed: number;
  activeConnections: number;
  error: string | null;
  notice: string | null;
  revisions: Record<ChangeScope, number>;
  navigate: (page: PageId) => void;
  loadDashboard: () => Promise<void>;
  loadCategories: () => Promise<void>;
  setCategories: (categories: Category[]) => void;
  loadAppInfo: () => Promise<void>;
  pushTelemetry: (t: Telemetry) => void;
  applyChange: (scope: ChangeScope) => void;
  notify: (message: string | null) => void;
}

export function mergeHistory(history: SpeedSample[], sample: SpeedSample): SpeedSample[] {
  const last = history[history.length - 1];
  if (last && sample.timestamp <= last.timestamp) return history;
  return [...history, sample].slice(-SPEED_HISTORY_LEN);
}

export const useAppStore = create<AppState>((set, get) => ({
  page: "dashboard",
  dashboard: null,
  categories: [],
  appInfo: null,
  speedHistory: [],
  currentSpeed: 0,
  activeConnections: 0,
  error: null,
  notice: null,
  revisions: { downloads: 0, categories: 0, settings: 0 },

  navigate: (page) => set({ page }),

  loadDashboard: async () => {
    try {
      const dashboard = await api.dashboard();
      set((s) => {
        const latest = dashboard.speedHistory[dashboard.speedHistory.length - 1]?.timestamp ?? 0;
        const newer = s.speedHistory.filter((x) => x.timestamp > latest);
        const speedHistory = [...dashboard.speedHistory, ...newer].slice(-SPEED_HISTORY_LEN);
        return {
          dashboard,
          speedHistory,
          currentSpeed: newer.length ? s.currentSpeed : dashboard.currentSpeed,
          error: null,
        };
      });
    } catch (err) {
      set({ error: errorMessage(err) });
    }
  },

  loadCategories: async () => {
    try {
      set({ categories: await api.categories() });
    } catch (err) {
      set({ error: errorMessage(err) });
    }
  },

  setCategories: (categories) => set({ categories }),

  loadAppInfo: async () => {
    try {
      set({ appInfo: await api.appInfo() });
    } catch {
      // Informational only.
    }
  },

  pushTelemetry: (t) =>
    set((s) => ({
      speedHistory: mergeHistory(s.speedHistory, t.sample),
      currentSpeed: t.sample.download,
      activeConnections: t.activeConnections,
    })),

  applyChange: (scope) => {
    set((s) => ({ revisions: { ...s.revisions, [scope]: s.revisions[scope] + 1 } }));
    if (scope === "downloads") {
      void get().loadDashboard();
      void get().loadCategories();
    } else if (scope === "categories") {
      void get().loadCategories();
    }
  },

  notify: (notice) => set({ notice }),
}));
