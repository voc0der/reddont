//! The pages, written as maud templates. Reddit's JSON goes into them as it
//! came, so they escape everything except the HTML Reddit renders itself.
mod accounts;
mod comment;
mod dashboard;
mod feed;
pub mod format;
mod icons;
mod layout;
pub mod media;
mod parts;
mod post;
mod search;
mod thread;
mod writing;

pub use accounts::{SignIn, UserForm};
pub use comment::Comments;
pub use dashboard::Dashboard;
pub use feed::{Feed, FeedError, History, Saved, SavedPage};
pub use layout::{Here, Tab};
pub use post::Posts;
pub use search::PostSearch;
pub use thread::Thread;
pub use writing::{Compose, Edit, StartCleanup};

use crate::db::User;
use crate::geddit::Account;
use crate::utils::assets::Assets;
use std::collections::HashSet;
use std::sync::Arc;

/// What every page is drawn with: who reads it and how they like it.
#[derive(Clone)]
pub struct Page {
    pub assets: Arc<Assets>,
    /// REDDONT_THEME, the name of an extra stylesheet.
    pub theme: Option<String>,
    pub csrf: String,
    pub user: Option<User>,
    /// The view, sort and time range in the page's address.
    pub query: ViewQuery,
    /// Whether the reader can post, vote and reply on Reddit.
    pub can_write: bool,
    /// Whether Reddit's media comes through reddont.
    pub proxy_media: bool,
    /// The Reddit account the reader writes as.
    pub account: Option<Account>,
    /// The reader's subscriptions, by name.
    pub subscriptions: Vec<String>,
    /// The fullnames the reader saved.
    pub saved: HashSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ViewQuery {
    pub view: Option<String>,
    pub sort: Option<String>,
    pub t: Option<String>,
}

impl Page {
    /// The view links keep: "compact" or "card".
    pub fn view(&self) -> &str {
        self.query.view.as_deref().unwrap_or("compact")
    }

    pub fn is_card(&self) -> bool {
        self.view() == "card"
    }

    /// The sort links keep, with its time range.
    pub fn sort(&self) -> String {
        match (&self.query.sort, &self.query.t) {
            (Some(sort), Some(t)) => format!("{sort}&t={t}"),
            (Some(sort), None) => sort.clone(),
            (None, _) => "hot".into(),
        }
    }

    fn user_theme(&self) -> Option<&str> {
        self.user.as_ref()?.theme_preference.as_deref()
    }

    fn infinite_scroll(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.infinite_scroll)
    }

    fn high_res(&self) -> bool {
        self.user.as_ref().is_none_or(|user| user.high_res_thumbnails)
    }

    fn shows_nsfw(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.show_nsfw_thumbnails)
    }

    /// Saving is a preference, off until the reader turns it on.
    fn can_save(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.enable_saving)
    }

    fn has_saved(&self, name: &str) -> bool {
        self.can_save() && self.saved.contains(&name.to_lowercase())
    }
}
