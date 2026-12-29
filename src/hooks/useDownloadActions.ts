import { useMemo } from "react";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";

export interface DownloadActions {
  cancel: (id: string) => void;
  openFile: (id: string) => void;
  openFolder: (id: string) => void;
  /** Present once the engine supports transfers. */
  pause?: (id: string) => void;
  resume?: (id: string) => void;
}

export function useDownloadActions(): DownloadActions {
  const notify = useAppStore((s) => s.notify);
  return useMemo(() => {
    const run = (p: Promise<unknown>) => void p.catch((err) => notify(errorMessage(err)));
    return {
      cancel: (id) => run(api.cancelDownload(id)),
      openFile: (id) => run(api.openFile(id)),
      openFolder: (id) => run(api.openFolder(id)),
    };
  }, [notify]);
}
