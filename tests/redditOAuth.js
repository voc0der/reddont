const { call, callWith } = require("./bridge");

module.exports = {
	getInstanceRedditAppId: (env) => callWith(env, "oauth.instance_app"),
	isInstanceRedditOAuthOn: (env) => callWith(env, "oauth.is_on"),
	normalizeRedditAppId: (input) => call("oauth.normalize", input),
};
