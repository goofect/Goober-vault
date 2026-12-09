"""Read this repo's markdown docs into graph nodes, with no model.

    extract(files, root, code_nodes) -> {"nodes", "edges", "hyperedges", "stats"}

A node for each doc, one per `##`/`###` section and one per list item. A section or item links
to every repo path it names in backticks (the code node of that file, the node of another doc, or
of each code file in a named folder), to a bare file name that only one file has, and to every
code symbol it names. A symbol that several nodes share links to its definitions: generated
bindings give way to the source they mirror, and a name with more than three left is skipped.
A line that starts with `@path` references that file.

Decisions: a list item that opens with `**D<n>**` is decision D<n>. Every doc line that mentions
D<n>, and every code comment that does, links to it: a comment to the symbol defined within three
lines below it, or else to its file. Every link is read from the text, so every edge is EXTRACTED.
"""
import re
from collections import defaultdict
from pathlib import Path

TICK = re.compile(r"`([^`\n]+)`")
DECISION = re.compile(r"^\*\*D(\d+)\*\*")
MENTION = re.compile(r"\bD(\d+)\b")
CODE_ROOTS = ("crates/", "app/")
CODE_EXTS = {".rs", ".ts", ".tsx", ".js", ".mjs", ".css"}
BINDINGS = "app/src/host/bindings/"
MIN_SYMBOL = 4
MAX_TARGETS = 3
COMMENT_REACH = 3  # lines from a comment down to the symbol it documents


def slug(s):
    return re.sub(r"_+", "_", re.sub(r"[^0-9a-z]+", "_", s.lower())).strip("_")


def file_id(rel):
    return slug(str(Path(rel).with_suffix("")))


def item_name(text):
    """A list item's name: its first clause, without marks, at most 60 characters."""
    t = re.sub(r"\*\*|`", "", text)
    t = re.split(r" — |: |\. |; ", t, maxsplit=1)[0].strip().rstrip(".:")
    return t if len(t) <= 60 else t[:57].rsplit(" ", 1)[0] + "…"


def node(id, label, kind, src, **extra):
    extra.setdefault("source_location", None)
    return {"id": id, "label": label, "file_type": kind, "source_file": src, **extra}


def edge(a, b, rel, src, loc=None):
    return {"source": a, "target": b, "relation": rel, "confidence": "EXTRACTED",
            "confidence_score": 1.0, "source_file": src, "source_location": loc, "weight": 1.0}


def comment_text(line):
    """The comment part of a code line, or "" (a `//` comment, or a line of a block comment)."""
    s = line.lstrip()
    if s.startswith(("/*", "*")):
        return s
    at = line.find("//")
    return line[at:] if at >= 0 and not line[:at].rstrip().endswith(":") else ""  # not the // of a URL


class Docs:
    def __init__(self, root, code_nodes, doc_files):
        self.root = Path(root)
        self.files = {}  # file id -> path, for each code file the graph has a node in
        self.lines = defaultdict(list)  # code path -> [(line, node id)] of the symbols in it
        by_label = defaultdict(set)
        for n in code_nodes:
            src = str(n.get("source_file") or "")
            if not src.startswith(CODE_ROOTS):
                continue
            fid = file_id(src)
            self.files.setdefault(fid, src)
            loc = re.fullmatch(r"L(\d+)", str(n.get("source_location") or ""))
            if loc and n["id"] != fid:
                self.lines[src].append((int(loc.group(1)), n["id"]))
            label = str(n.get("label") or "").lstrip(".")
            if re.fullmatch(r"[A-Za-z_]\w*(\(\))?", label) and len(label.rstrip("()")) >= MIN_SYMBOL:
                by_label[label.removesuffix("()")].add(n["id"])
        ids_src = {n["id"]: str(n.get("source_file") or "") for n in code_nodes}
        self.symbols = {}
        for name, ids in by_label.items():
            source = sorted(i for i in ids if not ids_src[i].startswith(BINDINGS)) or sorted(ids)
            if len(source) <= MAX_TARGETS:
                self.symbols[name] = source
        self.docs = {Path(f).resolve().relative_to(self.root.resolve()).as_posix() for f in doc_files}
        names = defaultdict(set)
        for rel in list(self.files.values()) + sorted(self.docs):
            names[Path(rel).name].add(file_id(rel))
        self.basenames = {k: next(iter(v)) for k, v in names.items() if len(v) == 1}
        self.decisions = {}  # "52" -> node id of D52
        self.mentions = []  # (owner, number, doc, loc)
        self.tokens = self.resolved = 0

    def targets(self, token):
        t = token.strip().rstrip("/")
        # A code span that wraps onto the next line pairs the wrong backticks there ("`. `"): a token with no
        # letter or digit names nothing, and "." would name every file at the root.
        if not re.search(r"[A-Za-z0-9]", t):
            return []
        name = re.sub(r"\(.*\)$", "", t)
        if re.search(r"[(_A-Z]", t) and name in self.symbols:
            return self.symbols[name]
        p = self.root / t
        if p.is_file() and (file_id(t) in self.files or t in self.docs):
            return [file_id(t)]
        if p.is_dir():
            return sorted(file_id(f.relative_to(self.root)) for f in p.iterdir()
                          if f.is_file() and file_id(f.relative_to(self.root)) in self.files)
        if "/" not in t and "." in t.strip(".") and t in self.basenames:
            return [self.basenames[t]]
        return []

    def markdown(self, path):
        rel = path.relative_to(self.root).as_posix()
        doc = file_id(rel)
        nodes, edges, have = [node(doc, path.name, "document", rel)], [], {doc}
        section = owner = doc
        for i, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            if line.startswith("@"):
                target = line[1:].strip()
                if (self.root / target).is_file():
                    edges.append(edge(doc, file_id(target), "references", rel, f"L{i}"))
            m = re.match(r"^(#{2,3})\s+(.+)", line)
            if m:
                title = m.group(2).strip()
                section = owner = f"{doc}_{slug(title)}"
                if section not in have:
                    have.add(section)
                    nodes.append(node(section, title, "document", rel, source_location=f"L{i}"))
                    edges.append(edge(doc, section, "contains", rel, f"L{i}"))
                continue
            item = re.match(r"^(?:[-*]|\d+\.)\s+(.+)", line)
            if item:
                name = item_name(item.group(1))
                owner = f"{section}_{slug(name)[:48]}"
                if owner not in have:
                    have.add(owner)
                    nodes.append(node(owner, name, "document", rel, source_location=f"L{i}", text=item.group(1)))
                    edges.append(edge(section, owner, "contains", rel, f"L{i}"))
                d = DECISION.match(item.group(1))
                if d:
                    self.decisions.setdefault(d.group(1), owner)
            elif not line.startswith(" "):
                owner = section
            for token in TICK.findall(line):
                self.tokens += 1
                found = [t for t in self.targets(token) if t != owner]
                self.resolved += bool(found)
                for t in found:
                    edges.append(edge(owner, t, "references", rel, f"L{i}"))
            for n in dict.fromkeys(MENTION.findall(line)):
                self.mentions.append((owner, n, rel, f"L{i}"))
        return nodes, edges

    def decision_links(self):
        """Doc mentions of a decision, now that every decision is known, and the code comments that cite one."""
        edges, seen = [], set()
        for owner, n, rel, loc in self.mentions:
            target = self.decisions.get(n)
            if target and target != owner and (owner, target) not in seen:
                seen.add((owner, target))
                edges.append(edge(owner, target, "references", rel, loc))
        cites = 0
        for src in sorted(set(self.files.values())):
            p = self.root / src
            if p.suffix not in CODE_EXTS or not p.is_file():
                continue
            symbols = sorted(self.lines.get(src, []))
            for i, line in enumerate(p.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
                for n in dict.fromkeys(MENTION.findall(comment_text(line))):
                    target = self.decisions.get(n)
                    if not target:
                        continue
                    below = [s for ln, s in symbols if i <= ln <= i + COMMENT_REACH]
                    owner = below[0] if below else file_id(src)
                    if (owner, target) not in seen:
                        seen.add((owner, target))
                        edges.append(edge(owner, target, "cites", src, f"L{i}"))
                        cites += 1
        return edges, cites


def extract(files, root, code_nodes):
    root = Path(root)
    md = [Path(f) for f in files if Path(f).suffix == ".md"]
    d = Docs(root, code_nodes, md)
    nodes, edges = [], []
    for p in md:
        n, e = d.markdown(p)
        nodes += n
        edges += e
    links, cites = d.decision_links()
    edges += links
    for x in nodes + edges:
        x["_origin"] = "semantic"
    stats = {"tokens": d.tokens, "resolved": d.resolved, "decisions": len(d.decisions),
             "decision_links": len(links) - cites, "code_cites": cites}
    return {"nodes": nodes, "edges": edges, "hyperedges": [], "stats": stats}
