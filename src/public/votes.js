// Delegation also handles infinite-scroll posts and newly expanded comments.
document.addEventListener("click", async (event) => {
	const button = event.target.closest("button[data-vote-id]");
	if (!button || button.disabled) return;
	event.preventDefault(); // The desktop comment arrows sit inside its collapse toggle.
	const id = button.dataset.voteId;
	if (!VOTE_ID.test(id)) return;
	const buttons = document.querySelectorAll(`button[data-vote-id="${id}"]`);
	const dir = button.getAttribute("aria-pressed") === "true" ? "0" : button.value;
	for (const arrow of buttons) arrow.disabled = true;
	try {
		const response = await fetch("/reddit/vote", {
			method: "POST",
			body: new URLSearchParams({ id, dir }),
			headers: { "X-CSRF-Token": document.querySelector('meta[name="csrf-token"]').content },
			redirect: "error",
		});
		if (response.status !== 204) {
			const message = response.headers.get("content-type")?.startsWith("text/plain") && await response.text();
			throw new Error(message || "Reddit did not confirm your vote.");
		}
		applyRedditVote(document, id, dir);
		rememberRedditVote(id, dir);
	} catch (error) {
		window.alert(error.message);
	} finally {
		for (const arrow of buttons) arrow.disabled = false;
	}
});

// Reddit fullnames need no escaping in an attribute selector.
const VOTE_ID = /^t[13]_[a-z0-9]{1,20}$/;
const VOTE_DIRS = ["1", "-1", "0"];
const VOTES_KEY = "reddont:votes";
const REMEMBERED_VOTES = 500;

// Sets the arrows and moves the scores from whichever arrow is pressed now,
// so applying the same vote twice changes nothing.
function applyRedditVote(root, id, dir) {
	const buttons = root.querySelectorAll(`button[data-vote-id="${id}"]`);
	const previous = [...buttons].find((arrow) => arrow.getAttribute("aria-pressed") === "true");
	for (const arrow of buttons) arrow.setAttribute("aria-pressed", String(arrow.value === dir));
	const delta = Number(dir) - Number(previous?.value || 0);
	if (!delta) return;
	for (const counter of root.querySelectorAll(`[data-vote-score="${id}"][data-score]`)) {
		const score = Number(counter.dataset.score) + delta;
		counter.dataset.score = score;
		if (counter.classList.contains("m-vote-count")) {
			counter.textContent = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 }).format(score);
		} else if (counter.closest(".tagline")) {
			counter.textContent = score + (score === 1 ? " point" : " points");
		} else {
			counter.textContent = Math.abs(score) >= 10000 ? (score / 1000).toFixed(Math.abs(score) >= 100000 ? 0 : 1) + "k" : score;
		}
	}
}

// A page the browser keeps in memory, or a feed rebuilt from its saved pages,
// shows votes as they were when it loaded. The tab remembers each confirmed
// vote so those pages can catch up with votes cast since, here or elsewhere.
function rememberedRedditVotes() {
	try {
		const votes = JSON.parse(sessionStorage.getItem(VOTES_KEY));
		return votes && typeof votes === "object" && !Array.isArray(votes) ? votes : {};
	} catch {
		return {};
	}
}

function rememberRedditVote(id, dir) {
	try {
		const votes = rememberedRedditVotes();
		delete votes[id]; // The latest vote goes last and is kept longest.
		votes[id] = dir;
		const ids = Object.keys(votes);
		for (const old of ids.slice(0, ids.length - REMEMBERED_VOTES)) delete votes[old];
		sessionStorage.setItem(VOTES_KEY, JSON.stringify(votes));
	} catch {
		// Without storage, a restored page shows the votes it loaded with.
	}
}

function applyRememberedRedditVotes(root) {
	for (const [id, dir] of Object.entries(rememberedRedditVotes())) {
		if (VOTE_ID.test(id) && VOTE_DIRS.includes(dir)) applyRedditVote(root, id, dir);
	}
}

addEventListener("pageshow", (event) => {
	if (event.persisted) applyRememberedRedditVotes(document);
});
