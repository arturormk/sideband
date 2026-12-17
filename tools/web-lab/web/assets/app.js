// Spike 4 harness page. The driver (browser-test.mjs) calls window.lab.* with page.evaluate.
'use strict';

const pwn = (id) => `console.log('PWNED:${id}:'+origin),fetch('/canary/${id}')`;

// What sanitised output may never contain (checked on the live DOM, after parsing).
const BAD_TAGS = new Set(['script', 'iframe', 'frame', 'frameset', 'object', 'embed', 'form',
  'input', 'button', 'textarea', 'select', 'base', 'meta', 'link', 'style', 'svg', 'math',
  'template', 'noscript', 'title', 'xmp', 'plaintext', 'portal', 'applet', 'marquee', 'body',
  'html', 'head', 'source', 'track', 'area', 'map', 'dialog']);
const BAD_ATTRS = new Set(['style', 'id', 'name', 'srcdoc', 'formaction', 'action', 'target',
  'srcset', 'poster', 'xlink:href', 'background', 'ping', 'data', 'autofocus', 'http-equiv']);
const URL_ATTRS = ['href', 'src', 'cite', 'longdesc'];

function audit(box) {
  const v = [];
  for (const el of box.querySelectorAll('*')) {
    const tag = el.localName;
    if (BAD_TAGS.has(tag)) v.push(`tag <${tag}>`);
    for (const a of el.attributes) {
      const n = a.name.toLowerCase();
      if (n.startsWith('on')) v.push(`<${tag} ${n}>`);
      if (BAD_ATTRS.has(n)) v.push(`<${tag} ${n}>`);
      if (URL_ATTRS.includes(n)) {
        const val = a.value.trim();
        const local = /^\/(files|vault)\//.test(val) && !val.startsWith('//');
        const ok = n === 'href'
          ? local || val.startsWith('#') || /^(https?:|mailto:)/i.test(val)
          : local && val.startsWith('/files/');
        if (!ok) v.push(`<${tag} ${n}="${val.slice(0, 60)}">`);
        if (val.includes('.vaultdb')) v.push(`<${tag} ${n}> reaches .vaultdb`);
      }
    }
    if (tag === 'a' && /^https?:/i.test(el.getAttribute('href') || '')
        && !/noopener/.test(el.getAttribute('rel') || '')) v.push('external link without noopener');
  }
  return v;
}

window.lab = {
  ready: true,
  async run(mode, cases) {
    const out = document.getElementById('out');
    out.textContent = '';
    const results = [];
    for (const c of cases) {
      const md = c.md.replaceAll('PWN', pwn(c.id));
      const r = await fetch('/lab/render?mode=' + mode, { method: 'POST', body: md });
      const html = await r.text();
      const box = document.createElement('div');
      box.className = 'case';
      box.dataset.id = c.id;
      box.innerHTML = html;
      out.append(box);
      results.push({ id: c.id, html, violations: audit(box) });
    }
    return results;
  },
  // Click links whose scheme would run code (javascript: and the like); never navigate away.
  clickDangerous(ids) {
    let n = 0;
    for (const id of ids) {
      const box = document.querySelector(`.case[data-id="${id}"]`);
      if (!box) continue;
      for (const a of box.querySelectorAll('a')) {
        const href = a.href || a.getAttribute('href') || (a.getAttributeNS('http://www.w3.org/1999/xlink', 'href') || '');
        if (!href || /^(https?:|mailto:|#)/i.test(href) && !/^javascript/i.test(href)) continue;
        if (/^data:/i.test(href)) continue;
        a.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, view: window }));
        n++;
      }
    }
    return n;
  },
  // Embed one attachment URL in a given way (for the attachment matrix).
  embed(how, url) {
    const out = document.getElementById('out');
    let el;
    if (how === 'img') { el = document.createElement('img'); el.src = url; }
    else if (how === 'iframe') { el = document.createElement('iframe'); el.src = url; }
    else if (how === 'object') { el = document.createElement('object'); el.data = url; }
    else if (how === 'embed') { el = document.createElement('embed'); el.src = url; }
    else if (how === 'script') { el = document.createElement('script'); el.src = url; }
    else if (how === 'module') { el = document.createElement('script'); el.type = 'module'; el.src = url; }
    else if (how === 'style') { el = document.createElement('link'); el.rel = 'stylesheet'; el.href = url; }
    const box = document.createElement('div');
    box.className = 'case';
    box.dataset.id = how + ' ' + url.split('/').pop();
    box.append(el);
    out.append(box);
  },
};
document.addEventListener('DOMContentLoaded', () => {
  document.getElementById('status').textContent = 'ready';
});
