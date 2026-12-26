//! DNA profiles: saved defaults for a site or a file type.
//!
//! Stored through `Store::save_dna`, so the write is atomic and serialised.

use crate::api::prelude::*;

/// File DNA: every finished file with its verdict.
pub(crate) async fn list_dna(State(shared): State<Arc<Shared>>, Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    let dna = shared.dna.lock().unwrap();
    let entries: Vec<Value> = dna
        .entries
        .iter()
        .filter(|entry| {
            query
                .get("id")
                .map(|id| &entry.id == id)
                .unwrap_or(true)
        })
        .map(|entry| json!(entry))
        .collect();
    let (total, missing, changed) = dna.summary();
    Json(json!({
        "entries": entries,
        "total": total,
        "missing": missing,
        "changed": changed,
    }))
}

/// Re-hash one entry (or every entry that has never been hashed).
pub(crate) async fn verify_dna(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = body.get("id").and_then(|value| value.as_str()).map(str::to_string);
    let at = crate::util::now_ms();
    let targets: Vec<String> = if let Some(id) = id.clone() {
        vec![id]
    } else {
        let dna = shared.dna.lock().unwrap();
        dna.entries
            .iter()
            .filter(|entry| entry.sha256.is_none())
            .take(20)
            .map(|entry| entry.id.clone())
            .collect()
    };

    if targets.is_empty() {
        return Ok(Json(json!({ "checked": 0, "entries": [] })));
    }

    // Hashing is blocking and can take seconds on a big file: keep it off the
    // request thread's reactor.
    let mut results = Vec::new();
    for target in targets {
        let shared = shared.clone();
        let target_clone = target.clone();
        let checked = tokio::task::spawn_blocking(move || {
            let mut dna = shared.dna.lock().unwrap();
            dna.verify(&target_clone, at)
        })
        .await
        .map_err(|error| ApiError::bad_request(format!("verify crashed: {error}")))?;
        match checked {
            Ok(entry) => results.push(json!(entry)),
            Err(error) => return Err(ApiError::not_found(error)),
        }
    }
    {
        let dna = shared.dna.lock().unwrap();
        let _ = shared.store.save_dna(&dna);
    }
    Ok(Json(json!({ "checked": results.len(), "entries": results })))
}
