#!/usr/bin/env python3
"""A module's functions, types and constants, read one at a time: an MCP server on stdin/stdout
(.mcp.json), so an agent reads a file's outline, then the one symbol it needs, never the whole
file to find it. Rust (.rs) and TypeScript (.ts, .tsx), parsed with tree-sitter.

  outline      {file}            each top-level symbol and member, with its lines
  read_symbol  {name, file?}     one symbol's text with line numbers; a member as Type.name;
                                 without a file, the one module that defines it
  modules      {dir}             each module under dir (default crates) with its header's first line

As a command:
  tools/symbols.py outline <file> | read <name> [file] | modules [dir] | ranges <ext>  (text on stdin)

Needs tree_sitter, tree_sitter_rust and tree_sitter_typescript: the interpreter graphify is
installed with has them (tools/python.mjs finds it).
"""
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE_DIRS = ["crates", "app/src", "app/src-tauri/src"]
EXTS = (".rs", ".ts", ".tsx")

_parsers = {}


def parser_for(ext):
    if ext in _parsers:
        return _parsers[ext]
    from tree_sitter import Language, Parser

    if ext == ".rs":
        import tree_sitter_rust as m
        lang = Language(m.language())
    else:
        import tree_sitter_typescript as m
        lang = Language(m.language_tsx() if ext == ".tsx" else m.language_typescript())
    _parsers[ext] = Parser(lang)
    return _parsers[ext]


def text_of(node, src):
    return src[node.start_byte:node.end_byte].decode("utf8", "replace")


def squash(s, n=150):
    s = re.sub(r"\s+", " ", s).strip()
    return s if len(s) <= n else s[: n - 1] + "…"


def header(node, src):
    """A declaration's signature: its text up to its body."""
    body = node.child_by_field_name("body")
    end = body.start_byte if body else node.end_byte
    return squash(src[node.start_byte:end].decode("utf8", "replace").rstrip(" {"))


COMMENTS = {"line_comment", "block_comment", "comment", "attribute_item"}


def start_line(node):
    """First line of a symbol, with the comments and attributes sitting right above it."""
    line = node.start_point[0]
    prev = node.prev_sibling
    while prev is not None and prev.type in COMMENTS and prev.end_point[0] >= line - 1:
        line = prev.start_point[0]
        prev = prev.prev_sibling
    return line + 1


# ---- Rust ----

RUST_KINDS = {
    "function_item": "fn", "struct_item": "struct", "enum_item": "enum", "trait_item": "trait",
    "const_item": "const", "static_item": "static", "type_item": "type", "macro_definition": "macro",
    "union_item": "union",
}


def rust_symbols(root, src, prefix=""):
    out = []
    for node in root.children:
        t = node.type
        if t in RUST_KINDS:
            n = node.child_by_field_name("name")
            if not n:
                continue
            name = prefix + text_of(n, src)
            out.append((name, header(node, src), node))
            if t == "trait_item":
                body = node.child_by_field_name("body")
                for m in (body.children if body else []):
                    mn = m.child_by_field_name("name")
                    if m.type in ("function_item", "function_signature_item") and mn:
                        out.append((f"{name}.{text_of(mn, src)}", "  " + header(m, src), m))
        elif t == "impl_item":
            ty = node.child_by_field_name("type")
            tr = node.child_by_field_name("trait")
            tname = squash(text_of(ty, src), 60) if ty else "?"
            label = f"impl {squash(text_of(tr, src), 60)} for {tname}" if tr else f"impl {tname}"
            base = re.sub(r"<.*", "", tname)
            out.append((f"{prefix}{base}" + (f"@{squash(text_of(tr, src), 40)}" if tr else ""), label, node))
            body = node.child_by_field_name("body")
            for m in (body.children if body else []):
                mn = m.child_by_field_name("name")
                if m.type in ("function_item", "const_item", "type_item") and mn:
                    out.append((f"{prefix}{base}.{text_of(mn, src)}", "  " + header(m, src), m))
        elif t == "mod_item":
            n = node.child_by_field_name("name")
            body = node.child_by_field_name("body")
            if n:
                name = prefix + text_of(n, src)
                out.append((name, header(node, src), node))
                if body:
                    out += rust_symbols(body, src, name + "::")
    return out


# ---- TypeScript ----

def ts_symbols(root, src):
    out = []

    def label_of(outer, decl):
        return ("export " if outer is not decl else "") + header(decl, src)

    for node in root.children:
        outer, decl = node, node
        if node.type == "export_statement":
            decl = node.child_by_field_name("declaration")
            if decl is None:
                continue
        t = decl.type
        if t in ("function_declaration", "generator_function_declaration"):
            n = decl.child_by_field_name("name")
            if n:
                out.append((text_of(n, src), label_of(outer, decl), outer))
        elif t in ("class_declaration", "abstract_class_declaration"):
            n = decl.child_by_field_name("name")
            if not n:
                continue
            name = text_of(n, src)
            out.append((name, label_of(outer, decl), outer))
            body = decl.child_by_field_name("body")
            for m in (body.children if body else []):
                if m.type in ("method_definition", "public_field_definition"):
                    mn = m.child_by_field_name("name")
                    if mn:
                        out.append((f"{name}.{text_of(mn, src)}", "  " + header(m, src), m))
        elif t in ("interface_declaration", "type_alias_declaration", "enum_declaration"):
            n = decl.child_by_field_name("name")
            if n:
                out.append((text_of(n, src), label_of(outer, decl), outer))
        elif t in ("lexical_declaration", "variable_declaration"):
            decls = [c for c in decl.children if c.type == "variable_declarator"]
            for d in decls:
                n = d.child_by_field_name("name")
                if n and n.type == "identifier":
                    v = d.child_by_field_name("value")
                    arrow = v is not None and v.type in ("arrow_function", "function_expression")
                    sig = header(v, src) if arrow else squash(text_of(d, src), 90)
                    kw = text_of(decl.children[0], src)
                    out.append((text_of(n, src), f"{'export ' if outer is not decl else ''}{kw} {text_of(n, src)}" + (f" = {sig}" if arrow else ""), outer if len(decls) == 1 else d))
    return out


def symbols_of(text, ext):
    src = text.encode("utf8")
    tree = parser_for(ext).parse(src)
    raw = rust_symbols(tree.root_node, src) if ext == ".rs" else ts_symbols(tree.root_node, src)
    return [
        {"name": n, "label": label, "start": start_line(node), "end": node.end_point[0] + 1}
        for n, label, node in raw
    ]


def parse_file(file):
    p = (ROOT / file).resolve()
    if ROOT not in p.parents and p != ROOT:
        raise ValueError(f"{file} is outside the repository")
    if p.suffix not in EXTS:
        raise ValueError(f"{file}: only .rs, .ts and .tsx files have symbols here")
    if not p.is_file():
        raise ValueError(f"no file {file}")
    text = p.read_text(encoding="utf8", errors="replace")
    return p, text, symbols_of(text, p.suffix)


def outline(file):
    _, text, syms = parse_file(file)
    total = len(text.split("\n"))
    if not syms:
        return f"{file}: {total} lines, no top-level symbols"
    w = len(str(total))
    rows = [f"{(str(s['start']) + '-' + str(s['end'])).ljust(w * 2 + 2)}{s['label']}" for s in syms]
    return f"{file} ({total} lines)\n" + "\n".join(rows)


def source_files():
    r = subprocess.run(["git", "-C", str(ROOT), "ls-files", "--cached", "--others", "--exclude-standard", *SOURCE_DIRS],
                       capture_output=True, text=True)
    return [f for f in r.stdout.split("\n") if f.endswith(EXTS) and "/bindings/" not in f]


def where_is(name):
    last = name.split(".")[-1].split("::")[-1]
    found = []
    for f in source_files():
        try:
            text = (ROOT / f).read_text(encoding="utf8", errors="replace")
        except OSError:
            continue
        if last not in text:
            continue
        if any(s["name"] == name or s["name"].endswith("." + name) or s["name"].endswith("::" + name)
               for s in symbols_of(text, Path(f).suffix)):
            found.append(f)
    return found


def read_symbol(name, file=None):
    if not file and "::" in name and name.split("::")[0].endswith(EXTS):
        file, name = name.split("::", 1)
    if not file:
        found = where_is(name)
        if not found:
            raise ValueError(f"no module defines {name}")
        if len(found) > 1:
            raise ValueError(f"{name} is in {len(found)} modules: {', '.join(found)}; give the file")
        file = found[0]
    elif not (ROOT / file).exists():
        like = [f for f in where_is(name) if f == file or f.endswith("/" + file)]
        if len(like) != 1:
            raise ValueError(f"{file} could be {', '.join(like)}" if like else f"no {file} defines {name}")
        file = like[0]
    _, text, syms = parse_file(file)
    hit = [s for s in syms if s["name"] == name or s["name"].endswith("." + name) or s["name"].endswith("::" + name)]
    exact = [s for s in hit if s["name"] == name]
    hit = exact or hit
    if not hit:
        raise ValueError(f"{file} has no {name}. Its symbols: {', '.join(s['name'] for s in syms)}")
    if len(hit) > 1:
        raise ValueError(f"{name} is ambiguous in {file}: {', '.join(s['name'] for s in hit)}")
    s = hit[0]
    lines = text.split("\n")
    return "\n".join(f"{s['start'] + i:5}\t{l}" for i, l in enumerate(lines[s["start"] - 1:s["end"]]))


def title(text):
    for line in text.split("\n"):
        if not re.match(r"\s*(//|/\*|\*|#!)", line):
            return ""
        words = re.sub(r"^\s*(#!.*|/\*+|\*+/?|//[/!]*)", "", line)
        words = re.sub(r"\*+/\s*$", "", words).strip()
        if words and not re.match(r"^[-=*\s]+$", words):
            return words
    return ""


def modules(dir="crates"):
    base = (ROOT / dir).resolve()
    if ROOT not in base.parents and base != ROOT:
        raise ValueError(f"{dir} is outside the repository")
    rel = base.relative_to(ROOT).as_posix()
    files = [f for f in source_files() if f == rel or f.startswith(rel.rstrip("/") + "/")]
    return "\n".join(f"{f}: {title((ROOT / f).read_text(encoding='utf8', errors='replace')) or '(no header)'}" for f in sorted(files))


TOOLS = [
    {"name": "modules",
     "description": "Each Rust or TypeScript module under a folder (default crates) with its one-line header, to find a file by what it does before reading any.",
     "inputSchema": {"type": "object", "properties": {"dir": {"type": "string", "description": "Folder from the repository root, e.g. crates/core/src or app/src/features/editor"}}},
     "run": lambda a: modules(a.get("dir") or "crates")},
    {"name": "outline",
     "description": "A .rs/.ts/.tsx module's top-level functions, types and constants (with their members), each with its line range. Read this before reading a file to find something in it.",
     "inputSchema": {"type": "object", "properties": {"file": {"type": "string", "description": "Path from the repository root, e.g. crates/core/src/session.rs"}}, "required": ["file"]},
     "run": lambda a: outline(a["file"])},
    {"name": "read_symbol",
     "description": "One function, type, member (Type.method, or just method) or constant from a Rust or TypeScript module, with the comments above it and line numbers.",
     "inputSchema": {"type": "object", "properties": {
         "file": {"type": "string", "description": "Path from the repository root; left out, the module that defines the name is found"},
         "name": {"type": "string", "description": "The symbol, e.g. VaultSession.reconcile, vault_open or crates/core/src/ops.rs::apply_notes"}}, "required": ["name"]},
     "run": lambda a: read_symbol(a["name"], a.get("file"))},
]


def serve():
    def send(msg):
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
        sys.stdout.flush()

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except ValueError:
            send({"id": None, "error": {"code": -32700, "message": "parse error"}})
            continue
        rid, method, p = req.get("id"), req.get("method"), req.get("params") or {}
        if rid is None:
            continue
        if method == "initialize":
            send({"id": rid, "result": {"protocolVersion": p.get("protocolVersion", "2025-06-18"), "capabilities": {"tools": {}}, "serverInfo": {"name": "symbols", "version": "1.0.0"}}})
        elif method == "ping":
            send({"id": rid, "result": {}})
        elif method == "tools/list":
            send({"id": rid, "result": {"tools": [{k: v for k, v in t.items() if k != "run"} for t in TOOLS]}})
        elif method == "tools/call":
            tool = next((t for t in TOOLS if t["name"] == p.get("name")), None)
            if not tool:
                send({"id": rid, "error": {"code": -32602, "message": f"no tool {p.get('name')}"}})
                continue
            try:
                send({"id": rid, "result": {"content": [{"type": "text", "text": tool["run"](p.get("arguments") or {})}]}})
            except Exception as err:  # noqa: BLE001
                send({"id": rid, "result": {"content": [{"type": "text", "text": str(err)}], "isError": True}})
        else:
            send({"id": rid, "error": {"code": -32601, "message": f"no method {method}"}})


if __name__ == "__main__":
    cmd, *rest = sys.argv[1:] or [""]
    try:
        if cmd == "outline":
            print(outline(rest[0]))
        elif cmd == "read":
            print(read_symbol(rest[0], rest[1] if len(rest) > 1 else None))
        elif cmd == "modules":
            print(modules(rest[0] if rest else "crates"))
        elif cmd == "ranges":  # text on stdin, the extension as the argument: JSON for tools/work.mjs digest
            print(json.dumps([{k: s[k] for k in ("name", "start", "end")} for s in symbols_of(sys.stdin.read(), rest[0])]))
        else:
            serve()
    except Exception as err:  # noqa: BLE001
        print(err, file=sys.stderr)
        sys.exit(1)
