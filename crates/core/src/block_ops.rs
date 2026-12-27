//! Revision-checked block moves. Plans are dry runs; commit journals the destination,
//! referrer rewrites, and source removal so recovery can always roll forward.

use std::fs;
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::catalog::BlockFingerprint;
use crate::index::{BlockRef, ExtractInheritedValue, ExtractLostPromotedEdge};
use crate::markdown::Analysis;
use crate::note::Revision;
use crate::{Error, Result};

mod drive;
mod extract;
mod journal;
mod links;
mod note_fs;
mod plan;
mod recovery;
mod spans;
mod structure;

pub use extract::{commit_block_extract, plan_block_extract};
pub(crate) use links::{indexed_note_referrer_set, indexed_referrers};
use note_fs::{
    create_note_temporary, create_parent_directories, link_note_if_absent, open_note_parent,
    remove_note_temporary,
};
pub use plan::plan_block_move;
pub use recovery::{
    commit_block_move, dismiss_block_move, incomplete_block_moves, recover_block_moves,
    resume_block_move, sweep_block_move,
};
pub(crate) use recovery::{
    finish_block_move_with_save_lock, resume_block_move_with_save_lock,
    sweep_block_move_with_save_lock,
};

const JOURNAL_VERSION: u32 = 1;

const JOURNAL_PREFIX: &str = "block-move-";

/// Stands in for a source hash when the block is to stay: the source is not written again.
const SOURCE_KEPT: &str = "source-block-kept";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "target", rename_all = "snake_case")]
pub enum BlockMovePosition {
    After(BlockRef),
    EndOfNote,
    UnderHeading(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveDestination {
    pub note: String,
    pub position: BlockMovePosition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveReferrer {
    pub note: String,
    pub revision: Revision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMovePlanSummary {
    pub move_id: String,
    pub source: BlockRef,
    pub destination: BlockMoveDestination,
    pub source_revision: Revision,
    pub destination_revision: Revision,
    pub anchor: String,
    pub will_make_portable: bool,
    pub referrers: Vec<BlockMoveReferrer>,
}

#[derive(Debug)]
pub struct BlockMovePlan {
    pub summary: BlockMovePlanSummary,
    journal: MoveJournal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockExtractPlanSummary {
    pub move_id: String,
    pub source: BlockRef,
    pub destination: String,
    /// The name the source's embed uses: the destination file's stem (decision proposed by
    /// the implementer; roadmap unchanged).
    pub embed_name: String,
    pub title: String,
    pub source_revision: Revision,
    pub referrers: Vec<BlockMoveReferrer>,
    /// Values the extracted block inherits from ancestor scopes (REQ-PAT-09). The new note stops
    /// inheriting them; `carry_over` lists the keys the plan writes into it.
    pub inherited: Vec<ExtractInheritedValue>,
    pub carry_over: Vec<String>,
    /// Promoted edges (D39) inside the subtree that the new note will not promote.
    pub lost_promoted_edges: Vec<ExtractLostPromotedEdge>,
}

#[derive(Debug)]
pub struct BlockExtractPlan {
    pub summary: BlockExtractPlanSummary,
    journal: MoveJournal,
    /// Indexed notes that linked to the source note when planned, with their indexed hash.
    pub(crate) indexed_referrers: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct BlockExtractRequest {
    pub source: BlockRef,
    pub destination: String,
    pub title: String,
    pub skeleton: String,
    pub expected_source: Revision,
    /// Inherited keys to write into the new note as file-level properties.
    pub carry_over: Vec<String>,
}

impl MoveJournal {
    /// Every authored anchor that moves with the block.
    fn moved_anchors(&self) -> Vec<String> {
        self.source_anchor
            .iter()
            .chain(
                self.children
                    .iter()
                    .filter_map(|child| child.anchor.as_ref()),
            )
            .cloned()
            .collect()
    }
}

impl BlockMovePlan {
    pub(crate) fn moved_anchors(&self) -> Vec<String> {
        self.journal.moved_anchors()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BlockMoveState {
    Completed,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SkippedBlockReferrer {
    pub note: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveReport {
    pub move_id: String,
    pub state: BlockMoveState,
    pub source: String,
    pub destination: String,
    pub anchor: String,
    pub source_revision: Option<Revision>,
    pub destination_revision: Option<Revision>,
    pub rewritten_notes: Vec<String>,
    pub skipped_referrers: Vec<SkippedBlockReferrer>,
    pub pending_notes: Vec<String>,
    /// A background index-based sweep still needs to check for links the plan did not see.
    pub sweep_pending: bool,
    /// Why the sweep could not query the index or finish publishing its scan.
    pub sweep_error: Option<String>,
    /// The Markdown move is complete, but its catalog identity update still needs retry.
    /// `identity_error` explains the warning when one is available.
    pub catalog_pending: bool,
    pub identity_error: Option<String>,
    /// Hashes for notes written during this invocation. `rewritten_notes` also lists prior
    /// writes from this move; the session uses this subset for write event attribution.
    #[serde(skip)]
    #[ts(skip)]
    pub(crate) written_hashes: std::collections::BTreeMap<String, String>,
    /// Notes newly rewritten by the asynchronous sweep, for session event accounting.
    #[serde(skip)]
    #[ts(skip)]
    pub(crate) sweep_written_hashes: std::collections::BTreeMap<String, String>,
}

/// A note Finish would change that is no longer what the journal saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockMoveChangedNote {
    pub note: String,
    /// Its current content hash, empty when it cannot be read. Passing it back confirms it.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
// One value per button press, never stored in bulk.
#[allow(clippy::large_enum_variant)]
pub enum BlockMoveFinish {
    Finished { report: BlockMoveReport },
    Changed { notes: Vec<BlockMoveChangedNote> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct IncompleteBlockMove {
    pub move_id: String,
    pub source: String,
    pub destination: String,
    pub anchor: String,
    pub reason: String,
    pub pending_notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoteRewrite {
    note: String,
    before_hash: String,
    after_hash: String,
    after: String,
    done: bool,
    skipped: Option<String>,
}

/// A block nested inside the moved one: it changes notes with it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MovedChild {
    block_id: String,
    fingerprint: BlockFingerprint,
    /// Its primary authored anchor, whose referrers are rewritten too.
    anchor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExtractedHeading {
    source: String,
    destination: String,
}

#[derive(Clone)]
struct ExtractedLinkContext {
    source_note: String,
    destination: String,
    anchors: Vec<String>,
    headings: Vec<ExtractedHeading>,
    /// Heading paths of the source note that stay, before the section in document order.
    earlier_headings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MoveJournal {
    version: u32,
    move_id: String,
    source: String,
    source_block_id: String,
    destination: String,
    anchor: String,
    source_anchor: Option<String>,
    will_make_portable: bool,
    source_fingerprint: BlockFingerprint,
    /// The moved block's exact text. Empty in journals written before it was recorded.
    #[serde(default)]
    source_block_hash: String,
    /// In document order.
    #[serde(default)]
    children: Vec<MovedChild>,
    destination_before_hash: String,
    destination_after_hash: String,
    destination_after: String,
    destination_written: bool,
    #[serde(default)]
    destination_create_only: bool,
    #[serde(default)]
    extracted_headings: Vec<ExtractedHeading>,
    #[serde(default)]
    earlier_headings: Vec<String>,
    #[serde(default)]
    extracted_content_start: Option<usize>,
    #[serde(default)]
    keep_source_heading: bool,
    source_before_hash: String,
    source_after_refs_hash: String,
    source_after_refs: String,
    source_after_remove_hash: String,
    source_after_remove: String,
    source_refs_written: bool,
    source_refs_skipped: Option<String>,
    source_removed: bool,
    identity_transitioned: bool,
    identity_error: Option<String>,
    #[serde(default)]
    identity_attempts: u32,
    /// Blocks reading the same as a moved one, with the places the move renumbers them to.
    /// Worked out before anything is written.
    #[serde(default)]
    twins: Vec<Renumbered>,
    referrers: Vec<NoteRewrite>,
    #[serde(default)]
    sweep_pending: bool,
    #[serde(default)]
    sweep_error: Option<String>,
    #[serde(default)]
    sweep_referrers: Vec<NoteRewrite>,
    /// False in journals planned before a plan was checked against the blocks it changes.
    #[serde(default)]
    structure_checked: bool,
}

/// A stored ID with its place before and after a move.
type Renumbered = (String, BlockFingerprint, BlockFingerprint);

struct SelectedBlock {
    analysis: Analysis,
    fingerprints: Vec<BlockFingerprint>,
    /// Stored IDs, or handles for the text the block was selected from.
    ids: Vec<String>,
    ordinal: usize,
}

#[derive(Clone)]
struct LinkPatch {
    range: Range<usize>,
    replacement: String,
}

fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

pub(crate) fn create_note_if_absent(root: &Path, note: &str, text: &str) -> Result<bool> {
    // A note that is already there, or that a competitor has just written, is
    // the `false` answer and not an error.
    let mut created_dirs = match create_parent_directories(root, note) {
        Ok(created) => created,
        Err(Error::AlreadyExists(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    let path = root.join(note);
    let parent_path = path
        .parent()
        .ok_or_else(|| Error::InvalidPath(note.to_string()))?;
    let temporary_name =
        std::ffi::OsString::from(format!(".notes-app-extract-{}.tmp", Uuid::new_v4()));
    let temporary_path = parent_path.join(&temporary_name);
    let parent = match open_note_parent(root, note) {
        Ok(parent) => parent,
        Err(error) => {
            for directory in created_dirs.drain(..).rev() {
                let _ = fs::remove_dir(directory);
            }
            return Err(error);
        }
    };
    let mut file = match create_note_temporary(&parent, &temporary_name) {
        Ok(file) => file,
        Err(error) => {
            for directory in created_dirs.drain(..).rev() {
                let _ = fs::remove_dir(directory);
            }
            return Err(io_error(&temporary_path, error));
        }
    };
    let result = (|| -> Result<bool> {
        file.write_all(text.as_bytes())
            .map_err(|error| io_error(&temporary_path, error))?;
        file.sync_all()
            .map_err(|error| io_error(&temporary_path, error))?;
        if link_note_if_absent(&parent, root, note, &temporary_name, &file)? {
            #[cfg(unix)]
            {
                remove_note_temporary(&parent, &temporary_name, &file)
                    .map_err(|error| io_error(&temporary_path, error))?;
                parent
                    .sync_all()
                    .map_err(|error| io_error(parent_path, error))?;
            }
            Ok(true)
        } else {
            Ok(false)
        }
    })();
    if !matches!(&result, Ok(true)) {
        let _ = remove_note_temporary(&parent, &temporary_name, &file);
    }
    if !matches!(&result, Ok(true)) && fs::symlink_metadata(&path).is_err() {
        for directory in created_dirs.drain(..).rev() {
            let _ = fs::remove_dir(directory);
        }
    }
    result
}

#[cfg(test)]
mod tests;
