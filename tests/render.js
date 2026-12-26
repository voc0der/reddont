// Draws one of reddont's pages, or part of one, from the values a test gives.
const { call } = require("./bridge");

module.exports = { render: (view, values) => call("render", view, values) };
