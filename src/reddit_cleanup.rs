//! "Delete all reddit posts" and "Edit all reddit posts" on the dashboard:
//! delete every post the reader's Reddit account made, or replace the text of
//! every text post, and with `include_comments` every comment too. A job runs
//! in the background, one request at a time, paced so Reddit doesn't rate limit
//! the account. Each reddont user has at most one. Its progress lives in memory
//! for the dashboard, so a restart forgets it; running it again picks up what
//! is left.
use crate::db::Db;
use crate::geddit::{Geddit, WriteError};
use crate::js::{Json, length, now_ms};
use crate::params::Params;
use crate::reddit_account::Accounts;
use crate::reddit_auth::{Credential, write_credential};
use crate::utils::reddit_html::decode;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// Reddit lists at most the newest 1,000 of each. Deleting those lets older
/// ones appear, so delete lists again until a pass finds nothing new, up to
/// this many passes. Edited things stay listed, so edit makes one pass.
const MAX_DELETE_PASSES: usize = 10;
const LISTED: usize = 1000;
const RATE_LIMIT_RETRIES: usize = 3;
/// A credential Reddit stops accepting fails every write: stop rather than
/// fail each one.
const MAX_FAILURES_IN_A_ROW: usize = 5;
pub const MAX_TEXT_LENGTH: usize = 10000;

/// The pause between writes, and the wait after Reddit rate limits the account.
#[derive(Clone, Copy)]
struct Timing {
    interval: Duration,
    rate_limited: Duration,
}

fn timing() -> Timing {
    let timing = Timing { interval: Duration::from_secs(2), rate_limited: Duration::from_secs(60) };
    #[cfg(feature = "test-hooks")]
    let timing = crate::test_hooks::cleanup_timing()
        .map_or(timing, |(interval, rate_limited)| Timing { interval, rate_limited });
    timing
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Delete,
    /// Replaces each text with this one.
    Edit(String),
}

impl Action {
    fn name(&self) -> &'static str {
        match self {
            Action::Delete => "delete",
            Action::Edit(_) => "edit",
        }
    }
    fn doing(&self) -> &'static str {
        match self {
            Action::Delete => "Deleting",
            Action::Edit(_) => "Editing",
        }
    }
    fn done(&self) -> &'static str {
        match self {
            Action::Delete => "deleted",
            Action::Edit(_) => "edited",
        }
    }
}

/// Whether text can replace a post's or comment's.
pub fn is_usable_text(text: &str) -> bool {
    !text.trim().is_empty() && length(text) <= MAX_TEXT_LENGTH
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Running,
    Done,
    Stopped,
    Failed,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Done => "done",
            State::Stopped => "stopped",
            State::Failed => "failed",
        }
    }
}

struct Progress {
    state: State,
    account: Option<String>,
    found: usize,
    done: usize,
    skipped: usize,
    failed: usize,
    message: String,
    last_error: String,
    finished_at: Option<f64>,
}

struct Job {
    user_id: i64,
    action: Action,
    include_comments: bool,
    started_at: f64,
    progress: Mutex<Progress>,
    stop_requested: AtomicBool,
    wake: Notify,
}

/// Why a job ended before its last thing.
struct Ended(State, &'static str);

impl Job {
    fn progress(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.progress.lock().unwrap()
    }

    fn is_running(&self) -> bool {
        self.progress().state == State::Running
    }

    fn check_stop(&self) -> Result<(), Ended> {
        if self.stop_requested.load(Ordering::SeqCst) { Err(Ended(State::Stopped, "Stopped.")) } else { Ok(()) }
    }

    async fn sleep(&self, time: Duration) {
        tokio::select! {
            () = tokio::time::sleep(time) => {}
            () = self.wake.notified() => {}
        }
    }

    fn finish(&self, Ended(state, message): Ended) {
        let mut progress = self.progress();
        progress.state = state;
        if !message.is_empty() {
            progress.message = message.into();
        }
        progress.finished_at = Some(now_ms());
        crate::info!(
            format!("Reddit {} all {}", self.action.name(), state.name()),
            json!({ "userId": self.user_id, "done": progress.done, "skipped": progress.skipped, "failed": progress.failed })
        );
    }

    fn status(&self) -> Status {
        let progress = self.progress();
        let Progress { found, done, skipped, failed, ref message, .. } = *progress;
        let things = if self.include_comments { "posts and comments" } else { "posts" };
        let whose = progress.account.as_ref().map_or("your Reddit account".into(), |account| format!("u/{account}"));
        let counts = format!("{done} {}, {skipped} skipped, {failed} failed", self.action.done());
        let doing = self.action.doing();
        let mut summary = match progress.state {
            State::Running => {
                let mut summary = if progress.account.is_some() {
                    format!("{doing} the {things} of {whose}: {counts}, of {found} found so far.")
                } else {
                    "Looking up your Reddit account.".into()
                };
                if !message.is_empty() {
                    summary = format!("{summary} {message}");
                }
                summary
            }
            State::Done => format!("Finished with the {things} of {whose}: {counts}."),
            State::Stopped | State::Failed => format!("{message} {doing} the {things} of {whose}: {counts}."),
        };
        if failed > 0 && !progress.last_error.is_empty() {
            summary = format!("{summary} Last failure: {}", progress.last_error);
        }
        Status {
            running: progress.state == State::Running,
            json: json!({
                "action": self.action.name(),
                "includeComments": self.include_comments,
                "account": progress.account,
                "state": progress.state.name(),
                "found": found,
                "done": done,
                "skipped": skipped,
                "failed": failed,
                "startedAt": self.started_at,
                "finishedAt": progress.finished_at,
                "summary": summary,
            }),
            summary,
        }
    }
}

/// What the dashboard shows: the job's counts and a sentence saying them.
/// Never the credential or the replacement text.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub running: bool,
    pub summary: String,
    pub json: Value,
}

#[derive(Clone)]
pub struct Cleanups {
    db: Arc<Db>,
    reddit: Geddit,
    accounts: Accounts,
    jobs: Arc<Mutex<HashMap<i64, Arc<Job>>>>,
}

impl Cleanups {
    pub fn new(db: Arc<Db>, reddit: Geddit, accounts: Accounts) -> Self {
        Cleanups { db, reddit, accounts, jobs: Arc::default() }
    }

    fn job(&self, user_id: i64) -> Option<Arc<Job>> {
        self.jobs.lock().unwrap().get(&user_id).cloned()
    }

    /// Starts a job for the user, or returns false when one is already running.
    pub fn start(&self, user_id: i64, credential: &Credential, action: Action, include_comments: bool) -> bool {
        let job = {
            let mut jobs = self.jobs.lock().unwrap();
            if jobs.get(&user_id).is_some_and(|job| job.is_running()) {
                return false;
            }
            let job = Arc::new(Job {
                user_id,
                action,
                include_comments,
                started_at: now_ms(),
                progress: Mutex::new(Progress {
                    state: State::Running,
                    account: None,
                    found: 0,
                    done: 0,
                    skipped: 0,
                    failed: 0,
                    message: String::new(),
                    last_error: String::new(),
                    finished_at: None,
                }),
                stop_requested: AtomicBool::new(false),
                wake: Notify::new(),
            });
            jobs.insert(user_id, job.clone());
            job
        };
        crate::info!(
            format!("Reddit {} all started", job.action.name()),
            json!({ "userId": user_id, "includeComments": include_comments })
        );
        // Only the running task holds the credential.
        let (cleanups, credential) = (self.clone(), credential.clone());
        tokio::spawn(async move {
            let ended = cleanups.run(&job, &credential).await.err().unwrap_or(Ended(State::Done, ""));
            job.finish(ended);
        });
        true
    }

    /// Asks the user's running job to stop; it does before its next write.
    pub fn stop(&self, user_id: i64) -> bool {
        let Some(job) = self.job(user_id).filter(|job| job.is_running()) else { return false };
        job.stop_requested.store(true, Ordering::SeqCst);
        job.wake.notify_one();
        true
    }

    pub fn status(&self, user_id: i64) -> Option<Status> {
        Some(self.job(user_id)?.status())
    }

    /// Whether the reader still writes with the credential the job started
    /// with: checking Read-only, or saving another credential, stops it.
    fn check_allowed(&self, job: &Job, credential: &Credential) -> Result<(), Ended> {
        let user = self.db.user(job.user_id).map_err(|error| {
            crate::error!(format!("Reddit {} all failed", job.action.name()), error.to_string());
            Ended(State::Failed, "Something went wrong. Check Reddit, then run it again.")
        })?;
        if user.and_then(|user| write_credential(&user)).as_ref() == Some(credential) {
            return Ok(());
        }
        Err(Ended(State::Stopped, "Stopped: Read-only was checked, or your Reddit credential changed."))
    }

    async fn run(&self, job: &Job, credential: &Credential) -> Result<(), Ended> {
        let account = self.accounts.name(Some(credential)).await;
        job.progress().account.clone_from(&account);
        let account =
            account.ok_or(Ended(State::Failed, "Reddit did not say which account your credential signs in to."))?;
        let kinds: &[&str] = if job.include_comments { &["t3", "t1"] } else { &["t3"] };
        let passes = if job.action == Action::Delete { MAX_DELETE_PASSES } else { 1 };
        let mut seen = HashSet::new();
        let mut failures_in_a_row = 0;
        for _ in 0..passes {
            let mut acted = false;
            for kind in kinds {
                let things = self
                    .reddit
                    .account_things(&account, kind, credential, LISTED)
                    .await
                    .ok_or(Ended(State::Failed, "Reddit refused to list your posts. Try again later."))?;
                for thing in &things {
                    // A thing that failed once isn't tried again on a later pass.
                    let Some(name) = thing.at("data").at("name").as_str() else { continue };
                    if !seen.insert(name.to_string()) {
                        continue;
                    }
                    job.progress().found += 1;
                    job.check_stop()?;
                    self.check_allowed(job, credential)?;
                    if matches!(&job.action, Action::Edit(text) if skips_edit(thing, text)) {
                        job.progress().skipped += 1;
                        continue;
                    }
                    match self.act(job, name, credential).await? {
                        Ok(()) => {
                            job.progress().done += 1;
                            failures_in_a_row = 0;
                            acted = true;
                        }
                        Err(error) => {
                            let mut progress = job.progress();
                            progress.failed += 1;
                            progress.last_error = error.message;
                            failures_in_a_row += 1;
                            if failures_in_a_row >= MAX_FAILURES_IN_A_ROW {
                                return Err(Ended(State::Failed, "Stopped after 5 failures in a row."));
                            }
                        }
                    }
                    job.sleep(timing().interval).await;
                }
            }
            if !acted {
                break;
            }
        }
        Ok(())
    }

    /// One write, waiting out Reddit's rate limit a few times.
    async fn act(&self, job: &Job, name: &str, credential: &Credential) -> Result<Result<(), WriteError>, Ended> {
        let (action, fields) = match &job.action {
            Action::Delete => ("del", Params::from([("id", name)])),
            Action::Edit(text) => ("editusertext", Params::from([("thing_id", name), ("text", text)])),
        };
        let mut attempt = 0;
        loop {
            let result = self.reddit.write(action, &fields, credential).await.map(|_| ());
            let limited = |error: &WriteError| error.status == 429 || error.message.contains("(RATELIMIT)");
            if !result.as_ref().is_err_and(limited) || attempt >= RATE_LIMIT_RETRIES {
                return Ok(result);
            }
            attempt += 1;
            job.progress().message =
                "Reddit is rate limiting this account, so the job is waiting before it goes on.".into();
            job.sleep(timing().rate_limited).await;
            job.check_stop()?;
            job.progress().message.clear();
        }
    }
}

/// Whether edit leaves a thing as it is: a link post has no text, Reddit
/// refuses to edit archived things, and some already say the text.
fn skips_edit(thing: &Value, text: &str) -> bool {
    let data = thing.at("data");
    if (thing.at("kind") == "t3" && data.at("is_self") != &json!(true)) || data.is("archived") {
        return true;
    }
    let current = data.at(if thing.at("kind") == "t1" { "body" } else { "selftext" });
    current.as_str().is_some_and(|current| decode(current) == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_says_when_it_is_still_looking_up_the_account() {
        let progress = Progress {
            state: State::Running,
            account: None,
            found: 0,
            done: 0,
            skipped: 0,
            failed: 0,
            message: String::new(),
            last_error: String::new(),
            finished_at: None,
        };
        let job = Job {
            user_id: 1,
            action: Action::Delete,
            include_comments: false,
            started_at: 0.0,
            progress: Mutex::new(progress),
            stop_requested: AtomicBool::new(false),
            wake: Notify::new(),
        };
        assert_eq!(job.status().json["summary"], "Looking up your Reddit account.");
    }
}
