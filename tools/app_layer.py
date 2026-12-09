"""The app's own seams as a layer on the code graph: what the AST pass can't see.

    layer(code_nodes, root) -> {"nodes", "edges", "hyperedges", "report"}

Nodes: each Tauri command (#[tauri::command]) and each CSS variable.
Links:
  command   implemented_by   the Rust function in the graph
  UI file   calls_command    command   (invoke("name") or read("name") in TS)
  CSS file  defines_css_var  --token   and  file uses_css_var --token  (var(--token))

The report lists commands defined but not registered in generate_handler!, registered but not
defined, and not called from the UI; and CSS variables used but never declared, or declared and
never used. Standard library only.
"""
import re
from collections import defaultdict
from pathlib import Path

ORIGIN = "app-layer"
SKIP_DIRS = {"node_modules", "target", "dist", "graphify-out", "gen", "generated", ".git"}
CMD = re.compile(r"#\[tauri::command[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
CALL = re.compile(r"\b(?:invoke|read)\s*(?:<[^()]*?>)?\(\s*[\"'](\w+)[\"']")


def slug(s):
    return re.sub(r"[^0-9a-z]+", "_", s.lower()).strip("_")


def layer(code_nodes, root):
    root = Path(root)

    def files(base, exts):
        return [p for p in sorted((root / base).rglob("*"))
                if p.is_file() and p.suffix in exts and not (set(p.relative_to(root).parts) & SKIP_DIRS)]

    rel = lambda p: p.relative_to(root).as_posix()
    line_of = lambda text, at: "L%d" % (text.count("\n", 0, at) + 1)

    by_file = defaultdict(list)
    for n in code_nodes:
        by_file[n.get("source_file")].append(n)
    ids = {n["id"] for n in code_nodes}
    new_nodes, edges = {}, []

    def file_node(path):
        base = Path(path).name
        for n in by_file.get(path, []):
            if n.get("label") == base:
                return n["id"]
        nid = slug(path)
        if nid not in ids and nid not in new_nodes:
            new_nodes[nid] = {"id": nid, "label": base, "file_type": "code", "source_file": path,
                              "source_location": "L1", "_origin": ORIGIN}
        return nid

    def link(a, b, relation, src, loc):
        edges.append({"source": a, "target": b, "relation": relation, "confidence": "EXTRACTED", "confidence_score": 1.0,
                      "source_file": src, "source_location": loc, "weight": 1.0, "_origin": ORIGIN})

    def add(nid, label, src, loc, **extra):
        new_nodes[nid] = {"id": nid, "label": label, "file_type": "code", "source_file": src, "source_location": loc,
                          "_origin": ORIGIN, **extra}
        return nid

    report = []

    # ---- Tauri commands ----
    defined, registered = {}, set()
    for f in files("app/src-tauri/src", {".rs"}):
        text = f.read_text(encoding="utf8", errors="replace")
        for m in CMD.finditer(text):
            defined[m.group(1)] = (rel(f), line_of(text, m.start(1)))
        for m in re.finditer(r"generate_handler!\s*\[(.*?)\]", text, re.S):
            registered |= {x.strip().split("::")[-1] for x in re.sub(r"//[^\n]*", "", m.group(1)).split(",") if x.strip()}

    calls = defaultdict(list)
    for f in files("app/src", {".ts", ".tsx"}):
        if re.search(r"\.(test|spec)\.tsx?$", f.name):
            continue
        text = f.read_text(encoding="utf8", errors="replace")
        method = None
        for i, l in enumerate(text.split("\n"), 1):
            mm = re.match(r"^  (?:async )?(\w+)\s*[(:<]", l)
            if mm:
                method = mm.group(1)
            for m in CALL.finditer(l):
                calls[m.group(1)].append((rel(f), "L%d" % i, method))

    fn_nodes = {(n["source_file"], n["label"][:-2]): n["id"] for n in code_nodes
                if n.get("label", "").endswith("()") and str(n.get("source_file", "")).startswith("app/src-tauri/")}
    for name, (src, loc) in sorted(defined.items()):
        cid = add("tauri_command_" + name, name, src, loc, kind="tauri-command", registered=name in registered,
                  host_methods=sorted({c[2] for c in calls.get(name, []) if c[2]}))
        if (src, name) in fn_nodes:
            link(cid, fn_nodes[(src, name)], "implemented_by", src, loc)
        for f, l, _ in calls.get(name, []):
            link(file_node(f), cid, "calls_command", f, l)

    report.append("tauri commands: %d defined, %d registered, %d called from the UI"
                  % (len(defined), len(registered), len([c for c in defined if c in calls])))
    for title, names in (("defined but not registered in generate_handler!", sorted(set(defined) - registered)),
                         ("registered but not defined", sorted(registered - set(defined))),
                         ("never called from the UI", sorted(set(defined) - set(calls)))):
        if names:
            report.append("  %s (%d): %s" % (title, len(names), ", ".join(names)))

    # ---- CSS variables ----
    declared, used = defaultdict(list), defaultdict(list)
    set_in_ui = r"setProperty\(\s*[\"'](--[a-zA-Z][\w-]*)|[\"'`{ ,](--[a-zA-Z][\w-]*)[\"']?\s*:\s*[^\s/]"
    for f in files("app/src", {".css", ".ts", ".tsx"}):
        text = f.read_text(encoding="utf8", errors="replace")
        pattern = r"(?<![\w-])(--[a-zA-Z][\w-]*)\s*:" if f.suffix == ".css" else set_in_ui
        for m in re.finditer(pattern, text):
            declared[m.group(1) or m.group(2)].append((rel(f), line_of(text, m.start())))
        for m in re.finditer(r"var\(\s*(--[a-zA-Z][\w-]*)", text):
            used[m.group(1)].append((rel(f), line_of(text, m.start(1))))
    for name in sorted(set(declared) | set(used)):
        first = (declared.get(name) or used[name])[0]
        tid = add("css_var_" + slug(name), name, first[0], first[1], kind="css-variable",
                  declared=name in declared, uses=len(used.get(name, [])))
        seen = set()
        for kind, where in (("defines_css_var", declared.get(name, [])), ("uses_css_var", used.get(name, []))):
            for f, l in where:
                if (f, kind) not in seen:
                    seen.add((f, kind))
                    link(file_node(f), tid, kind, f, l)
    report.append("css variables: %d declared, %d used" % (len(declared), len(used)))
    for title, names in (("used but never declared", sorted(set(used) - set(declared))),
                         ("declared but never used", sorted(set(declared) - set(used)))):
        if names:
            report.append("  %s (%d): %s" % (title, len(names), ", ".join(names[:25]) + (" …" if len(names) > 25 else "")))

    return {"nodes": list(new_nodes.values()), "edges": edges, "hyperedges": [], "report": report}
