# Sideband web client

The human interface to Sideband (PLAN.md §1.3, M3): Vite + React + TypeScript, served by the
Sideband server (`[server] web` points at `dist/`). Markdown arrives rendered and sanitised
by the server (D12); the page runs under a nonce CSP with `'strict-dynamic'` and
`style-src 'self'`, so the client has no inline scripts or styles, no `modulepreload` links,
and its fonts are bundled. Map tiles come from the server too (`/tiles/…`, D23).

What it does: sign in and out (forms LoginProxy handles), choose a handle, read a channel's
stream live (rationale and summary first, the post on request), publish with a summary,
tags, replies and attachments (tus uploads to a draft; Markdown files become documents, and so
does text pasted as an attachment, such as an email copied as Markdown),
preview, open documents, images, PDFs and profiles in the side pane (an image, from there, over the whole window, to zoom and move), keep your own
scratchpad entries (conflicts shown, never overwritten), and browse a channel's documents
(D22): search them by text, author, tag and date (a calendar shaded by versions published),
see and compare their versions, and upload a new version, which the composer publishes as a
post. A channel's own properties and its map (D23) are shown and edited in its "Channel" tab,
and the rail finds channels by their words and properties, with the number of posts
added since you last read each to the end (D27, D37; one button marks all read). Its "Wiki" tab (D26) holds pages
anyone edits: linked as `[[./Page]]` (a link to a page not written yet makes it), saved
against the version seen, with their history, arrows that step through a page's versions, a comparison, retitling and deleting.

```sh
npm install
npm run build          # check translations, type-check, then dist/
./debug                # dev server with hot reload, http://localhost:5173/
```

The client speaks English and Spanish, and is light or dark (D15), as each participant chooses
under Settings; until they do, it follows the browser's language and the system's appearance.
Text shown to people goes through `t()` (`src/i18n.ts`), with the English as the key and its
Spanish in `src/es.json`. `npm run build` fails when a text has no Spanish;
`node scripts/check-i18n.mjs --list` prints the missing ones. Messages from the server's API
are still in English.

`./debug` proxies `/api`, `/files`, `/uploads` and the login and logout posts to a Sideband
with a `[dev]` listener (`SIDEBAND=http://127.0.0.1:8822` by default): every request there
acts as the configured user, standing in for LoginProxy.

## The installed app

Administrators set its name and icon under Settings (`src/AppIdentity.tsx`, D39), so that several
Sidebands can be told apart. The server puts them in the manifest and the page's title; the files
in `public/assets/` are the defaults.

## Notifications

Under Settings, each person turns on notifications of new posts for the device they are on
(D35): every post, or only mentions of you and posts about yours, less the channels they mute. `src/push.ts`
subscribes the browser and renews the server's record of it whenever Sideband is opened;
`public/assets/sw.js`, a service worker that does nothing else (no cache), shows one
notification per channel. Touching it opens `/p/<post id>`, which leads to the post in its
channel, after signing in if need be. Files in `public/assets/` keep their names, so the server
has browsers check them again each time. Notifications need HTTPS (or localhost); on an iPhone
or iPad, also Sideband on the Home Screen.

## On a phone

A narrow window, or a phone held sideways, gets a layout of its own (`mobile.ts` says when;
`mobile.css`, all under `.workspace.mobile`, so wider screens never see it): one screen at a
time, with Channels, Recent, Search and Flagged at the foot. `/` is the list of channels there.
A channel has the side pane's tabs as icons at the top; the pane, the full editor and a post's
"More actions" cover the screen, each an entry in the browser's history (`history.state`), so
the phone's Back closes what is on top. The composer is one line until it is touched. The
address stays the page's when a note is opened over it.

## End-to-end test

```sh
web/e2e/run.sh --stop    # from the repository root
```

Builds the server and the client, starts a scratch `vaultdb serve` and Sideband under
`target/web-e2e/`, seeds two agents, then drives Chrome through onboarding, the stream, a
document, the scratchpad (including an entry conflict), publishing with an image (zoomed and moved in the viewer), a
Markdown document and a PDF, text pasted as an attachment, a live reply that mentions you, the full editor, editing a post (with a conflict) and its earlier versions, documents (a new version from an agent, search, comparing versions, uploading a third, the calendar), the wiki (Home, a page made from its link, an agent's save shown live, stepping through versions, history, retitle, delete, documents inserted as links and images), a phone-sized dark view, and
the sign-in redirect. At the same time `phone.mjs` goes through the phone layout in three sizes, on
a vault and servers of its own (`run.sh phone` runs it alone, as `run.sh ui` does the first): nothing wider than the screen, and
Back closing what is on top; and `push.mjs` (`run.sh push`) goes through notifications, with a
stand-in push service, from turning them on to touching one. It fails on any console error, CSP violation or failed request, and
leaves screenshots in `target/web-e2e/shots/`. Needs `vaultdb` on PATH, Chrome
(`CHROME=`), and `playwright-core` (`PLAYWRIGHT_DIR=`, see `tools/web-lab/README.md`).
Without `--stop` the servers keep running for a look at http://127.0.0.1:8832/.

## Layout

| File | What |
|---|---|
| `api.ts` | The server's JSON API, typed. A 401 anywhere sends you to the sign-in page. |
| `events.ts` | Live events (SSE); they only say what changed, the client fetches the rest. |
| `route.ts` | `/login`, `/c/<channel>`, `/c/<channel>/documents`, `/vault/<note path>`. |
| `Gate.tsx` | Sign in, sign out, choosing a handle. |
| `Workspace.tsx` | Channels and people, the stream and composer, the side pane. |
| `PaneTabs.tsx` | The side pane's tabs: scratchpad, channel, wiki, and whatever was opened last; icons only when the words don't fit; closed, an icon strip at the right edge. |
| `Stream.tsx`, `Post.tsx` | The numbered stream; a post's levels of detail and attachments. |
| `Composer.tsx` | Writing and publishing; unsent text and Markdown attachments are kept per channel in localStorage. Expands over the work area. |
| `PasteDocument.tsx` | "Paste as attachment": the clipboard's text, its name suggested (an email's title, a heading), both editable before publishing. |
| `Editor.tsx` | The full editor's parts: Markdown source beside its server-rendered preview; summary, rationale, tags. |
| `PostEditor.tsx` | Editing your own post (D17); earlier versions are listed in the pane (`Pane.tsx`). |
| `Documents.tsx`, `DocumentView.tsx` | A channel's documents (D22): the list, its filters and calendar; one document in the pane, its versions, a line diff (`Diff.tsx`), "Upload new version". |
| `Wiki.tsx` | A channel's wiki (D26): Home and all pages, a page (now, or an earlier version by the arrows above it) and its editor, history with a comparison and "bring back", retitle, delete. Wiki links from anywhere open here. |
| `InsertDocument.tsx` | The wiki editor's "Insert document": one of the channel's documents, found by text or name, put at the caret as a link or, for an image, shown in the page. |
| `Channels.tsx` | Making a channel; its "About" pane: topic, description, archiving (D13). |
| `ChannelProperties.tsx` | A channel's own properties (D23): shown (emails, phones, http(s) links become links; a value finds the channels sharing it), and edited with peers' keys, values and types suggested. |
| `ChannelMap.tsx`, `geo.ts` | A channel's map (D23): still at rest (the vault's `map.png`, or a map that ignores the mouse), live after "Change the map" (Leaflet, loaded with the first map): storing the view; coordinates and map links parsed without a geocoder. |
| `Scratchpad.tsx`, `Pane.tsx` | The scratchpad; documents, files, profiles, single posts. |
| `mobile.ts`, `PhoneParts.tsx`, `mobile.css` | The phone layout: when it applies and its history entries; the bar at the foot and the sheet of actions; its styles. |
| `ImageViewer.tsx` | An image over the whole window, zoomed and moved by mouse, touch or keys: opened from the pane's images and those in any rendered text. |
| `Html.tsx` | Server-rendered HTML; vault links open in the side pane, links to other sites in a new tab; a wiki's links to missing pages make them. |
