// The tray panel. WARP is the hero (its switch turns Cloudflare WARP on and off), the bypass a
// smaller card under it, then the test sites, collapsed by default.
// State events arrive every few seconds (WARP polling), so everything is diffed: the DOM
// only changes, and motion only plays, when what is shown really changed.
//
// The WARP card follows typed state from the backend (warp.activity, warp.problem,
// warp.notice, warp.needs_hotspot): one state, one card. Its title is the headline, then one
// or two sentences, then numbered steps only when the user must act outside Splitwire, at most
// two buttons, and "What does this mean?" with the raw reason as "Technical details". No raw
// text (warp-cli output, IP:port, codes) anywhere else.
"use strict";

const $ = (id) => document.getElementById(id);
const REDUCED = window.matchMedia("(prefers-reduced-motion: reduce)");
const still = () => document.documentElement.classList.contains("still") || REDUCED.matches;

let S = null;            // last State from the backend
let lastHeight = 0;
let lockHeight = 0;      // while the sites card animates: the window keeps the larger height
let lastRows = "";
let sitesOpen = false;
let sitesAnim = 0;       // generation of the sites card animation; an older one's end is ignored

const WARP_MB = 70;      // the Windows installer, about (Cloudflare's size, not measured each time)
const WARP_PAGE = "one.one.one.one";
const ALLOW = "“Do you want to allow this app to make changes to your device?”";
// Linux: WARP comes from Cloudflare's package repository and is set up with warp-cli in a
// terminal (it has no terms screen of its own). The backend says which platform this is.
const LINUX = CFG.platform === "linux";
const SETUP_CMD = CFG.setupCommand || "warp-cli registration new";
/** Shown when Linux has no password dialog to install WARP with (the same script install.sh runs). */
const GET_WARP_CMD = "curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/linux/get-warp.sh | sudo sh";
let noTerminal = false;  // Linux: "Set up WARP" found no terminal app to open

// ---------- Derived state ----------

const kind = (s) => s.phase.kind;
const bypassOn = (s) => kind(s) === "on" || kind(s) === "starting";
const passCount = (s) => s.results.filter((r) => r.verdict === "pass").length;
const step = (s) => (s.warp.activity ? s.warp.activity.kind : null);
const STOPPABLE = new Set(["connecting", "trying"]);
const SETUP_STEPS = new Set(["finishing_setup", "reconnecting", "restoring_settings"]);

/** The WARP switch is on while connected, trying to connect, or one of our connects runs. */
function warpOn(s) {
  const w = s.warp;
  if (step(s) === "stopping" || w.job === "disconnect") return false;
  if (w.job) return true;
  return w.status === "Connected" || w.status === "Connecting";
}

// ---------- Time, from the backend's numbers (they follow how slow this network is) ----------

const minutes = (sec) => Math.max(1, Math.ceil(sec / 60));
const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
/** "up to 4 minutes" */
const upTo = (sec) => `up to ${plural(minutes(sec), "minute")}`;
/** "Up to 4 minutes left." / "Less than a minute left." */
const left = (sec) => (sec <= 60 ? "Less than a minute left." : `Up to ${plural(minutes(sec), "minute")} left.`);

/** What a running job is doing, in one or two sentences (W11, W12, W15). */
function activityText(a) {
  switch (a.kind) {
    case "connecting":
      return `${a.saved ? "Trying the address that worked last time." : "Trying WARP's own addresses."} ` +
        `On a network that blocks WARP this can take ${upTo(a.max_s)}. You can close this panel.`;
    case "trying":
      if (a.i === 0) return `Looking for an address that works… ${left(a.left_s)} You can close this panel.`;
      return `Trying other addresses: ${a.i} of ${a.n}. ${left(a.left_s)} ` +
        "Slow is normal on a network that blocks WARP. You can close this panel.";
    case "finishing_setup":
      return "A one-time step so WARP also works on networks that block it. It can take up to a minute, and WARP may turn off and on.";
    case "reconnecting": return "Turning WARP back on…";
    case "route":
      return `WARP works. Splitwire reconnects it to find a faster route: ${a.i} of up to ${a.n}. A second or two each.`;
    case "restoring_settings": return "Putting WARP's own settings back…";
    default: return "";
  }
}

/** The same, short, for under step 2 of the hotspot card and under "Done". */
function activityLine(a) {
  switch (a.kind) {
    case "connecting": return "Connecting…";
    case "trying": return a.i === 0 ? "Looking for an address that works…" : `Connecting… Trying other addresses: ${a.i} of ${a.n}. ${left(a.left_s)}`;
    case "finishing_setup": return "Finishing WARP's setup…";
    case "reconnecting": return "Turning WARP back on…";
    case "route": return `Looking for a faster route: ${a.i} of up to ${a.n}…`;
    case "restoring_settings": return "Putting WARP's own settings back…";
    case "stopping": return "Stopping…";
    default: return "";
  }
}

/** Progress for a running job: a bar (i of n, else moving), the line, Stop when it can stop. */
function liveOf(a, text) {
  if (!a) return null;
  const bar = a.kind === "trying" && a.i > 0 ? (a.i - 1) / a.n : "moving";
  return { bar, stop: STOPPABLE.has(a.kind), text: text || "" };
}

// ---------- The WARP card ----------

const B = {
  getWarp: { id: "get-warp", title: "Get Cloudflare WARP", primary: true, wide: true,
    tip: LINUX ? "Installs Cloudflare's cloudflare-warp package from Cloudflare's own repository. Asks for your password."
      : `Downloads Cloudflare's WARP installer (about ${WARP_MB} MB) and starts it` },
  getAgain: { id: "get-warp", title: "Try again", primary: true },
  connect: { id: "warp-connect", title: "Turn WARP on", primary: true },
  connectAgain: { id: "warp-connect", title: "Try again", primary: true },
  openWarp: { id: "open-warp", title: "Open WARP", primary: true },
  setupWarp: { id: "setup-warp", title: "Set up WARP", primary: true, tip: `Opens a terminal running ${SETUP_CMD}` },
  ok: { id: "dismiss", title: "OK", primary: true },
};
const secondary = (b) => ({ ...b, primary: false });

/** After the one-time hotspot step: the controller turns WARP on by itself (its automatic search). */
const BACK_TO_WIFI = "Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two.";

const HOTSPOT_STEPS = [
  "Turn on your phone's hotspot and connect this computer to it.",
  "Click Turn WARP on below. Wait until this card says “Done. WARP is set up.”",
  BACK_TO_WIFI,
];

/** The hero: orb look, headline, body, switch, and the card below them. */
function warpView(s) {
  const w = s.warp, st = w.status, a = w.activity, p = w.problem;
  const sw = (on, disabled, locked = false) => ({ on, disabled, locked });
  const jobSwitch = () => sw(warpOn(s), true, true);
  const live = liveOf(a);

  if (!w.installed) return missingView(s);

  // "Done" wins over everything else, while the job that got there goes on and while Splitwire
  // then turns WARP on by itself. The orb follows WARP's real status: green only when it's on.
  if (w.notice === "setup_done") {
    const up = st === "Connected" && !a;
    return { orb: up ? "on" : (a || st === "Connecting") ? "busy" : "off", icon: up ? ICON.cloudCheck : ICON.cloud,
      tone: "good", head: "Done. WARP is set up.",
      sub: "Go back to your usual Wi-Fi now. You don't need to wait here.",
      sw: a ? jobSwitch() : sw(warpOn(s), false),
      card: { steps: ["Connect this computer to your usual Wi-Fi.",
        "WARP turns on by itself. On a network that blocks WARP this takes a minute or two."],
        buttons: [B.ok] },
      // No Stop here: stopping would leave WARP off, against what this card says. No time left
      // either: step 2 already says how long it takes.
      live: a ? { ...liveOf(a, a.kind === "trying" && a.i > 0 ? `Connecting… Trying other addresses: ${a.i} of ${a.n}.` : activityLine(a)), stop: false } : null };
  }
  if (step(s) === "stopping") return { orb: "busy", icon: ICON.cloud, head: "Stopping…", sub: "WARP will stay off.", sw: sw(false, true) };
  if (step(s) === "turning_off") return { orb: "busy", icon: ICON.cloud, head: "Turning off…", sub: "", sw: sw(false, true) };
  if (!a && !w.loaded) return { orb: "off", icon: ICON.cloud, head: "Checking WARP…", sub: "One moment.", sw: sw(false, true) };
  if (!a && st == null) {
    if (LINUX) {
      return { orb: "error", icon: ICON.cloudBang, head: "WARP isn't responding",
        sub: "Cloudflare WARP's service isn't running, or doesn't answer. This card updates by itself.", sw: sw(false, true),
        card: { steps: [{ text: "Open a terminal and type:", cmd: "sudo systemctl enable --now warp-svc" }, "Wait a few seconds.", "Still here? Restart your computer."] } };
    }
    return { orb: "error", icon: ICON.cloudBang, head: "WARP isn't responding",
      sub: "The Cloudflare WARP app isn't running, or doesn't answer. This card updates by itself.", sw: sw(false, true),
      card: { steps: ["Open the Cloudflare WARP app (Start menu).", "Wait a few seconds.", "Still here? Restart your computer."],
        buttons: [B.openWarp] } };
  }

  // WARP's own setup (its terms) isn't done: the hotspot step can't work before it, so this
  // card comes first.
  if (!a && p && p.kind === "not_set_up") return problemView(s, p);
  if (!a && /registration/i.test(st) && st !== "Disconnected") return notSetUpView(s, st);

  // The one-time hotspot card stays until it's done, also while the job it started runs. It
  // replaces "WARP is off", not "WARP is on" (connected some other way, the next job checks).
  if (w.needs_hotspot && (a || st !== "Connected")) {
    const again = w.needs_hotspot_failures >= 3
      ? "Already on your phone's hotspot? Some mobile networks block this step too. Try another network, like a friend's hotspot or home Wi-Fi." : "";
    return { orb: a ? "busy" : "error", icon: ICON.cloudBang, head: "One-time setup: use your phone's hotspot",
      sub: "This network blocks a step WARP needs to finish its setup. Do it once on your phone's hotspot. It takes a few seconds.",
      sw: a ? jobSwitch() : sw(warpOn(s), false),
      card: { note: again, pic: "wide", steps: HOTSPOT_STEPS, current: a ? 1 : -1, liveAt: a ? 1 : -1,
        buttons: a ? [] : [B.connect],
        more: { text: "WARP must get one thing from Cloudflare's servers before it can connect on this network, and this network blocks those servers. On your phone's hotspot it takes a few seconds. You only do this once.",
          detail: w.hotspot_detail } },
      live: a ? liveOf(a, activityLine(a)) : null };
  }

  if (a) {
    const setup = SETUP_STEPS.has(a.kind);
    const head = setup ? "Finishing WARP's setup…" : a.kind === "route" ? "Looking for a faster route…" : "Connecting…";
    return { orb: "busy", icon: ICON.cloud, head,
      sub: activityText(a), sw: jobSwitch(), live };
  }

  if (p) return problemView(s, p);

  // Only while WARP is really on (no job runs here). Back on the usual Wi-Fi the notice may stay
  // while Splitwire turns WARP on by itself; the cards below then show the real status.
  if (w.notice === "on_after_hotspot" && st === "Connected") {
    return { orb: "on", icon: ICON.cloudCheck, tone: "good", head: "WARP is on",
      sub: "If you're on your phone's hotspot, you can go back to your usual Wi-Fi now. WARP turns on again by itself.",
      sw: sw(warpOn(s), false), card: { buttons: [B.ok] } };
  }
  if (st === "Connected") {
    if (w.full_tunnel) return { orb: "on", icon: ICON.cloudCheck, head: "WARP is on", sub: "Blocked sites and apps should work now.", sw: sw(true, false) };
    if (LINUX) {
      return { orb: "partly", icon: ICON.cloud, tip: w.mode ? `Mode: ${w.mode}` : "", head: "WARP is on, but only partly",
        sub: "Cloudflare WARP is in a mode that doesn't carry all your internet, so blocked sites may stay blocked.",
        sw: sw(true, false),
        card: { steps: [{ text: "Open a terminal and type:", cmd: "warp-cli mode warp" }, "Come back here. This card updates by itself."] } };
    }
    return { orb: "partly", icon: ICON.cloud, tip: w.mode ? `Mode: ${w.mode}` : "", head: "WARP is on, but only partly",
      sub: "The Cloudflare WARP app is in a mode that doesn't carry all your internet, so blocked sites may stay blocked.",
      sw: sw(true, false),
      card: { steps: ["Open the Cloudflare WARP app.", "In its settings, choose the mode named WARP, not “1.1.1.1” only.", "Come back here. This card updates by itself."],
        buttons: [B.openWarp] } };
  }
  if (st === "Connecting") {
    return { orb: "busy", icon: ICON.cloud, head: "WARP is trying to connect",
      sub: "If it doesn't get through soon, Splitwire looks for another address by itself. You can also start that now.",
      sw: sw(true, false), live: { bar: "moving", stop: false, text: "" },
      card: { buttons: [{ id: "warp-find", title: "Try other addresses", link: true,
        tip: `Looks for an address this network lets through. Up to ${plural(minutes(w.search_s), "minute")}.` }] } };
  }
  if (/registration/i.test(st) && st !== "Disconnected") return notSetUpView(s, st);
  return { orb: "off", icon: ICON.cloud, head: "WARP is off",
    sub: "Turn it on to open sites and apps this network blocks." + (bypassOn(s) ? " The bypass is on for websites blocked by name." : ""),
    sw: sw(false, false) };
}

/** WARP isn't installed: get it (W01-W05). */
function missingView(s) {
  if (LINUX) return missingViewLinux(s);
  const w = s.warp, p = w.problem;
  const base = { orb: "missing", icon: ICON.cloudSlash, sw: null };
  if (w.get === "downloading") {
    const label = w.get_mb <= WARP_MB ? `Downloading… ${w.get_mb} of ${WARP_MB} MB` : `Downloading… ${w.get_mb} MB`;
    return { ...base, head: "Downloading Cloudflare WARP…",
      sub: "The installer opens by itself when it's done. You can close this panel. If the download stops moving for a minute, this network may block Cloudflare.",
      card: { note: w.hotspot_trip ? "Stay on your phone's hotspot until WARP is on." : "",
        buttons: [{ id: "get-warp", title: label, primary: true, wide: true, disabled: true }] } };
  }
  if (w.get === "installing") {
    return { ...base, head: "Install Cloudflare WARP", sub: "Splitwire notices by itself when WARP is ready.",
      card: { note: "Can't see Cloudflare's installer? Click its icon on the taskbar.", steps: [
        `Finish Cloudflare's installer. When it asks ${ALLOW}, click Yes.`,
        "Open the Cloudflare WARP app and accept its terms. (The Start menu, or the cloud icon next to the clock.)",
        "Come back here and turn WARP on. Wait until it says “WARP is on”.",
        "If step 2 or 3 doesn't work on this network, do them once on your phone's hotspot.",
      ], buttons: [] } };
  }
  if (p && p.kind === "download_blocked") {
    return { ...base, orb: "error", icon: ICON.cloudBang, head: "WARP didn't download",
      sub: p.sign_in
        ? "This network sent a sign-in or block page instead of WARP. If this Wi-Fi has a sign-in page, sign in first and click Try again. Otherwise, use your phone's hotspot."
        : "This network may block Cloudflare. You only need to do this once: use your phone's hotspot for the download, and stay on it until WARP is on.",
      card: { pic: "wide", steps: [
        "Turn on your phone's hotspot and connect this computer to it.",
        `Click Try again. The download uses about ${WARP_MB} MB of phone data.`,
        "Still on the hotspot: install WARP, open the Cloudflare WARP app and accept its terms, then turn WARP on here. Wait until it says “WARP is on” or “Done. WARP is set up.”",
        BACK_TO_WIFI,
      ], buttons: [B.getAgain],
      more: { text: `Splitwire downloads WARP from Cloudflare. This network blocks Cloudflare, or wants you to sign in first. A phone hotspot is a different network, so the download works there. You can also download WARP from ${WARP_PAGE}.`,
        detail: p.detail } } };
  }
  if (p && p.kind === "install_failed") {
    const busy = p.code === 1618;
    return { ...base, orb: "error", icon: ICON.cloudBang, head: "Cloudflare's installer didn't finish",
      sub: busy ? "Another installation is running. Wait until it finishes, then click Try again." : "It was closed, or Windows didn't allow it.",
      card: { steps: busy ? [] : ["Click Try again.", `When Windows asks ${ALLOW}, click Yes.`],
        buttons: [B.getAgain],
        more: { text: `You can also download WARP from ${WARP_PAGE}.`,
          detail: p.code == null ? "The installer couldn't start." : `Exit code ${p.code}` } } };
  }
  return { ...base, head: "Get Cloudflare WARP first",
    sub: `WARP is a free app from Cloudflare. Splitwire turns it on for you and finds a way past the block. The download is about ${WARP_MB} MB. The bypass below works without it.`,
    card: { buttons: [B.getWarp] } };
}

/** Linux: WARP isn't installed. "Get Cloudflare WARP" runs get-warp.sh as root through pkexec,
 * which adds Cloudflare's package repository and installs cloudflare-warp. */
function missingViewLinux(s) {
  const w = s.warp, p = w.problem;
  const base = { orb: "missing", icon: ICON.cloudSlash, sw: null };
  const afterwards = "Then click Set up WARP here and accept Cloudflare's terms.";
  if (w.get !== "idle") {
    return { ...base, head: "Installing Cloudflare WARP…",
      sub: "Enter your password in the window that asks for it. Installing takes a minute or two. You can close this panel.",
      card: { note: w.hotspot_trip ? "Stay on your phone's hotspot until WARP is on." : "Can't see the password window? It may be behind this one.",
        buttons: [{ id: "get-warp", title: "Installing…", primary: true, wide: true, disabled: true }] } };
  }
  if (p && p.kind === "download_blocked") {
    return { ...base, orb: "error", icon: ICON.cloudBang, head: "WARP didn't install",
      sub: "This network may block Cloudflare's package server. You only need to do this once: use your phone's hotspot, and stay on it until WARP is on.",
      card: { pic: "wide", steps: [
        "Turn on your phone's hotspot and connect this computer to it.",
        "Click Try again and enter your password.",
        `Still on the hotspot: click Set up WARP and accept Cloudflare's terms, then turn WARP on here. Wait until it says “WARP is on” or “Done. WARP is set up.”`,
        BACK_TO_WIFI,
      ], buttons: [B.getAgain],
      more: { text: `Splitwire installs WARP from Cloudflare's package server (pkg.cloudflareclient.com). This network blocks it. A phone hotspot is a different network, so it works there. You can also follow the steps on ${WARP_PAGE}.`,
        detail: p.detail } } };
  }
  if (p && p.kind === "install_failed") {
    const c = p.code;
    if (c === 1618) {
      return { ...base, orb: "error", icon: ICON.cloudBang, head: "Another installation is running",
        sub: "Wait until it finishes (Software Updates, say), then click Try again.", card: { buttons: [B.getAgain] } };
    }
    if (c === 127) {
      return { ...base, orb: "error", icon: ICON.cloudBang, head: "Splitwire couldn't ask for your password",
        sub: "This desktop has no password window for apps. Install WARP in a terminal instead.",
        card: { steps: [{ text: "Open a terminal and type:", cmd: GET_WARP_CMD }, "Enter your password when it asks.", afterwards],
          buttons: [B.getAgain], more: { text: "The command runs the same script as this button, from Splitwire's GitHub page.", detail: "pkexec exit code 127" } } };
    }
    if (c === 10 || c === 11) {
      return { ...base, orb: "error", icon: ICON.cloudBang, head: "Cloudflare doesn't package WARP for this Linux",
        sub: c === 10 ? "Cloudflare makes WARP for Ubuntu, Debian, Fedora and RHEL. This Linux uses another package manager."
          : "Cloudflare has no WARP package for this release yet.",
        card: { steps: [`See ${WARP_PAGE} for other ways to get WARP (on Arch Linux: the cloudflare-warp-bin package in the AUR).`,
          "Once warp-cli works, Splitwire notices by itself."],
          more: { text: "The bypass below works without WARP.", detail: `get-warp.sh exit code ${c}` } } };
    }
    return { ...base, orb: "error", icon: ICON.cloudBang, head: "Cloudflare WARP didn't install",
      sub: "Click Try again. If it fails again, the log says why.",
      card: { buttons: [B.getAgain],
        more: { text: `You can also install it in a terminal: ${GET_WARP_CMD}`, detail: c == null ? "The installer couldn't start." : `Exit code ${c}` } } };
  }
  return { ...base, head: "Get Cloudflare WARP first",
    sub: "WARP is free from Cloudflare. Splitwire installs it from Cloudflare's own package server (your computer asks for your password), then turns it on for you. The bypass below works without it.",
    card: { buttons: [B.getWarp] } };
}

/** W08: WARP's own setup (its terms) isn't done. */
function notSetUpView(s, detail) {
  if (LINUX) {
    return { orb: "error", icon: ICON.cloudBang, head: "Finish WARP's setup first",
      sub: "WARP needs a one-time setup: you accept Cloudflare's terms in a terminal.",
      sw: { on: false, disabled: false },
      card: { steps: [
        noTerminal ? { text: "No terminal app opened. Open one yourself and type:", cmd: SETUP_CMD } : "Click Set up WARP. A terminal opens.",
        "Read Cloudflare's terms and type y to accept them. Then close the terminal.",
        "Come back here and turn WARP on. Wait until it says “WARP is on”.",
        "If step 2 fails on this network: connect to your phone's hotspot, do steps 1 to 3 there, then go back to your usual Wi-Fi.",
      ], picSmall: 3, buttons: [B.setupWarp, secondary(B.connectAgain)],
      more: { text: `WARP must register with Cloudflare once, and you accept Cloudflare's terms when it does. That step needs Cloudflare's servers, which some networks block. The terminal runs: ${SETUP_CMD}`, detail } } };
  }
  return { orb: "error", icon: ICON.cloudBang, head: "Finish WARP's setup first", sub: "WARP needs a one-time setup in its own app.",
    sw: { on: false, disabled: false },
    card: { steps: [
      "Open the Cloudflare WARP app and accept its terms.",
      "Come back here and turn WARP on. Wait until it says “WARP is on”.",
      "If the WARP app can't finish its setup on this network: connect to your phone's hotspot, do steps 1 and 2 there, then go back to your usual Wi-Fi.",
    ], picSmall: 2, buttons: [B.openWarp, secondary(B.connectAgain)],
    more: { text: "The Cloudflare WARP app must accept its terms once before it can connect. That step needs Cloudflare's servers, which some networks block.", detail } } };
}

/** The last WARP action didn't work (W08, W09, W19-W22). */
function problemView(s, p) {
  const w = s.warp;
  const off = { on: warpOn(s), disabled: false };
  const err = { orb: "error", icon: ICON.cloudBang, sw: off };
  switch (p.kind) {
    case "not_set_up": return notSetUpView(s, p.detail);
    case "no_address": {
      const tried = p.tried === 1 ? "1 address" : `${p.tried} addresses`;
      const buttons = [B.connectAgain];
      if (!bypassOn(s)) buttons.push({ id: "bypass-on", title: "Turn on the bypass", primary: false });
      const hopeless = p.in_a_row >= 3;
      return { ...err, head: "WARP couldn't get through on this network",
        sub: `Splitwire tried ${tried} and none got through. ` +
          (hopeless ? "This network seems to block WARP completely." : "On some networks it works on the 2nd or 3rd try."),
        // After 3 in a row, another wait isn't the first thing to suggest.
        card: { steps: hopeless ? [
          bypassOn(s) ? "The bypass is on. It opens many websites this network blocks by name, but not apps or games."
            : "Turn on the bypass. It opens many websites this network blocks by name, but not apps or games.",
          "Or use another network, like your phone's hotspot.",
          `Or click Try again. It can take ${upTo(w.connect_s)}.`,
        ] : [
          `Click Try again. It can take ${upTo(w.connect_s)}.`,
          bypassOn(s) ? "Still blocked? The bypass is on. It opens many websites this network blocks by name, but not apps or games."
            : "Still blocked? Turn on the bypass. It opens many websites this network blocks by name, but not apps or games.",
          "Or use another network, like your phone's hotspot.",
        ], buttons } };
    }
    case "reconnect_failed":
      return { ...err, head: "WARP didn't come back on",
        sub: "Splitwire was finishing WARP's setup, and WARP didn't reconnect. Turn it on again.", card: { buttons: [B.connect] } };
    case "route_failed":
      return { ...err, head: "WARP didn't come back on",
        sub: "Splitwire reconnected WARP to find a faster route, and WARP didn't reconnect. Turn it on again.", card: { buttons: [B.connect] } };
    case "keeps_other_setting":
      return { ...err, head: "Cloudflare WARP needs an update",
        sub: "Cloudflare WARP keeps connecting in a way this network blocks, so other addresses won't help.",
        card: { steps: [
          "Update Cloudflare WARP to the newest version, then click Try again.",
          "Turning WARP on once on your phone's hotspot may also help.",
          "Or turn on the bypass for websites, or use another network.",
        ], buttons: [B.connectAgain],
        more: { text: "Splitwire asks WARP to connect in a way this network lets through. This version of WARP keeps connecting the other way.",
          detail: p.version ? `WARP version ${p.version}` : null } } };
    case "disconnect_failed":
      if (LINUX) return { ...err, head: "WARP didn't turn off", sub: "Turn it off in a terminal.", card: { steps: [{ text: "Open a terminal and type:", cmd: "warp-cli disconnect" }] } };
      return { ...err, head: "WARP didn't turn off", sub: "Open the Cloudflare WARP app and turn it off there.", card: { buttons: [B.openWarp] } };
    default: // "refused", and anything newer than this page
      if (LINUX) {
        return { ...err, head: "WARP didn't turn on",
          sub: "Cloudflare WARP didn't start the connection. Try again; the technical details below have WARP's own words.",
          card: { buttons: [B.connectAgain],
            more: p.detail ? { text: "Splitwire asked Cloudflare WARP (warp-cli connect) to turn on, and it said no.", detail: p.detail } : null } };
      }
      return { ...err, head: "WARP didn't turn on",
        sub: "The Cloudflare WARP app didn't start the connection. Open it and check whether it shows a message, then try again.",
        card: { buttons: [B.connectAgain, secondary(B.openWarp)],
          more: p.detail ? { text: "Splitwire asked the Cloudflare WARP app to turn on, and the app said no.", detail: p.detail } : null } };
  }
}

// ---------- The bypass card ----------

/** The bypass card: status light and one line. */
function bypassView(s) {
  const n = s.results.length, pass = passCount(s);
  const ours = s.check_path === "bypass";
  switch (kind(s)) {
    case "off": return { dot: "", line: "Off · for websites blocked by name" };
    case "starting": return { dot: "pending", line: "Turning on…" };
    case "stopping": return { dot: "pending", line: "Turning off…" };
    case "failed": return { dot: "red", line: "Stopped" };
    default:
      if (!ours || n === 0) return { dot: "green", line: s.only_routed ? "On for your chosen sites" : "On for all websites" };
      return { dot: pass === n ? "green" : pass === 0 ? "red" : "amber", line: `On · ${pass} of ${n} test sites open` };
  }
}

/** W27: the bypass stopped (Phase::Failed). The raw reason only under Technical details. */
function bypassFailedCard(s) {
  const blocked = LINUX
    ? " Part of Splitwire (ciadpi) is missing or can't run. Install Splitwire again."
    : " Your antivirus may have removed or blocked part of Splitwire. See “Your antivirus blocks Splitwire” in README-Windows.txt.";
  const body = "Your normal internet settings are back. Click Try again." + (s.ciadpi_blocked ? blocked : "");
  return { title: "The bypass stopped", body, buttons: [{ id: "retry", title: "Try again", primary: true }],
    more: { text: "", detail: s.phase.message || "" } };
}

// ---------- Test sites ----------

/** The sites card's summary chip. */
function summary(s) {
  const n = s.results.length, pass = passCount(s);
  if (!s.check_path) return { text: waiting(s) ? "Waiting…" : "Off", tint: "" };
  if (n === 0) return { text: s.checking ? "Checking…" : "Not checked", tint: "" };
  return { text: `${pass} of ${n} open`, tint: pass === n ? "green" : pass === 0 ? "red" : "amber" };
}

/** Nothing to check through yet, but something is turning on. */
function waiting(s) {
  const w = s.warp, st = step(s);
  return kind(s) === "starting" || (!!w.job && w.job !== "disconnect" && st !== "stopping") || (!w.activity && w.status === "Connecting");
}

/** Why the sites aren't checked. */
function hint(s) {
  const w = s.warp;
  if (waiting(s)) return "Checked once WARP or the bypass is on.";
  if (!w.activity && w.status === "Connected" && !w.full_tunnel) return "WARP is only partly on, so test sites aren't checked through it.";
  return "Turn WARP or the bypass on to check these.";
}

function ago(t) {
  const s = Math.floor(Date.now() / 1000 - t);
  if (s < 20) return "just now";
  if (s < 60) return `${Math.floor(s / 10) * 10} s ago`;
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  return `${Math.floor(s / 3600)} h ago`;
}

/** Open or Blocked only ("unreachable" is blocked too); the reason goes in the tooltip. */
const VERDICT = {
  pass: { dot: "green", label: "Open" },
  blocked: { dot: "red", label: "Blocked" },
  unreachable: { dot: "red", label: "Blocked" },
};

/** The probe's detail (core/src/probe.rs, unchanged) in plain words, for the row tooltip. */
function reason(r) {
  switch (r.detail) {
    case "connection reset after the TLS hello": return "connection cut";
    case "no answer (timed out)": return "no answer";
    case "empty reply": return "connection cut";
    case "DNS lookup failed": return "name not found";
    case "could not connect":
    case "proxy could not connect (IP block or no network)": return "couldn't connect";
    case "the check failed": return "the check failed";
    default: return "no answer";
  }
}

// ---------- Small DOM helpers ----------

/** Sets text with the slide: old up and out, new up and in. No motion the first time. */
function swapText(el, text) {
  if (el.dataset.text === text) return;
  const first = el.dataset.text === undefined;
  el.dataset.text = text;
  el.hidden = !text;
  const span = document.createElement("span");
  span.className = "swap";
  span.textContent = text;
  if (first || still()) { el.replaceChildren(span); return; }
  for (const old of el.querySelectorAll(".swap:not(.out)")) {
    old.classList.add("out");
    old.setAttribute("aria-hidden", "true");
    setTimeout(() => old.remove(), 260);
  }
  span.classList.add("in");
  el.appendChild(span);
  void span.offsetWidth; // start from .in
  span.classList.remove("in");
}

function setHtml(el, html) {
  if (el.dataset.html !== html) { el.dataset.html = html; el.innerHTML = html; }
}

function banner(color, icon, text) {
  return `<div class="banner ${color}">${icon}<div class="text">${esc(text)}</div></div>`;
}

function node(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

/** The hotspot picture, light and dark (the theme can be forced, so not a media query). */
function picture(size) {
  const box = node("div", `pic ${size}`);
  for (const theme of ["light", "dark"]) {
    const img = node("img", theme);
    img.src = `img/hotspot-once-${theme}.png`;
    img.alt = theme === "light" ? "A laptop joins a phone's hotspot, and reaches Cloudflare through the phone." : "";
    img.draggable = false;
    box.append(img);
  }
  return box;
}

function buttonFor(b) {
  const el = node("button", b.link ? "link" : `btn${b.primary ? " primary" : ""}${b.wide ? " wide" : ""}`, b.title);
  el.dataset.action = b.id;
  if (b.tip) el.title = b.tip;
  if (b.disabled) el.disabled = true;
  return el;
}

/** "What does this mean?": local text only (never a link), then the raw reason in grey. */
function moreFor(m) {
  const d = node("details", "more");
  const sum = node("summary");
  sum.append(node("span", null, "What does this mean?"));
  sum.insertAdjacentHTML("beforeend", ICON.chevron);
  d.append(sum);
  if (m.text) d.append(node("p", null, m.text));
  if (m.detail) d.append(node("p", "tech", `Technical details: ${m.detail}`));
  return d;
}

/** A command to type in a terminal: selectable in one go, with a Copy button. */
function commandBlock(cmd) {
  const box = node("div", "cmd");
  const code = node("code", null, cmd);
  const copy = node("button", "link copy", "Copy");
  copy.type = "button";
  copy.addEventListener("click", (e) => {
    e.stopPropagation();
    const done = () => { copy.textContent = "Copied"; setTimeout(() => { copy.textContent = "Copy"; }, 1500); };
    const fallback = () => {
      const r = document.createRange();
      r.selectNodeContents(code);
      const sel = window.getSelection();
      sel.removeAllRanges();
      sel.addRange(r);
      if (document.execCommand("copy")) done();
    };
    if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(cmd).then(done, fallback);
    else fallback();
  });
  box.append(code, copy);
  return box;
}

/**
 * Builds a card body with DOM nodes (text is never parsed as HTML): note, picture, numbered
 * steps, buttons, expander. Returns the element the live block goes in, if any.
 */
function buildCard(box, c) {
  box.replaceChildren();
  let liveHome = null;
  if (c.note) box.append(node("p", "card-note", c.note));
  if (c.pic === "wide") box.append(picture("wide"));
  if (c.steps && c.steps.length) {
    const ol = node("ol", "steps");
    c.steps.forEach((st, i) => {
      const li = node("li", i === c.current ? "current" : "");
      if (c.picSmall === i) { li.classList.add("with-pic"); li.append(picture("small")); }
      // A step is its text, or { text, cmd }: a command to type, shown so it can be copied.
      const t = typeof st === "string" ? st : st.text;
      const text = node("div", "step-text", t);
      if (st.cmd) text.append(commandBlock(st.cmd));
      li.append(text);
      if (c.liveAt === i) liveHome = li;
      ol.append(li);
    });
    box.append(ol);
  }
  if (c.buttons && c.buttons.length) {
    const row = node("div", "card-actions");
    for (const b of c.buttons.slice(0, 2)) row.append(buttonFor(b));
    box.append(row);
  }
  if (c.more && (c.more.text || c.more.detail)) box.append(moreFor(c.more));
  return liveHome;
}

// ---------- Rendering ----------

/** The progress block, kept by reference: it moves between the hero and the card. */
const LIVE = { el: $("warp-live"), text: $("live-text"), bar: $("live-bar"), stop: $("warp-stop") };

function renderHero(s) {
  const v = warpView(s);
  const orb = $("orb");
  const orbKey = v.orb + "|" + v.icon;
  if (orb.dataset.key !== orbKey) {
    const wasOn = orb.classList.contains("on");
    orb.dataset.key = orbKey;
    orb.className = `orb ${v.orb}`;
    $("orb-glyph").innerHTML = v.icon;
    if (v.orb === "on" && !wasOn && orb.dataset.seen && !still()) {
      orb.classList.add("pop");
      setTimeout(() => orb.classList.remove("pop"), 650);
    }
    orb.dataset.seen = "1";
  }
  orb.title = v.tip || "";
  $("hero").classList.toggle("good", v.tone === "good");
  $("headline").classList.toggle("long", v.head.length > 24);
  swapText($("headline"), v.head);
  swapText($("subline"), v.sub || "");

  const sw = $("warp-switch");
  sw.hidden = !v.sw;
  if (v.sw) {
    sw.setAttribute("aria-checked", String(v.sw.on));
    sw.disabled = v.sw.disabled;
    sw.classList.toggle("locked", !!v.sw.locked);
    sw.title = v.sw.locked
      ? (STOPPABLE.has(step(s)) ? "Locked while Splitwire connects. To give up, click Stop." : "Locked until Splitwire is done.")
      : "Turn WARP on or off (Ctrl+T)";
  }

  // The card is rebuilt only when what it shows changes, so an open expander stays open
  // through the status polls; the live block (bar, line, Stop) updates in place.
  const box = $("warp-card");
  const key = JSON.stringify(v.card || null);
  if (box.dataset.key !== key) {
    box.dataset.key = key;
    $("live-slot").append(LIVE.el); // out of the card before it is rebuilt
    const home = v.card ? buildCard(box, v.card) : (box.replaceChildren(), null);
    box.dataset.liveInCard = home ? "1" : "";
    if (home) home.append(LIVE.el);
  }
  renderLive(v.live, box.dataset.liveInCard === "1");
}

function renderLive(l, inCard) {
  if (!inCard && LIVE.el.parentElement !== $("live-slot")) $("live-slot").append(LIVE.el);
  LIVE.el.hidden = !l;
  if (!l) return;
  if (LIVE.text.textContent !== l.text) LIVE.text.textContent = l.text;
  LIVE.bar.classList.toggle("moving", l.bar === "moving");
  if (l.bar !== "moving") LIVE.bar.style.setProperty("--p", `${Math.round(Math.max(0.04, l.bar) * 100)}%`);
  LIVE.stop.hidden = !l.stop;
}

function renderBypass(s) {
  const v = bypassView(s);
  const dot = $("bypass-dot");
  const cls = `dot ${v.dot}`.trim();
  if (dot.className !== cls) dot.className = cls;
  swapText($("bypass-line"), v.line);
  const busy = $("busy");
  busy.hidden = !s.busy;
  if (s.busy && !busy.firstChild) busy.innerHTML = ring();
  const sw = $("bypass-switch");
  sw.setAttribute("aria-checked", String(bypassOn(s)));
  sw.disabled = s.busy;

  const box = $("banners");
  const failed = kind(s) === "failed" ? bypassFailedCard(s) : null;
  const note = s.note && kind(s) === "on" ? s.note : "";
  const key = JSON.stringify([failed, note]);
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.replaceChildren();
  if (failed) {
    const c = node("div", "problem");
    c.append(node("div", "problem-title", failed.title), node("div", "problem-body", failed.body));
    const row = node("div", "card-actions");
    for (const b of failed.buttons) row.append(buttonFor(b));
    c.append(row);
    if (failed.more.detail) c.append(moreFor(failed.more));
    box.append(c);
  }
  if (note) box.insertAdjacentHTML("beforeend", banner("amber", ICON.info, note));
}

function row(host, result, pending, i) {
  let dot = "", cls = "row", verdict = "", title = host;
  if (result) {
    const v = VERDICT[result.verdict] || VERDICT.blocked;
    dot = v.dot;
    title = result.verdict === "pass" ? `${host}: Open` : `${host}: Blocked (${reason(result)})`;
    verdict = `<span class="verdict${result.verdict === "pass" ? "" : ` bad c-${v.dot}`}">${v.label}</span>`;
  } else {
    dot = pending ? "pending" : "";
    cls += " muted";
  }
  return `<div class="${cls}" style="--i:${i}" title="${esc(title)}"><span class="dot ${dot}"></span>` +
    `<span class="host">${esc(host)}</span>${verdict}</div>`;
}

function renderSites(s) {
  const sum = summary(s);
  const chip = $("summary");
  const chipCls = `chip ${sum.tint}`.trim();
  if (chip.className !== chipCls) chip.className = chipCls;
  if (chip.textContent !== sum.text) chip.textContent = sum.text;

  let html;
  if (s.results.length === 0) {
    const pending = !!s.check_path || kind(s) === "starting";
    html = s.sites.map((h, i) => row(h, null, pending && s.checking, i)).join("");
  } else {
    html = s.results.map((r, i) => row(r.host, r, false, i)).join("");
  }
  if (html !== lastRows) {
    lastRows = html;
    const list = $("site-list");
    list.innerHTML = html;
    if (sitesOpen && !still()) for (const r of list.children) r.classList.add("enter");
  }

  $("hint").hidden = !!s.check_path;
  if (!s.check_path) $("hint").textContent = hint(s);
  renderVia();
  const checking = $("check-busy");
  checking.hidden = !s.checking;
  if (s.checking && !checking.firstChild) checking.innerHTML = ring("small");
  const refresh = $("refresh");
  refresh.hidden = s.checking;
  refresh.disabled = !s.check_path;
}

function renderVia() {
  const el = $("via");
  if (!S || !S.check_path) { el.textContent = ""; return; }
  const path = S.check_path === "bypass" ? "the bypass" : "WARP";
  el.textContent = S.last_check ? `Checked through ${path} · ${ago(S.last_check)}` : `Checked through ${path}`;
  el.title = S.last_check ? "Last checked " + new Date(S.last_check * 1000).toLocaleTimeString() : "";
}

/**
 * "Splitwire 0.4.0 is out": how to update (the install command again), what's new, and a
 * close button that hides it until the next release.
 */
function renderUpdate(s) {
  const box = $("update");
  const u = s.update;
  const key = u ? JSON.stringify(u) : "";
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.hidden = !u;
  box.replaceChildren();
  if (!u) return;
  const head = node("div", "update-head");
  const badge = node("span", "update-badge");
  badge.innerHTML = ICON.download;
  const close = node("button", "icon-btn update-close");
  close.dataset.action = "dismiss-update";
  close.title = "Hide until the next version";
  close.setAttribute("aria-label", close.title);
  close.innerHTML = ICON.close;
  head.append(badge, node("div", "update-title", `Splitwire ${u.version} is out`), close);
  box.append(head);
  const where = CFG.platform === "linux" ? "a terminal" : "PowerShell";
  box.append(node("p", "update-text", `To update, run the install command again in ${where}:`), commandBlock(u.command));
  const row = node("div", "update-actions");
  const link = node("button", "link", "What's new");
  link.dataset.action = "open-release";
  link.title = "Opens the release on GitHub";
  link.insertAdjacentHTML("beforeend", ICON.arrowUpRight);
  row.append(link);
  box.append(row);
}

function render(s) {
  S = s;
  renderUpdate(s);
  renderHero(s);
  renderBypass(s);
  renderSites(s);
  measure();
}

// ---------- Sites card: expand / collapse ----------

function setSitesOpen(open, animate = true) {
  if (open === sitesOpen) return;
  sitesOpen = open;
  const card = $("sites"), body = $("sites-body");
  $("sites-head").setAttribute("aria-expanded", String(open));
  const gen = ++sitesAnim;
  if (!animate || still()) {
    card.classList.toggle("open", open);
    body.style.height = "";
    lockHeight = 0;
    measure();
    return;
  }
  const from = body.getBoundingClientRect().height;
  const rootNow = $("root").getBoundingClientRect().height;
  card.classList.toggle("open", open);
  body.style.height = "";
  const to = open ? body.scrollHeight : 0;
  // The window takes the larger of the two heights for the whole animation (anchored at the
  // bottom, the content moves up into it), then fits again.
  lockHeight = Math.ceil(rootNow + Math.max(0, to - from));
  measure();
  body.style.height = `${from}px`;
  void body.offsetHeight;
  body.style.height = `${to}px`;
  if (open) for (const r of $("site-list").children) r.classList.add("enter");
  let done = false;
  const finish = () => {
    if (done) return;
    done = true;
    body.removeEventListener("transitionend", onEnd);
    if (gen !== sitesAnim) return; // a newer toggle owns the height and the lock
    body.style.height = "";
    lockHeight = 0;
    measure();
  };
  const onEnd = (e) => { if (e.target === body && e.propertyName === "height") finish(); };
  body.addEventListener("transitionend", onEnd);
  setTimeout(finish, 600);
}

/** Tells the backend the content height so the window fits it (and stays above the tray). */
function measure() {
  const h = Math.max(lockHeight, Math.ceil($("root").getBoundingClientRect().height));
  if (h > 0 && h !== lastHeight) {
    lastHeight = h;
    invoke("resize_panel", { height: h }).catch(console.error);
  }
}

// ---------- Actions ----------

const ACTIONS = {
  retry: () => send("set_on", true),
  "bypass-on": () => send("set_on", true),
  "warp-connect": () => send("warp_connect"),
  "warp-find": () => send("warp_find"),
  "warp-stop": () => send("warp_stop"),
  dismiss: () => send("dismiss_notice"),
  "get-warp": () => invoke("get_warp"),
  "open-warp": () => invoke("open_warp_app").catch(console.error),
  "setup-warp": () => invoke("open_warp_setup").then((opened) => {
    noTerminal = !opened;
    if (S) render(S);
  }).catch(console.error),
  help: () => invoke("open_help").catch(console.error),
  "dismiss-update": () => send("dismiss_update"),
  "open-release": () => invoke("open_release").catch(console.error),
  settings: () => invoke("open_settings"),
  log: () => invoke("show_log"),
  quit: () => invoke("quit"),
};

function toggleWarp() {
  if (!S || !S.warp.installed || $("warp-switch").disabled) return;
  const on = !warpOn(S);
  $("warp-switch").setAttribute("aria-checked", String(on)); // feels instant; the next state confirms
  send(on ? "warp_connect" : "warp_disconnect");
}

function toggleBypass() {
  if (!S || S.busy) return;
  const on = !bypassOn(S);
  $("bypass-switch").setAttribute("aria-checked", String(on));
  send("set_on", on);
}

function checkNow() {
  if (S && S.check_path && !S.checking) send("check_now");
}

document.addEventListener("click", (e) => {
  const b = e.target.closest("[data-action]");
  if (b && !b.disabled && ACTIONS[b.dataset.action]) ACTIONS[b.dataset.action]();
});
$("warp-switch").addEventListener("click", toggleWarp);
$("bypass-switch").addEventListener("click", toggleBypass);
$("refresh").addEventListener("click", checkNow);
$("sites-head").addEventListener("click", () => setSitesOpen(!sitesOpen));

document.addEventListener("keydown", (e) => {
  const ctrl = e.ctrlKey || e.metaKey;
  const k = e.key.toLowerCase();
  if (e.key === "Escape") { e.preventDefault(); invoke("hide_panel"); }
  else if (ctrl && k === "t") { e.preventDefault(); toggleWarp(); }
  else if (ctrl && k === "b") { e.preventDefault(); toggleBypass(); }
  else if (ctrl && k === "r") { e.preventDefault(); checkNow(); }
  else if (ctrl && k === ",") { e.preventDefault(); invoke("open_settings"); }
  else if (ctrl && k === "q") { e.preventDefault(); invoke("quit"); }
});

// ---------- Static bits ----------

(function statics() {
  const labels = {
    help: [ICON.help, "Help"], settings: [ICON.gear, "Settings…"], log: [ICON.doc, "Log"], quit: [ICON.power, "Quit"],
  };
  for (const b of document.querySelectorAll(".foot-btn")) {
    const [icon, text] = labels[b.dataset.action];
    b.innerHTML = `${icon}<span>${text}</span>`;
  }
  $("refresh").innerHTML = ICON.refresh;
  $("tray-note").hidden = !CFG.noTray;
  $("chevron").innerHTML = ICON.chevron;
})();

// ---------- Start ----------

(async function start() {
  // Screenshots show the sites card open, so the rows can be checked.
  if (CFG.screenshot) setSitesOpen(true, false);
  await listen("state", render);
  await listen("panel-shown", () => {
    renderVia();
    lastHeight = 0;
    measure();
    if (CFG.screenshot) {
      const theme = document.documentElement.classList.contains("dark") ? "dark" : "light";
      setTimeout(() => invoke("snap", { name: `panel-${CFG.demo}-${theme}` }).catch(console.error), 700);
    }
  });
  new ResizeObserver(measure).observe($("root"));
  setInterval(renderVia, 15000);
  try {
    render(await invoke("get_state"));
  } catch (e) {
    console.error(e);
    measure();
  }
})();
