import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Switch from "./Switch";
import { api } from "./api";
import { client, server } from "./test/fixtures";
import type { ConfigPreview, MatrixStatus } from "./types";

vi.mock("./api", () => ({
  api: {
    listClients: vi.fn(),
    getMatrix: vi.fn(),
    toggleClientServer: vi.fn(),
    preview: vi.fn(),
    apply: vi.fn(),
  },
}));

const mocked = vi.mocked(api);
const cursor = client();
const codex = client({ id: "codex", name: "Codex", format: "toml", path: "/home/test/.codex/config.toml" });
const fixture = server();
const http = server({
  id: "srv-2",
  name: "remote-docs",
  description: "Hosted documentation",
  transport: { type: "streamableHttp", url: "https://docs.test/mcp", headers: {} },
});

function matrix(cells: MatrixStatus["cells"], drift: MatrixStatus["drift"] = {}): MatrixStatus {
  return { cells, drift };
}

function preview(clientId: string): ConfigPreview {
  return {
    id: `p-${clientId}`,
    target: { clientId, scope: "user" },
    path: `/home/test/${clientId}`,
    before: "",
    after: "",
    diff: `--- diff for ${clientId}`,
    fingerprint: "f",
    existed: true,
  };
}

function renderSwitch(onError = vi.fn()) {
  render(<Switch servers={[fixture, http]} reload={vi.fn().mockResolvedValue(undefined)} onError={onError} />);
  return onError;
}

function cell(serverName: string, clientName: string) {
  const row = screen.getByText(serverName).closest("tr")!;
  return within(row).getByRole("switch", { name: new RegExp(`for ${clientName}`) });
}

beforeEach(() => {
  mocked.listClients.mockResolvedValue([cursor, codex]);
  mocked.getMatrix.mockResolvedValue(matrix({ "srv-1": { cursor: true, codex: false } }, { "srv-1": { cursor: true } }));
});

afterEach(cleanup);

describe("Switch matrix", () => {
  it("shows each server/client state and drift", async () => {
    renderSwitch();
    await waitFor(() => expect(cell("fixture", "Cursor").getAttribute("aria-checked")).toBe("true"));
    expect(cell("fixture", "Codex").getAttribute("aria-checked")).toBe("false");
    expect(cell("remote-docs", "Cursor").getAttribute("aria-checked")).toBe("false");
    expect(screen.getAllByText("DRIFT")).toHaveLength(1);
  });

  it("toggles one cell on", async () => {
    mocked.toggleClientServer.mockResolvedValue({ clientId: "codex", path: "", success: true });
    renderSwitch();
    await waitFor(() => expect(cell("fixture", "Codex").getAttribute("aria-checked")).toBe("false"));
    mocked.getMatrix.mockResolvedValue(matrix({ "srv-1": { cursor: true, codex: true } }));
    await userEvent.click(cell("fixture", "Codex"));
    expect(mocked.toggleClientServer).toHaveBeenCalledWith("srv-1", "codex", true);
    await waitFor(() => expect(cell("fixture", "Codex").getAttribute("aria-checked")).toBe("true"));
    expect(screen.getByText(/Enabled fixture for Codex/)).toBeTruthy();
  });

  it("reverts and reports a failed toggle", async () => {
    mocked.toggleClientServer.mockResolvedValue({ clientId: "cursor", path: "", success: false, error: "Configuration changed after preview" });
    const onError = renderSwitch();
    await waitFor(() => expect(cell("fixture", "Cursor").getAttribute("aria-checked")).toBe("true"));
    await userEvent.click(cell("fixture", "Cursor"));
    expect(mocked.toggleClientServer).toHaveBeenCalledWith("srv-1", "cursor", false);
    await waitFor(() => expect(onError).toHaveBeenCalledWith(expect.stringContaining("Configuration changed after preview")));
    expect(cell("fixture", "Cursor").getAttribute("aria-checked")).toBe("true");
  });

  it("All OFF previews and applies removal, not re-adding", async () => {
    mocked.preview.mockResolvedValue([preview("cursor"), preview("codex")]);
    mocked.apply.mockResolvedValue([
      { clientId: "cursor", path: "", success: true },
      { clientId: "codex", path: "", success: true },
    ]);
    renderSwitch();
    await waitFor(() => expect(mocked.getMatrix).toHaveBeenCalled());
    const row = screen.getByText("fixture").closest("tr")!;
    await userEvent.click(within(row).getByRole("button", { name: "All OFF" }));
    await waitFor(() => expect(mocked.apply).toHaveBeenCalled());
    expect(mocked.preview).toHaveBeenCalledWith("srv-1", expect.any(Array), false);
    expect(mocked.preview.mock.calls[0][1].map(target => target.clientId)).toEqual(["cursor", "codex"]);
    expect(mocked.apply).toHaveBeenCalledWith("srv-1", expect.any(Array), false);
  });

  it("All ON reports clients that failed", async () => {
    mocked.preview.mockResolvedValue([preview("cursor"), preview("codex")]);
    mocked.apply.mockResolvedValue([
      { clientId: "cursor", path: "", success: true },
      { clientId: "codex", path: "", success: false, error: "permission denied" },
    ]);
    const onError = renderSwitch();
    await waitFor(() => expect(mocked.getMatrix).toHaveBeenCalled());
    const row = screen.getByText("fixture").closest("tr")!;
    await userEvent.click(within(row).getByRole("button", { name: "All ON" }));
    await waitFor(() => expect(onError).toHaveBeenCalledWith("codex: permission denied"));
    expect(mocked.apply).toHaveBeenCalledWith("srv-1", expect.any(Array), true);
  });

  it("diff previews the opposite of the current state", async () => {
    mocked.preview.mockResolvedValue([preview("cursor")]);
    renderSwitch();
    await waitFor(() => expect(cell("fixture", "Cursor").getAttribute("aria-checked")).toBe("true"));
    const row = screen.getByText("fixture").closest("tr")!;
    await userEvent.click(within(row).getAllByRole("button", { name: "diff" })[0]);
    expect(mocked.preview).toHaveBeenCalledWith("srv-1", [{ clientId: "cursor", scope: "user", profileId: undefined }], false);
    expect(await screen.findByText("--- diff for cursor")).toBeTruthy();
  });

  it("filters by search text and transport", async () => {
    renderSwitch();
    await waitFor(() => expect(mocked.getMatrix).toHaveBeenCalled());
    await userEvent.type(screen.getByPlaceholderText(/Filter servers/), "documentation");
    expect(screen.queryByText("fixture")).toBeNull();
    expect(screen.getByText("remote-docs")).toBeTruthy();
    await userEvent.clear(screen.getByPlaceholderText(/Filter servers/));
    await userEvent.click(screen.getByRole("button", { name: "Stdio" }));
    expect(screen.getByText("fixture")).toBeTruthy();
    expect(screen.queryByText("remote-docs")).toBeNull();
  });
});
