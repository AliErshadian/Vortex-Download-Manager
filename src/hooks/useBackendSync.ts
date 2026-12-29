import { useEffect } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { backendAvailable, onProgress, onStateChanged, onTelemetry } from "@/services/api";
import { useAppStore } from "@/store/appStore";

/** Loads initial state and subscribes to backend events. */
export function useBackendSync() {
  useEffect(() => {
    const store = useAppStore.getState();
    void store.loadDashboard();
    if (!backendAvailable()) return;
    void store.loadCategories();
    void store.loadAppInfo();

    let disposed = false;
    const unlisteners: UnlistenFn[] = [];
    const track = (p: Promise<UnlistenFn>) =>
      void p.then((off) => (disposed ? off() : unlisteners.push(off)));
    track(onTelemetry(store.pushTelemetry));
    track(onStateChanged(store.applyChange));
    track(onProgress(store.pushProgress));
    return () => {
      disposed = true;
      unlisteners.forEach((off) => off());
    };
  }, []);
}
