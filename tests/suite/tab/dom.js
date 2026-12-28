// A small stand-in for the browser DOM, enough to run reddont's page scripts. It
// parses the simple, well-formed markup tests write, and matches selectors built
// from tags, classes, IDs, attributes, :scope, :last-child, and the child and
// descendant combinators. Anything else throws, so a script that starts relying
// on more fails its tests instead of passing by accident.

const VOID_TAGS = new Set(["br", "hr", "img", "input", "link", "meta"]);
const STRING_PROPERTIES = { id: "id", className: "class", type: "type", name: "name", href: "href", action: "action", method: "method" };
const BOOLEAN_PROPERTIES = { hidden: "hidden", open: "open", disabled: "disabled", required: "required", readOnly: "readonly" };

function decode(text) {
	return text.replace(/&(amp|lt|gt|quot|#39);/g, (_, name) => ({ amp: "&", lt: "<", gt: ">", quot: '"', "#39": "'" })[name]);
}

class Node {
	constructor(document) {
		this.ownerDocument = document;
		this.parentNode = null;
		this.listeners = {};
	}

	addEventListener(type, listener) {
		this.listeners[type] = [...(this.listeners[type] ?? []), listener];
	}

	get parentElement() {
		return this.parentNode instanceof Element ? this.parentNode : null;
	}

	get isConnected() {
		return this.ownerDocument.contains(this);
	}

	contains(node) {
		for (let ancestor = node; ancestor; ancestor = ancestor.parentNode) {
			if (ancestor === this) return true;
		}
		return false;
	}

	remove() {
		if (!this.parentNode) return;
		const siblings = this.parentNode.childNodes;
		siblings.splice(siblings.indexOf(this), 1);
		this.parentNode = null;
	}
}

class Text extends Node {
	constructor(document, data) {
		super(document);
		this.data = data;
	}

	get textContent() {
		return this.data;
	}
}

// Holds children; DocumentFragment and Element share it.
class ParentNode extends Node {
	constructor(document) {
		super(document);
		this.childNodes = [];
	}

	get children() {
		return this.childNodes.filter((node) => node instanceof Element);
	}

	get textContent() {
		return this.childNodes.map((node) => node.textContent).join("");
	}

	set textContent(text) {
		this.replaceChildren(String(text));
	}

	// Strings become text, and a fragment gives up its children.
	adopt(nodes) {
		return nodes.flatMap((node) => {
			if (typeof node === "string") return [new Text(this.ownerDocument, node)];
			if (node instanceof DocumentFragment) {
				const moved = [...node.childNodes];
				for (const child of moved) child.parentNode = null;
				node.childNodes = [];
				return moved;
			}
			node.remove();
			return [node];
		});
	}

	// Finds the index only once the nodes have left their old places.
	insert(nodes, reference) {
		const adopted = this.adopt(nodes);
		const index = reference ? this.childNodes.indexOf(reference) : this.childNodes.length;
		if (index < 0) throw new Error("The fake DOM cannot insert before a node that is not a child.");
		for (const node of adopted) node.parentNode = this;
		this.childNodes.splice(index, 0, ...adopted);
	}

	append(...nodes) {
		this.insert(nodes, null);
	}

	prepend(...nodes) {
		this.insert(nodes, this.childNodes[0] ?? null);
	}

	insertBefore(node, reference) {
		this.insert([node], reference);
		return node;
	}

	replaceChildren(...nodes) {
		for (const child of [...this.childNodes]) child.remove();
		this.append(...nodes);
	}

	*descendants() {
		for (const child of this.children) {
			yield child;
			yield* child.descendants();
		}
	}

	querySelectorAll(selector) {
		const selectors = parseSelectorList(selector);
		return [...this.descendants()].filter((element) => selectors.some((parts) => matchesFrom(element, parts, parts.length - 1, this)));
	}

	querySelector(selector) {
		return this.querySelectorAll(selector)[0] ?? null;
	}
}

class DocumentFragment extends ParentNode {}

class Element extends ParentNode {
	constructor(document, tag) {
		super(document);
		this.localName = tag.toLowerCase();
		this.attributes = new Map();
		if (this.localName === "template") this.templateContent = new DocumentFragment(document);
		this.dataset = new Proxy({}, {
			get: (_, key) => this.getAttribute(dataAttribute(key)) ?? undefined,
			set: (_, key, value) => {
				this.setAttribute(dataAttribute(key), value);
				return true;
			},
			deleteProperty: (_, key) => {
				this.removeAttribute(dataAttribute(key));
				return true;
			},
			has: (_, key) => this.hasAttribute(dataAttribute(key)),
		});
		this.classList = {
			add: (...names) => {
				const classes = new Set(this.className.split(/\s+/).filter(Boolean));
				for (const name of names) classes.add(name);
				this.className = [...classes].join(" ");
			},
			contains: (name) => this.className.split(/\s+/).includes(name),
		};
	}

	get tagName() {
		return this.localName.toUpperCase();
	}

	getAttribute(name) {
		return this.attributes.get(name) ?? null;
	}

	setAttribute(name, value) {
		this.attributes.set(name, String(value));
	}

	hasAttribute(name) {
		return this.attributes.has(name);
	}

	removeAttribute(name) {
		this.attributes.delete(name);
	}

	// A template's fragment, or a <meta> element's content attribute.
	get content() {
		return this.templateContent ?? this.getAttribute("content");
	}

	get innerHTML() {
		throw new Error("The fake DOM does not serialize markup.");
	}

	set innerHTML(html) {
		const target = this.templateContent ?? this;
		target.replaceChildren();
		parseInto(target, html, this.ownerDocument);
	}

	// What the markup says until something sets another value.
	get value() {
		return this.currentValue ?? (this.localName === "textarea" ? this.textContent : this.getAttribute("value") ?? "");
	}

	set value(value) {
		this.currentValue = String(value);
	}

	get form() {
		return this.closest("form");
	}

	get elements() {
		return Object.fromEntries(this.querySelectorAll("[name]").map((element) => [element.name, element]));
	}

	reset() {
		for (const field of this.querySelectorAll("textarea")) field.currentValue = undefined;
	}

	requestSubmit() {
		this.ownerDocument.dispatch("submit", this);
	}

	focus(options = null) {
		this.ownerDocument.activeElement = this;
		this.ownerDocument.focusOptions = options;
	}

	before(...nodes) {
		this.parentNode.insert(nodes, this);
	}

	after(...nodes) {
		const siblings = this.parentNode.childNodes;
		this.parentNode.insert(nodes, siblings[siblings.indexOf(this) + 1] ?? null);
	}

	replaceWith(...nodes) {
		this.parentNode.insert(nodes, this);
		this.remove();
	}

	matches(selector) {
		return parseSelectorList(selector).some((parts) => matchesFrom(this, parts, parts.length - 1, this));
	}

	closest(selector) {
		for (let element = this; element; element = element.parentElement) {
			if (element.matches(selector)) return element;
		}
		return null;
	}
}

for (const [property, attribute] of Object.entries(STRING_PROPERTIES)) {
	Object.defineProperty(Element.prototype, property, {
		get() {
			return this.getAttribute(attribute) ?? "";
		},
		set(value) {
			this.setAttribute(attribute, value);
		},
	});
}

for (const [property, attribute] of Object.entries(BOOLEAN_PROPERTIES)) {
	Object.defineProperty(Element.prototype, property, {
		get() {
			return this.hasAttribute(attribute);
		},
		set(value) {
			if (value) this.setAttribute(attribute, "");
			else this.removeAttribute(attribute);
		},
	});
}

function dataAttribute(key) {
	return `data-${String(key).replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`)}`;
}

// Selectors: a list of complex selectors, each an array alternating compound
// selectors and combinators (" " or ">").
function parseSelectorList(text) {
	const list = [];
	let parts = [];
	let compound = null;
	let pendingCombinator = null;
	const pattern = /\s*(,|>)\s*|\s+|:scope|:last-child|\*|[a-zA-Z][\w-]*|\.[\w-]+|#[\w-]+|\[([\w-]+)(?:="([^"]*)")?\]/y;
	const startCompound = () => {
		if (compound) return;
		if (parts.length) parts.push(pendingCombinator ?? " ");
		pendingCombinator = null;
		compound = { tag: null, scope: false, last: false, ids: [], classes: [], attributes: [] };
		parts.push(compound);
	};
	while (pattern.lastIndex < text.length) {
		const start = pattern.lastIndex;
		const match = pattern.exec(text);
		if (!match) throw new Error(`The fake DOM cannot match the selector ${JSON.stringify(text)} at ${JSON.stringify(text.slice(start))}.`);
		const token = match[0];
		if (match[1] === ",") {
			list.push(parts);
			parts = [];
			compound = null;
			pendingCombinator = null;
		} else if (match[1] === ">") {
			compound = null;
			pendingCombinator = ">";
		} else if (!token.trim()) {
			compound = null;
		} else {
			startCompound();
			if (token === ":scope") compound.scope = true;
			else if (token === ":last-child") compound.last = true;
			else if (token === "*") compound.tag = "*";
			else if (token[0] === ".") compound.classes.push(token.slice(1));
			else if (token[0] === "#") compound.ids.push(token.slice(1));
			else if (token[0] === "[") compound.attributes.push({ name: match[2], value: match[3] });
			else compound.tag = token.toLowerCase();
		}
	}
	list.push(parts);
	if (list.some((complex) => !complex.length || typeof complex.at(-1) === "string")) {
		throw new Error(`The fake DOM cannot match the selector ${JSON.stringify(text)}.`);
	}
	return list;
}

function matchesCompound(element, compound, scope) {
	if (compound.scope && element !== scope) return false;
	if (compound.last && element.parentNode.children.at(-1) !== element) return false;
	if (compound.tag && compound.tag !== "*" && compound.tag !== element.localName) return false;
	if (compound.ids.some((id) => element.id !== id)) return false;
	if (compound.classes.some((name) => !element.classList.contains(name))) return false;
	return compound.attributes.every(({ name, value }) => (value === undefined ? element.hasAttribute(name) : element.getAttribute(name) === value));
}

function matchesFrom(element, parts, index, scope) {
	if (!matchesCompound(element, parts[index], scope)) return false;
	if (index === 0) return true;
	if (parts[index - 1] === ">") {
		return Boolean(element.parentElement) && matchesFrom(element.parentElement, parts, index - 2, scope);
	}
	for (let ancestor = element.parentElement; ancestor; ancestor = ancestor.parentElement) {
		if (matchesFrom(ancestor, parts, index - 2, scope)) return true;
	}
	return false;
}

// Well-formed markup only: every element closes, except void ones. Attribute
// names and unquoted values can't hold quotes, "=", "<", ">" or "`", as in
// HTML, so each attribute splits only one way and parsing can't backtrack
// exponentially.
function parseInto(root, html, document) {
	const stack = [root];
	const pattern = /<!--[\s\S]*?-->|<\/([a-zA-Z][\w-]*)\s*>|<([a-zA-Z][\w-]*)((?:\s+[^\s"'<>/=`]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'<>=`]+))?)*)\s*\/?>|[^<]+/gy;
	let match;
	while (pattern.lastIndex < html.length) {
		const start = pattern.lastIndex;
		match = pattern.exec(html);
		if (!match) throw new Error(`The fake DOM cannot parse ${JSON.stringify(html.slice(start, start + 40))}.`);
		const [token, closing, opening, attributes] = match;
		const parent = stack.at(-1);
		if (token.startsWith("<!--")) continue;
		if (closing) {
			const open = stack.pop();
			const element = open instanceof DocumentFragment ? stack.pop() : open;
			if (!(element instanceof Element) || element.localName !== closing.toLowerCase()) {
				throw new Error(`The fake DOM found </${closing}> without its opening tag.`);
			}
		} else if (opening) {
			const element = new Element(document, opening);
			for (const [, name, double, single, bare] of attributes.matchAll(/([^\s"'<>/=`]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'<>=`]+)))?/g)) {
				element.setAttribute(name.toLowerCase(), decode(double ?? single ?? bare ?? ""));
			}
			parent.append(element);
			if (!VOID_TAGS.has(element.localName)) {
				stack.push(element);
				if (element.templateContent) stack.push(element.templateContent);
			}
		} else {
			parent.append(decode(token));
		}
	}
	if (stack.length > 1) throw new Error(`The fake DOM found <${stack.at(-1).localName}> without its closing tag.`);
}

class Document extends ParentNode {
	constructor(html) {
		super(null);
		this.ownerDocument = this;
		this.activeElement = null;
		this.documentElement = new Element(this, "html");
		this.head = new Element(this, "head");
		this.body = new Element(this, "body");
		this.documentElement.append(this.head, this.body);
		this.append(this.documentElement);
		parseInto(this.body, html, this);
	}

	createElement(tag) {
		return new Element(this, tag);
	}

	getElementById(id) {
		return [...this.descendants()].find((element) => element.id === id) ?? null;
	}

	// An event bubbles from its target up to the document, even if a listener
	// moves the target.
	dispatch(type, target, init = {}) {
		const event = {
			type, target, button: 0, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...init,
			defaultPrevented: false,
			preventDefault() {
				event.defaultPrevented = true;
			},
		};
		const path = [];
		for (let node = target; node; node = node.parentNode) path.push(node);
		for (const node of path) {
			for (const listener of node.listeners[type] ?? []) listener(event);
		}
		return event;
	}
}
