// reddont's Reddit client. What it asks Reddit goes to the test's `fetch`.
const { call, callAsync } = require("./bridge");

class Geddit {
	#id = call("geddit.new");

	#ask(name, ...args) {
		return callAsync(`geddit.${name}`, this.#id, ...args);
	}

	// Requested pages and the canonical path old reddit redirected each to.
	get canonicalPages() {
		return new Map(call("geddit.canonical_pages", this.#id));
	}

	async getSubmissions(sort, subreddit, options, access) {
		const listing = await this.#ask("submissions", sort, subreddit, options, access);
		return listing && { after: listing.after, posts: listing.posts };
	}
	getSubreddit(subreddit, access) {
		return this.#ask("subreddit", subreddit, access);
	}
	getSavedThings(names, access) {
		return this.#ask("saved_things", names, access);
	}
	searchSubmissions(query, options, access) {
		return this.#ask("search_submissions", query, options, access);
	}
	searchSubreddits(query, options, access) {
		return this.#ask("search_subreddits", query, options, access);
	}
	searchAll(query, subreddit, options, access) {
		return this.#ask("search_all", query, subreddit, options, access);
	}
	getSubmissionComments(id, options, access) {
		return this.#ask("submission_comments", id, options, access);
	}
	getSingleCommentThread(postId, commentId, options, access) {
		return this.#ask("comment_thread", postId, commentId, options, access);
	}
	getMoreComments(postId, children, sort, access) {
		return this.#ask("more_comments", postId, children, sort, access);
	}
	getAccount(credential) {
		return this.#ask("account", credential ?? {});
	}
	getAccountPage(account, kind, credential, page = {}) {
		return this.#ask("account_page", account, kind, credential ?? {}, page);
	}
	write(action, fields, credential) {
		return this.#ask("write", action, fields, credential ?? {});
	}
}

module.exports = { Geddit };
