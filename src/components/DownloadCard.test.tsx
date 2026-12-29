import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DownloadView } from "@/types";
import { DownloadCard } from "./DownloadCard";

afterEach(cleanup);

const download: DownloadView = {
  id: "d1",
  url: "https://example.com/file.zip",
  filename: "file.zip",
  saveDir: "/tmp",
  status: "paused",
  totalBytes: 2048,
  downloadedBytes: 1024,
  progress: 0.5,
  speed: 0,
  etaSeconds: null,
  activeConnections: 0,
  maxConnections: 1,
  segments: [],
  priority: 0,
  retryCount: 0,
  sha256: null,
  sha256Verified: false,
  detectedType: null,
  contentType: null,
  categoryId: null,
  errorMessage: null,
  createdAt: 0,
  updatedAt: 0,
  completedAt: null,
};

describe("DownloadCard", () => {
  it("shows progress and wires supported actions", () => {
    const actions = { cancel: vi.fn(), openFile: vi.fn(), openFolder: vi.fn(), pause: vi.fn(), resume: vi.fn(), setPriority: vi.fn(), move: vi.fn(), remove: vi.fn() };
    render(<DownloadCard download={download} actions={actions} />);
    expect(screen.getByText("50%")).toBeTruthy();
    expect(screen.getByText("0 connections")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Resume"));
    expect(actions.resume).toHaveBeenCalledWith("d1");
    expect((screen.getByLabelText("Open file") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByLabelText("Cancel"));
    fireEvent.click(screen.getByLabelText("Open folder"));
    expect(actions.cancel).toHaveBeenCalledWith("d1");
    expect(actions.openFolder).toHaveBeenCalledWith("d1");
  });
});
