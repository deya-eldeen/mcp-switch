import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import About from "./About";
import { api } from "./api";
import type { AppInfo } from "./types";

vi.mock("./api", () => ({
  api: { checkForUpdate: vi.fn(), installUpdate: vi.fn(), openLogsFolder: vi.fn() },
}));

const mocked = vi.mocked(api);
const info: AppInfo = { version: "1.2.3", logDir: "/data/logs", secretsPersistent: true, updaterConfigured: true };

beforeEach(() => localStorage.clear());
afterEach(cleanup);

describe("About", () => {
  it("explains when updates are not configured and does not check", () => {
    render(<About info={{ ...info, updaterConfigured: false }} onError={vi.fn()} />);
    expect(screen.getByText(/not configured in this build/)).toBeTruthy();
    expect(mocked.checkForUpdate).not.toHaveBeenCalled();
  });

  it("checks on open and offers an available update", async () => {
    mocked.checkForUpdate.mockResolvedValue({ version: "1.3.0", notes: "Fixes" });
    mocked.installUpdate.mockResolvedValue(undefined);
    render(<About info={info} onError={vi.fn()} />);
    expect(await screen.findByText("Version 1.3.0 is available.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Install and restart" }));
    expect(mocked.installUpdate).toHaveBeenCalled();
  });

  it("respects the automatic check preference", async () => {
    localStorage.setItem("mcp-switch.autoCheckUpdates", "false");
    mocked.checkForUpdate.mockResolvedValue(null);
    render(<About info={info} onError={vi.fn()} />);
    expect(mocked.checkForUpdate).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    await waitFor(() => expect(screen.getByText("You are on the latest version.")).toBeTruthy());
  });

  it("warns when secrets cannot be persisted", () => {
    render(<About info={{ ...info, secretsPersistent: false }} onError={vi.fn()} />);
    expect(screen.getByText(/will be lost when the app quits/)).toBeTruthy();
  });

  it("shows the log folder and opens it", async () => {
    mocked.openLogsFolder.mockResolvedValue(undefined);
    render(<About info={{ ...info, updaterConfigured: false }} onError={vi.fn()} />);
    expect(screen.getByText("/data/logs")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Open logs folder" }));
    expect(mocked.openLogsFolder).toHaveBeenCalled();
  });
});
