const crypto = require("node:crypto");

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
const MIN_JWT_KEY_LENGTH = 32;

function resolveJwtKey(env = process.env) {
	const configured = env.JWT_SECRET_KEY;
	if (typeof configured === "string" && configured.trim()) {
		// Characters as people count them, not UTF-16 code units.
		if ([...configured.trim()].length < MIN_JWT_KEY_LENGTH) {
			throw new Error(
				`JWT_SECRET_KEY is shorter than ${MIN_JWT_KEY_LENGTH} characters, so reddont did not start. Set it to a long random value, such as the output of \`openssl rand -hex 32\`. Changing it signs everyone out once.`,
			);
		}
		return { key: configured, generated: false };
	}
	return { key: crypto.randomBytes(32).toString("hex"), generated: true };
}

module.exports = { MIN_JWT_KEY_LENGTH, resolveJwtKey };
