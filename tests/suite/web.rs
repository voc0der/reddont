//! A stand-in for the internet. reddont's requests come here instead, and the
//! test says what each gets.
use crate::support::{pairs, set_upstream};
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::Url;

/// A request reddont sent.
#[derive(Clone, Debug)]
pub struct Sent {
    pub method: String,
    pub url: Url,
    pub headers: Value,
    pub body: String,
    pub follows_redirects: bool,
}

impl Sent {
    fn read(request: &Value) -> Self {
        let text = |name: &str| request[name].as_str().unwrap_or_default().to_string();
        Sent {
            method: text("method"),
            url: Url::parse(&text("url")).expect("reddont asks for a valid address"),
            headers: request["headers"].clone(),
            body: text("body"),
            follows_redirects: request["redirect"] == "follow",
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let mut headers = self.headers.as_object().unwrap().iter();
        headers.find(|(header, _)| header.eq_ignore_ascii_case(name)).and_then(|(_, value)| value.as_str())
    }

    pub fn params(&self) -> BTreeMap<String, String> {
        pairs(self.url.query().unwrap_or(""))
    }

    pub fn param(&self, name: &str) -> String {
        self.params().remove(name).unwrap_or_default()
    }

    pub fn host(&self) -> &str {
        self.url.host_str().unwrap()
    }

    /// The address without its query.
    pub fn address(&self) -> String {
        format!("{}{}", self.url.origin().ascii_serialization(), self.url.path())
    }

    /// The path and query.
    pub fn target(&self) -> String {
        self.url[url::Position::BeforePath..].to_string()
    }
}

#[derive(Clone, Debug)]
pub struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Bytes,
    delay: Duration,
    breaks: bool,
}

impl Reply {
    pub fn new(status: u16, body: impl Into<Bytes>) -> Self {
        Reply { status, headers: Vec::new(), body: body.into(), delay: Duration::ZERO, breaks: false }
    }

    pub fn json(body: Value) -> Self {
        Reply::new(200, body.to_string()).header("content-type", "application/json")
    }

    pub fn html(body: impl Into<String>) -> Self {
        Reply::new(200, body.into()).header("content-type", "text/html; charset=UTF-8")
    }

    /// The page Reddit sends when it refuses a request.
    pub fn blocked() -> Self {
        Reply::new(403, "<html>blocked</html>")
    }

    pub fn redirect(status: u16, location: &str) -> Self {
        Reply::new(status, "").header("location", location)
    }

    /// The connection fails with this message.
    pub fn failed(message: &str) -> Self {
        let message = percent_encoding::utf8_percent_encode(message, percent_encoding::NON_ALPHANUMERIC);
        Reply::new(599, "").header("x-test-upstream-error", &message.to_string())
    }

    pub fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(header, _)| header != name);
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// The connection drops once the body is sent.
    pub fn breaking(mut self) -> Self {
        self.breaks = true;
        self
    }

    /// What the stand-in browser's scripts get of it.
    pub fn describe(&self) -> Value {
        let headers: serde_json::Map<_, _> =
            self.headers.iter().map(|(name, value)| (name.clone(), value.as_str().into())).collect();
        serde_json::json!({ "status": self.status, "headers": headers, "body": str::from_utf8(&self.body).unwrap() })
    }

    async fn send(self) -> Response<Body> {
        tokio::time::sleep(self.delay).await;
        let body = if self.breaks {
            let sent = futures_util::stream::iter([Ok(self.body)]);
            let dropped = futures_util::stream::once(async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Err(std::io::Error::other("connection reset"))
            });
            Body::from_stream(futures_util::StreamExt::chain(sent, dropped))
        } else {
            Body::from(self.body)
        };
        let mut response = Response::builder().status(StatusCode::from_u16(self.status).unwrap());
        for (name, value) in self.headers {
            response = response.header(name, value);
        }
        response.body(body).unwrap()
    }
}

type Answer = Arc<dyn Fn(&Sent) -> Reply + Send + Sync>;

#[derive(Clone)]
pub struct Web {
    url: String,
    sent: Arc<Mutex<Vec<Sent>>>,
    answer: Arc<Mutex<Answer>>,
}

impl Web {
    /// Takes over this test's internet.
    pub async fn start(answer: impl Fn(&Sent) -> Reply + Send + Sync + 'static) -> Web {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let web = Web { url, sent: Arc::default(), answer: Arc::new(Mutex::new(Arc::new(answer))) };
        let state = web.clone();
        let router = axum::Router::new().fallback(move |request: Request| {
            let web = state.clone();
            async move {
                let body = to_bytes(request.into_body(), usize::MAX).await.unwrap();
                let sent = Sent::read(&serde_json::from_slice(&body).expect("reddont describes its request"));
                let answer = web.answer.lock().unwrap().clone();
                web.sent.lock().unwrap().push(sent.clone());
                answer(&sent).send().await
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await });
        set_upstream(&web.url);
        web
    }

    /// Answers differently from here on, and forgets the requests so far.
    pub fn answer(&self, answer: impl Fn(&Sent) -> Reply + Send + Sync + 'static) {
        *self.answer.lock().unwrap() = Arc::new(answer);
        self.forget();
    }

    pub fn forget(&self) {
        self.sent.lock().unwrap().clear();
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }

    pub fn addresses(&self) -> Vec<String> {
        self.sent().iter().map(Sent::address).collect()
    }

    pub fn urls(&self) -> Vec<String> {
        self.sent().iter().map(|sent| sent.url.to_string()).collect()
    }

    pub fn targets(&self) -> Vec<String> {
        self.sent().iter().map(Sent::target).collect()
    }
}
