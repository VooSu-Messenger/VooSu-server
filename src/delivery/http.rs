use crate::delivery::ws::{channels_handler, Hub};
use axum::routing::get;
use axum::Router;
use tower_http::trace::TraceLayer;

pub fn router(hub: Hub) -> Router {
    Router::new()
        .route("/v0/channels", get(channels_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(hub)
}
