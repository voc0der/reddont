const { call } = require("./bridge");

module.exports = {
	...call("limits.constants"),
	clearLoginFailures: (address, username) => call("limits.clear", address, username),
	isLoginBlocked: (address, username, now) => call("limits.blocked", address, username, now),
	recordLoginFailure: (address, username, now) => call("limits.fail", address, username, now),
	// One from each address.
	recordLoginFailures: (addresses, username, now) => call("limits.fail_each", addresses, username, now),
	resetLoginLimits: () => call("limits.reset"),
	trackedEntries: () => call("limits.tracked"),
};
