//! Server-sent events: the live push the UI listens to.
//!
//! A stream off the manager's broadcast channel, converted to JSON frames.

use crate::api::prelude::*;

/// `POST /api/events/ticket` — mint a 30-second, single-use ticket for the
/// stream. Requires the normal Bearer/IPC credential like every other route;
/// only the stream itself may be opened with a ticket.
pub(crate) async fn events_ticket(
    State(shared): State<Arc<Shared>>,
) -> Json<serde_json::Value> {
    Json(json!({
        "ticket": shared.issue_event_ticket(),
        "expires_ms": crate::manager::EVENT_TICKET_TTL_MS,
    }))
}

pub(crate) async fn events(
    State(shared): State<Arc<Shared>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let receiver = shared.events.subscribe();
    // The same redaction as /api/state: the event stream is a browser door too.
    let hello = json!({
        "type": "hello",
        "downloads": shared.list(),
        "settings": redacted_settings(&shared),
        "security": security_summary(&shared),
        "system": shared.system(),
        "stats": shared.stats(),
        // A page that loads while something is waiting to be decided still
        // sees it — the dock is not fed by the event stream alone.
        "approvals": shared.pending_approvals_json(),
    })
    .to_string();

    let first = futures_util::stream::once(async move {
        Ok::<Event, Infallible>(Event::default().data(hello))
    });

    let updates = futures_util::stream::unfold(receiver, |mut receiver| async move {
        match receiver.recv().await {
            Ok(message) => Some((
                Ok::<Event, Infallible>(Event::default().data(message)),
                receiver,
            )),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some((
                Ok(Event::default().comment("lagged")),
                receiver,
            )),
            Err(_) => None,
        }
    });

    Sse::new(first.chain(updates)).keep_alive(KeepAlive::default())
}
