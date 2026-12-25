const crypto = require("node:crypto");
const jwt = require("jsonwebtoken");

// The key that signs sessions; hashed, it also encrypts stored OIDC refresh
// tokens. JWT_SECRET_KEY keeps it across restarts. When that's unset or
// blank, each start makes a random 256-bit key, so sessions and refresh
// tokens last only until the next restart, and no one can work the key out.
//
// A configured key needs at least MIN_JWT_KEY_LENGTH characters, not counting
// whitespace around it. Anyone with an account holds a token it signs, and
// could guess a short key from that offline, then sign tokens as anyone.
// Rather than run with one, or quietly swap in a random key that would sign
// everyone out at every restart, reddont refuses to start. The message never
// includes the key.
//
// It also refuses a private key, public key or certificate in PEM format, which
// jsonwebtoken takes for an RSA or EC key: a private key can't sign a session,
// and one signed with the others is never accepted, so no one could sign in.
const MIN_JWT_KEY_LENGTH = 32;

// Tries the key as sessions use it, rather than looking for PEM's "BEGIN" line:
// jsonwebtoken takes a PEM key it can't read, such as an encrypted one, as plain
// text, and that works.
function canSignSessions(key) {
	try {
		jwt.verify(jwt.sign({}, key), key);
		return true;
	} catch {
		return false;
	}
}

function resolveJwtKey(env = process.env) {
	const configured = env.JWT_SECRET_KEY;
	if (typeof configured === "string" && configured.trim()) {
		// Characters as people count them, not UTF-16 code units.
		if ([...configured.trim()].length < MIN_JWT_KEY_LENGTH) {
			throw new Error(
				`JWT_SECRET_KEY is shorter than ${MIN_JWT_KEY_LENGTH} characters, so reddont did not start. Set it to a long random value, such as the output of \`openssl rand -hex 32\`. Changing it signs everyone out once.`,
			);
		}
		if (!canSignSessions(configured)) {
			throw new Error(
				"JWT_SECRET_KEY is a private key, public key or certificate, which can't be used to sign sessions, so reddont did not start. Set it to a long random value, such as the output of `openssl rand -hex 32`.",
			);
		}
		return { key: configured, generated: false };
	}
	return { key: crypto.randomBytes(32).toString("hex"), generated: true };
}

module.exports = { MIN_JWT_KEY_LENGTH, resolveJwtKey };
