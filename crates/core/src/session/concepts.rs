//! A new concept made from link completion (REQ-ONT-32 to 34). One line is appended to the
//! scheme's concepts file; nothing already there is rewritten.

use unicode_normalization::UnicodeNormalization;

use super::*;
use crate::concepts::{
    ConceptDecl, ConceptRegistry, MAX_NEW_ID_CHARS, parse_concepts_file, suggested_id, valid_new_id,
};

/// What the person has typed so far about a new concept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ConceptQuery {
    pub name: String,
    /// A scheme the vault declares.
    pub scheme: Option<String>,
    /// The title of a scheme to make instead.
    pub new_scheme: Option<String>,
    /// The ID the person wants, when they changed the suggestion.
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SchemeOption {
    pub id: String,
    pub title: String,
}

/// A concept of the chosen scheme that already has the ID or the name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ExistingConcept {
    pub id: String,
    pub label: String,
    /// The label a link shows: the one that matched the name, else `label`.
    pub shown: String,
    pub scope_note: Option<String>,
    pub active: bool,
}

/// What a new concept would be. Making one writes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct ConceptCheck {
    pub schemes: Vec<SchemeOption>,
    /// The asked-for ID, or the one suggested from the name.
    pub id: String,
    /// `id`, or with the next free number added when the scheme has it.
    pub free_id: String,
    pub matches: Vec<ExistingConcept>,
    /// The chosen scheme, or the ID suggested for a new one.
    pub scheme_id: String,
    /// The concepts file's revision, or null when there is no file yet.
    pub file_hash: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NewConcept {
    pub name: String,
    pub scheme: String,
    /// The title, when `scheme` is to be made.
    pub new_scheme: Option<String>,
    pub id: String,
    pub scope_note: Option<String>,
    /// The concepts file revision the person was shown.
    pub expected_hash: Option<String>,
}

/// One label of a concept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ConceptLabel {
    pub label: String,
    pub lang: String,
    pub kind: String,
    pub scope_note: Option<String>,
}

/// Another concept or term this one points to or is pointed at by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ConceptTerm {
    /// `scheme:id`, or the term as its file writes it.
    pub term: String,
    pub label: Option<String>,
    /// True when `term` is a concept of this folder or a pack, so it can be opened.
    pub opens: bool,
}

/// One row of a mapping file that names the concept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ConceptMapping {
    /// The row's `predicate_id`, as written.
    pub predicate: String,
    /// True when the concept is the row's subject.
    pub from_this: bool,
    /// The row says this does not hold.
    pub negated: bool,
    pub other: ConceptTerm,
    pub justification: String,
    pub comment: String,
    pub path: String,
}

/// A declared concept as a link to it shows it (REQ-ONT-43).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ConceptCard {
    /// `scheme:id`.
    pub link: String,
    pub title: String,
    pub scheme: String,
    pub status: String,
    pub labels: Vec<ConceptLabel>,
    /// What the concept was merged into, split into or replaced by.
    pub redirects: Vec<ConceptTerm>,
    pub mappings: Vec<ConceptMapping>,
    /// Mapping files that could not be read, so `mappings` may lack their rows.
    pub problems: Vec<String>,
}

fn preferred_label(concept: &ConceptDecl) -> Option<String> {
    concept
        .labels
        .iter()
        .find(|label| label.kind == "pref")
        .or_else(|| concept.labels.first())
        .map(|label| label.label.clone())
}

/// Every scheme the vault declares, by either of its files, with its title.
fn vault_schemes(registry: &ConceptRegistry) -> std::collections::BTreeMap<String, String> {
    let mut schemes = registry
        .concepts
        .iter()
        .map(|concept| (concept.scheme_id.clone(), concept.scheme_id.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for scheme in registry.schemes.values() {
        schemes.insert(scheme.id.clone(), scheme.title.clone());
    }
    schemes
}

/// A scheme ID that can only name a file inside its own folder.
fn plain_name(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains([':', '/', '\\'])
}

/// `base`, or `base-2`, `base-3` and so on: the first that `taken` does not hold.
fn next_free(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if base.is_empty() || !taken(base) {
        return base.to_string();
    }
    let mut number = 2_u64;
    loop {
        let suffix = format!("-{number}");
        let stem: String = base.chars().take(MAX_NEW_ID_CHARS - suffix.len()).collect();
        let candidate = format!("{stem}{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
        number += 1;
    }
}

fn folded(text: &str) -> String {
    text.trim().nfc().flat_map(char::to_lowercase).collect()
}

/// `name` is the folded name asked for.
fn existing(concept: &ConceptDecl, name: &str) -> ExistingConcept {
    let preferred = concept
        .labels
        .iter()
        .filter(|label| label.kind == "pref")
        .min_by_key(|label| label.lang.clone())
        .or_else(|| concept.labels.first());
    let label = preferred.map_or_else(|| concept.id.clone(), |label| label.label.clone());
    ExistingConcept {
        id: concept.id.clone(),
        shown: concept
            .labels
            .iter()
            .find(|l| folded(&l.label) == name && folded(&label) != name)
            .map_or_else(|| label.clone(), |l| l.label.clone()),
        label,
        scope_note: preferred
            .and_then(|label| label.scope_note.clone())
            .or_else(|| concept.labels.iter().find_map(|l| l.scope_note.clone())),
        active: concept.status == "active",
    }
}

/// The file's bytes, or none when there is no file.
fn read_concepts_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    let io = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => Err(Error::UnsafePatch(format!(
            "{} is not a regular file, so it was left as it is",
            path.display()
        ))),
        Ok(metadata) if metadata.len() > crate::concepts::MAX_CONCEPTS_FILE_BYTES => {
            Err(Error::UnsafePatch(format!(
                "{} is over its size limit, so it was left as it is",
                path.display()
            )))
        }
        Ok(_) => fs::read(path).map(Some).map_err(io),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(io(source)),
    }
}

fn revision_of(bytes: Option<&[u8]>) -> Option<String> {
    bytes.map(|bytes| blake3::hash(bytes).to_hex().to_string())
}

impl VaultSession {
    fn concepts_path(&self, scheme: &str) -> PathBuf {
        self.shared
            .root
            .join(".notes-app/concepts")
            .join(format!("{scheme}.ndjson"))
    }

    /// Whether a new scheme cannot use this ID: the vault has a file of that name, or a
    /// vocabulary pack declares it and the new scheme would hide it.
    fn scheme_taken(&self, registry: &ConceptRegistry, id: &str) -> bool {
        let declared = self
            .shared
            .root
            .join(".notes-app/schemes")
            .join(format!("{id}.json"));
        if fs::symlink_metadata(declared).is_ok()
            || fs::symlink_metadata(self.concepts_path(id)).is_ok()
        {
            return true;
        }
        if self.shared.storage.data_dir.as_os_str().is_empty() {
            return false;
        }
        let mut with_packs = registry.clone();
        with_packs.add_packs(&self.shared.storage.data_dir.join("vocab"));
        vault_schemes(&with_packs).contains_key(id)
    }

    /// The folder's concepts and those of the vocabulary packs.
    pub(super) fn concept_registry(&self) -> ConceptRegistry {
        let mut registry = ConceptRegistry::load(&self.shared.root);
        if !self.shared.storage.data_dir.as_os_str().is_empty() {
            registry.add_packs(&self.shared.storage.data_dir.join("vocab"));
        }
        registry
    }

    /// The concept a `scheme:id` link names, with its mapping rows. `None` when no scheme
    /// of the folder or a vocabulary pack declares it. Reads only.
    pub fn concept_card(&self, link: &str) -> Result<Option<ConceptCard>> {
        let link = link.split(['#', '|']).next().unwrap_or_default().trim();
        let Some((scheme, id)) = link.split_once(':') else {
            return Ok(None);
        };
        let registry = self.concept_registry();
        let concepts = crate::correspondences::by_entity(&registry);
        let Some(concept) = concepts.get(&crate::concepts::entity_id(scheme, id)) else {
            return Ok(None);
        };
        let link = format!("{scheme}:{id}");
        let term = |written: &str, label: &str| {
            let found = written
                .split_once(':')
                .and_then(|(s, i)| concepts.get(&crate::concepts::entity_id(s, i)));
            ConceptTerm {
                term: written.to_string(),
                label: found
                    .and_then(|concept| preferred_label(concept))
                    .or_else(|| (!label.is_empty()).then(|| label.to_string())),
                opens: found.is_some(),
            }
        };
        let read = crate::correspondences::Correspondences::load(&self.shared.root);
        let mappings = read
            .rows
            .iter()
            .filter_map(|row| {
                let from_this = row.subject == link;
                if !from_this && row.object != link {
                    return None;
                }
                let other = if from_this {
                    term(&row.object, &row.object_label)
                } else {
                    term(&row.subject, &row.subject_label)
                };
                Some(ConceptMapping {
                    predicate: row.predicate.clone(),
                    from_this,
                    negated: row.negated,
                    other,
                    justification: row.justification.clone(),
                    comment: row.comment.clone(),
                    path: row.path.clone(),
                })
            })
            .collect();
        Ok(Some(ConceptCard {
            title: preferred_label(concept).unwrap_or_else(|| id.to_string()),
            scheme: registry
                .schemes
                .get(scheme)
                .map_or_else(|| scheme.to_string(), |s| s.title.clone()),
            status: concept.status.clone(),
            labels: concept
                .labels
                .iter()
                .map(|l| ConceptLabel {
                    label: l.label.clone(),
                    lang: l.lang.clone(),
                    kind: l.kind.clone(),
                    scope_note: l.scope_note.clone(),
                })
                .collect(),
            redirects: concept
                .redirects
                .iter()
                .map(|r| term(&format!("{scheme}:{}", r.to), ""))
                .collect(),
            mappings,
            problems: read.problems.into_iter().map(|p| p.message).collect(),
            link,
        }))
    }

    /// What a new concept would be, and what the chosen scheme already has like it.
    pub fn concept_check(&self, query: &ConceptQuery) -> Result<ConceptCheck> {
        let registry = ConceptRegistry::load(&self.shared.root);
        let mut check = ConceptCheck {
            schemes: vault_schemes(&registry)
                .into_iter()
                .map(|(id, title)| SchemeOption { id, title })
                .collect(),
            id: query
                .id
                .clone()
                .unwrap_or_else(|| suggested_id(&query.name)),
            ..ConceptCheck::default()
        };
        check.free_id = check.id.clone();
        if let Some(title) = &query.new_scheme {
            check.scheme_id =
                next_free(&suggested_id(title), |id| self.scheme_taken(&registry, id));
        } else if let Some(scheme) = query.scheme.as_deref().filter(|id| plain_name(id)) {
            let bytes = read_concepts_bytes(&self.concepts_path(scheme))?;
            let concepts = parse_concepts_file(scheme, bytes.as_deref().unwrap_or_default())
                .map_err(Error::UnsafePatch)?;
            let name = folded(&query.name);
            check.matches = concepts
                .iter()
                .filter(|concept| {
                    concept.id == check.id
                        || concept.labels.iter().any(|l| folded(&l.label) == name)
                })
                .map(|concept| existing(concept, &name))
                .collect();
            check.free_id = next_free(&check.id, |id| concepts.iter().any(|c| c.id == id));
            check.scheme_id = scheme.to_string();
            check.file_hash = revision_of(bytes.as_deref());
        }
        Ok(check)
    }

    /// Appends one concept, making its scheme first if asked, and returns the `scheme:id` a
    /// link names it by. Refused, with nothing written, unless every check passes.
    pub fn concept_add(&self, wanted: &NewConcept) -> Result<String> {
        self.writable()?;
        let refuse = |message: &str| Err(Error::InvalidQuery(message.into()));
        let name = wanted.name.trim();
        if name.is_empty() || name.contains(['[', ']', '|']) || name.chars().any(char::is_control) {
            return refuse("A concept needs a name without [, ] or |.");
        }
        if !valid_new_id(&wanted.id) {
            return refuse("An ID holds letters, digits and hyphens, at most 64 characters.");
        }
        let scheme = wanted.scheme.as_str();
        let title = wanted.new_scheme.as_deref().map(str::trim);
        if title.is_some_and(str::is_empty) {
            return refuse("A new scheme needs a title.");
        }
        if title.is_some() && !valid_new_id(scheme) {
            return refuse("An ID holds letters, digits and hyphens, at most 64 characters.");
        }

        let _save = self.shared.save_lock.lock().unwrap();
        let registry = ConceptRegistry::load(&self.shared.root);
        if title.is_some() {
            if self.scheme_taken(&registry, scheme) {
                return Err(Error::StalePlan(format!(
                    "a scheme with the ID '{scheme}' already exists"
                )));
            }
        } else if !plain_name(scheme) || !vault_schemes(&registry).contains_key(scheme) {
            return refuse("The vault declares no such scheme.");
        }

        let path = self.concepts_path(scheme);
        let previous = read_concepts_bytes(&path)?;
        let hash = revision_of(previous.as_deref());
        if hash != wanted.expected_hash {
            return Err(Error::StalePlan(
                "the concepts changed since they were read".into(),
            ));
        }
        if fs::metadata(&path).is_ok_and(|metadata| metadata.permissions().readonly()) {
            return Err(Error::ReadOnly);
        }
        let mut bytes = previous.clone().unwrap_or_default();
        if parse_concepts_file(scheme, &bytes)
            .map_err(Error::UnsafePatch)?
            .iter()
            .any(|concept| concept.id == wanted.id)
        {
            return refuse("The scheme already has that ID.");
        }

        let mut label = serde_json::json!({"label": name});
        if let Some(note) = wanted.scope_note.as_deref().map(str::trim)
            && !note.is_empty()
        {
            label["scope_note"] = note.into();
        }
        // The new line ends the way the file's lines do.
        let ending = if bytes.windows(2).any(|pair| pair == b"\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            bytes.extend_from_slice(ending.as_bytes());
        }
        let line = serde_json::json!({"id": wanted.id, "labels": [label]});
        bytes.extend_from_slice(format!("{line}{ending}").as_bytes());
        parse_concepts_file(scheme, &bytes).map_err(Error::UnsafePatch)?;

        let concepts = crate::layouts::ensure_app_directory(&self.shared.root, Some("concepts"))?;
        let made = match title {
            Some(title) => Some(self.write_scheme(scheme, title)?),
            None => None,
        };
        let written = self.write_concepts(&path, &concepts, &bytes, hash.as_deref());
        if written.is_err()
            && let Some(made) = made
        {
            let _ = fs::remove_file(made);
        }
        written?;
        // The watcher ignores the app's own writes, so ask for the new concept to be read.
        self.enqueue(Job::Reconcile);
        Ok(format!("{scheme}:{}", wanted.id))
    }

    fn write_scheme(&self, id: &str, title: &str) -> Result<PathBuf> {
        let directory = crate::layouts::ensure_app_directory(&self.shared.root, Some("schemes"))?;
        let path = directory.join(format!("{id}.json"));
        let text = format!("{}\n", serde_json::json!({"title": title}));
        write_new_file(&path, &directory, "the scheme", text.as_bytes())?;
        Ok(path)
    }

    fn write_concepts(
        &self,
        path: &Path,
        directory: &Path,
        bytes: &[u8],
        hash: Option<&str>,
    ) -> Result<()> {
        let Some(hash) = hash else {
            return write_new_file(path, directory, "the concepts", bytes);
        };
        if crate::note::write_atomic(path, bytes, hash)
            .map_err(|source| crate::note::write_error(path, source))?
            .is_some()
        {
            return Err(Error::StalePlan(
                "the concepts changed while they were being saved".into(),
            ));
        }
        Ok(())
    }
}
