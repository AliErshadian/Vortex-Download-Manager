import { useState } from "react";
import { api, errorMessage } from "@/services/api";
import { formatDateTime } from "@/services/format";
import type { ChecksumResult, DownloadView } from "@/types";

export function DownloadDetails({ download: d }: { download: DownloadView }) {
  const [expected, setExpected] = useState("");
  const [result, setResult] = useState<ChecksumResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const verify = async () => {
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      setResult(await api.verifyChecksum(d.id, expected.trim() || null));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const rows: [string, string][] = [
    ["Saved in", d.saveDir],
    ["Detected type", d.detectedType ? d.detectedType.toUpperCase() : "—"],
    ["Content type", d.contentType ?? "—"],
    ["Connections allowed", String(d.maxConnections)],
    ["Retries", String(d.retryCount)],
    ["Added", formatDateTime(d.createdAt)],
  ];
  if (d.completedAt) rows.push(["Completed", formatDateTime(d.completedAt)]);

  return (
    <div className="mt-3 animate-fade-in rounded-xl border border-line bg-canvas/60 p-3 text-xs">
      <dl className="grid gap-x-6 gap-y-2 sm:grid-cols-2">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-3">
            <dt className="text-faint">{k}</dt>
            <dd className="truncate text-ink" title={v}>
              {v}
            </dd>
          </div>
        ))}
      </dl>
      {d.sha256 && (
        <div className="mt-3 border-t border-line pt-3">
          <p className="text-faint">SHA-256</p>
          <p className="mt-0.5 font-mono break-all text-ink select-all">{d.sha256}</p>
          <div className="mt-2 flex gap-2">
            <input
              className="input h-8 font-mono text-xs"
              placeholder="Compare with a checksum"
              value={expected}
              onChange={(e) => setExpected(e.target.value)}
              aria-label="Expected checksum"
            />
            <button className="btn-ghost h-8" onClick={() => void verify()} disabled={busy}>
              Verify
            </button>
          </div>
          {result && (
            <p className={`mt-2 ${result.matches ? "text-success" : "text-danger"}`}>
              {result.matches ? "Checksum matches." : `Checksum does not match. File is ${result.sha256}`}
            </p>
          )}
          {error && <p className="mt-2 text-danger">{error}</p>}
        </div>
      )}
    </div>
  );
}
