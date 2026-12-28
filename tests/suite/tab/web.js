// The rest of what reddont's scripts take from a browser, and what the tests
// read and change through it. dom.js has the page itself.
class Headers {
	constructor(headers = {}) {
		this.values = new Map(Object.entries(headers).map(([name, value]) => [name.toLowerCase(), String(value)]));
	}

	get(name) {
		return this.values.get(name.toLowerCase()) ?? null;
	}

	has(name) {
		return this.values.has(name.toLowerCase());
	}
}

class Response {
	constructor(body, { status = 200, headers = {}, redirected = false } = {}) {
		this.body = body ?? "";
		this.status = status;
		this.ok = status >= 200 && status < 300;
		this.headers = headers instanceof Headers ? headers : new Headers(headers);
		this.redirected = redirected;
	}

	async text() {
		return this.body;
	}

	async json() {
		return JSON.parse(this.body);
	}

	clone() {
		return new Response(this.body, this);
	}
}

class URL {
	constructor(address, base = null) {
		Object.assign(this, JSON.parse(parseUrl(String(address), base && String(base))));
	}
}

class URLSearchParams {
	constructor(fields) {
		this.fields = Symbol.iterator in fields ? [...fields] : Object.entries(fields);
	}

	toString() {
		return this.fields.map((field) => field.map((part) => encodeField(String(part))).join("=")).join("&");
	}
}

class FormData {
	constructor(form) {
		this.fields = form.querySelectorAll("[name]").map((field) => [field.name, field.value]);
	}

	[Symbol.iterator]() {
		return this.fields[Symbol.iterator]();
	}
}

// QuickJS has no Intl. This writes a score as the phone layout shows it.
const Intl = {
	NumberFormat: class {
		constructor(...given) {
			const known = ["en-US", { notation: "compact", maximumFractionDigits: 1 }];
			if (JSON.stringify(given) !== JSON.stringify(known)) throw new Error("The fake Intl knows one number format.");
		}

		format(number) {
			const [size, unit] = [[1e6, "M"], [1e3, "K"]].find(([size]) => Math.abs(number) >= size) ?? [1, ""];
			return `${Math.round((number / size) * 10) / 10}${unit}`;
		}
	},
};

const console = { log() {}, error() {} };

// What happened in the tab, and how it behaves.
const tab = {
	requests: [], alerts: [], confirms: [], visits: [], reloads: 0, observer: null, listeners: {},
	confirms_with: true, is_phone: false,
};

Object.assign(globalThis, {
	window: globalThis,
	alert: (message) => { tab.alerts.push(message); },
	confirm: (message) => {
		tab.confirms.push(message);
		return tab.confirms_with;
	},
	location: {
		assign: (address) => { tab.visits.push(address); },
		reload: () => { tab.reloads++; },
	},
	matchMedia: (query) => ({ matches: tab.is_phone && query === "(max-width: 767px)" }),
	addEventListener: (type, listener) => { tab.listeners[type] = listener; },
	sessionStorage: {
		items: new Map(),
		getItem: (key) => sessionStorage.items.get(key) ?? null,
		setItem: (key, value) => { sessionStorage.items.set(key, String(value)); },
	},
});

globalThis.IntersectionObserver = class IntersectionObserver {
	constructor(callback, options) {
		Object.assign(this, { callback, options, targets: new Set() });
		tab.observer = this;
	}

	observe(target) {
		this.targets.add(target);
	}

	unobserve(target) {
		this.targets.delete(target);
	}

	disconnect() {
		this.targets.clear();
	}
};

// Each request waits until the test answers it.
function fetch(address, { method = "GET", headers = {}, body = null, redirect = "follow" } = {}) {
	return new Promise((resolve, reject) => {
		const sent = { url: String(address), method, headers, body: body && String(body), redirect };
		tab.requests.push({ sent, resolve, reject });
	});
}

// Answers the first request still waiting.
function answer({ status, headers, body }) {
	const request = tab.requests.find(({ is_answered }) => !is_answered);
	if (!request) throw new Error("No request is waiting for an answer.");
	request.is_answered = true;
	const redirects = status >= 300 && status < 400;
	if (status === 599 || (redirects && request.sent.redirect === "error")) {
		request.reject(new TypeError("Failed to fetch"));
	} else if (redirects) {
		request.resolve(new Response("<!DOCTYPE html>", { headers: { "Content-Type": "text/html" }, redirected: true }));
	} else {
		request.resolve(new Response(body, { status, headers }));
	}
}

let document;

// The one element the selector finds.
function one(selector) {
	const found = document.querySelectorAll(selector);
	if (found.length !== 1) throw new Error(`${found.length} elements match ${selector}`);
	return found[0];
}
