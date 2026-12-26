//! Local servers for the suite: reddont itself in the test's own process, so a
//! test can change its settings, and the media proxy alone.
use crate::Outcome;
use reddont::media_proxy::{MediaProxy, Mode};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

/// Serves on a free port of this machine, and says which.
pub async fn listen(router: axum::Router) -> Outcome {
    let failed = |error: std::io::Error| error.to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(failed)?;
    let port = listener.local_addr().map_err(failed)?.port();
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await });
    Ok(json!(port))
}

pub async fn serve(options: &Value) -> Outcome {
    let mode = if options["mode"] == "disk" { Mode::Disk } else { Mode::Stream };
    let cache_dir = PathBuf::from(options["cacheDir"].as_str().unwrap_or("media-cache"));
    let proxy = Arc::new(MediaProxy::new(mode, cache_dir));
    let router = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let proxy = proxy.clone();
        async move {
            let address = request.uri().path_and_query().map_or("/", |address| address.as_str());
            let path = address.strip_prefix(reddont::media_proxy::PREFIX).unwrap_or("/");
            proxy.serve(request.method(), path, request.headers()).await
        }
    });
    listen(router).await
}
