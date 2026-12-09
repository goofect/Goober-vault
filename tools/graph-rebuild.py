#!/usr/bin/env python3
"""Rebuild the graphify graph with no model: zero tokens, the same result every run.

    python tools/graph-rebuild.py          (needs graphify's interpreter: graphify-out/.graphify_python)

Code is read by graphify's AST pass; the markdown docs by tools/extract_docs.py; the app's seams
(Tauri commands, CSS variables) by tools/app_layer.py; and, when graphify-out/model/*.json exist,
a model's reading of the prose docs is kept as it was. All are merged BEFORE clustering, so the
layers belong to the communities. Then the edges are cleaned, the graph built and clustered, each
community named by the files it holds, and graph.json, the report, graph.html and the manifest
(for `graphify update`) written. Excludes live in graphify-out/.graphify_build.json.
"""
import hashlib
import json
import os
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = ROOT / "graphify-out"


def clean(d):
    """Drop what would be a fault in the graph: edges to nodes that don't exist (an import of an outside package
    keeps its edge), and a node's edge to itself (a call to itself is real)."""
    ids = {n["id"] for n in d["nodes"]}
    kept, missing, loops = [], 0, 0
    for e in d["edges"]:
        if (e["source"] not in ids or e["target"] not in ids) and e.get("relation") not in ("imports", "imports_from"):
            missing += 1
        elif e["source"] == e["target"] and e.get("relation") != "calls":
            loops += 1
        else:
            kept.append(e)
    d["edges"] = kept
    return missing, loops


def name_communities(G, comms):
    """Each community named by the files its members come from (a second file where it holds half as many), and
    where two would read alike, by its most connected node too. Made from the graph alone, so the same code gives
    the same names, and a name never grows a number each run."""
    labels, used = {}, set()
    for k, members in sorted(comms.items(), key=lambda kv: -len(kv[1])):
        files = Counter(Path(str(G.nodes[n].get("source_file") or "")).name for n in members)
        files.pop("", None)
        top = files.most_common(2)
        base = " + ".join(f for f, c in top if c * 2 >= top[0][1]) if top else "loose ends"
        named = [n for n in members if str(G.nodes[n].get("label", n)) not in files] or members
        hub = max(named, key=lambda n: (G.degree(n), str(n)))
        hub = str(G.nodes[hub].get("label", hub))[:32]
        name = base if base not in used else f"{base}: {hub}"
        if name in used:
            name = f"{name} ({len(members)} nodes)"
        used.add(name)
        labels[k] = name
    return labels


def main():
    os.chdir(ROOT)
    sys.path.insert(0, str(HERE))
    from app_layer import layer as app_layer
    from extract_docs import extract as extract_docs
    from graphify.analyze import god_nodes, suggest_questions, surprising_connections
    from graphify.build import build_from_json
    from graphify.cli import _stamped_manifest_files
    from graphify.cluster import cluster, score_all
    from graphify.detect import detect, save_manifest
    from graphify.export import to_json
    from graphify.extract import collect_files, extract
    from graphify.paths import out_path
    from graphify.report import generate
    from graphify.watch import _read_build_excludes, _read_build_gitignore

    OUT.mkdir(exist_ok=True)
    (OUT / ".graphify_root").write_text(str(ROOT), encoding="utf-8")
    det = detect(ROOT, extra_excludes=_read_build_excludes(out_path()), gitignore=_read_build_gitignore(out_path()))
    code = []
    for f in det["files"]["code"]:
        code.extend(collect_files(Path(f)) if Path(f).is_dir() else [Path(f)])
    ast = extract(code, cache_root=ROOT, root=ROOT)

    docs = extract_docs([f for c in ("document", "paper") for f in det["files"].get(c, [])], ROOT, ast["nodes"])
    for model in sorted((OUT / "model").glob("*.json")):  # a model's reading of a prose doc, kept until the doc changes
        m = json.loads(model.read_text(encoding="utf-8"))
        doc = ROOT / m.get("doc", "")
        if m.get("sha256") and (not doc.is_file() or hashlib.sha256(doc.read_bytes()).hexdigest() != m["sha256"]):
            print(f"model layer for {m.get('doc')} is stale (the doc changed): not merged, run tools/model_pass.py")
            continue
        for k in ("nodes", "edges", "hyperedges"):
            docs[k] += m.get(k, [])
    app = app_layer(ast["nodes"], ROOT)

    seen, nodes = set(), []
    for n in ast["nodes"] + docs["nodes"] + app["nodes"]:
        if n["id"] not in seen:
            seen.add(n["id"])
            nodes.append(n)
    ex = {"nodes": nodes, "edges": ast["edges"] + docs["edges"] + app["edges"],
          "hyperedges": docs["hyperedges"], "input_tokens": 0, "output_tokens": 0}
    missing, loops = clean(ex)

    G = build_from_json(ex, root=str(ROOT), directed=False)
    comms = cluster(G)
    coh = score_all(G, comms)
    labels = name_communities(G, comms)
    gods = god_nodes(G)
    sur = surprising_connections(G, comms)
    qs = suggest_questions(G, comms, labels)
    # Written aside and renamed, so an MCP server that starts or reloads mid-rebuild never reads half a file.
    to_json(G, comms, str(OUT / "graph.tmp.json"), community_labels=labels, force=True)
    os.replace(OUT / "graph.tmp.json", OUT / "graph.json")
    (OUT / "GRAPH_REPORT.md").write_text(
        generate(G, comms, coh, labels, gods, sur, det, {"input": 0, "output": 0}, str(ROOT), suggested_questions=qs),
        encoding="utf-8")
    (OUT / ".graphify_labels.json").write_text(json.dumps({str(k): v for k, v in labels.items()}), encoding="utf-8")
    save_manifest(_stamped_manifest_files(det["files"], ex, ROOT, partial_source_files=set()), root=str(ROOT),
                  scan_corpus={f for fl in det["files"].values() for f in fl})
    if os.system("graphify export html >/dev/null 2>&1"):
        print("graph.html not written: `graphify export html` failed")

    print(f"graph: {G.number_of_nodes()} nodes, {G.number_of_edges()} edges, {len(comms)} communities, 0 tokens "
          f"(cleaned {missing} dangling edges, {loops} self-loops)")
    st = docs["stats"]
    sections = [n for n in G.nodes if G.nodes[n].get("file_type") == "document"]
    linked = sum(any(G.nodes[m].get("file_type") == "code" for m in G.neighbors(n)) for n in sections)
    print(f"doc links: {linked}/{len(sections)} doc nodes reach code, {st['resolved']}/{st['tokens']} backtick "
          f"tokens resolved, {st['decisions']} decisions, {st['decision_links']} doc and {st['code_cites']} "
          f"code citations of them")
    print("\n".join(app["report"]))


if __name__ == "__main__":
    main()
