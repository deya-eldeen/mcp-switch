import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Gateway from "./Gateway";
import { api } from "./api";
import { server } from "./test/fixtures";

vi.mock("./api", () => ({
  api: { gatewayClients: vi.fn(), gatewayStatus: vi.fn(), deleteGatewayClient: vi.fn() },
}));

const mocked = vi.mocked(api);
const cursor = { id: "c1", name: "Cursor", tokenReference: "secret://gateway/c1/token", allowedTools: [] };

beforeEach(() => {
  mocked.gatewayClients.mockResolvedValue([cursor]);
  mocked.gatewayStatus.mockResolvedValue({ running: false, upstreams: {}, logs: [] });
});
afterEach(cleanup);

describe("Gateway clients", () => {
  it("revokes a client only after confirmation in the app", async () => {
    mocked.deleteGatewayClient.mockResolvedValue(true);
    render(<Gateway servers={[]} onError={vi.fn()} />);
    const revoke = await screen.findByRole("button", { name: "Revoke Cursor" });
    await userEvent.click(revoke);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(mocked.deleteGatewayClient).not.toHaveBeenCalled();
    await userEvent.click(revoke);
    await userEvent.click(within(screen.getByRole("alertdialog", { name: "Revoke Cursor?" })).getByRole("button", { name: "Revoke" }));
    await waitFor(() => expect(mocked.deleteGatewayClient).toHaveBeenCalledWith("c1"));
  });

  it("matches the backend's tool prefixes when showing upstream status", async () => {
    mocked.gatewayStatus.mockResolvedValue({ running: true, address: "127.0.0.1:8787", upstreams: { "my_server": true }, logs: [] });
    render(<Gateway servers={[server({ name: "my__server_" })]} onError={vi.fn()} />);
    expect(await screen.findByText("Gateway running")).toBeTruthy();
  });
});
