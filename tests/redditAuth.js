const { call } = require("./bridge");

module.exports = {
	describeRedditAuthPlan: (user) => call("auth.plan", user),
	getRedditAuthHeaders: (stored) => call("auth.read_stored", stored),
	getRedditAuthStatus: (stored) => call("auth.status", stored),
	getRedditOAuthStatus: (stored) => call("auth.app_status", stored),
	getRedditRequestOptions: (user) => call("auth.access", user),
	hasRedditAuth: (options) => call("auth.is_authenticated", options),
	normalizeRedditAuthInput: (input, type) => call("auth.normalize_input", input, type),
	normalizeRedditAuthPrimary: (value) => call("auth.primary", value),
	serializeRedditAuthHeaders: (headers) => call("auth.serialize", headers),
};
