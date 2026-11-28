import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ImportServers from "./ImportServers";
import { api } from "./api";
import { server } from "./test/fixtures";
import type { ImportCandidate, ImportPreview } from "./types";

vi.mock("./api", () => ({ api: { previewImport: vi.fn(), saveServer: vi.fn() } }));

const mocked = vi.mocked(api);
const existing = server({ id: "lib-1", name: "jellyfish", createdAt: "2025-01-01T00:00:00Z" });

function candidate(overrides: Partial<ImportCandidate> & { name: string }): ImportCandidate {
  const { name, ...rest } = overrides;
  return {
    server: server({ id: `new-${name}`, name, transport: { type: "stdio", command: `/opt/${name}`, args: ["--stdio"], env: {} } }),
    source: `mcpServers.${name}`,
    warnings: [],
    identical: false,
    ...rest,
  };
}

function preview(candidates: ImportCandidate[]): ImportPreview {
  return { format: "mcpServers", formatLabel: "mcpServers config (Claude, Cursor…)", candidates };
}

function renderDialog() {
  const onImported = vi.fn();
  const onError = vi.fn();
  render(<ImportServers library={[existing]} onClose={vi.fn()} onImported={onImported} onError={onError} />);
  return { onImported, onError };
}

function paste(text = '{"mcpServers": {}}') {
  fireEvent.change(screen.getByLabelText("Configuration text"), { target: { value: text } });
}

beforeEach(() => {
  mocked.saveServer.mockImplementation(async saved => saved);
});
afterEach(cleanup);

describe("Import servers", () => {
  it("detects the format and imports new servers with their secrets", async () => {
    const github = candidate({ name: "github" });
    github.server.transport = { type: "stdio", command: "npx", args: [], env: { GITHUB_TOKEN: "ghp_x", LOG_LEVEL: "info" } };
    github.server.secretFields = ["env:GITHUB_TOKEN"];
    github.warnings = ["Created from the registry package"];
    mocked.previewImport.mockResolvedValue(preview([github, candidate({ name: "time" })]));
    const { onImported } = renderDialog();
    paste('{"mcpServers": {"github": {}}}');
    expect(await screen.findByText(/2 servers found/)).toBeTruthy();
    expect(mocked.previewImport).toHaveBeenCalledWith('{"mcpServers": {"github": {}}}');
    expect(screen.getByText("Created from the registry package")).toBeTruthy();
    // Detected secrets are pre-selected and can be changed.
    expect((screen.getByRole("checkbox", { name: "GITHUB_TOKEN" }) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(screen.getByRole("checkbox", { name: "LOG_LEVEL" }));
    await userEvent.click(screen.getByRole("button", { name: "Import 2 servers" }));
    await waitFor(() => expect(onImported).toHaveBeenCalled());
    expect(mocked.saveServer).toHaveBeenCalledTimes(2);
    expect(mocked.saveServer.mock.calls[0][0].secretFields).toEqual(["env:GITHUB_TOKEN", "env:LOG_LEVEL"]);
    expect(onImported.mock.calls[0][0].map((s: { name: string }) => s.name)).toEqual(["github", "time"]);
  });

  it("skips name conflicts by default and can replace or rename", async () => {
    mocked.previewImport.mockResolvedValue(preview([candidate({ name: "jellyfish", existingId: "lib-1" })]));
    renderDialog();
    paste();
    expect(await screen.findByText(/different configuration/)).toBeTruthy();
    const action = screen.getByRole("combobox", { name: "Action for mcpServers.jellyfish" });
    expect((action as HTMLSelectElement).value).toBe("skip");
    expect((screen.getByRole("button", { name: "Import 0 servers" }) as HTMLButtonElement).disabled).toBe(true);

    await userEvent.selectOptions(action, "add");
    expect(screen.getByText("A server with this name is already in the library")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Import 1 server" }) as HTMLButtonElement).disabled).toBe(true);
    const name = screen.getByRole("textbox", { name: "Name for mcpServers.jellyfish" });
    await userEvent.clear(name);
    await userEvent.type(name, "jellyfish-work");
    expect((screen.getByRole("button", { name: "Import 1 server" }) as HTMLButtonElement).disabled).toBe(false);

    await userEvent.selectOptions(action, "replace");
    await userEvent.click(screen.getByRole("button", { name: "Import 1 server" }));
    await waitFor(() => expect(mocked.saveServer).toHaveBeenCalled());
    const saved = mocked.saveServer.mock.calls[0][0];
    expect(saved.id).toBe("lib-1");
    expect(saved.name).toBe("jellyfish");
    expect(saved.createdAt).toBe("2025-01-01T00:00:00Z");
  });

  it("cannot import entries the parser rejected", async () => {
    mocked.previewImport.mockResolvedValue(preview([candidate({ name: "broken", error: "Entry has neither a command nor a url" })]));
    renderDialog();
    paste();
    expect(await screen.findByText(/Can't import: Entry has neither/)).toBeTruthy();
    expect((screen.getByRole("combobox", { name: "Action for mcpServers.broken" }) as HTMLSelectElement).disabled).toBe(true);
  });

  it("shows why text could not be read", async () => {
    mocked.previewImport.mockRejectedValue("Unrecognized format. Paste JSON or a Codex TOML config.");
    renderDialog();
    paste("hello");
    expect(await screen.findByText(/Unrecognized format/)).toBeTruthy();
  });

  it("loads a chosen file", async () => {
    mocked.previewImport.mockResolvedValue(preview([candidate({ name: "time" })]));
    renderDialog();
    const file = new File(['[mcp_servers.time]\ncommand = "uvx"\n'], "config.toml", { type: "application/toml" });
    await userEvent.upload(screen.getByLabelText("Configuration file"), file);
    expect(await screen.findByText("Loaded config.toml")).toBeTruthy();
    await waitFor(() => expect(mocked.previewImport).toHaveBeenCalledWith('[mcp_servers.time]\ncommand = "uvx"\n'));
    expect(await screen.findByText(/1 server found/)).toBeTruthy();
  });

  it("reports servers that failed to save", async () => {
    mocked.previewImport.mockResolvedValue(preview([candidate({ name: "a" }), candidate({ name: "b" })]));
    mocked.saveServer.mockImplementation(async saved => {
      if (saved.name === "b") throw "invalid command";
      return saved;
    });
    const { onImported, onError } = renderDialog();
    paste();
    await userEvent.click(await screen.findByRole("button", { name: "Import 2 servers" }));
    await waitFor(() => expect(onError).toHaveBeenCalledWith(expect.stringContaining("b: invalid command")));
    expect(onImported.mock.calls[0][0]).toHaveLength(1);
  });
});
