//! Random tokens, digests and the session tokens' signature.
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use aws_lc_rs::{digest, hmac};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::Value;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).expect("the system has a source of randomness");
    bytes
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, data).as_ref().try_into().expect("SHA-256 is 32 bytes long")
}

pub fn base64_url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Whether two secrets are the same, without the time taken saying how much of
/// them matches.
pub fn same_secret(a: &str, b: &str) -> bool {
    // Digests have one length, so comparing them gives neither secret's away.
    let key = hmac::Key::new(hmac::HMAC_SHA256, &random_bytes::<32>());
    let tag = hmac::sign(&key, a.as_bytes());
    hmac::verify(&key, b.as_bytes(), tag.as_ref()).is_ok()
}

#[derive(Debug, PartialEq)]
pub enum TokenError {
    Expired,
    Invalid(&'static str),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            TokenError::Expired => "jwt expired",
            TokenError::Invalid(why) => why,
        })
    }
}

/// A JSON Web Token signed with HMAC-SHA-256 ("HS256").
pub fn sign_token(claims: &Value, key: &[u8]) -> String {
    let signed =
        format!("{}.{}", base64_url(br#"{"alg":"HS256","typ":"JWT"}"#), base64_url(claims.to_string().as_bytes()));
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), signed.as_bytes());
    format!("{signed}.{}", base64_url(tag.as_ref()))
}

/// The claims of a token this key signed, unless it has expired. Only HS256 is
/// accepted, whatever the token's own header asks for.
pub fn verify_token(token: &str, key: &[u8], now: i64) -> Result<Value, TokenError> {
    let (signed, signature) = token.rsplit_once('.').ok_or(TokenError::Invalid("jwt malformed"))?;
    let (header, payload) = signed.split_once('.').ok_or(TokenError::Invalid("jwt malformed"))?;
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| TokenError::Invalid("invalid token"));
    let read =
        |part: &str| serde_json::from_slice::<Value>(&decode(part)?).map_err(|_| TokenError::Invalid("invalid token"));
    if read(header)?["alg"] != "HS256" {
        return Err(TokenError::Invalid("invalid algorithm"));
    }
    hmac::verify(&hmac::Key::new(hmac::HMAC_SHA256, key), signed.as_bytes(), &decode(signature)?)
        .map_err(|_| TokenError::Invalid("invalid signature"))?;
    let claims = read(payload)?;
    if let Some(not_before) = claims.get("nbf")
        && !not_before.as_f64().is_some_and(|not_before| not_before <= now as f64)
    {
        return Err(TokenError::Invalid("jwt not active"));
    }
    if let Some(expires) = claims.get("exp") {
        let expires = expires.as_f64().ok_or(TokenError::Invalid("invalid exp value"))?;
        if now as f64 >= expires {
            return Err(TokenError::Expired);
        }
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tokens_verify_only_with_their_key_and_before_they_expire() {
        let token = sign_token(&json!({ "id": 7, "exp": 1000 }), b"key");
        assert_eq!(verify_token(&token, b"key", 999).unwrap()["id"], 7);
        assert_eq!(verify_token(&token, b"key", 1000), Err(TokenError::Expired));
        assert_eq!(verify_token(&token, b"other", 999), Err(TokenError::Invalid("invalid signature")));
    }

    #[test]
    fn unsigned_and_altered_tokens_are_refused() {
        let claims = base64_url(br#"{"id":1}"#);
        let unsigned = format!("{}.{claims}.", base64_url(br#"{"alg":"none"}"#));
        assert_eq!(verify_token(&unsigned, b"key", 0), Err(TokenError::Invalid("invalid algorithm")));
        let token = sign_token(&json!({ "id": 1 }), b"key");
        let altered = token.replacen(&claims, &base64_url(br#"{"id":2}"#), 1);
        assert!(verify_token(&altered, b"key", 0).is_err());
        assert!(verify_token("nonsense", b"key", 0).is_err());
    }

    #[test]
    fn secrets_compare_by_value() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
    }

    #[test]
    fn a_token_counts_only_from_its_start() {
        let token = sign_token(&json!({ "nbf": 100 }), b"key");
        assert_eq!(verify_token(&token, b"key", 99), Err(TokenError::Invalid("jwt not active")));
        assert!(verify_token(&token, b"key", 100).is_ok());
        let odd = sign_token(&json!({ "nbf": "soon" }), b"key");
        assert_eq!(verify_token(&odd, b"key", 100), Err(TokenError::Invalid("jwt not active")));
        assert_eq!(TokenError::Expired.to_string(), "jwt expired");
    }
}
