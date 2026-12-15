// Spike 1 part 2: drive tools/file-lab/web/index.html in headless Chrome (playwright-core).
//
//   WEB_DIR=target/spike1/web node tools/file-lab/browser-test.mjs media <vault-folder>
//   WEB_DIR=target/spike1/web node tools/file-lab/browser-test.mjs upload <file> \
//       [--chunk-mb 32] [--kill-at 0.35 --kill-cmd "<restarts file-lab>"] [--close-at 0.7]
//
// WEB_DIR holds node_modules with playwright-core. LAB_URL defaults to http://127.0.0.1:8802.
import { createRequire } from "node:module";
import { execSync } from "node:child_process";
import path from "node:path";

const require = createRequire(path.resolve(process.env.WEB_DIR || ".", "package.json"));
const { chromium } = require("playwright-core");
const base = process.env.LAB_URL || "http://127.0.0.1:8802";
const [cmd, target, ...rest] = process.argv.slice(2);
const opt = (name, dflt) => {
  const k = rest.indexOf(`--${name}`);
  return k < 0 ? dflt : rest[k + 1];
};
const log = (x) => console.log(JSON.stringify(x));

const browser = await chromium.launch({
  executablePath: process.env.CHROME || "/usr/bin/google-chrome",
  headless: true,
  args: ["--autoplay-policy=no-user-gesture-required"],
});
const ctx = await browser.newContext();
const open = async () => {
  const p = await ctx.newPage();
  p.on("pageerror", (e) => log({ pageerror: String(e) }));
  await p.goto(`${base}/web/index.html`);
  return p;
};

try {
  if (cmd === "media") {
    const p = await open();
    const enc = (f) => `/files/${target.split("/").map(encodeURIComponent).join("/")}/${f}`;
    for (const f of ["video.mp4", "video-tail.mp4", "video.webm"]) {
      log({ video: f, ...(await p.evaluate(([s]) => lab.seek(s, [0.5, 0.9, 0.1]), [enc(f)])) });
    }
    // Caching: an image by revision is fetched once; without it, revalidated (304).
    const head = await p.request.head(`${base}${enc("photo.jpg")}`);
    const rev = head.headers()["x-vaultdb-revision"];
    for (const [name, src] of [
      ["by-rev", `${enc("photo.jpg")}?size=256&rev=${encodeURIComponent(rev)}`],
      ["no-rev", `${enc("alpha.png")}?size=256`],
    ]) {
      const seen = [];
      const watch = (r) => r.url().includes(src.split("?")[0]) && seen.push(r.status());
      for (let k = 0; k < 3; k++) {
        const q = await open();
        q.on("response", watch);
        const dims = await q.evaluate(([s]) => lab.image(s), [src]);
        if (k === 0) log({ image: name, ...dims });
        await q.close();
      }
      log({ image: name, loads: 3, page_saw: seen });
    }
  } else if (cmd === "upload") {
    const chunk = Number(opt("chunk-mb", 32)) << 20;
    const killAt = Number(opt("kill-at", 2));
    const killCmd = opt("kill-cmd", "");
    const closeAt = Number(opt("close-at", 2));
    const draft = opt("draft", "");
    let p = await open();
    await p.setInputFiles("#f", target);
    const d = draft || (await p.evaluate(() => lab.newDraft()));
    const t0 = Date.now();
    await p.evaluate(([c, dr]) => lab.upload({ channel: "lab", draft: dr, chunkSize: c }), [chunk, d]);
    let killed = false, closed = false, last = -1;
    for (;;) {
      const s = await p.evaluate(() => ({ state: lab.state, sent: lab.sent, total: lab.total,
        url: lab.url, error: lab.error, events: lab.events }));
      const frac = s.total ? s.sent / s.total : 0;
      const sec = (Date.now() - t0) / 1000;
      if (Math.floor(frac * 10) !== last) {
        last = Math.floor(frac * 10);
        log({ s: sec, pct: +(100 * frac).toFixed(1), url: s.url });
      }
      if (s.state === "done" || s.state === "error") {
        log({ s: sec, state: s.state, error: s.error, url: s.url, events: s.events });
        break;
      }
      if (!killed && frac >= killAt) {
        killed = true;
        log({ s: sec, pct: +(100 * frac).toFixed(1), action: "restart Sideband (file-lab)" });
        execSync(killCmd, { stdio: "inherit", shell: "/bin/bash" });
        log({ s: (Date.now() - t0) / 1000, action: "file-lab back" });
      }
      if (!closed && frac >= closeAt) {
        closed = true;
        log({ s: sec, pct: +(100 * frac).toFixed(1), action: "close the tab", events: s.events });
        await p.close();
        p = await open();
        await p.setInputFiles("#f", target);
        await p.evaluate(([c, dr]) => lab.upload({ channel: "lab", draft: dr, chunkSize: c, resume: true }),
          [chunk, d]);
        log({ s: (Date.now() - t0) / 1000, action: "new tab resumed" });
      }
      await new Promise((ok) => setTimeout(ok, 100));
    }
  }
} finally {
  await browser.close();
}
