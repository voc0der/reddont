const { describe, expect, test } = require("bun:test");
const fs = require("node:fs");
const path = require("node:path");
const { Document } = require("./test-support/fake-dom.cjs");

// reddont serves src/public at the site root; a reader who can write
// gets both scripts on every page with comments.
const replies = fs.readFileSync(path.join(__dirname, "../src/public", "replies.js"), "utf8");
const edits = fs.readFileSync(path.join(__dirname, "../src/public", "edits.js"), "utf8");

// A comment as src/views/comment.rs renders it, with each layout's links.
function comment(id, { author = "alice", body = "<p>Hello</p>", source, replyTo = "abc", children = "" } = {}) {
	const own = source !== undefined;
	const reply = `/reddit/reply/${replyTo}/${id}`;
	return `<div class="comment"><details id="${id}" open=""><summary class="expand-comments">
		<div class="comment-info-container"><p class="tagline">${author ? `<a class="author" href="https://www.reddit.com/user/${author}">${author}</a>` : ""}</p></div>
		<span class="m-comment-head m-only"><span class="m-comment-author">${author}</span></span>
	</summary>
	<div class="comment-content">
		<div class="comment-body">${body}</div>
		${own ? `<template class="edit-source">${source}</template>` : ""}
		<ul class="flat-list buttons d-only">
			<li><a href="/comments/abc/comment/${id}">permalink</a></li>
			${own ? `<li class="own-action"><a href="/reddit/edit/abc/${id}" data-inline-edit>edit</a></li>
			<li class="own-action"><a href="/reddit/delete/abc/${id}" data-inline-delete>delete</a></li>` : ""}
			<li><a href="${reply}" data-inline-reply>reply</a></li>
		</ul>
		<div class="m-comment-actions m-only">
			<a class="m-comment-reply" href="${reply}" data-inline-reply><span>Reply</span></a>
			<details class="m-overflow"><summary class="m-overflow-btn"></summary><div class="m-menu">
				${own ? `<a class="m-menu-item own-action" href="/reddit/edit/abc/${id}" data-inline-edit><span>Edit</span></a>
				<a class="m-menu-item own-action" href="/reddit/delete/abc/${id}" data-inline-delete><span>Delete</span></a>` : ""}
			</div></details>
		</div>
		${children ? `<div class="replies">${children}</div>` : ""}
	</div></details></div>`;
}

// A post's hero as src/views/thread.rs renders it for its author.
function post({ selfText = "<p>Body</p>", source = "Body" } = {}) {
	return `<div class="hero post-hero">
		<div class="m-post-head m-only"><details class="m-overflow"><summary class="m-overflow-btn"></summary><div class="m-menu">
			<a class="m-menu-item own-action" href="/reddit/edit/abc" data-inline-edit><span>Edit</span></a>
			<a class="m-menu-item own-action" href="/reddit/delete/abc" data-inline-delete><span>Delete</span></a>
		</div></details></div>
		<h2 class="post-title">A post</h2>
		<ul class="flat-list buttons d-only">
			<li class="own-action"><a href="/reddit/edit/abc" data-inline-edit>edit</a></li>
			<li class="own-action"><a href="/reddit/delete/abc" data-inline-delete>delete</a></li>
		</ul>
		${selfText === null ? "" : `<div class="self-text">${selfText}</div>`}
		<template class="edit-source">${source}</template>
		<div class="m-post-actions m-only"></div>
	</div>`;
}

const postCommentForm = `<form class="inline-reply post-comment" action="/reddit/reply/abc" method="post">
	<input type="hidden" name="_csrf" value="csrf-token">
	<textarea name="text" rows="4" maxlength="10000" required aria-label="Comment on this post"></textarea>
	<div class="inline-reply-actions"><button type="submit">Comment</button><span class="inline-reply-status" role="status"></span></div>
</form>`;

// Runs both scripts on a page. Each request waits in page.requests until the
// test answers it.
function loadPage(html) {
	const document = new Document(`<meta name="csrf-token" content="csrf-token">
		<div class="page-content">${html}</div>`);
	const page = { document, requests: [], alerts: [], confirms: [], visits: [], reloads: 0, confirming: true };
	const window = {
		alert: (message) => page.alerts.push(message),
		confirm: (message) => {
			page.confirms.push(message);
			return page.confirming;
		},
		location: {
			assign: (url) => page.visits.push(url),
			reload: () => page.reloads++,
		},
	};
	const fetch = (url, options) => {
		const request = { url, ...options, fields: Object.fromEntries(options.body ?? []), ...Promise.withResolvers() };
		page.requests.push(request);
		return request.promise;
	};
	for (const source of [replies, edits]) new Function("document", "window", "fetch", source)(document, window, fetch);

	page.$ = (selector) => document.querySelector(selector);
	page.$$ = (selector) => document.querySelectorAll(selector);
	page.click = (target, init) => document.dispatch("click", target, init);
	page.submit = (form) => document.dispatch("submit", form);
	// Answers the latest request and waits for the scripts to finish with it.
	page.answer = async (response) => {
		const request = page.requests.at(-1);
		if (response instanceof Error) request.reject(response);
		else request.resolve(response);
		for (let tries = 0; tries < 50 && document.querySelector("[data-sending]"); tries++) {
			await new Promise((resolve) => setTimeout(resolve, 0));
		}
		expect(document.querySelector("[data-sending]")).toBeNull();
	};
	return page;
}

const json = (body, status = 200) => Response.json(body, { status });
const plain = (text, status) => new Response(text, { status, headers: { "Content-Type": "text/plain; charset=utf-8" } });
const offline = () => new TypeError("Failed to fetch");

function childIndex(element) {
	return element.parentElement.children.indexOf(element);
}

describe("replies.js", () => {
	test("a reply link opens one form under its comment, and Cancel keeps the draft", () => {
		const page = loadPage(`<a href="/reddit/reply/abc/elsewhere" data-inline-reply>reply</a>
			${comment("c1", { children: comment("c2") })}`);
		const content = page.$("#c1 > .comment-content");
		const desktop = page.$('#c1 > .comment-content > ul a[data-inline-reply]');
		const phone = page.$("#c1 > .comment-content > .m-comment-actions > a[data-inline-reply]");

		// Other buttons and modified clicks keep the browser's own handling.
		for (const init of [{ button: 1 }, { ctrlKey: true }, { metaKey: true }, { shiftKey: true }, { altKey: true }]) {
			expect(page.click(desktop, init).defaultPrevented).toBe(false);
		}
		expect(page.click(page.$('a[href="/reddit/reply/abc/elsewhere"]')).defaultPrevented).toBe(false);
		expect(page.click(content).defaultPrevented).toBe(false);
		expect(page.$$("form.inline-reply")).toHaveLength(0);

		expect(page.click(desktop).defaultPrevented).toBe(true);
		const form = page.$("#c1 > .comment-content > form.inline-reply");
		const text = form.elements.text;
		expect(form.action).toBe("/reddit/reply/abc/c1");
		expect(form.method).toBe("post");
		expect(childIndex(form)).toBe(childIndex(page.$("#c1 > .comment-content > .replies")) - 1);
		expect(text.getAttribute("aria-label")).toBe("Reply to alice");
		expect([text.rows, text.maxLength, text.required]).toEqual([4, 10000, true]);
		expect(page.document.activeElement).toBe(text);

		text.value = "A draft";
		page.click(form.querySelector("button[data-cancel]"));
		expect(form.hidden).toBe(true);
		expect(page.document.activeElement).toBe(desktop);

		// The phone layout's link opens the same form, draft and all.
		page.click(phone.querySelector("span"));
		expect(page.$$("form.inline-reply")).toHaveLength(1);
		expect(form.hidden).toBe(false);
		expect(text.value).toBe("A draft");
		page.click(form.querySelector("button[data-cancel]"));
		expect(page.document.activeElement).toBe(phone);
	});

	test("a comment without its author's name still gets a labelled form", () => {
		const page = loadPage(comment("c1", { author: "" }));
		page.click(page.$("ul a[data-inline-reply]"));
		expect(page.$("form.inline-reply textarea").getAttribute("aria-label")).toBe("Reply");
	});

	test("a posted reply joins the top of its comment's replies", async () => {
		const page = loadPage(comment("c1", { children: comment("c2") }));
		page.click(page.$("#c1 > .comment-content > ul a[data-inline-reply]"));
		const form = page.$("#c1 > .comment-content > form.inline-reply");
		form.elements.text.value = "Nice";
		const submit = form.querySelector('button[type="submit"]');
		const status = form.querySelector(".inline-reply-status");

		expect(page.submit(form).defaultPrevented).toBe(true);
		expect(form.getAttribute("aria-busy")).toBe("true");
		expect([submit.disabled, form.elements.text.readOnly, status.textContent]).toEqual([true, true, "Posting…"]);
		page.submit(form); // A second press while the first is on its way.
		expect(page.requests).toHaveLength(1);
		const [request] = page.requests;
		expect(request.url).toBe("/reddit/reply/abc/c1");
		expect(request.method).toBe("POST");
		expect(request.fields).toEqual({ text: "Nice", depth: "1" });
		expect(request.headers).toEqual({ Accept: "application/json", "X-CSRF-Token": "csrf-token" });
		expect(request.redirect).toBe("error");

		await page.answer(json({ html: comment("new1", { author: "me", body: "<p>Nice</p>" }) }));
		const repliesOfC1 = page.$("#c1 > .comment-content > .replies");
		expect(repliesOfC1.children.map((reply) => reply.querySelector("details").id)).toEqual(["new1", "c2"]);
		expect(form.parentElement).toBeNull();
		expect(page.document.activeElement).toBe(page.$("#new1 > summary"));

		// A reply to a comment without replies starts its list, a level deeper.
		page.click(page.$("#c2 > .comment-content > ul a[data-inline-reply]"));
		const nested = page.$("#c2 > .comment-content > form.inline-reply");
		nested.elements.text.value = "Deeper";
		page.submit(nested);
		expect(page.requests[1].fields).toEqual({ text: "Deeper", depth: "2" });
		await page.answer(json({ html: comment("new2", { author: "me" }) }));
		expect(page.$("#c2").parentElement.classList.contains("has-replies")).toBe(true);
		expect(page.$("#c2 > .comment-content > .replies > .comment > details").id).toBe("new2");
		expect(page.document.activeElement).toBe(page.$("#new2 > summary"));
	});

	test("a comment on the post comes first in the discussion, and the form stays for the next", async () => {
		const page = loadPage(`<div class="comments-container">${postCommentForm}${comment("c1")}</div>`);
		const form = page.$("form.post-comment");
		form.elements.text.value = "First!";
		const status = form.querySelector(".inline-reply-status");
		page.submit(form);
		expect(page.requests[0].url).toBe("/reddit/reply/abc");
		expect(page.requests[0].fields).toEqual({ text: "First!", depth: "0" });

		await page.answer(json({ html: comment("top", { author: "me" }) }));
		const discussion = page.$(".comments-container").children;
		expect(discussion[0]).toBe(form);
		expect(discussion.slice(1).map((child) => child.querySelector("details").id)).toEqual(["top", "c1"]);
		expect([form.elements.text.value, status.textContent, form.hasAttribute("aria-busy")]).toEqual(["", "", false]);
		expect(page.document.activeElement).toBe(page.$("#top > summary"));
	});

	test("a reply reddont cannot show keeps the draft and says why", async () => {
		const page = loadPage(`<div class="comments-container">${postCommentForm}</div>`);
		const form = page.$("form.post-comment");
		const status = form.querySelector(".inline-reply-status");
		form.elements.text.value = "Keep me";
		const outcomes = [
			[offline(), "reddont did not confirm your reply. Check the thread before trying again."],
			[plain("This instance is read-only.", 403), "This instance is read-only."],
			[json({ error: "Reddit says you are doing that too much." }), "Reddit says you are doing that too much."],
			[new Response("<h1>Bad gateway</h1>", { status: 502, headers: { "Content-Type": "text/html" } }), "Reddit did not confirm your reply."],
			[new Response(null, { status: 500 }), "Reddit did not confirm your reply."],
			[new Response("{", { headers: { "Content-Type": "application/json" } }), "Reddit did not confirm your reply."],
			[json({ location: "https://example.com/comments/abc" }), "Reddit did not confirm your reply."],
		];
		for (const [response, message] of outcomes) {
			page.submit(form);
			await page.answer(response);
			expect(status.textContent).toBe(message);
			expect(form.elements.text.value).toBe("Keep me");
			expect([form.elements.text.readOnly, form.querySelector('button[type="submit"]').disabled]).toEqual([false, false]);
		}
		expect(page.visits).toEqual([]);

		// Posted, but reddont can only show it on the new comment's page.
		page.submit(form);
		await page.answer(json({ location: "/comments/abc/comment/new" }));
		expect(page.visits).toEqual(["/comments/abc/comment/new"]);
	});

	test("other forms submit as usual", () => {
		const page = loadPage('<form class="more" action="/comments/abc/more" method="post"><button type="submit">more</button></form>');
		expect(page.submit(page.$("form.more")).defaultPrevented).toBe(false);
		expect(page.requests).toHaveLength(0);
	});
});

describe("edits.js", () => {
	test("edit opens a form in place of a comment's text, starting from the text as written", () => {
		const page = loadPage(`<a href="/reddit/edit/abc/elsewhere" data-inline-edit>edit</a>
			${comment("c1", { body: "<p>Hello <strong>world</strong></p>", source: "Hello **world**" })}`);
		const body = page.$("#c1 > .comment-content > .comment-body");
		const desktop = page.$("#c1 > .comment-content > ul a[data-inline-edit]");
		const menu = page.$("#c1 details.m-overflow");
		const phone = menu.querySelector("a[data-inline-edit]");

		for (const init of [{ button: 2 }, { ctrlKey: true }, { metaKey: true }, { shiftKey: true }, { altKey: true }]) {
			expect(page.click(desktop, init).defaultPrevented).toBe(false);
		}
		expect(page.click(page.$('a[href="/reddit/edit/abc/elsewhere"]')).defaultPrevented).toBe(false);
		expect(page.$$("form.inline-edit")).toHaveLength(0);

		expect(page.click(desktop).defaultPrevented).toBe(true);
		const form = page.$("#c1 > .comment-content > form.inline-edit");
		const text = form.elements.text;
		expect(form.action).toBe("/reddit/edit/abc/c1");
		expect(childIndex(form)).toBe(childIndex(body) + 1);
		expect(body.hidden).toBe(true);
		expect(text.value).toBe("Hello **world**");
		expect(text.getAttribute("aria-label")).toBe("Edit comment");
		expect([text.rows, text.maxLength, text.required]).toEqual([4, 10000, true]);
		expect(page.document.activeElement).toBe(text);

		text.value = "A draft";
		page.click(form.querySelector("button[data-cancel]"));
		expect([form.hidden, body.hidden]).toEqual([true, false]);
		expect(page.document.activeElement).toBe(desktop);

		// The phone layout's menu closes, and the form starts again from the text.
		menu.open = true;
		form.querySelector(".inline-reply-status").textContent = "An earlier error";
		page.click(phone.querySelector("span"));
		expect(menu.open).toBe(false);
		expect(page.$$("form.inline-edit")).toHaveLength(1);
		expect([form.hidden, body.hidden, text.value]).toEqual([false, true, "Hello **world**"]);
		expect(form.querySelector(".inline-reply-status").textContent).toBe("");
		page.click(form.querySelector("button[data-cancel]"));
		expect(page.document.activeElement).toBe(phone);
	});

	test("a saved edit shows Reddit's new text in place", async () => {
		const page = loadPage(comment("c1", { body: "<p>Hello <strong>world</strong></p>", source: "Hello **world**" }));
		const body = page.$("#c1 > .comment-content > .comment-body");
		const link = page.$("#c1 > .comment-content > ul a[data-inline-edit]");
		page.click(link);
		const form = page.$("form.inline-edit");
		const submit = form.querySelector('button[type="submit"]');
		form.elements.text.value = "Hello **there**";

		expect(page.submit(form).defaultPrevented).toBe(true);
		expect(form.getAttribute("aria-busy")).toBe("true");
		expect([submit.disabled, form.elements.text.readOnly, form.querySelector(".inline-reply-status").textContent])
			.toEqual([true, true, "Saving…"]);
		page.submit(form);
		expect(page.requests).toHaveLength(1);
		const [request] = page.requests;
		expect([request.url, request.method, request.redirect]).toEqual(["/reddit/edit/abc/c1", "POST", "error"]);
		expect(request.fields).toEqual({ text: "Hello **there**" });
		expect(request.headers).toEqual({ Accept: "application/json", "X-CSRF-Token": "csrf-token" });

		await page.answer(json({ html: "<p>Hello <strong>there</strong></p>", text: "Hello **there**" }));
		expect([form.hidden, body.hidden, form.hasAttribute("aria-busy"), submit.disabled]).toEqual([true, false, false, false]);
		expect(body.textContent).toBe("Hello there");
		expect(body.querySelector("strong").textContent).toBe("there");
		expect(page.document.activeElement).toBe(link);

		page.click(link); // The next edit starts from the saved text.
		expect(form.elements.text.value).toBe("Hello **there**");
	});

	test("an edit reddont cannot show keeps the form open and says why", async () => {
		const page = loadPage(comment("c1", { source: "Hello" }));
		page.click(page.$("ul a[data-inline-edit]"));
		const form = page.$("form.inline-edit");
		const status = form.querySelector(".inline-reply-status");
		form.elements.text.value = "Keep me";
		const outcomes = [
			[offline(), "reddont did not confirm your edit. Check Reddit before trying again."],
			[plain("This instance is read-only.", 403), "This instance is read-only."],
			[json({ error: "That comment is archived." }, 400), "That comment is archived."],
			[new Response(null, { status: 500 }), "Reddit did not confirm the change."],
			[json({}), "Reddit did not confirm your edit."],
			[json({ location: "//example.com/comments/abc" }), "Reddit did not confirm your edit."],
		];
		for (const [response, message] of outcomes) {
			page.submit(form);
			await page.answer(response);
			expect(status.textContent).toBe(message);
			expect([form.hidden, form.elements.text.value, form.elements.text.readOnly]).toEqual([false, "Keep me", false]);
		}
		expect(page.$(".comment-body").hidden).toBe(true);
		expect(page.visits).toEqual([]);

		// Saved, but reddont can only show it on the comment's page.
		page.submit(form);
		await page.answer(json({ location: "/comments/abc/comment/c1" }));
		expect(page.visits).toEqual(["/comments/abc/comment/c1"]);
	});

	test("a post's edit form replaces its text, and a post without text gets a place for it", async () => {
		const page = loadPage(post({ selfText: "<p>Body</p>", source: "Body" }));
		const selfText = page.$(".self-text");
		page.click(page.$("ul a[data-inline-edit]"));
		const form = page.$(".post-hero > form.inline-edit");
		const text = form.elements.text;
		expect(childIndex(form)).toBe(childIndex(selfText) + 1);
		expect(selfText.hidden).toBe(true);
		expect(text.value).toBe("Body");
		expect(text.getAttribute("aria-label")).toBe("Edit post text");
		expect([text.rows, text.maxLength, text.required]).toEqual([8, 40000, false]);
		text.value = "New body";
		page.submit(form);
		await page.answer(json({ html: "<p>New body</p>" }));
		expect([selfText.textContent, selfText.hidden, form.hidden]).toEqual(["New body", false, true]);

		const linkPost = loadPage(post({ selfText: null, source: "" }));
		const menu = linkPost.$(".post-hero details.m-overflow");
		menu.open = true;
		linkPost.click(menu.querySelector("a[data-inline-edit]"));
		expect(menu.open).toBe(false);
		const added = linkPost.$(".post-hero > form.inline-edit");
		expect(added.parentElement.children[childIndex(added) + 1].matches("ul.buttons")).toBe(true);
		expect(added.elements.text.value).toBe("");

		// Saving no text leaves the post without a place for it.
		linkPost.submit(added);
		await linkPost.answer(json({ html: "" }));
		expect(linkPost.$(".post-hero > .self-text")).toBeNull();

		linkPost.click(linkPost.$("ul a[data-inline-edit]"));
		added.elements.text.value = "Some context";
		linkPost.submit(added);
		await linkPost.answer(json({ html: "<p>Some context</p>" }));
		const created = linkPost.$(".post-hero > .self-text");
		expect(created.textContent).toBe("Some context");
		expect(childIndex(created)).toBe(childIndex(added) - 1);
		expect(linkPost.$(".post-hero > template.edit-source").content.textContent).toBe("Some context");
	});

	test("a post without the text it started from opens an empty form", () => {
		const page = loadPage(`<div class="hero post-hero"><h2 class="post-title">A post</h2>
			<ul class="flat-list buttons d-only"><li class="own-action"><a href="/reddit/edit/abc" data-inline-edit>edit</a></li></ul></div>`);
		page.click(page.$("a[data-inline-edit]"));
		const form = page.$(".post-hero > form.inline-edit");
		expect(form.elements.text.value).toBe("");
		expect(childIndex(form)).toBe(1); // Before the buttons.
	});

	test("deleting a comment asks first, then shows it as Reddit does", async () => {
		const page = loadPage(comment("c1", {
			body: "<p>Mine</p>", source: "Mine",
			children: comment("c2", { author: "me", source: "My reply" }),
		}));
		const content = page.$("#c1 > .comment-content");
		const link = content.querySelector("ul a[data-inline-delete]");

		page.confirming = false;
		expect(page.click(link).defaultPrevented).toBe(true);
		expect(page.confirms).toEqual(["Delete this comment on Reddit? This cannot be undone."]);
		expect(page.requests).toHaveLength(0);

		// An open reply form and edit form go with the comment.
		page.click(content.querySelector("ul a[data-inline-reply]"));
		page.click(content.querySelector("ul a[data-inline-edit]"));
		expect(content.querySelector(":scope > .comment-body").hidden).toBe(true);

		page.confirming = true;
		page.click(link);
		page.click(link); // A second press while the first is on its way.
		expect(page.confirms).toHaveLength(2);
		expect(page.requests).toHaveLength(1);
		const [request] = page.requests;
		expect([request.url, request.method, request.redirect, request.body]).toEqual(["/reddit/delete/abc/c1", "POST", "error", undefined]);
		expect(request.headers).toEqual({ Accept: "application/json", "X-CSRF-Token": "csrf-token" });

		await page.answer(new Response(null, { status: 204 }));
		const body = content.querySelector(":scope > .comment-body");
		expect([body.textContent, body.hidden]).toEqual(["[deleted]", false]);
		expect(content.querySelectorAll(":scope > template, :scope > form")).toHaveLength(0);
		expect(content.querySelectorAll(":scope > ul .own-action, :scope > ul [data-inline-reply]")).toHaveLength(0);
		expect(content.querySelectorAll(":scope > .m-comment-actions .own-action, :scope > .m-comment-actions [data-inline-reply]"))
			.toHaveLength(0);
		expect(content.querySelectorAll(":scope > ul > li").map((item) => item.textContent)).toEqual(["permalink"]);
		const summary = page.$("#c1 > summary");
		expect(summary.querySelector(".author").localName).toBe("em");
		expect(summary.querySelector(".author").textContent).toBe("[deleted]");
		expect(summary.querySelector(".m-comment-author").textContent).toBe("[deleted]");
		expect(page.alerts).toEqual([]);

		// Replies to it keep their own links.
		const reply = page.$("#c2 > .comment-content");
		expect(reply.querySelectorAll(".own-action")).toHaveLength(4);
		expect(reply.querySelectorAll("a[data-inline-reply]")).toHaveLength(2);
		expect(reply.querySelector(":scope > template.edit-source").content.textContent).toBe("My reply");
		expect(page.$("#c2 > summary .author").textContent).toBe("me");
	});

	test("a deleted comment with no name to replace keeps its tagline", async () => {
		const page = loadPage(comment("c1", { author: "", source: "Mine" }));
		page.click(page.$("ul a[data-inline-delete]"));
		await page.answer(new Response(null, { status: 204 }));
		expect(page.$(".comment-body").textContent).toBe("[deleted]");
		expect(page.$("#c1 > summary .author")).toBeNull();
		expect(page.$("#c1 > summary .m-comment-author").textContent).toBe("[deleted]");
	});

	test("deleting a post reloads it, and a failed delete says why", async () => {
		const page = loadPage(post());
		const menu = page.$(".post-hero details.m-overflow");
		menu.open = true;
		page.click(menu.querySelector("a[data-inline-delete]"));
		expect(menu.open).toBe(false);
		expect(page.confirms).toEqual(["Delete this post on Reddit? This cannot be undone."]);
		expect(page.requests[0].url).toBe("/reddit/delete/abc");

		await page.answer(offline());
		expect(page.alerts).toEqual(["reddont did not confirm the delete. Check Reddit before trying again."]);
		page.click(page.$("ul a[data-inline-delete]"));
		await page.answer(plain("This instance is read-only.", 403));
		expect(page.alerts.at(-1)).toBe("This instance is read-only.");
		expect(page.reloads).toBe(0);

		page.click(page.$("ul a[data-inline-delete]"));
		await page.answer(json({ ok: true }));
		expect(page.reloads).toBe(1);
		expect(page.$(".self-text").textContent).toBe("Body");
	});

	test("links outside a comment or post, and other clicks, are left alone", () => {
		const page = loadPage('<a href="/reddit/delete/abc/x" data-inline-delete>delete</a><button type="button">other</button>');
		expect(page.click(page.$("a[data-inline-delete]")).defaultPrevented).toBe(false);
		expect(page.click(page.$("button")).defaultPrevented).toBe(false);
		expect(page.confirms).toEqual([]);
	});
});
