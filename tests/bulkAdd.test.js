const { describe, expect, test } = require("bun:test");
const fs = require("node:fs");
const path = require("node:path");
const { Document } = require("./test-support/fake-dom.cjs");

const source = fs.readFileSync(path.join(__dirname, "../src/views/scripts", "subscriptions.js"), "utf8");

// The bulk-add section as src/views/feed.rs renders it, with `text` typed in.
function typeNames(text) {
	const document = new Document(`<div id="bulk-add-container">
		<textarea id="bulk-input"></textarea>
		<div id="bulk-tags-container"></div>
		<div id="bulk-feedback"></div>
	</div>`);
	new Function("document", source)(document);
	document.dispatch("DOMContentLoaded", document);
	const input = document.getElementById("bulk-input");
	input.value = text;
	document.dispatch("input", input);
	return document;
}

const names = (document) => document.querySelectorAll(".bulk-tag").map((tag) => tag.childNodes[0].textContent.trim());

describe("bulk add", () => {
	test("shows a tag for each name, once", () => {
		expect(names(typeNames("programming, r/webdev\ntechnology webdev"))).toEqual(["r/programming", "r/webdev", "r/technology"]);
	});

	test("shows markup in the pasted text as text", () => {
		const document = typeNames('<img/src="x"/onerror="alert(1)"> <b>bold</b>');

		expect(names(document)).toEqual(['r/<img/src="x"/onerror="alert(1)">', "r/<b>bold</b>"]);
		expect(document.querySelectorAll("#bulk-tags-container *").map((element) => element.localName)).toEqual(["span", "button", "span", "button"]);
	});

	test("removes the tag whose button is pressed, whatever its name", () => {
		const document = typeNames("first it's');alert(1)// last");

		document.dispatch("click", document.querySelectorAll(".bulk-tag button")[1]);

		expect(names(document)).toEqual(["r/first", "r/last"]);
	});
});
