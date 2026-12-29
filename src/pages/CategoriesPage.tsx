import { useState, type FormEvent } from "react";
import { FolderInput, Plus, Trash2, X } from "lucide-react";
import { categoryIcon } from "@/components/FileIcon";
import { ErrorBanner, Panel } from "@/components/ui";
import { api, errorMessage } from "@/services/api";
import { formatBytes } from "@/services/format";
import { useAppStore } from "@/store/appStore";

const COLORS = ["#8b7cff", "#22d3ee", "#34d399", "#fbbf24", "#f472b6", "#60a5fa", "#fb923c"];

export function CategoriesPage() {
  const categories = useAppStore((s) => s.categories);
  const setCategories = useAppStore((s) => s.setCategories);
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [extensions, setExtensions] = useState("");
  const [color, setColor] = useState(COLORS[0]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const create = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      setCategories(await api.createCategory({ name, extensions: extensions.split(/[\s,]+/), color }));
      setName("");
      setExtensions("");
      setOpen(false);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (id: string) => {
    setError(null);
    try {
      setCategories(await api.deleteCategory(id));
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const chooseFolder = async (id: string) => {
    setError(null);
    try {
      const folder = await api.pickFolder();
      if (folder) setCategories(await api.setCategoryFolder(id, folder));
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const clearFolder = async (id: string) => {
    try {
      setCategories(await api.setCategoryFolder(id, null));
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <div className="space-y-5">
      <div className="flex items-center justify-between">
        <p className="text-[13px] text-muted">{categories.length} categories</p>
        <button className="btn-ghost" onClick={() => setOpen((o) => !o)}>
          <Plus className="size-4" />
          New category
        </button>
      </div>
      {error && <ErrorBanner message={error} />}
      {open && (
        <Panel title="New category" className="animate-fade-in">
          <form onSubmit={create} className="grid gap-4 md:grid-cols-[1fr_1.5fr_auto] md:items-end">
            <label className="space-y-1.5">
              <span className="label">Name</span>
              <input className="input" value={name} onChange={(e) => setName(e.target.value)} maxLength={40} required />
            </label>
            <label className="space-y-1.5">
              <span className="label">File extensions</span>
              <input className="input" placeholder="mobi, azw3" value={extensions} onChange={(e) => setExtensions(e.target.value)} />
            </label>
            <button className="btn-primary" disabled={busy || !name.trim()}>
              Create
            </button>
            <div className="flex gap-2 md:col-span-3" role="radiogroup" aria-label="Color">
              {COLORS.map((c) => (
                <button
                  type="button"
                  key={c}
                  role="radio"
                  aria-checked={c === color}
                  aria-label={c}
                  onClick={() => setColor(c)}
                  className={`size-6 rounded-full transition-transform ${c === color ? "scale-110 ring-2 ring-white/70 ring-offset-2 ring-offset-surface" : ""}`}
                  style={{ backgroundColor: c }}
                />
              ))}
            </div>
          </form>
        </Panel>
      )}
      <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
        {categories.map((c) => {
          const Icon = categoryIcon(c.icon);
          return (
            <article key={c.id} className="panel p-5 transition-colors hover:border-line-strong">
              <div className="flex items-start gap-3">
                <div className="flex size-10 items-center justify-center rounded-xl" style={{ backgroundColor: `${c.color}1a`, color: c.color }}>
                  <Icon className="size-5" strokeWidth={1.75} />
                </div>
                <div className="flex-1">
                  <h3 className="text-sm font-medium">{c.name}</h3>
                  <p className="tabular mt-0.5 text-xs text-muted">
                    {c.downloadCount} {c.downloadCount === 1 ? "file" : "files"} · {formatBytes(c.totalBytes)}
                  </p>
                </div>
                {!c.isBuiltin && (
                  <button className="icon-btn hover:text-danger" onClick={() => void remove(c.id)} aria-label={`Delete ${c.name}`}>
                    <Trash2 className="size-4" />
                  </button>
                )}
              </div>
              <div className="mt-4 flex flex-wrap gap-1.5">
                {c.extensions.map((ext) => (
                  <span key={ext} className="rounded-md border border-line bg-canvas/60 px-1.5 py-0.5 font-mono text-[11px] text-muted">
                    .{ext}
                  </span>
                ))}
                {c.extensions.length === 0 && <span className="text-xs text-faint">No extensions</span>}
              </div>
              <div className="mt-4 flex items-center gap-2 border-t border-line pt-3 text-xs">
                <FolderInput className="size-3.5 shrink-0 text-faint" />
                <span className="min-w-0 flex-1 truncate text-muted" title={c.saveDir ?? undefined}>
                  {c.saveDir ?? "Default folder"}
                </span>
                {c.saveDir && (
                  <button className="icon-btn size-6" onClick={() => void clearFolder(c.id)} aria-label={`Reset ${c.name} folder`}>
                    <X className="size-3.5" />
                  </button>
                )}
                <button className="text-accent hover:underline" onClick={() => void chooseFolder(c.id)}>
                  Change
                </button>
              </div>
            </article>
          );
        })}
      </div>
    </div>
  );
}
