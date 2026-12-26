const { call } = require("../bridge");

module.exports = {
	expandMoreComments: (things, { children, count, parentId }) => call("comments.expand", things, children, count, parentId),
};
