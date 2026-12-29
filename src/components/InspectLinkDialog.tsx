import { useEffect, useState, type FormEvent } from "react";
import { Link2, LoaderCircle, X } from "lucide-react";
import { api, errorMessage } from "@/services/api";
import { formatBytes } from "@/services/format";
import { useAppStore } from "@/store/appStore";
import type { TransferPlan } from "@/types";
import { FileIcon } from "./FileIcon";
import { ErrorBanner } from "./ui";

export function InspectLinkDialog({ onClose }: { onClose: () => void }) {
  const categories = useAppStore((s) => s.categories);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [plan, setPlan] = useState<TransferPlan | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setPlan(null);
    try {
      setPlan(await api.inspectUrl(url));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const category = plan ? categories.find((c) => c.id === plan.categoryId) : undefined;

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/60 px-4 pt-[12vh] backdrop-blur-sm" onMouseDown={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="inspect-title"
        className="panel w-full max-w-lg animate-fade-in p-6"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-start justify-between">
          <div>
            <h2 id="inspect-title" className="text-base font-semibold">
              Inspect link
            </h2>
            <p className="mt-1 text-xs text-muted">Check a file's size and whether it can be resumed.</p>
          </div>
          <button className="icon-btn -mt-1 -mr-2" onClick={onClose} aria-label="Close">
            <X className="size-4" />
          </button>
        </div>
        <form onSubmit={submit} className="mt-5 flex gap-2">
          <div className="relative flex-1">
            <Link2 className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
            <input
              autoFocus
              className="input pl-9"
              placeholder="https://example.com/file.zip"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              aria-label="URL"
            />
          </div>
          <button className="btn-primary" disabled={busy || !url.trim()}>
            {busy && <LoaderCircle className="size-4 animate-spin" />}
            Inspect
          </button>
        </form>
        {error && (
          <div className="mt-4">
            <ErrorBanner message={error} />
          </div>
        )}
        {plan && (
          <div className="mt-5 animate-fade-in rounded-xl border border-line bg-canvas p-4">
            <div className="flex items-center gap-3">
              <FileIcon category={category} />
              <div className="min-w-0">
                <p className="truncate text-[13px] font-medium">{plan.filename}</p>
                <p className="truncate text-xs text-faint">{plan.saveDir}</p>
              </div>
            </div>
            <dl className="mt-4 grid grid-cols-2 gap-3 text-xs">
              <Field label="Size" value={formatBytes(plan.remote.totalBytes)} />
              <Field label="Type" value={plan.remote.contentType ?? "Unknown"} />
              <Field label="Category" value={category?.name ?? "Uncategorized"} />
              <Field label="Resumable" value={plan.resumable ? "Yes" : "No"} />
              <Field label="Segments" value={String(Math.max(plan.segments.length, 1))} />
              <Field label="Range requests" value={plan.remote.acceptRanges ? "Supported" : "Not supported"} />
            </dl>
          </div>
        )}
      </div>
    </div>
  );
}

function Field({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <dt className="text-faint">{label}</dt>
      <dd className="mt-0.5 truncate text-ink">{value}</dd>
    </div>
  );
}
