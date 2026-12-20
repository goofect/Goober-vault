//! Release gate 1 (roadmap section 10): the SQLite version and Cargo lockfile audit.
//!
//! The runtime rule is INV-IDX-02: `sqlite_version() >= 3.54.1`, with `3.54.0` and every `3.52.x`
//! refused. The lockfile audit stops a second SQLite binding from silently replacing the bundled
//! one, because every crate that links `sqlite3` must agree on a single `libsqlite3-sys`.

use rusqlite::Connection;

fn lock_packages() -> Vec<(String, semver_like::Version)> {
    let text = include_str!("../../../Cargo.lock");
    let doc: toml::Table = text.parse().expect("Cargo.lock is valid TOML");
    doc["package"]
        .as_array()
        .expect("Cargo.lock lists packages")
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap().to_owned(),
                semver_like::Version::parse(p["version"].as_str().unwrap()),
            )
        })
        .collect()
}

/// Just enough of semver to compare lockfile versions without another dependency.
mod semver_like {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub struct Version(pub u64, pub u64, pub u64);

    impl Version {
        pub fn parse(text: &str) -> Self {
            let core = text.split(['-', '+']).next().unwrap();
            let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
            Self(
                parts.next().unwrap_or(0),
                parts.next().unwrap_or(0),
                parts.next().unwrap_or(0),
            )
        }
    }
}

#[test]
fn the_bundled_sqlite_meets_the_version_rule() {
    let conn = Connection::open_in_memory().unwrap();
    let text: String = conn
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .unwrap();
    let v = semver_like::Version::parse(&text);
    assert!(
        v >= semver_like::Version(3, 54, 1),
        "SQLite {text} is below 3.54.1"
    );
    assert_ne!(v, semver_like::Version(3, 54, 0));
    assert!(
        !(v.0 == 3 && v.1 == 52),
        "SQLite 3.52.x is refused, got {text}"
    );
    notes_core::index::ensure_supported_sqlite_version()
        .expect("startup accepts the bundled SQLite");
}

#[test]
fn the_lockfile_has_one_sqlite_binding_at_the_required_versions() {
    let packages = lock_packages();
    let versions = |name: &str| -> Vec<semver_like::Version> {
        packages
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| *v)
            .collect()
    };
    // Bindings that would link a second or different SQLite.
    for banned in ["sqlx-sqlite", "matrix-sdk-sqlite", "sqlcipher-src"] {
        assert!(
            versions(banned).is_empty(),
            "{banned} is in Cargo.lock; it must not link a second SQLite"
        );
    }
    let sys = versions("libsqlite3-sys");
    assert_eq!(sys.len(), 1, "exactly one libsqlite3-sys, got {sys:?}");
    assert!(
        sys[0] >= semver_like::Version(0, 41, 0),
        "libsqlite3-sys {:?} bundles a SQLite older than 3.55.0",
        sys[0]
    );
    let rusqlite = versions("rusqlite");
    assert_eq!(rusqlite.len(), 1, "exactly one rusqlite, got {rusqlite:?}");
    assert!(
        rusqlite[0] >= semver_like::Version(0, 44, 0),
        "rusqlite {:?} is below 0.44.0",
        rusqlite[0]
    );
}
