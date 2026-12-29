import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AddDownload,
  AppInfo,
  DownloadProgress,
  AppSettings,
  Category,
  ChangeScope,
  DashboardSnapshot,
  DownloadFilter,
  DownloadView,
  NewCategory,
  ScheduleInput,
  ScheduleView,
  SettingsView,
  Telemetry,
  TransferPlan,
} from "@/types";

export class BackendError extends Error {
  constructor(
    public readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

function toError(err: unknown): BackendError {
  if (err && typeof err === "object" && "message" in err) {
    const e = err as { code?: string; message: string };
    return new BackendError(e.code ?? "internal", e.message);
  }
  return new BackendError("internal", String(err));
}

export function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : toError(err).message;
}

export const backendAvailable = (): boolean => isTauri();

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!backendAvailable()) {
    throw new BackendError("unavailable", "The VORTEX backend is only available in the desktop app.");
  }
  try {
    return await invoke<T>(command, args);
  } catch (err) {
    throw toError(err);
  }
}

export const api = {
  dashboard: () => call<DashboardSnapshot>("get_dashboard"),
  downloads: (filter: DownloadFilter) => call<DownloadView[]>("list_downloads", { filter }),
  inspectUrl: (url: string) => call<TransferPlan>("inspect_url", { url }),
  addDownload: (download: AddDownload) => call<DownloadView>("add_download", { download }),
  pauseDownload: (id: string) => call<DownloadView>("pause_download", { id }),
  resumeDownload: (id: string) => call<DownloadView>("resume_download", { id }),
  cancelDownload: (id: string) => call<DownloadView>("cancel_download", { id }),
  openFile: (id: string) => call<void>("open_download_file", { id }),
  openFolder: (id: string) => call<void>("open_download_folder", { id }),
  schedules: () => call<ScheduleView[]>("list_schedules"),
  scheduleDownload: (id: string, schedule: ScheduleInput) => call<ScheduleView[]>("schedule_download", { id, schedule }),
  setScheduleEnabled: (id: string, enabled: boolean) => call<ScheduleView[]>("set_schedule_enabled", { id, enabled }),
  deleteSchedule: (id: string) => call<ScheduleView[]>("delete_schedule", { id }),
  setPriority: (id: string, priority: number) => call<DownloadView>("set_download_priority", { id, priority }),
  moveInQueue: (id: string, up: boolean) => call<void>("move_queued_download", { id, up }),
  categories: () => call<Category[]>("list_categories"),
  createCategory: (category: NewCategory) => call<Category[]>("create_category", { category }),
  deleteCategory: (id: string) => call<Category[]>("delete_category", { id }),
  settings: () => call<SettingsView>("get_settings"),
  updateSettings: (settings: AppSettings) => call<SettingsView>("update_settings", { settings }),
  setProxyPassword: (password: string | null) => call<SettingsView>("set_proxy_password", { password }),
  appInfo: () => call<AppInfo>("get_app_info"),
};

export function onTelemetry(handler: (t: Telemetry) => void): Promise<UnlistenFn> {
  return listen<Telemetry>("vortex://telemetry", (e) => handler(e.payload));
}

export function onStateChanged(handler: (scope: ChangeScope) => void): Promise<UnlistenFn> {
  return listen<{ scope: ChangeScope }>("vortex://state-changed", (e) => handler(e.payload.scope));
}

export function onProgress(handler: (updates: DownloadProgress[]) => void): Promise<UnlistenFn> {
  return listen<DownloadProgress[]>("vortex://progress", (e) => handler(e.payload));
}
