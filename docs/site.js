/* Splitwire site: platform-aware downloads, reveals, tabs, and small motion details. */
(() => {
'use strict';
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
const fine = matchMedia('(pointer: fine)').matches;
const isMac = /mac/i.test((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '');
const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);

/* ---------- platforms ---------- */
const REL = 'https://github.com/arpanz/Splitwire/releases/latest/download/';
const PLAT = {
  macos:   { name: 'macOS',   file: 'Splitwire-macos.zip',       size: 2194292,  label: 'Download for macOS',
    extra: '<p>Skip the "can\'t be opened" step next time: install from Terminal instead.</p><div class="cmd"><code class="mono">curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash</code><button class="copy" type="button" data-copy="curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash" aria-label="Copy command"><span>Copy</span></button></div>',
    next: ['Unzip and move <b>Splitwire.app</b> to Applications, then open it.',
           "If macOS says it can't be opened: <b>System Settings → Privacy &amp; Security → Open Anyway</b>.",
           'Click the shield in the menu bar. No WARP yet? Click <b>Get Cloudflare WARP</b>, then accept its terms in WARP\'s app.',
           'Turn <b>WARP</b> on and wait for <b>WARP is on</b>. On a network that blocks WARP this can take up to 5 minutes.'] },
  windows: { name: 'Windows', file: 'Splitwire-windows-x64.zip', size: 3102644,  label: 'Download for Windows', note: 'less tested',
    extra: '<p>Windows has connected on a real filtered network (a campus Wi-Fi), but it has had less testing than macOS.</p>',
    next: ['<b>Extract the whole zip</b> and run <b>Splitwire.exe</b>. <b>Start here.png</b> shows every step in pictures.',
           'SmartScreen? Click <b>More info → Run anyway</b>.',
           'Click the shield in the tray. No WARP yet? Click <b>Get Cloudflare WARP</b>, then accept its terms in WARP\'s app.',
           'Turn <b>WARP</b> on and wait for <b>WARP is on</b>. On a network that blocks WARP this can take up to 5 minutes.'] },
  linux:   { name: 'Linux',   file: 'Splitwire-linux-x64.tar.gz', size: 3209050, label: 'Download for Linux', note: 'new',
    extra: '<p>Easier: install from Terminal. It adds Splitwire to your apps and offers Cloudflare WARP.</p><div class="cmd"><code class="mono">curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash</code><button class="copy" type="button" data-copy="curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash" aria-label="Copy command"><span>Copy</span></button></div>',
    next: ['Unpack it and run <b>./install.sh</b> in the <b>Splitwire</b> folder. <b>Start here.png</b> shows every step in pictures.',
           'Splitwire\'s window opens. Later, find <b>Splitwire</b> in your apps.',
           'No WARP yet? Click <b>Get Cloudflare WARP</b> and type your password, then <b>Set up WARP</b> and accept Cloudflare\'s terms.',
           'Turn <b>WARP</b> on and wait for <b>WARP is on</b>. On a network that blocks WARP this can take up to 5 minutes.'] },
  android: { name: 'Android', file: 'Splitwire-android.apk',     size: 13065041, label: 'Download for Android',
    next: ['Open <b>Splitwire-android.apk</b>. If asked, allow your browser to install apps.',
           'Open Splitwire, tap <b>Agree and turn on</b>, then <b>OK</b>.',
           "That's it. No WARP app needed."] },
};
const mb = n => (n / 1048576).toFixed(1) + ' MB';

function detect() {
  const ua = navigator.userAgent || '', p = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '';
  if (/android/i.test(ua)) return 'android';
  if (/iphone|ipad|ipod/i.test(ua) || (/mac/i.test(p) && navigator.maxTouchPoints > 1)) return 'ios';
  if (/win/i.test(p) || /windows/i.test(ua)) return 'windows';
  if (/mac/i.test(p) || /mac os x/i.test(ua)) return 'macos';
  if (/cros/i.test(ua)) return 'chromeos';
  // Android Chrome in "desktop site" mode reports Linux on ARM with touch
  if (/linux (arm|aarch64)/i.test(navigator.platform || '') && navigator.maxTouchPoints > 0) return 'android';
  if (/linux|x11/i.test(p + ua)) return 'linux';
  return 'unknown';
}
const os = new URLSearchParams(location.search).get('os') || detect();
const known = has(PLAT, os) ? os : null;

function setupCTAs() {
  $$('[data-dl]').forEach(a => {
    if (known) {
      a.href = REL + PLAT[known].file; a.dataset.asset = known; a.classList.add('os-' + known);
      const lbl = a.querySelector('.dl-label'); if (lbl) lbl.textContent = PLAT[known].label;
    } else {
      a.href = '#download';
      const lbl = a.querySelector('.dl-label'); if (lbl) lbl.textContent = 'Choose your platform';
    }
  });
  const meta = $('[data-dl-meta]');
  if (meta && known) meta.innerHTML = `${PLAT[known].file} · <span data-size="${known}">${mb(PLAT[known].size)}</span> · <span data-tag>latest</span>${PLAT[known].note ? ' · ' + PLAT[known].note : ''}`;
  const det = $('[data-detected]');
  if (det) {
    det.innerHTML = known ? `Looks like you're on <b>${PLAT[known].name}</b>. Not right? Pick another.`
      : os === 'ios' ? "Splitwire isn't on iPhone or iPad. For a Mac, a Windows or Linux PC, or an Android phone, pick below."
      : 'Pick your platform. The latest release, straight from GitHub.';
  }
}

/* live release info (falls back to the values in the page) */
async function releaseInfo() {
  let data = null;
  try { data = JSON.parse(sessionStorage.getItem('sw-rel') || 'null'); } catch {}
  if (!data) {
    try {
      const r = await fetch('https://api.github.com/repos/arpanz/Splitwire/releases/latest', { headers: { Accept: 'application/vnd.github+json' } });
      if (!r.ok) return;
      const j = await r.json();
      data = { tag: j.tag_name, assets: Object.fromEntries((j.assets || []).map(a => [a.name, a.size])) };
      try { sessionStorage.setItem('sw-rel', JSON.stringify(data)); } catch {}
    } catch { return; }
  }
  if (data.tag) $$('[data-tag]').forEach(e => { e.textContent = data.tag; });
  for (const [k, p] of Object.entries(PLAT)) {
    const s = data.assets && data.assets[p.file];
    if (s) { p.size = s; $$(`[data-size="${k}"]`).forEach(e => { e.textContent = mb(s); }); }
  }
}

/* after-download sheet */
const sheet = $('.sheet');
let sheetTimer = 0, hideTimer = 0, sheetOpener = null;
function showSheet(k) {
  const p = has(PLAT, k) ? PLAT[k] : null; if (!p || !sheet) return;
  clearTimeout(sheetTimer); clearTimeout(hideTimer);
  sheetOpener = document.activeElement;
  $('#sheet-h', sheet).textContent = p.file;
  $('.sheet-steps', sheet).innerHTML = p.next.map(s => `<li>${s}</li>`).join('');
  $('.sheet-extra', sheet).innerHTML = p.extra || '';
  $('.sheet-retry a', sheet).href = REL + p.file;
  const k2 = $('.sheet-k', sheet); k2.textContent = 'Downloading';
  sheet.classList.remove('done'); sheet.hidden = false;
  requestAnimationFrame(() => sheet.classList.add('show'));
  sheetTimer = setTimeout(() => { sheet.classList.add('done'); k2.textContent = 'Download started'; }, 2200);
}
function hideSheet() {
  if (!sheet || sheet.hidden) return;
  clearTimeout(sheetTimer); clearTimeout(hideTimer);
  if (sheet.contains(document.activeElement) && sheetOpener && sheetOpener.focus) sheetOpener.focus();
  sheet.classList.remove('show'); hideTimer = setTimeout(() => { sheet.hidden = true; }, 350);
}
if (sheet) $('.sheet-x', sheet).addEventListener('click', hideSheet);
addEventListener('keydown', e => { if (e.key === 'Escape') hideSheet(); });
document.addEventListener('click', e => {
  const a = e.target.closest('a[data-asset]');
  if (a && a.href.startsWith(REL)) showSheet(a.dataset.asset);
});

/* ---------- tabs with a sprung pill (stiffness 420, damping 38) ---------- */
function tabs(root) {
  const group = root.dataset.tabs, pill = $('.tab-pill', root), btns = $$('button[role="tab"]', root);
  let x = 0, w = 0, vx = 0, vw = 0, tx = 0, twid = 0, raf = 0, first = true, last = 0;
  btns.forEach(b => {
    const id = `tab-${group}-${b.dataset.tab}`, panel = $(`[data-panel="${group}:${b.dataset.tab}"]`);
    b.id = id;
    if (panel) { panel.id = `panel-${group}-${b.dataset.tab}`; b.setAttribute('aria-controls', panel.id); panel.setAttribute('aria-labelledby', id); panel.tabIndex = 0; }
  });
  const step = now => {
    const elapsed = Math.min(0.05, last ? (now - last) / 1000 : 1 / 60); last = now;
    const n = Math.max(1, Math.ceil(elapsed * 240)), dt = elapsed / n;
    for (let i = 0; i < n; i++) {
      const ax = 420 * (tx - x) - 38 * vx, aw = 420 * (twid - w) - 38 * vw;
      vx += ax * dt; x += vx * dt; vw += aw * dt; w += vw * dt;
    }
    pill.style.transform = `translateX(${x}px)`; pill.style.width = w + 'px';
    if (Math.abs(tx - x) + Math.abs(twid - w) + Math.abs(vx) + Math.abs(vw) > 0.1) raf = requestAnimationFrame(step);
    else { x = tx; w = twid; pill.style.transform = `translateX(${x}px)`; pill.style.width = w + 'px'; raf = 0; }
  };
  const place = (b, snap) => {
    tx = b.offsetLeft; twid = b.offsetWidth;
    if (snap || first || reduce) { x = tx; w = twid; vx = vw = 0; first = false; pill.style.transform = `translateX(${x}px)`; pill.style.width = w + 'px'; return; }
    if (!raf) { last = 0; raf = requestAnimationFrame(step); }
  };
  const select = (key, snap) => {
    btns.forEach(b => {
      const on = b.dataset.tab === key; b.setAttribute('aria-selected', String(on)); b.tabIndex = on ? 0 : -1;
      if (on) place(b, snap);
    });
    $$(`[data-panel^="${group}:"]`).forEach(p => { p.hidden = p.dataset.panel !== `${group}:${key}`; });
  };
  btns.forEach((b, i) => {
    b.addEventListener('click', () => select(b.dataset.tab));
    b.addEventListener('keydown', e => {
      let j = -1;
      if (e.key === 'ArrowRight') j = (i + 1) % btns.length;
      else if (e.key === 'ArrowLeft') j = (i - 1 + btns.length) % btns.length;
      else if (e.key === 'Home') j = 0;
      else if (e.key === 'End') j = btns.length - 1;
      if (j >= 0) { btns[j].focus(); select(btns[j].dataset.tab); e.preventDefault(); }
    });
  });
  const replace = () => { const b = btns.find(b => b.getAttribute('aria-selected') === 'true'); if (b) place(b, true); };
  new ResizeObserver(replace).observe(root);
  if (document.fonts) document.fonts.ready.then(replace);
  root.select = select;
  select(known && btns.some(b => b.dataset.tab === known) ? known : btns[0].dataset.tab, true);
}

/* ---------- reveal on scroll ---------- */
function reveal() {
  const els = $$('.rv');
  if (reduce || !('IntersectionObserver' in window)) { els.forEach(e => e.classList.add('in')); return; }
  const io = new IntersectionObserver(es => es.forEach(en => {
    if (en.isIntersecting) { en.target.classList.add('in'); io.unobserve(en.target); }
  }), { rootMargin: '0px 0px -8% 0px', threshold: 0.12 });
  els.forEach(e => io.observe(e));
  // keyboard focus must never land inside content that is still invisible
  document.addEventListener('focusin', e => { const r = e.target.closest && e.target.closest('.rv:not(.in)'); if (r) r.classList.add('in'); });
}

/* ---------- roll links ---------- */
function roll() {
  $$('.roll').forEach(a => {
    const t = a.textContent; a.setAttribute('aria-label', t); a.textContent = '';
    [...t].forEach((ch, n) => { const s = document.createElement('span'); s.className = 'ch'; s.style.setProperty('--n', n); s.textContent = ch; s.setAttribute('aria-hidden', 'true'); a.appendChild(s); });
  });
}

/* ---------- hero status: Connecting… decodes into the endpoint ---------- */
function status() {
  const el = $('[data-decode]'), wrap = $('.status'); if (!el) return;
  const target = 'Connected via 188.114.97.1:854';
  const G = '0123456789abcdef.:/#%';
  if (reduce) { el.textContent = target; wrap.classList.add('ok'); return; }
  setTimeout(() => {
    const t0 = performance.now();
    const frame = now => {
      const t = Math.max(0, now - t0), step = Math.floor(t / 50);
      let html = '', done = true;
      for (let i = 0; i < target.length; i++) {
        const lockAt = 150 + i * 32;
        if (t >= lockAt || target[i] === ' ') {
          const flash = t - lockAt < 60 && target[i] !== ' ';
          html += `<span class="${flash ? 'fl' : 'lk'}">${target[i]}</span>`;
        } else { done = false; html += `<span class="sc">${G[(i * 7 + step * 13) % G.length]}</span>`; }
      }
      el.innerHTML = html;
      if (!done) requestAnimationFrame(frame);
      else { el.textContent = target; wrap.classList.add('ok'); }
    };
    requestAnimationFrame(frame);
  }, 1500);
}

/* ---------- magnetic buttons ---------- */
function magnetic() {
  if (!fine || reduce) return;
  $$('.magnetic').forEach(b => {
    let raf = 0, x = 0, y = 0, tx = 0, ty = 0;
    const loop = () => {
      x += (tx - x) * 0.18; y += (ty - y) * 0.18;
      b.style.setProperty('--mx', x.toFixed(2) + 'px'); b.style.setProperty('--my', y.toFixed(2) + 'px');
      raf = Math.abs(tx - x) + Math.abs(ty - y) > 0.05 ? requestAnimationFrame(loop) : 0;
    };
    b.addEventListener('pointermove', e => {
      const r = b.getBoundingClientRect();
      tx = (e.clientX - r.left - r.width / 2) * 0.22; ty = (e.clientY - r.top - r.height / 2) * 0.32;
      if (!raf) raf = requestAnimationFrame(loop);
    });
    b.addEventListener('pointerleave', () => { tx = 0; ty = 0; if (!raf) raf = requestAnimationFrame(loop); });
  });
}

/* ---------- card spotlight ---------- */
function spotlight() {
  if (!fine) return;
  $$('.card').forEach(c => c.addEventListener('pointermove', e => {
    const r = c.getBoundingClientRect();
    c.style.setProperty('--px', (e.clientX - r.left) + 'px'); c.style.setProperty('--py', (e.clientY - r.top) + 'px');
  }));
}

/* ---------- copy buttons ---------- */
function copy() {
  document.addEventListener('click', async e => {
    const b = e.target.closest('.copy'); if (!b) return;
    const s = b.dataset.copy, span = $('span', b);
    let ok = false;
    try { await navigator.clipboard.writeText(s); ok = true; }
    catch {
      const ta = document.createElement('textarea'); ta.value = s; ta.style.cssText = 'position:fixed;opacity:0'; document.body.appendChild(ta); ta.select();
      try { ok = document.execCommand('copy'); } catch {} ta.remove(); b.focus();
    }
    const live = $('#live'); if (live) { live.textContent = ''; setTimeout(() => { live.textContent = ok ? 'Command copied' : 'Copy failed. Select the command and copy it.'; }, 30); }
    b.classList.remove('bump'); void b.offsetWidth; b.classList.add('bump');
    span.textContent = ok ? 'Copied' : (isMac ? 'Press ⌘C' : 'Press Ctrl+C'); b.classList.toggle('done', ok);
    clearTimeout(b._t); b._t = setTimeout(() => { b.classList.remove('done', 'bump'); void b.offsetWidth; b.classList.add('bump'); span.textContent = 'Copy'; }, 1800);
  });
}

/* ---------- typewriter terminal (50 ms per character, seeded jitter) ---------- */
function typewriter() {
  $$('[data-type]').forEach(el => {
    const s = el.dataset.type, caret = el.nextElementSibling, out = el.parentElement.querySelector('[data-after]');
    if (reduce) { el.textContent = s; out && out.classList.add('show'); return; }
    el.textContent = '';
    let started = false;
    const run = () => {
      if (started) return; started = true; caret.classList.add('typing');
      let i = 0;
      const next = () => {
        el.textContent = s.slice(0, ++i);
        if (i < s.length) {
          const r = Math.abs(Math.sin(i * 12.9898) * 43758.5453) % 1;
          setTimeout(next, 50 * (r < 0.1 ? 2 : r > 0.9 ? 0.5 : 0.6 + r * 0.8) * 0.6);
        } else { caret.classList.remove('typing'); setTimeout(() => out && out.classList.add('show'), 450); }
      };
      setTimeout(next, 200);
    };
    new IntersectionObserver((es, io) => { if (es[es.length - 1].isIntersecting) { run(); io.disconnect(); } }, { threshold: 0.4 }).observe(el.closest('.term'));
  });
}

/* ---------- nav border on scroll ---------- */
function navScroll() {
  const nav = $('.nav'); const f = () => nav.classList.toggle('scrolled', scrollY > 8);
  addEventListener('scroll', f, { passive: true }); f();
}

// Each piece is independent: one failing must not leave the page half-built or invisible.
const run = (name, fn) => { try { fn(); } catch (err) { console.error('[splitwire]', name, err); } };
run('ctas', setupCTAs);
run('roll', roll);
run('tabs', () => $$('[data-tabs]').forEach(tabs));
run('copy', copy);
run('typewriter', typewriter);
document.documentElement.classList.remove('no-js');      // only now hide .rv content for the reveal
run('reveal', reveal);
run('status', status);
run('magnetic', magnetic);
run('spotlight', spotlight);
run('nav', navScroll);
releaseInfo();
})();
