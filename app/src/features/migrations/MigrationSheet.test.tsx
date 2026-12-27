// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hostMock } = vi.hoisted(() => ({
  hostMock: {
    migrationsList: vi.fn(),
    migrationPlan: vi.fn(),
    migrationApply: vi.fn(),
  },
}));
vi.mock("../../host/api/migrations", () => ({ migrationsApi: hostMock }));
const saveOpenNotes = vi.hoisted(() => vi.fn(async () => []));
vi.mock("../editor/registry", () => ({ saveOpenNotes }));
vi.mock("../../host", () => ({ host: {}, errorText: (error: unknown) => String((error as { message?: string }).message ?? error) }));

import { commands } from "../../commands";
import type { MigrationReport } from "../../host";
import { setState, state } from "../../state/vault";
import { MigrationSheet } from "./MigrationSheet";
import { setMigrationsOpen } from "./migrationsState";

const openMigrations = () => setMigrationsOpen(true);

const showModalDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "showModal");
const closeDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "close");
let root: HTMLDivElement;
let dispose: (() => void) | undefined;

const plan = (overrides: Partial<MigrationReport> = {}): MigrationReport => ({
  id: "rename-owner",
  description: "Rename owner",
  spec_hash: "hash",
  status: "planned",
  files: [{
    path: "Alpha.md",
    before_hash: "before",
    after_hash: "after",
    patches: [{ start: 4, end: 9, replacement: "group" }],
  }],
  catalog_changes: [],
  skipped: [{ path: "Beta.md", reason: "note_has_unsaved_draft" }],
  applied: [],
  ...overrides,
});

beforeEach(() => {
  root = document.createElement("div");
  document.body.append(root);
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
    configurable: true,
    value(this: HTMLDialogElement) { this.setAttribute("open", ""); },
  });
  Object.defineProperty(HTMLDialogElement.prototype, "close", {
    configurable: true,
    value(this: HTMLDialogElement) {
      this.removeAttribute("open");
      this.dispatchEvent(new Event("close"));
    },
  });
  hostMock.migrationsList.mockReset().mockResolvedValue([
    { id: "broken", description: null, applied: false, problem: "invalid migration spec" },
    { id: "rename-owner", description: "Rename owner", applied: false, problem: null },
  ]);
  hostMock.migrationPlan.mockReset();
  hostMock.migrationApply.mockReset();
  setState({ notice: null, error: null, info: { note_count: 1 } as never });
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  if (showModalDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  if (closeDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "close", closeDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  setState({ info: null });
  vi.restoreAllMocks();
});

const button = (selector: string) => root.querySelector<HTMLButtonElement>(selector)!;

describe("migration sheet", () => {
  it("shows the dry-run plan and writes only the plan the person applies", async () => {
    const reviewed = plan();
    hostMock.migrationPlan.mockResolvedValue(reviewed);
    hostMock.migrationApply.mockResolvedValue(plan({ status: "applied", applied: ["Alpha.md"], skipped: [] }));
    dispose = render(() => <MigrationSheet />, root);

    // The palette command only asks the workspace chunk to load and open the sheet.
    const asked = vi.fn();
    window.addEventListener("migrations:open", asked);
    commands.find((command) => command.id === "migration.run")!.run();
    window.removeEventListener("migrations:open", asked);
    expect(asked).toHaveBeenCalledOnce();
    openMigrations();

    await vi.waitFor(() => expect(button("[data-migration-id='rename-owner']")).not.toBeNull());
    expect(root.querySelector("dialog")!.open).toBe(true);
    expect(button("[data-migration-id='broken']").disabled).toBe(true);
    expect(root.textContent).toContain("Cannot run: invalid migration spec");

    button("[data-migration-id='rename-owner']").click();
    await vi.waitFor(() => expect(root.querySelector("[data-migration-status]")?.textContent).toContain("Nothing has been written yet"));
    expect(hostMock.migrationPlan).toHaveBeenCalledWith("rename-owner");
    expect(hostMock.migrationApply).not.toHaveBeenCalled();
    expect(root.textContent).toContain("Bytes 4–9 become group");
    expect(root.textContent).toContain("Beta.md: note_has_unsaved_draft");

    button("[data-migration-apply]").click();
    await vi.waitFor(() => expect(hostMock.migrationApply).toHaveBeenCalledWith(reviewed));
    await vi.waitFor(() => expect(root.querySelector("[data-migration-status]")?.textContent).toBe("1 file changed."));
    expect(state.notice).toBe("Migration rename-owner applied to 1 file.");
    expect(root.querySelector("[data-migration-apply]")).toBeNull();
  });

  it("saves the open notes before it plans and before it writes", async () => {
    const order: string[] = [];
    saveOpenNotes.mockImplementation(async () => (order.push("saved"), []));
    hostMock.migrationPlan.mockImplementation(async () => (order.push("plan"), plan()));
    hostMock.migrationApply.mockImplementation(async () => (order.push("apply"), plan({ status: "applied", skipped: [] })));
    dispose = render(() => <MigrationSheet />, root);
    openMigrations();
    await vi.waitFor(() => expect(button("[data-migration-id='rename-owner']")).not.toBeNull());
    button("[data-migration-id='rename-owner']").click();
    const apply = () => [...root.querySelectorAll("button")].find((b) => b.textContent === "Apply this plan")!;
    await vi.waitFor(() => expect(apply()).toBeTruthy());
    apply().click();
    await vi.waitFor(() => expect(order).toEqual(["saved", "plan", "saved", "apply"]));
  });

  it("re-plans when the vault changed after review, and never applies the old plan twice", async () => {
    const first = plan();
    const second = plan({ files: [{ ...first.files[0], before_hash: "changed" }] });
    hostMock.migrationPlan.mockResolvedValueOnce(first).mockResolvedValueOnce(second);
    hostMock.migrationApply.mockRejectedValueOnce({ code: "stale_plan", message: "changed" });
    dispose = render(() => <MigrationSheet />, root);

    openMigrations();
    await vi.waitFor(() => expect(button("[data-migration-id='rename-owner']")).not.toBeNull());
    button("[data-migration-id='rename-owner']").click();
    await vi.waitFor(() => expect(button("[data-migration-apply]")).not.toBeNull());
    button("[data-migration-apply]").click();

    await vi.waitFor(() => expect(hostMock.migrationPlan).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(root.querySelector("[role='alert']")?.textContent).toContain("review it again"));
    expect(hostMock.migrationApply).toHaveBeenCalledTimes(1);
    expect(button("[data-migration-apply]")).not.toBeNull();
  });

  it("offers no apply for an already applied migration and says when none are declared", async () => {
    hostMock.migrationPlan.mockResolvedValue(plan({ status: "already_applied", files: [], skipped: [] }));
    dispose = render(() => <MigrationSheet />, root);

    openMigrations();
    await vi.waitFor(() => expect(button("[data-migration-id='rename-owner']")).not.toBeNull());
    button("[data-migration-id='rename-owner']").click();
    await vi.waitFor(() => expect(root.textContent).toContain("already applied"));
    expect(root.querySelector("[data-migration-apply]")).toBeNull();

    hostMock.migrationsList.mockResolvedValue([]);
    button(".migration-actions button").click();
    await vi.waitFor(() => expect(root.textContent).toContain("No migrations are declared"));
  });
});
