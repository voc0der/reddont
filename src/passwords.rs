//! Password hashes: Argon2id in the standard "$argon2id$..." form, with the
//! settings every earlier release used.
use crate::crypto::{base64, random_bytes};
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};

/// 64 MiB and two passes.
fn argon2() -> Argon2<'static> {
    let params = Params::new(65536, 2, 1, None).expect("the parameters are in range");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Runs away from the server's own threads, as hashing takes a while on
/// purpose.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, std::io::Error> {
    #[cfg(feature = "test-hooks")]
    crate::test_hooks::before_password_work().await;
    tokio::task::spawn_blocking(work).await.map_err(std::io::Error::other)
}

pub async fn hash(password: &str) -> Result<String, std::io::Error> {
    let password = password.to_string();
    let hash = apart(move || argon2().hash_password(password.as_bytes()).map(|hash| hash.to_string()));
    hash.await?.map_err(|error| std::io::Error::other(error.to_string()))
}

/// Whether the password matches. The hash says which settings made it.
pub async fn verify(password: &str, hash: &str) -> Result<bool, std::io::Error> {
    let (password, hash) = (password.to_string(), hash.to_string());
    apart(move || {
        PasswordHash::new(&hash).is_ok_and(|hash| argon2().verify_password(password.as_bytes(), &hash).is_ok())
    })
    .await
}

/// A password nobody knows, for an account that signs in some other way.
pub fn random() -> String {
    base64(&random_bytes::<39>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_from_earlier_releases_still_verify() {
        // Bun.password.hash("correct horse").
        let hash = include_str!("../tests/fixtures/bun-password-hash.txt").trim();
        assert!(verify("correct horse", hash).await.unwrap());
        assert!(!verify("correct horsE", hash).await.unwrap());
        assert!(!verify("correct horse", "not a hash").await.unwrap());
    }

    #[tokio::test]
    async fn a_new_hash_verifies_and_keeps_the_settings() {
        let hash = hash("pa55 w\u{f6}rd").await.unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=65536,t=2,p=1$"), "{hash}");
        assert!(verify("pa55 w\u{f6}rd", &hash).await.unwrap());
    }
}
