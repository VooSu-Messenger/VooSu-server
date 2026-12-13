use crate::delivery::ws::{Hub, channels_handler};
use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use tower_http::trace::TraceLayer;

pub fn router(hub: Hub) -> Router {
    Router::new()
        .route("/v0/channels", get(channels_handler))
        .route("/metrics", get(metrics_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(hub)
}

async fn metrics_handler(State(hub): State<Hub>) -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        hub.metrics.snapshot_text(),
    )
}
