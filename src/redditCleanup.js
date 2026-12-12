// "Delete all reddit posts" and "Edit all reddit posts" on the dashboard:
// delete every post the reader's Reddit account made, or replace the text of
// every text post, and with includeComments every comment too. A job runs in
// the background, one request at a time, paced so Reddit doesn't rate limit
// the account. Each reddont user has at most one. Its progress lives in
// memory for the dashboard, so a restart forgets it; running it again picks
// up what is left.
const he = require("he");
const { db } = require("./db");
const { Geddit } = require("./geddit");
const logger = require("./logger");
const { getRedditAccount } = require("./redditAccount");
const { getRedditWriteCredential } = require("./redditAuth");

const reddit = new Geddit();
const jobs = new Map();

// The pause between writes, and the wait after Reddit rate limits the
// account. Test fixtures shorten them.
const timing = { intervalMs: 2000, rateLimitedMs: 60000 };
// Reddit lists at most the newest 1,000 of each. Deleting those lets older
// ones appear, so delete lists again until a pass finds nothing new, up to
// this many passes. Edited things stay listed, so edit makes one pass.
const MAX_DELETE_PASSES = 10;
const RATE_LIMIT_RETRIES = 3;
// A credential Reddit stops accepting fails every write: stop rather than
// fail each one.
const MAX_FAILURES_IN_A_ROW = 5;
const MAX_TEXT_LENGTH = 10000;

function sleep(job, ms) {
	return new Promise((resolve) => {
		const timer = setTimeout(resolve, ms);
		job.wake = () => {
			clearTimeout(timer);
			resolve();
		};
	});
}

function finish(job, state, message = "") {
	job.state = state;
	job.message = message || job.message;
	job.finishedAt = Date.now();
	job.wake = null;
	// Only a running job needs the credential.
	job.credential = null;
	logger.info(`Reddit ${job.action} all ${state}`, {
		userId: job.userId, done: job.done, skipped: job.skipped, failed: job.failed,
	});
}

// Whether the reader still writes with the credential the job started with:
// checking Read-only, or saving another credential, stops it.
function stillAllowed(job) {
	const user = db.query("SELECT id, readOnly, redditAuthHeaders FROM users WHERE id = ?").get(job.userId);
	const current = user && getRedditWriteCredential(user);
	return Boolean(current) && JSON.stringify(current) === JSON.stringify(job.credential);
}

// Why edit leaves a thing as it is, or nothing: a link post has no text,
// Reddit refuses to edit archived things, and some already say the text.
function skipEdit(thing, text) {
	const data = thing.data;
	if (thing.kind === "t3" && data.is_self !== true) return true;
	if (data.archived) return true;
	const current = thing.kind === "t1" ? data.body : data.selftext;
	return typeof current === "string" && he.decode(current) === text;
}

function rateLimited(result) {
	return result.status === 429 || /\(RATELIMIT\)/.test(result.error || "");
}

// One write, waiting out Reddit's rate limit a few times.
async function act(job, thing, text) {
	const name = thing.data.name;
	for (let attempt = 0; ; attempt++) {
		const result = job.action === "delete"
			? await reddit.write("del", { id: name }, job.credential)
			: await reddit.write("editusertext", { thing_id: name, text }, job.credential);
		if (!rateLimited(result) || attempt >= RATE_LIMIT_RETRIES) return result;
		job.message = "Reddit is rate limiting this account, so the job is waiting before it goes on.";
		await sleep(job, timing.rateLimitedMs);
		if (job.stopRequested) return { stopped: true };
		job.message = "";
	}
}

async function run(job, text) {
	try {
		job.account = await getRedditAccount(job.credential);
		if (!job.account) return finish(job, "failed", "Reddit did not say which account your credential signs in to.");
		const kinds = job.includeComments ? ["t3", "t1"] : ["t3"];
		const seen = new Set();
		let failuresInARow = 0;
		for (let pass = 0; pass < (job.action === "delete" ? MAX_DELETE_PASSES : 1); pass++) {
			let acted = false;
			for (const kind of kinds) {
				const things = await reddit.getAccountThings(job.account, kind, job.credential);
				if (!things) return finish(job, "failed", "Reddit refused to list your posts. Try again later.");
				for (const thing of things) {
					const name = thing.data?.name;
					// A thing that failed once isn't tried again on a later pass.
					if (typeof name !== "string" || seen.has(name)) continue;
					seen.add(name);
					job.found++;
					if (job.stopRequested) return finish(job, "stopped", "Stopped.");
					if (!stillAllowed(job)) {
						return finish(job, "stopped", "Stopped: Read-only was checked, or your Reddit credential changed.");
					}
					if (job.action === "edit" && skipEdit(thing, text)) {
						job.skipped++;
						continue;
					}
					const result = await act(job, thing, text);
					if (result.stopped) return finish(job, "stopped", "Stopped.");
					if (result.error) {
						job.failed++;
						job.lastError = result.error;
						if (++failuresInARow >= MAX_FAILURES_IN_A_ROW) {
							return finish(job, "failed", `Stopped after ${MAX_FAILURES_IN_A_ROW} failures in a row.`);
						}
					} else {
						job.done++;
						failuresInARow = 0;
						acted = true;
					}
					await sleep(job, timing.intervalMs);
				}
			}
			if (!acted) break;
		}
		finish(job, "done");
	} catch (error) {
		logger.error(`Reddit ${job.action} all failed`, error);
		finish(job, "failed", "Something went wrong. Check Reddit, then run it again.");
	}
}

// Starts a job for the user and returns its status, or null when one is
// already running.
function startCleanup(userId, credential, { action, text = "", includeComments = false }) {
	if (!credential || !["delete", "edit"].includes(action)) throw new Error("A cleanup needs a write credential and an action");
	if (action === "edit" && (!text.trim() || text.length > MAX_TEXT_LENGTH)) throw new Error("Edit needs replacement text");
	if (jobs.get(userId)?.state === "running") return null;
	const job = {
		userId, credential, action, includeComments: Boolean(includeComments), account: null,
		state: "running", found: 0, done: 0, skipped: 0, failed: 0, message: "", lastError: "",
		startedAt: Date.now(), finishedAt: null, stopRequested: false, wake: null,
	};
	jobs.set(userId, job);
	logger.info(`Reddit ${action} all started`, { userId, includeComments: job.includeComments });
	run(job, text);
	return cleanupStatus(userId);
}

// Asks the user's running job to stop; it does before its next write.
function stopCleanup(userId) {
	const job = jobs.get(userId);
	if (job?.state !== "running") return false;
	job.stopRequested = true;
	job.wake?.();
	return true;
}

// What the dashboard shows: the job's counts and a sentence saying them.
// Never the credential or the replacement text.
function cleanupStatus(userId) {
	const job = jobs.get(userId);
	if (!job) return null;
	const { action, includeComments, account, state, found, done, skipped, failed, message, lastError, startedAt, finishedAt } = job;
	const things = includeComments ? "posts and comments" : "posts";
	const whose = account ? `u/${account}` : "your Reddit account";
	const counts = `${done} ${action === "delete" ? "deleted" : "edited"}, ${skipped} skipped, ${failed} failed`;
	let summary;
	if (state === "running") {
		summary = account
			? `${action === "delete" ? "Deleting" : "Editing"} the ${things} of ${whose}: ${counts}, of ${found} found so far.`
			: "Looking up your Reddit account.";
		if (message) summary += ` ${message}`;
	} else if (state === "done") {
		summary = `Finished with the ${things} of ${whose}: ${counts}.`;
	} else {
		summary = `${message} ${action === "delete" ? "Deleting" : "Editing"} the ${things} of ${whose}: ${counts}.`;
	}
	if (failed && lastError) summary += ` Last failure: ${lastError}`;
	return { action, includeComments, account, state, found, done, skipped, failed, startedAt, finishedAt, summary };
}

module.exports = { MAX_TEXT_LENGTH, cleanupStatus, startCleanup, stopCleanup, timing };
