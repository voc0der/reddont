// Edit and delete on the reader's own posts and comments. Edit opens a form
// in place of the text, filled with the text as written; saving shows
// Reddit's new text there. Delete asks first, then marks a comment deleted
// in place, or reloads a post's page to show it as Reddit now has it.
// Without this script the links lead to pages that do the same with plain
// forms. Delegation also covers comments that "load more comments" and new
// replies add.
document.addEventListener("click", (event) => {
	const link = event.target.closest("a[data-inline-edit], a[data-inline-delete]");
	if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
	const scope = link.closest(".comment-content, .post-hero");
	if (!scope) return;
	event.preventDefault();
	// The phone layout's links sit in a menu, which closes once one is chosen.
	const menu = link.closest("details.m-overflow");
	if (menu) menu.open = false;
	if (link.hasAttribute("data-inline-edit")) openEditForm(scope, link);
	else deleteThing(scope, link);
});

document.addEventListener("click", (event) => {
	const cancel = event.target.closest("form.inline-edit button[data-cancel]");
	if (!cancel) return;
	closeEditForm(cancel.form);
});

document.addEventListener("submit", (event) => {
	if (!event.target.matches("form.inline-edit")) return;
	event.preventDefault();
	saveEdit(event.target);
});

// Each layout has its own edit link; closing the form returns to the one used.
const editOpeners = new WeakMap();

function textElement(scope) {
	return scope.querySelector(scope.matches(".post-hero") ? ":scope > .self-text" : ":scope > .comment-body");
}

function openEditForm(scope, link) {
	const isPost = scope.matches(".post-hero");
	let form = scope.querySelector(":scope > form.inline-edit");
	if (!form) {
		form = document.createElement("form");
		form.className = "inline-edit";
		form.action = link.getAttribute("href");
		form.method = "post";
		const text = document.createElement("textarea");
		text.name = "text";
		text.rows = isPost ? 8 : 4;
		text.maxLength = isPost ? 40000 : 10000;
		text.required = !isPost;
		text.setAttribute("aria-label", isPost ? "Edit post text" : "Edit comment");
		const actions = document.createElement("div");
		actions.className = "inline-reply-actions";
		const submit = document.createElement("button");
		submit.type = "submit";
		submit.textContent = "Save";
		const cancel = document.createElement("button");
		cancel.type = "button";
		cancel.dataset.cancel = "";
		cancel.textContent = "Cancel";
		const status = document.createElement("span");
		status.className = "inline-reply-status";
		status.setAttribute("role", "status");
		actions.append(submit, cancel, status);
		form.append(text, actions);
		const current = textElement(scope);
		if (current) current.after(form);
		else scope.insertBefore(form, scope.querySelector(":scope > .m-post-actions, :scope > .buttons"));
	}
	// Each opening starts from the text as it is now.
	form.elements.text.value = scope.querySelector(":scope > template.edit-source")?.content.textContent ?? "";
	form.querySelector(".inline-reply-status").textContent = "";
	editOpeners.set(form, link);
	const current = textElement(scope);
	if (current) current.hidden = true;
	form.hidden = false;
	form.elements.text.focus();
}

function closeEditForm(form) {
	form.hidden = true;
	const current = textElement(form.parentElement);
	if (current) current.hidden = false;
	editOpeners.get(form)?.focus();
}

function csrfToken() {
	return document.querySelector('meta[name="csrf-token"]').content;
}

// Reddit's answer, or its error as reddont reports it.
async function readAnswer(response) {
	const type = response.headers.get("content-type") || "";
	const answer = type.startsWith("application/json") ? await response.json().catch(() => ({}))
		: { error: type.startsWith("text/plain") ? await response.text() : "" };
	if (!response.ok || answer.error) throw new Error(answer.error || "Reddit did not confirm the change.");
	return answer;
}

async function saveEdit(form) {
	if (form.dataset.sending) return;
	const scope = form.parentElement;
	const text = form.elements.text;
	const submit = form.querySelector('button[type="submit"]');
	const status = form.querySelector(".inline-reply-status");
	form.dataset.sending = "1";
	form.setAttribute("aria-busy", "true");
	submit.disabled = true;
	text.readOnly = true;
	status.textContent = "Saving…";
	try {
		let response;
		try {
			response = await fetch(form.action, {
				method: "POST",
				body: new URLSearchParams({ text: text.value }),
				headers: { Accept: "application/json", "X-CSRF-Token": csrfToken() },
				redirect: "error",
			});
		} catch {
			// The edit may have been saved before the connection failed.
			throw new Error("reddont did not confirm your edit. Check Reddit before trying again.");
		}
		const answer = await readAnswer(response);
		if (typeof answer.html === "string") {
			showEdit(scope, answer.html, text.value);
			closeEditForm(form);
		} else if (typeof answer.location === "string" && answer.location.startsWith("/comments/")) {
			// Saved, but reddont could not show the new text here.
			window.location.assign(answer.location);
		} else {
			throw new Error("Reddit did not confirm your edit.");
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

function showEdit(scope, html, source) {
	let current = textElement(scope);
	if (!current && html) {
		// A post that had no text gets a place for it.
		current = document.createElement("div");
		current.className = "self-text";
		scope.querySelector(":scope > form.inline-edit").before(current);
	}
	if (current) {
		const template = document.createElement("template");
		template.innerHTML = html;
		current.replaceChildren(template.content);
	}
	const sourceTemplate = scope.querySelector(":scope > template.edit-source");
	if (sourceTemplate) sourceTemplate.content.textContent = source;
}

async function deleteThing(scope, link) {
	if (link.dataset.sending) return;
	const isPost = scope.matches(".post-hero");
	if (!window.confirm(`Delete this ${isPost ? "post" : "comment"} on Reddit? This cannot be undone.`)) return;
	link.dataset.sending = "1";
	try {
		let response;
		try {
			response = await fetch(link.getAttribute("href"), {
				method: "POST",
				headers: { Accept: "application/json", "X-CSRF-Token": csrfToken() },
				redirect: "error",
			});
		} catch {
			throw new Error("reddont did not confirm the delete. Check Reddit before trying again.");
		}
		await readAnswer(response);
		if (isPost) window.location.reload();
		else markDeleted(scope);
	} catch (error) {
		window.alert(error.message);
	} finally {
		delete link.dataset.sending;
	}
}

// A deleted comment reads as Reddit then shows it, and can't be answered.
function markDeleted(content) {
	const body = content.querySelector(":scope > .comment-body");
	if (body) {
		const text = document.createElement("p");
		text.textContent = "[deleted]";
		body.replaceChildren(text);
		body.hidden = false;
	}
	for (const element of content.querySelectorAll(
		":scope > template.edit-source, :scope > form.inline-edit, :scope > form.inline-reply, .own-action",
	)) {
		if (element.closest(".comment-content") === content) element.remove();
	}
	for (const reply of content.querySelectorAll("a[data-inline-reply]")) {
		if (reply.closest(".comment-content") === content) (reply.parentElement.matches("li") ? reply.parentElement : reply).remove();
	}
	const summary = content.parentElement.querySelector(":scope > summary");
	const author = summary?.querySelector(".author");
	if (author) {
		const deleted = document.createElement("em");
		deleted.className = "author";
		deleted.textContent = "[deleted]";
		author.replaceWith(deleted);
	}
	const mobileAuthor = summary?.querySelector(".m-comment-author");
	if (mobileAuthor) mobileAuthor.textContent = "[deleted]";
}
