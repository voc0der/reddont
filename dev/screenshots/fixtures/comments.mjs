// A post with 205 top-level comments to load and a nested group of two, for the
// comments check.
const redditAuthHeaders = JSON.stringify({ authorization: "Bearer comments-test" });
const themes = ["res", "light", "dark"];
export const users = [
	...themes.map((theme) => ({ username: `reader_${theme}`, themePreference: theme, redditAuthHeaders })),
	...themes.map((theme) => ({ username: `reader_auto_${theme}`, themePreference: theme, infiniteScroll: 1, redditAuthHeaders })),
];

const comment = (id, parent_id = "t3_post1", replies = []) => ({
	kind: "t1",
	data: {
		id, name: `t1_${id}`, parent_id, author: `reader_${id}`, score: 3, ups: 3,
		created: 1780000000, edited: false,
		body_html: `&lt;div class="md"&gt;&lt;p&gt;Comment ${id}: &amp;lt;script&amp;gt; stays text.&lt;/p&gt;&lt;/div&gt;`,
		permalink: `/r/test/comments/post1/discussion/${id}/`,
		replies: replies.length ? { kind: "Listing", data: { children: replies } } : "",
	},
});
const more = (children, parent_id = "t3_post1") => ({
	kind: "more", data: { id: children[0] || "_", parent_id, children, count: children.length },
});
const post = {
	kind: "t3", data: {
		id: "post1", author: "poster", title: "A long discussion", subreddit: "test",
		created: 1780000000, num_comments: 210, score: 10, ups: 10, is_self: true,
		domain: "self.test", permalink: "/r/test/comments/post1/discussion/",
		url: "https://www.reddit.com/r/test/comments/post1/discussion/",
	},
};

export function respond(url) {
	if (/^\/api\/morechildren(\.(json|api))?$/.test(url.pathname)) {
		const ids = url.searchParams.get("children").split(",");
		if (ids.length > 100 || url.searchParams.get("link_id") !== "t3_post1") throw new Error("Invalid batch");
		const things = ids.map((id) => comment(id, id.startsWith("reply") ? "t1_existing" : "t3_post1"));
		if (ids.includes("c0")) {
			things.unshift(comment("grandchild", "t1_child"), comment("child", "t1_c0"));
			things.push(more([], "t1_grandchild"));
		}
		return Response.json({ json: { errors: [], data: { things } } });
	}
	if (/^\/comments\/post1(\.json)?$/.test(url.pathname)) {
		const comments = [
			comment("existing", "t3_post1", [more(["reply1", "reply2"], "t1_existing")]),
			more(Array.from({ length: 205 }, (_, i) => `c${i}`)),
		];
		return Response.json([{ data: { children: [post] } }, { data: { children: comments } }]);
	}
	throw new Error(`Unexpected upstream request: ${url.pathname}`);
}
