# Browsing and subscriptions

Sign in to your reddont instance to read feeds and save subscriptions. Your
reddont account keeps these settings independently of any Reddit account.

## Get around

On desktop, the bar across the top links to **home**, **popular**, **all**,
**subs**, and **search**, followed by your subscriptions. **my subreddits**
lists them all, as Reddit Enhancement Suite does: type to filter the list and
press Enter to open the first match, or sort it by name or by when you last
visited each community. Visit times stay in the browser you visited from.
Select the reddont logo to return home, or your username or **preferences** to
open the dashboard.

On a phone, the **☰** navigation drawer lists **Home**, **Popular**, and
**All**, then each of your subscriptions, with the page you're on
highlighted. **Edit**, beside them, opens the subscriptions page. With more
than ten subscriptions, the drawer adds a filter, where Enter opens the first
match, and **Recent**, the five you visited last, from the same visit times
as on desktop. Search is the header's search button, and your username,
**Saved**, **Subscriptions**, and **Log out** are in its **⋯** menu.

Home combines your subscribed communities. If your subscription list is
empty, it shows the all feed. Open a community directly at `/r/community`.
Multiple communities can be combined as `/r/programming+technology`.

On home, **all**, and **popular**, the **hot**, **new**, **rising**,
**controversial**, and **top** feeds show only posts submitted within the past
seven days, including when paging or scrolling. Older pinned posts are excluded too.
Each tab keeps Reddit's listing order.

Individual and combined communities keep older posts available. In all five
sorts, each page puts posts from the past week first, preserving upstream order
within the recent and older groups.
Quiet communities with only older posts still show what is available.
Home uses Reddit's combined listing for your reddont subscriptions, so it can
differ from the personalized home feed of a separate Reddit account.

## Follow communities

Subscribe from a community page (**join** in the desktop sidebar, **Join**
on a phone) or open **subs** (**Edit** in the phone drawer) to manage your
list.

- Use **Bulk add** to add several at once. Paste names separated by commas
  or newlines, review the names, and select **Add Subscriptions**.
- Use **Sync from Reddit** to copy the list from your Reddit account. See
  [below](#sync-from-reddit).
- Filter the list to find a saved community.
- Unsubscribe individually: **unsubscribe** on desktop, or **Joined** on a
  phone, which turns to **Join** so you can tap it again to undo. **Unsubscribe
  All**, below the list, clears it.

These changes update only your reddont subscriptions. They do not subscribe
or unsubscribe your account on Reddit.

### Sync from Reddit

With your own session cookie or bearer token [saved](preferences.md#reddit-credentials),
the subscriptions page has **Sync from Reddit**. It compares your list with that
Reddit account's and shows which communities are only on Reddit and which are
only here. Then choose:

- **Add from Reddit, keep the rest** adds what's missing and removes nothing.
- **Match Reddit** also removes the communities that are only here.

A choice that would change nothing isn't offered. If you have no subscriptions
here yet, Reddit's are added right away.

Syncing runs only when you ask, works in read-only mode, and changes nothing on
Reddit. Profiles you follow there come along as `u_name`. A bearer token needs
Reddit's `mysubreddits` scope. An OAuth app or a credential another user shares
can't sync.

## Save posts and comments

Turn on **Enable saved posts and comments** in your
[preferences](preferences.md) to keep them for later. Posts then offer
**save** beside **share** on desktop, and comments beside **reddit**. On a
phone, **Save** is in the **⋯** menu of each post and comment. Once
something is saved, it offers **unsave** instead.

**saved**, between your username and **preferences** on desktop, opens what
you saved, most recently saved first. On a phone, it's in the **⋯** account
menu. A saved comment shows under the title of the
post it's on, which opens the discussion; **permalink** opens the comment's
thread. Each visit loads everything from Reddit again, so scores and comment
counts are current. Anything Reddit no longer returns, such as a post in a
community that went private, keeps its place with **unsave**.

Saves belong to your reddont account. They aren't saved to a Reddit account.
Turning the preference off hides them without deleting them.

## Choose how posts look

The desktop layout follows old reddit with Reddit Enhancement Suite. The tabs
beside the logo choose the sort; for **top** and **controversial**, **links
from** selects the time range. Community feeds default to all time and offer
hour, day, week, month, year, and all time. On home, **all**, and **popular**,
the choices stop at a week (the default); older links requesting a month, year,
or all time use the past week instead.
**show images** switches to card view, which
opens every post's media in place, and **hide images** returns to the compact
listing. On a phone, the same choices live in the sort and view menus above
the feed.

Select a post's thumbnail or its expando button to open media or text in
place. Galleries step through their images with the arrows above them.
Comments open the discussion page, where `[–]` collapses a comment and its
replies, **hide child comments** folds just the replies, and **permalink**
opens a single comment thread.

Links to Reddit inside comments and post text open in reddont: a link to a
post or comment opens its discussion or comment thread, and a link to a
community opens the community. A share link, such as
`reddit.com/r/LocalLLaMA/s/ktsZE4emLw`, asks Reddit which post it shares and
opens that post, or opens the share link on Reddit if Reddit doesn't say.

Comments that Reddit collapses, such as those with a comment score below
threshold, start collapsed with Reddit's reason beside the author, as on old
reddit; `[+]` opens one. As on Reddit, a comment you open through its
permalink stays open, though its folded replies don't, and saved comments
always show open. Turn off **Collapse comments that Reddit collapses** in your
[preferences](preferences.md) to open them all.

**load more comments** adds the next batch of comments and their replies in
place. With **Never Ending Reddit** enabled, the next batch loads automatically
as you reach the bottom of the discussion. Nested reply groups still open when
you select them. If a load fails, select **load more comments** to retry.
With a Reddit cookie, these batches load from old.reddit.com, because
www.reddit.com blocks that request for cookie sessions. If Reddit returns none
of a group's comments, for example because they were removed, the group
disappears, as it does on Reddit.
**continue this thread** opens deeper replies in a separate thread view.
Reddit doesn't serve that view for comments posted since October 21, 2026, so
for those it shows an error page with a link to the thread on Reddit.

On desktop, the keyboard works as it does with RES:

| Key | Action |
| --- | --- |
| `j` / `k` | Select the next or previous post or comment. |
| `x` or `Enter` | Expand or collapse the selection. |
| `c` | Open the selected post's comments. |

Adult and spoiler previews start hidden. The dashboard can allow adult
thumbnails while keeping the rest of your preferences. See
[preferences](preferences.md).

## Search and paging

Use **search** to find communities or posts. A post search can be sorted by
relevance, new, hot, top, or comments, narrowed to a time range, and set to
include NSFW results. On desktop, the sidebar's search box shows these
options when you click into it, and on a community's pages it starts limited
to that subreddit.

Results list matching subreddits above the posts, each with a join button and
a link to search within it. The **sorted by** and **links from** menus above
the posts change the sort or time range of the current search.

To open a Reddit page in reddont, paste its link into any search box. This
works for posts, comments, communities, share links, and `redd.it` links, with
or without `https://`. Other links are searched for as text.

Feeds normally offer pagination;
the dashboard's **Never Ending Reddit** preference loads more posts and
comments while you scroll instead.

On home, **all**, and **popular**, feeds fetch ahead to fill gaps left by
filtered posts. An empty filtered page offers **next** when more results are available.
Saved pages from these feeds expire when a displayed post leaves the selected
range. Community feeds retain older posts when returning with the back button.
Post search and the JSON/RSS API keep their separate time-range controls.

## Post, vote, and reply

In **Dashboard → Preferences**, save your own Reddit session cookie or bearer
token, uncheck **Read-only**, and choose **Save Preferences**.

- Choose **Create post** in the header (the plus button on a phone). On a
  community page the form fills in that community. Choose **Text** or **Link**.
- Use the arrows on a post or comment to vote. The arrow you chose and the
  score beside it turn orangered. Select the same arrow again to remove your
  vote.
- To comment on the post itself, write in the box at the top of its comments
  and select **Comment**. Your comment appears first, and the box empties for
  another. Locked and archived posts don't show the box.
- Choose **reply** on a comment to open a reply box under it, write your
  response, and select **Reply**. Your reply appears under the comment.
- Your own posts and comments show **edit** and **delete**; on a phone they
  are in the post's or comment's **⋯** menu. **edit** opens your text in a box
  in its place: change it and select **Save**, or **Cancel** to keep it. Only
  text posts can be edited, and archived posts and comments can't. **delete**
  asks you to confirm, then deletes the post or comment on Reddit. Deleting
  can't be undone.

Posts, votes, comments, and replies appear under the Reddit account you
supplied, and **edit** and **delete** appear only on that account's posts and
comments.
Check **Read-only** again to turn off these actions.

### Your karma, posts, and comments

While you can write, the header shows that Reddit account's karma after your
name, as old reddit's does: `reader (30·2,688)`, post karma then comment
karma. Select the post karma to list the account's posts, newest first, or
the comment karma to list its comments, each under the post it's on, with
**edit** and **delete**. The **comments** and **submitted** tabs switch between
the two. On a phone, the header's **⋯** menu has **Your posts** and **Your
comments**, each with its karma. Reddit is asked again for the karma every ten
minutes or so; if it doesn't answer, the header leaves the karma out.
