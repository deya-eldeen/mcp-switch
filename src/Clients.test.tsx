import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Clients from "./Clients";
import { api } from "./api";
import { client } from "./test/fixtures";

vi.mock("./api", () => ({
  api: { listClients: vi.fn(), backups: vi.fn(), deleteBackup: vi.fn(), rollback: vi.fn(), drift: vi.fn() },
}));

const mocked = vi.mocked(api);
const backup = { id: "b1", clientId: "cursor", path: "/home/test/.cursor/mcp.json", createdAt: "2026-01-01T00:00:00Z", existed: true };

beforeEach(() => {
  mocked.listClients.mockResolvedValue([client()]);
  mocked.backups.mockResolvedValue([backup]);
});
afterEach(cleanup);

describe("Clients backups", () => {
  it("deletes a backup only after confirmation", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValueOnce(true);
    mocked.deleteBackup.mockResolvedValue(true);
    render(<Clients servers={[]} onError={vi.fn()} />);
    const remove = await screen.findByRole("button", { name: /Delete backup of/ });
    await userEvent.click(remove);
    expect(mocked.deleteBackup).not.toHaveBeenCalled();
    await userEvent.click(remove);
    expect(confirm).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(mocked.deleteBackup).toHaveBeenCalledWith("b1"));
  });

  it("rolls back after confirmation", async () => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
    mocked.rollback.mockResolvedValue("/home/test/.cursor/mcp.json");
    render(<Clients servers={[]} onError={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: "Rollback" }));
    await waitFor(() => expect(mocked.rollback).toHaveBeenCalledWith("b1"));
  });
});
