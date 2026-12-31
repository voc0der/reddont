async function toggleSub(sub) {
  let thinger = document.getElementById(`thinger_${sub}`);
  if (thinger.innerText === 'unsubscribe') {
    await doThing(sub, 'unsubscribe');
  } else {
    await doThing(sub, 'subscribe');
  }
}

function getCookie(name) {
  const value = `; ${document.cookie}`;
  const parts = value.split(`; ${name}=`);
  if (parts.length === 2) return parts.pop().split(";").shift();
}

function getCsrfToken() {
  const meta = document.querySelector('meta[name="csrf-token"]');
  return meta ? meta.getAttribute("content") : "";
}

async function doThing(sub, thing) {
  const jwtToken = getCookie("auth_token");
  const response = await fetch(`/${thing}`, {
    method: 'POST',
    headers: {
      'Authorization': `Bearer ${jwtToken}`,
      'X-CSRF-Token': getCsrfToken(),
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ subreddit: sub }),
  });

  let thinger = document.getElementById(`thinger_${sub}`);
  if (thing === 'subscribe') {
    thinger.innerText = 'unsubscribe';
  } else {
    thinger.innerText = 'subscribe';
  }

  if (!response.ok) {
    console.error(response);
    console.error(`Failed to do ${thing}`);
  }
}

function toggleDetails(details_id) {
  var detailsElement = document.getElementById(details_id);
  if (detailsElement) {
    detailsElement.open = !detailsElement.open;
    document.querySelectorAll('.self-post-expando[aria-controls]').forEach(function (toggle) {
      if (toggle.getAttribute('aria-controls') !== details_id) return;
      toggle.setAttribute('aria-expanded', String(detailsElement.open));
      toggle.setAttribute('aria-label', detailsElement.open ? 'Collapse text preview' : 'Preview text post');
      var icon = toggle.querySelector('.expando-icon');
      if (icon) icon.textContent = detailsElement.open ? '−' : '+';
    });
    document.querySelectorAll('.expando-button[aria-controls]').forEach(function (toggle) {
      if (toggle.getAttribute('aria-controls') !== details_id) return;
      toggle.setAttribute('aria-expanded', String(detailsElement.open));
    });
    if (detailsElement.open) {
      if (window.suspendPostVideoPreview) {
        suspendPostVideoPreview(detailsElement);
      }
      var video = detailsElement.querySelector('.expanded-video');
      if (video && window.initVideoPlayer) {
        initVideoPlayer(video, false);
      }
    } else {
      detailsElement.querySelectorAll('video').forEach(function (video) {
        if (window.releaseVideoPlayer) {
          releaseVideoPlayer(video);
        } else {
          video.pause();
        }
      });
      if (window.resumePostVideoPreview) {
        resumePostVideoPreview(detailsElement);
      }
    }
  }
}

function toggleSensitiveText(button) {
  if (!button) return;
  var contentId = button.getAttribute('aria-controls');
  var content = contentId ? document.getElementById(contentId) : null;
  if (!content) return;

  var reveal = content.hidden;
  content.hidden = !reveal;
  button.setAttribute('aria-expanded', String(reveal));
  var label = button.querySelector('.sensitive-text-label');
  if (label) {
    label.textContent = reveal ? button.dataset.hideLabel : button.dataset.revealLabel;
  }
}

// === SUBSCRIPTION MANAGEMENT FUNCTIONS ===

// Toggle bulk add section visibility
function toggleBulkAdd() {
  const bulkContainer = document.getElementById('bulk-add-container');
  const open = bulkContainer.style.display === 'none';
  bulkContainer.style.display = open ? 'block' : 'none';
  const toggle = document.querySelector('[aria-controls="bulk-add-container"]');
  if (toggle) toggle.setAttribute('aria-expanded', String(open));
  if (open) document.getElementById('bulk-input').focus();
}

// Parse pasted content and create tags
let bulkTags = new Set();

document.addEventListener('DOMContentLoaded', () => {
  const bulkInput = document.getElementById('bulk-input');
  if (bulkInput) {
    bulkInput.addEventListener('paste', (e) => {
      setTimeout(() => parseAndTagify(), 100);
    });
    bulkInput.addEventListener('input', () => {
      parseAndTagify();
    });
  }
});

function parseAndTagify() {
  const input = document.getElementById('bulk-input');
  if (!input) return;

  const text = input.value;

  // Parse subreddit names: split by newlines, commas, spaces
  // Remove r/ prefix if present, clean whitespace
  const names = text
    .split(/[\n,\s]+/)
    .map(name => name.trim())
    .map(name => name.replace(/^r\//, ''))
    .filter(name => name.length > 0);

  // Update the set
  bulkTags = new Set(names);

  // Render tags
  renderBulkTags();
}

function renderBulkTags() {
  const container = document.getElementById('bulk-tags-container');
  if (!container) return;

  container.replaceChildren();

  if (bulkTags.size === 0) return;

  bulkTags.forEach(tag => {
    const tagEl = document.createElement('span');
    tagEl.className = 'bulk-tag';
    // A pasted name can hold markup, so it only ever becomes text.
    const removeBtn = document.createElement('button');
    removeBtn.textContent = '×';
    removeBtn.addEventListener('click', () => removeTag(tag));
    tagEl.append(`r/${tag} `, removeBtn);
    container.append(tagEl);
  });
}

function removeTag(tag) {
  bulkTags.delete(tag);
  renderBulkTags();
}

function clearBulkAdd() {
  document.getElementById('bulk-input').value = '';
  bulkTags.clear();
  renderBulkTags();
  document.getElementById('bulk-feedback').textContent = '';
}

async function processBulkAdd() {
  if (bulkTags.size === 0) {
    showBulkFeedback('Please enter at least one subreddit name', 'error');
    return;
  }

  const subreddits = Array.from(bulkTags);
  const jwtToken = getCookie("auth_token");
  const addBtn = document.getElementById('bulk-add-btn');

  addBtn.disabled = true;
  addBtn.innerText = 'Adding...';

  try {
    const response = await fetch('/subscribe-bulk', {
      method: 'POST',
      headers: {
        'Authorization': `Bearer ${jwtToken}`,
        'X-CSRF-Token': getCsrfToken(),
        'Content-Type': 'application/json',
      },
      body: JSON.stringify({ subreddits }),
    });

    if (response.ok) {
      const results = await response.json();
      let message = '';

      if (results.added.length > 0) {
        message += `Added ${results.added.length} subscription(s). `;
      }
      if (results.skipped.length > 0) {
        message += `Skipped ${results.skipped.length} (already subscribed). `;
      }
      if (results.failed.length > 0) {
        message += `Failed ${results.failed.length}. `;
      }

      showBulkFeedback(message, 'success');

      // Reload page after 1.5s to show new subscriptions
      setTimeout(() => window.location.reload(), 1500);
    } else {
      showBulkFeedback('Failed to add subscriptions', 'error');
    }
  } catch (error) {
    console.error('Bulk add error:', error);
    showBulkFeedback('Network error occurred', 'error');
  } finally {
    addBtn.disabled = false;
    addBtn.innerText = 'Add Subscriptions';
  }
}

function showBulkFeedback(message, type) {
  const feedback = document.getElementById('bulk-feedback');
  feedback.textContent = message;
  feedback.className = type === 'error' ? 'bulk-feedback-error' : 'bulk-feedback-success';
}

// How this list and Reddit's differ, while the reader chooses what to do.
let syncDifference = null;

function toggleSync() {
  const panel = document.getElementById('sync-container');
  panel.hidden = !panel.hidden;
  document.getElementById('sync-btn').setAttribute('aria-expanded', String(!panel.hidden));
  if (!panel.hidden) compareWithReddit();
}

function showSyncMessage(message, className = '') {
  const element = document.getElementById('sync-message');
  element.textContent = message;
  element.className = className;
}

// The answer, or null once the reader has been told what went wrong.
async function requestSync(changes) {
  const button = document.getElementById('sync-btn');
  button.disabled = true;
  document.getElementById('sync-choices').hidden = true;
  try {
    const response = await fetch('/subscribe-sync', changes && {
      method: 'POST',
      headers: { 'X-CSRF-Token': getCsrfToken(), 'Content-Type': 'application/json' },
      body: JSON.stringify(changes),
    });
    if (response.ok) return await response.json();
    showSyncMessage(await response.text(), 'bulk-feedback-error');
  } catch (error) {
    console.error('Sync error:', error);
    showSyncMessage('Could not sync. Reload the page and try again.', 'bulk-feedback-error');
  } finally {
    button.disabled = false;
  }
  return null;
}

async function compareWithReddit() {
  showSyncMessage('Comparing with Reddit…');
  syncDifference = await requestSync();
  if (!syncDifference) return;

  const { count, missing, extra } = syncDifference;
  if (missing.length === 0 && extra.length === 0) {
    showSyncMessage('Your subscriptions already match Reddit.', 'bulk-feedback-success');
    return;
  }
  // With nothing here to keep or remove, there's nothing to ask.
  if (count === 0) {
    await applySync(false);
    return;
  }

  // Each choice is offered only when it would change something.
  const list = (id, label, names) => {
    const element = document.getElementById(id);
    element.hidden = names.length === 0;
    element.textContent = `${label} (${names.length}): ${names.map(name => `r/${name}`).join(', ')}`;
  };
  list('sync-missing', 'Only on Reddit', missing);
  list('sync-extra', 'Only here', extra);
  const add = document.getElementById('sync-add');
  add.hidden = missing.length === 0;
  add.textContent = `Add ${missing.length} from Reddit${extra.length > 0 ? ', keep the rest' : ''}`;
  const replace = document.getElementById('sync-replace');
  replace.hidden = extra.length === 0;
  replace.textContent = `Match Reddit: ${missing.length > 0 ? `add ${missing.length}, ` : ''}remove ${extra.length}`;
  showSyncMessage("Your subscriptions here and on Reddit don't match.");
  document.getElementById('sync-choices').hidden = false;
}

// Adds what's only on Reddit, and with `match` removes what's only here.
async function applySync(match) {
  showSyncMessage('Syncing…');
  const result = await requestSync({ add: syncDifference.missing, remove: match ? syncDifference.extra : [] });
  if (!result) return;
  const removed = result.removed > 0 ? `, removed ${result.removed}` : '';
  showSyncMessage(`Added ${result.added}${removed}.`, 'bulk-feedback-success');
  // As after a bulk add, once there was time to read that.
  setTimeout(() => window.location.reload(), 1500);
}

// Filter subscriptions
function filterSubs() {
  const query = document.getElementById('subs-filter').value.toLowerCase();
  const subs = document.querySelectorAll('.sub-title');

  subs.forEach(sub => {
    const subreddit = sub.getAttribute('data-subreddit').toLowerCase();
    if (subreddit.includes(query)) {
      sub.style.display = '';
    } else {
      sub.style.display = 'none';
    }
  });
}

// Unsubscribe all with confirmation
function confirmUnsubscribeAll() {
  const confirmed = confirm('Are you sure you want to unsubscribe from ALL subreddits? This cannot be undone.');

  if (confirmed) {
    unsubscribeAll();
  }
}

async function unsubscribeAll() {
  const jwtToken = getCookie("auth_token");

  try {
    const response = await fetch('/unsubscribe-all', {
      method: 'POST',
      headers: {
        'Authorization': `Bearer ${jwtToken}`,
        'X-CSRF-Token': getCsrfToken(),
        'Content-Type': 'application/json',
      },
    });

    if (response.ok) {
      const result = await response.json();
      alert(`Successfully removed ${result.count} subscription(s)`);
      window.location.reload();
    } else {
      alert('Failed to remove subscriptions');
    }
  } catch (error) {
    console.error('Unsubscribe all error:', error);
    alert('Network error occurred');
  }
}
