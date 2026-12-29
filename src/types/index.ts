// Mirrors of the Rust types serialized over Tauri IPC.

export type DownloadStatus =
  | "queued"
  | "connecting"
  | "downloading"
  | "paused"
  | "completed"
  | "failed"
  | "cancelled";

export type DownloadFilter = "all" | "active" | "queued" | "completed" | "failed";

export interface SegmentView {
  start: number;
  end: number;
  downloaded: number;
  active: boolean;
}

export interface DownloadView {
  id: string;
  url: string;
  filename: string;
  saveDir: string;
  status: DownloadStatus;
  totalBytes: number | null;
  downloadedBytes: number;
  progress: number | null;
  speed: number;
  etaSeconds: number | null;
  activeConnections: number;
  maxConnections: number;
  segments: SegmentView[];
  priority: number;
  retryCount: number;
  categoryId: string | null;
  errorMessage: string | null;
  createdAt: number;
  updatedAt: number;
  completedAt: number | null;
}

export interface DownloadProgress {
  id: string;
  downloadedBytes: number;
  totalBytes: number | null;
  progress: number | null;
  speed: number;
  etaSeconds: number | null;
  activeConnections: number;
  segments: SegmentView[];
}

export interface AddDownload {
  url: string;
  filename: string | null;
  saveDir: string | null;
  sha256: string | null;
  connections: number | null;
  priority: number | null;
  schedule: ScheduleInput | null;
}

export type Recurrence = "once" | "daily" | "weekly";

export interface ScheduleInput {
  startAt: number;
  stopAt: number | null;
  recurrence: Recurrence;
}

export interface DownloadCounts {
  total: number;
  active: number;
  queued: number;
  paused: number;
  completed: number;
  failed: number;
  cancelled: number;
  downloadedBytes: number;
}

export interface SpeedSample {
  timestamp: number;
  download: number;
  upload: number;
}

export interface Telemetry {
  sample: SpeedSample;
  activeConnections: number;
  speedLimit: number;
}

export interface DailyTraffic {
  day: number;
  downloaded: number;
  uploaded: number;
}

export interface EngineCapabilities {
  transfers: boolean;
}

export interface DashboardSnapshot {
  counts: DownloadCounts;
  currentSpeed: number;
  speedHistory: SpeedSample[];
  traffic: DailyTraffic[];
  recent: DownloadView[];
  active: DownloadView[];
  capabilities: EngineCapabilities;
}

export interface Category {
  id: string;
  name: string;
  extensions: string[];
  saveDir: string | null;
  color: string;
  icon: string;
  isBuiltin: boolean;
  downloadCount: number;
  totalBytes: number;
}

export interface NewCategory {
  name: string;
  extensions: string[];
  color: string;
}

export interface ScheduleView {
  id: string;
  downloadId: string;
  filename: string;
  startAt: number;
  stopAt: number | null;
  recurrence: Recurrence;
  enabled: boolean;
  lastRunAt: number | null;
  createdAt: number;
  state: "disabled" | "upcoming" | "due" | "running" | "expired";
  nextRun: number | null;
  downloadStatus: DownloadStatus;
}

export interface ProxyConfig {
  url: string;
  username: string | null;
}

export interface AppSettings {
  downloadDir: string;
  maxConcurrentDownloads: number;
  connectionsPerDownload: number;
  speedLimit: number;
  maxRetries: number;
  proxy: ProxyConfig | null;
}

export interface SettingsView {
  settings: AppSettings;
  hasProxyPassword: boolean;
}

export interface TransferPlan {
  url: string;
  filename: string;
  saveDir: string;
  categoryId: string | null;
  resumable: boolean;
  segments: { start: number; end: number }[];
  remote: {
    finalUrl: string;
    filename: string;
    totalBytes: number | null;
    contentType: string | null;
    etag: string | null;
    lastModified: string | null;
    acceptRanges: boolean;
  };
}

export interface AppInfo {
  version: string;
  platform: string;
}

export type ChangeScope = "downloads" | "categories" | "settings";

export type PageId =
  | "dashboard"
  | "all"
  | "active"
  | "queued"
  | "completed"
  | "failed"
  | "categories"
  | "scheduler"
  | "settings";
