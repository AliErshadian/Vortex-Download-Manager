import { useEffect, useState, type FormEvent } from "react";
import { Download, Link2, LoaderCircle, Lock, TriangleAlert, X } from "lucide-react";
import { api, errorMessage } from "@/services/api";
import { formatBytes } from "@/services/format";
import { useAppStore } from "@/store/appStore";
import type { HttpAuth, TransferPlan } from "@/types";
import { BatchForm } from "./BatchForm";
import { FolderInput } from "./FolderInput";
import { FileIcon } from "./FileIcon";
import { defaultDraft, draftToInput, ScheduleFields, type ScheduleDraft } from "./ScheduleFields";
import { ErrorBanner } from "./ui";

export function AddDownloadDialog({ onClose }: { onClose: () => void }) {
  const categories = useAppStore((s) => s.categories);
  const notify = useAppStore((s) => s.notify);
  const [url, setUrl] = useState("");
  const [filename, setFilename] = useState("");
  const [saveDir, setSaveDir] = useState("");
  const [sha256, setSha256] = useState("");
  const [connections, setConnections] = useState("");
  const [priority, setPriority] = useState(0);
  const [schedule, setSchedule] = useState<ScheduleDraft | null>(null);
  const [mode, setMode] = useState<"single" | "batch">("single");
  const [authKind, setAuthKind] = useState<"none" | "basic" | "bearer">("none");
  const [username, setUsername] = useState("");
  const [secret, setSecret] = useState("");
  const auth: HttpAuth | null =
    authKind === "basic" && username
      ? { kind: "basic", username, password: secret }
      : authKind === "bearer" && secret
        ? { kind: "bearer", token: secret }
        : null;
  const authKey = JSON.stringify(auth);
  const [plan, setPlan] = useState<TransferPlan | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Inspect the link shortly after the user stops typing.
  useEffect(() => {
    setPlan(null);
    setCheckError(null);
    setError(null);
    const value = url.trim();
    if (!value) {
      setChecking(false);
      return;
    }
    let cancelled = false;
    setChecking(true);
    const timer = setTimeout(() => {
      api
        .inspectWithAuth(value, JSON.parse(authKey) as HttpAuth | null)
        .then((p) => !cancelled && setPlan(p))
        .catch((err) => !cancelled && setCheckError(errorMessage(err)))
        .finally(() => !cancelled && setChecking(false));
    }, 500);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [url, authKey]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const created = await api.addDownload({
        url: url.trim(),
        filename: filename.trim() || null,
        saveDir: saveDir.trim() || null,
        sha256: sha256.trim() || null,
        connections: connections ? Number(connections) : null,
        priority,
        schedule: schedule ? draftToInput(schedule) : null,
        auth,
        allowDuplicate: plan?.duplicateOf != null,
      });
      notify(
        schedule
          ? `Scheduled ${created.filename}`
          : created.status === "queued"
            ? `Queued ${created.filename}`
            : `Started downloading ${created.filename}`,
      );
      onClose();
    } catch (err) {
      setError(errorMessage(err));
      setBusy(false);
    }
  };

  const category = plan ? categories.find((c) => c.id === plan.categoryId) : undefined;
  const shownError = error ?? checkError;

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/60 px-4 pt-[10vh] backdrop-blur-sm"
      onMouseDown={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="add-title"
        className="panel max-h-[85vh] w-full max-w-2xl animate-fade-in overflow-y-auto p-6"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-start justify-between">
          <div>
            <h2 id="add-title" className="text-base font-semibold">
              New download
            </h2>
            <p className="mt-1 text-xs text-muted">Paste a direct link to the file you want to download.</p>
          </div>
          <button type="button" className="icon-btn -mt-1 -mr-2" onClick={onClose} aria-label="Close">
            <X className="size-4" />
          </button>
        </div>

        <div className="mt-4 flex gap-1 rounded-lg bg-canvas p-1 text-xs" role="tablist">
          {(["single", "batch"] as const).map((m) => (
            <button
              key={m}
              type="button"
              role="tab"
              aria-selected={mode === m}
              onClick={() => setMode(m)}
              className={`flex-1 rounded-md py-1.5 font-medium transition-colors ${mode === m ? "bg-raised text-ink" : "text-muted hover:text-ink"}`}
            >
              {m === "single" ? "Single link" : "Multiple links"}
            </button>
          ))}
        </div>
        {mode === "batch" ? (
          <BatchForm onClose={onClose} />
        ) : (
          <form onSubmit={submit}>
            <div className="relative mt-4">
              <Link2 className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
              <input
                autoFocus
                className="input pr-9 pl-9"
                placeholder="https://example.com/file.zip"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                aria-label="URL"
              />
              {checking && (
                <LoaderCircle className="absolute top-1/2 right-3 size-4 -translate-y-1/2 animate-spin text-muted" />
              )}
            </div>

            <div className="mt-3">
              <label className="flex items-center gap-2 text-xs text-muted">
                <Lock className="size-3.5" />
                Authentication
                <select
                  className="rounded-md border border-line bg-canvas px-1.5 py-0.5 text-xs text-ink"
                  value={authKind}
                  onChange={(e) => {
                    setAuthKind(e.target.value as typeof authKind);
                    setSecret("");
                  }}
                >
                  <option value="none">None</option>
                  <option value="basic">Username and password</option>
                  <option value="bearer">Bearer token</option>
                </select>
              </label>
              {authKind !== "none" && (
                <div className="mt-2 flex gap-2">
                  {authKind === "basic" && (
                    <input
                      className="input"
                      placeholder="Username"
                      aria-label="Username"
                      autoComplete="off"
                      value={username}
                      onChange={(e) => setUsername(e.target.value)}
                    />
                  )}
                  <input
                    className="input"
                    type="password"
                    placeholder={authKind === "basic" ? "Password" : "Token"}
                    aria-label={authKind === "basic" ? "Password" : "Token"}
                    autoComplete="new-password"
                    value={secret}
                    onChange={(e) => setSecret(e.target.value)}
                  />
                </div>
              )}
            </div>

            {shownError && (
              <div className="mt-4">
                <ErrorBanner message={shownError} />
              </div>
            )}

            {plan && (
              <div className="mt-4 animate-fade-in space-y-4">
                <div className="rounded-xl border border-line bg-canvas p-4">
                  <div className="flex items-center gap-3">
                    <FileIcon category={category} />
                    <div className="min-w-0">
                      <p className="truncate text-[13px] font-medium">{plan.remote.filename}</p>
                      <p className="truncate text-xs text-faint">{plan.remote.contentType ?? "Unknown type"}</p>
                    </div>
                  </div>
                  <dl className="mt-4 grid grid-cols-4 gap-3 text-xs">
                    <Field
                      label="Size"
                      value={plan.remote.totalBytes == null ? "Unknown" : formatBytes(plan.remote.totalBytes)}
                    />
                    <Field label="Category" value={category?.name ?? "Uncategorized"} />
                    <Field label="Resumable" value={plan.resumable ? "Yes" : "No"} />
                    <Field label="Segments" value={String(Math.max(plan.segments.length, 1))} />
                  </dl>
                </div>
                <label className="block space-y-1.5">
                  <span className="label">File name</span>
                  <input
                    className="input"
                    placeholder={plan.filename}
                    value={filename}
                    onChange={(e) => setFilename(e.target.value)}
                  />
                </label>
                {plan.duplicateOf && (
                  <p className="flex items-center gap-2 rounded-xl border border-warning/25 bg-warning/10 px-3 py-2 text-xs text-warning">
                    <TriangleAlert className="size-4 shrink-0" />
                    This link is already in your list as {plan.duplicateOf}.
                  </p>
                )}
                <div className="space-y-1.5">
                  <span className="label">Save to</span>
                  <FolderInput label="Save to" placeholder={plan.saveDir} value={saveDir} onChange={setSaveDir} />
                </div>
                <div className="grid grid-cols-[1fr_8rem] gap-3">
                  <label className="block space-y-1.5">
                    <span className="label">SHA-256 checksum (optional)</span>
                    <input
                      className="input font-mono text-xs"
                      placeholder="Verify the file after download"
                      value={sha256}
                      onChange={(e) => setSha256(e.target.value)}
                    />
                  </label>
                  <label className="block space-y-1.5">
                    <span className="label">Connections</span>
                    <input
                      className="input tabular"
                      type="number"
                      min={1}
                      max={32}
                      placeholder="Default"
                      value={connections}
                      onChange={(e) => setConnections(e.target.value)}
                    />
                  </label>
                </div>
                <div className="flex flex-wrap items-center gap-4">
                  <label className="flex items-center gap-2">
                    <span className="label">Priority</span>
                    <select
                      className="input w-32"
                      value={priority}
                      onChange={(e) => setPriority(Number(e.target.value))}
                    >
                      <option value={1}>High</option>
                      <option value={0}>Normal</option>
                      <option value={-1}>Low</option>
                    </select>
                  </label>
                  <label className="flex cursor-pointer items-center gap-2 text-xs text-muted">
                    <input
                      type="checkbox"
                      className="size-4 accent-accent"
                      checked={schedule != null}
                      onChange={(e) => setSchedule(e.target.checked ? defaultDraft() : null)}
                    />
                    Schedule for later
                  </label>
                </div>
                {schedule && <ScheduleFields value={schedule} onChange={setSchedule} />}
              </div>
            )}

            <div className="mt-6 flex justify-end gap-2">
              <button type="button" className="btn-ghost" onClick={onClose}>
                Cancel
              </button>
              <button className="btn-primary" disabled={busy || !url.trim()}>
                {busy ? <LoaderCircle className="size-4 animate-spin" /> : <Download className="size-4" />}
                {schedule ? "Schedule" : plan?.duplicateOf ? "Download again" : "Download"}
              </button>
            </div>
          </form>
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
