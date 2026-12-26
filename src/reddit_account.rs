//! The Reddit account a write credential signs in as: its name and karma.
//! Pages compare the name with each post's and comment's author to offer edit
//! and delete on the reader's own, and the desktop header shows the karma.
//! Reddit is asked once per credential and the answer kept for ten minutes, so
//! the karma stays about as fresh as old reddit's; a lookup that fails is asked
//! again after a minute. Requests made while one is pending share it. Entries
//! are keyed by a hash of the credential, never the credential itself.
use crate::crypto::sha256;
use crate::geddit::{Account, Geddit};
use crate::js::now_ms;
use crate::reddit_auth::Credential;
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use std::sync::{Arc, Mutex};

const KEPT_MS: f64 = 10.0 * 60.0 * 1000.0;
const RETRY_MS: f64 = 60.0 * 1000.0;
const MAX_ACCOUNTS: usize = 500;

pub type Lookup = Shared<BoxFuture<'static, Option<Account>>>;

struct Entry {
    key: [u8; 32],
    expires: f64,
    account: Lookup,
}

#[derive(Clone)]
pub struct Accounts {
    reddit: Geddit,
    /// Oldest first.
    entries: Arc<Mutex<Vec<Entry>>>,
}

impl Accounts {
    pub fn new(reddit: Geddit) -> Self {
        Accounts { reddit, entries: Arc::default() }
    }

    /// The credential's account, or None without a credential or an answer.
    pub async fn get(&self, credential: Option<&Credential>) -> Option<Account> {
        self.lookup(credential?).await
    }

    pub async fn name(&self, credential: Option<&Credential>) -> Option<String> {
        self.get(credential).await.map(|account| account.name)
    }

    /// Starts the lookup, unless there's a pending or recent one.
    pub fn lookup(&self, credential: &Credential) -> Lookup {
        let key = sha256(credential.to_json().to_string().as_bytes());
        let mut entries = self.entries.lock().unwrap();
        if let Some(cached) = entries.iter().find(|entry| entry.key == key && entry.expires > now_ms()) {
            return cached.account.clone();
        }
        let (accounts, credential) = (self.clone(), credential.clone());
        let asking = tokio::spawn(async move {
            let account = accounts.reddit.account(&credential).await;
            let expires = now_ms() + if account.is_some() { KEPT_MS } else { RETRY_MS };
            let mut entries = accounts.entries.lock().unwrap();
            entries.iter_mut().filter(|entry| entry.key == key).for_each(|entry| entry.expires = expires);
            account
        });
        let account = asking.map(|account| account.ok().flatten()).boxed().shared();
        entries.retain(|entry| entry.key != key);
        entries.push(Entry { key, expires: f64::INFINITY, account: account.clone() });
        if entries.len() > MAX_ACCOUNTS {
            entries.remove(0);
        }
        account
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No lookup gets to run here: this test never waits.
    #[tokio::test]
    async fn only_so_many_accounts_are_kept() {
        let accounts = Accounts::new(Geddit::new(crate::upstream::Upstream::new(true)));
        let credential = |number: usize| Credential { cookie: Some(format!("session={number}")), ..Default::default() };
        for number in 0..=MAX_ACCOUNTS {
            drop(accounts.lookup(&credential(number)));
        }
        drop(accounts.lookup(&credential(MAX_ACCOUNTS)));
        let entries = accounts.entries.lock().unwrap();
        assert_eq!(entries.len(), MAX_ACCOUNTS);
        assert!(entries[0].key == sha256(credential(1).to_json().to_string().as_bytes()));
    }
}
