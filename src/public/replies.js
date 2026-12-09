// A comment's reply link opens a form under the comment, and a posted reply
// joins the top of that comment's replies. Without this script the link
// leads to the reply page, which posts the same form. Delegation also
// covers comments that "load more comments" adds.
//
// The form at the top of a post's comments works the same way, for a comment
// on the post itself: it comes first in the discussion, and the form stays,
// emptied, for the next one.
document.addEventListener("click", (event) => {
	const link = event.target.closest("a[data-inline-reply]");
	if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
	const content = link.closest(".comment-content");
	if (!content) return;
	event.preventDefault();
	openReplyForm(content, link);
});

// Each layout has its own reply link; Cancel returns to the one used.
const replyOpeners = new WeakMap();

document.addEventListener("click", (event) => {
	const cancel = event.target.closest("form.inline-reply button[data-cancel]");
	if (!cancel) return;
	// Hiding keeps the draft for the next time the link opens the form.
	const form = cancel.form;
	form.hidden = true;
	replyOpeners.get(form)?.focus();
});

document.addEventListener("submit", (event) => {
	if (!event.target.matches("form.inline-reply")) return;
	event.preventDefault();
	postReply(event.target);
});

function openReplyForm(content, link) {
	let form = content.querySelector(":scope > form.inline-reply");
	if (!form) {
		form = document.createElement("form");
		form.className = "inline-reply";
		form.action = link.getAttribute("href");
		form.method = "post";
		const author = content.parentElement.querySelector(":scope > summary .author")?.textContent.trim();
		const text = document.createElement("textarea");
		text.name = "text";
		text.rows = 4;
		text.maxLength = 10000;
		text.required = true;
		text.setAttribute("aria-label", author ? `Reply to ${author}` : "Reply");
		const actions = document.createElement("div");
		actions.className = "inline-reply-actions";
		const submit = document.createElement("button");
		submit.type = "submit";
		submit.textContent = "Reply";
		const cancel = document.createElement("button");
		cancel.type = "button";
		cancel.dataset.cancel = "";
		cancel.textContent = "Cancel";
		const status = document.createElement("span");
		status.className = "inline-reply-status";
		status.setAttribute("role", "status");
		actions.append(submit, cancel, status);
		form.append(text, actions);
		// Between the comment's own buttons and its replies.
		content.insertBefore(form, content.querySelector(":scope > .replies"));
	}
	replyOpeners.set(form, link);
	form.hidden = false;
	form.elements.text.focus();
}

// The new reply's depth sets its shading, which alternates by level.
function replyDepth(comment) {
	let depth = 0;
	for (let ancestor = comment; ancestor; ancestor = ancestor.parentElement.closest(".comment")) depth++;
	return depth;
}

async function postReply(form) {
	if (form.dataset.sending) return;
	const text = form.elements.text;
	const submit = form.querySelector('button[type="submit"]');
	const status = form.querySelector(".inline-reply-status");
	const comment = form.closest(".comment");
	form.dataset.sending = "1";
	form.setAttribute("aria-busy", "true");
	submit.disabled = true;
	text.readOnly = true;
	status.textContent = "Posting…";
	try {
		let response;
		try {
			response = await fetch(form.action, {
				method: "POST",
				body: new URLSearchParams({ text: text.value, depth: replyDepth(comment) }),
				headers: { Accept: "application/json", "X-CSRF-Token": document.querySelector('meta[name="csrf-token"]').content },
				redirect: "error",
			});
		} catch {
			// The reply may have been posted before the connection failed.
			throw new Error("reddont did not confirm your reply. Check the thread before trying again.");
		}
		const type = response.headers.get("content-type") || "";
		const reply = type.startsWith("application/json") ? await response.json().catch(() => ({}))
			: { error: type.startsWith("text/plain") ? await response.text() : "" };
		if (!response.ok || reply.error) throw new Error(reply.error || "Reddit did not confirm your reply.");
		if (typeof reply.html === "string") {
			showReply(form, comment, reply.html);
		} else if (typeof reply.location === "string" && reply.location.startsWith("/comments/")) {
			// Posted, but reddont could not show it here.
			window.location.assign(reply.location);
		} else {
			throw new Error("Reddit did not confirm your reply.");
		}
	} catch (error) {
		status.textContent = error.message;
	} finally {
		delete form.dataset.sending;
		form.removeAttribute("aria-busy");
		submit.disabled = false;
		text.readOnly = false;
	}
}

function showReply(form, comment, html) {
	const template = document.createElement("template");
	template.innerHTML = html;
	const added = template.content.querySelector(".comment");
	if (comment) {
		const content = form.parentElement;
		let replies = content.querySelector(":scope > .replies");
		if (!replies) {
			replies = document.createElement("div");
			replies.className = "replies";
			content.append(replies);
			comment.classList.add("has-replies");
		}
		replies.prepend(template.content);
		form.remove();
	} else {
		// A comment on the post: first in the discussion, right after the form.
		form.after(template.content);
		form.reset();
		form.querySelector(".inline-reply-status").textContent = "";
	}
	added?.querySelector("summary")?.focus();
}
