//! SEC-08 approvals: what the human is asked to consent to, and how a decision
//! is recorded.
//!
//! GET  /api/approvals             — pending, unexpired approvals (the dock renders these)
//! POST /api/approvals/:id/approve — consume the grant and exec the bound argv
//! POST /api/approvals/:id/deny    — consume the grant, nothing runs
//!
//! A decision is single-use: the record is gone afterwards either way, so a
//! replayed click is refused with 409.

use crate::api::prelude::*;

pub(crate) async fn list_approvals(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "approvals": shared.pending_approvals_json() }))
}

pub(crate) async fn approve_approval(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    shared.approve_exec_approval(&id).map_err(ApiError::from_message)?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

pub(crate) async fn deny_approval(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    shared.deny_exec_approval(&id).map_err(ApiError::from_message)?;
    Ok(Json(json!({ "ok": true, "id": id })))
}
