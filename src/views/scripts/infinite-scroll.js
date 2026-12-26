(function() {
  let isLoading = false;
  const sentinel = document.getElementById('infinite-scroll-sentinel');
  const loadingIndicator = document.getElementById('loading-indicator');
  const postsContainer = document.getElementById('posts-container');
  const feed = sentinel.dataset;
  let afterCursor = feed.after;
  let expiresAt = feed.expiresAt ? Number(feed.expiresAt) : null;
  let page = 1;

  // Going back to the feed without the browser's back/forward cache
  // renders only its first page, losing the place of a reader further
  // down. Each history entry keeps the pages it has shown, and a back
  // or forward navigation puts them back where the reader left off.
  const FEEDS_KEY = 'reddont:feeds';
  const SAVED_FEEDS = 4;
  const feedUrl = location.pathname + location.search;
  const feedKey = historyEntryKey();
  let chunks = [postsContainer.innerHTML];
  restoreFeed();

  const observer = new IntersectionObserver(async (entries) => {
    if (entries[0].isIntersecting && !isLoading && afterCursor) {
      isLoading = true;
      loadingIndicator.style.display = 'block';

      try {
        const params = new URLSearchParams({
          sort: feed.sort || 'hot',
          view: feed.view || 'compact',
          after: afterCursor,
          count: Number(feed.count || 0) + postsContainer.querySelectorAll('article.post').length,
          currentUrl: feed.currentUrl
        });
        if (feed.t) params.set('t', feed.t);

        const response = await fetch(`/api/r/${encodeURIComponent(feed.subreddit)}/posts?${params}`);
        const data = await response.json();

        if (data.error) {
          if (data.html) append(data.html);
          afterCursor = null;
          observer.disconnect();
          sentinel.remove();
          return;
        }

        if (data.html) {
          // Add a divider before the new posts
          append(`<div class="page-divider" data-page="${++page}">─────</div>${data.html}`);
          if (window.initVideoPreviews) {
            initVideoPreviews(postsContainer);
          }
        }

        afterCursor = data.empty ? null : data.after;
        if (data.expiresAt) expiresAt = expiresAt === null ? data.expiresAt : Math.min(expiresAt, data.expiresAt);

        if (!afterCursor) {
          observer.disconnect();
          sentinel.remove();
          loadingIndicator.textContent = 'No more posts';
          loadingIndicator.style.display = 'block';
        }
      } catch (error) {
        console.error('Error loading more posts:', error);
        loadingIndicator.textContent = 'Error loading posts';
      } finally {
        loadingIndicator.style.display = 'none';
        isLoading = false;
      }
    }
  }, { threshold: 0.1 });

  if (afterCursor) {
    observer.observe(sentinel);
  } else {
    sentinel.remove();
  }
  addEventListener('pagehide', saveFeed);
  addEventListener('pageshow', (event) => {
    if (event.persisted && expiresAt !== null && expiresAt <= Date.now()) location.reload();
  });
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') saveFeed();
  });

  function append(html) {
    postsContainer.insertAdjacentHTML('beforeend', html);
    chunks.push(html);
  }

  // A new visit to the same address is a new history entry with its
  // own key, so going back to one visit never shows another.
  function historyEntryKey() {
    try {
      let id = history.state && history.state.reddontFeed;
      if (!id) {
        id = Date.now().toString(36) + Math.random().toString(36).slice(2);
        history.replaceState(Object.assign({}, history.state, { reddontFeed: id }), '');
      }
      return `reddont:feed:${id}`;
    } catch (_error) {
      return null;
    }
  }

  function isHistoryNavigation() {
    const navigation = performance.getEntriesByType('navigation')[0];
    if (navigation) return navigation.type === 'back_forward';
    return Boolean(performance.navigation && performance.navigation.type === 2);
  }

  function savedFeedKeys() {
    try {
      const keys = JSON.parse(sessionStorage.getItem(FEEDS_KEY));
      return Array.isArray(keys) ? keys : [];
    } catch (_error) {
      return [];
    }
  }

  function restoreFeed() {
    if (!feedKey || !isHistoryNavigation()) return;
    let saved;
    try {
      saved = JSON.parse(sessionStorage.getItem(feedKey));
    } catch (_error) {
      return;
    }
    if (!saved || saved.url !== feedUrl || !Array.isArray(saved.chunks) || !saved.chunks.length) return;
    // Reject snapshots from before the community fallback policy.
    if (saved.version !== 2 || Boolean(saved.canWrite) !== __CAN_WRITE__) return;
    if (saved.expiresAt !== null && (!Number.isFinite(saved.expiresAt) || saved.expiresAt <= Date.now())) return;
    chunks = saved.chunks;
    postsContainer.innerHTML = chunks.join('');
    // The saved pages show votes as they were when each page loaded.
    // votes.js, which loads with defer, puts back votes cast since.
    if (saved.canWrite) {
      document.addEventListener('DOMContentLoaded', () => applyRememberedRedditVotes(postsContainer), { once: true });
    }
    if (saved.style) postsContainer.setAttribute('style', saved.style);
    afterCursor = saved.after || null;
    expiresAt = saved.expiresAt;
    page = saved.page || 1;
    // The header above the posts is rendered afresh and images may
    // not have loaded yet, so the old scroll offset can miss. Place
    // the remembered post at its old height instead, without the
    // browser's own restoration moving the page afterwards.
    history.scrollRestoration = 'manual';
    const anchor = postsContainer.querySelectorAll('article.post')[saved.anchor];
    const top = anchor ? anchor.getBoundingClientRect().top + window.scrollY - saved.offset : saved.scrollY;
    window.scrollTo({ top, left: 0, behavior: 'instant' });
  }

  function saveFeed() {
    if (!feedKey) return;
    // The first post that starts on screen marks the reader's place.
    const posts = postsContainer.querySelectorAll('article.post');
    let anchor = 0;
    while (anchor < posts.length - 1 && posts[anchor].getBoundingClientRect().top < 0) anchor++;
    const state = JSON.stringify({
      version: 2,
      canWrite: __CAN_WRITE__,
      url: feedUrl,
      chunks,
      style: postsContainer.getAttribute('style'),
      after: afterCursor,
      expiresAt,
      page,
      anchor,
      offset: posts.length ? posts[anchor].getBoundingClientRect().top : 0,
      scrollY: window.scrollY
    });
    try {
      // Most recent first. The oldest feeds make room for this one.
      const others = savedFeedKeys().filter((key) => key !== feedKey);
      while (others.length >= SAVED_FEEDS) sessionStorage.removeItem(others.pop());
      for (;;) {
        try {
          sessionStorage.setItem(feedKey, state);
          break;
        } catch (error) {
          if (!others.length) throw error;
          sessionStorage.removeItem(others.pop());
        }
      }
      sessionStorage.setItem(FEEDS_KEY, JSON.stringify([feedKey].concat(others)));
    } catch (_error) {
      // Without room to save, going back starts over at the first
      // page, rather than at an older place.
      try {
        sessionStorage.removeItem(feedKey);
      } catch (_ignored) {}
    }
  }
})();
