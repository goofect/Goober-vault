//! Live query subscriptions: each one's request and the rows it last reported. The
//! component owns the diff between the last rows and a new result, so callers never
//! compare rows themselves.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::query::{QueryRequest, QueryRow};

struct Subscription {
    request: QueryRequest,
    rows: BTreeMap<String, QueryRow>,
}

/// What changed between a subscription's last rows and a new result.
pub(super) struct RowChanges {
    pub added: Vec<QueryRow>,
    pub changed: Vec<QueryRow>,
    pub removed: Vec<String>,
}

pub(super) struct QuerySubscriptions {
    subscriptions: Mutex<HashMap<String, Subscription>>,
}

impl QuerySubscriptions {
    pub(super) fn new() -> Self {
        Self {
            subscriptions: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn insert(
        &self,
        id: String,
        request: QueryRequest,
        rows: BTreeMap<String, QueryRow>,
    ) {
        self.subscriptions
            .lock()
            .unwrap()
            .insert(id, Subscription { request, rows });
    }

    /// Whether a subscription with this ID existed.
    pub(super) fn remove(&self, id: &str) -> bool {
        self.subscriptions.lock().unwrap().remove(id).is_some()
    }

    /// Each subscription's request, to run against a new index revision.
    pub(super) fn requests(&self) -> Vec<(String, QueryRequest)> {
        self.subscriptions
            .lock()
            .unwrap()
            .iter()
            .map(|(id, subscription)| (id.clone(), subscription.request.clone()))
            .collect()
    }

    /// Each subscription's last reported rows.
    pub(super) fn rows(&self) -> Vec<(String, Vec<QueryRow>)> {
        self.subscriptions
            .lock()
            .unwrap()
            .iter()
            .map(|(id, subscription)| {
                (
                    id.clone(),
                    subscription.rows.values().cloned().collect::<Vec<_>>(),
                )
            })
            .collect()
    }

    /// Replaces a subscription's rows and returns what changed, or `None` when the
    /// subscription was removed meanwhile.
    pub(super) fn replace_rows(
        &self,
        id: &str,
        updated: BTreeMap<String, QueryRow>,
    ) -> Option<RowChanges> {
        let mut subscriptions = self.subscriptions.lock().unwrap();
        let subscription = subscriptions.get_mut(id)?;
        let added = updated
            .iter()
            .filter(|(id, _)| !subscription.rows.contains_key(*id))
            .map(|(_, row)| row.clone())
            .collect::<Vec<_>>();
        let changed = updated
            .iter()
            .filter(|(id, row)| subscription.rows.get(*id).is_some_and(|old| old != *row))
            .map(|(_, row)| row.clone())
            .collect::<Vec<_>>();
        let removed = subscription
            .rows
            .keys()
            .filter(|id| !updated.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        subscription.rows = updated;
        Some(RowChanges {
            added,
            changed,
            removed,
        })
    }

    /// Moves subscriptions that follow the local date from `previous` to `today`, and
    /// says whether any moved.
    pub(super) fn move_day(&self, previous: &str, today: &str) -> bool {
        let mut subscriptions = self.subscriptions.lock().unwrap();
        let mut moved = false;
        for subscription in subscriptions.values_mut() {
            if subscription.request.today == previous {
                subscription.request.today = today.to_string();
                moved = true;
            }
        }
        moved
    }

    #[cfg(test)]
    pub(super) fn request(&self, id: &str) -> Option<QueryRequest> {
        self.subscriptions
            .lock()
            .unwrap()
            .get(id)
            .map(|subscription| subscription.request.clone())
    }
}
