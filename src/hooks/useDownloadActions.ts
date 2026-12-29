import { useMemo } from "react";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";

export interface DownloadActions {
  cancel: (id: string) => void;
  openFile: (id: string) => void;
  openFolder: (id: string) => void;
  pause: (id: string) => void;
  resume: (id: string) => void;
  setPriority: (id: string, priority: number) => void;
  move: (id: string, up: boolean) => void;
  remove: (id: string) => void;
}

export function useDownloadActions(): DownloadActions {
  const notify = useAppStore((s) => s.notify);
  return useMemo(() => {
    const run = (p: Promise<unknown>) => void p.catch((err) => notify(errorMessage(err)));
    return {
      cancel: (id) => run(api.cancelDownload(id)),
      pause: (id) => run(api.pauseDownload(id)),
      resume: (id) => run(api.resumeDownload(id)),
      openFile: (id) => run(api.openFile(id)),
      openFolder: (id) => run(api.openFolder(id)),
      setPriority: (id, priority) => run(api.setPriority(id, priority)),
      move: (id, up) => run(api.moveInQueue(id, up)),
      remove: (id) => run(api.removeDownload(id)),
    };
  }, [notify]);
}
