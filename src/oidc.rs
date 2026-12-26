//! Sign-in with an OpenID Connect provider: the authorization code flow with
//! PKCE, state and nonce.
//!
//! The provider is only ever asked over HTTPS. Its ID token comes straight from
//! its token endpoint, so TLS vouches for it (OpenID Connect Core 3.1.3.7) and
//! its claims are checked rather than its signature.
use crate::crypto::{base64, base64_url, random_bytes, sha256, sign_token};
use crate::db::Db;
use crate::env::{self, split_csv};
use crate::js::{Json, encode_form, now_seconds, number, parse_int, show};
use crate::params::Params;
use crate::upstream::{Request, Response, Upstream};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use url::{Position, Url};

const TIMEOUT: Duration = Duration::from_secs(30);
/// How far the provider's clock may be from reddont's, in seconds.
const CLOCK_TOLERANCE: f64 = 30.0;
const GCM_TAG_LENGTH: usize = 16;
const IV_LENGTH: usize = 12;

#[derive(Clone, Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<crate::upstream::Error> for Error {
    fn from(error: crate::upstream::Error) -> Self {
        Error(error.to_string())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error(error.to_string())
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error(message.into()))
}

/// How reddont proves itself to the provider's token endpoint: the values of
/// OIDC_CLIENT_AUTH_METHOD.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ClientAuth {
    Post,
    Basic,
    Jwt,
    None,
}

const CLIENT_AUTH_METHODS: [(&str, ClientAuth); 4] = [
    ("client_secret_post", ClientAuth::Post),
    ("client_secret_basic", ClientAuth::Basic),
    ("client_secret_jwt", ClientAuth::Jwt),
    ("none", ClientAuth::None),
];

/// The configured method, or the default, with a warning, for one that can't
/// work.
fn client_auth_method() -> (&'static str, ClientAuth) {
    let default = CLIENT_AUTH_METHODS[0];
    let Some(method) = env::trimmed("OIDC_CLIENT_AUTH_METHOD").map(|method| method.to_lowercase()) else {
        return default;
    };
    if let Some(known) = CLIENT_AUTH_METHODS.into_iter().find(|(name, _)| *name == method) {
        return known;
    }
    let reason = if method == "private_key_jwt" {
        "OIDC_CLIENT_AUTH_METHOD is private_key_jwt, but reddont has no setting for a private key"
    } else {
        "OIDC_CLIENT_AUTH_METHOD isn't a method reddont knows"
    };
    let names = CLIENT_AUTH_METHODS.map(|(name, _)| name).join(", ");
    crate::warn!(format!("{reason}, so it uses {}. Set it to one of {names}.", default.0));
    default
}

/// The provider's metadata and reddont's registration with it.
struct Provider {
    metadata: Value,
    issuer: String,
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    auth: ClientAuth,
    /// Microsoft Entra ID's shared endpoints name a tenant in each token.
    is_entra: bool,
}

/// What a token request returned.
#[derive(Clone, Debug, Default)]
pub struct TokenSet {
    access_token: String,
    pub refresh_token: Option<String>,
    /// When the access token expires, in seconds since 1970.
    pub expires_at: Option<i64>,
    id_token: Option<Map<String, Value>>,
}

/// A sign-in under way: where to send the browser, and what its cookies keep.
pub struct SignIn {
    pub authorization_url: String,
    pub state: String,
    pub nonce: String,
    pub code_verifier: String,
}

pub struct Oidc {
    upstream: Upstream,
    provider: Option<Provider>,
    /// Encrypts stored refresh tokens.
    key: [u8; 32],
}

fn switch(name: &str, default: bool) -> bool {
    env::var(name).map_or(default, |value| env::is_true(&value) || value.eq_ignore_ascii_case("yes"))
}

impl Oidc {
    /// Reads the settings and asks the provider for its metadata. When that
    /// fails it logs why and OIDC stays off, so the server still starts.
    pub async fn initialize(upstream: Upstream, session_key: &str) -> Oidc {
        let mut oidc = Oidc { upstream, provider: None, key: sha256(session_key.as_bytes()) };
        if !switch("OIDC_ENABLED", false) {
            crate::info!("OIDC disabled (OIDC_ENABLED not true).");
            return oidc;
        }
        let settings = ["OIDC_ISSUER_URL", "OIDC_CLIENT_ID", "OIDC_CLIENT_SECRET", "OIDC_REDIRECT_URI"];
        let [Some(issuer_url), Some(client_id), Some(client_secret), Some(redirect_uri)] = settings.map(env::trimmed)
        else {
            crate::warn!(format!("OIDC disabled: missing required env vars. Need {}.", settings.join(", ")));
            return oidc;
        };
        crate::debug!(format!("[OIDC] Initializing with issuer: {issuer_url}"));
        crate::debug!(format!("[OIDC] Client ID: {client_id}"));
        crate::debug!(format!("[OIDC] Redirect URI: {redirect_uri}"));

        let (method, auth) = client_auth_method();
        let metadata = match oidc.discover(&issuer_url).await {
            Ok(metadata) => metadata,
            Err(error) => {
                crate::error!(
                    "OIDC initialization failed. Falling back to other auth methods.",
                    crate::logger::error_value(&error)
                );
                return oidc;
            }
        };
        crate::debug!("[OIDC] Discovery completed successfully");
        crate::debug!(format!("Using OIDC client authentication method: {method}"));
        if let Some(accepted) = metadata.at("token_endpoint_auth_methods_supported").as_array()
            && !accepted.iter().any(|accepted| accepted == method)
        {
            let accepted = accepted.iter().map(show).collect::<Vec<_>>().join(", ");
            crate::warn!(format!(
                "The OIDC provider doesn't list {method} among the ways a client can sign in to its token endpoint ({accepted}), so signing in may fail. Set OIDC_CLIENT_AUTH_METHOD to the one your client is registered for."
            ));
        }
        oidc.provider = Some(Provider {
            issuer: show(metadata.at("issuer")),
            is_entra: is_entra(&issuer_url),
            metadata,
            client_id,
            client_secret,
            redirect_uri,
            auth,
        });
        crate::info!("OIDC initialized successfully.");
        oidc
    }

    pub fn is_enabled(&self) -> bool {
        self.provider.is_some()
    }

    fn provider(&self) -> Result<&Provider, Error> {
        self.provider.as_ref().ok_or_else(|| Error("OIDC not enabled".into()))
    }

    async fn discover(&self, issuer_url: &str) -> Result<Value, Error> {
        let server = Url::parse(issuer_url).map_err(|_| Error("OIDC_ISSUER_URL is not a URL".into()))?;
        require_https(&server)?;
        let is_document = server.as_str().contains("/.well-known/");
        let mut url = server.clone();
        if !is_document {
            let path = url.path().strip_suffix('/').unwrap_or(url.path());
            url.set_path(&format!("{path}/.well-known/openid-configuration"));
        }
        let response = self.upstream.send(provider_request(Request::get(url.as_str()))).await?;
        if response.status() != 200 {
            return fail(format!("the provider's metadata answered with status {}", response.status()));
        }
        let metadata = Value::Object(json_object(response).await?);
        let Some(issuer) = metadata.text("issuer") else { return fail("the provider's metadata has no issuer") };
        let matches = Url::parse(issuer).is_ok_and(|issuer| issuer == server);
        let is_b2c = server.host_str().is_some_and(|host| host.ends_with(".b2clogin.com"));
        if !is_document && !matches && !is_entra(issuer_url) && !is_b2c {
            return fail("discovered metadata issuer does not match the expected issuer");
        }
        Ok(metadata)
    }

    pub fn start(&self) -> Result<SignIn, Error> {
        let provider = self.provider()?;
        let [state, nonce, code_verifier] = [(); 3].map(|()| base64_url(&random_bytes::<32>()));
        let challenge = base64_url(&sha256(code_verifier.as_bytes()));
        crate::debug!("[OIDC] Starting authorization flow");
        let scope = env::trimmed("OIDC_SCOPE").unwrap_or_else(|| "openid profile email".into());
        let mut url = provider.endpoint("authorization_endpoint")?;
        url.query_pairs_mut().extend_pairs([
            ("scope", scope.as_str()),
            ("redirect_uri", &provider.redirect_uri),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("client_id", &provider.client_id),
            ("response_type", "code"),
        ]);
        Ok(SignIn { authorization_url: url.into(), state, nonce, code_verifier })
    }

    /// Trades the callback's code for tokens, and returns them with the
    /// identity's claims, which always include `sub`.
    pub async fn finish(
        &self,
        query: &Value,
        state: &str,
        nonce: &str,
        code_verifier: &str,
    ) -> Result<(TokenSet, Value), Error> {
        let provider = self.provider()?;
        crate::debug!("[OIDC] Processing callback");
        let code = provider.check_callback(query, state)?;
        let mut redirect_uri =
            Url::parse(&provider.redirect_uri).map_err(|_| Error("OIDC_REDIRECT_URI is not a URL".into()))?;
        redirect_uri.set_query(None);
        redirect_uri.set_fragment(None);
        let grant = Params::new()
            .with("redirect_uri", redirect_uri.as_str())
            .with("code", code)
            .with("code_verifier", code_verifier);
        let tokens = self.request_tokens(provider, "authorization_code", grant).await?;
        let Some(claims) = &tokens.id_token else { return fail("the token response has no ID token") };
        match claims.get("nonce") {
            None => return fail("the ID token has no nonce claim"),
            Some(claimed) if claimed != nonce => return fail("unexpected ID token nonce claim value"),
            Some(_) => {}
        }
        crate::debug!(format!("[OIDC] ID token claim keys: {}", keys(claims)));
        let subject = claims.get("sub").and_then(Value::as_str).filter(|sub| !sub.is_empty());
        let Some(subject) = subject else {
            crate::error!(format!("[OIDC] Missing sub claim. Available claims: {}", keys(claims)));
            return fail("OIDC provider did not return sub claim");
        };

        // Userinfo has claims, like groups, that may not be in the ID token. It
        // is checked to describe the ID token's subject; it then only fills in
        // what the ID token leaves out and never overrides its claims.
        let mut merged = match self.userinfo(provider, &tokens.access_token, subject).await {
            Ok(userinfo) => {
                crate::debug!(format!("[OIDC] UserInfo claim keys: {}", keys(&userinfo)));
                userinfo
            }
            Err(error) => {
                crate::warn!("[OIDC] Failed to fetch userinfo (continuing without it):", error.to_string());
                Map::new()
            }
        };
        merged.extend(claims.clone());
        crate::debug!(format!("[OIDC] Merged claim keys: {}", keys(&merged)));
        Ok((tokens, Value::Object(merged)))
    }

    async fn request_tokens(&self, provider: &Provider, grant: &str, fields: Params) -> Result<TokenSet, Error> {
        let url = provider.endpoint("token_endpoint")?;
        let mut fields = fields.with("grant_type", grant);
        let mut authorization = None;
        match provider.auth {
            ClientAuth::Post => {
                fields = fields.with("client_id", &provider.client_id).with("client_secret", &provider.client_secret);
            }
            ClientAuth::Basic => {
                let pair =
                    format!("{}:{}", encode_strictly(&provider.client_id), encode_strictly(&provider.client_secret));
                authorization = Some(format!("Basic {}", base64(pair.as_bytes())));
            }
            ClientAuth::Jwt => {
                fields = fields
                    .with("client_id", &provider.client_id)
                    .with("client_assertion_type", "urn:ietf:params:oauth:client-assertion-type:jwt-bearer")
                    .with("client_assertion", provider.assertion());
            }
            ClientAuth::None => fields = fields.with("client_id", &provider.client_id),
        }
        let mut request = provider_request(Request::post(url.as_str(), fields.encode()));
        if let Some(authorization) = authorization {
            request = request.header("Authorization", authorization);
        }
        let response = self.upstream.send(request).await?;
        let status = response.status();
        if status != 200 {
            let details = response.json().await.unwrap_or(Value::Null);
            return match details.text("error") {
                Some(code) => {
                    let description = details.text("error_description").map(|text| format!(": {text}"));
                    fail(format!("the token endpoint answered {code}{}", description.unwrap_or_default()))
                }
                None => fail(format!("the token endpoint answered with status {status}")),
            };
        }
        provider.read_tokens(&Value::Object(json_object(response).await?))
    }

    async fn userinfo(&self, provider: &Provider, token: &str, subject: &str) -> Result<Map<String, Value>, Error> {
        let url = provider.endpoint("userinfo_endpoint")?;
        let request = provider_request(Request::get(url.as_str()))
            .header("Accept", "application/json, application/jwt")
            .header("Authorization", format!("Bearer {token}"));
        let response = self.upstream.send(request).await?;
        if response.status() != 200 {
            return fail(format!("the userinfo endpoint answered with status {}", response.status()));
        }
        let is_jwt = response.header("content-type").is_some_and(|kind| media_type(kind) == "application/jwt");
        let claims = if is_jwt {
            let claims = provider.read_jwt(&response.text().await?, "userinfo_signing_alg_values_supported", None)?;
            if claims.contains_key("aud") {
                provider.check_audience(&claims)?;
            }
            if claims.contains_key("iss") {
                provider.check_issuer(&claims)?;
            }
            claims
        } else {
            json_object(response).await?
        };
        if claims.get("sub").and_then(Value::as_str) != Some(subject) {
            return fail("unexpected userinfo sub value");
        }
        Ok(claims)
    }

    /// Asks the provider for new tokens with the user's stored refresh token.
    pub async fn refresh(&self, db: &Db, user_id: i64) -> Result<bool, Error> {
        #[cfg(feature = "test-hooks")]
        if crate::test_hooks::holds_token_refresh().await {
            return Ok(false);
        }
        let Some(provider) = &self.provider else { return Ok(false) };
        let Some(stored) = db.user(user_id)?.and_then(|user| user.oidc_refresh_token) else { return Ok(false) };
        let Some(refresh_token) = self.decrypt(&stored)? else {
            crate::warn!("OIDC refresh token could not be decrypted.");
            return Ok(false);
        };
        let grant = Params::from([("refresh_token", refresh_token.as_str())]);
        let tokens = match self.request_tokens(provider, "refresh_token", grant).await {
            Ok(tokens) => tokens,
            Err(error) => {
                crate::error!("OIDC token refresh failed.", crate::logger::error_value(&error));
                return Ok(false);
            }
        };
        let refresh_token = tokens.refresh_token.unwrap_or(refresh_token);
        db.set_oidc_tokens(user_id, &self.encrypt(&refresh_token), tokens.expires_at)?;
        Ok(true)
    }

    fn cipher(&self) -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &self.key).expect("the key has 32 bytes"))
    }

    /// The token as the database keeps it: its IV, tag and ciphertext.
    pub fn encrypt(&self, token: &str) -> String {
        let iv = random_bytes::<IV_LENGTH>();
        let mut text = token.as_bytes().to_vec();
        let tag = self
            .cipher()
            .seal_in_place_separate_tag(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut text)
            .expect("a token is short enough to encrypt");
        format!("{}.{}.{}", base64(&iv), base64(tag.as_ref()), base64(&text))
    }

    /// None for text `encrypt` didn't write, and an error for a token another
    /// key encrypted.
    pub fn decrypt(&self, stored: &str) -> Result<Option<String>, Error> {
        let parts: Option<Vec<Vec<u8>>> = stored.split('.').map(|part| STANDARD.decode(part).ok()).collect();
        let Some([iv, tag, text]) = parts.as_deref() else { return Ok(None) };
        let Ok(iv) = <[u8; IV_LENGTH]>::try_from(iv.as_slice()) else { return Ok(None) };
        // `encrypt` writes GCM's full 16-byte tag. One cut short would be far
        // easier to forge.
        if tag.len() != GCM_TAG_LENGTH {
            return Ok(None);
        }
        let mut sealed = [text.as_slice(), tag].concat();
        let opened = self.cipher().open_in_place(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut sealed);
        match opened.ok().and_then(|text| std::str::from_utf8(text).ok()) {
            Some(token) => Ok(Some(token.to_string())),
            None => fail("the stored refresh token was encrypted with another key"),
        }
    }
}

impl Provider {
    fn endpoint(&self, name: &str) -> Result<Url, Error> {
        let url = self.metadata.text(name).and_then(|url| Url::parse(url).ok());
        let url = url.ok_or_else(|| Error(format!("the provider's metadata has no valid {name}")))?;
        require_https(&url)?;
        Ok(url)
    }

    /// The authorization code in a callback that belongs to this sign-in.
    fn check_callback(&self, query: &Value, state: &str) -> Result<String, Error> {
        let given = |name: &str| Some(show(query.get(name)?));
        let present = |name: &str| given(name).filter(|value| !value.is_empty());
        if present("response").is_some() {
            return fail("the provider sent a JARM response, which reddont does not read");
        }
        match present("iss") {
            None if self.metadata.is("authorization_response_iss_parameter_supported") => {
                return fail("response parameter \"iss\" (issuer) missing");
            }
            Some(issuer) if issuer != self.issuer => {
                return fail("unexpected \"iss\" (issuer) response parameter value");
            }
            _ => {}
        }
        match given("state") {
            None => return fail("response parameter \"state\" missing"),
            Some(given) if given != state => return fail("unexpected \"state\" response parameter value"),
            Some(_) => {}
        }
        if let Some(code) = present("error") {
            let description = present("error_description").map(|text| format!(": {text}"));
            return fail(format!("the provider refused the sign-in: {code}{}", description.unwrap_or_default()));
        }
        if given("id_token").is_some() || given("token").is_some() {
            return fail("implicit and hybrid flows are not supported");
        }
        present("code").ok_or_else(|| Error("the callback has no authorization code".into()))
    }

    /// Signs reddont in to the token endpoint with a short-lived token.
    fn assertion(&self) -> String {
        let now = now_seconds();
        let claims = json!({
            "jti": base64_url(&random_bytes::<32>()),
            "aud": self.issuer,
            "exp": now + 60,
            "iat": now,
            "nbf": now,
            "iss": self.client_id,
            "sub": self.client_id,
        });
        sign_token(&claims, self.client_secret.as_bytes())
    }

    fn read_tokens(&self, body: &Value) -> Result<TokenSet, Error> {
        let Some(access_token) = body.text("access_token") else {
            return fail("the token response has no access token");
        };
        let token_type = body.text("token_type").unwrap_or("");
        if !token_type.eq_ignore_ascii_case("bearer") && !token_type.eq_ignore_ascii_case("dpop") {
            return fail("the token response has an unsupported token type");
        }
        if body.has("refresh_token") && body.text("refresh_token").is_none() {
            return fail("the token response has an unusable refresh token");
        }
        let expires_in = match body.get("expires_in") {
            None => None,
            Some(Value::String(seconds)) => parse_int(seconds),
            Some(seconds) => Some(number(seconds)).filter(|seconds| seconds.is_finite()).map(|seconds| seconds as i64),
        };
        if body.has("expires_in") && !expires_in.is_some_and(|seconds| seconds >= 0) {
            return fail("the token response has an unusable lifetime");
        }
        let id_token = match body.get("id_token") {
            None => None,
            Some(token) => Some(self.read_id_token(token.as_str().unwrap_or(""))?),
        };
        let stated = Some(number(body.at("expires_at"))).filter(|at| at.is_finite() && *at != 0.0);
        let lasting = expires_in.filter(|seconds| *seconds != 0).map(|seconds| now_seconds() + seconds);
        Ok(TokenSet {
            access_token: access_token.to_string(),
            refresh_token: body.text("refresh_token").map(String::from),
            expires_at: stated.map(|at| at as i64).or(lasting),
            id_token,
        })
    }

    fn read_id_token(&self, token: &str) -> Result<Map<String, Value>, Error> {
        let claims = self.read_jwt(token, "id_token_signing_alg_values_supported", Some("RS256"))?;
        for claim in ["aud", "exp", "iat", "iss", "sub"] {
            if !claims.contains_key(claim) {
                return fail(format!("the ID token has no {claim} claim"));
            }
        }
        self.check_issuer(&claims)?;
        self.check_audience(&claims)?;
        if !claims["sub"].is_string() {
            return fail("unexpected ID token sub claim type");
        }
        // A token for several clients has to name the one it was issued to.
        let several = claims["aud"].as_array().is_some_and(|audiences| audiences.len() != 1);
        if several && claims.get("azp").and_then(Value::as_str) != Some(&self.client_id) {
            return fail("unexpected ID token azp claim value");
        }
        Ok(claims)
    }

    fn check_issuer(&self, claims: &Map<String, Value>) -> Result<(), Error> {
        let mut expected = self.issuer.clone();
        if self.is_entra {
            let tenant = claims.get("tid").and_then(Value::as_str).unwrap_or("");
            expected = expected.replace("{tenantid}", tenant);
        }
        if claims.get("iss").and_then(Value::as_str) == Some(&expected) {
            return Ok(());
        }
        fail("unexpected token iss claim value")
    }

    fn check_audience(&self, claims: &Map<String, Value>) -> Result<(), Error> {
        let mine = |audience: &Value| audience.as_str() == Some(&self.client_id);
        let audience = claims.get("aud").unwrap_or(&Value::Null);
        if mine(audience) || audience.as_array().is_some_and(|audiences| audiences.iter().any(mine)) {
            return Ok(());
        }
        fail("unexpected token aud claim value")
    }

    /// A token's claims, once its algorithm is one the provider's metadata
    /// lists (or the fallback, without a list) and its times are right.
    fn read_jwt(&self, token: &str, algorithms: &str, fallback: Option<&str>) -> Result<Map<String, Value>, Error> {
        let parts: Vec<&str> = token.split('.').collect();
        let [header, payload, _signature] = parts[..] else { return fail("the token is not a signed JWT") };
        let decode = |part: &str| -> Option<Map<String, Value>> {
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok()?).ok()
        };
        let Some(header) = decode(header) else { return fail("the token's header is not base64url JSON") };
        let algorithm = header.get("alg").and_then(Value::as_str).unwrap_or("");
        let allowed = match self.metadata.at(algorithms).as_array() {
            Some(listed) => listed.iter().any(|listed| listed == algorithm),
            None => fallback == Some(algorithm),
        };
        if !allowed {
            return fail("unexpected token alg header");
        }
        if header.contains_key("crit") {
            return fail("the token's header asks for an extension reddont does not know");
        }
        let Some(claims) = decode(payload) else { return fail("the token's payload is not base64url JSON") };
        let time = |claim: &str| match claims.get(claim) {
            None => Ok(None),
            Some(Value::Number(time)) => Ok(time.as_f64()),
            Some(_) => fail(format!("unexpected token {claim} claim type")),
        };
        let now = now_seconds() as f64;
        time("iat")?;
        if time("exp")?.is_some_and(|expires| expires <= now - CLOCK_TOLERANCE) {
            return fail("the token has expired");
        }
        if time("nbf")?.is_some_and(|starts| starts > now + CLOCK_TOLERANCE) {
            return fail("the token is not valid yet");
        }
        Ok(claims)
    }
}

fn is_entra(issuer_url: &str) -> bool {
    Url::parse(issuer_url).is_ok_and(|url| &url[..Position::BeforePath] == "https://login.microsoftonline.com")
}

fn require_https(url: &Url) -> Result<(), Error> {
    if url.scheme() == "https" { Ok(()) } else { fail("only requests to HTTPS are allowed") }
}

fn provider_request(request: Request) -> Request {
    request
        .header("Accept", "application/json")
        .header("User-Agent", "reddont")
        .manual_redirects()
        .deadline(Some(Instant::now() + TIMEOUT))
}

fn media_type(content_type: &str) -> String {
    content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

async fn json_object(response: Response) -> Result<Map<String, Value>, Error> {
    match response.json().await {
        Ok(Value::Object(body)) => Ok(body),
        _ => fail("the provider's answer is not a JSON object"),
    }
}

/// Form encoding that leaves only letters and digits as they are, as HTTP
/// Basic credentials take it (RFC 6749 section 2.3.1).
fn encode_strictly(text: &str) -> String {
    let encoded = encode_form([("", text)]);
    let mut out = String::new();
    for c in encoded.trim_start_matches('=').chars() {
        match c {
            '*' | '-' | '.' | '_' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn keys(claims: &Map<String, Value>) -> String {
    claims.keys().map(String::as_str).collect::<Vec<_>>().join(", ")
}

/// A claim by a path such as "realm_access.roles" or "roles[0]".
fn claim_by_path<'a>(claims: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = claims;
    for part in path.split('.') {
        let (name, index) = match part.strip_suffix(']').and_then(|part| part.rsplit_once('[')) {
            Some((name, index)) => (name, Some(index.parse::<usize>().ok()?)),
            None => (part, None),
        };
        if name.is_empty() || name.contains('[') {
            return None;
        }
        current = match current {
            Value::Array(items) => items.get(name.parse::<usize>().ok()?)?,
            current => current.get(name)?,
        };
        if let Some(index) = index {
            current = current.as_array()?.get(index)?;
        }
    }
    Some(current)
}

fn normalize_groups(value: Option<&Value>) -> Vec<String> {
    let names = |items: &[Value]| -> Vec<String> {
        items.iter().map(|item| show(item).trim().to_string()).filter(|name| !name.is_empty()).collect()
    };
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => names(items),
        // Many providers send comma-separated text; if not, this still works.
        Some(Value::String(text)) => split_csv(text),
        // Some use objects like { roles: [...] }; try common shapes.
        Some(object @ Value::Object(_)) => {
            let listed = object.at("roles").as_array().or_else(|| object.at("groups").as_array());
            listed.map_or_else(Vec::new, |items| names(items))
        }
        Some(other) => vec![show(other)],
    }
}

fn setting(names: &[&str], default: &str) -> String {
    names.iter().find_map(|name| env::non_empty(name)).unwrap_or_else(|| default.into())
}

pub fn groups_from_claims(claims: &Value) -> Vec<String> {
    let claim = setting(&["OIDC_GROUP_CLAIM", "OIDC_ADMIN_CLAIM"], "groups");
    let groups = normalize_groups(claim_by_path(claims, &claim));
    crate::debug!(format!("[OIDC] Extracted groups from claim '{claim}': {}", json!(groups)));
    groups
}

pub fn is_allowed_by_groups(groups: &[String]) -> bool {
    let allowed = split_csv(&env::var("OIDC_ALLOWED_GROUPS").unwrap_or_default());
    if allowed.is_empty() {
        crate::debug!("[OIDC] No OIDC_ALLOWED_GROUPS set, allowing all groups");
        return true;
    }
    let allowed_here =
        allowed.iter().any(|name| groups.iter().any(|group| group.to_lowercase() == name.to_lowercase()));
    crate::debug!(format!(
        "[OIDC] Group authorization check: user groups={}, allowed={}, result={allowed_here}",
        json!(groups),
        json!(allowed)
    ));
    allowed_here
}

pub fn is_admin_from_claims(claims: &Value, groups: &[String]) -> bool {
    let claim = setting(&["OIDC_ADMIN_CLAIM", "OIDC_GROUP_CLAIM"], "groups");
    let admin = setting(&["OIDC_ADMIN_VALUE"], "admin").to_lowercase();
    // If the admin claim isn't the groups, the groups still count.
    let listed = normalize_groups(claim_by_path(claims, &claim));
    let is_admin = groups.iter().chain(&listed).any(|group| group.to_lowercase() == admin);
    crate::debug!(format!("[OIDC] Admin check: groups={}, adminValue={admin}, result={is_admin}", json!(groups)));
    is_admin
}

/// The username for an OIDC identity, which can also link it to an existing
/// account of that name. Anyone can type an email address, so it counts only
/// when the provider has verified it; a display name (`name`) never counts.
pub fn username_from_claims(claims: &Value) -> Option<String> {
    let claim = |name: &str| claims.at(name).as_str().map(str::trim).filter(|text| !text.is_empty()).map(String::from);
    let verified = match claims.at("email_verified") {
        Value::Bool(verified) => *verified,
        // Some providers send the string "true".
        Value::String(verified) => verified.trim().eq_ignore_ascii_case("true"),
        _ => false,
    };
    claim("preferred_username")
        .or_else(|| claim("email").filter(|_| verified))
        .or_else(|| claim("upn"))
        .or_else(|| claim("sub"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISSUER: &str = "https://idp.test";

    fn provider(changes: Value) -> Provider {
        let mut metadata = json!({
            "issuer": ISSUER,
            "token_endpoint": "https://idp.test/token",
            "id_token_signing_alg_values_supported": ["RS256"],
        });
        for (name, value) in changes.as_object().unwrap() {
            metadata[name] = value.clone();
        }
        Provider {
            issuer: show(metadata.at("issuer")),
            metadata,
            client_id: "reddont".into(),
            client_secret: "secret".into(),
            redirect_uri: "https://reddont.test/callback".into(),
            auth: ClientAuth::Post,
            is_entra: false,
        }
    }

    fn token(header: Value, claims: Value) -> String {
        [header, claims].map(|part| base64_url(part.to_string().as_bytes())).join(".") + ".signature"
    }

    /// The claims every ID token has, with `changes` over them; null takes a
    /// claim out.
    fn claims(changes: Value) -> Value {
        let now = now_seconds();
        let mut claims = json!({ "iss": ISSUER, "aud": "reddont", "sub": "user-1", "iat": now, "exp": now + 300 });
        for (name, value) in changes.as_object().unwrap() {
            claims[name] = value.clone();
        }
        claims.as_object_mut().unwrap().retain(|_, value| !value.is_null());
        claims
    }

    fn id_token(changes: Value) -> String {
        token(json!({ "alg": "RS256" }), claims(changes))
    }

    fn refusal<T>(result: Result<T, Error>) -> String {
        result.err().expect("it should have been refused").to_string()
    }

    #[test]
    fn a_callback_belongs_to_the_sign_in_that_asked_for_it() {
        let usual = provider(json!({}));
        let names_itself = provider(json!({ "authorization_response_iss_parameter_supported": true }));
        let code = usual.check_callback(&json!({ "state": "s", "code": "c", "iss": ISSUER }), "s");
        assert_eq!(code.unwrap(), "c");
        for (provider, query, reason) in [
            (&usual, json!({ "state": "s", "response": "jwt" }), "JARM"),
            (&names_itself, json!({ "state": "s", "code": "c" }), "\"iss\" (issuer) missing"),
            (&usual, json!({ "state": "s", "code": "c", "iss": "https://evil.test" }), "unexpected \"iss\""),
            (&usual, json!({ "code": "c" }), "\"state\" missing"),
            (&usual, json!({ "state": "other", "code": "c" }), "unexpected \"state\""),
            (&usual, json!({ "state": "s", "error": "access_denied" }), "refused the sign-in: access_denied"),
            (
                &usual,
                json!({ "state": "s", "error": "access_denied", "error_description": "Not today" }),
                "access_denied: Not today",
            ),
            (&usual, json!({ "state": "s", "code": "c", "id_token": "t" }), "implicit and hybrid"),
            (&usual, json!({ "state": "s" }), "no authorization code"),
        ] {
            let message = refusal(provider.check_callback(&query, "s"));
            assert!(message.contains(reason), "{query}: {message}");
        }
    }

    #[test]
    fn an_unusable_token_response_is_refused() {
        let provider = provider(json!({}));
        for (body, reason) in [
            (json!({}), "no access token"),
            (json!({ "access_token": "a", "token_type": "mac" }), "unsupported token type"),
            (json!({ "access_token": "a", "token_type": "bearer", "refresh_token": 7 }), "unusable refresh token"),
            (json!({ "access_token": "a", "token_type": "bearer", "expires_in": "soon" }), "unusable lifetime"),
            (json!({ "access_token": "a", "token_type": "bearer", "expires_in": -5 }), "unusable lifetime"),
            (json!({ "access_token": "a", "token_type": "bearer", "id_token": "one.part" }), "not a signed JWT"),
        ] {
            let message = refusal(provider.read_tokens(&body));
            assert!(message.contains(reason), "{body}: {message}");
        }
        let lasting = provider.read_tokens(&json!({ "access_token": "a", "token_type": "Bearer", "expires_in": "60" }));
        assert!(lasting.unwrap().expires_at.unwrap() >= now_seconds() + 59);
    }

    #[test]
    fn an_id_token_is_the_providers_and_for_this_client() {
        let provider = provider(json!({}));
        assert_eq!(provider.read_id_token(&id_token(json!({}))).unwrap()["sub"], "user-1");
        let shared = json!({ "aud": ["reddont", "other"], "azp": "reddont" });
        assert!(provider.read_id_token(&id_token(shared)).is_ok());
        for (changes, reason) in [
            (json!({ "exp": null }), "no exp claim"),
            (json!({ "sub": 7 }), "sub claim type"),
            (json!({ "iss": "https://evil.test" }), "iss claim value"),
            (json!({ "aud": "other" }), "aud claim value"),
            (json!({ "aud": ["reddont", "other"] }), "azp claim value"),
            (json!({ "exp": "later" }), "exp claim type"),
            (json!({ "exp": now_seconds() - 60 }), "has expired"),
            (json!({ "nbf": now_seconds() + 60 }), "not valid yet"),
        ] {
            let message = refusal(provider.read_id_token(&id_token(changes.clone())));
            assert!(message.contains(reason), "{changes}: {message}");
        }
    }

    #[test]
    fn a_token_has_an_algorithm_the_provider_uses() {
        let listed = provider(json!({}));
        let unlisted = provider(json!({ "id_token_signing_alg_values_supported": null }));
        assert!(unlisted.read_id_token(&id_token(json!({}))).is_ok());
        for (provider, header, reason) in [
            (&listed, json!({ "alg": "none" }), "alg header"),
            (&unlisted, json!({ "alg": "HS256" }), "alg header"),
            (&listed, json!({ "alg": "RS256", "crit": ["exp"] }), "extension"),
        ] {
            let message = refusal(provider.read_id_token(&token(header.clone(), claims(json!({})))));
            assert!(message.contains(reason), "{header}: {message}");
        }
        assert!(refusal(listed.read_id_token("!.!.!")).contains("header is not"));
        let header = base64_url(br#"{"alg":"RS256"}"#);
        assert!(refusal(listed.read_id_token(&format!("{header}.!.!"))).contains("payload is not"));
    }

    #[test]
    fn entra_names_the_tenant_in_each_token() {
        let mut provider = provider(json!({ "issuer": "https://login.microsoftonline.com/{tenantid}/v2.0" }));
        provider.is_entra = true;
        let issuer = "https://login.microsoftonline.com/home/v2.0";
        assert!(provider.read_id_token(&id_token(json!({ "iss": issuer, "tid": "home" }))).is_ok());
        assert!(provider.read_id_token(&id_token(json!({ "iss": issuer, "tid": "away" }))).is_err());
    }

    #[test]
    fn a_claims_path_reads_objects_and_lists() {
        let claims = json!({ "teams": [{ "name": "a" }, { "name": "b" }], "nested": [["c"]] });
        for (path, found) in
            [("teams.1.name", Some("b")), ("teams[0].name", Some("a")), ("teams..name", None), ("nested[0][0]", None)]
        {
            assert_eq!(claim_by_path(&claims, path).and_then(Value::as_str), found, "{path}");
        }
    }

    #[tokio::test]
    async fn a_refresh_reports_a_database_it_cannot_read() {
        // Its name is random, and only this test uses it.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let dir = std::env::temp_dir().join(format!("reddont-oidc-{}", crate::crypto::hex(&random_bytes::<8>())));
        let db = Db::open_in(dir.clone()).unwrap();
        let other = rusqlite::Connection::open(dir.join("reddont.db")).unwrap();
        other.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE").unwrap();
        let oidc = Oidc { upstream: Upstream::new(true), provider: Some(provider(json!({}))), key: [0; 32] };
        let message = refusal(oidc.refresh(&db, 1).await);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(message.contains("locked"), "{message}");
    }
}
