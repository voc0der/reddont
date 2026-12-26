const { call } = require("../bridge");

module.exports = { unescapeSelfText: (post) => call("html.unescape_self_text", post) };
