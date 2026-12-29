import { describe, expect, it } from "vitest";
import { formatBytes, formatDuration, formatSpeed } from "./format";

describe("format", () => {
  it("formats bytes", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(5 * 1024 ** 3)).toBe("5.0 GB");
    expect(formatBytes(null)).toBe("—");
    expect(formatSpeed(2048)).toBe("2.0 KB/s");
  });

  it("formats durations", () => {
    expect(formatDuration(42)).toBe("42s");
    expect(formatDuration(125)).toBe("2m 5s");
    expect(formatDuration(7260)).toBe("2h 1m");
    expect(formatDuration(null)).toBe("—");
  });
});
