// What reddont's service worker finds around it: a network that names the path
// asked for, and the browser's caches.
const ORIGIN = "https://reddont.test";
const network = { is_online: true, asked: [], missing: [] };
const calls = { skipWaiting: 0, claim: 0, preload: 0 };
const pages = {};
const listeners = {};

const address = (request) => new URL(typeof request === "string" ? request : request.url, ORIGIN).href;
const fromNetwork = (request) => new Response(`network ${new URL(request.url).pathname}`);

fetch = async (request) => {
	network.asked.push(request.url);
	if (!network.is_online) throw new TypeError("Failed to fetch");
	return network.missing.includes(new URL(request.url).pathname) ? new Response("missing", { status: 404 }) : fromNetwork(request);
};

class Cache {
	entries = new Map();

	async match(request, { ignoreSearch = false } = {}) {
		const bare = (key) => (ignoreSearch ? key.split("?")[0] : key);
		return [...this.entries].find(([key]) => bare(key) === bare(address(request)))?.[1].clone();
	}

	async put(request, response) {
		this.entries.set(address(request), response);
	}

	async addAll(urls) {
		for (const url of urls) this.entries.set(address(url), new Response(`cached ${url}`));
	}
}

const caches = {
	stores: new Map(),
	async open(name) {
		if (!caches.stores.has(name)) caches.stores.set(name, new Cache());
		return caches.stores.get(name);
	},
	keys: async () => [...caches.stores.keys()],
	delete: async (name) => caches.stores.delete(name),
	async match(request) {
		for (const cache of caches.stores.values()) {
			const response = await cache.match(request);
			if (response) return response;
		}
	},
};

const self = {
	location: new URL("/service-worker.js", ORIGIN),
	addEventListener: (type, listener) => { listeners[type] = listener; },
	skipWaiting: () => { calls.skipWaiting++; },
	registration: { navigationPreload: { enable: async () => { calls.preload++; } } },
	clients: { claim: async () => { calls.claim++; }, get: async (id) => pages[id] },
};

// Sends the worker an event and waits for the work it starts.
async function send(type, event = {}) {
	let work;
	listeners[type]({ ...event, waitUntil: (promise) => { work = promise; } });
	await work;
}

// The worker's answer to a request, or null when it leaves it to the browser.
async function ask(url, { method = "GET", destination = "", headers = {}, preload } = {}) {
	const request = { url: new URL(url, ORIGIN).href, method, destination, headers: new Headers(headers) };
	let responding = null;
	const respondWith = (promise) => { responding = promise; };
	listeners.fetch({ request, preloadResponse: Promise.resolve(preload && new Response(preload)), respondWith });
	const response = await responding;
	return response && { status: response.status, type: response.headers.get("content-type"), text: await response.text() };
}
