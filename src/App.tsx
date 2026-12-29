import { useBackendSync } from "@/hooks/useBackendSync";
import { AppLayout } from "@/layouts/AppLayout";
import { CategoriesPage } from "@/pages/CategoriesPage";
import { DashboardPage } from "@/pages/DashboardPage";
import { DownloadsPage } from "@/pages/DownloadsPage";
import { HistoryPage } from "@/pages/HistoryPage";
import { SchedulerPage } from "@/pages/SchedulerPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { useAppStore } from "@/store/appStore";
import type { PageId } from "@/types";

function Page({ page }: { page: PageId }) {
  switch (page) {
    case "dashboard":
      return <DashboardPage />;
    case "categories":
      return <CategoriesPage />;
    case "scheduler":
      return <SchedulerPage />;
    case "history":
      return <HistoryPage />;
    case "settings":
      return <SettingsPage />;
    default:
      return <DownloadsPage filter={page} />;
  }
}

export default function App() {
  useBackendSync();
  const page = useAppStore((s) => s.page);
  return (
    <AppLayout>
      <Page page={page} />
    </AppLayout>
  );
}
