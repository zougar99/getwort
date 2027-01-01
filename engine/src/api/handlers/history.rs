//! Finished-download history.
//!
//! Served from and cleared through the `Store`; the manager does the locking.

use crate::api::prelude::*;

/// Finished downloads (newest first), the calendar buckets and the per-host totals.
pub(crate) async fn list_history(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let history = shared.finished.lock().unwrap();
    Json(json!({
        "entries": history.entries.clone(),
        "days": history.daily.clone(),
        "hosts": history.hosts.clone(),
        "today": history.today(crate::util::now_ms()),
    }))
}

/// Clear the list. The calendar and the host totals stay: they are byte counters,
/// not a log the user asked to delete.
pub(crate) async fn clear_history(State(shared): State<Arc<Shared>>) -> Json<Value> {
    {
        let mut history = shared.finished.lock().unwrap();
        history.clear();
        let _ = shared.store.save_history(&history);
    }
    Json(json!({ "ok": true }))
}
