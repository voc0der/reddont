// The Reddit account a write credential signs in as. Pages compare it with
// each post's and comment's author to offer edit and delete on the reader's
// own. Reddit is asked once per credential and the answer kept for an hour;
// a lookup that fails is asked again after a minute. Requests made while one
// is pending share it. Entries are keyed by a hash of the credential, never
// the credential itself.
const crypto = require("node:crypto");
const { Geddit } = require("./geddit");

const KEPT_MS = 60 * 60 * 1000;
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

// Resolves to the account's name, or null without a credential or an answer.
function getRedditAccount(credential) {
	if (!credential) return Promise.resolve(null);
	const key = credentialKey(credential);
	const cached = accounts.get(key);
	if (cached && cached.expires > Date.now()) return cached.name;

	const entry = { expires: Number.POSITIVE_INFINITY };
	entry.name = reddit.getAccountName(credential).catch(() => null).then((name) => {
		entry.expires = Date.now() + (name ? KEPT_MS : RETRY_MS);
		return name;
	});
	accounts.delete(key);
	accounts.set(key, entry);
	if (accounts.size > MAX_ACCOUNTS) accounts.delete(accounts.keys().next().value);
	return entry.name;
}

module.exports = { getRedditAccount };
