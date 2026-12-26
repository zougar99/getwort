//! Remembered remote hosts and their tokens.
//!
//! Forgetting a host removes the token as well as the row: a deleted host must not
//! leave a usable secret behind.

use crate::api::prelude::*;

pub(crate) async fn list_hosts(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let (sockets, granted, waits) = shared.hosts.snapshot();
    Json(json!({
        "hosts": shared.hosts.list(),
        "sockets": sockets,
        "granted": granted,
        "waits": waits,
        "maxPerHost": shared.settings().max_per_host,
    }))
}

/// Forget what we learned about one host (`{"host": "…"}`) or about all of them.
pub(crate) async fn forget_host(State(shared): State<Arc<Shared>>, Json(body): Json<Value>) -> Json<Value> {
    let host = body
        .get("host")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let cleared = if host.is_empty() {
        shared.hosts.forget_all()
    } else if shared.hosts.forget(&host) {
        1
    } else {
        0
    };
    Json(json!({ "cleared": cleared, "hosts": shared.hosts.list() }))
}
