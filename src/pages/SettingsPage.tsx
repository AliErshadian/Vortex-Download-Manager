import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { KeyRound, Save, ShieldCheck } from "lucide-react";
import { BrowserSettings } from "@/components/BrowserSettings";
import { FolderInput } from "@/components/FolderInput";
import { ErrorBanner, Loading, Panel, Toggle } from "@/components/ui";
import { useQuery } from "@/hooks/useQuery";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";
import type { AppSettings, DuplicatePolicy } from "@/types";

interface Form {
  downloadDir: string;
  maxConcurrentDownloads: string;
  connectionsPerDownload: string;
  speedLimitKb: string;
  maxRetries: string;
  proxyEnabled: boolean;
  proxyUrl: string;
  proxyUser: string;
  extra: AppSettings;
}

function toForm(s: AppSettings): Form {
  return {
    downloadDir: s.downloadDir,
    maxConcurrentDownloads: String(s.maxConcurrentDownloads),
    connectionsPerDownload: String(s.connectionsPerDownload),
    speedLimitKb: String(Math.round(s.speedLimit / 1024)),
    maxRetries: String(s.maxRetries),
    proxyEnabled: s.proxy != null,
    proxyUrl: s.proxy?.url ?? "",
    proxyUser: s.proxy?.username ?? "",
    extra: s,
  };
}

function fromForm(f: Form): AppSettings {
  const int = (v: string) => Math.max(0, Math.trunc(Number(v) || 0));
  return {
    ...f.extra,
    browserPort: int(String(f.extra.browserPort)),
    downloadDir: f.downloadDir,
    maxConcurrentDownloads: int(f.maxConcurrentDownloads),
    connectionsPerDownload: int(f.connectionsPerDownload),
    speedLimit: int(f.speedLimitKb) * 1024,
    maxRetries: int(f.maxRetries),
    proxy: f.proxyEnabled ? { url: f.proxyUrl, username: f.proxyUser || null } : null,
  };
}

export function SettingsPage() {
  const notify = useAppStore((s) => s.notify);
  const query = useQuery(api.settings, []);
  const [form, setForm] = useState<Form | null>(null);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (query.data) setForm(toForm(query.data.settings));
  }, [query.data]);

  if (query.error) return <ErrorBanner message={query.error} onRetry={query.reload} />;
  if (!form || !query.data) return <Loading />;

  const set = <K extends keyof Form>(key: K, value: Form[K]) => setForm({ ...form, [key]: value });
  const setExtra = <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => setForm({ ...form, extra: { ...form.extra, [key]: value } });
  const x = form.extra;

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      let view = await api.updateSettings(fromForm(form));
      if (password) {
        view = await api.setProxyPassword(password);
        setPassword("");
      }
      query.setData(view);
      notify("Settings saved");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const clearPassword = async () => {
    try {
      query.setData(await api.setProxyPassword(null));
      notify("Proxy password removed");
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <form onSubmit={save} className="max-w-3xl space-y-5">
      {error && <ErrorBanner message={error} />}
      <Panel title="Storage" subtitle="Where new downloads are saved">
        <div className="space-y-4">
          <div className="space-y-1.5">
            <span className="label">Download folder</span>
            <FolderInput label="Download folder" value={form.downloadDir} onChange={(v) => set("downloadDir", v)} />
          </div>
          <div className="space-y-1.5">
            <span className="flex justify-between">
              <span className="label">Temporary files folder</span>
              <span className="text-[11px] text-faint">Applies to new downloads</span>
            </span>
            <FolderInput label="Temporary files folder" placeholder="Same as the download folder" value={x.tempDir} onChange={(v) => setExtra("tempDir", v)} />
          </div>
          <Toggle label="Use category folders" hint="Save files into the folder chosen for their category" checked={x.categoryFolders} onChange={(v) => setExtra("categoryFolders", v)} />
        </div>
      </Panel>

      <Panel title="Connections" subtitle="Limits applied by the download engine">
        <div className="grid gap-4 sm:grid-cols-2">
          <Row label="Simultaneous downloads" hint="1 to 20">
            <NumberInput value={form.maxConcurrentDownloads} min={1} max={20} onChange={(v) => set("maxConcurrentDownloads", v)} />
          </Row>
          <Row label="Connections per download" hint="1 to 32">
            <NumberInput value={form.connectionsPerDownload} min={1} max={32} onChange={(v) => set("connectionsPerDownload", v)} />
          </Row>
          <Row label="Total speed limit (KB/s)" hint="0 for unlimited">
            <NumberInput value={form.speedLimitKb} min={0} onChange={(v) => set("speedLimitKb", v)} />
          </Row>
          <Row label="Automatic retries" hint="0 to 20">
            <NumberInput value={form.maxRetries} min={0} max={20} onChange={(v) => set("maxRetries", v)} />
          </Row>
        </div>
      </Panel>

      <Panel title="Behavior" subtitle="How VORTEX handles downloads">
        <div className="space-y-4">
          <Toggle label="Resume interrupted downloads on startup" hint="Continue downloads that were running when VORTEX closed" checked={x.autoResume} onChange={(v) => setExtra("autoResume", v)} />
          <Toggle label="Desktop notifications" hint="Notify when a download finishes or fails" checked={x.notifications} onChange={(v) => setExtra("notifications", v)} />
          <Row label="When a link is already in the list">
            <select className="input" value={x.duplicatePolicy} onChange={(e) => setExtra("duplicatePolicy", e.target.value as DuplicatePolicy)}>
              <option value="ask">Ask before downloading again</option>
              <option value="skip">Never download duplicates</option>
              <option value="allow">Always download again</option>
            </select>
          </Row>
          <Row label="User-Agent" hint="Leave empty for the default">
            <input className="input" placeholder="VORTEX" value={x.userAgent} onChange={(e) => setExtra("userAgent", e.target.value)} />
          </Row>
        </div>
      </Panel>

      <Panel
        title="Proxy"
        subtitle="Route traffic through an HTTP or SOCKS5 proxy"
        action={
          <label className="flex cursor-pointer items-center gap-2 text-xs text-muted">
            <input type="checkbox" className="size-4 accent-accent" checked={form.proxyEnabled} onChange={(e) => set("proxyEnabled", e.target.checked)} />
            Enabled
          </label>
        }
      >
        {form.proxyEnabled ? (
          <div className="grid gap-4 sm:grid-cols-2">
            <div className="sm:col-span-2">
              <Row label="Proxy address">
                <input className="input" placeholder="http://127.0.0.1:8080" value={form.proxyUrl} onChange={(e) => set("proxyUrl", e.target.value)} />
              </Row>
            </div>
            <Row label="Username">
              <input className="input" autoComplete="off" value={form.proxyUser} onChange={(e) => set("proxyUser", e.target.value)} />
            </Row>
            <Row label="Password" hint={query.data.hasProxyPassword ? "A password is stored encrypted" : "Stored encrypted"}>
              <input
                className="input"
                type="password"
                autoComplete="new-password"
                placeholder={query.data.hasProxyPassword ? "••••••••" : ""}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
            </Row>
            {query.data.hasProxyPassword && (
              <button type="button" className="btn-ghost justify-self-start" onClick={() => void clearPassword()}>
                <KeyRound className="size-4" />
                Remove stored password
              </button>
            )}
          </div>
        ) : (
          <p className="text-xs text-faint">Using the system network configuration.</p>
        )}
      </Panel>

      <BrowserSettings
        enabled={x.browserIntegration}
        port={x.browserPort}
        autoAccept={x.browserAutoAccept}
        saved={query.data.settings}
        onEnabled={(v) => setExtra("browserIntegration", v)}
        onPort={(v) => setExtra("browserPort", v)}
        onAutoAccept={(v) => setExtra("browserAutoAccept", v)}
      />

      <div className="sticky bottom-0 -mx-2 flex items-center justify-between bg-canvas/90 px-2 py-3 backdrop-blur">
        <p className="flex items-center gap-2 text-xs text-faint">
          <ShieldCheck className="size-4" />
          Credentials are encrypted before they are saved.
        </p>
        <button className="btn-primary" disabled={busy}>
          <Save className="size-4" />
          Save changes
        </button>
      </div>
    </form>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="block space-y-1.5">
      <span className="flex items-baseline justify-between">
        <span className="label">{label}</span>
        {hint && <span className="text-[11px] text-faint">{hint}</span>}
      </span>
      {children}
    </label>
  );
}

function NumberInput({ value, min, max, onChange }: { value: string; min: number; max?: number; onChange: (v: string) => void }) {
  return <input className="input tabular" type="number" min={min} max={max} value={value} onChange={(e) => onChange(e.target.value)} />;
}
