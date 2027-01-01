//! Download pipelines and their run history.
//!
//! Pipelines are manager state; the handler starts a run and lists past ones.

use crate::api::prelude::*;

pub(crate) async fn list_pipelines(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let settings = shared.settings();
    Json(json!({
        "pipelines": settings.pipelines,
        "templates": crate::pilot::templates(),
    }))
}

/// Run one pipeline by hand against a download (the *Run now* button, and how a
/// fresh pipeline is tried before it is trusted).
pub(crate) async fn run_pipeline(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let pipeline_id = body
        .get("pipelineId")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let download_id = body
        .get("downloadId")
        .and_then(|value| value.as_str())
        .unwrap_or_default();

    let settings = shared.settings();
    let pipeline = settings
        .pipelines
        .iter()
        .find(|pipeline| pipeline.id == pipeline_id)
        .cloned()
        .ok_or_else(|| ApiError::not_found("No such pipeline"))?;

    // Without an explicit download, use the most recent finished one.
    let record = match shared.get(download_id) {
        Some(record) => record,
        None => shared
            .downloads
            .lock()
            .unwrap()
            .iter()
            .filter(|record| record.status == crate::types::Status::Completed)
            .max_by_key(|record| record.completed_at.unwrap_or(0))
            .cloned()
            .ok_or_else(|| ApiError::bad_request("Nothing has finished yet to run it on"))?,
    };

    let run = crate::pilot::run(&shared, &pipeline, &record);
    shared.push_pilot_run(run.clone());
    Ok(Json(json!(run)))
}

pub(crate) async fn list_runs(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let runs = shared.pilot_runs.lock().unwrap();
    Json(json!({ "runs": runs.iter().collect::<Vec<_>>() }))
}
