import { useState } from "react";
import { Globe, LoaderCircle } from "lucide-react";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";

export function BrowserRequestDialog() {
  const requests = useAppStore((s) => s.browserRequests);
  const reload = useAppStore((s) => s.loadBrowserRequests);
  const notify = useAppStore((s) => s.notify);
  const [busy, setBusy] = useState(false);
  const req = requests[0];
  if (!req) return null;

  const resolve = async (accept: boolean) => {
    setBusy(true);
    try {
      await api.resolveBrowserRequest(req.id, accept);
      if (accept) notify("Browser download added");
    } catch (err) {
      notify(errorMessage(err));
    } finally {
      setBusy(false);
      await reload();
    }
  };

  return (
    <div className="fixed inset-0 z-[60] flex items-center justify-center bg-black/60 px-4 backdrop-blur-sm">
      <div role="alertdialog" aria-modal="true" aria-labelledby="browser-title" className="panel w-full max-w-lg animate-fade-in p-6">
        <div className="flex items-center gap-3">
          <div className="flex size-10 items-center justify-center rounded-xl bg-accent/10 text-accent">
            <Globe className="size-5" />
          </div>
          <div>
            <h2 id="browser-title" className="text-base font-semibold">
              Download from your browser?
            </h2>
            <p className="text-xs text-muted">
              Requested by {req.origin}
              {requests.length > 1 ? ` · ${requests.length - 1} more waiting` : ""}
            </p>
          </div>
        </div>
        <dl className="mt-4 space-y-2 rounded-xl border border-line bg-canvas p-3 text-xs">
          <div>
            <dt className="text-faint">Link</dt>
            <dd className="break-all">{req.url}</dd>
          </div>
          {req.filename && (
            <div>
              <dt className="text-faint">File name</dt>
              <dd>{req.filename}</dd>
            </div>
          )}
          {req.referer && (
            <div>
              <dt className="text-faint">From page</dt>
              <dd className="break-all">{req.referer}</dd>
            </div>
          )}
          {req.hasCookies && <p className="text-muted">Includes your browser cookies for this site.</p>}
        </dl>
        <div className="mt-5 flex justify-end gap-2">
          <button className="btn-ghost" disabled={busy} onClick={() => void resolve(false)}>
            Dismiss
          </button>
          <button className="btn-primary" disabled={busy} onClick={() => void resolve(true)}>
            {busy && <LoaderCircle className="size-4 animate-spin" />}
            Download
          </button>
        </div>
      </div>
    </div>
  );
}
