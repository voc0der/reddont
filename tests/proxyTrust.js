const { call, callWith } = require("./bridge");

module.exports = {
	// The address a request from `peer` counts as, with this X-Forwarded-For.
	clientAddress: (setting, peer, forwardedFor) => call("proxies.client_address", setting ?? [], peer, forwardedFor),
	trustProxySetting: (env, { oidcEnabled = false } = {}) => callWith(env, "proxies.setting", oidcEnabled),
};
