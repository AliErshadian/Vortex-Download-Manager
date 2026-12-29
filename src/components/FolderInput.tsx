import { FolderOpen } from "lucide-react";
import { api, errorMessage } from "@/services/api";
import { useAppStore } from "@/store/appStore";

export function FolderInput({
  value,
  onChange,
  placeholder,
  label,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  label: string;
}) {
  const notify = useAppStore((s) => s.notify);
  const browse = async () => {
    try {
      const picked = await api.pickFolder();
      if (picked) onChange(picked);
    } catch (err) {
      notify(errorMessage(err));
    }
  };
  return (
    <div className="flex gap-2">
      <input
        className="input"
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
        aria-label={label}
      />
      <button
        type="button"
        className="btn-ghost shrink-0"
        onClick={() => void browse()}
        aria-label={`Browse for ${label}`}
      >
        <FolderOpen className="size-4" />
        Browse
      </button>
    </div>
  );
}
