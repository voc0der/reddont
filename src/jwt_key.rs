//! The key that signs sessions; hashed, it also encrypts stored OIDC refresh
//! tokens. JWT_SECRET_KEY keeps it across restarts. When that's unset or
//! blank, each start makes a random 256-bit key, so sessions and refresh
//! tokens last only until the next restart, and no one can work the key out.
//!
//! A configured key needs at least MIN_JWT_KEY_LENGTH characters, not counting
//! whitespace around it. Anyone with an account holds a token it signs, and
//! could guess a short key from that offline, then sign tokens as anyone.
//! Rather than run with one, or quietly swap in a random key that would sign
//! everyone out at every restart, reddont refuses to start. The message never
//! includes the key.
//!
//! It also refuses a private key, public key or certificate in PEM format. A
//! public key or certificate is no secret, so anyone could sign tokens with
//! it, and a private key that has another use shouldn't sign sessions too.
use crate::crypto::{hex, random_bytes};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

pub const MIN_JWT_KEY_LENGTH: usize = 32;

#[derive(Clone, Debug)]
pub struct JwtKey {
    pub key: String,
    pub generated: bool,
}

/// Whether text holds a readable PEM key or certificate. One that can't be
/// read, such as an encrypted key, is as good a secret as any other text.
fn is_pem_key(text: &str) -> bool {
    const LABELS: [&str; 7] = [
        "PRIVATE KEY",
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
        "DSA PRIVATE KEY",
        "PUBLIC KEY",
        "RSA PUBLIC KEY",
        "CERTIFICATE",
    ];
    LABELS.iter().any(|label| {
        let (begin, end) = (format!("-----BEGIN {label}-----"), format!("-----END {label}-----"));
        // The markers count only on lines of their own.
        let mut lines = text.lines().map(str::trim_end).skip_while(|line| *line != begin).skip(1);
        let encoded: String = lines.by_ref().take_while(|line| *line != end).collect();
        // Every one of these is a DER sequence that fills the rest.
        STANDARD.decode(encoded).is_ok_and(|der| is_der_sequence(&der))
    })
}

fn is_der_sequence(der: &[u8]) -> bool {
    let (Some(0x30), Some(&length)) = (der.first(), der.get(1)) else { return false };
    if length < 0x80 {
        return der.len() == 2 + usize::from(length);
    }
    let size = usize::from(length & 0x7f);
    let Some(bytes) = der.get(2..2 + size).filter(|_| (1..=4).contains(&size)) else { return false };
    der.len() == 2 + size + bytes.iter().fold(0, |length, byte| length << 8 | usize::from(*byte))
}

pub fn resolve_jwt_key(configured: Option<&str>) -> Result<JwtKey, String> {
    let Some(key) = configured.filter(|key| !key.trim().is_empty()) else {
        return Ok(JwtKey { key: hex(&random_bytes::<32>()), generated: true });
    };
    if key.trim().chars().count() < MIN_JWT_KEY_LENGTH {
        return Err(format!(
            "JWT_SECRET_KEY is shorter than {MIN_JWT_KEY_LENGTH} characters, so reddont did not start. Set it to a long random value, such as the output of `openssl rand -hex 32`. Changing it signs everyone out once."
        ));
    }
    if is_pem_key(key) {
        return Err(
            "JWT_SECRET_KEY is a private key, public key or certificate, which can't be used to sign sessions, so reddont did not start. Set it to a long random value, such as the output of `openssl rand -hex 32`."
                .into(),
        );
    }
    Ok(JwtKey { key: key.to_string(), generated: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_certificates_are_no_session_secret() {
        let pem =
            |der: &[u8]| format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", STANDARD.encode(der));
        let short = [&[0x30, 0x20][..], &[1; 0x20]].concat();
        let long = [&[0x30, 0x81, 0x90][..], &[1; 0x90]].concat();
        for der in [short, long] {
            assert!(is_pem_key(&pem(&der)));
            assert!(!is_pem_key(&pem(&der[1..])));
            assert!(!is_pem_key(&pem(&der[..der.len() - 1])));
        }
    }
}
