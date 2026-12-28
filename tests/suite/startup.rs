//! reddont's own program, started as a container starts it.
use crate::identity_provider::PROVIDER;
use crate::site::{Page, browser, wait_until};
use crate::support::{TempDir, assert_has, assert_lacks, capture, certificate};
use serde_json::json;
use std::cell::RefCell;
use std::fs::File;
use std::process::{Child, Command, ExitStatus, Stdio};

const SESSION_KEY: (&str, &str) = ("JWT_SECRET_KEY", "isolated-startup-test-session-secret");

struct Program {
    process: RefCell<Child>,
    dir: TempDir,
    log: TempDir,
    http: reqwest::Client,
}

impl Program {
    /// Starts reddont with its data in `dir` and only these settings.
    fn spawn(dir: TempDir, settings: &[(&str, &str)]) -> Program {
        let log = TempDir::new("startup-log");
        let output = File::options().append(true).create(true).open(log.path().join("log")).unwrap();
        // A coverage run says where to put its counts.
        let coverage = std::env::var("LLVM_PROFILE_FILE").map(|file| ("LLVM_PROFILE_FILE", file));
        let process = Command::new(env!("CARGO_BIN_EXE_reddont"))
            .env_clear()
            .envs(coverage)
            .envs([("REDDONT_PORT", "0"), ("HTTP_BINDING", "127.0.0.1")])
            .env("REDDONT_DATA_DIR", dir.path())
            .envs(settings.iter().copied())
            .stdin(Stdio::null())
            .stdout(output.try_clone().unwrap())
            .stderr(output)
            .spawn()
            .unwrap();
        Program { process: RefCell::new(process), dir, log, http: browser().build().unwrap() }
    }

    /// Starts reddont and waits until it serves.
    async fn start(settings: &[(&str, &str)]) -> Program {
        Self::start_in(TempDir::new("startup"), settings).await
    }

    async fn start_in(dir: TempDir, settings: &[(&str, &str)]) -> Program {
        let program = Self::spawn(dir, settings);
        program.wait_for_log(" server started on port ").await;
        program
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.log.path().join("log")).unwrap()
    }

    async fn wait_for_log(&self, text: &str) {
        wait_until(&format!("the log has {text:?}"), || {
            let log = self.log();
            let has_ended = self.process.borrow_mut().try_wait().unwrap().is_some();
            assert!(!has_ended || log.contains(text), "reddont stopped: {log}");
            log.contains(text)
        })
        .await;
    }

    /// Waits for reddont to stop by itself.
    async fn ended(&self) -> ExitStatus {
        let mut status = None;
        wait_until("reddont stops", || {
            status = self.process.borrow_mut().try_wait().unwrap();
            status.is_some()
        })
        .await;
        status.unwrap()
    }

    /// Waits for reddont to refuse to start, and returns its log.
    async fn refusal(&self) -> String {
        assert_eq!(self.ended().await.code(), Some(1), "{}", self.log());
        assert_lacks(&self.log(), "server started");
        self.log()
    }

    fn address(&self) -> String {
        let (scheme, port) = (capture(&self.log(), "(HTTPS?) server"), capture(&self.log(), r"started on port (\d+)"));
        format!("{}://127.0.0.1:{port}", scheme.to_lowercase())
    }

    async fn get(&self, route: &str) -> Page {
        Page::read(self.http.get(format!("{}{route}", self.address()))).await
    }

    /// Stops reddont as a container does.
    async fn stop(self) {
        self.terminate();
        assert!(self.ended().await.success(), "{}", self.log());
    }

    fn terminate(&self) {
        let id = self.process.borrow().id().to_string();
        assert!(Command::new("kill").arg(id).status().unwrap().success());
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let process = self.process.get_mut();
        let _ = process.kill();
        let _ = process.wait();
    }
}

#[tokio::test]
async fn pages_files_and_errors_have_security_headers() {
    let program = Program::start(&[]).await;
    // No JWT_SECRET_KEY here: the log says sessions end on restart.
    assert_has(&program.log(), "[WARN] JWT_SECRET_KEY is unset");
    for route in ["/login", "/styles.css", "/vendor/dash.all.min.js", "/api/v1/health", "/missing-page"] {
        let page = program.get(route).await;
        for (name, value) in [
            ("x-content-type-options", Some("nosniff")),
            ("x-frame-options", Some("DENY")),
            ("referrer-policy", Some("same-origin")),
            ("x-powered-by", None),
        ] {
            assert_eq!(page.header(name), value, "{route}");
        }
    }
    program.stop().await;
}

#[tokio::test]
async fn text_is_compressed_and_files_are_kept_under_their_versions_address_only() {
    let program = Program::start(&[]).await;
    let compressed = async |route: &str| {
        let request = program.http.get(format!("{}{route}", program.address()));
        Page::read(request.header("accept-encoding", "gzip")).await
    };
    assert_eq!(compressed("/login").await.header("content-encoding"), Some("gzip"));
    let login = program.get("/login").await;
    for file in ["/styles.css", "/mobile.css", "/desktop.css", "/comments.js", "/vendor/dash.all.min.js"] {
        let versioned = capture(login.html(), &format!(r#""({}\?v=[0-9a-f]{{12}})""#, regex::escape(file)));
        let kept = compressed(&versioned).await;
        assert_eq!(kept.header("cache-control"), Some("public, max-age=31536000, immutable"), "{file}");
        assert_eq!(kept.header("content-encoding"), Some("gzip"), "{file}");
        for other in [file.to_string(), format!("{file}?v=000000000000")] {
            assert_eq!(program.get(&other).await.header("cache-control"), Some("public, max-age=0"), "{other}");
        }
    }
    assert_eq!(compressed("/icons/icon-192.png").await.header("content-encoding"), None);
    // dash.js waits for a video to need it.
    assert_lacks(login.html(), r#"<script src="/vendor"#);
    program.stop().await;
}

#[tokio::test]
async fn times_in_the_database_are_utc_whatever_the_servers_zone() {
    let program = Program::start(&[SESSION_KEY, ("TZ", "America/New_York")]).await;
    let db = rusqlite::Connection::open(program.dir.path().join("reddont.db")).unwrap();
    db.execute("INSERT INTO users (id, username, isAdmin) VALUES (1, 'owner', 1)", []).unwrap();
    db.execute("INSERT INTO invites (token) VALUES ('invited')", []).unwrap();
    let claims = json!({ "id": 1, "exp": crate::support::now() + 3600 });
    let session = reddont::crypto::sign_token(&claims, SESSION_KEY.1.as_bytes());
    let request = program.http.get(format!("{}/dashboard", program.address()));
    let page = Page::read(request.header("cookie", format!("__Host-auth_token={session}; auth_token={session}"))).await;
    crate::support::assert_matches(page.html(), r"<td>\d+s ago</td>");
    program.stop().await;
}

#[tokio::test]
async fn an_unusable_app_id_is_warned_about_without_asking_reddit() {
    let program = Program::start(&[("USE_REDDIT_OAUTH", "true"), ("REDDIT_APP_ID", "not an app id")]).await;
    assert_has(&program.log(), "USE_REDDIT_OAUTH is on, but REDDIT_APP_ID isn't an installed app's ID");
    assert_lacks(&program.log(), "is on for every user");
    program.stop().await;
}

/// The sign-on provider's metadata, over a private authority's TLS. Returns its
/// address.
async fn private_provider(cert: &str, key: &str) -> String {
    reddont::upstream::install_crypto();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(cert.into(), key.into()).await.unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = format!("https://{}/", listener.local_addr().unwrap());
    let metadata = json!({
        "issuer": "https://idp.test",
        "authorization_endpoint": "https://idp.test/authorize",
        "token_endpoint": "https://idp.test/token",
        "jwks_uri": "https://idp.test/jwks",
    });
    let router = axum::Router::new().fallback(move || async move { metadata.to_string() });
    let server = axum_server::from_tcp_rustls(listener, tls).unwrap();
    tokio::spawn(server.serve(router.into_make_service()));
    address
}

#[tokio::test]
async fn private_certificate_authorities_are_trusted_and_unreadable_ones_only_warned_about() {
    let (cert, key) = certificate();
    let provider = private_provider(&cert, &key).await;
    let lines: Vec<&str> = cert.lines().collect();
    let mangled = [lines[0], "AAAA", lines[lines.len() - 1], ""].join("\n");
    let unusable = "The certificates in NODE_EXTRA_CA_CERTS can't be used:";
    let files = TempDir::new("certificates");
    let write = |name: &str, text: &str| files.write(name, text).to_str().unwrap().to_string();
    for (certificates, is_trusted, warning) in [
        (Some(write("private-ca.pem", &cert)), true, None),
        (None, false, None),
        (Some(write("empty.pem", "")), false, Some(format!("{unusable} The file has none in PEM format"))),
        (Some(write("mangled.pem", &mangled)), false, Some(unusable.into())),
        (
            Some(files.path().join("missing.pem").to_str().unwrap().into()),
            false,
            Some(format!("{unusable} I/O error: No such file")),
        ),
    ] {
        let mut settings = PROVIDER.to_vec();
        settings.push(("REDDONT_TEST_UPSTREAM", &provider));
        settings.extend(certificates.as_deref().map(|file| ("NODE_EXTRA_CA_CERTS", file)));
        let program = Program::start(&settings).await;
        let log = program.log();
        assert_has(&log, if is_trusted { "[INFO] OIDC enabled" } else { "[INFO] OIDC not enabled" });
        match warning {
            Some(warning) => assert_has(&log, &format!("[WARN] {warning}")),
            None => assert_lacks(&log, "NODE_EXTRA_CA_CERTS"),
        }
        program.stop().await;
    }
}

#[tokio::test]
async fn an_unreachable_provider_leaves_the_other_ways_to_sign_in() {
    // Nothing listens on a port just given back.
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let program = Program::start(&[&PROVIDER[..], &[("OIDC_ISSUER_URL", &format!("https://{unused}"))]].concat()).await;
    let log = program.log();
    assert_has(&log, "[ERROR] OIDC initialization failed. Falling back to other auth methods.");
    assert_has(&log, "[INFO] OIDC not enabled");
    assert_lacks(&log, "client-secret");
    assert_has(program.get("/login").await.html(), r#"name="password""#);
    program.stop().await;
}

#[tokio::test]
async fn unreadable_tls_files_stop_it_instead_of_serving_plain_http() {
    let missing = [("REDDONT_SSL_CERT_PATH", "/missing/cert.pem"), ("REDDONT_SSL_KEY_PATH", "/missing/key.pem")];
    let program = Program::spawn(TempDir::new("startup"), &missing);
    assert_has(&program.refusal().await, "Failed to load SSL certificate or key");
}

#[tokio::test]
async fn a_session_key_it_cannot_use_stops_it_before_the_database_and_is_not_logged() {
    let (cert, private) = certificate();
    let short = "JWT_SECRET_KEY is shorter than 32 characters, so reddont did not start.";
    let other_kind = "JWT_SECRET_KEY is a private key, public key or certificate";
    for (key, part, reason) in [
        ("hunter2-short-key", "hunter2", short),
        (&private, private.lines().nth(1).unwrap(), other_kind),
        (&cert, cert.lines().nth(1).unwrap(), other_kind),
    ] {
        let program = Program::spawn(TempDir::new("startup"), &[("JWT_SECRET_KEY", key)]);
        let log = program.refusal().await;
        assert_has(&log, &format!("[ERROR] {reason}"));
        assert_has(&log, "openssl rand -hex 32");
        assert_lacks(&log, part);
        assert!(!program.dir.path().join("reddont.db").exists());
    }
}

#[tokio::test]
async fn a_media_cache_folder_it_cannot_make_stops_it() {
    let dir = TempDir::new("startup");
    let file = dir.write("a-file", "").to_str().unwrap().to_string();
    let program = Program::spawn(dir, &[("MEDIA_PROXY", "disk"), ("MEDIA_CACHE_DIR", &format!("{file}/media"))]);
    let log = program.refusal().await;
    assert_has(&log, "Server startup failed");
    assert_has(&log, &file);
}

#[tokio::test]
async fn a_port_that_is_not_one_stops_it() {
    let program = Program::spawn(TempDir::new("startup"), &[("REDDONT_PORT", "http")]);
    let reason = "[ERROR] Server startup failed REDDONT_PORT should be a port number, not \"http\"";
    assert_has(&program.refusal().await, reason);
}

#[tokio::test]
async fn it_says_how_the_media_proxy_keeps_files_and_which_settings_it_cannot_use() {
    let program = Program::start(&[("MEDIA_PROXY", "disk"), ("MEDIA_CACHE_HOURS", "0")]).await;
    assert_has(&program.log(), "[INFO] Media proxy: disk, keeping Reddit's media in ");
    assert_has(&program.log(), "/media-cache until deleted");
    program.stop().await;
    let program = Program::start(&[("MEDIA_PROXY", "sometimes")]).await;
    assert_has(&program.log(), "[WARN] MEDIA_PROXY must be stream or disk, not \"sometimes\"");
    program.stop().await;
}

#[tokio::test]
async fn an_unusable_proxy_whitelist_is_warned_about_and_trusts_nobody() {
    let settings = [("REVERSE_PROXY_WHITELIST", "reverse-proxy"), ("REDDONT_DISABLE_SSL", "true"), SESSION_KEY];
    let program = Program::start(&settings).await;
    assert_has(&program.log(), "REVERSE_PROXY_WHITELIST should list IP addresses or CIDR ranges");
    assert_lacks(&program.log(), "JWT_SECRET_KEY is unset");
    let token = program.get("/login").await.cookies().remove("csrf_token").unwrap().value;
    let request = program.http.post(format!("{}/login", program.address()));
    let request = request.header("cookie", format!("csrf_token={token}")).header("x-forwarded-for", "198.51.100.7");
    let request = request.header("content-type", "application/x-www-form-urlencoded");
    let refused = Page::read(request.body(format!("_csrf={token}&username=nobody&password=wrong"))).await;
    assert_eq!(refused.status, 200);
    program.wait_for_log("Failed sign-in for user \"nobody\" from 127.0.0.1").await;
    program.stop().await;
}

#[tokio::test]
async fn it_serves_https_with_the_configured_certificate_and_secure_cookies() {
    let (cert, key) = certificate();
    let files = TempDir::new("certificates");
    let (cert_file, key_file) = (files.write("cert.pem", &cert), files.write("key.pem", &key));
    let settings =
        [("REDDONT_SSL_CERT_PATH", cert_file.to_str().unwrap()), ("REDDONT_SSL_KEY_PATH", key_file.to_str().unwrap())];
    let mut program = Program::start(&settings).await;
    assert_has(&program.log(), "HTTPS server started on port ");
    let trusted = reqwest::Certificate::from_pem(cert.as_bytes()).unwrap();
    program.http = browser().tls_certs_only([trusted]).build().unwrap();
    let page = program.get("/login").await;
    assert_has(page.html(), r#"name="password""#);
    // Secure cookies take the __Host- prefix, which a browser accepts only from
    // this host, over HTTPS, for the whole site.
    let cookies = page.cookies();
    assert!(!cookies.contains_key("csrf_token"));
    let cookie = &cookies["__Host-csrf_token"];
    cookie.assert_attributes(&["secure", "path=/"]);
    assert!(!cookie.has_domain());
    program.stop().await;
}
