//! The latest report of each block move this session knows about. A small component
//! with its own state: callers ask it questions and hand it reports; none of them touch
//! the map or its bound directly.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::block_ops::BlockMoveReport;

pub(super) struct MoveReports {
    reports: Mutex<HashMap<String, BlockMoveReport>>,
}

impl MoveReports {
    /// Starts with the moves replayed while opening.
    pub(super) fn new(recovered: &[BlockMoveReport]) -> Self {
        Self {
            reports: Mutex::new(
                recovered
                    .iter()
                    .cloned()
                    .map(|report| (report.move_id.clone(), report))
                    .collect(),
            ),
        }
    }

    pub(super) fn get(&self, move_id: &str) -> Option<BlockMoveReport> {
        self.reports.lock().unwrap().get(move_id).cloned()
    }

    /// Whether the move's catalog step still has to be written.
    pub(super) fn catalog_pending(&self, move_id: &str) -> bool {
        self.reports
            .lock()
            .unwrap()
            .get(move_id)
            .is_some_and(|report| report.catalog_pending)
    }

    pub(super) fn remember(&self, report: BlockMoveReport) {
        remember_move_report(&mut self.reports.lock().unwrap(), report);
    }

    /// Stores `report` and says whether it differs from the last one in anything the
    /// person can see, so only real changes are published.
    pub(super) fn publish(&self, report: BlockMoveReport) -> bool {
        let mut reports = self.reports.lock().unwrap();
        let changed = reports
            .get(&report.move_id)
            .is_none_or(|previous| !same_visible_move_report(previous, &report));
        remember_move_report(&mut reports, report);
        changed
    }

    pub(super) fn forget(&self, move_id: &str) {
        self.reports.lock().unwrap().remove(move_id);
    }
}

fn same_visible_move_report(left: &BlockMoveReport, right: &BlockMoveReport) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    left.written_hashes.clear();
    left.sweep_written_hashes.clear();
    right.written_hashes.clear();
    right.sweep_written_hashes.clear();
    left == right
}

/// Finished moves kept in memory for `block_move_report`; unfinished ones are never dropped.
pub(super) const FINISHED_REPORTS_KEPT: usize = 32;

/// Stores the latest report for a move and drops the oldest-arbitrary finished ones beyond
/// `FINISHED_REPORTS_KEPT`, so a long session does not grow the map without bound.
pub(super) fn remember_move_report(
    reports: &mut HashMap<String, BlockMoveReport>,
    report: BlockMoveReport,
) {
    fn finished(report: &BlockMoveReport) -> bool {
        report.state == crate::block_ops::BlockMoveState::Completed
            && !report.catalog_pending
            && !report.sweep_pending
            && report.skipped_referrers.is_empty()
    }
    let current = report.move_id.clone();
    reports.insert(current.clone(), report);
    let extra = reports
        .values()
        .filter(|report| finished(report))
        .count()
        .saturating_sub(FINISHED_REPORTS_KEPT);
    let drop = reports
        .iter()
        .filter(|(id, report)| **id != current && finished(report))
        .map(|(id, _)| id.clone())
        .take(extra)
        .collect::<Vec<_>>();
    for id in drop {
        reports.remove(&id);
    }
}
