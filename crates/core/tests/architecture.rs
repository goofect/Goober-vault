//! Guards the module layering described in docs/architecture.md ("Core modules").
//!
//! The core is one crate, so the compiler does not stop a module from reaching up into a
//! layer above it. These tests read the source and fail when a change adds a dependency
//! cycle between top-level modules, makes a lower module depend on the session, or makes
//! a domain module depend on anything outside the domain layer.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Pure logic with no file, SQLite or thread access. These modules may use only each
/// other. Add a module here only if that stays true.
const DOMAIN: &[&str] = &[
    "constructors",
    "css",
    "diagnostic",
    "error",
    "fingerprint",
    "formula",
    "graph",
    "inference_rules",
    "index_keys",
    "keymap",
    "markdown",
    "yaml",
    "platform",
    "predicates",
    "rules",
    "source_offset",
    "value_type",
];

/// The front door. Only `lib.rs` may name it.
const TOP: &str = "session";

/// Each top-level module of `src/` and the other top-level modules it names through
/// `crate::<module>`. A module's child files (`src/<module>/*.rs`) count as the module;
/// `tests.rs` files are left out, since tests may reach anywhere.
fn module_graph() -> BTreeMap<String, BTreeSet<String>> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut graph = BTreeMap::<String, BTreeSet<String>>::new();
    let mut files = Vec::new();
    collect(&src, &mut files);
    for file in files {
        let relative = file.strip_prefix(&src).unwrap();
        if relative
            .file_name()
            .is_some_and(|name| name == "tests.rs" || name == "lib.rs")
        {
            continue;
        }
        let first = relative
            .components()
            .next()
            .unwrap()
            .as_os_str()
            .to_string_lossy();
        let module = first.trim_end_matches(".rs").to_string();
        let text = fs::read_to_string(&file).unwrap();
        let deps = graph.entry(module.clone()).or_default();
        for (index, _) in text.match_indices("crate::") {
            let name: String = text[index + "crate::".len()..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            if !name.is_empty() && name != module {
                deps.insert(name);
            }
        }
    }
    let modules: BTreeSet<String> = graph.keys().cloned().collect();
    for deps in graph.values_mut() {
        deps.retain(|dep| modules.contains(dep));
    }
    graph
}

fn collect(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn top_level_modules_form_no_cycle() {
    let graph = module_graph();
    // Repeatedly remove modules with no remaining dependencies; whatever is left is in or
    // behind a cycle.
    let mut remaining = graph.clone();
    loop {
        let leaves: Vec<String> = remaining
            .iter()
            .filter(|(_, deps)| deps.iter().all(|dep| !remaining.contains_key(dep)))
            .map(|(module, _)| module.clone())
            .collect();
        if leaves.is_empty() {
            break;
        }
        for leaf in leaves {
            remaining.remove(&leaf);
        }
    }
    assert!(
        remaining.is_empty(),
        "modules in or behind a dependency cycle: {:#?}",
        remaining
    );
}

#[test]
fn only_lib_names_the_session() {
    let graph = module_graph();
    let offenders: Vec<&String> = graph
        .iter()
        .filter(|(module, deps)| module.as_str() != TOP && deps.contains(TOP))
        .map(|(module, _)| module)
        .collect();
    assert!(
        offenders.is_empty(),
        "lower modules depend on `{TOP}`: {offenders:?}"
    );
}

#[test]
fn domain_modules_use_only_the_domain_layer() {
    let graph = module_graph();
    let domain: BTreeSet<&str> = DOMAIN.iter().copied().collect();
    let mut offenders = Vec::new();
    for module in DOMAIN {
        let deps = graph
            .get(*module)
            .unwrap_or_else(|| panic!("domain module `{module}` no longer exists"));
        for dep in deps {
            if !domain.contains(dep.as_str()) {
                offenders.push(format!("{module} -> {dep}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "domain modules reach above the domain layer: {offenders:?}"
    );
}
