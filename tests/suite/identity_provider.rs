//! A small OpenID provider, so reddont's discovery, PKCE, token and userinfo
//! requests all happen.
use crate::support::{merge, now, pairs};
use crate::web::{Reply, Sent};
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::{rand::SystemRandom, signature};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use reddont::crypto::{base64_url, sha256, verify_token};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};

pub const ISSUER: &str = "https://idp.test";
pub const CLIENT_SECRET: &str = "client-secret";

/// The settings of a reddont that signs in with this provider.
pub const PROVIDER: [(&str, &str); 5] = [
    ("OIDC_ENABLED", "true"),
    ("OIDC_ISSUER_URL", ISSUER),
    ("OIDC_CLIENT_ID", "reddont"),
    ("OIDC_CLIENT_SECRET", CLIENT_SECRET),
    ("OIDC_REDIRECT_URI", "https://reddont.test/auth/oidc/callback"),
];

static SIGNER: LazyLock<KeyPair> = LazyLock::new(|| KeyPair::generate(KeySize::Rsa2048).unwrap());

/// A code that carries the provider's answer, so a test chooses the account:
///
/// - `nonce`, `codeChallenge`: from the authorization request
/// - `claims`: the ID token's claims, including `sub`
/// - `userinfo`: what the userinfo endpoint sends, as claims or a signed token,
///   or "fail" for a server error
/// - `refreshToken`, `expiresAt`
/// - `expiresIn`: an hour, unless null leaves it out
pub fn authorization_code(details: &Value) -> String {
    base64_url(details.to_string().as_bytes())
}

pub fn pkce_challenge(verifier: &str) -> String {
    base64_url(&sha256(verifier.as_bytes()))
}

/// How a request to the token endpoint proves it's from the client.
pub fn client_authentication(sent: &Sent) -> &'static str {
    let form = pairs(&sent.body);
    match sent.header("authorization") {
        Some(basic) if basic.starts_with("Basic ") => "client_secret_basic",
        _ if form.contains_key("client_secret") => "client_secret_post",
        _ if form.contains_key("client_assertion") => "client_secret_jwt",
        _ => "none",
    }
}

fn is_client(sent: &Sent, form: &BTreeMap<String, String>) -> bool {
    let is = |name: &str, value: &str| form.get(name).is_some_and(|given| given == value);
    match client_authentication(sent) {
        "client_secret_basic" => {
            let credentials = STANDARD.decode(&sent.header("authorization").unwrap()["Basic ".len()..]).unwrap();
            // Each half is percent-encoded (RFC 6749, section 2.3.1).
            let credentials = percent_encoding::percent_decode(&credentials).decode_utf8().unwrap();
            credentials == format!("reddont:{CLIENT_SECRET}")
        }
        "client_secret_post" => is("client_id", "reddont") && is("client_secret", CLIENT_SECRET),
        "client_secret_jwt" => {
            let claims = verify_token(&form["client_assertion"], CLIENT_SECRET.as_bytes(), now());
            is("client_assertion_type", "urn:ietf:params:oauth:client-assertion-type:jwt-bearer")
                && claims.is_ok_and(|claims| {
                    claims["aud"] == ISSUER && claims["iss"] == "reddont" && claims["sub"] == "reddont"
                })
        }
        _ => is("client_id", "reddont"),
    }
}

fn id_token(claims: &Value, nonce: &Value) -> String {
    let mut claims =
        merge(claims.clone(), json!({ "iss": ISSUER, "aud": "reddont", "iat": now(), "exp": now() + 300 }));
    if !nonce.is_null() {
        claims["nonce"] = nonce.clone();
    }
    let header = json!({ "alg": "RS256", "typ": "JWT", "kid": "test" });
    let signed = format!("{}.{}", base64_url(header.to_string().as_bytes()), base64_url(claims.to_string().as_bytes()));
    let mut signature = vec![0; SIGNER.public_modulus_len()];
    SIGNER.sign(&signature::RSA_PKCS1_SHA256, &SystemRandom::new(), signed.as_bytes(), &mut signature).unwrap();
    format!("{signed}.{}", base64_url(&signature))
}

fn refusal(error: &str, status: u16) -> Reply {
    Reply::json(json!({ "error": error })).status(status)
}

fn metadata(auth_methods: &[&str]) -> Value {
    json!({
        "issuer": ISSUER,
        "authorization_endpoint": format!("{ISSUER}/authorize"),
        "token_endpoint": format!("{ISSUER}/token"),
        "userinfo_endpoint": format!("{ISSUER}/userinfo"),
        "jwks_uri": format!("{ISSUER}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "userinfo_signing_alg_values_supported": ["HS256"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": auth_methods,
    })
}

/// A provider that takes both usual ways for a client to prove itself.
pub fn provider() -> impl Fn(&Sent) -> Reply + Send + Sync + 'static {
    provider_accepting(&["client_secret_basic", "client_secret_post"])
}

/// A provider that refuses clients proving themselves in any other way.
pub fn provider_accepting(auth_methods: &'static [&'static str]) -> impl Fn(&Sent) -> Reply + Send + Sync + 'static {
    let userinfo: Mutex<HashMap<String, Value>> = Mutex::default();
    let tokens = move |grant: &Value, userinfo: &Mutex<HashMap<String, Value>>| {
        let access_token = reddont::crypto::hex(&reddont::crypto::random_bytes::<16>());
        let mut answer = json!({ "access_token": access_token, "token_type": "Bearer" });
        match grant.get("expiresIn") {
            None => answer["expires_in"] = json!(3600),
            Some(Value::Null) => {}
            Some(seconds) => answer["expires_in"] = seconds.clone(),
        }
        if let Some(expires_at) = grant.get("expiresAt") {
            answer["expires_at"] = expires_at.clone();
        }
        if let Some(claims) = grant.get("claims") {
            let info = grant.get("userinfo").cloned().unwrap_or_else(|| json!({ "sub": claims["sub"] }));
            userinfo.lock().unwrap().insert(access_token, info);
            answer["id_token"] = json!(id_token(claims, &grant["nonce"]));
        }
        if let Some(refresh_token) = grant.get("refreshToken") {
            answer["refresh_token"] = refresh_token.clone();
        }
        Reply::json(answer)
    };
    move |sent| {
        let form = pairs(&sent.body);
        let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
        match sent.url.path() {
            "/.well-known/openid-configuration" => Reply::json(metadata(auth_methods)),
            // Another issuer here, which names no page to send readers to.
            "/incomplete/.well-known/openid-configuration" => {
                let mut metadata = merge(metadata(auth_methods), json!({ "issuer": format!("{ISSUER}/incomplete") }));
                metadata.as_object_mut().unwrap().remove("authorization_endpoint");
                Reply::json(metadata)
            }
            "/token" if !is_client(sent, &form) || !auth_methods.contains(&client_authentication(sent)) => {
                refusal("invalid_client", 401)
            }
            "/token" if field("grant_type") == "authorization_code" => {
                let grant = URL_SAFE_NO_PAD.decode(field("code")).unwrap_or_default();
                match serde_json::from_slice::<Value>(&grant) {
                    Ok(grant) if grant["codeChallenge"] == pkce_challenge(field("code_verifier")) => {
                        tokens(&grant, &userinfo)
                    }
                    _ => refusal("invalid_grant", 400),
                }
            }
            "/token" => match field("refresh_token") {
                "revoked" => refusal("invalid_grant", 400),
                // "rotate-N" is replaced on use; others are kept.
                token => tokens(
                    &match token.strip_prefix("rotate-").and_then(|number| number.parse::<u32>().ok()) {
                        Some(number) => json!({ "refreshToken": format!("rotate-{}", number + 1) }),
                        None => json!({}),
                    },
                    &userinfo,
                ),
            },
            "/userinfo" => {
                let token = sent.header("authorization").and_then(|header| header.strip_prefix("Bearer "));
                match userinfo.lock().unwrap().get(token.unwrap_or_default()) {
                    None => refusal("invalid_token", 401),
                    Some(info) if info == "fail" => Reply::new(503, "Unavailable"),
                    Some(Value::String(token)) => {
                        Reply::new(200, token.clone()).header("content-type", "application/jwt; charset=utf-8")
                    }
                    Some(info) => Reply::json(info.clone()),
                }
            }
            _ => Reply::new(404, "Not found"),
        }
    }
}
