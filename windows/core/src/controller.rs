//! The brain: port of `../../Sources/Controller.swift`.
//!
//! Threading: one worker thread owns the Engine, the PAC server's updates and every proxy
//! setting change. It receives `Job`s on a channel and *reconciles* to `settings.want_on`
//! (and the saved flags) rather than replaying clicks, so fast toggling settles on the last
//! request. Safety orderings stay inside single jobs: the snapshot (`settings::save_owned`) is
//! written before any proxy change; shutdown is PAC to DIRECT, then restore, then stop ciadpi.
//! Between jobs the worker polls `engine.take_unexpected_exit()` (recv_timeout ~500 ms) and
//! treats a death as a failure (shutdown + Phase::Failed).
//!
//! Health checks and WARP jobs run on their own threads (never on the worker), and report
//! back through the shared state. Checks go through the active path only: the bypass when it
//! is on, else directly while WARP is connected (so through WARP), else none. Never directly
//! on the open network: a plain probe of a blocked site makes the filter block that server
//! for a while. Checks carry a session number: a check that started before the path changed
//! (the bypass restarted or turned off/on, WARP connected or dropped) or the site list
//! changed is discarded.
//!
//! WARP is polled every 10 s in the background (every 2 s while the panel is open), so the
//! tray and the check path follow it when it is changed outside Splitwire too.
//!
//! The UI never blocks: `send` returns at once; every state change calls `on_change` with a
//! full `State` snapshot (from whichever thread changed it).

use serde::Serialize;
use std::net::IpAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::engine::{self, Engine};
use crate::pac::{self, PacServer};
use crate::probe::{self, SiteResult};
use crate::proxy::{self, ConnSettings, PROXY_TYPE_AUTO_PROXY_URL, PROXY_TYPE_DIRECT};
use crate::settings::{self, Settings, DEFAULT_FLAGS, PAC_PORT, SOCKS_PORT};
use crate::update::{self, AppUpdate};
use crate::warp::{KeyStep, SearchEnd};
use crate::link::{self, Link};
use crate::{autostart, endpoints, warp};

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", content = "message", rename_all = "lowercase")]
pub enum Phase { Off, Starting, Stopping, On, Failed(String) }

/// The WARP action running (alongside `WarpState::activity`).
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WarpJob {
    Connect,
    Find,
    Disconnect,
    /// Finishing WARP's setup on its own, the first time it is seen connected (not started by
    /// the user).
    Setup,
    /// WARP is on, on a slow route: reconnecting it for a faster one (not started by the user).
    Route,
}

/// What a WARP job is doing now. JSON: `{"kind": "trying", "i": 3, "n": 16, "left_s": 308}`.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    /// The first try (up to `warp::TRY_SECONDS`), on the saved address or WARP's own ones;
    /// `max_s`: the most the whole connect (with a search after it) can take.
    Connecting { saved: bool, max_s: u64 },
    /// Trying address `i` of `n` (`i` 0: the search is about to start); `left_s`: the most
    /// the rest of the search can take.
    Trying { i: usize, n: usize, left_s: u64 },
    /// Getting WARP a key that also works on networks that block it.
    FinishingSetup,
    /// Turning WARP back on after that.
    Reconnecting,
    /// WARP is on; reconnecting it (connect `i` of `n`) because the route it landed on is
    /// slower than another it can land on (`warp::settle_route`).
    Route { i: usize, n: usize },
    /// Putting WARP's own settings back (WireGuard didn't connect where MASQUE did).
    RestoringSettings,
    TurningOff,
    /// The user clicked Stop; WARP ends off.
    Stopping,
}

impl Step {
    pub fn connecting(saved: bool) -> Step {
        Step::Connecting { saved, max_s: connect_seconds(search_size()) }
    }

    /// Before a search has measured the network: `left_s` is an estimate. (Its later steps come
    /// with the real numbers, `warp::Progress`.)
    pub fn trying(i: usize, n: usize) -> Step {
        Step::Trying { i, n, left_s: seconds_left(i, n) }
    }

    /// Stop is offered (and works) only while trying addresses, never while WARP's setup is
    /// being changed.
    pub fn stoppable(self) -> bool {
        matches!(self, Step::Connecting { .. } | Step::Trying { .. })
    }
}

/// A `Step` and when it started (Unix ms).
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct Activity {
    #[serde(flatten)]
    pub step: Step,
    pub started_ms: u64,
}

impl Activity {
    pub fn new(step: Step) -> Activity {
        Activity { step, started_ms: now_ms() }
    }
}

/// Addresses a search tries.
pub fn search_size() -> usize {
    warp::MAX_TRIES.min(endpoints::candidates().len())
}

/// About the most a connect takes: the first try, then a search of `n` addresses. About: on a
/// slow link an address gets more time (`Link::quick`), on a fast one it gets less.
pub fn connect_seconds(n: usize) -> u64 {
    let first = Duration::from_secs(u64::from(warp::TRY_SECONDS)) + warp::TRY_OVERHEAD;
    first.as_secs() + seconds_left(0, n)
}

/// About the most the rest of a search takes while it tries address `i` of `n` (`i` 0: before
/// the first), on a network that isn't measured yet.
pub fn seconds_left(i: usize, n: usize) -> u64 {
    warp::time_left(i, n, warp::PATIENT_TRIES, link::QUICK_UNKNOWN).as_secs()
}

/// Why the last WARP action didn't work, for the panel's card. JSON: `{"kind": "no_address",
/// "tried": 16, "in_a_row": 1}`. Raw text (`detail`) only goes under "Technical details".
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Problem {
    /// Getting Cloudflare's installer failed; `sign_in`: something else came back (a sign-in or
    /// block page).
    DownloadBlocked { sign_in: bool, detail: String },
    /// msiexec's exit code (1618: another installation is running); None if it couldn't start.
    InstallFailed { code: Option<i32> },
    /// WARP refused because its first-time setup (terms) isn't done.
    NotSetUp { detail: String },
    /// WARP refused, or didn't connect, for another reason.
    Refused { detail: Option<String> },
    /// The search tried this many addresses and none connected; the `in_a_row`th time this
    /// session (reset whenever WARP connects).
    NoAddress { tried: usize, in_a_row: u32 },
    /// WARP didn't come back on after Splitwire finished its setup.
    ReconnectFailed,
    /// WARP didn't come back on when Splitwire reconnected it for a faster route.
    RouteFailed,
    /// WARP kept dialing MASQUE although set to WireGuard.
    KeepsOtherSetting { version: Option<String> },
    /// WARP didn't confirm it turned off.
    DisconnectFailed,
}

/// Good news shown until OK (or the next WARP action).
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    /// The one-time hotspot step worked: WARP's key now works on this network too.
    SetupDone,
    /// WARP turned on after a trip to the phone's hotspot (for the download or WARP's setup).
    OnAfterHotspot,
}

/// How the test sites are checked.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CheckPath {
    /// Through ciadpi's SOCKS port (the bypass is on).
    Bypass,
    /// Directly, while WARP is connected: the traffic goes through WARP.
    Warp,
}

/// "Get Cloudflare WARP": where getting Cloudflare's installer is.
#[derive(Clone, Copy, Debug, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GetWarp {
    #[default]
    Idle,
    /// Downloading it (`WarpState::get_mb` so far) or checking it is Cloudflare's.
    Downloading,
    /// Cloudflare's installer is open; Splitwire waits for it to close.
    Installing,
}

#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct WarpState {
    pub installed: bool,
    /// "Connected", "Disconnected", "Connecting"...; None if not answering or not loaded yet.
    pub status: Option<String>,
    pub endpoint: Option<String>,
    /// WARP's mode ("Warp", "WarpWithDnsOverHttps", "DnsOverHttps", "WarpProxy on port …").
    pub mode: Option<String>,
    /// The mode sends all traffic through the tunnel (`warp::full_tunnel`). Only then do the
    /// test sites get checked through WARP.
    pub full_tunnel: bool,
    /// False until the first status read finished.
    pub loaded: bool,
    /// What a connect / search / disconnect / setup job is doing; None when none runs.
    pub activity: Option<Activity>,
    /// Which action `activity` is for.
    pub job: Option<WarpJob>,
    /// Why the last WARP action (or getting WARP) didn't work.
    pub problem: Option<Problem>,
    pub notice: Option<Notice>,
    /// WARP needs its one-time setup on a phone's hotspot (saved in settings.json).
    pub needs_hotspot: bool,
    /// Times that setup step failed while the card was up.
    pub needs_hotspot_failures: u32,
    /// Why it failed last (for "Technical details"; in memory only, so None after a restart).
    pub hotspot_detail: Option<String>,
    /// The user was sent to a hotspot (to download WARP, or for its setup): once WARP is on,
    /// say they can go back. In memory only.
    pub hotspot_trip: bool,
    /// The most a connect can take, in seconds (for the panel's "up to N minutes").
    pub connect_s: u64,
    /// The most a search ("Try other addresses") can take, in seconds.
    pub search_s: u64,
    /// Getting WARP while it isn't installed.
    pub get: GetWarp,
    /// Megabytes of the installer downloaded so far.
    pub get_mb: u64,
}

/// Everything the panel and Settings window show. Serialised to the UI as JSON (snake_case).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct State {
    pub phase: Phase,
    /// What the user asked for.
    pub want_on: bool,
    /// An on/off/apply job is queued or running: the switch is disabled with a spinner.
    pub busy: bool,
    pub active_port: Option<u16>,
    /// Test site results, for `check_path`.
    pub results: Vec<SiteResult>,
    /// How the sites are checked now; None when neither the bypass nor WARP is on (no checks).
    pub check_path: Option<CheckPath>,
    /// Unix seconds of the last finished check.
    pub last_check: Option<u64>,
    pub checking: bool,
    /// e.g. "Another VPN (Work VPN) is on, so the bypass may not work. …"
    pub note: Option<String>,
    /// The bypass stopped because ciadpi.exe is missing or couldn't start: an antivirus may
    /// have removed or blocked it.
    pub ciadpi_blocked: bool,
    pub warp: WarpState,
    pub flags: String,
    pub default_flags: String,
    pub sites: Vec<String>,
    pub default_sites: Vec<String>,
    pub routed: Vec<String>,
    pub default_routed: Vec<String>,
    pub only_routed: bool,
    pub validating_flags: bool,
    pub flags_error: Option<String>,
    pub login_enabled: bool,
    pub login_message: Option<String>,
    pub log_path: String,
    /// "Check for updates" is on.
    pub update_checks: bool,
    /// A newer Splitwire is on GitHub (and its banner wasn't closed).
    pub update: Option<AppUpdate>,
    /// This build's version ("0.3.0").
    pub version: String,
}

/// What the UI can ask for.
#[derive(Clone, Debug)]
pub enum Command {
    SetOn(bool),
    /// Toggle relative to the current phase (on/starting -> off, else on).
    Toggle,
    /// Through the active path (the bypass, else WARP); never directly on the open network.
    CheckNow,
    /// Validated with a throwaway ciadpi first; on error sets `flags_error`.
    SaveFlags(String),
    SaveSites(String),
    SaveRouted(String),
    SetOnlyRouted(bool),
    /// Connect with the saved endpoint override; if there is none or it doesn't connect,
    /// search for a working endpoint.
    WarpConnect,
    /// Turn WARP off. While a job runs, the same as `WarpStop`.
    WarpDisconnect,
    /// Stop a connect or search while it tries addresses (WARP ends off).
    WarpStop,
    /// "Try other addresses".
    WarpFind,
    /// "Get Cloudflare WARP": download Cloudflare's installer and run it (see `get_warp`).
    GetWarp,
    /// Opens the downloaded installer again while Cloudflare's installer is open. (The panel no
    /// longer offers it: a second installer next to the first only offers repair or remove.)
    OpenInstaller,
    /// OK on a notice ("Done. WARP is set up.", "WARP is on").
    DismissNotice,
    SetLogin(bool),
    /// "Check for updates" on or off. On asks GitHub at once.
    SetUpdateChecks(bool),
    /// The update banner's close button: hidden until a newer release than that one.
    DismissUpdate,
    /// The panel opened/closed: WARP status is polled every 2 s while it is open.
    PanelVisible(bool),
}

// ---------------------------------------------------------------------------------------------
// Internals

const CHECK_EVERY_TICKS: u64 = 180; // 90 s of 500 ms ticks
const WARP_POLL_TICKS: u64 = 4; // 2 s, while the panel is open
const WARP_IDLE_POLL_TICKS: u64 = 20; // 10 s otherwise, so the tray stays right
/// How often the timer looks whether an update check is due (`update::EVERY_S`, `RETRY_S`).
const UPDATE_POLL_TICKS: u64 = 1200; // 10 min
const TICK: Duration = Duration::from_millis(500);
#[cfg(not(target_os = "linux"))]
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
/// A logout gives an app 5 s after SIGTERM (systemd's TimeoutStopSec for desktop apps).
#[cfg(target_os = "linux")]
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(4);
/// How long quitting waits for a running WARP job to put WARP's address back.
const WARP_JOB_STOPS: Duration = Duration::from_secs(2);
/// Automatic searches after the one-time hotspot setup (see `Model::resume_left`).
const RESUME_TRIES: u8 = 2;
/// How long WARP must read not Connected before one starts (and Disconnected by the user
/// before the automatic search gives up).
const RESUME_AFTER: Duration = Duration::from_secs(30);
/// How long after the setup the automatic search stays armed.
const RESUME_FOR: Duration = Duration::from_secs(60 * 60);
/// How long WARP must read Connecting in a row before Splitwire looks for another address by
/// itself (`Model::heal_tick`): the first time, then after each search that found none.
const HEAL_AFTER: [Duration; 4] = [
    Duration::from_secs(25), // a working address can take more than 14 s on a slow link
    Duration::from_secs(2 * 60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
];

/// What a set of check results is valid for. Any change means new results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// Through ciadpi on `port`; `warp`: WARP carried ciadpi's traffic.
    Bypass { port: u16, warp: bool },
    Warp,
}

impl Route {
    fn path(self) -> CheckPath {
        match self {
            Route::Bypass { .. } => CheckPath::Bypass,
            Route::Warp => CheckPath::Warp,
        }
    }
}

/// Connected and not in the middle of one of our own actions (a search connects and
/// disconnects as it goes).
/// Only in a full-tunnel mode: in the DNS-only and proxy modes a direct check would go out on
/// the open network.
fn warp_connected(w: &WarpState) -> bool {
    w.activity.is_none() && w.status.as_deref() == Some("Connected") && w.full_tunnel
}

/// The bypass when it is on; else WARP when it is connected; else no checks.
fn route_of(s: &State) -> Option<Route> {
    match (&s.phase, s.active_port) {
        (Phase::On, Some(port)) => Some(Route::Bypass { port, warp: warp_connected(&s.warp) }),
        _ if warp_connected(&s.warp) => Some(Route::Warp),
        _ => None,
    }
}

/// Locks, recovering the data if another thread panicked while holding the lock.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// The release the panel offers: the newest one GitHub reported, if it's newer than this build,
/// its banner wasn't closed, and "Check for updates" is on.
fn update_to_show(s: &Settings) -> Option<AppUpdate> {
    let v = s.latest_version.as_deref()?;
    let show = s.update_checks && s.dismissed_version.as_deref() != Some(v) && update::is_newer(v, update::VERSION);
    show.then(|| AppUpdate::new(v))
}

fn now_secs() -> Option<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn conn_name(c: &Option<String>) -> String {
    proxy::label(c.as_deref())
}

/// Saves the snapshot (owned.json), and on Linux keeps the `--recover` login entry while there
/// is one.
fn save_owned(owned: &[ConnSettings]) -> std::io::Result<()> {
    settings::save_owned(owned)?;
    autostart::set_recovery(!owned.is_empty());
    Ok(())
}

/// Puts back every snapshot whose setting still holds our PAC; returns the ones that failed,
/// to retry later.
fn restore_snapshots(owned: Vec<ConnSettings>) -> Vec<ConnSettings> {
    let mut keep: Vec<ConnSettings> = Vec::new();
    for prev in owned {
        let name = conn_name(&prev.connection);
        // Only undo our own change. If something else (the user, IT policy, a VPN client)
        // has set the proxy since, putting the old snapshot back would clobber it.
        if let Ok(now) = proxy::current(&prev) {
            if !proxy::is_ours(now.autoconfig_url.as_deref()) {
                crate::log!("proxy settings on {name} were changed by something else since Splitwire set them; leaving them as they are");
                continue;
            }
            // Linux: our address is there but not in use. The desktop's settings app switched
            // the mode (to manual, say), or a restore stopped halfway: keep that mode, put back
            // only the address.
            if cfg!(target_os = "linux") && now.flags & PROXY_TYPE_AUTO_PROXY_URL == 0 {
                match proxy::restore_url_only(&prev) {
                    Ok(()) => crate::log!("setup script address put back on {name}; its mode was changed since, and stays"),
                    Err(e) => {
                        crate::log!("could not put back the setup script address on {name}: {e}; will retry");
                        keep.push(prev);
                    }
                }
                continue;
            }
        }
        match proxy::restore(&prev) {
            Ok(()) => crate::log!("proxy settings restored on {name}"),
            Err(e) => {
                crate::log!("could not restore proxy settings on {name}: {e}; will retry");
                keep.push(prev);
            }
        }
    }
    keep
}

/// Linux `Splitwire --recover`, from the login entry `autostart::set_recovery` keeps while
/// Splitwire has changed the proxy settings and Open at Login is off: a logout can end
/// Splitwire before it puts them back. Puts them back, then returns. Leaves it to Splitwire
/// itself if it is running or starts at login.
#[cfg(target_os = "linux")]
pub fn recover_at_login() {
    if autostart::is_enabled() {
        return; // that start tidies up, and removes the entry
    }
    if std::env::current_exe().is_ok_and(|exe| crate::engine::others_running(&exe)) {
        return;
    }
    let owned = settings::load_owned();
    if !owned.is_empty() {
        crate::log!("---- Splitwire --recover: putting back the proxy settings an earlier session left changed");
    }
    let mut keep = restore_snapshots(owned);
    // Early in a login the desktop's settings service may not answer yet: two more tries.
    for _ in 0..2 {
        if keep.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_secs(3));
        keep = restore_snapshots(keep);
    }
    // Splitwire opened meanwhile: the snapshot file is its now.
    if std::env::current_exe().is_ok_and(|exe| crate::engine::others_running(&exe)) {
        return;
    }
    if let Err(e) = save_owned(&keep) {
        crate::log!("error: could not save the proxy snapshot: {e}");
    }
}

/// The domains the PAC routes: the routed list in "only these sites" mode, else all (empty).
fn routing(s: &Settings) -> Vec<String> {
    if s.only_routed { s.routed.clone() } else { Vec::new() }
}

fn vpn_note() -> Option<String> {
    proxy::active_vpn().map(|name| format!("Another VPN ({name}) is on, so the bypass may not work. Turn that VPN off to use the bypass."))
}

/// The public state plus what only the controller needs, under one lock.
struct Model {
    state: State,
    /// Bumped on every change of the check path and on a new site list; checks from an older
    /// session are dropped.
    session: u64,
    /// On/off/apply jobs queued or running (drives `state.busy`).
    pending: usize,
    warp_refreshing: bool,
    /// An endpoint read was asked for while a status-only read was running.
    warp_refresh_again: bool,
    /// The path the current results (and the session) are for.
    route: Option<Route>,
    /// Searches in a row this session that found no address (reset when WARP connects).
    no_address_in_a_row: u32,
    /// After the one-time hotspot setup ("Done. WARP is set up.", or "WARP is on" after a
    /// trip to a hotspot) no address that gets through the usual network is saved yet, so back
    /// there WARP sits at Connecting. While this is above 0 ("armed"), the status poll starts a
    /// search by itself (`resume_tick`), at most this many more times. In memory only.
    resume_left: u8,
    /// Armed, and a job of Splitwire's left WARP off: a Disconnected is ours, not the user's.
    off_by_us: bool,
    /// While armed: since when WARP has read not Connected with nothing of ours running.
    not_on_since: Option<Instant>,
    /// While armed: since when WARP has read a Disconnected that isn't ours (`off_by_us`
    /// false) with nothing of ours running: the user (or WARP's app) turned it off.
    user_off_since: Option<Instant>,
    /// When the automatic search was armed (it ends `RESUME_FOR` later).
    armed_at: Option<Instant>,
    /// The last automatic search found no IPv4 route (logged once, not on every poll).
    resume_no_route: bool,
    /// The user was really told to use a hotspot: the WARP download was blocked, or Turn WARP
    /// on was refused because WARP's setup isn't done (`Problem::NotSetUp`; its card sends the
    /// user to the hotspot, the main path on a network that blocks a fresh WARP's setup). Unlike
    /// `hotspot_trip`, a registration status seen by the poll alone doesn't count (a fresh
    /// install shows one on any network). Only then is a new WireGuard key that doesn't connect
    /// here kept, rather than going back to MASQUE.
    sent_to_hotspot: bool,
    heal: Heal,
    /// WARP's settings were read at least once (`WarpState::mode`, `endpoint`).
    warp_settings_read: bool,
}

/// WARP is meant to be on, but stuck at Connecting: the network changed, or began to block the
/// address it is on (`Model::heal_tick`). In memory only.
#[derive(Default)]
struct Heal {
    /// Splitwire turned WARP on, and it hasn't been turned off since.
    ours: bool,
    /// Since when WARP has read Connecting, with nothing of ours running.
    since: Option<Instant>,
    /// Searches started since WARP was last on, or the network last changed.
    tries: usize,
    /// This PC's address on the network then.
    net: Option<IpAddr>,
    /// WARP was to be turned off (the switch, Stop) but didn't say that it is: what reads
    /// Connecting now is what the user wanted gone.
    off: bool,
    /// The search runs now.
    running: bool,
}

impl Model {
    /// Re-derives the check path from the state. On a change, results for the old path are
    /// dropped and a check in flight becomes stale. Returns true if the path changed.
    fn retarget(&mut self) -> bool {
        let now = route_of(&self.state);
        if now == self.route {
            return false;
        }
        self.route = now;
        self.session += 1;
        self.state.results.clear();
        self.state.last_check = None;
        self.state.check_path = now.map(Route::path);
        true
    }

    /// `retarget`, and whether a check should start now (the path changed to a usable one).
    fn retarget_kick(&mut self) -> bool {
        self.retarget() && self.route.is_some()
    }

    /// WARP reads Connected with no job running, by any route (a job of ours, WARP's own app,
    /// a reconnect): the last problem is solved, and after a trip to a hotspot, say so (and
    /// turn WARP on again by itself back on the usual network).
    fn warp_came_on(&mut self) {
        let w = &mut self.state.warp;
        self.no_address_in_a_row = 0;
        w.problem = None;
        if w.hotspot_trip {
            w.hotspot_trip = false;
            self.sent_to_hotspot = false;
            if w.notice.is_none() {
                w.notice = Some(Notice::OnAfterHotspot);
                self.arm_resume("WARP is on after a trip to a hotspot");
            }
        }
    }

    /// The one-time hotspot setup is done: back on the usual network, turn WARP on by itself.
    fn arm_resume(&mut self, why: &str) {
        self.resume_left = RESUME_TRIES;
        self.off_by_us = false;
        self.not_on_since = None;
        self.user_off_since = None;
        self.armed_at = Some(Instant::now());
        crate::log!("WARP auto-resume armed: {why}");
    }

    fn disarm_resume(&mut self, why: &str) {
        if self.resume_left > 0 {
            crate::log!("WARP auto-resume off: {why}");
        }
        self.resume_left = 0;
        self.off_by_us = false;
        self.not_on_since = None;
        self.user_off_since = None;
        self.armed_at = None;
    }

    /// Nothing will turn WARP on by itself any more: disarm, and the notice that said it would
    /// ("Done. WARP is set up.", or "WARP is on" after a hotspot trip) goes.
    fn give_up_resume(&mut self, why: &str) {
        self.disarm_resume(why);
        self.state.warp.notice = None;
    }

    /// A job's end found the one-time hotspot setup no longer needed and WARP's key a WireGuard
    /// one: "Done. WARP is set up." and the automatic search after it. Not when the job was
    /// stopped (the click or a late one, while Stopping shows) or was turning WARP off: a user
    /// who turned WARP off never ends with "Done" and WARP turning itself on again. True if so.
    fn setup_done_at_job_end(&mut self, kind: WarpJob, stopped: bool) -> bool {
        let stopping = matches!(self.state.warp.activity, Some(a) if a.step == Step::Stopping);
        if stopped || stopping || kind == WarpJob::Disconnect {
            crate::log!("WARP's one-time setup is done; not saying so, the job was {}",
                if kind == WarpJob::Disconnect { "turning WARP off" } else { "stopped" });
            return false;
        }
        self.state.warp.notice = Some(Notice::SetupDone);
        self.arm_resume("the one-time setup is done");
        true
    }

    /// On each status read: true when an automatic search should start now. Armed; nothing of
    /// ours running (no WARP job, no download or install); WARP not Connected for
    /// `RESUME_AFTER` in a row; and at Connecting (redialing addresses this network may block),
    /// or Disconnected by a job of ours. A Disconnected of the user's (or WARP's app) never
    /// starts one. Connected doesn't disarm: it is Connected on the hotspot right after "Done".
    /// It does end "ours": once WARP has been on again, a later Disconnected is the user's.
    /// With nothing of ours running, it gives up (disarms, and the notice goes) after a
    /// Disconnected of the user's for `RESUME_AFTER` in a row (it would only fight them), and
    /// `RESUME_FOR` after it was armed.
    fn resume_tick(&mut self, now: Instant) -> bool {
        if self.resume_left == 0 {
            return false;
        }
        let w = &self.state.warp;
        let busy = w.activity.is_some() || w.job.is_some() || w.get != GetWarp::Idle;
        let status = w.status.as_deref();
        if !busy && self.armed_at.is_some_and(|t| now.saturating_duration_since(t) >= RESUME_FOR) {
            self.give_up_resume(&format!("{} min since it was armed", RESUME_FOR.as_secs() / 60));
            return false;
        }
        if !busy && status == Some("Disconnected") && !self.off_by_us {
            let since = *self.user_off_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= RESUME_AFTER {
                self.give_up_resume(&format!("WARP was turned off another way (Disconnected for {} s)", RESUME_AFTER.as_secs()));
                return false;
            }
        } else {
            self.user_off_since = None;
        }
        if busy || status == Some("Connected") {
            if !busy && status == Some("Connected") {
                self.off_by_us = false;
            }
            self.not_on_since = None;
            return false;
        }
        let since = *self.not_on_since.get_or_insert(now);
        if now.duration_since(since) < RESUME_AFTER {
            return false;
        }
        status == Some("Connecting") || (status == Some("Disconnected") && self.off_by_us)
    }
}

impl Model {
    /// On each status read (`net`: this PC's IPv4 address, None without a network): true when
    /// WARP is stuck at Connecting and Splitwire should look for an address that works, as the
    /// user could with "Try other addresses". WARP alone never does: it redials the address it
    /// is on for good. Only for a WARP that Splitwire turned on or gave its address, that is not
    /// meant to be off, with nothing of ours running, and not while the search after the hotspot
    /// setup is armed (`resume_tick` does the same job then). Waits longer after each search
    /// (`Heal::tries`, counted when one starts); starts over once WARP is on, or on another network.
    fn heal_tick(&mut self, now: Instant, net: Option<IpAddr>) -> bool {
        let w = &self.state.warp;
        let status = w.status.as_deref();
        if w.activity.is_some() || w.job.is_some() || w.get != GetWarp::Idle {
            self.heal.since = None;
            return false;
        }
        match status {
            Some("Connected") => (self.heal.since, self.heal.tries) = (None, 0),
            Some("Disconnected") => self.heal = Heal::default(), // off is off
            _ => {}
        }
        // An address of ours: WARP may have been started with it before Splitwire was.
        let ours = self.heal.ours || w.endpoint.as_ref().is_some_and(|ep| endpoints::candidates().contains(ep));
        if status != Some("Connecting") || net.is_none() || !ours || self.heal.off || self.resume_left > 0 || w.needs_hotspot || !w.full_tunnel {
            self.heal.since = None;
            return false;
        }
        if net != self.heal.net {
            (self.heal.net, self.heal.since, self.heal.tries) = (net, None, 0);
        }
        let since = *self.heal.since.get_or_insert(now);
        if now.saturating_duration_since(since) < HEAL_AFTER[self.heal.tries.min(HEAL_AFTER.len() - 1)] {
            return false;
        }
        self.heal.since = None;
        true
    }
}

/// Who started a WARP job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// The user (the switch, Try again, Try other addresses): clears a notice still up, and the
    /// automatic search after the hotspot setup.
    User,
    /// Splitwire, as part of something else (the setup after WARP connected, the disconnect after
    /// a late Stop).
    Splitwire,
    /// Splitwire's automatic search after the one-time hotspot setup (`Model::resume_tick`).
    Resume,
    /// Splitwire's automatic search for a WARP stuck at Connecting (`Model::heal_tick`).
    Heal,
}

enum Job {
    /// Kill orphan ciadpi, restore a snapshot left by a crash.
    Recover,
    /// Bring ciadpi and the proxy settings to `settings.want_on` (counted).
    Reconcile,
    /// Save the routing settings and apply them to the running bypass (counted).
    ApplyRouting,
    /// Validate normalised flags with a throwaway ciadpi, then save them.
    SaveFlags(String),
    PersistSettings,
    /// A check found the PAC not served for this SOCKS port; look again, fail if so.
    PacCheck(u16),
    Shutdown(Sender<()>),
}

impl Job {
    fn counted(&self) -> bool {
        matches!(self, Job::Reconcile | Job::ApplyRouting)
    }
    fn name(&self) -> &'static str {
        match self {
            Job::Recover => "recovery",
            Job::Reconcile => "turn on/off",
            Job::ApplyRouting => "routing update",
            Job::SaveFlags(_) => "flag validation",
            Job::PersistSettings => "saving settings",
            Job::PacCheck(_) => "PAC check",
            Job::Shutdown(_) => "shutdown",
        }
    }
}

struct Shared {
    model: Mutex<Model>,
    /// Never held together with `model`.
    settings: Mutex<Settings>,
    pac: PacServer,
    ciadpi: PathBuf,
    on_change: Box<dyn Fn(&State) + Send + Sync>,
    jobs: Sender<Job>,
    /// Held by whichever thread is delivering snapshots to `on_change`.
    notify_lock: Mutex<()>,
    dirty: AtomicBool,
    terminating: AtomicBool,
    panel_visible: AtomicBool,
    /// Asks a running WARP connect/search to stop.
    warp_stop: AtomicBool,
    /// Serialises Open at Login changes.
    login_lock: Mutex<()>,
    /// An update check is running.
    update_running: AtomicBool,
    /// Taken for the whole of `publish_update` (never inside `model` or `settings`).
    update_publish: Mutex<()>,
}

impl Shared {
    fn terminating(&self) -> bool {
        self.terminating.load(Ordering::SeqCst)
    }

    /// Changes the model, then tells the UI (outside the lock).
    fn update<R>(&self, f: impl FnOnce(&mut Model) -> R) -> R {
        let r = {
            let mut m = lock(&self.model);
            f(&mut m)
        };
        self.notify();
        r
    }

    /// Delivers the latest state to `on_change`, in order, from at most one thread at a time.
    /// A change made while another thread is delivering (or from inside the callback) only
    /// marks the state dirty; the delivering thread sends it on before it lets go.
    fn notify(&self) {
        // Once shutting down, the UI may be blocked waiting on us; it gets nothing more.
        if self.terminating() {
            return;
        }
        self.dirty.store(true, Ordering::SeqCst);
        loop {
            let guard = match self.notify_lock.try_lock() {
                Ok(g) => g,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => return,
            };
            while self.dirty.swap(false, Ordering::SeqCst) {
                let snapshot = lock(&self.model).state.clone();
                let _ = catch_unwind(AssertUnwindSafe(|| (self.on_change)(&snapshot)));
            }
            drop(guard);
            // A change may have landed between the last swap and the unlock.
            if !self.dirty.load(Ordering::SeqCst) {
                return;
            }
        }
    }

    /// Queues a job for the worker; counted jobs show the busy spinner until they finish.
    fn enqueue(&self, job: Job) {
        let counted = job.counted();
        if counted {
            self.update(|m| {
                m.pending += 1;
                m.state.busy = true;
            });
        }
        if self.jobs.send(job).is_err() && counted {
            self.finish_counted();
        }
    }

    fn finish_counted(&self) {
        self.update(|m| {
            m.pending = m.pending.saturating_sub(1);
            m.state.busy = m.pending > 0;
        });
    }

    fn persist(&self) {
        let s = lock(&self.settings).clone();
        if let Err(e) = s.save() {
            crate::log!("error: could not save the settings: {e}");
        }
    }

    /// Records what the user wants and queues a job to make it so.
    fn set_wanted(self: &Arc<Self>, on: bool) {
        lock(&self.settings).want_on = on;
        let kick = self.update(|m| {
            m.state.want_on = on;
            if on {
                m.state.phase = Phase::Starting;
                m.state.note = None;
            } else {
                m.state.phase = Phase::Stopping;
            }
            m.retarget_kick()
        });
        self.enqueue(Job::Reconcile);
        if kick {
            self.check();
        }
    }

    // -- Health check --------------------------------------------------------------------

    /// Checks the test sites on the current path (none: nothing to do).
    fn check(self: &Arc<Self>) {
        if self.terminating() {
            return;
        }
        let start = {
            let mut m = lock(&self.model);
            match (m.route, m.state.checking) {
                (Some(route), false) => {
                    m.state.checking = true;
                    Some((m.session, route))
                }
                _ => None,
            }
        };
        let Some((session, route)) = start else { return };
        self.notify();
        let sites = lock(&self.settings).sites.clone();
        let pac_url = self.pac.url();
        let sh = self.clone();
        let spawned = std::thread::Builder::new().name("splitwire-check".into()).spawn(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| match route {
                Route::Bypass { port, .. } => {
                    // Is Windows actually being told to use the proxy? (Fetch the PAC as it would.)
                    let pac_ok = pac::fetch_local(&pac_url).contains(&format!("127.0.0.1:{port}"));
                    Some((pac_ok, probe::probe_all(&sites, Some(port))))
                }
                // Direct, so only while WARP carries it: the cached status can be seconds old,
                // and a plain probe on the open network gets blocked servers blocked harder.
                // Read fresh before and after; a change in between voids the results.
                Route::Warp => {
                    if !warp::tunnelling() {
                        return None;
                    }
                    let via = probe::probe_all(&sites, None);
                    if !warp::tunnelling() {
                        return None;
                    }
                    Some((true, via))
                }
            }));
            let (pac_ok, via) = match outcome {
                Ok(Some(r)) => r,
                Ok(None) => {
                    sh.update(|m| m.state.checking = false);
                    crate::log!("check skipped: WARP is not connected in a full-tunnel mode");
                    sh.refresh_warp(true);
                    return;
                }
                Err(p) => {
                    sh.update(|m| m.state.checking = false);
                    crate::log!("error: the check failed: {}", panic_text(&*p));
                    return;
                }
            };
            enum Next { Nothing, Kick, RecheckPac(u16), Done(String) }
            let line = via.iter().map(|r| format!("{}={}", r.host, r.verdict.word())).collect::<Vec<_>>().join(" ");
            let next = sh.update(|m| {
                m.state.checking = false;
                // A check from an earlier path or session says nothing about this one.
                if m.route != Some(route) || m.session != session {
                    return if m.route.is_some() && m.state.results.is_empty() { Next::Kick } else { Next::Nothing };
                }
                if let (false, Route::Bypass { port, .. }) = (pac_ok, route) {
                    return Next::RecheckPac(port);
                }
                m.state.results = via;
                m.state.last_check = now_secs();
                Next::Done(line)
            });
            match next {
                Next::Nothing => {}
                Next::Kick => sh.check(),
                Next::RecheckPac(port) => sh.enqueue(Job::PacCheck(port)),
                Next::Done(line) => {
                    let via = match route {
                        Route::Bypass { .. } => "bypass",
                        Route::Warp => "WARP",
                    };
                    crate::log!("check via {via}: {line}")
                }
            }
        });
        if spawned.is_err() {
            self.update(|m| m.state.checking = false);
        }
    }

    // -- Open at Login -------------------------------------------------------------------

    fn refresh_login(self: &Arc<Self>) {
        let sh = self.clone();
        let _ = std::thread::Builder::new().name("splitwire-login".into()).spawn(move || {
            let _g = lock(&sh.login_lock);
            let enabled = catch_unwind(autostart::is_enabled).unwrap_or(false);
            sh.update(|m| m.state.login_enabled = enabled);
        });
    }

    fn set_login(self: &Arc<Self>, on: bool) {
        let sh = self.clone();
        let _ = std::thread::Builder::new().name("splitwire-login".into()).spawn(move || {
            let _g = lock(&sh.login_lock);
            sh.update(|m| m.state.login_message = None);
            let result = catch_unwind(|| autostart::set(on)).unwrap_or_else(|p| Err(panic_text(&*p)));
            let enabled = catch_unwind(autostart::is_enabled).unwrap_or(false);
            if let Err(e) = &result {
                crate::log!("could not change Open at Login: {e}");
            }
            // Linux: the --recover login entry is needed exactly while proxy settings are saved
            // and Open at Login is off, so it follows this switch too.
            let _ = catch_unwind(|| autostart::set_recovery(!settings::load_owned().is_empty()));
            sh.update(|m| {
                m.state.login_enabled = enabled;
                if result.is_err() {
                    // The reason is in the log.
                    m.state.login_message = Some(if on {
                        "Couldn't turn this on. Try again."
                    } else if cfg!(target_os = "linux") {
                        "Couldn't turn this off. Try again, or remove Splitwire from your desktop's startup apps."
                    } else {
                        "Couldn't turn this off. Try again, or turn Splitwire off in Task Manager > Startup apps."
                    }.to_string());
                }
            });
        });
    }

    // -- WARP ----------------------------------------------------------------------------

    /// Reads WARP's state on its own thread. The endpoint override only changes when we
    /// change it (or the user does in a terminal), so it is read on open and after actions.
    fn refresh_warp(self: &Arc<Self>, endpoint: bool) {
        if self.terminating() {
            return;
        }
        let mut endpoint = endpoint;
        let go = {
            let mut m = lock(&self.model);
            // WARP may not have answered when they were first asked for (it starts with the PC too).
            endpoint |= !m.warp_settings_read;
            if !m.state.warp.installed {
                false
            } else if m.warp_refreshing {
                if endpoint {
                    m.warp_refresh_again = true;
                }
                false
            } else {
                m.warp_refreshing = true;
                true
            }
        };
        if !go {
            return;
        }
        let sh = self.clone();
        let spawned = std::thread::Builder::new().name("splitwire-warp-status".into()).spawn(move || {
            let read = catch_unwind(|| warp::look(endpoint));
            // Only looked at while WARP is trying to connect (`heal_tick`).
            let connecting = matches!(&read, Ok((Some(status), _)) if status == "Connecting");
            let net = if connecting { catch_unwind(warp::local_ipv4).ok().flatten() } else { None };
            // Only tell the UI when something changed: this runs every few seconds.
            let (changed, again, kick, newly_connected, resume, heal) = {
                let mut m = lock(&sh.model);
                let before = m.state.warp.clone();
                m.warp_refreshing = false;
                if let Ok((status, settings)) = read {
                    let answered = status.is_some();
                    m.state.warp.status = status;
                    // With no answer, the settings are as they were, not empty.
                    if let Some((ep, mode)) = settings.filter(|_| answered) {
                        m.warp_settings_read = mode.is_some();
                        m.state.warp.full_tunnel = warp::full_tunnel(mode.as_deref());
                        m.state.warp.endpoint = ep;
                        m.state.warp.mode = mode;
                    }
                }
                m.state.warp.loaded = true;
                // WARP's own setup isn't done: it may need a hotspot, so once WARP is on, the
                // panel says the user can go back.
                if m.state.warp.status.as_deref().is_some_and(warp::status_needs_setup) {
                    m.state.warp.hotspot_trip = true;
                }
                let idle = m.state.warp.activity.is_none();
                let status_is = |want: &str| m.state.warp.status.as_deref() == Some(want);
                let (connected_now, disconnected_now) = (status_is("Connected"), status_is("Disconnected"));
                // "WARP is on" after a hotspot trip goes once WARP isn't on, unless Splitwire is
                // to turn it on again by itself (the panel then shows the real status).
                if idle && !connected_now && m.state.warp.notice == Some(Notice::OnAfterHotspot) && m.resume_left == 0 {
                    m.state.warp.notice = None;
                }
                // "WARP didn't turn off": turned off another way (in WARP's app, as the card says).
                if idle && disconnected_now && m.state.warp.problem == Some(Problem::DisconnectFailed) {
                    m.state.warp.problem = None;
                }
                let resume = m.resume_tick(Instant::now());
                let heal = m.heal_tick(Instant::now(), net);
                let moved = m.retarget();
                let kick = moved && m.route.is_some();
                let connected = |s: &Option<String>| s.as_deref() == Some("Connected");
                let newly_connected = !connected(&before.status) && connected(&m.state.warp.status) && m.state.warp.activity.is_none();
                (moved || m.state.warp != before, std::mem::take(&mut m.warp_refresh_again), kick, newly_connected, resume, heal)
            };
            if changed {
                sh.notify();
            }
            if again {
                sh.refresh_warp(true);
            }
            if resume {
                sh.resume();
            }
            if heal {
                sh.heal();
            }
            if newly_connected {
                // Connected, so Cloudflare is reachable: the time to finish a fresh WARP's setup
                // (its end does what `warp_came_on` does).
                if catch_unwind(warp::setup_rekey_needed).ok().flatten().is_some() {
                    sh.run_warp(WarpJob::Setup, Step::FinishingSetup, By::Splitwire, Box::new(warp_setup_key_job));
                } else {
                    sh.update(|m| {
                        if m.state.warp.activity.is_none() && m.state.warp.status.as_deref() == Some("Connected") {
                            m.warp_came_on();
                        }
                    });
                }
            }
            // Last: the setup above reconnects WARP, and the test sites must not be asked for
            // around it (with a job running there is no path to check, and its end checks).
            if kick {
                sh.check();
            }
        });
        if spawned.is_err() {
            lock(&self.model).warp_refreshing = false;
        }
    }

    /// WARP may have been installed (or removed) since the last look.
    fn refresh_installed(self: &Arc<Self>) {
        let installed = catch_unwind(warp::installed).unwrap_or(false);
        if lock(&self.model).state.warp.installed == installed {
            return;
        }
        crate::log!("Cloudflare WARP {}", if installed { "found" } else { "is no longer installed" });
        if !installed && lock(&self.settings).needs_hotspot {
            self.save_hotspot(false, 0, None);
        }
        let kick = self.update(|m| {
            m.warp_settings_read = false;
            m.state.warp.installed = installed;
            m.state.warp.loaded = !installed;
            m.state.warp.problem = None;
            if !installed {
                m.state.warp.status = None;
                m.state.warp.endpoint = None;
                m.state.warp.mode = None;
                m.state.warp.full_tunnel = false;
                m.state.warp.notice = None;
                m.disarm_resume("WARP is no longer installed");
            }
            m.retarget_kick()
        });
        if kick {
            self.check();
        }
        self.refresh_warp(true);
    }

    /// Saves the one-time hotspot flag (written by the worker, which owns settings.json) and
    /// shows it.
    fn save_hotspot(&self, needs: bool, failures: u32, device: Option<String>) {
        {
            let mut s = lock(&self.settings);
            s.needs_hotspot = needs;
            s.needs_hotspot_failures = failures;
            s.hotspot_device = device;
        }
        self.enqueue(Job::PersistSettings);
        self.update(|m| {
            m.state.warp.needs_hotspot = needs;
            m.state.warp.needs_hotspot_failures = failures;
            if !needs {
                m.state.warp.hotspot_detail = None;
            }
        });
    }

    /// At start: the saved hotspot flag may be stale (WARP removed, reset or set up again while
    /// Splitwire was closed). Checked once, on its own thread.
    fn recheck_hotspot(self: &Arc<Self>) {
        let device = {
            let s = lock(&self.settings);
            if !s.needs_hotspot {
                return;
            }
            s.hotspot_device.clone()
        };
        let sh = self.clone();
        let _ = std::thread::Builder::new().name("splitwire-hotspot-check".into()).spawn(move || {
            let gone = !catch_unwind(warp::installed).unwrap_or(true);
            if gone || catch_unwind(|| warp::hotspot_still_needed(device.as_deref())).ok().flatten() == Some(false) {
                crate::log!("WARP no longer needs its one-time hotspot setup{}", if gone { " (not installed)" } else { "" });
                sh.save_hotspot(false, 0, None);
            }
        });
    }

    /// Right after the key step of a connect or search left WARP a working key: if the hotspot
    /// card is up and the key now reads as a WireGuard one, the one-time setup is done. Shown at
    /// once, not when the job ends (which can take minutes more). True if so.
    fn key_ready(&self) -> bool {
        if !lock(&self.settings).needs_hotspot {
            return false;
        }
        // An unreadable key doesn't count: the flag stays until a later read says so.
        if !catch_unwind(warp::key_is_wireguard).unwrap_or(false) {
            return false;
        }
        crate::log!("WARP's one-time setup is done: its key works with WireGuard");
        self.save_hotspot(false, 0, None);
        // Stopped meanwhile: the key is done, but the user asked for WARP to stay off, so no
        // "Done" card promising WARP turns on by itself, and nothing armed.
        if self.warp_stop.load(Ordering::SeqCst) {
            crate::log!("WARP job was stopped; not showing Done or turning WARP on by itself");
            return false;
        }
        self.update(|m| {
            m.state.warp.notice = Some(Notice::SetupDone);
            m.arm_resume("the one-time setup is done");
        });
        true
    }

    /// The user was sent to a hotspot, Splitwire got WARP its WireGuard key there, and WireGuard
    /// then didn't connect on the hotspot (one without IPv4, say). The key is what the usual
    /// network needs, so it is kept and the setup counts as done: "Done", and WARP is turned on
    /// again by itself back on the usual network.
    fn setup_done_key_kept(&self) {
        if lock(&self.settings).needs_hotspot {
            self.save_hotspot(false, 0, None);
        }
        self.update(|m| {
            m.state.warp.notice = Some(Notice::SetupDone);
            m.state.warp.hotspot_trip = false; // "Done" says it all
            m.sent_to_hotspot = false;
            m.arm_resume("the one-time setup is done (WireGuard key kept)");
        });
    }

    /// "Get Cloudflare WARP": downloads Cloudflare's installer to Downloads, checks it is
    /// Cloudflare's, runs it and waits for it to close, then looks for WARP again. The
    /// installer asks for admin permission and WARP asks the user to accept its terms in its
    /// own app: Splitwire does neither for them. Nothing opens in the browser by itself.
    fn get_warp(self: &Arc<Self>) {
        if self.terminating() {
            return;
        }
        let started = self.update(|m| {
            if m.state.warp.installed || m.state.warp.get != GetWarp::Idle {
                return false;
            }
            m.state.warp.get = GetWarp::Downloading;
            m.state.warp.get_mb = 0;
            m.state.warp.problem = None;
            m.state.warp.notice = None;
            m.disarm_resume("getting WARP");
            true
        });
        if !started {
            return;
        }
        let sh = self.clone();
        let spawned = std::thread::Builder::new().name("splitwire-get-warp".into()).spawn(move || {
            // A panic is Splitwire's fault, not the network's: not shown as a blocked download.
            let outcome = catch_unwind(AssertUnwindSafe(|| sh.get_warp_job())).unwrap_or_else(|p| {
                crate::log!("error: getting WARP failed: {}", panic_text(&*p));
                Err(GetWarpError::Install(warp::InstallError::Other(None)))
            });
            if sh.terminating() {
                return;
            }
            let problem = match outcome {
                Ok(true) => None,
                Ok(false) => {
                    crate::log!("WARP installer cancelled");
                    None
                }
                Err(GetWarpError::Download { sign_in, detail }) => {
                    crate::log!("WARP download failed: {detail}");
                    Some(Problem::DownloadBlocked { sign_in, detail })
                }
                Err(GetWarpError::Install(e)) => {
                    crate::log!("WARP installer didn't finish: {e:?}");
                    Some(Problem::InstallFailed { code: e.code() })
                }
            };
            sh.update(|m| {
                m.state.warp.get = GetWarp::Idle;
                if !m.state.warp.installed {
                    if matches!(problem, Some(Problem::DownloadBlocked { .. })) {
                        m.state.warp.hotspot_trip = true;
                        m.sent_to_hotspot = true;
                    }
                    m.state.warp.problem = problem;
                }
            });
            sh.refresh_installed();
        });
        if spawned.is_err() {
            self.update(|m| m.state.warp.get = GetWarp::Idle);
        }
    }

    /// Linux: Cloudflare's package, installed from its own repository by `linux/get-warp.sh` as
    /// root (pkexec asks for the password). Nothing to download first: the package manager does.
    #[cfg(target_os = "linux")]
    fn get_warp_job(self: &Arc<Self>) -> Result<bool, GetWarpError> {
        if warp::installed() {
            return Ok(true);
        }
        self.update(|m| m.state.warp.get = GetWarp::Installing);
        crate::log!("installing Cloudflare WARP from Cloudflare's package repository (pkexec)");
        match warp::install_linux() {
            Ok(done) => Ok(done),
            Err(Ok(detail)) => Err(GetWarpError::Download { sign_in: false, detail }),
            Err(Err(e)) => Err(GetWarpError::Install(e)),
        }
    }

    /// Ok(true): the installer finished; Ok(false): the user cancelled it.
    #[cfg(not(target_os = "linux"))]
    fn get_warp_job(self: &Arc<Self>) -> Result<bool, GetWarpError> {
        let path = warp::installer_path();
        // An installer from an earlier try today (cancelled, say) is used again.
        let recent = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(24 * 3600));
        if !(recent && warp::check_installer(&path).is_ok()) {
            crate::log!("downloading Cloudflare WARP to {}", path.display());
            let to = self.clone();
            let mut progress = move |mb: u64| {
                let changed = {
                    let mut m = lock(&to.model);
                    let changed = m.state.warp.get_mb != mb;
                    m.state.warp.get_mb = mb;
                    changed
                };
                if changed {
                    to.notify();
                }
            };
            let stop = || self.terminating();
            warp::download_installer(&path, &mut progress, &stop)
                .map_err(|detail| GetWarpError::Download { sign_in: false, detail })?;
            if let Err(why) = warp::check_installer(&path) {
                let _ = std::fs::remove_file(&path);
                // Something came back, but not Cloudflare's installer: a sign-in or block page.
                return Err(GetWarpError::Download { sign_in: why == warp::NOT_CLOUDFLARE, detail: why });
            }
        }
        // Installed another way meanwhile: msiexec would only offer to repair or remove it.
        if warp::installed() {
            return Ok(true);
        }
        self.update(|m| m.state.warp.get = GetWarp::Installing);
        crate::log!("starting the WARP installer {}", path.display());
        warp::run_installer(&path).map_err(GetWarpError::Install)
    }

    /// "Open the installer again" while Cloudflare's installer is open (it may be behind other
    /// windows, or closed by mistake): opens the downloaded installer through the shell.
    fn open_installer(&self) {
        let path = warp::installer_path();
        if lock(&self.model).state.warp.get == GetWarp::Installing && path.is_file() {
            crate::log!("opening the WARP installer again");
            crate::open_path(&path.to_string_lossy());
        }
    }

    /// Runs a WARP action on its own thread, with its progress in `warp.activity`; one at a
    /// time. `by`: who started it (`By`); a user's action also clears a notice still up. Its
    /// failure becomes `warp.problem` unless it was stopped, the one-time setup finished during
    /// it (that notice wins), or it was an automatic search after the setup with a try left.
    fn run_warp(self: &Arc<Self>, kind: WarpJob, first: Step, by: By, job: WarpJobFn) {
        if self.terminating() {
            return;
        }
        let started = self.update(|m| {
            if !m.state.warp.installed || m.state.warp.activity.is_some() {
                return None;
            }
            match by {
                By::User => {
                    m.disarm_resume("the user started a WARP action");
                    m.state.warp.notice = None;
                }
                // Checked and counted here, with the job's start, so nothing can slip in between.
                By::Resume if m.resume_left == 0 => return None,
                By::Resume => {
                    m.resume_left -= 1;
                    crate::log!("WARP auto-resume: WARP isn't on; searching for an address (attempt {} of {RESUME_TRIES})",
                        RESUME_TRIES - m.resume_left);
                }
                // Looked at a moment ago: it may have come on, or been turned off, meanwhile.
                By::Heal if m.state.warp.status.as_deref() != Some("Connecting") => return None,
                By::Heal => m.heal.tries += 1,
                By::Splitwire => {}
            }
            m.heal.running = by == By::Heal;
            self.warp_stop.store(false, Ordering::SeqCst);
            m.not_on_since = None;
            m.user_off_since = None;
            m.state.warp.activity = Some(Activity::new(first));
            m.state.warp.job = Some(kind);
            m.state.warp.problem = None;
            // The user was sent to a hotspot: to download WARP, or for its setup (a NotSetUp
            // refusal from Turn WARP on counts: its card sends the user there). Not
            // `hotspot_trip`: a registration status seen by the poll sets that on any network.
            let hotspot = m.sent_to_hotspot || m.state.warp.needs_hotspot;
            Some((m.retarget_kick(), hotspot))
        });
        let Some((kick, hotspot)) = started else { return };
        if kick {
            self.check();
        }
        let resume = by == By::Resume;
        let sh = self.clone();
        let spawned = std::thread::Builder::new().name("splitwire-warp".into()).spawn(move || {
            let mut setup_done = false;
            let result = {
                let to = sh.clone();
                let done = &mut setup_done;
                let mut emit = move |e: Event| match e {
                    Event::Step(step) => to.update(|m| {
                        // Stopping stays until the job ends.
                        let stopping = matches!(m.state.warp.activity, Some(a) if a.step == Step::Stopping);
                        let same = matches!(m.state.warp.activity, Some(a) if a.step == step);
                        if !stopping && !same {
                            m.state.warp.activity = Some(Activity::new(step));
                        }
                    }),
                    Event::KeyReady => {
                        if to.key_ready() {
                            *done = true;
                        }
                    }
                    Event::SetupDone => {
                        to.setup_done_key_kept();
                        *done = true;
                    }
                };
                let stop_on = sh.clone();
                let stop = move || stop_on.warp_stop.load(Ordering::SeqCst) || stop_on.terminating();
                let mut cx = Ctx { emit: &mut emit, stop: &stop, hotspot };
                catch_unwind(AssertUnwindSafe(|| job(&mut cx))).unwrap_or_else(|p| {
                    crate::log!("error: WARP action failed: {}", panic_text(&*p));
                    Err(Fail::Problem(match kind {
                        WarpJob::Disconnect => Problem::DisconnectFailed,
                        WarpJob::Setup => Problem::ReconnectFailed,
                        _ => Problem::Refused { detail: Some(format!("internal error: {}", panic_text(&*p))) },
                    }))
                })
            };
            let stopped = sh.warp_stop.swap(false, Ordering::SeqCst);
            if stopped {
                // Whatever it got to, WARP ends off, not trying an address that doesn't answer.
                let off = catch_unwind(|| warp::disconnect_and_wait(5)).unwrap_or(false);
                crate::log!("WARP {} stopped; {}", if kind == WarpJob::Find { "endpoint search" } else { "connect" },
                    if off { "disconnected" } else { "it did not confirm the disconnect" });
            }
            // The one-time hotspot setup: needed now (the key step failed on this network), or
            // no longer (the key reads as a WireGuard one, the protocol was reset, or WARP has
            // a new registration).
            let (needs, failures, device) = {
                let s = lock(&sh.settings);
                (s.needs_hotspot, s.needs_hotspot_failures, s.hotspot_device.clone())
            };
            match &result {
                Err(Fail::NoKey(why)) if !stopped => {
                    crate::log!("WARP needs its one-time setup on another network (a phone's hotspot): {why}");
                    let id = catch_unwind(warp::device_id).ok().flatten().or(device);
                    sh.save_hotspot(true, if needs { failures.saturating_add(1) } else { 1 }, id);
                    let why = why.clone();
                    sh.update(|m| m.state.warp.hotspot_detail = Some(why));
                }
                _ if needs && !setup_done && catch_unwind(|| warp::hotspot_still_needed(device.as_deref())).ok().flatten() == Some(false) => {
                    crate::log!("WARP no longer needs its one-time hotspot setup");
                    sh.save_hotspot(false, 0, None);
                    // Fixed by this job (the automatic setup, say) rather than reset by the user:
                    // the card turns into "Done", as after the key step (not after a Stop or
                    // turning WARP off).
                    if catch_unwind(warp::key_is_wireguard).unwrap_or(false) {
                        setup_done = sh.update(|m| m.setup_done_at_job_end(kind, stopped));
                    }
                }
                _ => {}
            }
            // A fresh read, so the check path isn't decided on a status from before the action.
            let status = catch_unwind(warp::status).ok().flatten();
            let (kick, late_stop, turned_on) = sh.update(|m| {
                // Stop was clicked after the stop flag was read: disconnect next.
                let late_stop = !stopped && matches!(m.state.warp.activity, Some(a) if a.step == Step::Stopping);
                m.state.warp.activity = None;
                m.state.warp.job = None;
                m.state.warp.status = status;
                m.state.warp.loaded = true;
                m.not_on_since = None;
                m.user_off_since = None;
                let connected = m.state.warp.status.as_deref() == Some("Connected");
                let turned_on = result.is_ok() && connected && !late_stop && matches!(kind, WarpJob::Connect | WarpJob::Find);
                // Turned off by the user, here or (during a heal) elsewhere.
                let off = kind == WarpJob::Disconnect || stopped || late_stop || matches!(result, Err(Fail::Stopped));
                m.heal.ours = turned_on || (m.heal.ours && !off);
                m.heal.off = off && m.state.warp.status.as_deref() != Some("Disconnected");
                m.heal.running = false;
                match result {
                    Ok(()) if connected && kind != WarpJob::Disconnect && !late_stop => {
                        m.warp_came_on();
                        if resume {
                            // Back to the usual cards: "WARP is on".
                            m.disarm_resume("the automatic search worked; WARP is on");
                            m.state.warp.notice = None;
                        }
                    }
                    Err(Fail::Problem(mut problem)) if !stopped && !late_stop => {
                        if let Problem::NoAddress { in_a_row, .. } = &mut problem {
                            m.no_address_in_a_row += 1;
                            *in_a_row = m.no_address_in_a_row;
                        }
                        if matches!(problem, Problem::NotSetUp { .. }) {
                            // Its card sends the user to the hotspot (where a fresh WARP can
                            // finish its setup), so this is a trip there, for the key too.
                            m.state.warp.hotspot_trip = true;
                            m.sent_to_hotspot = true;
                        }
                        if setup_done {
                            // "Done. WARP is set up." already told the user to go back to their
                            // Wi-Fi: a failure on the hotspot after it isn't theirs to fix.
                            crate::log!("WARP action failed after the one-time setup was done (not shown): {problem:?}");
                        } else if resume && m.resume_left > 0 {
                            // The network may still be coming up (or wants a sign-in): again later.
                            crate::log!("WARP auto-resume: the search didn't work (not shown; trying again later): {problem:?}");
                        } else {
                            if resume {
                                // The notice gives way to the problem card (with Try again).
                                m.disarm_resume(&format!("the automatic searches didn't work: {problem:?}"));
                                m.state.warp.notice = None;
                            }
                            m.state.warp.problem = Some(problem);
                        }
                    }
                    Err(Fail::NoKey(_)) if resume && !stopped => {
                        // The hotspot card comes back (it is true again).
                        m.disarm_resume("WARP needs its one-time hotspot setup again");
                        m.state.warp.notice = None;
                    }
                    _ => {}
                }
                if resume && !connected && m.resume_left == 0 && m.state.warp.notice.is_some() {
                    // Nothing more will turn it on by itself: the notice no longer holds.
                    m.disarm_resume("no automatic searches left");
                    m.state.warp.notice = None;
                }
                // Splitwire's own job left WARP off after the setup: a Disconnected now is ours,
                // so the automatic search may turn WARP on (back on the usual network).
                if m.resume_left > 0 && !connected && !stopped && !late_stop && kind != WarpJob::Disconnect {
                    m.off_by_us = true;
                    crate::log!("WARP auto-resume: WARP is left {} after a job of Splitwire's",
                        m.state.warp.status.as_deref().unwrap_or("not answering"));
                }
                (m.retarget_kick(), late_stop, turned_on)
            });
            if late_stop {
                sh.run_warp(WarpJob::Disconnect, Step::TurningOff, By::Splitwire, Box::new(warp_disconnect_job));
            } else {
                sh.refresh_warp(true);
            }
            // The test sites once WARP stays up: asked for while it reconnects for a faster route,
            // they would go out in the clear. (That job's end checks them.)
            let reconnects = turned_on && sh.faster_route();
            if kick && !reconnects {
                sh.check();
            }
        });
        if spawned.is_err() {
            let kick = self.update(|m| {
                m.state.warp.activity = None;
                m.state.warp.job = None;
                m.retarget_kick()
            });
            if kick {
                self.check();
            }
        }
    }

    /// The status poll found WARP still not on after the one-time hotspot setup
    /// (`Model::resume_tick`): search for an address, as "Try other addresses" does, unless this
    /// PC has no way to WARP's IPv4 addresses yet (still on a hotspot without IPv4, or between
    /// networks); then the next poll looks again.
    fn resume(self: &Arc<Self>) {
        let route = catch_unwind(warp::ipv4_route).unwrap_or(true);
        let first_miss = {
            let mut m = lock(&self.model);
            let first = !route && !m.resume_no_route;
            m.resume_no_route = !route;
            first
        };
        if !route {
            if first_miss {
                crate::log!("WARP auto-resume: no IPv4 route yet; waiting");
            }
            return;
        }
        self.run_warp(WarpJob::Find, Step::trying(0, search_size()), By::Resume, Box::new(warp_find_job));
    }

    /// WARP is stuck at Connecting (`Model::heal_tick`): search for an address that works, if
    /// this network reaches the internet at all and WARP's key works with WireGuard.
    fn heal(self: &Arc<Self>) {
        let Ok(network) = catch_unwind(link::now) else { return };
        if network.rtt.is_none() {
            crate::log!("WARP is stuck at Connecting, but nothing answers on this network (no internet, or a sign-in page); looking again later");
            return;
        }
        if !catch_unwind(warp::may_heal).unwrap_or(false) {
            crate::log!("WARP is stuck at Connecting, but it is managed or its key isn't a WireGuard one; leaving it");
            lock(&self.model).heal.tries += 1;
            return;
        }
        // Measuring took a moment: it may have come on, or been turned off, meanwhile.
        if catch_unwind(warp::status).ok().flatten().as_deref() != Some("Connecting") {
            return;
        }
        crate::log!("WARP is stuck at Connecting; looking for an address that works");
        self.run_warp(WarpJob::Find, Step::trying(0, search_size()), By::Heal, Box::new(move |cx| warp_heal_job(cx, network)));
    }

    /// WARP has just been turned on: look whether its route is a slow one, while it is already
    /// in use. Only if a faster one is likely does WARP reconnect; true then.
    fn faster_route(self: &Arc<Self>) -> bool {
        let Some(slow) = catch_unwind(warp::check_route).ok().flatten() else { return false };
        let first = Step::Route { i: 2, n: warp::ROUTE_TRIES };
        self.run_warp(WarpJob::Route, first, By::Splitwire, Box::new(move |cx| warp_route_job(cx, slow)));
        true
    }

    /// Stop (the panel's link, the tray's "Stop connecting"): stops a connect or search while it
    /// tries addresses; WARP ends off. Never while WARP's setup is being changed. True if so.
    /// The user gave up: nothing turns WARP on by itself afterwards, and a notice saying it
    /// would goes.
    fn warp_stop_now(&self) -> bool {
        self.update(|m| match m.state.warp.activity {
            Some(a) if a.step.stoppable() && matches!(m.state.warp.job, Some(WarpJob::Connect | WarpJob::Find)) => {
                self.warp_stop.store(true, Ordering::SeqCst);
                m.state.warp.activity = Some(Activity::new(Step::Stopping));
                m.disarm_resume("the user clicked Stop");
                m.state.warp.notice = None;
                true
            }
            _ => false,
        })
    }

    /// Turn WARP off. While a job runs the switch is locked, so this only comes from an older
    /// UI or a script: it stops the job if Stop could, else waits for it.
    fn warp_off(self: &Arc<Self>) {
        if lock(&self.model).state.warp.job.is_some() {
            self.warp_stop_now();
        } else {
            self.run_warp(WarpJob::Disconnect, Step::TurningOff, By::User, Box::new(warp_disconnect_job));
        }
    }

    // -- Timers --------------------------------------------------------------------------

    /// Every 90 s a check (when the bypass or WARP is on); a WARP status read every 10 s, or
    /// every 2 s while the panel is open or WARP is trying to connect. After the PC wakes from sleep (the wall clock
    /// jumped), a check 8 s later, as on macOS.
    fn ticker(self: Arc<Self>) {
        let mut ticks: u64 = 0;
        let mut last = std::time::SystemTime::now();
        let mut wake_check_at: Option<u64> = None;
        while !self.terminating() {
            std::thread::sleep(TICK);
            ticks += 1;
            if self.terminating() {
                break;
            }
            let now = std::time::SystemTime::now();
            if now.duration_since(last).map(|d| d > Duration::from_secs(30)).unwrap_or(false) {
                crate::log!("woke from sleep; checking in 8 s");
                wake_check_at = Some(ticks + 16);
            }
            last = now;
            if ticks.is_multiple_of(CHECK_EVERY_TICKS) || wake_check_at == Some(ticks) {
                if wake_check_at == Some(ticks) {
                    wake_check_at = None;
                }
                self.check();
            }
            let idle_poll = ticks.is_multiple_of(WARP_IDLE_POLL_TICKS);
            if idle_poll {
                self.refresh_installed();
            }
            let soon = || self.panel_visible.load(Ordering::SeqCst)
                || lock(&self.model).state.warp.status.as_deref() == Some("Connecting");
            if idle_poll || (ticks.is_multiple_of(WARP_POLL_TICKS) && soon()) {
                self.refresh_warp(false);
            }
            if ticks.is_multiple_of(UPDATE_POLL_TICKS) {
                self.check_for_update(false);
            }
        }
    }

    /// Asks GitHub for the newest release on its own thread, once a day (an hour after a try
    /// that didn't get an answer). `force`: now, however recent the last one (the user just
    /// turned the checks on). Off while "Check for updates" is off.
    fn check_for_update(self: &Arc<Self>, force: bool) {
        let now = now_secs().unwrap_or(0);
        {
            let s = lock(&self.settings);
            let recent = update::recent(now, s.update_checked_at, update::EVERY_S)
                || update::recent(now, s.update_tried_at, update::RETRY_S);
            if !s.update_checks || (recent && !force) {
                return;
            }
        }
        if self.update_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let sh = self.clone();
        let spawned = std::thread::Builder::new().name("splitwire-update".into()).spawn(move || {
            lock(&sh.settings).update_tried_at = now;
            let latest = update::fetch_latest();
            if let Some(v) = &latest {
                crate::log!("update check: latest {v}, this is {}", update::VERSION);
                let mut s = lock(&sh.settings);
                s.update_checked_at = now;
                s.latest_version = Some(v.clone());
            }
            sh.enqueue(Job::PersistSettings);
            sh.publish_update();
            sh.update_running.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.update_running.store(false, Ordering::SeqCst);
        }
    }

    /// Shows the newest release GitHub reported if it's newer than this build, the banner
    /// wasn't closed for it, and the checks are on.
    fn publish_update(&self) {
        // Held from the settings read to the model write: a check's thread and a click
        // (close, the switch) can both publish, and the older read must not land last.
        let _order = lock(&self.update_publish);
        let (on, update) = {
            let s = lock(&self.settings);
            (s.update_checks, update_to_show(&s))
        };
        self.update(|m| {
            m.state.update_checks = on;
            m.state.update = update;
        });
    }
}

enum GetWarpError {
    /// Downloading the installer failed; `sign_in`: what came back isn't Cloudflare's
    /// installer (a sign-in or block page).
    Download { sign_in: bool, detail: String },
    /// The installer ran but didn't finish.
    Install(warp::InstallError),
}

/// What a WARP job tells the controller while it runs.
enum Event {
    Step(Step),
    /// The key step before connecting left WARP a key that works (or nothing needed doing).
    KeyReady,
    /// The setup re-key on a hotspot trip kept WARP's new WireGuard key although WireGuard didn't
    /// connect there (`rekey_if_fresh`): the one-time setup is done.
    SetupDone,
}

/// A WARP job's view of the controller: progress out, Stop in.
struct Ctx<'a> {
    emit: &'a mut dyn FnMut(Event),
    stop: &'a dyn Fn() -> bool,
    /// The user was sent to a hotspot (to download WARP, or for its one-time setup) when the
    /// job started.
    hotspot: bool,
}

impl Ctx<'_> {
    fn step(&mut self, step: Step) {
        (self.emit)(Event::Step(step));
    }

    fn stopped(&self) -> bool {
        (self.stop)()
    }

    /// WARP set to WireGuard needs a WireGuard key (`warp::ensure_wireguard_key`). Err: the key
    /// is still a MASQUE one (why, for "Technical details").
    fn key_step(&mut self) -> Result<(), String> {
        let emit = &mut *self.emit;
        match warp::ensure_wireguard_key(&mut || emit(Event::Step(Step::FinishingSetup))) {
            KeyStep::Failed(why) => Err(why),
            KeyStep::NotNeeded | KeyStep::Rekeyed => {
                (self.emit)(Event::KeyReady);
                Ok(())
            }
        }
    }
}

/// Why a WARP job ended without WARP doing what was asked.
enum Fail {
    Problem(Problem),
    /// WARP's key only works with MASQUE and getting a new one failed: the one-time hotspot
    /// setup (not a `Problem`: the card follows the saved flag).
    NoKey(String),
    /// Stop was clicked, or WARP was turned off elsewhere during a heal (or Splitwire is
    /// quitting).
    Stopped,
}

/// A WARP action, on its own thread.
type WarpJobFn = Box<dyn FnOnce(&mut Ctx<'_>) -> Result<(), Fail> + Send>;

/// WARP refused to connect: its setup isn't done, or something else (its words go under
/// "Technical details").
fn refused(why: String) -> Fail {
    Fail::Problem(if warp::refusal_needs_setup(&why) {
        Problem::NotSetUp { detail: why }
    } else {
        Problem::Refused { detail: Some(why) }
    })
}

/// WARP: connect as it is set up (with the saved endpoint override if there is one, else on
/// WARP's own addresses); if that doesn't connect (within `warp::TRY_SECONDS` at most), search
/// for a working endpoint. Trying WARP's own addresses first means an open network never gets
/// the override. WARP is asked to connect at once; what it is set to, and how slow this network
/// is, are read meanwhile.
fn warp_connect_job(cx: &mut Ctx<'_>) -> Result<(), Fail> {
    let started = Instant::now();
    let network = link::start();
    let (asked, setup) = warp::connect_and_read();
    let saved = setup.endpoint.is_some();
    // Set to WireGuard (by an earlier search) with a MASQUE key, WARP dials MASQUE and can't get
    // through where the search found WireGuard was needed. Re-key now: on a network that reaches
    // Cloudflare (a hotspot) this succeeds, even though there the plain connect below would work
    // over MASQUE and no search would run. A WARP still on MASQUE is left as it is.
    let mut no_key = None;
    if setup.needs_key() {
        no_key = cx.key_step().err(); // turns WARP off first
        if cx.stopped() {
            return Err(Fail::Stopped);
        }
        cx.step(Step::connecting(saved));
        warp::connect().map_err(refused)?;
    } else {
        asked.map_err(refused)?;
        cx.step(Step::connecting(saved));
        if setup.settled() {
            (cx.emit)(Event::KeyReady);
        }
    }
    if warp::wait_first_try(setup.settled(), &network, cx.stop) {
        crate::log!("WARP connected {} after {:.1} s",
            if saved { "with the saved endpoint" } else { "on its own addresses" }, started.elapsed().as_secs_f32());
        if let Some(ep) = &setup.endpoint {
            endpoints::remember(ep);
        }
        return if setup.settled() { Ok(()) } else { rekey_if_fresh(cx) };
    }
    if cx.stopped() {
        return Err(Fail::Stopped);
    }
    if let Some(why) = no_key {
        // Without a WireGuard key every endpoint fails the same way.
        crate::log!("WARP did not connect and has no WireGuard key; not searching");
        warp::disconnect_and_wait(5); // not left dialing MASQUE at addresses that don't answer
        return Err(Fail::NoKey(why));
    }
    crate::log!("WARP did not connect {} after {:.1} s; searching (last status: {})",
        if saved { "with the saved endpoint" } else { "on its own addresses" }, started.elapsed().as_secs_f32(), warp::status_detail());
    warp_search(cx, warp::Search { link: network.get(), just_failed: saved, ..Default::default() })
}

/// WARP connected (seen by the status poll, for example right after WARP's own setup).
fn warp_setup_key_job(cx: &mut Ctx<'_>) -> Result<(), Fail> {
    rekey_if_fresh(cx)
}

/// WARP has just connected, so Cloudflare is reachable: if it's a free WARP on Cloudflare's
/// default protocol with a MASQUE key, get it a WireGuard key now (`warp::setup_rekey`) and
/// connect again. Saves a second trip to a hotspot later on a network that only lets WireGuard
/// through. If WireGuard then doesn't connect here, puts MASQUE back, unless the user was sent
/// to a hotspot for this: then the WireGuard key is kept (it is what their usual network needs)
/// and the setup counts as done. Ok if WARP ends connected.
fn rekey_if_fresh(cx: &mut Ctx<'_>) -> Result<(), Fail> {
    if cx.stopped() {
        return Err(Fail::Stopped);
    }
    let Some(id) = warp::setup_rekey_needed() else { return Ok(()) };
    let rekeyed_from = {
        let emit = &mut *cx.emit;
        warp::setup_rekey(&id, &mut || emit(Event::Step(Step::FinishingSetup)))
    };
    if cx.stopped() {
        return Err(Fail::Stopped);
    }
    if warp::status().as_deref() == Some("Connected") {
        return Ok(()); // nothing was done after all
    }
    cx.step(Step::Reconnecting);
    warp::connect().map_err(refused)?;
    if warp::wait_connected(30, cx.stop) {
        crate::log!("WARP connected again {}", if rekeyed_from.is_some() { "over WireGuard" } else { "as before" });
        return Ok(());
    }
    let Some(before) = rekeyed_from else { return Err(Fail::Problem(Problem::ReconnectFailed)) };
    if cx.stopped() {
        return Err(Fail::Stopped);
    }
    if cx.hotspot {
        // A hotspot without IPv4, say. Going back to MASQUE would undo the very step the trip
        // was for; back on the usual network, Splitwire turns WARP on by itself.
        crate::log!("WARP did not connect over WireGuard here; keeping its WireGuard key (the user was sent to a hotspot for it)");
        warp::disconnect_and_wait(5); // not left dialing here
        (cx.emit)(Event::SetupDone);
        return Err(Fail::Problem(Problem::ReconnectFailed));
    }
    // No endpoint search here: Splitwire started this, not the user, and on this network MASQUE
    // works, so put that back rather than spend minutes.
    crate::log!("WARP did not connect over WireGuard here; going back to MASQUE");
    cx.step(Step::RestoringSettings);
    warp::undo_setup_rekey(&before);
    warp::connect().map_err(refused)?;
    if warp::wait_connected(30, cx.stop) {
        Ok(())
    } else {
        Err(Fail::Problem(Problem::ReconnectFailed))
    }
}

/// WARP is on, on a slow route: reconnect it until it lands on a fast one (`warp::settle_route`).
fn warp_route_job(cx: &mut Ctx<'_>, slow: warp::Slow) -> Result<(), Fail> {
    let stop = cx.stop;
    let emit = &mut *cx.emit;
    let n = warp::ROUTE_TRIES;
    match warp::settle_route(slow, &mut |i| emit(Event::Step(Step::Route { i, n })), stop) {
        Ok(_) => Ok(()),
        Err(why) => {
            crate::log!("WARP: {why}");
            if stop() { Err(Fail::Stopped) } else { Err(Fail::Problem(Problem::RouteFailed)) }
        }
    }
}

fn warp_find_job(cx: &mut Ctx<'_>) -> Result<(), Fail> {
    warp_search(cx, warp::Search::default())
}

/// The search for a WARP stuck at Connecting, which the user didn't ask for: if it finds
/// nothing, WARP goes back to trying by itself, as it was, and no problem is shown. If the user
/// turns WARP off meanwhile, in Cloudflare's app say, it stays off.
fn warp_heal_job(cx: &mut Ctx<'_>, network: Link) -> Result<(), Fail> {
    match warp_search(cx, warp::Search { link: Some(network), just_failed: true, yields: true, ..Default::default() }) {
        Err(Fail::Problem(_) | Fail::NoKey(_)) => {
            crate::log!("no address works on this network now; WARP keeps trying by itself");
            warp::connect().map_err(refused)
        }
        ended => ended,
    }
}

/// Disconnects and waits until WARP says so (asks twice).
fn warp_disconnect_job(_cx: &mut Ctx<'_>) -> Result<(), Fail> {
    if warp::disconnect_and_wait(5) {
        Ok(())
    } else {
        Err(Fail::Problem(Problem::DisconnectFailed))
    }
}

/// Looks for an address that works, trying `search_size()` at most.
fn warp_search(cx: &mut Ctx<'_>, search: warp::Search) -> Result<(), Fail> {
    // The search uses WireGuard: without a WireGuard key no endpoint can work.
    cx.key_step().map_err(Fail::NoKey)?;
    if cx.stopped() {
        return Err(Fail::Stopped);
    }
    let stop = cx.stop;
    let emit = &mut *cx.emit;
    let mut progress = |p: warp::Progress| emit(Event::Step(Step::Trying { i: p.i, n: p.n, left_s: p.left.as_secs() }));
    match warp::find_endpoint(warp::Search { max_tries: search_size(), ..search }, &mut progress, stop) {
        Ok(_) => Ok(()),
        Err(SearchEnd::Stopped | SearchEnd::TurnedOff) => Err(Fail::Stopped),
        Err(SearchEnd::Refused(why)) => Err(refused(why)),
        Err(SearchEnd::DialsMasque(version)) => Err(Fail::Problem(Problem::KeepsOtherSetting { version })),
        Err(SearchEnd::NoneWorked(tried)) => Err(Fail::Problem(Problem::NoAddress { tried, in_a_row: 0 })),
    }
}

// ---------------------------------------------------------------------------------------------
// The worker: owns ciadpi and every proxy setting change.

struct Worker {
    sh: Arc<Shared>,
    engine: Engine,
    /// Connections whose proxy settings we changed, with what they were before. Mirrors
    /// owned.json, which is always written before a connection is changed.
    owned: Vec<ConnSettings>,
}

impl Worker {
    fn run(mut self, rx: Receiver<Job>) {
        match catch_unwind(settings::load_owned) {
            Ok(owned) => self.owned = owned,
            Err(p) => crate::log!("error: could not read the saved proxy settings: {}", panic_text(&*p)),
        }
        loop {
            match rx.recv_timeout(TICK) {
                Ok(Job::Shutdown(reply)) => {
                    self.final_shutdown();
                    // Before any UI update: the caller is blocked in shutdown().
                    let _ = reply.send(());
                    self.mark_off();
                    return;
                }
                Ok(job) => {
                    let counted = job.counted();
                    if !self.sh.terminating() {
                        self.handle(job);
                    }
                    if counted {
                        self.sh.finish_counted();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.final_shutdown();
                    self.mark_off();
                    return;
                }
            }
            if !self.sh.terminating() {
                if let Err(p) = catch_unwind(AssertUnwindSafe(|| self.watch())) {
                    crate::log!("error: internal error while watching ciadpi: {}", panic_text(&*p));
                }
            }
        }
    }

    /// Runs one job; a panic is logged and, for on/off work, treated as a failure.
    fn handle(&mut self, job: Job) {
        let name = job.name();
        let on_off = matches!(job, Job::Reconcile | Job::ApplyRouting | Job::SaveFlags(_));
        let validating = matches!(job, Job::SaveFlags(_));
        let result = catch_unwind(AssertUnwindSafe(|| self.run_job(job)));
        let Err(p) = result else { return };
        let msg = format!("internal error during {name}: {}", panic_text(&*p));
        if validating {
            self.sh.update(|m| {
                m.state.validating_flags = false;
                m.state.flags_error = Some(msg.clone());
            });
        }
        if on_off {
            if catch_unwind(AssertUnwindSafe(|| self.fail(&msg))).is_err() {
                self.sh.update(|m| {
                    m.state.phase = Phase::Failed(msg.clone());
                    m.state.active_port = None;
                    m.retarget();
                });
            }
        } else {
            crate::log!("error: {msg}");
        }
    }

    fn run_job(&mut self, job: Job) {
        match job {
            Job::Recover => self.recover(),
            Job::Reconcile => self.reconcile(),
            Job::ApplyRouting => {
                self.sh.persist();
                if self.engine.is_running() {
                    let s = lock(&self.sh.settings).clone();
                    self.apply_pac(Some(self.engine.port()), &s);
                }
            }
            Job::SaveFlags(flags) => self.save_flags(flags),
            Job::PersistSettings => self.sh.persist(),
            Job::PacCheck(port) => {
                if !self.engine.is_running() || self.engine.port() != port {
                    return;
                }
                // Look again here: an off/on since the check makes the first look stale.
                if pac::fetch_local(&self.sh.pac.url()).contains(&format!("127.0.0.1:{port}")) {
                    return;
                }
                self.fail("the proxy auto-config file is not being served");
            }
            Job::Shutdown(_) => {} // handled in run()
        }
    }

    /// Between jobs: ciadpi death, or the PAC server dying while the bypass is on.
    fn watch(&mut self) {
        if let Some(msg) = self.engine.take_unexpected_exit() {
            self.fail(&msg);
            return;
        }
        if let Some(f) = self.sh.pac.failure() {
            if self.engine.is_running() {
                self.fail(&f);
            }
        }
    }

    /// Undo whatever an earlier run left behind if it was killed or crashed.
    fn recover(&mut self) {
        Engine::kill_orphans(&self.sh.ciadpi);
        if self.owned.is_empty() {
            autostart::set_recovery(false); // left from a session whose proxy settings went back
            return;
        }
        crate::log!("restoring proxy settings left by an earlier run");
        self.restore_owned();
    }

    /// Brings ciadpi and the proxy settings to `settings.want_on`.
    fn reconcile(&mut self) {
        if self.sh.terminating() {
            return;
        }
        self.sh.persist();
        let s = lock(&self.sh.settings).clone();
        if s.want_on {
            if !self.engine.is_running() {
                self.start_bypass(&s);
            } else if self.engine.flags() != s.flags {
                self.restart_in_place(&s);
            } else {
                self.publish(Phase::On, vpn_note(), false);
            }
        } else {
            self.shutdown_bypass();
            self.publish(Phase::Off, None, false);
        }
    }

    fn start_bypass(&mut self, s: &Settings) {
        let port = engine::free_port(SOCKS_PORT, &[self.sh.pac.port()]);
        let _ = self.engine.take_unexpected_exit(); // an earlier child's death isn't this one's
        if let Err(e) = self.engine.start(&s.flags, port) {
            self.fail(&e);
            return;
        }
        crate::log!("ciadpi started on 127.0.0.1:{port} with: {}", s.flags);
        if let Some(f) = self.sh.pac.failure() {
            self.fail(&f);
            return;
        }
        self.sh.pac.update(Some(port), &routing(s));

        // Remember what every connection had (never our own URL: "restore" would re-enable
        // us), and get it on disk before any of them changes.
        let connections = proxy::connections();
        let before = self.owned.len();
        let mut lan_error: Option<String> = None;
        for c in &connections {
            if self.owned.iter().any(|o| proxy::same_setting(o, c)) {
                continue; // already snapshotted (a restore that failed): keep the original
            }
            match proxy::get(c.as_deref()) {
                Ok(mut prev) => {
                    prev.connection = c.clone(); // the key for "already owned" and restore
                    if proxy::is_ours(prev.autoconfig_url.as_deref()) {
                        prev.autoconfig_url = None;
                        prev.flags &= !PROXY_TYPE_AUTO_PROXY_URL;
                        if prev.flags == 0 {
                            prev.flags = PROXY_TYPE_DIRECT;
                        }
                    }
                    self.owned.push(prev);
                }
                Err(e) => {
                    crate::log!("could not read the proxy settings of {}: {e}", conn_name(c));
                    if c.is_none() {
                        lan_error = Some(format!("could not read the proxy settings: {e}"));
                    }
                }
            }
        }
        if let Some(e) = lan_error {
            self.owned.truncate(before);
            self.fail(&e);
            return;
        }
        if let Err(e) = save_owned(&self.owned) {
            self.owned.truncate(before);
            self.fail(&format!("could not save the current proxy settings, so nothing was changed: {e}"));
            return;
        }

        let url = self.sh.pac.url();
        let mut set_on: Vec<String> = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        let mut lan_error: Option<String> = None;
        for o in self.owned.clone() {
            if self.sh.terminating() {
                break;
            }
            let name = conn_name(&o.connection);
            match proxy::set_pac(o.connection.as_deref(), &url) {
                Ok(()) => set_on.push(name),
                Err(e) => {
                    if o.connection.is_none() {
                        lan_error = Some(e.clone());
                    }
                    failed.push(format!("{name} ({e})"));
                }
            }
        }
        if !failed.is_empty() {
            crate::log!("could not set proxy on: {}", failed.join(", "));
        }
        if !set_on.is_empty() {
            crate::log!("proxy auto-config set on: {}", set_on.join(", "));
        }
        if self.sh.terminating() {
            return; // the shutdown job right behind puts everything back
        }
        if let Some(e) = lan_error {
            self.fail(&format!("could not set the system proxy: {e}"));
            return;
        }
        // ciadpi may have died while the settings were being changed.
        if let Some(msg) = self.engine.take_unexpected_exit() {
            self.fail(&msg);
            return;
        }
        if !self.engine.is_running() {
            self.fail("ciadpi stopped while starting");
            return;
        }
        self.publish(Phase::On, vpn_note(), false);
    }

    /// New flags on the running bypass: restart ciadpi on the same port, keeping the proxy
    /// settings. Earlier check results describe the old flags, so they are dropped.
    fn restart_in_place(&mut self, s: &Settings) {
        let port = self.engine.port();
        let _ = self.engine.take_unexpected_exit();
        match self.engine.start(&s.flags, port) {
            Ok(()) => {
                crate::log!("ciadpi restarted with: {}", s.flags);
                self.apply_pac(Some(port), s);
                self.publish(Phase::On, vpn_note(), true);
            }
            Err(e) => self.fail(&e),
        }
    }

    /// Updates the PAC script; when it changed and the bypass is on, points the owned
    /// connections at the new versioned URL so nothing keeps using a cached copy.
    fn apply_pac(&mut self, socks: Option<u16>, s: &Settings) {
        if !self.sh.pac.update(socks, &routing(s)) || socks.is_none() {
            return;
        }
        let url = self.sh.pac.url();
        for o in &self.owned {
            if let Err(e) = proxy::set_pac(o.connection.as_deref(), &url) {
                crate::log!("could not update proxy auto-config on {}: {e}", conn_name(&o.connection));
            }
        }
    }

    /// PAC to DIRECT first, then settings back, then the engine: never a moment where
    /// Windows is pointed at a dead proxy.
    fn shutdown_bypass(&mut self) {
        self.sh.pac.update(None, &[]);
        self.restore_owned();
        let was_running = self.engine.is_running();
        self.engine.stop(); // also when ciadpi already died, so its exit isn't reported as a failure
        let _ = self.engine.take_unexpected_exit();
        if was_running {
            crate::log!("ciadpi stopped");
        }
    }

    /// Puts every connection we changed back; keeps the ones that failed for next time.
    /// Never consults `terminating`: this is what quitting relies on.
    fn restore_owned(&mut self) {
        if self.owned.is_empty() {
            return;
        }
        self.owned = restore_snapshots(std::mem::take(&mut self.owned));
        if let Err(e) = save_owned(&self.owned) {
            crate::log!("error: could not save the proxy snapshot: {e}");
        }
    }

    fn fail(&mut self, msg: &str) {
        crate::log!("error: {msg}");
        self.shutdown_bypass();
        // ciadpi.exe gone, or Windows wouldn't start it: usually an antivirus.
        let blocked = !self.sh.ciadpi.is_file() || msg.starts_with("could not start ciadpi");
        self.sh.update(|m| m.state.ciadpi_blocked = blocked);
        self.publish(Phase::Failed(msg.to_string()), None, false);
    }

    /// Sends the new phase to the UI, and moves the checks to the path that is now active
    /// (the bypass when on; WARP if it is connected and the bypass went off or failed).
    /// `fresh` means ciadpi was restarted, so earlier results (and any check in flight) no
    /// longer apply.
    fn publish(&mut self, phase: Phase, note: Option<String>, fresh: bool) {
        let on = phase == Phase::On;
        let port = if on { Some(self.engine.port()) } else { None };
        let kick = self.sh.update(|m| {
            let off = phase == Phase::Off;
            m.state.phase = phase;
            m.state.active_port = port;
            if on {
                m.state.note = note;
            } else if off {
                m.state.note = None;
            }
            if fresh {
                m.route = None; // forces new results below
            }
            m.retarget();
            m.route.is_some() && m.state.results.is_empty()
        });
        if kick {
            self.sh.check();
        }
    }

    /// Validates with a throwaway ciadpi, never the running one; on the worker, so picking
    /// its port can't race a turn-on. Saved here, so a turn-on queued behind uses them.
    fn save_flags(&mut self, flags: String) {
        let mut busy = vec![self.sh.pac.port()];
        if self.engine.is_running() {
            busy.push(self.engine.port());
        }
        let mut test = Engine::new(self.sh.ciadpi.clone());
        let result = test.start(&flags, engine::free_port(19600, &busy));
        test.stop();
        let _ = test.take_unexpected_exit();
        if let Err(e) = result {
            self.sh.update(|m| {
                m.state.validating_flags = false;
                m.state.flags_error = Some(e);
            });
            return;
        }
        let want_on = {
            let mut s = lock(&self.sh.settings);
            s.flags = flags.clone();
            s.want_on
        };
        self.sh.persist();
        crate::log!("flags saved: {flags}");
        self.sh.update(|m| {
            m.state.validating_flags = false;
            m.state.flags = flags;
        });
        // Reconcile restarts ciadpi in place when it runs with other flags (or turns on
        // after a failure).
        if want_on {
            let restart = lock(&self.sh.model).state.phase == Phase::On;
            if restart {
                self.sh.enqueue(Job::Reconcile);
            } else {
                self.sh.set_wanted(true);
            }
        }
    }

    /// The last thing the worker does: put everything back, and save the settings (a
    /// skipped job may not have). Panics are contained so the caller waiting on `shutdown()`
    /// always gets its answer.
    fn final_shutdown(&mut self) {
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| self.shutdown_bypass())) {
            crate::log!("error: internal error during shutdown: {}", panic_text(&*p));
        }
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| self.sh.persist())) {
            crate::log!("error: could not save the settings: {}", panic_text(&*p));
        }
    }

    /// The state after shutdown (not sent to `on_change`: the app is going away).
    fn mark_off(&mut self) {
        self.sh.update(|m| {
            m.state.phase = Phase::Off;
            m.state.active_port = None;
            m.state.checking = false;
        });
    }
}

// ---------------------------------------------------------------------------------------------

pub struct Controller {
    sh: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
    /// Held for the whole of `shutdown`; true once it finished.
    shutdown_done: Mutex<bool>,
}

// Tauri keeps the controller in managed state, shared between threads.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Controller>();
};

impl Controller {
    /// Starts the PAC server and the worker, recovers from an earlier crash (kills orphan
    /// ciadpi, restores a leftover snapshot), turns on if `want_on`, starts the 90 s check timer.
    /// `ciadpi` is the path of ciadpi.exe (next to the app exe).
    pub fn start(ciadpi: PathBuf, on_change: Box<dyn Fn(&State) + Send + Sync>) -> Controller {
        crate::log::init();
        proxy::set_quitting(false); // a Controller started after another quit (the self-test)
        let settings = Settings::load();
        let pac = match PacServer::start(PAC_PORT) {
            Ok(p) => p,
            Err(e) => {
                crate::log!("PAC server failed: {e}");
                PacServer::failed(format!("the proxy auto-config server could not start: {e}"))
            }
        };
        pac.update(None, &[]);

        let installed = warp::installed();
        let state = State {
            phase: Phase::Off,
            want_on: settings.want_on,
            busy: false,
            active_port: None,
            results: Vec::new(),
            check_path: None,
            last_check: None,
            checking: false,
            note: None,
            ciadpi_blocked: false,
            warp: WarpState {
                installed,
                loaded: !installed,
                needs_hotspot: settings.needs_hotspot,
                needs_hotspot_failures: settings.needs_hotspot_failures,
                connect_s: connect_seconds(search_size()),
                search_s: seconds_left(0, search_size()),
                ..WarpState::default()
            },
            flags: settings.flags.clone(),
            default_flags: DEFAULT_FLAGS.to_string(),
            sites: settings.sites.clone(),
            default_sites: settings::default_sites(),
            routed: settings.routed.clone(),
            default_routed: settings::default_routed(),
            only_routed: settings.only_routed,
            validating_flags: false,
            flags_error: None,
            login_enabled: false,
            login_message: None,
            log_path: crate::log::path().display().to_string(),
            update_checks: settings.update_checks,
            update: update_to_show(&settings),
            version: update::VERSION.to_string(),
        };
        let want_on = settings.want_on;
        let (tx, rx) = mpsc::channel();
        let sh = Arc::new(Shared {
            model: Mutex::new(Model {
                state,
                session: 0,
                pending: 0,
                warp_refreshing: false,
                warp_refresh_again: false,
                route: None,
                no_address_in_a_row: 0,
                resume_left: 0,
                off_by_us: false,
                not_on_since: None,
                user_off_since: None,
                armed_at: None,
                resume_no_route: false,
                sent_to_hotspot: false,
                heal: Heal::default(),
            warp_settings_read: false,
            }),
            settings: Mutex::new(settings),
            pac,
            ciadpi: ciadpi.clone(),
            on_change,
            jobs: tx,
            notify_lock: Mutex::new(()),
            dirty: AtomicBool::new(false),
            terminating: AtomicBool::new(false),
            panel_visible: AtomicBool::new(false),
            warp_stop: AtomicBool::new(false),
            login_lock: Mutex::new(()),
            update_running: AtomicBool::new(false),
            update_publish: Mutex::new(()),
        });

        let worker = Worker { sh: sh.clone(), engine: Engine::new(ciadpi), owned: Vec::new() };
        let handle = match std::thread::Builder::new().name("splitwire-worker".into()).spawn(move || worker.run(rx)) {
            Ok(h) => Some(h),
            Err(e) => {
                let msg = format!("could not start the worker thread: {e}");
                crate::log!("error: {msg}");
                sh.update(|m| m.state.phase = Phase::Failed(msg));
                None
            }
        };

        sh.enqueue(Job::Recover);
        if want_on {
            sh.set_wanted(true);
        }
        let ticker = sh.clone();
        let _ = std::thread::Builder::new().name("splitwire-timer".into()).spawn(move || ticker.ticker());
        sh.refresh_login();
        sh.refresh_warp(true);
        sh.recheck_hotspot();
        sh.check_for_update(false);
        sh.notify();

        Controller { sh, worker: Mutex::new(handle), shutdown_done: Mutex::new(false) }
    }

    /// Returns at once.
    pub fn send(&self, command: Command) {
        let sh = &self.sh;
        if sh.terminating() {
            return;
        }
        match command {
            Command::SetOn(on) => sh.set_wanted(on),
            Command::Toggle => {
                let phase = lock(&sh.model).state.phase.clone();
                sh.set_wanted(!matches!(phase, Phase::On | Phase::Starting));
            }
            Command::CheckNow => sh.check(),
            Command::SaveFlags(text) => {
                let flags = engine::normalize_flags(&text);
                sh.update(|m| {
                    m.state.flags_error = None;
                    m.state.validating_flags = true;
                });
                sh.enqueue(Job::SaveFlags(flags));
            }
            Command::SaveSites(text) => {
                let list = probe::parse_hosts(&text);
                let list = if list.is_empty() { settings::default_sites() } else { list };
                lock(&sh.settings).sites = list.clone();
                sh.update(|m| {
                    m.state.sites = list;
                    m.session += 1; // a check in flight was for the old list
                    m.state.results.clear();
                    m.state.last_check = None;
                });
                sh.enqueue(Job::PersistSettings);
                sh.check();
            }
            Command::SaveRouted(text) => {
                let list = probe::parse_hosts(&text);
                let list = if list.is_empty() { settings::default_routed() } else { list };
                lock(&sh.settings).routed = list.clone();
                sh.update(|m| m.state.routed = list);
                sh.enqueue(Job::ApplyRouting);
            }
            Command::SetOnlyRouted(on) => {
                lock(&sh.settings).only_routed = on;
                sh.update(|m| m.state.only_routed = on);
                sh.enqueue(Job::ApplyRouting);
            }
            Command::WarpConnect => {
                let saved = lock(&sh.model).state.warp.endpoint.is_some();
                sh.run_warp(WarpJob::Connect, Step::connecting(saved), By::User, Box::new(warp_connect_job));
            }
            Command::WarpDisconnect => sh.warp_off(),
            Command::WarpStop => {
                sh.warp_stop_now();
            }
            Command::WarpFind => sh.run_warp(WarpJob::Find, Step::trying(0, search_size()), By::User, Box::new(warp_find_job)),
            Command::GetWarp => sh.get_warp(),
            Command::OpenInstaller => sh.open_installer(),
            Command::DismissNotice => sh.update(|m| m.state.warp.notice = None),
            Command::SetLogin(on) => sh.set_login(on),
            Command::SetUpdateChecks(on) => {
                lock(&sh.settings).update_checks = on;
                sh.enqueue(Job::PersistSettings);
                sh.publish_update();
                if on {
                    sh.check_for_update(true);
                }
            }
            Command::DismissUpdate => {
                {
                    let mut s = lock(&sh.settings);
                    s.dismissed_version = s.latest_version.clone();
                }
                sh.enqueue(Job::PersistSettings);
                sh.publish_update();
            }
            Command::PanelVisible(visible) => {
                sh.panel_visible.store(visible, Ordering::SeqCst);
                sh.refresh_login();
                if visible {
                    sh.refresh_installed();
                    sh.refresh_warp(true);
                }
            }
        }
    }

    pub fn state(&self) -> State {
        lock(&self.sh.model).state.clone()
    }

    /// Blocks until everything is put back (PAC to DIRECT, restore, stop ciadpi). For quit
    /// and WM_ENDSESSION. Queued jobs are skipped. Idempotent.
    pub fn shutdown(&self) {
        let mut done = lock(&self.shutdown_done);
        if *done {
            return;
        }
        proxy::set_quitting(true);
        // Before `terminating`, which makes a running WARP job give up and clear its `job`.
        let (warp_job, was_on) = {
            let m = lock(&self.sh.model);
            let w = &m.state.warp;
            let stopping = matches!(w.activity, Some(a) if a.step == Step::Stopping);
            (w.job, (m.heal.running || w.job == Some(WarpJob::Route)) && !stopping)
        };
        self.sh.terminating.store(true, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let finished = self.sh.jobs.send(Job::Shutdown(tx)).is_ok() && rx.recv_timeout(SHUTDOWN_TIMEOUT).is_ok();
        if finished {
            if let Some(h) = lock(&self.worker).take() {
                let _ = h.join();
            }
        } else {
            crate::log!("error: shutdown did not finish within {} s", SHUTDOWN_TIMEOUT.as_secs());
        }
        // A WARP connect or search of ours dies with the process, possibly with WARP set to
        // an endpoint that doesn't answer and stuck at "Connecting". It has been told to stop:
        // give it a moment to put WARP's own address back, then leave WARP disconnected unless
        // it got through. A connection that is up stays up (WARP is its own app, with its own
        // tray icon), and a WARP being healed stays as it was: on, trying by itself.
        if matches!(warp_job, Some(WarpJob::Connect | WarpJob::Find | WarpJob::Setup | WarpJob::Route)) {
            let asked = Instant::now();
            while lock(&self.sh.model).state.warp.job.is_some() && asked.elapsed() < WARP_JOB_STOPS {
                std::thread::sleep(Duration::from_millis(20));
            }
            if catch_unwind(warp::status).ok().flatten().as_deref() != Some("Connected") {
                if was_on {
                    crate::log!("quitting while Splitwire reconnects WARP: leaving it on");
                    let _ = catch_unwind(warp::connect);
                } else {
                    crate::log!("quitting during a WARP connect: disconnecting WARP");
                    let _ = catch_unwind(warp::disconnect);
                }
            }
        }
        *done = true;
    }
}

impl Drop for Controller {
    /// Dropping the controller without `shutdown()` still puts the system back.
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(unix, not(target_os = "linux")))]
    use std::time::Instant;

    #[cfg(all(unix, not(target_os = "linux")))]
    fn wait_for(c: &Controller, what: impl Fn(&State) -> bool, secs: u64) -> State {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let s = c.state();
            if what(&s) || Instant::now() > deadline {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn routing_only_when_asked() {
        let mut s = Settings { flags: String::new(), sites: vec![], routed: vec!["a.com".into()], ..Settings::default() };
        assert!(routing(&s).is_empty());
        s.only_routed = true;
        assert_eq!(routing(&s), vec!["a.com".to_string()]);
        assert_eq!(conn_name(&None), proxy::label(None));
        #[cfg(not(target_os = "linux"))]
        assert_eq!(conn_name(&None), "LAN");
        assert_eq!(conn_name(&Some("Work VPN".into())), "Work VPN");
    }

    #[test]
    fn update_banner_rules() {
        let mut s = Settings::default();
        assert_eq!(update_to_show(&s), None);
        s.latest_version = Some(update::VERSION.into());
        assert_eq!(update_to_show(&s), None, "not for the version running");
        s.latest_version = Some("999.0.0".into());
        assert_eq!(update_to_show(&s).map(|u| u.version), Some("999.0.0".into()));
        s.dismissed_version = Some("999.0.0".into());
        assert_eq!(update_to_show(&s), None, "closed for that release");
        s.latest_version = Some("999.1.0".into());
        assert!(update_to_show(&s).is_some(), "back for a newer one");
        s.update_checks = false;
        assert_eq!(update_to_show(&s), None, "not while the checks are off");
    }

    fn test_state() -> State {
        State {
            phase: Phase::Off,
            want_on: false,
            busy: false,
            active_port: None,
            results: Vec::new(),
            check_path: None,
            last_check: None,
            checking: false,
            note: None,
            ciadpi_blocked: false,
            warp: WarpState {
                installed: true,
                loaded: true,
                status: Some("Disconnected".into()),
                full_tunnel: true,
                ..WarpState::default()
            },
            flags: String::new(),
            default_flags: String::new(),
            sites: Vec::new(),
            default_sites: Vec::new(),
            routed: Vec::new(),
            default_routed: Vec::new(),
            only_routed: false,
            validating_flags: false,
            flags_error: None,
            login_enabled: false,
            login_message: None,
            log_path: String::new(),
            update_checks: true,
            update: None,
            version: String::new(),
        }
    }

    /// Bypass first, then WARP (only while connected and not mid-action), else no checks.
    #[test]
    fn check_path_follows_bypass_then_warp() {
        let mut s = test_state();
        assert_eq!(route_of(&s), None);
        s.warp.status = Some("Connecting".into());
        assert_eq!(route_of(&s), None);
        s.warp.status = Some("Connected".into());
        assert_eq!(route_of(&s), Some(Route::Warp));
        s.warp.activity = Some(Activity::new(Step::trying(1, 16)));
        assert_eq!(route_of(&s), None, "a search connects and disconnects as it goes");
        s.warp.activity = None;
        s.warp.full_tunnel = false;
        assert_eq!(route_of(&s), None, "DNS-only or proxy mode: a direct check would go out unprotected");
        s.warp.full_tunnel = true;
        s.phase = Phase::Starting;
        assert_eq!(route_of(&s), Some(Route::Warp));
        s.phase = Phase::On;
        s.active_port = Some(1080);
        assert_eq!(route_of(&s), Some(Route::Bypass { port: 1080, warp: true }));
        s.warp.status = Some("Disconnected".into());
        assert_eq!(route_of(&s), Some(Route::Bypass { port: 1080, warp: false }));
        s.phase = Phase::Failed("x".into());
        s.active_port = None;
        assert_eq!(route_of(&s), None);
        s.warp.installed = false;
        s.warp.status = None;
        assert_eq!(route_of(&s), None);
    }

    /// A path change drops the old results and bumps the session; no change keeps them.
    #[test]
    fn retarget_drops_results_on_a_new_path() {
        let mut m = test_model();
        assert!(!m.retarget());
        m.state.warp.status = Some("Connected".into());
        assert!(m.retarget_kick());
        assert_eq!((m.session, m.state.check_path), (1, Some(CheckPath::Warp)));
        m.state.results = vec![SiteResult { host: "a.com".into(), verdict: probe::Verdict::Pass, detail: "HTTP 200".into() }];
        m.state.last_check = Some(1);
        assert!(!m.retarget());
        assert_eq!(m.state.results.len(), 1);
        m.state.phase = Phase::On;
        m.state.active_port = Some(1080);
        assert!(m.retarget_kick());
        assert_eq!((m.session, m.state.check_path, m.state.results.len(), m.state.last_check), (2, Some(CheckPath::Bypass), 0, None));
        m.state.phase = Phase::Off;
        m.state.active_port = None;
        m.state.warp.status = Some("Disconnected".into());
        assert!(m.retarget());
        assert!(!m.retarget_kick());
        assert_eq!(m.state.check_path, None);
        assert_eq!(serde_json::to_string(&CheckPath::Warp).unwrap(), r#""warp""#);
        assert_eq!(serde_json::to_string(&WarpJob::Find).unwrap(), r#""find""#);
    }

    fn test_model() -> Model {
        Model {
            state: test_state(),
            session: 0,
            pending: 0,
            warp_refreshing: false,
            warp_refresh_again: false,
            route: None,
            no_address_in_a_row: 0,
            resume_left: 0,
            off_by_us: false,
            not_on_since: None,
            user_off_since: None,
            armed_at: None,
            resume_no_route: false,
            sent_to_hotspot: false,
            heal: Heal::default(),
            warp_settings_read: false,
        }
    }

    /// The panel's time estimates come from the same constants as the waits. Before the network
    /// is measured: 16 addresses at 10 + 2 s, then 3 at 18 + 2 s: 252 s, "up to 5 minutes"; with
    /// the first try before it, 272 s, "up to 5 minutes".
    #[test]
    fn time_estimates() {
        assert_eq!(search_size(), 16);
        assert_eq!(warp::TRY_SECONDS, 18);
        assert_eq!(seconds_left(0, 16), 252, "before the first try: the whole search");
        assert_eq!(seconds_left(1, 16), 252);
        assert_eq!(seconds_left(3, 16), 228);
        assert_eq!(seconds_left(16, 16), 72);
        assert_eq!(connect_seconds(16), 272);
        assert_eq!(connect_seconds(16).div_ceil(60), 5);
        assert_eq!(Step::trying(3, 16), Step::Trying { i: 3, n: 16, left_s: 228 });
        assert!(Step::connecting(false).stoppable() && Step::trying(2, 16).stoppable());
        for s in [Step::FinishingSetup, Step::Reconnecting, Step::Route { i: 2, n: 4 }, Step::RestoringSettings, Step::TurningOff, Step::Stopping] {
            assert!(!s.stoppable(), "{s:?}");
        }
    }

    /// The JSON the panel reads.
    #[test]
    fn warp_json() {
        let a = Activity { step: Step::trying(3, 16), started_ms: 5 };
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"{"kind":"trying","i":3,"n":16,"left_s":228,"started_ms":5}"#);
        let a = Activity { step: Step::Route { i: 2, n: 4 }, started_ms: 5 };
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"{"kind":"route","i":2,"n":4,"started_ms":5}"#);
        let a = Activity { step: Step::FinishingSetup, started_ms: 5 };
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"{"kind":"finishing_setup","started_ms":5}"#);
        let a = Activity { step: Step::Connecting { saved: true, max_s: 374 }, started_ms: 1 };
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"{"kind":"connecting","saved":true,"max_s":374,"started_ms":1}"#);
        assert_eq!(serde_json::to_string(&Problem::NoAddress { tried: 16, in_a_row: 2 }).unwrap(), r#"{"kind":"no_address","tried":16,"in_a_row":2}"#);
        assert_eq!(serde_json::to_string(&Problem::ReconnectFailed).unwrap(), r#"{"kind":"reconnect_failed"}"#);
        assert_eq!(serde_json::to_string(&Problem::RouteFailed).unwrap(), r#"{"kind":"route_failed"}"#);
        assert_eq!(serde_json::to_string(&Problem::DownloadBlocked { sign_in: true, detail: "x".into() }).unwrap(),
            r#"{"kind":"download_blocked","sign_in":true,"detail":"x"}"#);
        assert_eq!(serde_json::to_string(&Problem::KeepsOtherSetting { version: None }).unwrap(), r#"{"kind":"keeps_other_setting","version":null}"#);
        assert_eq!(serde_json::to_string(&Notice::SetupDone).unwrap(), r#""setup_done""#);
        assert_eq!(serde_json::to_string(&Notice::OnAfterHotspot).unwrap(), r#""on_after_hotspot""#);
        assert_eq!(serde_json::to_string(&WarpJob::Setup).unwrap(), r#""setup""#);
        assert_eq!(serde_json::to_string(&WarpJob::Route).unwrap(), r#""route""#);
    }

    /// A WARP that Splitwire turned on and that is stuck at Connecting gets a search by itself:
    /// not at once, less and less often, never against the user, and only for an address of ours.
    #[test]
    fn heals_a_stuck_warp() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let home: Option<IpAddr> = "192.168.1.5".parse().ok();
        let campus: Option<IpAddr> = "10.20.0.7".parse().ok();
        let set = |m: &mut Model, status: &str| m.state.warp.status = Some(status.to_string());
        let mut m = test_model();
        // A tick that says so starts a search, which counts (`run_warp`).
        fn heals(m: &mut Model, now: Instant, net: Option<IpAddr>) -> bool {
            let due = m.heal_tick(now, net);
            m.heal.tries += usize::from(due);
            due
        }
        m.state.warp.full_tunnel = true;
        m.heal.ours = true;
        set(&mut m, "Connecting");
        assert!(!heals(&mut m, at(0), home));
        assert!(!heals(&mut m, at(24), home));
        assert!(heals(&mut m, at(25), home));
        // Found nothing: two minutes, then five.
        assert!(!heals(&mut m, at(30), home));
        assert!(!heals(&mut m, at(140), home));
        assert!(heals(&mut m, at(150), home));
        assert!(!heals(&mut m, at(160), home));
        assert!(!heals(&mut m, at(400), home));
        assert!(heals(&mut m, at(460), home));
        // Another network: soon again.
        assert!(!heals(&mut m, at(470), campus));
        assert!(heals(&mut m, at(495), campus));
        // Without a network it waits, and the wait doesn't count.
        assert!(!heals(&mut m, at(500), None));
        assert!(!heals(&mut m, at(900), None));
        assert!(!heals(&mut m, at(901), campus));
        // On in between: starts over.
        set(&mut m, "Connected");
        assert!(!heals(&mut m, at(910), None));
        set(&mut m, "Connecting");
        assert!(!heals(&mut m, at(920), campus));
        assert!(heals(&mut m, at(945), campus));
        // Due, but no search ran (no internet yet): no longer wait the next time.
        assert!(!m.heal_tick(at(946), home) && m.heal_tick(at(971), home));
        assert!(!m.heal_tick(at(972), home) && m.heal_tick(at(997), home));
        // While a job of ours runs, never; the wait starts after it.
        m.state.warp.activity = Some(Activity::new(Step::trying(1, 16)));
        assert!(!heals(&mut m, at(2000), campus));
        m.state.warp.activity = None;
        assert!(!heals(&mut m, at(2001), campus));
        // The user turned WARP off, then on in WARP's own app, on WARP's own addresses: theirs.
        set(&mut m, "Disconnected");
        assert!(!heals(&mut m, at(2002), None));
        set(&mut m, "Connecting");
        assert!(!heals(&mut m, at(2003), campus));
        assert!(!heals(&mut m, at(9000), campus));
        // ... but on an address Splitwire found, it is ours (WARP starts with the computer).
        m.state.warp.endpoint = Some("188.114.97.1:854".to_string());
        assert!(!heals(&mut m, at(9001), campus));
        assert!(heals(&mut m, at(9030), campus));
        m.state.warp.endpoint = Some("203.0.113.9:2408".to_string());
        assert!(!heals(&mut m, at(9031), campus));
        assert!(!heals(&mut m, at(20000), campus));
        // Turned off here, but WARP never said so: not undone, until it reads off.
        m.heal = Heal { ours: true, off: true, ..Heal::default() };
        assert!(!heals(&mut m, at(20001), campus));
        assert!(!heals(&mut m, at(20900), campus));
        set(&mut m, "Disconnected");
        assert!(!heals(&mut m, at(20901), None));
        assert!(!m.heal.off);
        set(&mut m, "Connecting");
        // The search after the hotspot setup and the hotspot card come first.
        m.heal.ours = true;
        m.arm_resume("test");
        assert!(!heals(&mut m, at(20910), campus));
        assert!(!heals(&mut m, at(30000), campus));
        m.disarm_resume("test");
        m.state.warp.needs_hotspot = true;
        assert!(!heals(&mut m, at(30001), campus));
        assert!(!heals(&mut m, at(40000), campus));
    }

    /// WARP connected by any route: the problem goes, the no-address count restarts, and after
    /// a trip to a hotspot the panel says the user can go back (once), unless "Done" is up.
    #[test]
    fn warp_came_on_clears_and_notices() {
        let mut m = test_model();
        m.no_address_in_a_row = 3;
        m.state.warp.problem = Some(Problem::NoAddress { tried: 16, in_a_row: 3 });
        m.warp_came_on();
        assert_eq!((m.no_address_in_a_row, m.state.warp.problem.clone(), m.state.warp.notice), (0, None, None));
        assert_eq!(m.resume_left, 0, "not armed without a hotspot trip");
        m.state.warp.hotspot_trip = true;
        m.sent_to_hotspot = true;
        m.warp_came_on();
        assert_eq!((m.state.warp.hotspot_trip, m.state.warp.notice), (false, Some(Notice::OnAfterHotspot)));
        assert!(!m.sent_to_hotspot, "the trip is over");
        assert_eq!(m.resume_left, RESUME_TRIES, "\"WARP is on\" after a hotspot trip arms the automatic search");
        m.disarm_resume("test");
        m.state.warp.notice = Some(Notice::SetupDone);
        m.state.warp.hotspot_trip = true;
        m.warp_came_on();
        assert_eq!((m.state.warp.hotspot_trip, m.state.warp.notice), (false, Some(Notice::SetupDone)));
        assert_eq!(m.resume_left, 0, "only when the notice is posted");
    }

    /// After the hotspot setup: an automatic search starts once WARP has read Connecting (or
    /// Disconnected by a job of ours) for 30 s with nothing of ours running. Never for a plain
    /// Disconnected, a missing status, or while connected, busy or not armed.
    #[test]
    fn resume_fires_only_when_due() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut m = test_model();
        m.state.warp.status = Some("Connecting".into());
        assert!(!m.resume_tick(at(0)) && !m.resume_tick(at(60)), "not armed");
        assert_eq!(m.not_on_since, None);

        m.arm_resume("test");
        m.state.warp.status = Some("Connected".into());
        assert!(!m.resume_tick(at(0)) && !m.resume_tick(at(100)), "connected (on the hotspot)");
        assert_eq!(m.resume_left, RESUME_TRIES, "Connected doesn't disarm");

        // Back on the usual network: WARP redials and sits at Connecting.
        m.state.warp.status = Some("Connecting".into());
        assert!(!m.resume_tick(at(100)));
        assert!(!m.resume_tick(at(129)));
        assert!(m.resume_tick(at(130)));
        // A blip of Connected restarts the 30 s.
        m.state.warp.status = Some("Connected".into());
        assert!(!m.resume_tick(at(131)));
        m.state.warp.status = Some("Connecting".into());
        assert!(!m.resume_tick(at(132)) && !m.resume_tick(at(161)) && m.resume_tick(at(162)));

        // Busy: a job of ours, or getting WARP.
        m.not_on_since = None;
        m.state.warp.activity = Some(Activity::new(Step::trying(1, 16)));
        assert!(!m.resume_tick(at(200)) && !m.resume_tick(at(300)));
        m.state.warp.activity = None;
        m.state.warp.get = GetWarp::Downloading;
        assert!(!m.resume_tick(at(300)) && !m.resume_tick(at(400)));
        m.state.warp.get = GetWarp::Idle;

        // A plain Disconnected (the user, or WARP's app) never; one of ours does.
        let mut m = test_model();
        m.arm_resume("test");
        m.state.warp.status = Some("Disconnected".into());
        assert!(!m.resume_tick(at(0)) && !m.resume_tick(at(29)));
        assert_eq!(m.resume_left, RESUME_TRIES, "under 30 s: still armed");
        m.off_by_us = true;
        assert!(m.resume_tick(at(30)));
        assert!(m.user_off_since.is_none(), "ours: not the user's");
        // A lagging Connecting read between ours and Disconnected keeps it ours.
        m.state.warp.status = Some("Connecting".into());
        assert!(m.resume_tick(at(31)));
        m.state.warp.status = Some("Disconnected".into());
        assert!(m.off_by_us && m.resume_tick(at(100)));
        assert_eq!(m.resume_left, RESUME_TRIES, "a Disconnected of ours never disarms");
        // Connected while a job of ours runs: still ours.
        m.state.warp.status = Some("Connected".into());
        m.state.warp.activity = Some(Activity::new(Step::trying(1, 16)));
        assert!(!m.resume_tick(at(104)) && m.off_by_us);
        m.state.warp.activity = None;
        // WARP on again (WARP's app, say): a later Disconnected is the user's, never ours.
        assert!(!m.resume_tick(at(105)) && !m.off_by_us);
        assert_eq!(m.resume_left, RESUME_TRIES, "Connected still doesn't disarm");
        m.state.warp.status = Some("Disconnected".into());
        assert!(!m.resume_tick(at(106)) && !m.resume_tick(at(206)));
        assert_eq!(m.resume_left, 0, "the user's Disconnected for 30 s gives up");

        // WARP not answering: never.
        let mut m = test_model();
        m.arm_resume("test");
        m.off_by_us = true;
        m.state.warp.status = None;
        assert!(!m.resume_tick(at(0)) && !m.resume_tick(at(100)));

        // Arming again starts fresh; disarming stops it.
        m.state.warp.status = Some("Connecting".into());
        m.not_on_since = Some(at(0));
        m.arm_resume("test");
        assert!(!m.off_by_us && m.not_on_since.is_none());
        assert!(!m.resume_tick(at(100)) && m.resume_tick(at(130)));
        m.disarm_resume("test");
        assert!(!m.resume_tick(at(1000)));
    }

    /// The automatic search doesn't fight a user who turned WARP off another way: a Disconnected
    /// that isn't ours, for 30 s in a row with nothing of ours running, disarms it and the notice
    /// goes. Anything else in between (Connecting, ours, busy) restarts the 30 s.
    #[test]
    fn resume_gives_up_when_the_user_turns_warp_off() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut m = test_model();
        m.arm_resume("test");
        m.state.warp.notice = Some(Notice::SetupDone);
        m.state.warp.status = Some("Disconnected".into());
        assert!(!m.resume_tick(at(0)) && !m.resume_tick(at(20)));
        // A Connecting read restarts the 30 s.
        m.state.warp.status = Some("Connecting".into());
        assert!(!m.resume_tick(at(21)));
        m.state.warp.status = Some("Disconnected".into());
        assert!(!m.resume_tick(at(22)) && !m.resume_tick(at(51)));
        assert_eq!((m.resume_left, m.state.warp.notice), (RESUME_TRIES, Some(Notice::SetupDone)));
        assert!(!m.resume_tick(at(52)));
        assert_eq!((m.resume_left, m.state.warp.notice), (0, None), "disarmed; the notice goes");
        assert!(m.user_off_since.is_none() && m.armed_at.is_none());
        assert!(!m.resume_tick(at(500)));

        // Busy (a job of ours, getting WARP) never gives up, however long.
        let mut m = test_model();
        m.arm_resume("test");
        m.state.warp.notice = Some(Notice::OnAfterHotspot);
        m.state.warp.status = Some("Disconnected".into());
        m.state.warp.job = Some(WarpJob::Find);
        assert!(!m.resume_tick(at(0)) && !m.resume_tick(at(100)));
        m.state.warp.job = None;
        m.state.warp.get = GetWarp::Installing;
        assert!(!m.resume_tick(at(100)) && !m.resume_tick(at(200)));
        m.state.warp.get = GetWarp::Idle;
        assert_eq!((m.resume_left, m.state.warp.notice), (RESUME_TRIES, Some(Notice::OnAfterHotspot)));
        // Idle again: the 30 s start now.
        assert!(!m.resume_tick(at(201)) && !m.resume_tick(at(230)));
        assert_eq!(m.resume_left, RESUME_TRIES);
        assert!(!m.resume_tick(at(231)));
        assert_eq!((m.resume_left, m.state.warp.notice), (0, None));
    }

    /// The automatic search ends an hour after it was armed (when nothing of ours runs), and
    /// the notice goes with it. Arming again starts a new hour.
    #[test]
    fn resume_expires_after_an_hour() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut m = test_model();
        m.arm_resume("test");
        m.armed_at = Some(at(0));
        m.state.warp.notice = Some(Notice::SetupDone);
        m.state.warp.status = Some("Connected".into());
        assert!(!m.resume_tick(at(3599)));
        assert_eq!(m.resume_left, RESUME_TRIES);
        // A search of ours running at the hour: it ends first.
        m.state.warp.status = Some("Connecting".into());
        m.state.warp.activity = Some(Activity::new(Step::trying(4, 16)));
        assert!(!m.resume_tick(at(3600)));
        assert_eq!(m.resume_left, RESUME_TRIES);
        m.state.warp.activity = None;
        // Due to fire (Connecting since well over 30 s), but the hour is up: it gives up.
        m.not_on_since = Some(at(3000));
        assert!(!m.resume_tick(at(3601)));
        assert_eq!((m.resume_left, m.state.warp.notice), (0, None));
        assert!(m.armed_at.is_none());
        m.arm_resume("again");
        assert!(m.armed_at.is_some_and(|t| t >= t0), "a new hour");
    }

    /// The job-end "Done. WARP is set up." (and the automatic search after it) only for a job
    /// that wasn't stopped and wasn't turning WARP off.
    #[test]
    fn setup_done_at_job_end_only_for_a_finished_connect() {
        for kind in [WarpJob::Connect, WarpJob::Find, WarpJob::Setup] {
            let mut m = test_model();
            assert!(m.setup_done_at_job_end(kind, false), "{kind:?}");
            assert_eq!((m.state.warp.notice, m.resume_left), (Some(Notice::SetupDone), RESUME_TRIES), "{kind:?}");
        }
        let mut m = test_model();
        assert!(!m.setup_done_at_job_end(WarpJob::Disconnect, false));
        assert!(!m.setup_done_at_job_end(WarpJob::Connect, true), "stopped");
        m.state.warp.activity = Some(Activity::new(Step::Stopping));
        assert!(!m.setup_done_at_job_end(WarpJob::Find, false), "Stop clicked late");
        assert_eq!((m.state.warp.notice, m.resume_left), (None, 0));
    }

    /// WARP's refusals: its setup isn't done (the hotspot may help), or something else.
    #[test]
    fn refusals_are_classified() {
        let Fail::Problem(p) = refused("Error: Missing registration.".into()) else { panic!() };
        assert_eq!(p, Problem::NotSetUp { detail: "Error: Missing registration.".into() });
        let Fail::Problem(p) = refused("warp-cli connect failed.".into()) else { panic!() };
        assert_eq!(p, Problem::Refused { detail: Some("warp-cli connect failed.".into()) });
    }

    #[test]
    fn phase_json() {
        assert_eq!(serde_json::to_string(&Phase::On).unwrap(), r#"{"kind":"on"}"#);
        assert_eq!(serde_json::to_string(&Phase::Failed("x".into())).unwrap(), r#"{"kind":"failed","message":"x"}"#);
    }

    /// End to end, in two parts. 1: a ciadpi path that doesn't exist: turning on fails
    /// cleanly and keeps want_on. 2: a shell script standing in for ciadpi: on, restart in
    /// place on new flags, forbidden flags refused, ciadpi death -> Failed, off. On macOS the
    /// proxy layer is a stub, so no system setting is touched; never a real ciadpi path,
    /// since kill_orphans would kill a running Splitwire's.
    #[test]
    #[ignore = "writes the shared demo settings file (temp dir/Splitwire) and takes ~15 s; run with --ignored"]
    // Not on Linux: there the proxy layer is real and this would change the desktop's
    // settings (the Linux selftest covers the controller end to end instead).
    #[cfg(all(unix, not(target_os = "linux")))]
    fn end_to_end_with_fake_ciadpi() {
        use std::os::unix::fs::PermissionsExt;

        // Part 1.
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = calls.clone();
        let c = Controller::start(
            PathBuf::from("/nonexistent/splitwire-test/ciadpi"),
            Box::new(move |_s: &State| {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let s = wait_for(&c, |s| !s.busy, 10);
        let (orig_on, orig_flags) = (s.want_on, s.flags.clone());
        c.send(Command::SetOn(true));
        let s = wait_for(&c, |s| matches!(s.phase, Phase::Failed(_)) && !s.busy, 10);
        assert!(matches!(s.phase, Phase::Failed(_)), "{:?}", s.phase);
        assert!(s.want_on);
        assert_eq!(s.active_port, None);
        assert!(calls.load(Ordering::SeqCst) > 0);
        let t = Instant::now();
        c.shutdown();
        c.shutdown();
        assert!(t.elapsed() < Duration::from_secs(5));
        c.send(Command::SetOn(false)); // ignored after shutdown
        assert!(!c.state().busy);
        drop(c);

        // Part 2.
        let dir = std::env::temp_dir().join(format!("splitwire-ctl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("ciadpi");
        std::fs::write(&bin, "#!/bin/sh\ncase \"$*\" in *--die*) sleep 2; exit 3;; esac\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let c = Controller::start(bin, Box::new(|_s: &State| {}));
        c.send(Command::SetOn(true));
        let s = wait_for(&c, |s| s.phase == Phase::On && !s.busy, 10);
        assert_eq!(s.phase, Phase::On);
        let port = s.active_port.expect("port");

        c.send(Command::SaveFlags("  --split   2 ".into()));
        let s = wait_for(&c, |s| !s.validating_flags && !s.busy && s.flags == "--split 2" && s.phase == Phase::On, 10);
        assert_eq!(s.flags, "--split 2");
        assert_eq!((s.phase.clone(), s.active_port), (Phase::On, Some(port)), "restarted in place");

        c.send(Command::SaveFlags("--split 3 -p 99".into()));
        let s = wait_for(&c, |s| !s.validating_flags, 10);
        assert!(s.flags_error.as_deref().unwrap_or("").contains("-p"), "{:?}", s.flags_error);
        assert_eq!(s.flags, "--split 2");

        c.send(Command::SaveFlags("--die".into()));
        let s = wait_for(&c, |s| matches!(s.phase, Phase::Failed(_)), 15);
        assert!(matches!(&s.phase, Phase::Failed(m) if m.contains("exited")), "{:?}", s.phase);
        assert!(s.want_on, "a failure keeps want_on");

        c.send(Command::SaveFlags(orig_flags.clone()));
        wait_for(&c, |s| !s.validating_flags && !s.busy && s.flags == orig_flags, 10);
        c.send(Command::SetOn(false));
        let s = wait_for(&c, |s| s.phase == Phase::Off && !s.busy, 10);
        assert_eq!(s.phase, Phase::Off);
        assert_eq!(s.active_port, None);
        c.send(Command::SetOn(orig_on));
        wait_for(&c, |s| !s.busy, 10);
        c.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
