const { call } = require("../bridge");

module.exports = { getSafeRedirectTarget: (value) => call("redirects.target", value) };
