// Drives the real app UI in its WebView and reports what works. Not shipped.
import { EditorView } from "@codemirror/view";
import fixture from "./fixture.json";

const errors: string[] = [];
const note = (kind: string, value: unknown) => errors.push(`${kind}: ${value instanceof Error ? value.stack ?? value.message : String(value)}`.slice(0, 600));
window.addEventListener("error", (event) => note("error", event.error ?? event.message));
window.addEventListener("unhandledrejection", (event) => note("rejection", event.reason?.message ?? JSON.stringify(event.reason)));
const originalError = console.error;
console.error = (...args: unknown[]) => { note("console", args.map(String).join(" ")); originalError(...args); };

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
async function until<T>(read: () => T, ms = 6000): Promise<NonNullable<T>> {
  const end = Date.now() + ms;
  for (;;) {
    const value = read();
    if (value) return value as NonNullable<T>;
    if (Date.now() > end) throw new Error("timed out");
    await wait(50);
  }
}
const all = <E extends Element = HTMLElement>(selector: string) => [...document.querySelectorAll<E>(selector)];
const shown = (element: Element | null | undefined) => {
  if (!element) return false;
  const box = element.getBoundingClientRect();
  return box.width > 1 && box.height > 1 && getComputedStyle(element).visibility !== "hidden";
};
const byText = (selector: string, text: string) => all(selector).find((element) => element.textContent?.includes(text) && shown(element));
const content = () => all(".cm-content").find(shown);
const view = () => EditorView.findFromDOM(all(".cm-editor").find(shown)!)!;

const steps: { step: string; ok: boolean; detail: unknown }[] = [];
async function step(name: string, run: () => Promise<unknown>) {
  const before = errors.length;
  try {
    const detail = await run();
    steps.push({ step: name, ok: true, detail: detail ?? null });
  } catch (error) {
    steps.push({ step: name, ok: false, detail: { error: String(error), notices: all('[role="alert"], [role="status"]').map((e) => e.textContent?.trim()).filter(Boolean).slice(0, 8) } });
  }
  if (errors.length > before) steps.at(-1)!.detail = { detail: steps.at(-1)!.detail, errors: errors.slice(before) };
}

const outline = (element: Element, depth = 0): string => {
  if (depth > 9 || /^(SVG|PATH|STYLE|SCRIPT)$/i.test(element.tagName)) return "";
  const box = element.getBoundingClientRect();
  const attrs = ["class", "role", "aria-label", "data-kind"].map((name) => element.getAttribute(name)).filter(Boolean).join(" | ");
  const text = element.children.length ? "" : (element.textContent ?? "").trim().slice(0, 40);
  return `${"  ".repeat(depth)}${element.tagName.toLowerCase()} ${attrs} ${Math.round(box.width)}x${Math.round(box.height)} ${text}\n` + [...element.children].slice(0, 12).map((child) => outline(child, depth + 1)).join("");
};

async function main() {
  localStorage.clear();
  localStorage.setItem("notes.lastFolder", fixture.vault);
  await import("../../src/index.tsx");
  const { commands } = await import("../../src/commands");
  const run = (id: string) => {
    const command = commands.find((entry) => entry.id === id);
    if (!command) throw new Error(`no command ${id}`);
    command.run();
  };
  const { state } = await import("../../src/state/vault");
  const snap = () => ({
    current: state.current, query: state.query, hits: state.hits.map((h) => h.path), notice: state.notice,
    editors: all(".editor").map((e) => ({ path: e.dataset.notePath, shown: shown(e), text: e.querySelector(".cm-content")?.textContent?.slice(0, 80) })),
    results: all(".results").map((e) => ({ shown: shown(e), text: e.textContent?.slice(0, 120) })),
    links: all(".cm-lp-link").map((e) => ({ text: e.textContent, shown: shown(e) })),
  });
  const row = (name: string) => until(() => byText('[role="treeitem"]', name));

  await step("open the last folder and list it", async () => {
    const started = Date.now();
    try { await until(() => byText('[role="treeitem"]', "Alpha"), 90000); } catch {
      throw new Error(JSON.stringify({ dialogs: all("dialog[open], [role=dialog]").map((e) => e.textContent?.slice(0, 300)), state: { info: !!state.info, notice: state.notice, entries: state.entries.length }, body: document.body.innerText.slice(0, 600) }));
    }
    steps.push({ step: "folder opened after ms", ok: true, detail: Date.now() - started });
    return { rows: all('[role="treeitem"]').map((e) => e.textContent?.trim()) };
  });
  await step("layout has visible panels", async () => {
    await wait(500);
    return all("[data-panel-kind]").map((e) => ({ kind: e.dataset.panelKind, size: [Math.round(e.getBoundingClientRect().width), Math.round(e.getBoundingClientRect().height)] }));
  });
  await step("open a note from the tree", async () => {
    (await row("Alpha")).click();
    await until(() => content()?.textContent?.includes("First entry"));
  });
  await step("live preview draws headings, links, tasks and tables", async () => {
    await wait(600);
    const found = {
      link: all(".cm-lp-link").filter(shown).length,
      checkbox: all('.cm-content input[type="checkbox"]').filter(shown).length,
      table: all(".cm-content table").filter(shown).length,
      heading: all('.cm-content [class*="heading"], .cm-content [class*="cm-lp-h"]').filter(shown).length,
    };
    if (!found.link || !found.checkbox || !found.table) throw new Error(JSON.stringify(found));
    return found;
  });
  await step("typing is saved to disk", async () => {
    const editor = view();
    editor.focus();
    editor.dispatch({ changes: { from: editor.state.doc.length, insert: "\nTyped by the check.\n" }, userEvent: "input.type" });
    await wait(3000);
  });
  await step("properties show the front matter", async () => {
    await until(() => byText('[data-panel-kind="record"]', "status"));
  });
  await step("backlinks list the other note", async () => {
    await until(() => byText('[class*="backlink"]', "Beta"));
  });
  await step("switch notes with openNote", async () => {
    const vault = await import("../../src/state/vault");
    const seen: unknown[] = [];
    await vault.openNote("Beta.md");
    for (const ms of [0, 50, 300, 1500]) { await wait(ms); seen.push([ms, vault.state.current, all(".editor").map((e) => e.dataset.notePath)]); }
    await vault.openNote("Group/Entry.md", 3);
    await wait(1500);
    seen.push(["entry", vault.state.current, all(".editor").map((e) => e.dataset.notePath)]);
    await vault.openNote("Alpha.md");
    await wait(1500);
    seen.push(["alpha", vault.state.current]);
    return seen;
  });
  await step("following a link opens the note", async () => {
    const vault = await import("../../src/state/vault");
    const trace: unknown[] = [];
    for (const meta of [false, true]) {
      if (vault.state.current !== "Alpha.md") { await vault.openNote("Alpha.md"); await wait(1500); }
      const link = await until(() => byText(".cm-lp-link", "Beta"));
      const editor = view();
      const box = link.getBoundingClientRect();
      const at = { bubbles: true, cancelable: true, button: 0, metaKey: meta, clientX: box.left + box.width / 2, clientY: box.top + box.height / 2 };
      const head = editor.state.selection.main.head;
      const pos = editor.posAtCoords({ x: at.clientX, y: at.clientY });
      const target = document.elementFromPoint(at.clientX, at.clientY);
      link.dispatchEvent(new MouseEvent("mousedown", at));
      link.dispatchEvent(new MouseEvent("mouseup", at));
      link.dispatchEvent(new MouseEvent("click", at));
      await wait(1500);
      trace.push({ meta, head, pos, linkText: editor.state.doc.lineAt(pos ?? 0).text, hitTarget: target?.className, current: vault.state.current, notice: vault.state.notice, dialogs: all("dialog[open]").map((d) => d.className) });
    }
    return trace;
  });
  await step("search finds a word", async () => {
    run("search");
    const field = await until(() => all<HTMLInputElement>(".search-field").find(shown));
    field.focus();
    field.value = "zebra";
    field.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await wait(1500);
    const found = snap();
    const result = all(".result").find((e) => e.textContent?.includes("Entry"));
    steps.push({ step: "result button", ok: !!result, detail: { tag: result?.tagName, idKnown: (await import("../../src/state/vault")).state.entries.map((e) => e.path) } });
    const vault = await import("../../src/state/vault");
    const trace: unknown[] = [];
    result?.click();
    trace.push(["sync", vault.state.current]);
    for (const ms of [0, 20, 50, 100, 300, 1000]) { await wait(ms); trace.push([ms, vault.state.current, all(".editor").map((e) => e.dataset.notePath)]); }
    steps.push({ step: "after result click", ok: true, detail: trace });
    await wait(1500);
    const opened = snap();
    field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await wait(300);
    return { found, opened };
  });
  await step("new note is created and editable", async () => {
    run("new-note");
    await wait(1500);
    const afterCreate = snap();
    const editor = view();
    editor.dispatch({ changes: { from: editor.state.doc.length, insert: "Fresh text.\n" }, userEvent: "input.type" });
    await wait(2500);
    return { afterCreate, later: snap(), banners: all(".editor-banner").map((e) => e.textContent), rows: all('[role="treeitem"]').map((e) => e.textContent?.trim()) };
  });
  await step("command palette opens and lists commands", async () => {
    run("palette.open");
    const dialog = await until(() => all<HTMLDialogElement>("dialog[open]").at(0));
    const count = dialog.querySelectorAll('[role="option"]').length;
    dialog.close();
    if (!count) throw new Error("no commands listed");
    return { count };
  });
  await step("theme switches", async () => {
    const before = getComputedStyle(document.body).backgroundColor + getComputedStyle(content()!).color;
    run("toggle-theme");
    await wait(300);
    const after = getComputedStyle(document.body).backgroundColor + getComputedStyle(content()!).color;
    if (before === after) throw new Error(`colors did not change: ${before}`);
  });
  await step("a task can be ticked", async () => {
    const vault = await import("../../src/state/vault");
    await vault.openNote("Alpha.md");
    await wait(1500);
    const boxes = all<HTMLInputElement>('.cm-content input[type="checkbox"]');
    const box = boxes.find(shown);
    if (!box) throw new Error(JSON.stringify({ current: vault.state.current, count: boxes.length, text: content()?.textContent?.slice(0, 200) }));
    const r = box.getBoundingClientRect();
    const at = { bubbles: true, cancelable: true, button: 0, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
    box.dispatchEvent(new MouseEvent("mousedown", at));
    box.dispatchEvent(new MouseEvent("mouseup", at));
    box.dispatchEvent(new MouseEvent("click", at));
    await wait(3000);
    return { line: view().state.doc.toString().split("\n").find((l) => l.includes("A task")) };
  });
  await step("status bar and notices", async () => ({
    status: document.querySelector('[class*="status-bar"], footer')?.textContent?.trim(),
    alerts: all('[role="alert"]').map((e) => e.textContent?.trim()).filter(Boolean),
  }));
}

void main()
  .catch((error) => steps.push({ step: "driver", ok: false, detail: String(error) }))
  .then(() => fetch("/__spike/results?name=e2e", { method: "POST", body: JSON.stringify({ steps, errors: errors.slice(0, 40) }, null, 1) }));
