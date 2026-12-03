pub mod routes;
pub mod state;

use axum::{routing::get, Router};
use std::sync::Arc;

use state::AppState;

/// Serve the dashboard on `host:port`.
///
/// The page and its API are same-origin, so no CORS layer is added: other
/// websites open in the browser can't read the results API. The default host
/// is 127.0.0.1; pass `--host 0.0.0.0` to share it on the network on purpose.
pub async fn serve(db: Arc<crate::db::Database>, host: &str, port: u16) -> anyhow::Result<()> {
    let state = AppState { db };

    let app = Router::new()
        .route("/", get(routes::index))
        .route("/api/runs", get(routes::list_runs))
        .route("/api/runs/{id}", get(routes::get_run))
        .with_state(Arc::new(state));

    let addr = if host.contains(':') && !host.starts_with('[') {
        format!("[{}]:{}", host, port)
    } else {
        format!("{}:{}", host, port)
    };
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("AgentBench web dashboard running on http://{}", addr);

    axum::serve(listener, app).await?;
    Ok(())
}
