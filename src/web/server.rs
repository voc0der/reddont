//! Starting up and listening.
use super::pipeline::is_compressible;
use super::{Reply, answer};
use crate::app::App;
use crate::env;
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap, Method, Request, Response, StatusCode, Version};
use axum_server::Handle;
use axum_server::tls_rustls::RustlsConfig;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tower_http::compression::CompressionLayer;

/// How long open requests may take to finish once reddont is told to stop.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

async fn handle(app: Arc<App>, request: Request<Body>) -> Response<Body> {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| peer.ip().to_string());
    #[cfg(feature = "test-hooks")]
    let peer = crate::test_hooks::peer(&request).or(peer);
    let label = format!("{} {}", request.method(), request.uri().path());
    // On a task of its own, a request runs to its end even when the browser
    // hangs up: a write to Reddit or the database isn't left half done.
    finished(tokio::spawn(answer(app, request, peer.unwrap_or_default())), &label).await
}

/// The answer, or an error page when working it out panicked.
async fn finished(answering: JoinHandle<Response<Body>>, label: &str) -> Response<Body> {
    answering.await.unwrap_or_else(|error| {
        crate::error!(format!("{label} failed"), error.to_string());
        Reply::error(500, "Internal Server Error").into()
    })
}

/// The app with its pages, styles, scripts, JSON and feeds compressed, at about
/// a tenth of their size. A page's CSRF token can't be guessed from compressed
/// sizes (BREACH): a request another site starts comes without the
/// SameSite=Strict CSRF cookie, so each one's page holds a new token.
pub fn router(app: Arc<App>) -> Router {
    let worth_it =
        |_: StatusCode, _: Version, headers: &HeaderMap, extensions: &Extensions| is_compressible(headers, extensions);
    Router::new()
        .fallback(move |request: Request<Body>| {
            let app = app.clone();
            async move {
                let is_head = request.method() == Method::HEAD;
                let mut response = handle(app, request).await;
                if is_head {
                    // An empty body has nothing to compress.
                    response.extensions_mut().insert(super::pipeline::PassedThrough);
                }
                response
            }
        })
        .layer(CompressionLayer::new().compress_when(worth_it))
}

/// Waits for Ctrl+C, or for the signal a container or service manager stops
/// reddont with.
async fn stopped() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminated = signal(SignalKind::terminate()).expect("the system delivers SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminated.recv() => {}
    }
}

async fn listen() -> std::io::Result<std::net::TcpListener> {
    let host = env::non_empty("HTTP_BINDING").unwrap_or_else(|| "0.0.0.0".into());
    let port = env::non_empty("REDDONT_PORT").unwrap_or_else(|| "3000".into());
    let port = port
        .trim()
        .parse::<u16>()
        .map_err(|_| std::io::Error::other(format!("REDDONT_PORT should be a port number, not {port:?}")))?;
    tokio::net::TcpListener::bind((host.as_str(), port)).await?.into_std()
}

/// Serves until told to stop.
pub async fn run(app: Arc<App>, tls: Option<RustlsConfig>) -> std::io::Result<()> {
    let listener = listen().await?;
    let port = listener.local_addr()?.port();
    let service = router(app).into_make_service_with_connect_info::<SocketAddr>();
    let handle = Handle::new();
    let stopping = handle.clone();
    tokio::spawn(async move {
        stopped().await;
        stopping.graceful_shutdown(Some(SHUTDOWN_WAIT));
    });
    match tls {
        Some(tls) => {
            crate::info!(format!("HTTPS server started on port {port}"));
            axum_server::from_tcp_rustls(listener, tls)?.handle(handle).serve(service).await
        }
        None => {
            crate::info!(format!("HTTP server started on port {port}"));
            axum_server::from_tcp(listener)?.handle(handle).serve(service).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_request_that_panics_gets_an_error_page() {
        let panicked = finished(tokio::spawn(async { panic!("a bug") }), "GET /").await;
        assert_eq!(panicked.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
