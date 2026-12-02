const crypto = require("node:crypto");

// The key that signs sessions; hashed, it also encrypts stored OIDC refresh
// tokens. JWT_SECRET_KEY keeps it across restarts. When that's unset, blank,
// or too short to carry enough entropy, each start makes a random 256-bit
// key, so sessions and refresh tokens last only until the next restart, and
// no one can work the key out.
const MIN_KEY_LENGTH = 32;

function resolveJwtKey(env = process.env) {
	const configured = env.JWT_SECRET_KEY;
	if (typeof configured === "string" && configured.trim().length >= MIN_KEY_LENGTH) {
		return { key: configured, generated: false };
	}
	return { key: crypto.randomBytes(32).toString("hex"), generated: true };
}

module.exports = { resolveJwtKey };
