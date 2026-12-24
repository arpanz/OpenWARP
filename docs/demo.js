/* Splitwire live demo.
   Built on the motion-copy engine: one master timeline, drawn by a pure render(ctx, frame).
   Nothing visible depends on wall-clock time or Math.random, so the scrubber can seek any frame.
   Timings follow published motion specs (decode text: 50 ms swaps, first lock at 150 ms, 50 ms
   stagger; switch: spring 420/38). The network, endpoints, sites and colours are Splitwire's own. */
(() => {
'use strict';

const FPS = 30, LEN = 480;
// The search connects on the first candidate, as Sources/Warp.swift tries 188.114.97.1:854 first.
const T = { click: 46, warp: 50, search: 150, shake: 202, on: 238, sites: 274, check: 406 };
const CHAPTERS = [
  { f: 0,        label: 'Off' },
  { f: T.warp,   label: 'Blocked' },
  { f: T.search, label: 'Searching' },
  { f: T.shake,  label: 'Handshake' },
  { f: T.sites,  label: 'Sites open' },
  { f: T.check,  label: 'Re-check' },
];
const CAPTION_AT = [[0, 'off'], [T.warp, 'block'], [T.search, 'search'], [T.shake, 'shake'], [T.on, 'on'], [T.check, 'check']];

/* ---------- colours: the app's own tokens ---------- */
const C = {
  bg: '#070707', panel: '#0b0b0b', card: '#141414', card2: '#1a1a1a', line: '#262626', line2: '#333',
  ink: '#fafafa', ink2: '#d4d4d4', mute: '#9a9a9a', faint: '#858585',
  good: '#22c55e', bad: '#f87171', warn: '#fbbf24',
};
const FONT = '"Geist", ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif';
const MONO = '"Geist Mono", ui-monospace, SFMono-Regular, Menlo, monospace';

/* ---------- math / easing (from the motion-copy template) ---------- */
const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const lerp = (a, b, t) => a + (b - a) * t;
const P = (f, a, b) => clamp((f - a) / (b - a));
const back = c1 => t => { const c3 = c1 + 1; return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2); };
const E = {
  lin: t => t, inQ: t => t * t, inC: t => t * t * t,
  outQ: t => 1 - (1 - t) * (1 - t), outC: t => 1 - Math.pow(1 - t, 3), outQt: t => 1 - Math.pow(1 - t, 4),
  ioQ: t => t < .5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2,
  ioC: t => t < .5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2,
  outBack: back(1.70158), outBack3: back(0.9),
};
function K(f, keys) {
  if (f <= keys[0][0]) return keys[0][1];
  for (let i = 1; i < keys.length; i++) {
    const [f1, v1, e] = keys[i];
    if (f <= f1) { const [f0, v0] = keys[i - 1]; return lerp(v0, v1, E[e || 'ioC']((f - f0) / (f1 - f0))); }
  }
  return keys[keys.length - 1][1];
}
const bump = (f, a, m, b) => f <= a || f >= b ? 0 : f < m ? E.outQ((f - a) / (m - a)) : 1 - E.inQ((f - m) / (b - m));
const seeded = i => { const x = Math.sin(i * 127.1 + 311.7) * 43758.5453; return x - Math.floor(x); };

/* Critically-damped-ish spring sampled per frame: stiffness 420, damping 38, mass 1 (the switch). */
const SPRING = (() => {
  const out = [0]; let x = 0, v = 0; const dt = 1 / 240;
  for (let i = 1; i <= 40 * 8; i++) { const a = 420 * (1 - x) - 38 * v; v += a * dt; x += v * dt; if (i % 8 === 0) out.push(x); }
  return out;                                  // out[n] = position n frames after the kick (30 fps)
})();
const spring = (f, f0) => f <= f0 ? 0 : SPRING[Math.min(SPRING.length - 1, Math.floor(f - f0))];

/* ---------- drawing primitives ---------- */
function rr(c, x, y, w, h, r) { c.beginPath(); c.roundRect(x, y, w, h, Math.max(0, Math.min(r, w / 2, h / 2))); }
function circle(c, x, y, r) { c.beginPath(); c.arc(x, y, Math.max(0, r), 0, Math.PI * 2); }
function font(c, size, weight = 500, family = FONT, ls = -0.01) { c.font = `${weight} ${size}px ${family}`; c.letterSpacing = (ls * size).toFixed(2) + 'px'; }
function text(c, s, x, y, o = {}) {
  font(c, o.size || 14, o.weight || 500, o.mono ? MONO : FONT, o.ls ?? (o.mono ? 0 : -0.01));
  c.fillStyle = o.color || C.ink; c.textAlign = o.align || 'left'; c.textBaseline = o.base || 'middle';
  const ga = c.globalAlpha; c.globalAlpha = ga * (o.alpha ?? 1); c.fillText(s, x, y); c.globalAlpha = ga;
}
function tw(c, s, size, weight = 500, mono = false) { font(c, size, weight, mono ? MONO : FONT, mono ? 0 : -0.01); return c.measureText(s).width; }
/* Wrapped text, top line centred at y. Shrinks a little (to 85%) rather than run past maxLines. */
function paragraph(c, s, x, y, maxW, maxLines, o = {}) {
  const words = s.split(' ');
  let size = o.size || 13.5, lines;
  for (;;) {
    lines = []; let line = '';
    for (const wd of words) {
      const t = line ? line + ' ' + wd : wd;
      if (line && tw(c, t, size, o.weight || 500) > maxW) { lines.push(line); line = wd; } else line = t;
    }
    if (line) lines.push(line);
    if (lines.length <= maxLines || size <= (o.size || 13.5) * 0.85) break;
    size -= 0.5;
  }
  const lh = o.lh || size * 1.42;
  lines.slice(0, maxLines).forEach((ln, i) => text(c, ln, x, y + i * lh, { ...o, size }));
}
if (!CanvasRenderingContext2D.prototype.roundRect) {
  CanvasRenderingContext2D.prototype.roundRect = function (x, y, w, h, r) {
    this.moveTo(x + r, y); this.arcTo(x + w, y, x + w, y + h, r); this.arcTo(x + w, y + h, x, y + h, r);
    this.arcTo(x, y + h, x, y, r); this.arcTo(x, y, x + w, y, r); this.closePath();
  };
}

/* The Splitwire mark (brand/make_icons.py): shield with the forked wire cut out, 24-unit grid. */
const SHIELD = new Path2D('M12,2 L4,5 V11 C4,16.05 7.41,20.76 12,22 C16.59,20.76 20,16.05 20,11 V5 Z');
const FORK = new Path2D('M8.2,8.8 L12,12.6 L15.8,8.8 M12,12.6 V17.4');
const CHECK = new Path2D('M8.3,12.2 L11,14.9 L15.9,9.6');
function mark(c, x, y, size, fill, cut) {
  c.save(); c.translate(x - size / 2, y - size / 2); c.scale(size / 24, size / 24);
  c.fillStyle = fill; c.fill(SHIELD);
  c.strokeStyle = cut; c.lineWidth = 2.4; c.lineCap = 'round'; c.lineJoin = 'round'; c.stroke(FORK);
  c.restore();
}

/* Decode text: cells scramble, then lock left to right (50 ms swaps, first lock 150 ms, 50 ms stagger). */
const GLYPHS = '0123456789abcdef.:/#%$*';
function decoded(s, f, f0) {
  if (f < f0) return null;
  const t = f - f0, step = Math.floor(t / 1.5);
  let out = '', locked = 0;
  for (let i = 0; i < s.length; i++) {
    if (t >= 4.5 + i * 1.5 || s[i] === ' ') { out += s[i]; locked++; }
    else out += GLYPHS[Math.floor(seeded(i * 31 + step * 7) * GLYPHS.length)];
  }
  return { out, done: locked === s.length };
}

/* Text that swaps with a rise: states [[frame, text, colour?], ...] */
function swapText(c, states, f, x, y, o) {
  let i = 0; for (let k = 0; k < states.length; k++) if (f >= states[k][0]) i = k;
  const [f0, s, col] = states[i];
  const pin = i === 0 ? 1 : E.outC(P(f, f0, f0 + 10)), fade = i === 0 ? 1 : P(f, f0, f0 + 5);
  if (i > 0 && f < f0 + 6) {
    const [, ps, pcol] = states[i - 1], pout = E.inC(P(f, f0, f0 + 6));
    text(c, ps, x, y - pout * 10, { ...o, color: pcol || o.color, alpha: 1 - pout });
  }
  text(c, s, x, y + (1 - pin) * 12, { ...o, color: col || o.color, alpha: fade });
}

/* ---------- paths: Catmull-Rom through points, sampled by arc length ---------- */
function makePath(pts) {
  const S = [], n = 48;
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)], p1 = pts[i], p2 = pts[i + 1], p3 = pts[Math.min(pts.length - 1, i + 2)];
    for (let j = 0; j < n; j++) {
      const t = j / n, t2 = t * t, t3 = t2 * t;
      const f = (a, b, cc, d) => 0.5 * ((2 * b) + (-a + cc) * t + (2 * a - 5 * b + 4 * cc - d) * t2 + (-a + 3 * b - 3 * cc + d) * t3);
      S.push([f(p0[0], p1[0], p2[0], p3[0]), f(p0[1], p1[1], p2[1], p3[1])]);
    }
  }
  S.push(pts[pts.length - 1]);
  const L = [0]; for (let i = 1; i < S.length; i++) L.push(L[i - 1] + Math.hypot(S[i][0] - S[i - 1][0], S[i][1] - S[i - 1][1]));
  const total = L[L.length - 1];
  const crossAt = L[n] / total;                       // the second point (the wall crossing)
  return { S, L, total, crossAt, at(s) {
    const d = clamp(s) * total; let lo = 0, hi = L.length - 1;
    while (hi - lo > 1) { const m = (lo + hi) >> 1; if (L[m] < d) lo = m; else hi = m; }
    const t = (d - L[lo]) / Math.max(1e-6, L[hi] - L[lo]);
    const x = lerp(S[lo][0], S[hi][0], t), y = lerp(S[lo][1], S[hi][1], t);
    return { x, y, a: Math.atan2(S[hi][1] - S[lo][1], S[hi][0] - S[lo][0]) };
  }};
}
function strokePath(c, p, s0 = 0, s1 = 1) {
  c.beginPath(); const i0 = Math.floor(s0 * (p.S.length - 1)), i1 = Math.ceil(s1 * (p.S.length - 1));
  for (let i = i0; i <= i1; i++) i === i0 ? c.moveTo(p.S[i][0], p.S[i][1]) : c.lineTo(p.S[i][0], p.S[i][1]);
  c.stroke();
}

/* ---------- layouts ---------- */
function layout(kind) {
  if (kind === 'wide') {
    const L = { kind, W: 1180, H: 640,
      dev: [118, 318], wall: { x: 372, y: 96, w: 26, h: 470, v: true },
      cloud: { x: 548, y: 96, w: 196, h: 470 }, epA: [646, 210], epB: [646, 430],
      crossA: [385, 232], crossB: [385, 410], log: [36, 560],
      panel: { x: 806, y: 30, w: 350 } };
    return finish(L);
  }
  const L = { kind, W: 430, H: 1150,
    dev: [215, 74], wall: { x: 26, y: 214, w: 378, h: 24, v: false },
    cloud: { x: 22, y: 302, w: 386, h: 176 }, epA: [118, 372], epB: [312, 372],
    crossA: [150, 226], crossB: [282, 226], log: [26, 496],
    panel: { x: 40, y: 556, w: 350 } };
  return finish(L);
}
function finish(L) {
  L.routeA = makePath([L.dev, L.crossA, L.epA]);
  L.routeB = makePath([L.dev, L.crossB, L.epB]);
  const p = L.panel;
  L.hit = {
    toggle: { x: p.x + p.w - 24 - 64, y: p.y + 50 + 28, w: 64, h: 36 },
  };
  return L;
}

/* ---------- the story ---------- */
const CAND = '188.114.97.1:854';
const DEFAULT_EP = '162.159.192.1:2408';
const SITES = ['store.steampowered.com', 'steamcommunity.com', 'epicgames.com', 'gog.com', 'discord.com', 'www.reddit.com'];
// packets: [start frame, route, blocked?]
const PROBES = [
  [T.warp + 6, 'A', true], [T.warp + 30, 'A', true], [T.warp + 54, 'A', true],
  [T.search + 22, 'B', false],
];
const PROBE_DUR = 30;

function connectedness(f) { return E.outC(P(f, T.on, T.on + 14)); }
// The switch is locked while Splitwire works on WARP (from the click until WARP is on).
const locked = f => f >= T.click && f < T.on;

function drawDiagram(c, L, f) {
  const on = connectedness(f);
  // dotted ground
  c.save(); c.fillStyle = '#1b1b1b';
  const gx0 = L.kind === 'wide' ? 20 : 12, gx1 = L.kind === 'wide' ? 770 : 418, gy1 = L.kind === 'wide' ? 620 : 540;
  for (let y = 40; y < gy1; y += 22) for (let x = gx0; x < gx1; x += 22) { c.fillRect(x, y, 1.6, 1.6); }
  c.restore();

  // Cloudflare region
  const cl = L.cloud;
  rr(c, cl.x, cl.y, cl.w, cl.h, 18); c.fillStyle = 'rgba(255,255,255,0.02)'; c.fill();
  c.setLineDash([4, 5]); c.strokeStyle = C.line2; c.lineWidth = 1; c.stroke(); c.setLineDash([]);
  text(c, 'CLOUDFLARE EDGE', cl.x + 16, cl.y + 20, { size: 11, weight: 500, color: C.mute, mono: true, ls: 0.06 });

  // routes
  c.lineWidth = 1.5; c.setLineDash([3, 6]);
  c.strokeStyle = f >= T.warp + 20 ? 'rgba(248,113,113,0.35)' : C.line2; strokePath(c, L.routeA);
  c.strokeStyle = C.line2; if (on < 1) strokePath(c, L.routeB); c.setLineDash([]);
  if (on > 0) {
    c.save(); c.globalAlpha = on;
    c.strokeStyle = 'rgba(34,197,94,0.18)'; c.lineWidth = 10; strokePath(c, L.routeB);
    c.strokeStyle = 'rgba(250,250,250,0.85)'; c.lineWidth = 1.8; c.setLineDash([10, 8]); c.lineDashOffset = -f * 1.4; strokePath(c, L.routeB);
    c.setLineDash([]); c.restore();
  }

  // wall
  const w = L.wall;
  c.save(); rr(c, w.x, w.y, w.w, w.h, 8); c.fillStyle = '#121212'; c.fill(); c.strokeStyle = C.line2; c.lineWidth = 1; c.stroke();
  c.clip(); c.strokeStyle = '#222'; c.lineWidth = 1.2;
  for (let k = -500; k < 600; k += 9) { c.beginPath(); c.moveTo(w.x + k, w.y); c.lineTo(w.x + k + 400, w.y + 400); c.stroke(); }
  c.restore();
  if (w.v) {
    text(c, 'Network firewall', w.x + w.w / 2, w.y - 34, { size: 14, weight: 600, align: 'center' });
    text(c, 'blocks WARP-only IPs', w.x + w.w / 2, w.y - 15, { size: 12, color: C.mute, align: 'center', mono: true });
  } else {
    text(c, 'Network firewall', w.x, w.y - 30, { size: 14, weight: 600 });
    text(c, 'blocks WARP-only IPs', w.x, w.y - 12, { size: 12, color: C.mute, mono: true });
  }

  // device
  const [dx, dy] = L.dev;
  c.save(); c.translate(dx, dy);
  rr(c, -44, -32, 88, 58, 8); c.fillStyle = '#101010'; c.fill(); c.strokeStyle = '#3a3a3a'; c.lineWidth = 1.5; c.stroke();
  rr(c, -56, 26, 112, 8, 4); c.fillStyle = '#2a2a2a'; c.fill();
  const glow = on;
  if (glow > 0) { c.save(); c.globalAlpha = glow * 0.5; circle(c, 0, -3, 26); c.fillStyle = 'rgba(34,197,94,0.25)'; c.fill(); c.restore(); }
  mark(c, 0, -3, 30, f >= T.warp ? C.ink : '#777', '#101010');
  c.restore();
  text(c, 'Your device', dx, dy + 54, { size: 14, weight: 600, align: 'center' });
  text(c, 'Splitwire', dx, dy + 73, { size: 12, color: C.mute, align: 'center', mono: true });

  // endpoints
  const blockedA = f >= T.warp + 20;
  drawEndpoint(c, L.epA, blockedA ? C.bad : C.mute, 0, f);
  const colB = on > 0 ? C.good : f >= T.search ? C.ink2 : C.mute;
  drawEndpoint(c, L.epB, colB, on, f);
  const lblA = [L.epA[0], L.epA[1] + 30], lblB = [L.epB[0], L.epB[1] + 30];
  text(c, DEFAULT_EP, lblA[0], lblA[1], { size: 12.5, mono: true, align: 'center', color: blockedA ? C.bad : C.ink2 });
  text(c, "WARP's default", lblA[0], lblA[1] + 18, { size: 12, align: 'center', color: C.mute });
  // candidate label decodes as the search moves through the list
  let lbl = '188.114.96.0/22', dec = null;
  if (f >= T.search) dec = decoded(CAND, f, T.search);
  if (dec) lbl = dec.out;
  text(c, lbl, lblB[0], lblB[1], { size: 12.5, mono: true, align: 'center', color: on > 0 ? C.good : C.ink2 });
  text(c, 'shared with the web', lblB[0], lblB[1] + 18, { size: 12, align: 'center', color: C.mute });

  // probes
  for (const [s0, r, blocked] of PROBES) drawProbe(c, L, f, s0, r === 'A' ? L.routeA : L.routeB, blocked);
  // handshake reply
  const rs = T.search + 22 + PROBE_DUR;
  if (f >= rs && f < rs + PROBE_DUR + 4) {
    const s = 1 - E.lin(P(f, rs, rs + PROBE_DUR)), pt = L.routeB.at(s);
    pill(c, pt.x, pt.y, pt.a + Math.PI, C.good, 1);
  }
  if (f >= T.shake - 2 && f < T.on + 24) {
    const a = bump(f, T.shake - 2, T.shake + 6, T.on + 24);
    const [ex, ey] = L.epB; c.save(); c.globalAlpha = a;
    circle(c, ex, ey, 12 + (f - T.shake) * 0.9); c.strokeStyle = C.good; c.lineWidth = 1.5; c.stroke();
    const tx = L.kind === 'wide' ? ex : ex - 4, ty = ey - 36;
    chip(c, tx, ty, 'handshake ✓', C.good);
    c.restore();
  }

  // encrypted stream once connected
  if (f >= T.on + 6) {
    const t = (f - T.on - 6) / 54;                       // one trip = 54 frames
    for (let i = 0; i < 9; i++) {
      const dir = i % 3 === 2 ? -1 : 1, ti = i / 9 + seeded(i) * 0.04;   // packet i enters at ti trips
      if (t < ti) continue;
      const s = (t - ti) % 1, pt = L.routeB.at(dir > 0 ? s : 1 - s);
      const a = Math.min(1, s * 8, (1 - s) * 8) * on;
      lockPill(c, pt.x, pt.y, a);
    }
  }

  // what the firewall can see
  if (f >= T.on + 18) {
    const a = E.outC(P(f, T.on + 18, T.on + 30));
    const [cx, cy] = L.kind === 'wide' ? [L.crossB[0], L.crossB[1] + 96] : [L.cloud.x + L.cloud.w / 2, L.cloud.y + L.cloud.h - 28];   // narrow: foot of the edge box, clear of both routes
    c.save(); c.globalAlpha = a; c.translate(0, (1 - a) * 6);
    const s1 = 'Firewall sees: encrypted UDP', s2 = 'to a Cloudflare address';
    const wpx = Math.max(tw(c, s1, 11.5, 500, true), tw(c, s2, 11.5, 500, true)) + 24;
    const bx = cx - wpx / 2;
    rr(c, bx, cy - 20, wpx, 40, 9); c.fillStyle = 'rgba(16,16,16,0.94)'; c.fill(); c.strokeStyle = C.line2; c.stroke();
    text(c, s1, bx + 12, cy - 7, { size: 11.5, mono: true, color: C.ink2 });
    text(c, s2, bx + 12, cy + 9, { size: 11.5, mono: true, color: C.mute });
    c.restore();
  }

  // log
  const [lx, ly] = L.log, rows = [];
  if (f >= T.warp + 20) rows.push([T.warp + 20, DEFAULT_EP, 'blocked by IP', C.bad, '✕']);
  if (f >= T.shake) rows.push([T.shake, CAND, 'WireGuard handshake', C.good, '✓']);
  rows.forEach(([f0, ep, why, col, sym], i) => {
    const a = E.outC(P(f, f0, f0 + 10)), y = ly + i * 20 + (1 - a) * 8;
    c.save(); c.globalAlpha = a;
    text(c, sym, lx, y, { size: 12, mono: true, color: col });
    text(c, ep.padEnd(19, ' '), lx + 18, y, { size: 12, mono: true, color: C.ink2 });
    text(c, why, lx + (L.kind === 'wide' ? 178 : 168), y, { size: 12, mono: true, color: C.mute });
    c.restore();
  });
}

function drawEndpoint(c, [x, y], col, on, f) {
  if (on > 0) {
    for (let k = 0; k < 2; k++) {
      const t = ((f + k * 30) % 60) / 60;
      c.save(); c.globalAlpha = on * (1 - t) * 0.6; circle(c, x, y, 10 + t * 22); c.strokeStyle = C.good; c.lineWidth = 1.2; c.stroke(); c.restore();
    }
  }
  circle(c, x, y, 12); c.fillStyle = '#0d0d0d'; c.fill(); c.strokeStyle = col; c.lineWidth = 1.5; c.stroke();
  circle(c, x, y, 4.5); c.fillStyle = col; c.fill();
}
function pill(c, x, y, a, col, alpha) {
  c.save(); c.globalAlpha *= alpha; c.translate(x, y); c.rotate(a);
  rr(c, -11, -5, 22, 10, 5); c.fillStyle = col; c.fill();
  c.restore();
}
function lockPill(c, x, y, alpha) {
  c.save(); c.globalAlpha *= alpha; c.translate(x, y);
  rr(c, -9, -7, 18, 14, 4); c.fillStyle = '#e7e7e7'; c.fill();
  c.strokeStyle = '#111'; c.lineWidth = 1.4; c.beginPath(); c.arc(0, -1.5, 2.6, Math.PI, 0); c.stroke();
  c.fillStyle = '#111'; c.fillRect(-3.4, -1.2, 6.8, 5);
  c.restore();
}
function chip(c, x, y, s, col) {
  const w = tw(c, s, 11.5, 500, true) + 18;
  rr(c, x - w / 2, y - 11, w, 22, 11); c.fillStyle = 'rgba(34,197,94,0.12)'; c.fill(); c.strokeStyle = 'rgba(34,197,94,0.4)'; c.lineWidth = 1; c.stroke();
  text(c, s, x, y, { size: 11.5, mono: true, color: col, align: 'center' });
}
function drawProbe(c, L, f, s0, path, blocked) {
  const stop = blocked ? path.crossAt - 0.01 : 1;
  const dur = PROBE_DUR * stop, hit = s0 + dur;
  if (f >= s0 && f < hit) {
    const pt = path.at(E.lin(P(f, s0, s0 + PROBE_DUR)));
    pill(c, pt.x, pt.y, pt.a, C.ink, Math.min(1, (f - s0) / 3));
  }
  if (blocked && f >= hit && f < hit + 26) {
    const t = (f - hit) / 26, pt = path.at(stop);
    c.save(); c.globalAlpha = 1 - t;
    circle(c, pt.x, pt.y, 6 + E.outC(t) * 22); c.strokeStyle = C.bad; c.lineWidth = 1.5; c.stroke();
    for (let k = 0; k < 7; k++) {
      const ang = Math.PI + (seeded(k + s0) - 0.5) * 2.2, d = E.outC(t) * (16 + seeded(k * 3 + s0) * 18);
      c.fillStyle = C.bad; c.fillRect(pt.x + Math.cos(ang) * d - 1.5, pt.y + Math.sin(ang) * d - 1.5, 3, 3);
    }
    c.restore();
  }
  if (blocked && f >= hit && f < hit + 32) {
    const a = bump(f, hit, hit + 4, hit + 32), pt = path.at(stop);
    c.save(); c.globalAlpha = a; c.strokeStyle = C.bad; c.lineWidth = 2.2; c.lineCap = 'round';
    const s = 6; c.beginPath(); c.moveTo(pt.x - s, pt.y - s); c.lineTo(pt.x + s, pt.y + s); c.moveTo(pt.x + s, pt.y - s); c.lineTo(pt.x - s, pt.y + s); c.stroke();
    c.restore();
  }
}

/* ---------- the panel (layout after the macOS app's WARP card; texts from Sources/WarpCard.swift and Views.swift) ---------- */
function toggle(c, x, y, k, col) {
  const w = 64, h = 36;
  rr(c, x, y, w, h, 18); c.fillStyle = col; c.fill();
  const kx = lerp(x + 18, x + w - 18, k);
  c.save(); c.shadowColor = 'rgba(0,0,0,0.35)'; c.shadowBlur = 6; c.shadowOffsetY = 1;
  circle(c, kx, y + h / 2, 14); c.fillStyle = '#fff'; c.fill(); c.restore();
}
function mixHex(a, b, t) {
  const pa = [1, 3, 5].map(i => parseInt(a.slice(i, i + 2), 16)), pb = [1, 3, 5].map(i => parseInt(b.slice(i, i + 2), 16));
  return '#' + pa.map((v, i) => Math.round(lerp(v, pb[i], t)).toString(16).padStart(2, '0')).join('');
}

function drawPanel(c, L, f) {
  const p = L.panel, x = p.x, y = p.y, w = p.w;
  const on = connectedness(f);
  // header
  rr(c, x + 2, y + 4, 30, 30, 8); c.fillStyle = '#fff'; c.fill();
  mark(c, x + 17, y + 19, 19, '#0a0a0a', '#fff');
  text(c, 'Splitwire', x + 42, y + 19, { size: 18, weight: 700, ls: -0.02 });

  // WARP card
  const cy = y + 50;
  rr(c, x, cy, w, 240, 20); c.fillStyle = C.card; c.fill(); c.strokeStyle = C.line; c.lineWidth = 1; c.stroke();
  // orb
  const ox = x + 58, oy = cy + 58;
  const connecting = f >= T.warp && f < T.on;
  circle(c, ox, oy, 34); c.fillStyle = mixHex('#1f1f1f', '#13301e', on); c.fill();
  circle(c, ox, oy, 25); c.fillStyle = mixHex('#2a2a2a', '#1f5131', on); c.fill();
  if (connecting) {
    const a0 = f * 0.16;
    c.save(); c.beginPath(); c.arc(ox, oy, 34, a0, a0 + Math.PI * 0.6); c.strokeStyle = C.warn; c.lineWidth = 2.5; c.lineCap = 'round'; c.stroke(); c.restore();
  }
  if (on > 0) {
    const s = 0.5 + 0.5 * E.outBack(P(f, T.on, T.on + 12));
    c.save(); c.translate(ox, oy); c.scale(s, s); c.translate(-ox, -oy);
    c.save(); c.translate(ox - 12, oy - 12); c.fillStyle = C.good; c.fill(SHIELD);
    c.strokeStyle = '#13301e'; c.lineWidth = 2.2; c.lineCap = 'round'; c.lineJoin = 'round'; c.stroke(CHECK); c.restore();
    c.restore();
  } else {
    mark(c, ox, oy, 24, connecting ? C.ink2 : '#6b6b6b', mixHex('#2a2a2a', '#2a2a2a', 0));
  }
  // switch: kicked on at the click, sprung (420/38); turns green on connect. Locked (dimmed)
  // while Splitwire works on WARP, as in the app.
  const k = spring(f, T.click);
  const tcol = on > 0 ? mixHex('#3f3f46', C.good, on) : '#3f3f46';
  c.save(); c.globalAlpha = locked(f) ? 0.5 : 1;
  toggle(c, L.hit.toggle.x, L.hit.toggle.y, k, tcol);
  c.restore();
  // title + the line under it: the app's own words (Sources/WarpCard.swift, windows/app/ui/panel.js)
  swapText(c, [[0, 'WARP is off'], [T.warp, 'Connecting…'], [T.on, 'WARP is on']], f, x + 24, cy + 126, { size: 29, weight: 700, ls: -0.03 });
  let body = 'Turn it on to open sites and apps this network blocks.';
  if (f >= T.warp) body = "Trying WARP's own addresses. On a network that blocks WARP this can take up to 5 minutes. You can close this panel.";
  if (f >= T.search) body = 'Trying other addresses: 1 of 16. Up to 3 minutes left. Slow is normal on a network that blocks WARP.';
  if (f >= T.on) body = 'Blocked sites and apps should work now.';
  const bodyAt = [[0, 0], [T.warp, T.warp], [T.search, T.search], [T.on, T.on]].reduce((a, [f0]) => f >= f0 ? f0 : a, 0);
  const bf = bodyAt === 0 ? 1 : E.outC(P(f, bodyAt, bodyAt + 10));
  paragraph(c, body, x + 24, cy + 156, w - 48, 3, { color: C.mute, alpha: bf });
  // the bar while a job runs: moving while WARP tries its own addresses, then 1 of 16
  if (f >= T.warp && f < T.on) {
    const bx = x + 24, bw = w - 48, byy = cy + 214;
    rr(c, bx, byy, bw, 5, 2.5); c.fillStyle = '#262626'; c.fill();
    c.save(); rr(c, bx, byy, bw, 5, 2.5); c.clip(); c.fillStyle = C.ink;
    if (f < T.search) { const t = ((f - T.warp) % 40) / 40, seg = bw * 0.32; c.fillRect(bx - seg + t * (bw + seg), byy, seg, 5); }
    else c.fillRect(bx, byy, bw / 16, 5);
    c.restore();
  }

  // Bypass card
  const by = y + 302;
  rr(c, x, by, w, 72, 18); c.fillStyle = C.card; c.fill(); c.strokeStyle = C.line; c.stroke();
  rr(c, x + 16, by + 14, 44, 44, 11); c.fillStyle = '#222'; c.fill();
  c.save(); c.translate(x + 38 - 10, by + 36 - 10); c.scale(20 / 24, 20 / 24); c.strokeStyle = '#777'; c.lineWidth = 1.8; c.stroke(SHIELD);
  c.beginPath(); c.moveTo(4, 3); c.lineTo(20, 21); c.stroke(); c.restore();
  text(c, 'Bypass', x + 74, by + 22, { size: 17, weight: 700 });
  text(c, 'Off · for websites', x + 74, by + 43, { size: 12.5, color: C.mute });       // the app's line, in two
  text(c, 'blocked by name', x + 74, by + 58, { size: 12.5, color: C.mute });
  toggle(c, x + w - 24 - 64, by + 18, 0, '#3f3f46');

  // Test sites card
  const sy = y + 388;
  rr(c, x, sy, w, 192, 18); c.fillStyle = C.card; c.fill(); c.strokeStyle = C.line; c.stroke();
  text(c, 'Test sites', x + 20, sy + 26, { size: 17, weight: 700 });
  let open = 0; SITES.forEach((_, i) => { if (f >= T.sites + i * 12) open++; });
  const checking = f >= T.on && open < SITES.length;
  const badge = f < T.on ? 'Off' : open === 0 ? 'Checking' : `${open} of 6 open`;
  const bw = tw(c, badge, 13, 600) + 22, bx = x + 118;
  const allOpen = open === SITES.length;
  rr(c, bx, sy + 14, bw, 24, 12); c.fillStyle = allOpen ? 'rgba(34,197,94,0.14)' : '#222'; c.fill();
  text(c, badge, bx + bw / 2, sy + 26.5, { size: 13, weight: 600, align: 'center', color: allOpen ? C.good : C.mute });
  // refresh glyph spins while checking
  c.save(); c.translate(x + w - 30, sy + 26); c.rotate(checking ? f * 0.25 : 0);
  c.beginPath(); c.arc(0, 0, 6.5, 0.5, Math.PI * 1.75); c.strokeStyle = C.mute; c.lineWidth = 1.7; c.stroke(); c.restore();
  c.fillStyle = C.line; c.fillRect(x + 18, sy + 46, w - 36, 1);
  SITES.forEach((s, i) => {
    const ry = sy + 63 + i * 19, ft = T.sites + i * 12, isOpen = f >= ft;
    const pop = isOpen ? E.outBack(P(f, ft, ft + 8)) : 1;
    let dot = '#3a3a3a', st = '–', scol = C.faint;
    if (f >= T.on && !isOpen) { dot = mixHex('#3a3a3a', C.warn, 0.5 + 0.5 * Math.sin(f * 0.3 + i)); st = ''; }
    if (isOpen) { dot = C.good; st = 'Open'; scol = C.good; }
    circle(c, x + 26, ry, 4 * pop); c.fillStyle = dot; c.fill();
    text(c, s, x + 42, ry, { size: 13.5, weight: 500, color: f >= T.on ? C.ink : C.mute });
    text(c, st, x + w - 22, ry, { size: 13, weight: 600, align: 'right', color: scol });
  });
  const foot = allOpen ? 'Checked through WARP · just now' : f < T.on ? 'Turn WARP or the bypass on to check these.' : '';
  if (foot) text(c, foot, x + 20, sy + 179, { size: 12, color: C.faint });
  if (f >= T.check) { // health-check pulse
    const t = P(f, T.check, T.check + 24);
    c.save(); c.globalAlpha = (1 - t) * 0.5; rr(c, x - t * 6, sy - t * 6, w + t * 12, 192 + t * 12, 18 + t * 6);
    c.strokeStyle = C.good; c.lineWidth = 1.5; c.stroke(); c.restore();
  }
}

function drawCursor(c, L, f) {
  if (f > 100) return;
  const t = L.hit.toggle, tx = t.x + 22, ty = t.y + 22;
  const x = K(f, [[0, L.W * 0.62], [40, tx, 'ioC'], [56, tx], [96, tx + 160, 'inQ']]);
  const y = K(f, [[0, L.H + 30], [40, ty, 'ioC'], [56, ty], [96, ty + 260, 'inQ']]);
  const press = 1 - 0.14 * bump(f, 41, 45, 50);
  const a = Math.min(P(f, 0, 6), 1 - P(f, 80, 96));
  if (f >= T.click && f < T.click + 18) {
    const r = P(f, T.click, T.click + 18);
    c.save(); c.globalAlpha = (1 - r) * 0.5; circle(c, tx - 4, ty - 6, 8 + r * 26); c.strokeStyle = '#fff'; c.lineWidth = 1.5; c.stroke(); c.restore();
  }
  c.save(); c.globalAlpha = a; c.translate(x, y); c.scale(press * 1.1, press * 1.1);
  c.beginPath(); c.moveTo(0, 0); c.lineTo(0, 18); c.lineTo(4.4, 13.8); c.lineTo(7.6, 20.6); c.lineTo(10.6, 19.3); c.lineTo(7.5, 12.6); c.lineTo(13.4, 12.6); c.closePath();
  c.fillStyle = '#fff'; c.fill(); c.strokeStyle = '#000'; c.lineWidth = 1.2; c.stroke();
  c.restore();
}

function render(c, L, frame, opts = {}) {
  const f = ((frame % LEN) + LEN) % LEN;
  c.lineCap = 'butt'; c.lineJoin = 'miter'; c.lineWidth = 1; c.setLineDash([]); c.lineDashOffset = 0; c.globalAlpha = 1; c.shadowBlur = 0;
  c.fillStyle = C.bg; c.fillRect(0, 0, L.W, L.H);
  drawDiagram(c, L, f);
  drawPanel(c, L, f);
  if (opts.cursor) drawCursor(c, L, f);
  const fade = Math.max(1 - P(f, 0, 10), P(f, LEN - 14, LEN));   // loop seam
  if (fade > 0 && opts.loopFade) { c.fillStyle = `rgba(7,7,7,${fade})`; c.fillRect(0, 0, L.W, L.H); }
}

/* =====================================================================================
   Mount: canvas + scrubber. Frame clock is deterministic; the switch is clickable.
   ===================================================================================== */
const CAPTIONS = {
  off:    'On this network the WARP app sits at <b>Connecting…</b> forever. Click the switch.',
  block:  "WARP tries its own addresses. The firewall drops them by IP: <b>only WARP uses them</b>, so blocking costs nothing.",
  search: "WARP's address doesn't answer, so Splitwire switches it to WireGuard and tries other Cloudflare addresses, <b>one at a time</b>, up to 16.",
  shake:  '<b>188.114.97.1:854</b> answers the WireGuard handshake. That range also carries ordinary web traffic, so it stays open.',
  on:     'Connected. The firewall sees only encrypted UDP to a Cloudflare address. <b>Every test site opens.</b>',
  check:  'Sites are checked again every 90 s, through WARP, never directly, so you always know it still works.',
};

function mount(root) {
  const cv = root.querySelector('canvas'), ctx = cv.getContext('2d');
  const scrub = root.querySelector('.scrub'), fill = root.querySelector('.scrub-fill'), knob = root.querySelector('.scrub-knob');
  const playBtn = root.querySelector('.play'), cap = root.querySelector('.demo-caption'), timeEl = root.querySelector('.demo-time');
  const chapEl = root.querySelector('.chapters');
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;

  let L = null, dpr = 1, frame = reduce ? T.check + 30 : 0, playing = !reduce, visible = true, userDriven = false, cursorOn = true, last = null, acc = 0, capKey = '', ariaCi = -1;

  const chapBtns = CHAPTERS.map((ch, i) => {
    const b = document.createElement('button'); b.type = 'button'; b.className = 'chap'; b.textContent = ch.label;
    const pos = ch.f / (LEN - 1); b.style.left = (pos * 100) + '%'; b.dataset.i = i;
    if (pos > 0.8) b.classList.add('end');
    b.addEventListener('click', () => {
      userDriven = true;
      if (ch.f === 0) { seek(0); play(false); }              // wait for a click on the switch, as the caption says
      else { seek(ch.f + 1); play(true); }
    });
    chapEl.appendChild(b);
    return b;
  });

  function size() {
    const wide = root.clientWidth >= 900;
    L = layout(wide ? 'wide' : 'narrow');
    root.classList.toggle('is-narrow', !wide);
    dpr = Math.min(2, Math.max(1, window.devicePixelRatio || 1));
    const cssW = wide ? root.clientWidth : Math.min(460, root.clientWidth);
    cv.style.aspectRatio = `${L.W} / ${L.H}`;
    cv.width = Math.round(cssW * dpr); cv.height = Math.round(cssW * L.H / L.W * dpr);
    draw();
  }
  function chapterAt(f) { let k = 0; CHAPTERS.forEach((ch, i) => { if (f >= ch.f) k = i; }); return k; }
  function captionAt(f) { let k = 'off'; for (const [f0, key] of CAPTION_AT) if (f >= f0) k = key; return k; }
  function draw() {
    if (!L) return;
    const k = cv.width / L.W;
    ctx.setTransform(k, 0, 0, k, 0, 0);
    render(ctx, L, frame, { cursor: cursorOn, loopFade: playing && !userDriven });
    const f = ((frame % LEN) + LEN) % LEN, pct = f / (LEN - 1) * 100;
    fill.style.width = pct + '%'; knob.style.left = pct + '%';
    const secs = Math.round(f / FPS * 10) / 10, ci = chapterAt(f);
    if (!playing || ci !== ariaCi) {                       // don't chatter at screen readers while it plays
      ariaCi = ci;
      scrub.setAttribute('aria-valuenow', String(secs));
      scrub.setAttribute('aria-valuetext', `${secs.toFixed(1)} seconds, ${CHAPTERS[ci].label}`);
    }
    timeEl.textContent = (f / FPS).toFixed(1).padStart(4, '0') + 's · ' + CHAPTERS[ci].label;
    const key = captionAt(f);
    chapBtns.forEach((b, i) => b.classList.toggle('on', i === ci));
    if (key !== capKey) {
      capKey = key;
      cap.classList.remove('in'); void cap.offsetWidth;
      cap.innerHTML = CAPTIONS[key]; cap.classList.add('in');
    }
  }
  function seek(n) { frame = clamp(n, 0, LEN - 1); draw(); }
  function play(v) {
    playing = v;
    playBtn.setAttribute('aria-label', v ? 'Pause demo' : 'Play demo');
    root.classList.toggle('is-playing', v);
  }
  function tick(t) {
    if (playing && visible && !document.hidden) {
      let moved = false;
      if (last !== null) {
        acc += Math.min(0.25, (t - last) / 1000) * FPS;
        while (acc >= 1) {
          frame++; acc -= 1; moved = true;
          if (frame >= LEN) { if (userDriven) { frame = LEN - 1; play(false); } else frame = 0; }
        }
      }
      last = t; if (moved) draw();
    } else last = null;
    requestAnimationFrame(tick);
  }

  playBtn.addEventListener('click', () => {
    if (!playing && frame >= LEN - 1) frame = 0;
    if (!playing && frame < T.click) cursorOn = true;        // the timeline will flip the switch: show who does it
    play(!playing); userDriven = true; draw();
  });

  // scrubber
  let dragging = false;
  const fromEvent = e => { const r = scrub.getBoundingClientRect(); return clamp((e.clientX - r.left) / r.width) * (LEN - 1); };
  scrub.addEventListener('pointerdown', e => { if (e.button !== 0) return; dragging = true; scrub.setPointerCapture(e.pointerId); userDriven = true; play(false); seek(fromEvent(e)); root.classList.add('is-scrubbing'); });
  scrub.addEventListener('pointermove', e => { if (dragging) seek(fromEvent(e)); });
  const end = () => { dragging = false; root.classList.remove('is-scrubbing'); };
  scrub.addEventListener('pointerup', end); scrub.addEventListener('pointercancel', end); scrub.addEventListener('lostpointercapture', end);
  scrub.addEventListener('keydown', e => {
    const step = e.shiftKey ? FPS : 3;
    if (e.key === 'ArrowRight') { userDriven = true; play(false); seek(frame + step); e.preventDefault(); }
    if (e.key === 'ArrowLeft') { userDriven = true; play(false); seek(frame - step); e.preventDefault(); }
    if (e.key === 'Home') { userDriven = true; play(false); seek(0); e.preventDefault(); }
    if (e.key === 'End') { userDriven = true; play(false); seek(LEN - 1); e.preventDefault(); }
    if (e.key === ' ') { playBtn.click(); e.preventDefault(); }
  });

  // canvas hit target: the switch (locked while Splitwire works on WARP, as in the app)
  const toLogical = e => { const r = cv.getBoundingClientRect(); return [(e.clientX - r.left) / r.width * L.W, (e.clientY - r.top) / r.height * L.H]; };
  const inside = ([x, y], h, pad = 8) => x >= h.x - pad && x <= h.x + h.w + pad && y >= h.y - pad && y <= h.y + h.h + pad;
  const fNow = () => ((frame % LEN) + LEN) % LEN;
  cv.addEventListener('pointermove', e => { cv.style.cursor = inside(toLogical(e), L.hit.toggle) && !locked(fNow()) ? 'pointer' : 'default'; });
  cv.addEventListener('click', e => {
    const p = toLogical(e), f = fNow();
    if (inside(p, L.hit.toggle) && !locked(f)) {
      userDriven = true;
      if (f < T.click) { cursorOn = false; seek(T.click); play(true); }   // turn on: start the connection
      else { seek(0); play(false); }                         // turn off: back to the start
    }
  });

  new IntersectionObserver(es => { visible = es[es.length - 1].isIntersecting; }, { threshold: 0.05 }).observe(cv);
  new ResizeObserver(() => size()).observe(root);
  play(playing);
  const fontsReady = document.fonts ? document.fonts.ready : Promise.resolve();
  size(); requestAnimationFrame(tick);                      // draw at once with fallback fonts...
  Promise.race([fontsReady, new Promise(r => setTimeout(r, 1500))]).then(() => draw());   // ...and again once Geist is in
  if (document.fonts) fontsReady.then(() => draw());

  // test hooks (deterministic frames for screenshots)
  root.demo = { seek: n => { userDriven = true; play(false); seek(n); }, LEN, FPS, T };
}

document.querySelectorAll('[data-demo]').forEach(mount);
})();
