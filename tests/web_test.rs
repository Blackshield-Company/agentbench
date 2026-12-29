use agentbench::db::Database;
use agentbench::web::routes;
use agentbench::web::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use chrono::{Duration, TimeZone, Utc};
use std::sync::Arc;

#[tokio::test]
async fn run_lookup_is_not_limited_to_the_most_recent_page() {
    let db = Arc::new(Database::open_in_memory().unwrap());
    let started_at = Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap();
    for index in 0..=100 {
        db.create_run(
            &format!("run-{index}"),
            "mock",
            "terminal_bench",
            started_at + Duration::seconds(index),
        )
        .unwrap();
    }

    let Json(run) =
        routes::get_run(State(Arc::new(AppState { db })), Path("run-0".to_string())).await;

    assert_eq!(run.get("id").and_then(|id| id.as_str()), Some("run-0"));
}
