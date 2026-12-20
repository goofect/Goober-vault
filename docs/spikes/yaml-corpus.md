# YAML writer corpus spike (D46)

Status: not run. No results exist yet.

Question (section 11.3, item 1 of the legacy roadmap): which YAML writer preserves bytes outside the edited key across a messy frontmatter corpus. Candidates: `yaml-edit`, `noyalib`, `oneyaml`, and `yamlpath` with `yamlpatch`.

Harness needed: a corpus of neutral-name frontmatter files (comments, anchors, flow style, odd quoting, CRLF, BOM). For each candidate, apply one key edit and compare every untouched byte. Record pass/fail per file in this document. Do not record results that were not produced by running the harness.
