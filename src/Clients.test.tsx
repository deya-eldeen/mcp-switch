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
  const path = "/home/test/.cursor/mcp.json";
  const drifted = {
    clientId: "cursor", path, drifted: true, configured: true,
    managedEntry: { command: "/opt/fixture", args: [] },
    externalEntry: { command: "/opt/fixture", args: ["--debug"] },
    diff: `--- written by MCP Switch\n+++ now in ${path}\n@@ -1,4 +1,6 @@\n {\n-  "args": [],\n+  "args": [\n+    "--debug"\n+  ],\n   "command": "/opt/fixture"\n }\n`,
  };

  it("shows what drifted and keeps the file's version", async () => {
    mocked.drift.mockResolvedValueOnce(drifted).mockResolvedValueOnce(drifted).mockResolvedValue({ ...drifted, drifted: false, diff: "" });
    mocked.importExternal.mockResolvedValue(server());
    render(<Clients servers={[server()]} onError={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: "External drift" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/The entry for fixture in Cursor's file was edited outside MCP Switch/)).toBeTruthy();
    const added = [...dialog.querySelectorAll(".diff-line.add")].map(line => line.textContent);
    expect(added).toContain('+    "--debug"');
    await userEvent.click(within(dialog).getByRole("button", { name: "Keep the file's version" }));
    await waitFor(() => expect(mocked.importExternal).toHaveBeenCalledWith("srv-1", { clientId: "cursor", scope: "user", profileId: undefined }));
    expect(await screen.findByRole("status")).toHaveProperty("textContent", "Updated fixture in the library from Cursor's file.");
    await waitFor(() => expect(screen.queryByRole("button", { name: "External drift" })).toBeNull());
  });

  it("restores MCP Switch's version only after showing the change", async () => {
    const preview = { id: "p1", target: { clientId: "cursor", scope: "user" as const }, path, before: "", after: "{}", diff: "-    \"--debug\"", fingerprint: "f", existed: true };
    mocked.drift.mockResolvedValue(drifted);
    mocked.preview.mockResolvedValue([preview]);
    mocked.apply.mockResolvedValue([{ clientId: "cursor", path, success: true }]);
    render(<Clients servers={[server()]} onError={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: "Review changes" }));
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Restore MCP Switch's version" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Restore fixture in Cursor" });
    expect(mocked.apply).not.toHaveBeenCalled();
    await userEvent.click(within(confirm).getByRole("button", { name: "Write file" }));
    await waitFor(() => expect(mocked.apply).toHaveBeenCalledWith("srv-1", [preview], true));
  });

  it("removes the entry again when the server had been turned off", async () => {
    mocked.drift.mockResolvedValue({ ...drifted, managedEntry: undefined });
    mocked.preview.mockResolvedValue([]);
    render(<Clients servers={[server()]} onError={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: "Review changes" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/was turned off for Cursor, but it is back/)).toBeTruthy();
    await userEvent.click(within(dialog).getByRole("button", { name: "Remove it again" }));
    await waitFor(() => expect(mocked.preview).toHaveBeenCalledWith("srv-1", [{ clientId: "cursor", scope: "user", profileId: undefined }], false));
  });
});
