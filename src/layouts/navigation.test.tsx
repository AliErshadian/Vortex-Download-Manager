import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useAppStore } from "@/store/appStore";
import { Header } from "./Header";
import { NAV_ITEMS } from "./navigation";
import { Sidebar } from "./Sidebar";

afterEach(cleanup);

describe("navigation", () => {
  it("lists every section and switches pages", () => {
    render(
      <>
        <Sidebar />
        <Header onAdd={() => {}} />
      </>,
    );
    expect(NAV_ITEMS.map((i) => i.label)).toEqual([
      "Dashboard",
      "All Downloads",
      "Active",
      "Queued",
      "Completed",
      "Failed",
      "Categories",
      "Scheduler",
      "History",
      "Settings",
    ]);
    fireEvent.click(screen.getByTitle("Settings"));
    expect(useAppStore.getState().page).toBe("settings");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Settings");
    expect(screen.getByLabelText("Current download speed 0 B/s")).toBeTruthy();
  });
});
