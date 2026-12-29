import {
  Activity,
  CalendarClock,
  CircleAlert,
  CircleCheck,
  Clock,
  FolderTree,
  History,
  LayoutDashboard,
  List,
  Settings,
  type LucideIcon,
} from "lucide-react";
import type { DownloadCounts, PageId } from "@/types";

export interface NavItem {
  id: PageId;
  label: string;
  description: string;
  icon: LucideIcon;
  count?: (c: DownloadCounts) => number;
}

export const NAV_GROUPS: { title: string; items: NavItem[] }[] = [
  {
    title: "Overview",
    items: [{ id: "dashboard", label: "Dashboard", description: "Your transfer activity at a glance", icon: LayoutDashboard }],
  },
  {
    title: "Downloads",
    items: [
      { id: "all", label: "All Downloads", description: "Every download recorded by VORTEX", icon: List, count: (c) => c.total },
      { id: "active", label: "Active", description: "Downloads in progress or paused", icon: Activity, count: (c) => c.active + c.paused },
      { id: "queued", label: "Queued", description: "Downloads waiting to start", icon: Clock, count: (c) => c.queued },
      { id: "completed", label: "Completed", description: "Finished downloads", icon: CircleCheck, count: (c) => c.completed },
      { id: "failed", label: "Failed", description: "Downloads that stopped with an error", icon: CircleAlert, count: (c) => c.failed },
    ],
  },
  {
    title: "Manage",
    items: [
      { id: "categories", label: "Categories", description: "Organize downloads by file type", icon: FolderTree },
      { id: "scheduler", label: "Scheduler", description: "Downloads planned for a later time", icon: CalendarClock },
      { id: "history", label: "History", description: "A log of download activity", icon: History },
      { id: "settings", label: "Settings", description: "Storage, connections, network and integrations", icon: Settings },
    ],
  },
];

export const NAV_ITEMS = NAV_GROUPS.flatMap((g) => g.items);
