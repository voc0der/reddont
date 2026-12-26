const { call } = require("./bridge");

module.exports = {
	describeApiWhitelist: () => call("api.describe"),
	generateApiKey: () => call("api.generate"),
	isApiWhitelisted: (address) => call("api.whitelisted", address),
	redactApiKey: (url) => call("api.redact", url),
};
