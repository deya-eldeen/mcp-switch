import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Permissions from "./Permissions";
import { api } from "./api";
import type { ClientPermissions, ConfigPreview } from "./types";

vi.mock("./api", () => ({
  api: { listPermissions: vi.fn(), previewPermissions: vi.fn(), applyPermissions: vi.fn() },
}));

const mocked = vi.mocked(api);
const option = (value: string, label: string) => ({ value, label, description: `${label} description` });

function codex(overrides: Partial<ClientPermissions> = {}): ClientPermissions {
  return {
    target: { clientId: "codex", scope: "user" },
    name: "Codex", path: "/home/test/.codex/config.toml", exists: true, format: "toml", yolo: false, notes: [],
    fields: [
      { id: "approvalPolicy", label: "Approval policy", description: "", key: "approval_policy", kind: "choice", value: "on-request", yolo: "never", options: [option("on-request", "On request"), option("never", "Never")] },
      { id: "sandboxMode", label: "Sandbox", description: "", key: "sandbox_mode", kind: "choice", value: null, yolo: "danger-full-access", options: [option("read-only", "Read only"), option("workspace-write", "Workspace write"), option("danger-full-access", "Full access")] },
    ],
    ...overrides,
  };
}

function claude(): ClientPermissions {
  return {
    target: { clientId: "claude-code", scope: "user" },
    name: "Claude Code", path: "/home/test/.claude/settings.json", exists: false, format: "json", yolo: false, notes: [],
    fields: [
      { id: "allow", label: "Allow", description: "", key: "permissions.allow", kind: "list", value: null },
    ],
  };
}

const preview = (path: string): ConfigPreview => ({
  id: "p1", target: { clientId: "codex", scope: "user" }, path, before: "", after: "",
  diff: `--- a/${path}\n+++ b/${path}\n+approval_policy = "never"\n`, fingerprint: "f", existed: true,
});

beforeEach(() => {
  vi.resetAllMocks();
  mocked.listPermissions.mockResolvedValue([codex(), claude()]);
});
afterEach(cleanup);

describe("Permissions", () => {
  it("turns YOLO on only after reviewing the diff", async () => {
    mocked.previewPermissions.mockResolvedValue(preview("/home/test/.codex/config.toml"));
    mocked.applyPermissions.mockResolvedValue({ clientId: "codex", path: "/home/test/.codex/config.toml", success: true, backupId: "b1" });
    render(<Permissions onError={vi.fn()} />);
    const yolo = await screen.findByRole("switch", { name: "YOLO mode for Codex" });
    expect(yolo.getAttribute("aria-checked")).toBe("false");
    await userEvent.click(yolo);
    expect(yolo.getAttribute("aria-checked")).toBe("true");
    expect((screen.getByRole("combobox", { name: /Sandbox/ }) as HTMLSelectElement).value).toBe("danger-full-access");
    expect(mocked.applyPermissions).not.toHaveBeenCalled();

    const card = yolo.closest(".permission-card") as HTMLElement;
    await userEvent.click(within(card).getByRole("button", { name: "Review changes" }));
    const change = { target: { clientId: "codex", scope: "user" }, values: { approvalPolicy: "never", sandboxMode: "danger-full-access" } };
    expect(mocked.previewPermissions).toHaveBeenCalledWith(change);
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("alert").textContent).toContain("act without asking");
    expect(dialog.textContent).toContain('+approval_policy = "never"');

    mocked.listPermissions.mockResolvedValue([codex({ yolo: true }), claude()]);
    await userEvent.click(within(dialog).getByRole("button", { name: "Turn on YOLO mode" }));
    await waitFor(() => expect(mocked.applyPermissions).toHaveBeenCalledWith(change, preview("/home/test/.codex/config.toml")));
    expect(await screen.findByText("YOLO on")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("sends list rules trimmed and lets a draft be discarded", async () => {
    mocked.previewPermissions.mockResolvedValue(preview("/home/test/.claude/settings.json"));
    render(<Permissions onError={vi.fn()} />);
    const rules = await screen.findByRole("textbox", { name: /Allow/ });
    const card = rules.closest(".permission-card") as HTMLElement;
    expect(within(card).queryByRole("switch")).toBeNull();
    const review = within(card).getByRole("button", { name: "Review changes" });
    expect((review as HTMLButtonElement).disabled).toBe(true);

    await userEvent.type(rules, "  Bash(ls *) {enter}{enter}mcp__github__*");
    await userEvent.click(review);
    expect(mocked.previewPermissions).toHaveBeenCalledWith({
      target: { clientId: "claude-code", scope: "user" },
      values: { allow: ["Bash(ls *)", "mcp__github__*"] },
    });
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));
    await userEvent.click(within(card).getByRole("button", { name: "Discard" }));
    expect((rules as HTMLTextAreaElement).value).toBe("");
    expect((review as HTMLButtonElement).disabled).toBe(true);
  });

  it("reports a failed write and keeps the draft", async () => {
    const onError = vi.fn();
    mocked.previewPermissions.mockResolvedValue(preview("/home/test/.codex/config.toml"));
    mocked.applyPermissions.mockResolvedValue({ clientId: "codex", path: "/home/test/.codex/config.toml", success: false, error: "disk full" });
    render(<Permissions onError={onError} />);
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: /Approval policy/ }), "never");
    const card = screen.getByRole("combobox", { name: /Approval policy/ }).closest(".permission-card") as HTMLElement;
    await userEvent.click(within(card).getByRole("button", { name: "Review changes" }));
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(onError).toHaveBeenCalledWith(expect.stringContaining("disk full")));
    expect(within(card).getByText("Unsaved")).toBeTruthy();
  });

  it("loads per-project settings only for an entered folder", async () => {
    render(<Permissions onError={vi.fn()} />);
    await screen.findByText("Codex");
    mocked.listPermissions.mockResolvedValue([]);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: /Settings for/ }), "workspace");
    expect(screen.queryByText("Codex")).toBeNull();
    await userEvent.type(screen.getByRole("textbox", { name: /Project folder/ }), "/work/app");
    await userEvent.click(screen.getByRole("button", { name: "Load" }));
    await waitFor(() => expect(mocked.listPermissions).toHaveBeenLastCalledWith("/work/app"));
  });
});
