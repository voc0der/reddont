//! Requests to Reddit, its media hosts and the OIDC provider.
use crate::env;
use bytes::Bytes;
use futures_util::{Stream, TryStreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, redirect};
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use rustls::{ClientConfig, RootCertStore};
use serde_json::Value;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use url::Url;

/// What went wrong with a request, in one line.
#[derive(Clone, Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    /// The innermost cause says the most, such as "Connection refused". The
    /// address is left out, as it can hold a search.
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            return Error("The operation timed out.".into());
        }
        let error = error.without_url();
        let mut cause: &dyn std::error::Error = &error;
        while let Some(deeper) = cause.source() {
            cause = deeper;
        }
        Error(cause.to_string())
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    method: Method,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    follow_redirects: bool,
    deadline: Option<Instant>,
}

impl Request {
    fn new(method: Method, url: impl Into<String>) -> Self {
        Request { method, url: url.into(), headers: Vec::new(), body: None, follow_redirects: true, deadline: None }
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new(Method::GET, url)
    }

    pub fn head(url: impl Into<String>) -> Self {
        Self::new(Method::HEAD, url)
    }

    /// Posts an encoded form.
    pub fn post(url: impl Into<String>, form: String) -> Self {
        let mut request =
            Self::new(Method::POST, url).header("Content-Type", "application/x-www-form-urlencoded;charset=UTF-8");
        request.body = Some(form);
        request
    }

    /// Sets a header, in its place when it's there already.
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        match self.headers.iter_mut().find(|(known, _)| known.eq_ignore_ascii_case(name)) {
            Some((_, known)) => *known = value.into(),
            None => self.headers.push((name.to_string(), value.into())),
        }
        self
    }

    /// Hands redirects back instead of following them.
    pub fn manual_redirects(mut self) -> Self {
        self.follow_redirects = false;
        self
    }

    /// Gives up at this time, the response's body included.
    pub fn deadline(mut self, deadline: Option<Instant>) -> Self {
        self.deadline = deadline;
        self
    }
}

pub struct Response(reqwest::Response);

impl Response {
    pub fn status(&self) -> u16 {
        self.0.status().as_u16()
    }

    pub fn ok(&self) -> bool {
        self.0.status().is_success()
    }

    pub fn is_redirect(&self) -> bool {
        self.0.status().is_redirection()
    }

    pub fn headers(&self) -> &HeaderMap {
        self.0.headers()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.0.headers().get(name)?.to_str().ok()
    }

    pub async fn text(self) -> Result<String, Error> {
        Ok(self.0.text().await?)
    }

    pub async fn json(self) -> Result<Value, Error> {
        let body = self.0.bytes().await?;
        crate::js::parse_json(&body).ok_or_else(|| Error("Failed to parse JSON".into()))
    }

    pub fn stream(self) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static {
        self.0.bytes_stream().map_err(|error| std::io::Error::other(Error::from(error)))
    }
}

/// Two connection pools, as a client either follows redirects or doesn't.
#[derive(Clone)]
pub struct Upstream(Arc<Clients>);

struct Clients {
    following: Client,
    manual: Client,
}

static CRYPTO: Once = Once::new();

/// Makes aws-lc the TLS library, for the server's own TLS too.
pub fn install_crypto() {
    CRYPTO.call_once(|| {
        let _ = aws_lc_rs::default_provider().install_default();
    });
}

/// The public certificate authorities, as Mozilla lists them.
fn public_authorities() -> RootCertStore {
    RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }
}

/// Those and the ones in this file, such as the one behind a single sign-on
/// provider on a home network.
fn authorities_with(file: &str) -> Result<RootCertStore, Box<dyn std::error::Error>> {
    let mut trusted = public_authorities();
    let public = trusted.len();
    for certificate in CertificateDer::pem_file_iter(file)? {
        trusted.add(certificate?)?;
    }
    if trusted.len() == public {
        return Err("The file has none in PEM format".into());
    }
    Ok(trusted)
}

fn tls_settings() -> ClientConfig {
    // Bun read this setting, hence its name.
    let trusted = env::non_empty("NODE_EXTRA_CA_CERTS").and_then(|file| {
        authorities_with(&file)
            .inspect_err(|error| {
                crate::warn!("The certificates in NODE_EXTRA_CA_CERTS can't be used:", error.to_string())
            })
            .ok()
    });
    let mut settings = ClientConfig::builder_with_provider(aws_lc_rs::default_provider().into())
        .with_safe_default_protocol_versions()
        .expect("the library has the usual TLS versions")
        .with_root_certificates(trusted.unwrap_or_else(public_authorities))
        .with_no_client_auth();
    settings.alpn_protocols = vec![b"http/1.1".to_vec()];
    settings
}

impl Upstream {
    /// `compressed` accepts compressed bodies and unpacks them; without it,
    /// bodies come as the server sends them.
    pub fn new(compressed: bool) -> Self {
        install_crypto();
        let tls = tls_settings();
        let build = |redirects| {
            Client::builder()
                .tls_backend_preconfigured(tls.clone())
                .redirect(redirects)
                .referer(false)
                .http1_only()
                .http1_title_case_headers()
                .gzip(compressed)
                .brotli(compressed)
                .deflate(compressed)
                .zstd(compressed)
                .connect_timeout(Duration::from_secs(30))
                .build()
                .expect("the TLS settings are valid")
        };
        Upstream(Arc::new(Clients {
            following: build(redirect::Policy::limited(20)),
            manual: build(redirect::Policy::none()),
        }))
    }

    pub async fn send(&self, request: Request) -> Result<Response, Error> {
        // This module's own tests use servers of theirs.
        #[cfg(all(feature = "test-hooks", not(test)))]
        let request = crate::test_hooks::redirect_upstream(request);
        let url = Url::parse(&request.url).map_err(|_| Error("The address is invalid".into()))?;
        let mut headers = HeaderMap::new();
        for (name, value) in &request.headers {
            let name = HeaderName::try_from(name).map_err(|_| Error("A header's name is invalid".into()))?;
            let value = HeaderValue::from_str(value).map_err(|_| Error(format!("The {name} header is invalid")))?;
            headers.insert(name, value);
        }
        let client = if request.follow_redirects { &self.0.following } else { &self.0.manual };
        let mut builder = client.request(request.method, url).headers(headers);
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        if let Some(deadline) = request.deadline {
            builder = builder.timeout(deadline.saturating_duration_since(Instant::now()));
        }
        let response = builder.send().await?;
        #[cfg(feature = "test-hooks")]
        if let Some(message) = response.headers().get("x-test-upstream-error") {
            let message = message.to_str().ok().and_then(crate::js::decode_component);
            return Err(Error(message.unwrap_or_default()));
        }
        Ok(Response(response))
    }
}

/// The parts of a request the test suite's stand-in for `fetch` is given.
#[cfg(feature = "test-hooks")]
impl Request {
    pub fn describe(&self) -> Value {
        let headers: serde_json::Map<String, Value> =
            self.headers.iter().map(|(name, value)| (name.clone(), value.clone().into())).collect();
        serde_json::json!({
            "url": self.url,
            "method": self.method.as_str(),
            "headers": headers,
            "body": self.body,
            "redirect": if self.follow_redirects { "follow" } else { "manual" },
        })
    }

    pub fn sent_to(self, url: &str, description: String) -> Self {
        let mut request = Request::new(Method::POST, url).header("Content-Type", "application/json");
        request.body = Some(description);
        request.follow_redirects = false;
        request.deadline = self.deadline;
        request
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The address of a server that takes connections and never answers.
    pub fn silent_server() -> (std::net::TcpListener, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        (listener, address)
    }

    #[tokio::test]
    async fn an_error_says_what_went_wrong_but_not_the_address() {
        let (server, address) = silent_server();
        let upstream = Upstream::new(true);
        let late = upstream.send(Request::get(address.as_str()).deadline(Some(Instant::now()))).await;
        assert_eq!(late.err().unwrap().to_string(), "The operation timed out.");
        drop(server);
        let refused = upstream.send(Request::get(format!("{address}search?q=private"))).await;
        let message = refused.err().unwrap().to_string();
        assert!(message.contains("refused") && !message.contains("private"), "{message}");
    }

    #[tokio::test]
    async fn a_request_that_cannot_be_written_is_not_sent() {
        let upstream = Upstream::new(true);
        for request in [
            Request::get("/no-host"),
            Request::get("http://127.0.0.1:0/").header("Not a name", "x"),
            Request::get("http://127.0.0.1:0/").header("Cookie", "a\nb"),
        ] {
            assert!(upstream.send(request).await.err().unwrap().to_string().contains("invalid"));
        }
    }
}
