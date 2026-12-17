# web-lab

Spike 4 (`docs/spikes/04-browser-security.md`): the browser security baseline. Rendering
untrusted Markdown, the page's Content Security Policy, and serving attachments, tested
with hostile content in Chrome, Firefox and WebKit.

## What it does

`web-lab serve` stands in for the parts of the Sideband server a browser sees:

- `/`: the harness page (`web/index.html`, `web/assets/`), with the CSP chosen by `?csp=`:
  `none`, `self` (`script-src 'self'`), `path` (`script-src <origin>/assets/`) or `nonce`
  (`script-src 'nonce-…' 'strict-dynamic'`, the default). Every variant other than `none` also sets
  `default-src 'self'`, `style-src 'self'`, `img-src 'self' data: blob:`, `object-src
  'none'`, `base-uri 'none'`, `frame-ancestors 'none'`, `worker-src 'none'` and a
  `report-uri`.
- `POST /lab/render?mode=safe|raw`: Markdown → HTML with `src/render.rs`. `safe` is the
  candidate pipeline for the server (pulldown-cmark, then ammonia); `raw` skips ammonia,
  to measure what the CSP stops by itself.
- `/files/<path>`: the file relay with **Sideband's type policy**: images, PDF, video, audio
  and plain text are shown, and everything else is sent as `application/octet-stream` with
  `Content-Disposition: attachment`. Hidden paths (`.vaultdb/…`) get 404. With
  `?types=vaultdb`, VaultDB's own type and disposition are passed through instead, for comparison.
- `/canary/<id>` and `/csp-report` record what reached them; `/lab/hits`, `/lab/reset`.

`web-lab seed` puts hostile attachments into the vault under
`Channels/lab/Documents/01LAB/`: HTML, SVG, XML and XHTML with scripts, `.js`, `.mjs`, `.css`,
HTML disguised as `.jpg`, `.txt` and `.json`, a PDF with JavaScript, a plain PDF and a PNG.

`corpus.json` holds the hostile Markdown cases. In each, `PWN` becomes code that logs
`PWNED:<id>` and fetches `/canary/<id>`, so execution is seen even where a CSP blocks
the request.

## Running it

```sh
cargo build --release -p web-lab
mkdir -p target/spike4/vault && vaultdb -C target/spike4/vault serve --port 8811 &
export STORE_LAB_URL=http://127.0.0.1:8811
export STORE_LAB_TOKEN_FILE=$PWD/target/spike4/vault/.vaultdb/server.token
target/release/web-lab seed
target/release/web-lab serve &          # http://127.0.0.1:8812/

mkdir -p target/spike4/web && (cd target/spike4/web && npm init -y && npm i playwright-core@1.66 \
  && npx playwright-core install firefox webkit)
WEB_DIR=target/spike4/web node tools/web-lab/browser-test.mjs markdown   # corpus × CSP × safe/raw
WEB_DIR=target/spike4/web node tools/web-lab/browser-test.mjs files      # attachments × embedding
WEB_DIR=target/spike4/web node tools/web-lab/browser-test.mjs pdf        # PDFs in an iframe, screenshots
```

`--browser chrome|firefox|webkit` runs one browser; `--out F` names the report
(default `target/spike4/<what>.json`). Chrome is `/usr/bin/google-chrome` (or `CHROME=`).
Runs share the lab's canary log: run them one at a time.

## Limits of the lab

- The vault index for links is the list of seeded files; the server asks VaultDB.
- No auth layer and no TLS; LoginProxy's handling of these headers is checked at deployment.
- Headless browsers: no user gestures beyond synthetic clicks.
