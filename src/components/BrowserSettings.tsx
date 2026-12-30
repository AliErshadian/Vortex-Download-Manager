import { useState } from "react";
import { Copy, Eye, EyeOff, RefreshCw } from "lucide-react";
import { useQuery } from "@/hooks/useQuery";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";
import type { AppSettings } from "@/types";
import { Panel, Toggle } from "./ui";

interface Props {
  enabled: boolean;
  port: number;
  autoAccept: boolean;
  saved: AppSettings;
  onEnabled: (v: boolean) => void;
  onPort: (v: number) => void;
  onAutoAccept: (v: boolean) => void;
}

export function BrowserSettings({ enabled, port, autoAccept, saved, onEnabled, onPort, onAutoAccept }: Props) {
  const notify = useAppStore((s) => s.notify);
  const status = useQuery(api.browserStatus, [saved.browserIntegration, saved.browserPort]);
  const [token, setToken] = useState<string | null>(null);

  const run = async (op: () => Promise<void>) => {
    try {
      await op();
    } catch (err) {
      notify(errorMessage(err));
    }
  };

  return (
    <Panel
      title="Browser integration"
      subtitle="Let a paired Chrome, Firefox or Edge extension send downloads to VORTEX"
      action={
        <label className="flex cursor-pointer items-center gap-2 text-xs text-muted">
          <input type="checkbox" className="size-4 accent-accent" checked={enabled} onChange={(e) => onEnabled(e.target.checked)} />
          Enabled
        </label>
      }
    >
      {enabled ? (
        <div className="space-y-4">
          <p className="text-xs text-muted">
            {status.data?.running ? (
              <>
                <span className="mr-1.5 inline-block size-2 rounded-full bg-success" />
                Listening on {status.data.address}
              </>
            ) : (
              "Save changes to start listening."
            )}
          </p>
          <p className="text-xs text-faint">
            Load the unpacked extension from the repository’s extensions folder, then paste the pairing token. Leave automatic acceptance off so each browser download waits for your confirmation. Install steps are in docs/browser-extensions.md.
          </p>
          <label className="block max-w-48 space-y-1.5">
            <span className="label">Local port</span>
            <input className="input tabular" type="number" min={1024} max={65535} value={port || ""} onChange={(e) => onPort(Number(e.target.value))} />
          </label>
          <Toggle
            label="Accept browser downloads automatically"
            hint="When off, VORTEX asks before starting each download"
            checked={autoAccept}
            onChange={onAutoAccept}
          />
          {saved.browserIntegration && (
            <div className="space-y-1.5">
              <span className="label">Pairing token</span>
              <div className="flex gap-2">
                <input className="input font-mono text-xs" readOnly aria-label="Pairing token" value={token ?? "••••••••••••••••••••••••"} />
                <button
                  type="button"
                  className="btn-ghost"
                  aria-label={token ? "Hide token" : "Show token"}
                  onClick={() => (token ? setToken(null) : void run(async () => setToken(await api.browserToken())))}
                >
                  {token ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  aria-label="Copy token"
                  onClick={() =>
                    void run(async () => {
                      await navigator.clipboard.writeText(token ?? (await api.browserToken()));
                      notify("Pairing token copied");
                    })
                  }
                >
                  <Copy className="size-4" />
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  aria-label="Generate new token"
                  title="Generate a new token"
                  onClick={() =>
                    void run(async () => {
                      setToken(await api.rotateBrowserToken());
                      notify("New pairing token generated");
                    })
                  }
                >
                  <RefreshCw className="size-4" />
                </button>
              </div>
            </div>
          )}
        </div>
      ) : (
        <p className="text-xs text-faint">Off. When on, VORTEX listens only on this computer and requires a pairing token.</p>
      )}
    </Panel>
  );
}
