//! `--demo <state>`: a fake backend for working on the UI (and the only mode on macOS).
//!
//! Sample states for the WARP-first panel: WARP on / off / connecting / not installed, the
//! bypass on / off / failed, mixed site results. Commands are simulated with short delays so
//! the switches, checks, WARP and Settings can be tried; checks follow the same path rule as
//! the controller (the bypass when on, else WARP when connected, else none).
//! Never calls into the controller, proxy, engine, log or settings code of splitwire-core
//! (most of it is unimplemented on macOS); only constants and plain types are used.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use splitwire_core::controller::{
    connect_seconds, Activity, CheckPath, Command, GetWarp, Notice, Phase, Problem, State, Step, WarpJob, WarpState,
};
use splitwire_core::probe::{SiteResult, Verdict};
use splitwire_core::settings::DEFAULT_FLAGS;

pub const STATES: &[&str] = &[
    "off", "starting", "on-mixed", "warp-on", "warp-connecting", "warp-trying", "warp-looking", "both-on",
    "warp-missing", "warp-downloading", "warp-download-hotspot", "warp-installing", "download-blocked", "download-signin",
    "install-failed", "install-busy", "install-no-password", "install-unsupported", "checking", "not-responding", "not-set-up", "setup-status", "refused",
    "warp-setup", "warp-reconnecting", "warp-route", "warp-restoring", "hotspot", "hotspot-again", "hotspot-running", "hotspot-setup",
    "hotspot-connected", "hotspot-not-set-up",
    "setup-done", "setup-done-on", "setup-done-waiting", "setup-done-off", "after-hotspot", "after-hotspot-connecting",
    "no-address", "no-address-3", "reconnect-failed", "route-failed", "keeps-other", "disconnect-failed",
    "warp-partly", "warp-own", "stopping", "turning-off", "failed", "failed-av", "vpn", "vpn-warpfail", "many-sites",
    "flags-error", "update",
];

const ENDPOINT: &str = "188.114.97.1:854";
/// The search size and time budget the controller uses (`search_size()` is not called here:
/// it reads splitwire-core's candidate list, which is fine, but the demo keeps to constants).
const N: usize = 16;

/// `settings::default_routed()`'s list (the 45 macOS domains), copied: that function is
/// implemented in parallel and must not be called from the demo.
const ROUTED: &[&str] = &[
    "steampowered.com", "steamcommunity.com", "steamstatic.com", "steamserver.net",
    "steamcontent.com", "steamusercontent.com", "valvesoftware.com", "steam-chat.com",
    "epicgames.com", "epicgames.dev", "epicgamescdn.com", "unrealengine.com", "fortnite.com",
    "gog.com", "gogalaxy.com", "gog-statics.com",
    "ea.com", "origin.com", "ubisoft.com", "ubi.com", "battle.net", "blizzard.com",
    "riotgames.com", "leagueoflegends.com", "rockstargames.com", "itch.io", "itch.zone",
    "humblebundle.com", "xbox.com", "playstation.com",
    "nexusmods.com", "moddb.com",
    "discord.com", "discord.gg", "discordapp.com", "discordapp.net", "discord.media",
    "reddit.com", "redd.it", "redditmedia.com", "redditstatic.com",
    "telegram.org", "t.me", "twitch.tv", "ttvnw.net",
];

const SITES: &[&str] = &["store.steampowered.com", "steamcommunity.com", "epicgames.com", "gog.com", "discord.com", "www.reddit.com"];

type Notify = Box<dyn Fn(&State) + Send + Sync>;

pub struct Demo {
    state: Arc<Mutex<State>>,
    notify: Arc<Notify>,
}

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

fn r(host: &str, verdict: Verdict, detail: &str) -> SiteResult {
    SiteResult { host: host.into(), verdict, detail: detail.into() }
}

fn mixed() -> Vec<SiteResult> {
    vec![
        r("store.steampowered.com", Verdict::Pass, "HTTP 200"),
        r("steamcommunity.com", Verdict::Blocked, "connection reset after the TLS hello"),
        r("epicgames.com", Verdict::Pass, "HTTP 403"),
        r("gog.com", Verdict::Pass, "HTTP 200"),
        r("discord.com", Verdict::Blocked, "no answer (timed out)"),
        r("www.reddit.com", Verdict::Unreachable, "proxy could not connect (IP block or no network)"),
    ]
}

fn all_open() -> Vec<SiteResult> {
    SITES.iter().map(|h| r(h, Verdict::Pass, "HTTP 200")).collect()
}

/// What the demo's checks find on a path: everything opens through WARP.
fn results_for(path: CheckPath) -> Vec<SiteResult> {
    match path {
        CheckPath::Bypass => mixed(),
        CheckPath::Warp => all_open(),
    }
}

/// The controller's path rule: the bypass when on, else WARP when connected.
fn path_of(s: &State) -> Option<CheckPath> {
    if s.phase == Phase::On {
        Some(CheckPath::Bypass)
    } else if s.warp.activity.is_none() && s.warp.status.as_deref() == Some("Connected") && s.warp.full_tunnel {
        Some(CheckPath::Warp)
    } else {
        None
    }
}

fn base() -> State {
    let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    State {
        phase: Phase::Off,
        want_on: false,
        busy: false,
        active_port: None,
        results: vec![],
        check_path: None,
        last_check: None,
        checking: false,
        note: None,
        ciadpi_blocked: false,
        warp: WarpState {
            installed: true,
            loaded: true,
            status: Some("Disconnected".into()),
            endpoint: Some(ENDPOINT.into()),
            mode: Some("WarpWithDnsOverHttps".into()),
            full_tunnel: true,
            connect_s: connect_seconds(N),
            search_s: splitwire_core::controller::seconds_left(0, N),
            ..Default::default()
        },
        flags: DEFAULT_FLAGS.into(),
        default_flags: DEFAULT_FLAGS.into(),
        sites: list(SITES),
        default_sites: list(SITES),
        routed: list(ROUTED),
        default_routed: list(ROUTED),
        only_routed: false,
        validating_flags: false,
        flags_error: None,
        login_enabled: true,
        login_message: None,
        log_path: std::env::temp_dir().join("Splitwire-demo.log").display().to_string(),
        update_checks: true,
        update: None,
        version: splitwire_core::update::VERSION.into(),
    }
}

fn act(step: Step) -> Option<Activity> { Some(Activity::new(step)) }

fn sample(name: &str) -> State {
    let mut s = base();
    let on = |s: &mut State| { s.phase = Phase::On; s.want_on = true; s.active_port = Some(1080); };
    let warp_on = |s: &mut State| s.warp.status = Some("Connected".into());
    let missing = |get: GetWarp| WarpState {
        installed: false,
        loaded: true,
        get,
        connect_s: connect_seconds(N),
        search_s: splitwire_core::controller::seconds_left(0, N),
        ..Default::default()
    };
    let job = |s: &mut State, kind: WarpJob, step: Step| {
        s.warp.status = Some("Connecting".into());
        s.warp.job = Some(kind);
        s.warp.activity = act(step);
    };
    match name {
        "starting" => { s.phase = Phase::Starting; s.want_on = true; s.busy = true; }
        "on-mixed" => {
            on(&mut s);
            s.results = mixed();
            s.last_check = Some(now() - 40);
            s.checking = true;
        }
        "warp-on" => {
            warp_on(&mut s);
            s.results = all_open();
            s.last_check = Some(now() - 20);
        }
        "warp-connecting" => job(&mut s, WarpJob::Connect, Step::Connecting { saved: true, max_s: connect_seconds(N) }),
        "warp-trying" => {
            on(&mut s);
            s.results = mixed();
            s.last_check = Some(now() - 70);
            job(&mut s, WarpJob::Connect, trying(3));
        }
        "warp-looking" => job(&mut s, WarpJob::Find, trying(0)),
        "both-on" => {
            on(&mut s);
            warp_on(&mut s);
            s.results = all_open();
            s.last_check = Some(now());
        }
        "warp-missing" => {
            on(&mut s);
            s.results = mixed();
            s.last_check = Some(now() - 40);
            s.warp = missing(GetWarp::Idle);
        }
        "warp-downloading" => { s.warp = missing(GetWarp::Downloading); s.warp.get_mb = 23; }
        "warp-download-hotspot" => { s.warp = missing(GetWarp::Downloading); s.warp.get_mb = 41; s.warp.hotspot_trip = true; }
        "warp-installing" => s.warp = missing(GetWarp::Installing),
        "download-blocked" => {
            s.warp = missing(GetWarp::Idle);
            s.warp.problem = Some(Problem::DownloadBlocked { sign_in: false, detail: "Connection timed out after 20001 milliseconds".into() });
            s.warp.hotspot_trip = true;
        }
        "download-signin" => {
            s.warp = missing(GetWarp::Idle);
            s.warp.problem = Some(Problem::DownloadBlocked {
                sign_in: true,
                detail: "what came back isn't Cloudflare's installer; the network may have replaced it".into(),
            });
            s.warp.hotspot_trip = true;
        }
        "install-failed" => { s.warp = missing(GetWarp::Idle); s.warp.problem = Some(Problem::InstallFailed { code: Some(1603) }); }
        "install-busy" => { s.warp = missing(GetWarp::Idle); s.warp.problem = Some(Problem::InstallFailed { code: Some(1618) }); }
        // Linux (`--platform linux`): no password dialog (pkexec 127), and a Linux Cloudflare
        // doesn't package WARP for (get-warp.sh 10).
        "install-no-password" => { s.warp = missing(GetWarp::Idle); s.warp.problem = Some(Problem::InstallFailed { code: Some(127) }); }
        "install-unsupported" => { s.warp = missing(GetWarp::Idle); s.warp.problem = Some(Problem::InstallFailed { code: Some(10) }); }
        "checking" => { s.warp.loaded = false; s.warp.status = None; }
        "not-responding" => s.warp.status = None,
        "not-set-up" => {
            s.warp.problem = Some(Problem::NotSetUp { detail: "Error: Missing registration. Accept the terms first.".into() });
            s.warp.hotspot_trip = true;
        }
        "setup-status" => { s.warp.status = Some("RegistrationMissing".into()); s.warp.hotspot_trip = true; }
        "refused" => s.warp.problem = Some(Problem::Refused { detail: Some("warp-cli connect failed.".into()) }),
        "warp-setup" => { warp_on(&mut s); s.warp.job = Some(WarpJob::Setup); s.warp.activity = act(Step::FinishingSetup); }
        "warp-reconnecting" => job(&mut s, WarpJob::Connect, Step::Reconnecting),
        "warp-route" => job(&mut s, WarpJob::Route, Step::Route { i: 2, n: splitwire_core::warp::ROUTE_TRIES }),
        "warp-restoring" => job(&mut s, WarpJob::Setup, Step::RestoringSettings),
        "hotspot" => hotspot(&mut s, 1),
        "hotspot-again" => hotspot(&mut s, 3),
        "hotspot-running" => { hotspot(&mut s, 1); job(&mut s, WarpJob::Connect, Step::Connecting { saved: true, max_s: connect_seconds(N) }); }
        "hotspot-setup" => { hotspot(&mut s, 1); job(&mut s, WarpJob::Connect, Step::FinishingSetup); }
        "hotspot-connected" => {
            hotspot(&mut s, 1);
            warp_on(&mut s);
            s.results = all_open();
            s.last_check = Some(now() - 10);
        }
        "hotspot-not-set-up" => {
            hotspot(&mut s, 1);
            s.warp.problem = Some(Problem::NotSetUp { detail: "Error: Missing registration. Accept the terms first.".into() });
        }
        "setup-done" => { job(&mut s, WarpJob::Connect, trying(2)); s.warp.notice = Some(Notice::SetupDone); }
        // Right after "Done", still on the hotspot: WARP is on there.
        "setup-done-on" => {
            warp_on(&mut s);
            s.results = all_open();
            s.last_check = Some(now() - 5);
            s.warp.notice = Some(Notice::SetupDone);
        }
        // Back on the usual Wi-Fi: WARP redials until Splitwire's automatic search starts.
        "setup-done-waiting" => { s.warp.status = Some("Connecting".into()); s.warp.notice = Some(Notice::SetupDone); }
        // Still on a hotspot without IPv4: WireGuard didn't connect there, so WARP was left off.
        "setup-done-off" => s.warp.notice = Some(Notice::SetupDone),
        "after-hotspot" => {
            warp_on(&mut s);
            s.results = all_open();
            s.last_check = Some(now() - 5);
            s.warp.notice = Some(Notice::OnAfterHotspot);
        }
        // Back on the usual Wi-Fi with the notice kept (Splitwire turns WARP on by itself): the
        // panel shows the real status, never "WARP is on".
        "after-hotspot-connecting" => { s.warp.status = Some("Connecting".into()); s.warp.notice = Some(Notice::OnAfterHotspot); }
        "no-address" => { s.warp.problem = Some(Problem::NoAddress { tried: 16, in_a_row: 1 }); s.warp.endpoint = None; }
        "no-address-3" => {
            on(&mut s);
            s.results = mixed();
            s.last_check = Some(now() - 30);
            s.warp.problem = Some(Problem::NoAddress { tried: 16, in_a_row: 3 });
        }
        "reconnect-failed" => s.warp.problem = Some(Problem::ReconnectFailed),
        "route-failed" => s.warp.problem = Some(Problem::RouteFailed),
        "keeps-other" => s.warp.problem = Some(Problem::KeepsOtherSetting { version: Some("2025.9.558.0".into()) }),
        "disconnect-failed" => { warp_on(&mut s); s.warp.problem = Some(Problem::DisconnectFailed); }
        "warp-partly" => { warp_on(&mut s); s.warp.mode = Some("DnsOverHttps".into()); s.warp.full_tunnel = false; }
        "warp-own" => s.warp.status = Some("Connecting".into()),
        "stopping" => job(&mut s, WarpJob::Find, Step::Stopping),
        "turning-off" => { warp_on(&mut s); s.warp.job = Some(WarpJob::Disconnect); s.warp.activity = act(Step::TurningOff); }
        "failed" | "failed-av" => {
            s.phase = Phase::Failed(if name == "failed" {
                "ciadpi exited (status 9): listen: Address already in use".into()
            } else {
                "could not start ciadpi (C:\\Splitwire\\ciadpi.exe): The system cannot find the file specified. (os error 2)".into()
            });
            s.ciadpi_blocked = name == "failed-av";
            s.want_on = true;
            warp_on(&mut s);
            s.results = all_open();
            s.last_check = Some(now() - 5);
        }
        "update" => {
            warp_on(&mut s);
            s.update = Some(splitwire_core::update::AppUpdate::new("0.4.0"));
        }
        "many-sites" => {
            on(&mut s);
            s.last_check = Some(now());
            let m = mixed();
            let mut all = m.clone();
            all.extend(m.iter().map(|x| r(&format!("x.{}", x.host), Verdict::Pass, "HTTP 200")));
            all.extend(m.iter().take(3).map(|x| r(&format!("y.{}", x.host), Verdict::Pass, "HTTP 200")));
            s.sites = all.iter().map(|x| x.host.clone()).collect();
            s.results = all;
        }
        "vpn" | "vpn-warpfail" => {
            on(&mut s);
            s.note = Some("Another VPN (Work VPN) is on, so the bypass may not work. Turn that VPN off to use the bypass.".into());
            if name == "vpn-warpfail" {
                s.warp.endpoint = None;
                s.warp.problem = Some(Problem::NoAddress { tried: 16, in_a_row: 1 });
            }
        }
        "flags-error" => {
            s.flags_error = Some("ciadpi refused to start: invalid value: --tlsrec 1+x".into());
        }
        _ => {} // "off", and anything unknown
    }
    s.check_path = path_of(&s);
    s
}

fn trying(i: usize) -> Step {
    Step::Trying { i, n: N, left_s: splitwire_core::controller::seconds_left(i, N) }
}

/// The one-time hotspot card (`failures`: times the setup step failed).
fn hotspot(s: &mut State, failures: u32) {
    s.warp.needs_hotspot = true;
    s.warp.needs_hotspot_failures = failures;
    s.warp.hotspot_detail = Some("Failed to communicate with the WARP API".into());
}

impl Demo {
    pub fn start(name: &str, _settings: bool, notify: Notify) -> Demo {
        if !STATES.contains(&name) {
            eprintln!("unknown demo state {name:?}; known: {}", STATES.join(", "));
        }
        Demo { state: Arc::new(Mutex::new(sample(name))), notify: Arc::new(notify) }
    }

    pub fn state(&self) -> State { self.state.lock().unwrap().clone() }

    pub fn send(&self, command: Command) {
        match command {
            Command::Toggle => {
                let on = matches!(self.state().phase, Phase::On | Phase::Starting);
                self.set_on(!on);
            }
            Command::SetOn(on) => self.set_on(on),
            Command::CheckNow => {
                let Some(path) = self.state().check_path else { return };
                self.update(|s| s.checking = true);
                self.later(1500, move |s| {
                    s.checking = false;
                    if s.check_path == Some(path) {
                        s.results = results_for(path);
                        s.last_check = Some(now());
                    }
                });
            }
            Command::SaveFlags(text) => {
                let flags = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let flags = if flags.is_empty() { DEFAULT_FLAGS.to_string() } else { flags };
                self.update(|s| { s.validating_flags = true; s.flags_error = None; });
                self.later(1200, move |s| {
                    s.validating_flags = false;
                    if flags.contains("1+x") {
                        s.flags_error = Some("ciadpi refused to start: invalid value: --tlsrec 1+x".into());
                    } else {
                        s.flags = flags;
                    }
                });
            }
            Command::SaveSites(text) => {
                let hosts = parse_hosts(&text);
                self.update(|s| {
                    s.sites = if hosts.is_empty() { s.default_sites.clone() } else { hosts };
                    s.results.clear();
                    s.last_check = None;
                });
            }
            Command::SaveRouted(text) => {
                let hosts = parse_hosts(&text);
                self.update(|s| s.routed = if hosts.is_empty() { s.default_routed.clone() } else { hosts });
            }
            Command::SetOnlyRouted(b) => self.update(|s| s.only_routed = b),
            Command::SetLogin(b) => self.update(|s| s.login_enabled = b),
            Command::WarpConnect => self.warp_job(WarpJob::Connect),
            Command::WarpFind => self.warp_job(WarpJob::Find),
            Command::WarpStop => self.stop(),
            Command::WarpDisconnect => {
                if self.state().warp.job.is_some() {
                    self.stop();
                    return;
                }
                self.update(|s| { s.warp.activity = act(Step::TurningOff); s.warp.job = Some(WarpJob::Disconnect); s.warp.notice = None; });
                self.later(700, |s| {
                    s.warp.activity = None;
                    s.warp.job = None;
                    s.warp.status = Some("Disconnected".into());
                });
            }
            Command::DismissNotice => self.update(|s| s.warp.notice = None),
            Command::DismissUpdate => self.update(|s| s.update = None),
            Command::SetUpdateChecks(on) => self.update(|s| {
                s.update_checks = on;
                if !on { s.update = None; }
            }),
            Command::OpenInstaller => {}
            Command::GetWarp => {
                if self.state().warp.installed || self.state().warp.get != GetWarp::Idle { return; }
                self.update(|s| { s.warp.get = GetWarp::Downloading; s.warp.get_mb = 0; s.warp.problem = None; });
                for (i, mb) in [9u64, 23, 41, 58].into_iter().enumerate() {
                    self.later(400 * (i as u64 + 1), move |s| s.warp.get_mb = mb);
                }
                self.later(2000, |s| s.warp.get = GetWarp::Installing);
                self.later(5000, |s| { s.warp.get = GetWarp::Idle; s.warp.installed = true; s.warp.status = Some("Disconnected".into()); });
            }
            Command::PanelVisible(_) => {}
        }
    }

    /// Connect: the first try, a short search, then connected on the saved endpoint (from the
    /// hotspot card: "Done" first). Find: a search that fails.
    fn warp_job(&self, job: WarpJob) {
        let st = self.state();
        if !st.warp.installed || st.warp.activity.is_some() { return; }
        let hotspot = st.warp.needs_hotspot;
        let first = if job == WarpJob::Find { trying(0) } else { Step::Connecting { saved: true, max_s: connect_seconds(N) } };
        self.update(move |s| {
            s.warp.activity = act(first);
            s.warp.job = Some(job);
            s.warp.problem = None;
            s.warp.notice = None;
            s.warp.status = Some("Connecting".into());
        });
        if hotspot {
            self.later(700, |s| s.warp.activity = act(Step::FinishingSetup));
            self.later(1600, |s| {
                s.warp.needs_hotspot = false;
                s.warp.needs_hotspot_failures = 0;
                s.warp.notice = Some(Notice::SetupDone);
                s.warp.activity = act(Step::Connecting { saved: true, max_s: connect_seconds(N) });
            });
        }
        for i in 1..=3usize {
            self.later(900 + 600 * i as u64, move |s| {
                if s.warp.job == Some(job) && s.warp.activity.is_some_and(|a| a.step.stoppable()) {
                    s.warp.activity = act(trying(i));
                }
            });
        }
        self.later(3400, move |s| {
            if s.warp.job != Some(job) { return; } // stopped
            s.warp.activity = None;
            s.warp.job = None;
            if job == WarpJob::Find {
                s.warp.status = Some("Disconnected".into());
                s.warp.problem = Some(Problem::NoAddress { tried: N, in_a_row: 1 });
            } else {
                s.warp.status = Some("Connected".into());
                s.warp.endpoint = Some(ENDPOINT.into());
            }
        });
    }

    /// Stop: only while trying addresses; WARP ends off.
    fn stop(&self) {
        let st = self.state();
        if !st.warp.activity.is_some_and(|a| a.step.stoppable()) { return; }
        self.update(|s| s.warp.activity = act(Step::Stopping));
        self.later(600, |s| {
            s.warp.activity = None;
            s.warp.job = None;
            s.warp.status = Some("Disconnected".into());
        });
    }

    fn set_on(&self, on: bool) {
        if on {
            self.update(|s| { s.want_on = true; s.busy = true; s.phase = Phase::Starting; s.note = None; });
            self.later(1000, |s| { s.busy = false; s.phase = Phase::On; s.active_port = Some(1080); });
        } else {
            self.update(|s| { s.want_on = false; s.busy = true; s.phase = Phase::Stopping; });
            self.later(700, |s| {
                s.busy = false; s.phase = Phase::Off; s.active_port = None; s.note = None;
            });
        }
    }

    fn update(&self, f: impl FnOnce(&mut State)) {
        apply(&self.state, &self.notify, Box::new(f));
    }

    fn later(&self, ms: u64, f: impl FnOnce(&mut State) + Send + 'static) {
        let state = self.state.clone();
        let notify = self.notify.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(ms));
            apply(&state, &notify, Box::new(f));
        });
    }
}

/// Applies a change, then follows the path rule: a new path drops the results and checks it.
fn apply(state: &Arc<Mutex<State>>, notify: &Arc<Notify>, f: Box<dyn FnOnce(&mut State) + '_>) {
    let (snapshot, check) = {
        let mut s = state.lock().unwrap();
        f(&mut s);
        let path = path_of(&s);
        let check = if path != s.check_path {
            s.check_path = path;
            s.results.clear();
            s.last_check = None;
            s.checking = path.is_some();
            path
        } else {
            None
        };
        (s.clone(), check)
    };
    notify(&snapshot);
    if let Some(path) = check {
        let (state, notify) = (state.clone(), notify.clone());
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(1500));
            apply(&state, &notify, Box::new(move |s: &mut State| {
                if s.check_path == Some(path) {
                    s.checking = false;
                    s.results = results_for(path);
                    s.last_check = Some(now());
                }
            }));
        });
    }
}

/// Port of macOS `normalizeHost`: "https://Store.SteamPowered.com/app/1" -> "store.steampowered.com".
fn normalize_host(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(i) = s.find("://") { s = &s[i + 3..]; }
    let s = s.split(|c| "/?#".contains(c)).next().unwrap_or("");
    let s = s.rsplit('@').next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("");
    let s = s.to_lowercase();
    let s = s.trim_matches('.');
    let ok = s.contains('.') && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    ok.then(|| s.to_string())
}

fn parse_hosts(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in text.split(|c: char| c == '\n' || c == ',' || c.is_whitespace()).filter_map(normalize_host) {
        if !out.contains(&h) { out.push(h); }
    }
    out
}

#[cfg(test)]
pub fn sample_for_test(name: &str) -> State { sample(name) }

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sample serialises, with the typed WARP fields the panel reads.
    #[test]
    fn samples_serialise() {
        for name in STATES {
            let v = serde_json::to_value(sample(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let w = &v["warp"];
            for key in ["activity", "problem", "notice", "needs_hotspot", "needs_hotspot_failures", "hotspot_trip", "connect_s"] {
                assert!(w.get(key).is_some(), "{name}: warp.{key}");
            }
            assert!(w.get("busy").is_none() && w.get("message").is_none(), "{name}: no free text");
        }
        let v = serde_json::to_value(sample("warp-trying")).unwrap();
        assert_eq!(v["warp"]["activity"]["kind"], "trying");
        assert_eq!(v["warp"]["activity"]["i"], 3);
        assert_eq!(v["warp"]["activity"]["left_s"], 228);
        assert_eq!(v["warp"]["connect_s"], 272);
        assert_eq!(serde_json::to_value(sample("no-address")).unwrap()["warp"]["problem"]["kind"], "no_address");
        assert_eq!(serde_json::to_value(sample("setup-done")).unwrap()["warp"]["notice"], "setup_done");
    }

    /// Writes every sample as `{name: State}` to $SPLITWIRE_DEMO_JSON, for rendering the panel
    /// in a browser: `SPLITWIRE_DEMO_JSON=/tmp/s.json cargo test -p splitwire dump_samples -- --ignored`.
    #[test]
    #[ignore = "writes a file; for the screenshot harness"]
    fn dump_samples() {
        let path = std::env::var("SPLITWIRE_DEMO_JSON").expect("SPLITWIRE_DEMO_JSON");
        let all: serde_json::Map<String, serde_json::Value> =
            STATES.iter().map(|n| (n.to_string(), serde_json::to_value(sample(n)).unwrap())).collect();
        std::fs::write(path, serde_json::to_string_pretty(&all).unwrap()).unwrap();
    }
}
