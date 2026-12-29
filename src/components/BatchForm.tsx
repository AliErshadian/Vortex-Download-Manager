import { useState, type FormEvent } from "react";
import { ListPlus, LoaderCircle } from "lucide-react";
import { describeBatch } from "@/services/format";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";
import type { BatchResult } from "@/types";
import { FolderInput } from "./FolderInput";
import { ErrorBanner } from "./ui";

export function BatchForm({ onClose }: { onClose: () => void }) {
  const notify = useAppStore((s) => s.notify);
  const [text, setText] = useState("");
  const [saveDir, setSaveDir] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<BatchResult | null>(null);
  const count = text.split("\n").filter((l) => l.trim() && !l.trim().startsWith("#")).length;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const r = await api.addBatch(text, saveDir.trim() || null);
      notify(describeBatch(r));
      if (r.failed.length === 0) onClose();
      else {
        setResult(r);
        setText(r.failed.map((f) => f.url).join("\n"));
      }
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="mt-4 space-y-4">
      <label className="block space-y-1.5">
        <span className="flex justify-between">
          <span className="label">Links, one per line</span>
          <span className="text-[11px] text-faint">{count} links</span>
        </span>
        <textarea
          autoFocus
          rows={7}
          className="input h-auto py-2 font-mono text-xs"
          placeholder={"https://example.com/one.zip\nhttps://example.com/two.zip"}
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
      </label>
      <div className="space-y-1.5">
        <span className="label">Save to</span>
        <FolderInput label="Save to" placeholder="Default folder" value={saveDir} onChange={setSaveDir} />
      </div>
      {error && <ErrorBanner message={error} />}
      {result && result.failed.length > 0 && (
        <ul className="max-h-32 space-y-1 overflow-y-auto rounded-xl border border-danger/25 bg-danger/10 p-3 text-xs text-danger">
          {result.failed.map((f) => (
            <li key={f.url} className="truncate" title={`${f.url}: ${f.error}`}>
              {f.url}: {f.error}
            </li>
          ))}
        </ul>
      )}
      <div className="flex justify-end gap-2">
        <button type="button" className="btn-ghost" onClick={onClose}>
          Cancel
        </button>
        <button className="btn-primary" disabled={busy || count === 0}>
          {busy ? <LoaderCircle className="size-4 animate-spin" /> : <ListPlus className="size-4" />}
          Add {count || ""} downloads
        </button>
      </div>
    </form>
  );
}
