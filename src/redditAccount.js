// The Reddit account a write credential signs in as: its name and karma.
// Pages compare the name with each post's and comment's author to offer edit
// and delete on the reader's own, and the desktop header shows the karma.
// Reddit is asked once per credential and the answer kept for ten minutes,
// so the karma stays about as fresh as old reddit's; a lookup that fails is
// asked again after a minute. Requests made while one is pending share it.
// Entries are keyed by a hash of the credential, never the credential itself.
const crypto = require("node:crypto");
const { Geddit } = require("./geddit");

const KEPT_MS = 10 * 60 * 1000;
const RETRY_MS = 60 * 1000;
const MAX_ACCOUNTS = 500;

const reddit = new Geddit();
const accounts = new Map();

function credentialKey(credential) {
	return crypto
		.createHash("sha256")
		.update(JSON.stringify([credential.cookie || "", credential.authorization || ""]))
		.digest("hex");
}

// Resolves to { name, postKarma, commentKarma }, or null without a
// credential or an answer.
function getRedditAccountInfo(credential) {
	if (!credential) return Promise.resolve(null);
	const key = credentialKey(credential);
	const cached = accounts.get(key);
	if (cached && cached.expires > Date.now()) return cached.account;

	const entry = { expires: Number.POSITIVE_INFINITY };
	entry.account = reddit.getAccount(credential).catch(() => null).then((account) => {
		entry.expires = Date.now() + (account ? KEPT_MS : RETRY_MS);
		return account;
	});
	accounts.delete(key);
	accounts.set(key, entry);
	if (accounts.size > MAX_ACCOUNTS) accounts.delete(accounts.keys().next().value);
	return entry.account;
}

// Resolves to the account's name, or null without a credential or an answer.
function getRedditAccount(credential) {
	return getRedditAccountInfo(credential).then((account) => account?.name ?? null);
}

module.exports = { getRedditAccount, getRedditAccountInfo };
