import { useCallback, useEffect, useState, type ReactNode } from "react";
import { X } from "lucide-react";
import { InspectLinkDialog } from "@/components/InspectLinkDialog";
import { useAppStore } from "@/store/appStore";
import { Header } from "./Header";
import { Sidebar } from "./Sidebar";

export function AppLayout({ children }: { children: ReactNode }) {
  const page = useAppStore((s) => s.page);
  const notice = useAppStore((s) => s.notice);
  const notify = useAppStore((s) => s.notify);
  const [inspecting, setInspecting] = useState(false);
  const close = useCallback(() => setInspecting(false), []);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => notify(null), 5000);
    return () => clearTimeout(t);
  }, [notice, notify]);

  return (
    <div className="flex h-full">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col">
        <Header onInspect={() => setInspecting(true)} />
        <main className="flex-1 overflow-y-auto">
          <div key={page} className="mx-auto max-w-[1400px] animate-fade-in p-6">
            {children}
          </div>
        </main>
      </div>
      {inspecting && <InspectLinkDialog onClose={close} />}
      {notice && (
        <div role="status" className="panel fixed right-6 bottom-6 z-50 flex max-w-sm animate-fade-in items-center gap-3 px-4 py-3 text-[13px]">
          <span className="flex-1">{notice}</span>
          <button className="icon-btn size-6" onClick={() => notify(null)} aria-label="Dismiss">
            <X className="size-3.5" />
          </button>
        </div>
      )}
    </div>
  );
}
