import { Archive, File, FileText, Film, Folder, Image, Music, Package, type LucideIcon } from "lucide-react";
import type { Category } from "@/types";

const ICONS: Record<string, LucideIcon> = {
  film: Film,
  music: Music,
  image: Image,
  "file-text": FileText,
  archive: Archive,
  package: Package,
  folder: Folder,
};

export function categoryIcon(icon: string): LucideIcon {
  return ICONS[icon] ?? Folder;
}

export function FileIcon({ category }: { category?: Category }) {
  const Icon = category ? categoryIcon(category.icon) : File;
  const color = category?.color ?? "#8b93a7";
  return (
    <div
      className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-line"
      style={{ backgroundColor: `${color}14`, color }}
    >
      <Icon className="size-[18px]" strokeWidth={1.75} />
    </div>
  );
}
