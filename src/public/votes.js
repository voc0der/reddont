// Delegation also handles infinite-scroll posts and newly expanded comments.
document.addEventListener("click", async (event) => {
	const button = event.target.closest("button[data-vote-id]");
	if (!button || button.disabled) return;
	event.preventDefault(); // The desktop comment arrows sit inside its collapse toggle.
	const id = CSS.escape(button.dataset.voteId);
	const buttons = document.querySelectorAll(`button[data-vote-id="${id}"]`);
	const dir = button.getAttribute("aria-pressed") === "true" ? "0" : button.value;
	for (const arrow of buttons) arrow.disabled = true;
	try {
		const response = await fetch("/reddit/vote", {
			method: "POST",
			body: new URLSearchParams({ id: button.dataset.voteId, dir }),
			headers: { "X-CSRF-Token": document.querySelector('meta[name="csrf-token"]').content },
			redirect: "error",
		});
		if (response.status !== 204) {
			const message = response.headers.get("content-type")?.startsWith("text/plain") && await response.text();
			throw new Error(message || "Reddit did not confirm your vote.");
		}
		applyRedditVote(document, id, dir);
		button.dispatchEvent(new CustomEvent("reddont-vote", { bubbles: true, detail: { id, dir } }));
	} catch (error) {
		window.alert(error.message);
	} finally {
		for (const arrow of buttons) arrow.disabled = false;
	}
});

// Also used on an infinite feed's saved copy when the reader votes there.
function applyRedditVote(root, id, dir) {
	const buttons = root.querySelectorAll(`button[data-vote-id="${id}"]`);
	const previous = [...buttons].find((arrow) => arrow.getAttribute("aria-pressed") === "true");
	for (const arrow of buttons) arrow.setAttribute("aria-pressed", String(arrow.value === dir));
	const delta = Number(dir) - Number(previous?.value || 0);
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
