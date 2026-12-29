import { describe, expect, it } from "vitest";
import type { DownloadView } from "@/types";
import { filterAndSort } from "./DownloadsPage";

const d = (filename: string, totalBytes: number, categoryId: string | null, createdAt: number) =>
  ({ filename, url: `https://x/${filename}`, totalBytes, downloadedBytes: 0, categoryId, createdAt }) as DownloadView;

describe("filterAndSort", () => {
  const list = [d("b.zip", 10, "archives", 1), d("a.mp4", 30, "video", 2), d("c", 20, null, 3)];
  it("filters by text and category", () => {
    expect(filterAndSort(list, "zip", "", "default").map((x) => x.filename)).toEqual(["b.zip"]);
    expect(filterAndSort(list, "", "video", "default").map((x) => x.filename)).toEqual(["a.mp4"]);
    expect(filterAndSort(list, "", "none", "default").map((x) => x.filename)).toEqual(["c"]);
  });
  it("sorts", () => {
    expect(filterAndSort(list, "", "", "name")[0].filename).toBe("a.mp4");
    expect(filterAndSort(list, "", "", "size")[0].filename).toBe("a.mp4");
    expect(filterAndSort(list, "", "", "newest")[0].filename).toBe("c");
  });
});
