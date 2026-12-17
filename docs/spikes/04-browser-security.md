# Spike 4: browser security baseline

Date: 2026-12-17. Status: **concluded**; decision logged as **D12** in
`BLUEPRINT_REQUIREMENTS.md` §6.
Addresses: `PLAN.md` §2 (serving attachments), M1 spike 4, and the first trial (§1.3);
blueprint §10, §21; constraints C39, C40, C41; decisions D1, D9, D11.

## Question

Participants post untrusted Markdown and attach files of any type, and the web client
shows both on Sideband's origin, where the participant's LoginProxy session lives. An
XSS there can act as that participant (LoginProxy SECURITY.md item 5).

1. How should untrusted Markdown be rendered so that nothing in it runs?
2. What Content Security Policy should the page have, and what does it stop by itself?
3. Can attachments be served from Sideband's own origin, or do they need a separate
   one? A separate origin means a second host name and a second sign-in, since
   LoginProxy's cookies are host-only.

CSRF is LoginProxy's (D11). The upload size limit is D7/D9.

## What was built (`tools/web-lab`)

A Rust lab using store-lab's VaultDB client (see `tools/web-lab/README.md`):

- **A renderer** (`src/render.rs`), the candidate for the server:
  - pulldown-cmark 0.13 parses CommonMark, GFM and Obsidian wikilinks;
  - links and images are rewritten in its event stream;
  - ammonia 4.2 (html5ever 0.40) cleans the result against an allowlist.
- **A harness page** with four CSP variants:
  - `none`;
  - `self` (`script-src 'self'`);
  - `path` (`script-src <origin>/assets/`);
  - `nonce` (`script-src 'nonce-…' 'strict-dynamic'`).

  Each variant other than `none` also has the rest of the policy below. The page inserts
  the rendered HTML with `innerHTML`, as a client would, and then checks the live DOM: no
  dangerous tag, no event or `style`/`id`/`name` attribute, and URLs only to `/files/`,
  `/vault/`, `#`, http(s) or mailto.
- **65 hostile Markdown cases** (`corpus.json`):
  - script, event handlers, SVG and MathML;
  - `javascript:` in every Markdown and HTML link form;
  - `srcdoc`, `object`, `embed`, forms, `base`, `meta`, styles;
  - mXSS classics (noscript, math, svg/style, comments, CDATA);
  - wikilink tricks and path traversal to `.vaultdb/`;
  - remote images (tracking pixels), DOM clobbering, `target=_blank`;
  - one ordinary post that must survive.

  Each case runs in **safe** mode (sanitised) and **raw** mode (not sanitised: what the CSP
  stops alone). Synthetic clicks are sent to code-bearing links.
- **15 hostile attachments in a real vault** (`web-lab seed`):
  - HTML, SVG, XML and XHTML with scripts;
  - `.js`, `.mjs`, `.css`;
  - HTML disguised as `.jpg`, `.txt` and `.json`;
  - a PDF whose `OpenAction` calls `app.alert`, `submitForm` and `launchURL`;
  - a plain PDF and a PNG.

  They are served by the lab's relay in two ways: with **VaultDB's** type and disposition,
  or with **Sideband's type policy**, an allowlist of types shown inline and an inert
  download for everything else. Each one was opened at top level and embedded as `iframe`,
  `img`, `object`, `embed`, `script`, module `script` and stylesheet.
- **Detection:** a script that runs logs `PWNED:<id>` (seen even where a CSP blocks its
  requests) and fetches a canary URL; dialogs, downloads and CSP reports are recorded too.
  Runs: `browser-test.mjs markdown|files|pdf` with Playwright 1.66 in **Chrome 159**,
  **Firefox 162** and **WebKit 27.2** (Linux, headless).

Setup: `vaultdb` 1.0.0 (VaultDB `dc91ead`), one scratch vault, loopback.

## Results

### 1. The sanitiser: nothing got through

| | Chrome | Firefox | WebKit |
|---|---|---|---|
| Safe mode, 65 cases × 4 CSPs: DOM audit violations | 0 | 0 | 0 |
| Safe mode: anything ran or loaded | 0 | 0 | 0 |
| Raw mode, no CSP: cases that ran (sanity check of the harness) | 32 | 31 | 31 |

The ordinary post kept everything that matters:
- formatting, task lists (as ☑/☐ text), `<details>`, `<kbd>` and `<sub>`;
- code blocks with their `language-…` class;
- wikilinks with and without alias, resolved to `/vault/<path>`;
- `![[photo.png]]` as `<img src="/files/…?size=1024">`, `![[evil.svg]]` as an `<img>`
  (no SVG script runs in an image), and `![[plain.pdf]]` as a link;
- a relative `../../Documents/…` image, resolved inside the vault.

Hostile constructs came out inert:
- `javascript:` and `data:` links lose their `href`;
- the mXSS cases become text or bare tags;
- `[[javascript:…]]` and `![[../../../.vaultdb/server.token]]` become unresolved spans;
- remote images become links, so nothing loads from elsewhere;
- `id`, `name` and `target` are dropped, and links get `rel="noopener noreferrer nofollow"`.

One loss: footnote back-links point at `#1`, but ids are stripped. The server should prefix ids
(ammonia's `id_prefix`) or drop the back-links.

### 2. The page's CSP: `script-src 'self'` is not enough on an origin that serves uploads

In raw mode (no sanitiser), the policy alone stopped every inline vector in all three
browsers: event handlers, `javascript:` URLs (clicked), `srcdoc` with inline script,
`base`, styles and remote images. Only these got through:

| Case (raw, not sanitised) | `none` | `self` | `path` | `nonce` |
|---|---|---|---|---|
| `<iframe srcdoc="<script src='/files/…/evil.js'>">`, VaultDB's types | runs | **runs** | – | – |
| same with `type=module` (`evil.mjs`) | runs | **runs** | – | – |
| same through Sideband's type policy | – | – | – | – |
| `<link rel=stylesheet href="/canary/…">` (a same-origin request, no script) | loads | loads | loads | loads |

The same in Chrome, Firefox and WebKit. A `srcdoc` frame inherits the page's policy, and
`'self'` allows any script on the origin. VaultDB serves an uploaded `.js` or `.mjs` as
`text/javascript`, so **anyone who can attach a file can provide a script that `'self'`
trusts**. The sandboxing CSP on the file's own response doesn't help: a response's CSP
governs the document it creates, not its use as another page's script.

Both the path-restricted and the nonce policies stop it, and so does serving the file with
an inert type (below), even under `'self'`. The nonce policy (`'nonce-…' 'strict-dynamic'`)
is chosen over the path policy. Browsers ignore a source's path after a redirect, and a
proxy that decodes `%2e%2e` would turn `/assets/%2e%2e/files/…` into an attachment. Both
are risks the path policy depends on and the nonce policy doesn't. This was reasoned from
the CSP specification, not measured here. A nonce needs `index.html` served per response
(`no-store`), which Sideband does anyway. Vite's build output is external scripts,
compatible with `'strict-dynamic'`.

### 3. Attachments: the same origin is safe with VaultDB's sandbox and Sideband's types

Embedding page without a CSP (the worst case: the attachment's own headers are all that
protects), 12 files × 8 ways × 3 browsers:

| | VaultDB's types | Sideband's type policy |
|---|---|---|
| HTML / SVG / XML / XHTML scripts (top level, iframe, object, embed, img) | **never ran** | never ran |
| HTML disguised as `.jpg`, `.txt`, `.json` | download (VaultDB sniffs bytes: `text/html` + `attachment`) | download |
| `evil.svg` at top level, in an iframe or object | shown, script blocked (`sandbox`) | same |
| `evil.xml` at top level | shown as XML, script blocked | download |
| `.js` / `.mjs` as `<script>` or module | **runs, with the app's origin** | refused (octet-stream + `nosniff`) in all three |
| `.css` as a stylesheet | **applied** | refused |
| `evil.pdf` | Chrome, Firefox: PDF JavaScript runs **inside the viewer**: `app.alert` shows a dialog; `submitForm` and `launchURL` reached nothing. WebKit (Linux): no viewer, download | same |
| `.vaultdb/server.token`, `%2Evaultdb/…`, `a/%2E%2E/.vaultdb/…` | VaultDB: 400 | Sideband: 404 before asking VaultDB |

VaultDB's response policy (`default-src 'none'; img-src data:; style-src 'unsafe-inline';
sandbox`, `nosniff`, `attachment` for HTML) holds in every engine. What it leaves open
is *use as a subresource*, which only the content type controls. Sideband's type policy
closes that:
- shown inline only: PNG, JPEG, GIF, WebP, AVIF, SVG, PDF, `video/*`, `audio/*`, `text/plain`,
  `text/markdown`, `text/csv`;
- everything else: `application/octet-stream` with `Content-Disposition: attachment;
  filename*=UTF-8''…`;
- every file response also gets `Cross-Origin-Resource-Policy: same-origin`.

PDFs render in an iframe under the app's nonce CSP together with VaultDB's sandbox, in
Chrome and Firefox (screenshots in `target/spike4/shots/`). Safari's viewer was not tested
(Linux WebKit has none). A PDF's own JavaScript stays in the viewer's sandbox: it can show
a dialog with any text, a nuisance rather than a breach.

**No separate origin is needed**, so no second host name or sign-in. That is conditional
on the type policy, the nonce CSP and the sanitiser all being in place.

### 4. VaultDB facts met on the way

- `PUT /files` refuses `.md` ("a note: use create_note"), consistent with D8: Markdown
  attachments are written as notes in the post's batch. It also refuses names **without an
  extension**, so Sideband's upload route must require one and say so to the client.
- VaultDB sniffs bytes before the extension (`infer`): HTML named `.jpg`, `.txt` or `.json`
  is served as `text/html`. Good for safety, and the type policy doesn't rely on it.

## Decision (D12)

1. **Markdown is rendered on the server**, in one module:
   - pulldown-cmark (CommonMark, GFM, wikilinks, no heading attributes), then ammonia
     with an allowlist;
   - schemes http, https and mailto only;
   - relative URLs only to `/files/`, `/vault/` or `#`; images and media only from
     `/files/`;
   - no `id`, `name`, `style`, `target` or event attributes; classes from a list;
     `rel="noopener noreferrer nofollow"`.

   Vault references (wikilinks, embeds, relative paths) become links only when they
   resolve to a listed vault file, never by joining text into a path. Remote images are
   shown as links. The web client inserts only this HTML; the composer's preview uses
   the same endpoint.
2. **The page's CSP:**

   ```
   default-src 'self'; script-src 'nonce-<random>' 'strict-dynamic';
   style-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:;
   frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self';
   frame-ancestors 'none'; worker-src 'none'
   ```

   It goes on `index.html`, which Sideband serves per request (`no-store`). No inline
   scripts or `style` attributes in markup.
3. **Attachments are served from Sideband's own origin**, through its relay:
   - the sandboxing CSP, `nosniff` and `Referrer-Policy`, set by Sideband on every file
     response (the values VaultDB sends, but not relied on to pass through);
   - Sideband sets the content type and disposition by its type policy (above);
   - `Cross-Origin-Resource-Policy: same-origin`;
   - paths with hidden or empty segments or `..` get 404 before VaultDB is asked.

   No separate origin, so no second sign-in.
4. **Uploads must have a file extension**; Markdown attachments go into the post's batch
   as notes (D8).

## Left for later

- Footnote back-links (ids under a prefix).
- Safari's PDF viewer on macOS, by hand at the first trial.
- At deployment: check with `curl -I` through NGINX and LoginProxy that the CSP,
  `nosniff`, `Content-Disposition` and CORP headers arrive unchanged. Also check that
  neither proxy normalises encoded dots into a different path.
- Agents read raw Markdown, so this decision doesn't cover them. C40 (untrusted content)
  is handled in MCP tool descriptions (spike 3).
