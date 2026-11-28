import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Clients from "./Clients";
import { api } from "./api";
import { client, server } from "./test/fixtures";

vi.mock("./api", () => ({
  api: { listClients: vi.fn(), backups: vi.fn(), deleteBackup: vi.fn(), rollback: vi.fn(), drift: vi.fn(), preview: vi.fn(), apply: vi.fn(), importExternal: vi.fn() },
}));

const mocked = vi.mocked(api);
const backup = { id: "b1", clientId: "cursor", path: "/home/test/.cursor/mcp.json", createdAt: "2026-01-01T00:00:00Z", existed: true };

beforeEach(() => {
  mocked.listClients.mockResolvedValue([client()]);
  mocked.backups.mockResolvedValue([backup]);
});
afterEach(cleanup);

describe("Clients backups", () => {
  it("deletes a backup only after confirmation in the app", async () => {
    mocked.deleteBackup.mockResolvedValue(true);
    render(<Clients servers={[]} onError={vi.fn()} />);
    const remove = await screen.findByRole("button", { name: /Delete backup of/ });
    await userEvent.click(remove);
    const dialog = screen.getByRole("alertdialog", { name: "Delete this backup?" });
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(mocked.deleteBackup).not.toHaveBeenCalled();
    await userEvent.click(remove);
    await userEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(mocked.deleteBackup).toHaveBeenCalledWith("b1"));
  });

  it("rolls back after confirmation in the app", async () => {
    mocked.rollback.mockResolvedValue("/home/test/.cursor/mcp.json");
    render(<Clients servers={[]} onError={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: "Rollback" }));
    await userEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Restore" }));
    await waitFor(() => expect(mocked.rollback).toHaveBeenCalledWith("b1"));
  });
});

describe("Clients drift", () => {
  it("reapplies only after showing the diff", async () => {
    const preview = { id: "p1", target: { clientId: "cursor", scope: "user" as const }, path: "/home/test/.cursor/mcp.json", before: "", after: "{}", diff: "+  \"fixture\": {}", fingerprint: "f", existed: true };
    mocked.drift.mockResolvedValue({ clientId: "cursor", path: preview.path, drifted: true, configured: true });
    mocked.preview.mockResolvedValue([preview]);
    mocked.apply.mockResolvedValue([{ clientId: "cursor", path: preview.path, success: true }]);
    render(<Clients servers={[server()]} onError={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: "Reapply managed entry" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Reapply fixture to Cursor" });
    expect(within(dialog).getByText(/"fixture": \{\}/)).toBeTruthy();
    expect(mocked.apply).not.toHaveBeenCalled();
    await userEvent.click(within(dialog).getByRole("button", { name: "Write file" }));
    await waitFor(() => expect(mocked.apply).toHaveBeenCalledWith("srv-1", [preview]));
  });
});
