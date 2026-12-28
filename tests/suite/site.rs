//! reddont itself, serving one test on a port of its own.
use crate::support::{TempDir, pairs, set_env};
use crate::web::{Reply, Sent, Web};
use axum::http::{HeaderMap, Method};
use bytes::Bytes;
use reddont::app::App;
use reddont::crypto::{sign_token, verify_token};
use reddont::db::{NewUser, User};
use rusqlite::{Connection, Params};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub const SESSION_KEY: &str = "an-isolated-session-key-for-the-tests";
pub const CSRF: &str = "an-isolated-csrf-token-for-the-tests";

/// The password of the accounts tests add, and what `Bun.password.hash` made
/// of it in the releases that ran on Bun.
pub const PASSWORD: &str = "correct horse";
pub const PASSWORD_HASH: &str = include_str!("../fixtures/bun-password-hash.txt");

pub struct Site {
    pub app: Arc<App>,
    pub web: Web,
    pub db: Connection,
    dir: TempDir,
    url: String,
    http: reqwest::Client,
    settings: BTreeMap<String, String>,
    log: RefCell<String>,
}

/// A new database, made once: each of its migrations waits for the disk.
static DATABASE: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let dir = TempDir::new("database");
    drop(reddont::db::Db::open_in(dir.path().into()).unwrap());
    std::fs::read(dir.path().join("reddont.db")).unwrap()
});

impl Site {
    /// Starts reddont with these settings, and `reddit` to answer what it asks
    /// the internet.
    pub async fn start(settings: &[(&str, &str)], reddit: impl Fn(&Sent) -> Reply + Send + Sync + 'static) -> Site {
        let web = Web::start(reddit).await;
        let dir = TempDir::new("site");
        std::fs::write(dir.path().join("reddont.db"), &*DATABASE).unwrap();
        let usual = [
            ("JWT_SECRET_KEY", SESSION_KEY),
            ("REDDONT_DATA_DIR", dir.path().to_str().unwrap()),
            ("REDDONT_DISABLE_SSL", "true"),
            ("RATE_LIMIT", "1000"),
            ("REDDONT_TEST_CLEANUP_TIMING", "0,300"),
        ];
        let settings: BTreeMap<String, String> =
            usual.iter().chain(settings).map(|(name, value)| (name.to_string(), value.to_string())).collect();
        apply(&settings);
        reddont::test_hooks::capture_logs();
        reddont::upstream::install_crypto();
        let key = reddont::jwt_key::resolve_jwt_key(reddont::env::var("JWT_SECRET_KEY").as_deref()).unwrap();
        let app = Arc::new(App::start(key, false).await.expect("reddont starts"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = reddont::web::server::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await });
        let http = browser().build().unwrap();
        let db = Connection::open(dir.path().join("reddont.db")).unwrap();
        Site { app, web, db, dir, url, http, settings, log: RefCell::default() }
    }

    /// Changes settings while reddont runs.
    pub fn set(&mut self, changes: &[(&str, &str)]) {
        self.settings.extend(changes.iter().map(|(name, value)| (name.to_string(), value.to_string())));
        apply(&self.settings);
    }

    pub fn folder(&self) -> &Path {
        self.dir.path()
    }

    pub fn ask(&self, method: Method, route: &str) -> Ask<'_> {
        let request =
            Ask { site: self, method, route: route.into(), headers: Vec::new(), cookies: Vec::new(), body: None };
        request.with_cookie("csrf_token", CSRF)
    }

    pub fn get(&self, route: &str) -> Ask<'_> {
        self.ask(Method::GET, route)
    }

    /// A form, with the CSRF token unless the fields have one.
    pub fn post(&self, route: &str, fields: &[(&str, &str)]) -> Ask<'_> {
        let mut form = form_urlencoded::Serializer::new(String::new());
        if !fields.iter().any(|(name, _)| *name == "_csrf") {
            form.append_pair("_csrf", CSRF);
        }
        let body = form.extend_pairs(fields).finish();
        self.ask(Method::POST, route).body(body).header("content-type", "application/x-www-form-urlencoded")
    }

    /// What a page's scripts post, with the CSRF token in a header.
    pub fn post_json(&self, route: &str, body: Value) -> Ask<'_> {
        let request = self.ask(Method::POST, route).body(body.to_string());
        request.header("content-type", "application/json").header("x-csrf-token", CSRF)
    }

    /// The form under a comment or post, sent by a page's script.
    pub fn post_inline(&self, route: &str, fields: &[(&str, &str)]) -> Ask<'_> {
        self.post(route, fields).header("accept", "application/json").header("x-csrf-token", CSRF)
    }

    /// Adds an account that signs in with PASSWORD, and returns its ID.
    pub fn add_user(&self, username: &str, is_admin: bool) -> i64 {
        let password_hash = PASSWORD_HASH.trim();
        let user = NewUser { username, password_hash, is_admin, groups: "[]", ..NewUser::default() };
        self.app.db.add_user(&user).unwrap()
    }

    pub fn find(&self, username: &str) -> Option<User> {
        self.app.db.user_named(username).unwrap()
    }

    pub fn user(&self, id: i64) -> User {
        self.app.db.user(id).unwrap().expect("the account exists")
    }

    /// Runs one statement on reddont's database.
    pub fn run(&self, sql: &str, values: impl Params) {
        self.db.execute(sql, values).unwrap();
    }

    pub fn number(&self, sql: &str) -> i64 {
        self.db.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// The first column of every row.
    pub fn texts(&self, sql: &str) -> Vec<String> {
        let mut query = self.db.prepare(sql).unwrap();
        let rows = query.query_map([], |row| row.get::<_, Option<String>>(0)).unwrap();
        rows.map(|text| text.unwrap().unwrap_or_default()).collect()
    }

    /// Makes one kind of write fail, as a full disk or a damaged table would,
    /// until this goes. Reads still work.
    pub fn failing(&self, operation: &str, table: &str) -> Undo<'_> {
        let when = format!("BEFORE {operation} ON {table}");
        let trigger = format!(
            "CREATE TRIGGER simulated_failure {when} BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END"
        );
        self.db.execute_batch(&trigger).unwrap();
        Undo(&self.db, "DROP TRIGGER simulated_failure")
    }

    /// Holds the database until this goes, so reddont's queries fail with
    /// "database is locked".
    pub fn locked(&self) -> Undo<'_> {
        self.db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        Undo(&self.db, "ROLLBACK")
    }

    /// Holds one kind of work, such as hashing a password, once the request has
    /// got to it, makes a change meanwhile, and then lets it go on.
    pub async fn while_paused(&self, operation: &str, request: Ask<'_>, change: impl Future<Output = ()>) -> Page {
        let file = |state: &str| self.dir.path().join(format!("{operation}.{state}"));
        std::fs::write(file("pause"), "Pause the next operation").unwrap();
        let meanwhile = async {
            wait_until(&format!("the request pauses at {operation}"), || file("waiting").exists()).await;
            change.await;
            std::fs::remove_file(file("pause")).unwrap();
        };
        let page = tokio::join!(request, meanwhile).0;
        std::fs::remove_file(file("waiting")).unwrap();
        page
    }

    /// Everything logged so far, a line each.
    pub fn log(&self) -> String {
        let mut log = self.log.borrow_mut();
        for line in reddont::test_hooks::take_logs() {
            let args: Vec<String> = line["args"].as_array().unwrap().iter().map(plain).collect();
            log.push_str(&format!("[{}] {}\n", line["level"].as_str().unwrap().to_uppercase(), args.join(" ")));
        }
        log.clone()
    }

    pub async fn wait_for_log(&self, text: &str) {
        wait_until(&format!("the log has {text:?}"), || self.log().contains(text)).await;
    }
}

/// A client that shows each answer as it was sent.
pub fn browser() -> reqwest::ClientBuilder {
    reddont::upstream::install_crypto();
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy();
    client.no_gzip().no_brotli().no_deflate().no_zstd()
}

fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), String::from)
}

fn apply(settings: &BTreeMap<String, String>) {
    set_env(&settings.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect::<Vec<_>>());
}

pub async fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened that {what}");
}

/// Runs its SQL when it goes.
pub struct Undo<'a>(&'a Connection, &'static str);

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        self.0.execute_batch(self.1).unwrap();
    }
}

/// A session for these claims, good for an hour.
pub fn session(claims: Value) -> String {
    let expires = json!({ "exp": crate::support::now() + 3600 });
    sign_token(&crate::support::merge(expires, claims), SESSION_KEY.as_bytes())
}

/// Whom a session cookie signs in.
pub fn claims(token: &str) -> Value {
    verify_token(token, SESSION_KEY.as_bytes(), crate::support::now()).expect("reddont signed the session")
}

/// A request a browser makes. Awaiting it sends it.
pub struct Ask<'a> {
    site: &'a Site,
    method: Method,
    route: String,
    headers: Vec<(String, String)>,
    cookies: Vec<String>,
    body: Option<Vec<u8>>,
}

impl<'a> Ask<'a> {
    /// Signed in to this account.
    pub fn by(self, id: i64) -> Self {
        self.with_session(&session(json!({ "id": id })))
    }

    pub fn with_session(self, token: &str) -> Self {
        self.with_cookie("auth_token", token)
    }

    pub fn with_cookie(mut self, name: &str, value: &str) -> Self {
        let is_secure = self.site.settings["REDDONT_DISABLE_SSL"] != "true";
        self.cookies.push(format!("{}{name}={value}", if is_secure { "__Host-" } else { "" }));
        self
    }

    /// Replaces every cookie.
    pub fn cookies(mut self, cookies: &str) -> Self {
        self.cookies = vec![cookies.into()];
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(header, _)| header != name);
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = Some(body.into());
        self
    }

    async fn send(self) -> Page {
        let mut request = self.site.http.request(self.method, format!("{}{}", self.site.url, self.route));
        let cookies: Vec<String> = self.cookies.into_iter().filter(|cookie| !cookie.is_empty()).collect();
        if !cookies.is_empty() {
            request = request.header("cookie", cookies.join("; "));
        }
        for (name, value) in self.headers {
            request = request.header(name, value);
        }
        if let Some(body) = self.body {
            request = request.body(body);
        }
        Page::read(request).await
    }
}

impl<'a> IntoFuture for Ask<'a> {
    type Output = Page;
    type IntoFuture = std::pin::Pin<Box<dyn Future<Output = Page> + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.send())
    }
}

#[derive(Debug, PartialEq)]
pub struct Cookie {
    pub value: String,
    pub attributes: Vec<String>,
}

impl Cookie {
    #[track_caller]
    pub fn assert_attributes(&self, expected: &[&str]) {
        for attribute in expected {
            assert!(self.attributes.iter().any(|has| has == attribute), "no {attribute} in {:?}", self.attributes);
        }
    }

    pub fn has_domain(&self) -> bool {
        self.attributes.iter().any(|attribute| attribute.starts_with("domain="))
    }
}

/// What reddont answered.
#[derive(Debug)]
pub struct Page {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Page {
    pub async fn read(request: reqwest::RequestBuilder) -> Page {
        let response = request.send().await.expect("reddont answers");
        let (status, headers) = (response.status().as_u16(), response.headers().clone());
        Page { status, headers, body: response.bytes().await.expect("the answer is whole") }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }

    pub fn text(&self) -> &str {
        str::from_utf8(&self.body).expect("the answer is text")
    }

    /// The page, which has to have loaded.
    #[track_caller]
    pub fn html(&self) -> &str {
        assert_eq!(self.status, 200, "{}", self.text());
        self.text()
    }

    #[track_caller]
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| panic!("{} is not JSON", self.text()))
    }

    /// Where the answer sends the browser.
    #[track_caller]
    pub fn goes_to(&self) -> &str {
        assert!([302, 303].contains(&self.status), "{} {}", self.status, self.text());
        self.header("location").unwrap()
    }

    /// The path it sends the browser to, and the query.
    #[track_caller]
    pub fn redirect(&self) -> (String, BTreeMap<String, String>) {
        let (path, query) = self.goes_to().split_once('?').unwrap_or((self.goes_to(), ""));
        (path.into(), pairs(query))
    }

    /// The cookies it sets.
    pub fn cookies(&self) -> BTreeMap<String, Cookie> {
        let set = self.headers.get_all("set-cookie").iter().map(|cookie| cookie.to_str().unwrap());
        set.map(|cookie| {
            let mut parts = cookie.split(';').map(str::trim);
            let (name, value) = parts.next().unwrap().split_once('=').unwrap();
            (name.to_string(), Cookie { value: value.into(), attributes: parts.map(str::to_lowercase).collect() })
        })
        .collect()
    }

    /// The session it starts, or an empty one when it ends the session.
    pub fn session(&self) -> Option<String> {
        self.cookies().remove("auth_token").map(|cookie| cookie.value)
    }
}

/// For pages that shouldn't ask Reddit anything.
pub fn no_reddit(sent: &Sent) -> Reply {
    panic!("nothing should ask for {}", sent.url)
}
