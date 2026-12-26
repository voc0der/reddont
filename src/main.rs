use axum_server::tls_rustls::RustlsConfig;
use reddont::app::App;
use reddont::js::THREAD_STACK;
use reddont::web::server;
use reddont::{env, error, jwt_key, upstream, warn};
use std::process::ExitCode;
use std::sync::Arc;

/// The certificate and key to serve HTTPS with, or None to serve plain HTTP.
async fn tls() -> Result<Option<RustlsConfig>, std::io::Error> {
    let paths = env::non_empty("REDDONT_SSL_CERT_PATH").zip(env::non_empty("REDDONT_SSL_KEY_PATH"));
    let Some((certificate, key)) = paths else {
        warn!("SSL_CERT_PATH or SSL_KEY_PATH not provided. Falling back to HTTP.");
        return Ok(None);
    };
    RustlsConfig::from_pem_file(certificate, key).await.map(Some)
}

fn main() -> ExitCode {
    let threads = tokio::runtime::Builder::new_multi_thread().enable_all().thread_stack_size(THREAD_STACK).build();
    // On one of those threads, for its stack.
    threads
        .expect("the system starts threads")
        .block_on(async { tokio::spawn(run()).await.unwrap_or(ExitCode::FAILURE) })
}

async fn run() -> ExitCode {
    upstream::install_crypto();
    // Before anything listens or opens the database: a JWT_SECRET_KEY too short
    // to keep, or that can't sign sessions, stops startup here, with the reason
    // in the log.
    let key = match jwt_key::resolve_jwt_key(env::var("JWT_SECRET_KEY").as_deref()) {
        Ok(key) => key,
        Err(message) => {
            error!(message);
            return ExitCode::FAILURE;
        }
    };
    let tls = match tls().await {
        Ok(tls) => tls,
        Err(error) => {
            error!("Failed to load SSL certificate or key:", error.to_string());
            return ExitCode::FAILURE;
        }
    };
    let served = async {
        let app = App::start(key, tls.is_some()).await?;
        server::run(Arc::new(app), tls).await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    };
    match served.await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            error!("Server startup failed", error.to_string());
            ExitCode::FAILURE
        }
    }
}
