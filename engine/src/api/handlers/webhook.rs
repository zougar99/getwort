//! The "send a test notification" button.
//!
//! Outbound only, and it reports the remote status verbatim so a wrong URL is
//! debuggable without reading logs.

use crate::api::prelude::*;

/// Send one test payload so the user can see the receiver answer.
pub(crate) async fn test_webhook(State(shared): State<Arc<Shared>>) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let url = settings.webhook_url.trim().to_string();
    if url.is_empty() {
        return Err(ApiError::bad_request("Set a webhook URL first"));
    }
    let payload = json!({
        "event": "test",
        "file": {
            "name": "getwort-test.txt",
            "path": "",
            "dir": settings.download_dir,
            "size": 0,
            "url": "https://example.com/getwort-test.txt",
        },
        "download": { "id": "test", "checksum": null, "verified": null, "error": null },
        "at": crate::util::now_ms(),
    });
    let delivery = crate::webhook::deliver(&shared.client(), &url, &settings.webhook_secret, payload).await;
    shared.log(
        if delivery.ok { "info" } else { "warn" },
        format!(
            "webhook test → {url} (status {}, {} attempt(s))",
            delivery.status, delivery.attempts
        ),
    );
    Ok(Json(json!({
        "ok": delivery.ok,
        "status": delivery.status,
        "attempts": delivery.attempts,
    })))
}
