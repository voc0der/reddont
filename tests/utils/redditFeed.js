const { call } = require("../bridge");

module.exports = {
	buildCommentsFeed: ({ submission, comments, selfUrl, id }) => call("feeds.comments", submission, comments, selfUrl, id),
	buildSubmissionsFeed: ({ posts, subreddit, sort = "hot", about, selfUrl }) =>
		call("feeds.submissions", posts, subreddit, sort, about, selfUrl),
	flattenComments: (children) => call("feeds.flatten", children),
	toFeedDate: (seconds) => call("feeds.date", seconds),
};
