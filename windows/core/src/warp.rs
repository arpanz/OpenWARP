//! Cloudflare WARP through warp-cli.exe (C:\Program Files\Cloudflare\Cloudflare WARP\), or
//! /usr/bin/warp-cli from Cloudflare's cloudflare-warp package on Linux.
//! Port of `../../Sources/Warp.swift`, including the WireGuard endpoint search.
//!
//! On the network this was built on, WARP's default endpoints are blocked by IP, so WARP sits
//! at "Connecting" forever; some addresses in 188.114.96.0/22 are not, and WARP connects over
//! WireGuard when forced to one of them with `warp-cli tunnel endpoint set`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::endpoints::{self, candidates};
use crate::link::{Link, Measuring};

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

pub fn cli() -> Option<std::path::PathBuf> {
    // The tests' stand-in (tests/warp_flow.rs), only together with their own settings folder.
    #[cfg(target_os = "linux")]
    if crate::settings::test_dir().is_some() {
        if let Some(fake) = std::env::var_os("SPLITWIRE_TEST_WARP_CLI") {
            return Some(PathBuf::from(fake)).filter(|p| is_executable(p));
        }
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            paths.push(PathBuf::from(pf).join("Cloudflare").join("Cloudflare WARP").join("warp-cli.exe"));
        }
        paths.push(PathBuf::from(r"C:\Program Files\Cloudflare\Cloudflare WARP\warp-cli.exe"));
    } else if cfg!(target_os = "linux") {
        paths.push(PathBuf::from("/usr/bin/warp-cli"));
        paths.push(PathBuf::from("/bin/warp-cli"));
        paths.push(PathBuf::from("/usr/local/bin/warp-cli"));
    } else {
        paths.push(PathBuf::from("/usr/local/bin/warp-cli"));
        paths.push(PathBuf::from("/opt/homebrew/bin/warp-cli"));
    }
    paths.into_iter().find(|p| is_executable(p))
}

pub fn installed() -> bool { cli().is_some() }

/// How long a warp-cli command may take: they answer in well under a second, unless WARP's
/// service hangs. Getting a new key goes to Cloudflare's API, which can be slow to fail.
const CMD_LIMIT: Duration = Duration::from_secs(10);
const ROTATE_LIMIT: Duration = Duration::from_secs(60);

/// Runs warp-cli with `args`: (exit code, output); (-1, ..) if it is not installed or didn't
/// answer in time.
fn cmd(args: &[&str]) -> (i32, String) {
    let limit = if args.contains(&"rotate-keys") { ROTATE_LIMIT } else { CMD_LIMIT };
    match cli() {
        Some(path) => crate::run_limited(&path.to_string_lossy(), args, limit),
        None => (-1, "warp-cli not found".to_string()),
    }
}

/// Runs both at the same time, for two questions that don't depend on each other.
fn both<A: Send, B: Send>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    std::thread::scope(|s| {
        let a = s.spawn(a);
        let b = b();
        (a.join().unwrap_or_else(|p| std::panic::resume_unwind(p)), b)
    })
}

/// The "status" field of `warp-cli -j status`, and how far a connect has got (its "reason").
/// Tolerates text around the JSON object (stderr is mixed into the output).
fn parse_status(out: &str) -> Option<(String, Stage)> {
    let value: serde_json::Value = match serde_json::from_str(out.trim()) {
        Ok(v) => v,
        Err(_) => {
            let start = out.find('{')?;
            let end = out.rfind('}')?;
            if end < start {
                return None;
            }
            serde_json::from_str(&out[start..=end]).ok()?
        }
    };
    let status = value.get("status")?.as_str()?.to_string();
    let reason = value.get("reason").filter(|r| !r.is_null()).map(|r| r.to_string());
    let stage = match &reason {
        // WARP also reads Disconnected for a moment by itself ("Settings changed").
        r if status == "Disconnected" && r.as_deref().is_none_or(|r| r.to_ascii_lowercase().contains("manual")) => Stage::TurnedOff,
        r => r.as_deref().map_or(Stage::Unknown, Stage::of),
    };
    Some((status, stage))
}

/// How far WARP has got while it reads "Connecting", from the reason it gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Still waiting for the address to answer (or not even dialing yet).
    Waiting,
    /// The address answered: WARP is setting up the tunnel, routes, firewall and DNS.
    Answered,
    /// No reason given (older versions), or one we don't know.
    Unknown,
    /// Not connecting: "Disconnected", because someone (or Splitwire) turned WARP off.
    TurnedOff,
}

impl Stage {
    /// The steps between Disconnected and Connected, in order, are in Cloudflare's docs ("Client
    /// connectivity status"); the names are the ones in warp-cli 2026.9.3927. "Happy Eyeballs" is
    /// WARP looking for an address that answers; everything after it means one did.
    fn of(reason: &str) -> Stage {
        const WAITING: [&str; 4] = ["initializingsettings", "checkingnetwork", "happyeyeballs", "nonetwork"];
        const ANSWERED: [&str; 15] = [
            "establishingconnection", "initializingtunnelinterface", "startingpackettunnel", "connectingpackettunnel",
            "configuringinitialfirewall", "settingroutes", "configuringfirewallrules", "checkingforroutetodnsendpoint",
            "configuringlocalsockets", "configuringlocaldnsproxy", "applyingdnssettings", "configuringforwardproxy",
            "performingconnectivitychecks", "validating", "ensuringmtlsidentity",
        ];
        // "PerformingHappyEyeballs", "Performing Happy Eyeballs", {"HappyEyeballsFailed": …}
        let r: String = reason.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
        if WAITING.iter().any(|w| r.contains(w)) {
            Stage::Waiting
        } else if ANSWERED.iter().any(|a| r.contains(a)) {
            Stage::Answered
        } else {
            Stage::Unknown
        }
    }
}

/// `status` and the stage of a connect.
fn reading() -> (Option<String>, Stage) {
    let (code, out) = cmd(&["-j", "status"]);
    let parsed = if code == 0 { parse_status(&out) } else { None };
    match parsed {
        Some((status, stage)) => (Some(status), stage),
        None => (terms_pending(&out).then(|| TERMS_STATUS.to_string()), Stage::Unknown),
    }
}

/// "Connected", "Disconnected", "Connecting"... (None if missing or not answering).
pub fn status() -> Option<String> {
    reading().0
}

/// What `status` says when warp-cli only asks for Cloudflare's terms (Linux, before
/// `warp-cli registration new`): read as "not set up" (`status_needs_setup`), like
/// "RegistrationMissing".
pub const TERMS_STATUS: &str = "RegistrationMissing (terms not accepted)";

/// warp-cli printed its terms notice instead of an answer: on Linux every command does that
/// until the user accepts the terms once, and with no terminal to answer on it fails.
fn terms_pending(out: &str) -> bool {
    let o = out.to_ascii_lowercase();
    // warp-cli without a terminal: "Please accept the WARP Terms of Service by running this
    // command in a TTY or by passing the --accept-tos flag." (exit 1, on stderr).
    o.contains("terms of service") || o.contains("--accept-tos")
}

fn parse_endpoint(out: &str) -> Option<String> {
    const KEY: &str = "Override WARP endpoint:";
    let line = out.lines().find(|l| l.contains(KEY))?;
    let value = line.rsplit(KEY).next()?.trim();
    if value.is_empty() { None } else { Some(value.to_string()) }
}

pub fn endpoint_override() -> Option<String> {
    parse_endpoint(&cmd(&["settings"]).1)
}

/// The "Mode:" of `warp-cli settings`: "Warp", "WarpWithDnsOverHttps", "DnsOverHttps",
/// "WarpProxy on port 40000", "TunnelOnly"...
fn parse_mode(out: &str) -> Option<String> {
    let line = out.lines().find(|l| l.contains("Mode:") && !l.contains("mode:"))?;
    let value = line.split("Mode:").nth(1)?.trim();
    if value.is_empty() { None } else { Some(value.to_string()) }
}

/// The "WARP tunnel protocol:" of `warp-cli settings`: "WireGuard", "MASQUE".
fn parse_protocol(out: &str) -> Option<String> {
    const KEY: &str = "WARP tunnel protocol:";
    let line = out.lines().find(|l| l.contains(KEY))?;
    let value = line.split(KEY).nth(1)?.trim();
    if value.is_empty() { None } else { Some(value.to_string()) }
}

/// Endpoint override and mode, from one `warp-cli settings`.
pub fn settings() -> (Option<String>, Option<String>) {
    let out = cmd(&["settings"]).1;
    (parse_endpoint(&out), parse_mode(&out))
}

/// True for the modes that carry all of this PC's traffic through the tunnel. Not the
/// DNS-only modes (DnsOverHttps, DnsOverTls) or local proxy mode (WarpProxy), where an app
/// that ignores the proxy (curl) still goes out on the open network. Unknown: false.
pub fn full_tunnel(mode: Option<&str>) -> bool {
    match mode {
        Some(m) => (m.starts_with("Warp") && !m.starts_with("WarpProxy")) || m.starts_with("TunnelOnly"),
        None => false,
    }
}

/// `status`, and `settings` with it if `with_settings`, read at the same time.
#[allow(clippy::type_complexity)]
pub fn look(with_settings: bool) -> (Option<String>, Option<(Option<String>, Option<String>)>) {
    if with_settings {
        let (status, settings) = both(status, settings);
        (status, Some(settings))
    } else {
        (status(), None)
    }
}

/// Fresh: connected and in a full-tunnel mode, so a direct request goes through WARP.
pub fn tunnelling() -> bool {
    let (status, (_, mode)) = both(status, settings);
    status.as_deref() == Some("Connected") && full_tunnel(mode.as_deref())
}

/// The most Splitwire gives WARP to connect on one address.
/// 18: on a slow campus link (about 1.3 s round trips) a working address can take more than
/// 14 s to connect. An address that stays silent gets less (`Link::quick`).
pub const TRY_SECONDS: u32 = 18;
/// Addresses the search tries at most.
pub const MAX_TRIES: usize = 16;
/// How many of them get a second, patient try (`TRY_SECONDS`) when all stayed silent on a link
/// that is slow, or whose speed isn't known.
pub const PATIENT_TRIES: usize = 3;
/// The least WARP gets over MASQUE (on its own addresses) before a search: it may first have to
/// fall back from UDP to TCP, which takes it several seconds.
const MASQUE_MIN: Duration = Duration::from_secs(12);
/// The least the first address gets, which worked before (or are WARP's own): WireGuard asks
/// again after 5 s when its first packet got lost. In a search a lost packet hardly matters:
/// the next address is as good.
const FIRST_MIN: Duration = Duration::from_secs(7);
/// How long WARP must read turned off, in a connect of ours, to count as turned off by someone.
const OFF_FOR: Duration = Duration::from_millis(800);

/// How long one try may take: `full` once the address answered (or may still), `quick` while it
/// stays silent.
struct Limits<'a> {
    quick: &'a dyn Fn() -> Duration,
    full: Duration,
    /// Splitwire connects by itself, not for a click: when WARP is turned off meanwhile (in
    /// Cloudflare's app, say), that is what the user wants, and the wait ends.
    yields: bool,
}

/// Asks WARP to connect. Err(what warp-cli said) if it refused (for example: WARP isn't set
/// up yet), for the panel's "Technical details" and the log.
pub fn connect() -> Result<(), String> {
    let (code, out) = cmd(&["connect"]);
    if code == 0 {
        return Ok(());
    }
    let mut why = one_line(&out);
    if why.is_empty() {
        why = "warp-cli connect failed".into();
    }
    if !why.ends_with('.') {
        why.push('.');
    }
    crate::log!("warp-cli connect failed: {why}");
    Err(why)
}

/// A refusal that means WARP's first-time setup (its terms) isn't done.
pub fn refusal_needs_setup(why: &str) -> bool {
    let why = why.to_ascii_lowercase();
    why.contains("registration") || why.contains("terms")
}

/// A status other than Connected, Connecting or Disconnected that says WARP isn't set up yet
/// (for example "RegistrationMissing"). Unverified on a fresh install: anything else shows as off.
pub fn status_needs_setup(status: &str) -> bool {
    !matches!(status, "Connected" | "Connecting" | "Disconnected") && status.to_ascii_lowercase().contains("registration")
}

pub fn disconnect() { cmd(&["disconnect"]); }

/// Pause between two status reads, `waited` into a wait: short at first, when the answer is
/// likely any moment, then easier on the computer.
fn poll_pause(waited: Duration) -> Duration {
    Duration::from_millis(match waited.as_millis() {
        0..2000 => 50,
        2000..6000 => 120,
        _ => 250,
    })
}

/// How a wait for "Connected" ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
    Connected,
    /// The address never answered, as far as WARP says.
    Silent,
    /// It answered, but WARP didn't get to Connected.
    Answered,
    /// Not connected, and this WARP doesn't say how far it got.
    Unsure,
    Stopped,
    /// Someone else turned WARP off (`Limits::yields`).
    TurnedOff,
}

/// Waits for "Connected" within `limits` (by the clock: the status reads take time too); ends
/// early once `stop()` is true.
fn wait_within(limits: &Limits<'_>, stop: &dyn Fn() -> bool) -> Waited {
    let started = Instant::now();
    let mut far = Stage::Unknown;
    let mut off_since = None;
    loop {
        if stop() {
            return Waited::Stopped;
        }
        // The time before the read: a connection that came up while the last status was being
        // read counts (else the caller tears down a tunnel that just worked).
        let waited = started.elapsed();
        let (status, stage) = reading();
        if status.as_deref() == Some("Connected") {
            return Waited::Connected;
        }
        if stage == Stage::TurnedOff {
            let since = *off_since.get_or_insert(waited);
            if limits.yields && waited - since >= OFF_FOR {
                return Waited::TurnedOff;
            }
        } else {
            off_since = None;
            if far != Stage::Answered && stage != Stage::Unknown {
                far = stage;
            }
        }
        let limit = if far == Stage::Answered { limits.full } else { (limits.quick)().min(limits.full) };
        if waited >= limit {
            return match far {
                _ if limits.yields && off_since.is_some() => Waited::TurnedOff,
                Stage::Answered => Waited::Answered,
                Stage::Waiting => Waited::Silent,
                Stage::Unknown | Stage::TurnedOff => Waited::Unsure,
            };
        }
        std::thread::sleep(poll_pause(waited).min(limit - waited));
    }
}

/// Waits up to `seconds` for "Connected"; gives up early (false) once `stop()` is true.
pub fn wait_connected(seconds: u32, stop: &dyn Fn() -> bool) -> bool {
    let full = Duration::from_secs(u64::from(seconds));
    wait_within(&Limits { quick: &|| full, full, yields: false }, stop) == Waited::Connected
}

/// The first try of a connect, while `link` is being measured: up to `TRY_SECONDS`, less if the
/// address stays silent. `wireguard`: WARP is on WireGuard (else it may take its time to fall
/// back to another protocol).
pub fn wait_first_try(wireguard: bool, link: &Measuring, stop: &dyn Fn() -> bool) -> bool {
    let least = if wireguard { FIRST_MIN } else { MASQUE_MIN };
    // Not measured yet: the most, until it is.
    let quick = || link.get().map_or(Duration::MAX, |l| l.quick()).max(least);
    wait_within(&Limits { quick: &quick, full: Duration::from_secs(u64::from(TRY_SECONDS)), yields: false }, stop) == Waited::Connected
}

/// This PC has a way to WARP's IPv4 addresses (a hotspot with IPv6 only, or no network, has
/// none). A UDP socket is pointed at one, which sends nothing. Only "network unreachable" (or
/// "host unreachable") counts as no route; anything else, the check included, counts as one.
pub fn ipv4_route() -> bool {
    ipv4_way().0
}

/// This PC's own address on the way to WARP's: it changes with the network. None without one.
pub fn local_ipv4() -> Option<std::net::IpAddr> {
    ipv4_way().1
}

fn ipv4_way() -> (bool, Option<std::net::IpAddr>) {
    use std::io::ErrorKind;
    let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") else { return (true, None) };
    match sock.connect("188.114.97.1:854") {
        Ok(()) => (true, sock.local_addr().ok().map(|a| a.ip())),
        Err(e) => (!matches!(e.kind(), ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable), None),
    }
}

/// How WARP took being turned off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Off {
    /// It reads "Disconnected".
    Confirmed,
    /// WARP isn't answering at all.
    NoAnswer,
    /// It answers, but not "Disconnected".
    StillOn,
}

/// Disconnects and waits up to `seconds` for WARP to say so; asks once more if it doesn't.
fn turn_off(seconds: u32) -> Off {
    let limit = Duration::from_secs(u64::from(seconds));
    for attempt in 0..2 {
        disconnect();
        let started = Instant::now();
        while started.elapsed() < limit {
            match status().as_deref() {
                Some("Disconnected") => return Off::Confirmed,
                None => return Off::NoAnswer,
                _ => std::thread::sleep(poll_pause(started.elapsed())),
            }
        }
        if attempt == 0 {
            crate::log!("WARP still not disconnected after {seconds} s; asking again");
        }
    }
    Off::StillOn
}

/// Disconnects and waits up to `seconds` for WARP to say so; asks once more if it doesn't.
/// True once it reads "Disconnected" (or WARP isn't answering at all).
pub fn disconnect_and_wait(seconds: u32) -> bool {
    turn_off(seconds) != Off::StillOn
}

// -- WARP ignoring the WireGuard setting -------------------------------------------------------
//
// Some WARP versions (2025.9.558 on Windows, seen 2026-12-01) accept `tunnel protocol set
// WireGuard` and show it in `warp-cli settings`, yet still dial MASQUE (QUIC). The endpoints we
// try only answer WireGuard, so every one times out and the search runs for minutes for
// nothing. WARP's own service log says which protocol it really dialed.

/// WARP's service log (readable without admin rights on macOS; on Windows, if it isn't, the
/// check below just doesn't happen).
fn service_log() -> PathBuf {
    if cfg!(target_os = "linux") {
        PathBuf::from("/var/log/cloudflare-warp/cfwarp_service_log.txt")
    } else if cfg!(windows) {
        let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("Cloudflare").join("cfwarp_service_log.txt")
    } else {
        PathBuf::from("/Library/Application Support/Cloudflare/cfwarp_service_log.txt")
    }
}

/// Where WARP's service log ends now: what it writes after this is about our own tries.
/// None if it can't be read (then nothing is concluded from it).
fn service_log_mark() -> Option<u64> {
    match std::fs::metadata(service_log()) {
        Ok(m) => Some(m.len()),
        Err(e) => {
            crate::log!("WARP service log {} can't be read ({e}); not checking which protocol WARP dials", service_log().display());
            None
        }
    }
}

/// Which tunnel protocols WARP dialed in these service log lines: (MASQUE, WireGuard).
/// Every attempt logs spans carrying the protocol as their first field, under names that change
/// between versions: `connect_with_fallback{primary="masque" …}` and
/// `happy_eyeballs_with_retry{protocol="masque" …}` (2025.9 on Windows),
/// `connect_with_protocol_racing{primary="masque" …}` and
/// `happy_eyeballs_barebones_with_retry{protocol="masque" …}` (a later Windows one),
/// `connect_single_protocol`, `start_tunnel_processing`, `tunnel_loop{protocol="wireguard"}`
/// (2026.9 on macOS). So the field is matched, not the span name.
fn dialed_protocols(log: &str) -> (bool, bool) {
    const FIELDS: [&str; 2] = ["{protocol=\"", "{primary=\""];
    let (mut masque, mut wireguard) = (false, false);
    for span in FIELDS {
        for (at, _) in log.match_indices(span) {
            let rest = &log[at + span.len()..];
            let value = rest.split('"').next().unwrap_or("");
            masque |= value.eq_ignore_ascii_case("masque");
            wireguard |= value.eq_ignore_ascii_case("wireguard");
        }
    }
    (masque, wireguard)
}

/// True if, since `mark`, WARP's service log shows it dialing MASQUE and never WireGuard (we had
/// asked for WireGuard). False when the log can't be read or says nothing either way.
fn dialed_only_masque_since(mark: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const MAX: u64 = 2 << 20; // one try's lines, seconds old: 2 MB is plenty
    let mut file = match std::fs::File::open(service_log()) {
        Ok(f) => f,
        Err(e) => {
            crate::log!("WARP service log {} can't be opened ({e})", service_log().display());
            return false;
        }
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    // A shorter file was rotated since the mark: read what there is.
    let start = if mark <= len { mark.max(len.saturating_sub(MAX)) } else { len.saturating_sub(MAX) };
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.take(MAX).read_to_end(&mut bytes).is_err() {
        return false;
    }
    dialed_protocols(&String::from_utf8_lossy(&bytes)) == (true, false)
}

/// "2025.9.558.0" from `warp-cli --version`.
fn version() -> Option<String> {
    let (code, out) = cmd(&["--version"]);
    if code != 0 {
        return None;
    }
    out.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).map(str::to_string)
}

// -- The registration's key ----------------------------------------------------------------
//
// A WARP registration made while MASQUE was the default (new installs since late 2025) holds an
// ECDSA P-256 key, which only MASQUE uses. Set to WireGuard, such a WARP still dials MASQUE, and
// on a network that only lets WireGuard through it never connects (seen 2026-12-01 on Windows,
// WARP 2026.9.3927). `warp-cli tunnel rotate-keys` with the protocol on WireGuard gets it a
// WireGuard (Curve25519) key, but that needs Cloudflare's API, which such networks often block.

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum KeyKind {
    /// 32-byte Curve25519 key, printed as 64 hex digits.
    WireGuard,
    /// DER-encoded ECDSA P-256 public key ("3059301306072a8648ce3d0201…").
    Masque,
}

/// The kind of the "Public key:" in `warp-cli registration show`; None when missing or unfamiliar.
fn parse_key_kind(out: &str) -> Option<KeyKind> {
    const LABEL: &str = "public key:";
    let line = out.lines().find(|l| l.to_ascii_lowercase().contains(LABEL))?;
    let at = line.to_ascii_lowercase().find(LABEL)? + LABEL.len(); // same byte offsets: ASCII lowercasing
    let key = line[at..].trim();
    if !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    // Only an exact P-256 key counts as MASQUE: that verdict disconnects and re-keys WARP, so
    // an unfamiliar format must not trigger it.
    const P256_SPKI: &str = "3059301306072a8648ce3d020106082a8648ce3d030107034200";
    if key.len() == 64 {
        Some(KeyKind::WireGuard)
    } else if key.len() == 182 && key.to_ascii_lowercase().starts_with(P256_SPKI) {
        Some(KeyKind::Masque)
    } else {
        None
    }
}

fn key_kind() -> Option<KeyKind> {
    let (code, out) = cmd(&["registration", "show"]);
    if code != 0 {
        return None;
    }
    parse_key_kind(&out)
}

/// What WARP is set to, read once for a whole connect: `warp-cli settings` and
/// `warp-cli registration show`.
pub struct Setup {
    /// The endpoint override ("188.114.97.1:854").
    pub endpoint: Option<String>,
    /// The mode carries all traffic (`full_tunnel`).
    pub full_tunnel: bool,
    pub on_wireguard: bool,
    masque_key: bool,
}

impl Setup {
    fn read() -> Setup {
        let (settings, (code, registration)) = both(|| cmd(&["settings"]).1, || cmd(&["registration", "show"]));
        Setup {
            endpoint: parse_endpoint(&settings),
            full_tunnel: full_tunnel(parse_mode(&settings).as_deref()),
            on_wireguard: parse_protocol(&settings).is_some_and(|p| p.eq_ignore_ascii_case("WireGuard")),
            masque_key: code == 0 && parse_key_kind(&registration) == Some(KeyKind::Masque),
        }
    }

    /// On WireGuard with a MASQUE key, WARP dials MASQUE: it needs a new key first.
    pub fn needs_key(&self) -> bool {
        self.on_wireguard && self.masque_key
    }

    /// On WireGuard with a key for it: `setup_rekey_needed` would find nothing to do.
    pub fn settled(&self) -> bool {
        self.on_wireguard && !self.masque_key
    }
}

/// Asks WARP to connect and reads what it is set to at the same time, so a connect starts with
/// the click. (With a key that can't work, `ensure_wireguard_key` turns it off again.)
pub fn connect_and_read() -> (Result<(), String>, Setup) {
    both(connect, Setup::read)
}

/// Splitwire may change WARP's address by itself: a free WARP with a WireGuard key. A managed
/// one (Zero Trust) is its administrator's.
pub fn may_heal() -> bool {
    let (code, out) = cmd(&["registration", "show"]);
    code == 0 && is_free_account(&out) && parse_key_kind(&out) == Some(KeyKind::WireGuard)
}

/// WARP's key reads as a WireGuard one (false when it is a MASQUE one or can't be read).
pub fn key_is_wireguard() -> bool {
    key_kind() == Some(KeyKind::WireGuard)
}

/// The registration's Device ID, if `warp-cli registration show` gives one.
pub fn device_id() -> Option<String> {
    let (code, out) = cmd(&["registration", "show"]);
    if code != 0 {
        return None;
    }
    parse_device_id(&out)
}

/// Whether the one-time hotspot setup is still needed, from `warp-cli registration show` and
/// `warp-cli settings`. Some(false): the protocol is no longer WireGuard (reset by the user;
/// read first, so it counts even when there is no registration to read), the key reads as a
/// WireGuard one, or the registration is another one than `device`. Some(true): the key still
/// reads as a MASQUE one. None: can't tell.
fn hotspot_needed(registration: Option<&str>, settings: &str, device: Option<&str>) -> Option<bool> {
    if let Some(p) = parse_protocol(settings) {
        if !p.eq_ignore_ascii_case("WireGuard") {
            return Some(false);
        }
    }
    let reg = registration?;
    if let (Some(saved), Some(now)) = (device, parse_device_id(reg)) {
        if saved != now {
            return Some(false);
        }
    }
    match parse_key_kind(reg) {
        Some(KeyKind::WireGuard) => Some(false),
        Some(KeyKind::Masque) => Some(true),
        None => None,
    }
}

/// `hotspot_needed` on WARP as it is now. Two warp-cli calls: only after a WARP job or when the
/// panel opens, never on the status poll.
pub fn hotspot_still_needed(device: Option<&str>) -> Option<bool> {
    let (code, reg) = cmd(&["registration", "show"]);
    let settings = cmd(&["settings"]).1;
    hotspot_needed(if code == 0 { Some(reg.as_str()) } else { None }, &settings, device)
}

/// True if `warp-cli settings` says the tunnel protocol is WireGuard.
pub fn protocol_is_wireguard() -> bool {
    parse_protocol(&cmd(&["settings"]).1).is_some_and(|p| p.eq_ignore_ascii_case("WireGuard"))
}

/// What `ensure_wireguard_key` did.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum KeyStep {
    /// Nothing done: no MASQUE key, the key can't be read, or WARP refused WireGuard (as on a
    /// managed profile: then the search's own checks apply).
    NotNeeded,
    /// Re-keyed: the key no longer reads as a MASQUE one.
    Rekeyed,
    /// The key is still a MASQUE one, and getting a new one failed (this network blocks
    /// Cloudflare's API, usually). The detail is for "Technical details" and the log.
    Failed(String),
}

/// Makes sure WARP has a WireGuard key, re-keying (protocol set to WireGuard first) if it has a
/// MASQUE one. `on_start` is called when re-keying starts. Leaves WARP disconnected when it
/// re-keys. Only ever called when WARP is (about to be) set to WireGuard, where a MASQUE key is
/// the broken state: someone who chose WireGuard themselves with such a key gets re-keyed too,
/// which is what they need.
pub fn ensure_wireguard_key(on_start: &mut dyn FnMut()) -> KeyStep {
    if key_kind() != Some(KeyKind::Masque) {
        return KeyStep::NotNeeded;
    }
    crate::log!("WARP's key is for MASQUE; getting a WireGuard key");
    on_start();
    cmd(&["disconnect"]);
    log_failure("tunnel protocol set WireGuard", cmd(&["tunnel", "protocol", "set", "WireGuard"]));
    if !protocol_is_wireguard() {
        crate::log!("WARP did not switch to WireGuard; not re-keying");
        return KeyStep::NotNeeded;
    }
    // Its exit code isn't trusted: the key itself says whether it worked (read a few times, in
    // case the new key takes a moment to show).
    let (code, out) = cmd(&["tunnel", "rotate-keys"]);
    let mut kind = key_kind();
    for _ in 0..4 {
        if kind != Some(KeyKind::Masque) {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        kind = key_kind();
    }
    if kind != Some(KeyKind::Masque) {
        crate::log!("WARP re-keyed; its key now reads {kind:?}");
        return KeyStep::Rekeyed;
    }
    crate::log!("WARP could not get a WireGuard key: {} (exit {code})", one_line(&out));
    KeyStep::Failed(key_failure(code, &out))
}

/// The reason a re-key failed, short, for "Technical details".
fn key_failure(code: i32, out: &str) -> String {
    let mut why = one_line(out).trim_start_matches("Error:").trim().trim_end_matches('.').to_string();
    if code == 0 || why.is_empty() {
        why = if code == 0 { "WARP kept its MASQUE key".to_string() } else { format!("warp-cli exit code {code}") };
    }
    if why.chars().count() > 120 {
        why = why.chars().take(117).collect::<String>() + "…";
    }
    why
}

// -- The WireGuard key at setup ------------------------------------------------------------
//
// Re-keying needs Cloudflare's API, which a network that blocks WARP often blocks too. A fresh
// WARP is registered on a network that reaches Cloudflare (registration needs the API as well),
// so the first time Splitwire sees it connected is the moment to get it a WireGuard key: later,
// on the blocked network, it would need another trip to a hotspot.
//
// Only for a free WARP whose protocol is still Cloudflare's default (not one the user chose
// with warp-cli, nor a Zero Trust one), at most `SETUP_TRIES` times per registration. The
// protocol has to stay WireGuard afterwards: on MASQUE, WARP replaces the key with a P-256 one
// by itself (seen 2026-12-01: a 64-hex key became `3059…` after `protocol reset` + connect).
// If WireGuard then can't connect where MASQUE did, the controller puts MASQUE back
// (`undo_setup_rekey`).

const SETUP_TRIES: usize = 3;

/// The "Device ID:" of `warp-cli registration show`.
fn parse_device_id(out: &str) -> Option<String> {
    const LABEL: &str = "device id:";
    let line = out.lines().find(|l| l.to_ascii_lowercase().contains(LABEL))?;
    let at = line.to_ascii_lowercase().find(LABEL)? + LABEL.len();
    let id = line[at..].trim();
    if id.is_empty() { None } else { Some(id.to_string()) }
}

/// `warp-cli registration show` says "Account type: Free".
fn is_free_account(out: &str) -> bool {
    out.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.split("account type:").nth(1).is_some_and(|v| v.trim() == "free")
    })
}

/// The protocol line of `warp-cli settings` shows a value someone chose ("(user set)",
/// "(consumer overrides)"), not Cloudflare's default.
fn protocol_chosen(settings: &str) -> bool {
    settings.lines().find(|l| l.contains("WARP tunnel protocol:")).is_some_and(|l| {
        let l = l.trim_start().to_ascii_lowercase();
        l.starts_with("(user set)") || l.starts_with("(consumer overrides)")
    })
}

/// One line per try ("<device id>") and one when settled ("<device id> done").
fn keyed_file() -> PathBuf {
    crate::settings::data_dir().join("warp_keyed.txt")
}

fn setup_tries_left(file: &Path, id: &str) -> bool {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let done = format!("{id} done");
    !text.lines().any(|l| l.trim() == done) && text.lines().filter(|l| l.trim() == id).count() < SETUP_TRIES
}

/// Appends `line`; false if it couldn't (then nothing is tried, or it would be tried forever).
fn note_keyed(file: &Path, line: &str) -> bool {
    use std::io::Write;
    let opened = std::fs::OpenOptions::new().create(true).append(true).open(file);
    match opened.and_then(|mut f| writeln!(f, "{line}")) {
        Ok(()) => true,
        Err(e) => {
            crate::log!("could not note the WARP registration in {}: {e}", file.display());
            false
        }
    }
}

/// Back to the protocol WARP had before `setup_rekey`: Cloudflare's default (`reset`, so it
/// isn't then taken for a choice the user made), or WireGuard as it was.
fn restore_protocol(before: &str) {
    if !before.eq_ignore_ascii_case("WireGuard") {
        log_failure("tunnel protocol reset", cmd(&["tunnel", "protocol", "reset"]));
    }
}

/// With WARP connected: the device ID if this is a free WARP on Cloudflare's default protocol
/// with a MASQUE key, and Splitwire may still try to get it a WireGuard key. None otherwise
/// (also when it can't tell).
pub fn setup_rekey_needed() -> Option<String> {
    let (code, out) = cmd(&["registration", "show"]);
    if code != 0 || !is_free_account(&out) || parse_key_kind(&out) != Some(KeyKind::Masque) {
        return None;
    }
    let id = parse_device_id(&out)?;
    let settings = cmd(&["settings"]).1;
    if protocol_chosen(&settings) && !parse_protocol(&settings).is_some_and(|p| p.eq_ignore_ascii_case("WireGuard")) {
        return None; // MASQUE chosen on purpose: leave it
    }
    if setup_tries_left(&keyed_file(), &id) { Some(id) } else { None }
}

/// Gets the registration `id` a WireGuard key now (protocol set to WireGuard). Some(protocol it
/// had) if it re-keyed, for `undo_setup_rekey`. None if not: then the protocol is as it was.
/// Leaves WARP disconnected (unless there was nothing to do).
pub fn setup_rekey(id: &str, on_start: &mut dyn FnMut()) -> Option<String> {
    let file = keyed_file();
    if !note_keyed(&file, id) {
        return None;
    }
    // The key was a MASQUE one, so MASQUE is what to go back to if the setting can't be read.
    let before = parse_protocol(&cmd(&["settings"]).1).unwrap_or_else(|| "MASQUE".to_string());
    match ensure_wireguard_key(on_start) {
        KeyStep::Rekeyed => {
            note_keyed(&file, &format!("{id} done"));
            Some(before)
        }
        KeyStep::NotNeeded => {
            // Nothing to do after all, or WARP refused WireGuard (managed): settled either way.
            note_keyed(&file, &format!("{id} done"));
            None
        }
        KeyStep::Failed(_) => {
            // Not a problem for the user here: WARP goes back to how it was, and works on this
            // network as it is.
            restore_protocol(&before);
            crate::log!("WARP keeps its MASQUE key for now (protocol back to {before})");
            None
        }
    }
}

/// WireGuard didn't connect after `setup_rekey` where MASQUE had: back to the protocol it had
/// (`before`), with a key for it (Cloudflare was reachable a moment ago). Nothing to undo if it
/// was on WireGuard already. Leaves WARP disconnected.
pub fn undo_setup_rekey(before: &str) {
    if before.eq_ignore_ascii_case("WireGuard") {
        return;
    }
    crate::log!("WARP: WireGuard doesn't get through here; back to Cloudflare's default protocol");
    cmd(&["disconnect"]);
    restore_protocol(before);
    // A fixed endpoint only answers WireGuard: on MASQUE it would never connect anywhere.
    log_failure("tunnel endpoint reset", cmd(&["tunnel", "endpoint", "reset"]));
    log_failure("tunnel rotate-keys", cmd(&["tunnel", "rotate-keys"]));
    crate::log!("WARP's key after going back: {:?}", key_kind());
}

/// Logs a warp-cli command that failed, with what it said (it is otherwise ignored).
fn log_failure(what: &str, (code, out): (i32, String)) {
    if code != 0 {
        crate::log!("warp-cli {what} failed (exit {code}): {}", one_line(&out));
    }
}

/// Raw `warp-cli -j status` on one line, for the log: it carries the reason WARP gives
/// while it sits at Connecting, which `status()` drops.
pub fn status_detail() -> String {
    let (code, out) = cmd(&["-j", "status"]);
    format!("{} (exit {code})", one_line(&out))
}

fn one_line(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(400).collect()
}

/// Why `find_endpoint` found nothing.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum SearchEnd {
    /// `stop()` turned true.
    Stopped,
    /// Someone else turned WARP off during a search that `yields`.
    TurnedOff,
    /// WARP itself refused to connect (what warp-cli said): no address will help.
    Refused(String),
    /// WARP kept dialing MASQUE although set to WireGuard (its version, if known): other
    /// addresses won't help.
    DialsMasque(Option<String>),
    /// None of this many addresses connected.
    NoneWorked(usize),
}

/// Where a search is, for the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Trying address `i` (1-based) of `n`.
    pub i: usize,
    pub n: usize,
    /// The most the rest of the search can take, this try included.
    pub left: Duration,
}

/// What a try costs on top of its wait: turning WARP off first, setting the address, a handful
/// of warp-cli runs. A guess; the log has each try's real seconds.
pub const TRY_OVERHEAD: Duration = Duration::from_secs(2);

/// The most a search takes from try `i` (1-based) on: `tries` addresses that get `quick` each,
/// then `patient` ones that get the full time.
pub fn time_left(i: usize, tries: usize, patient: usize, quick: Duration) -> Duration {
    let done = i.max(1) - 1;
    let quick_left = tries.saturating_sub(done);
    let patient_left = patient.min((tries + patient).saturating_sub(done));
    (quick + TRY_OVERHEAD) * quick_left as u32 + (Duration::from_secs(u64::from(TRY_SECONDS)) + TRY_OVERHEAD) * patient_left as u32
}

/// What `find_endpoint` is to do.
#[derive(Debug, Clone, Default)]
pub struct Search {
    /// Addresses to try at most.
    pub max_tries: usize,
    /// This network, if it was measured already.
    pub link: Option<Link>,
    /// WARP was on its saved address a moment ago and didn't connect, so that one isn't tried
    /// first again.
    pub just_failed: bool,
    /// Nobody asked for this search: it ends when someone turns WARP off meanwhile.
    pub yields: bool,
}

/// Tries addresses over WireGuard until one connects; leaves WARP connected on it (and
/// remembers it). If none does (or `stop()` turns true), disconnects and puts back the override
/// it started with (an endpoint that worked before), or removes the override if there was none,
/// so WARP isn't left on the last address tried. `progress` before each try; the address goes to
/// the log only. The tunnel protocol stays WireGuard (the endpoints tried are WireGuard ones).
///
/// Two passes: each address gets the time one that works needs on this link (`Link::quick`), and
/// the full `TRY_SECONDS` once it answers. If none connects, the best few get the full time.
pub fn find_endpoint(search: Search, progress: &mut dyn FnMut(Progress), stop: &dyn Fn() -> bool) -> Result<String, SearchEnd> {
    let Search { max_tries, link, just_failed, yields } = search;
    // Put back afterwards if nothing better is found: an endpoint that worked before may just
    // have been slow this time (or the search was stopped), and without it the next connect
    // starts on WARP's own addresses, which a network like this blocks.
    let prior = endpoint_override();
    // Confirmed off before measuring the network, which must not go through WARP.
    let mut off = turn_off(5);
    let link = link.unwrap_or_else(crate::link::now);
    let set = cmd(&["tunnel", "protocol", "set", "WireGuard"]);
    let set_ok = set.0 == 0;
    log_failure("tunnel protocol set WireGuard", set);
    // Only once WARP says it is on WireGuard is a MASQUE attempt WARP's fault (on a managed
    // profile, say, the set can be refused and MASQUE is then expected).
    let protocol = parse_protocol(&cmd(&["settings"]).1);
    let on_wireguard = set_ok && protocol.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("WireGuard"));
    if !on_wireguard {
        crate::log!("WARP tunnel protocol reads {protocol:?} after setting WireGuard");
    }

    let quick = link.quick();
    let full = Duration::from_secs(u64::from(TRY_SECONDS));
    let failed = prior.as_deref().filter(|_| just_failed);
    let order = endpoints::search_order(&endpoints::remembered(), &link.silent, failed, max_tries);
    // The saved address first: it worked before, and may only have been too slow.
    let others = order.iter().filter(|ep| Some(*ep) != prior.as_ref());
    let mut second: Vec<String> = prior.iter().chain(others).take(PATIENT_TRIES).cloned().collect();
    // A quick pass that gives (almost) the full time needs no second one.
    if quick + Duration::from_secs(3) >= full {
        second.clear();
    }

    let tries: Vec<(&String, Duration)> = order.iter().map(|ep| (ep, quick)).chain(second.iter().map(|ep| (ep, full))).collect();
    // Tries in a row where WARP dialed only MASQUE: two settle it (the second one's lines all
    // come after the WireGuard set, so none can be left over from before).
    let mut masque_tries = 0;
    let mut tried = 0;
    // Every address stayed silent, as far as WARP says.
    let mut all_silent = true;
    let mut end = None;
    for (i, (ep, patience)) in tries.iter().enumerate() {
        if stop() {
            crate::log!("WARP endpoint search stopped");
            end = Some(SearchEnd::Stopped);
            break;
        }
        if i == order.len() {
            crate::log!("no address connected; the best ones get more time");
        }
        // On a fast network where WARP says that no address answered, more time hardly helps:
        // one address gets it, to be sure, not all of them.
        if i > order.len() && all_silent && link.fast() {
            break;
        }
        let left = time_left(i + 1, order.len(), second.len(), quick);
        progress(Progress { i: i + 1, n: if i < order.len() { order.len() } else { tries.len() }, left });
        tried = tried.max((i + 1).min(order.len()));
        let try_started = Instant::now();
        crate::log!("WARP: trying {ep} ({} of {})", i + 1, tries.len());
        // Confirmed off, so what WARP logs after `mark` is this try's alone.
        if i > 0 {
            off = turn_off(5);
        }
        log_failure(&format!("tunnel endpoint set {ep}"), cmd(&["tunnel", "endpoint", "set", ep]));
        if i == 0 {
            // If the override didn't land, every try runs on WARP's own (blocked) addresses.
            let (now, mode) = settings();
            if now.as_deref() != Some(ep.as_str()) {
                crate::log!("WARP endpoint override reads {now:?} after setting {ep} (mode {mode:?})");
            }
        }
        let mark = if on_wireguard && off == Off::Confirmed { service_log_mark() } else { None };
        if let Err(why) = connect() {
            // WARP itself refused (not set up, or another problem): no endpoint will help.
            end = Some(SearchEnd::Refused(why));
            break;
        }
        let started = Instant::now();
        let waited = wait_within(&Limits { quick: &|| *patience, full, yields }, stop);
        if waited == Waited::Connected {
            crate::log!("WARP connected via {ep} after {:.1} s (the try took {:.1} s)",
                started.elapsed().as_secs_f32(), try_started.elapsed().as_secs_f32());
            endpoints::remember(ep);
            return Ok((*ep).clone());
        }
        if waited == Waited::Stopped {
            continue; // reported at the top of the loop
        }
        if waited == Waited::TurnedOff {
            crate::log!("WARP was turned off during the search; leaving it off");
            end = Some(SearchEnd::TurnedOff);
            break;
        }
        all_silent &= waited == Waited::Silent;
        crate::log!("WARP endpoint {ep} did not connect: {waited:?} (the try took {:.1} s); last status: {}",
            try_started.elapsed().as_secs_f32(), status_detail());
        if mark.is_some_and(dialed_only_masque_since) {
            masque_tries += 1;
            crate::log!("WARP dialed MASQUE on {ep} although set to WireGuard");
        } else {
            masque_tries = 0;
        }
        if masque_tries == 2 {
            // Every other endpoint would fail the same way: stop and say what to do.
            let v = version();
            crate::log!("WARP {} keeps dialing MASQUE; stopping the search", v.as_deref().unwrap_or("(version unknown)"));
            end = Some(SearchEnd::DialsMasque(v));
            break;
        }
    }
    cmd(&["disconnect"]);
    match prior {
        Some(p) => {
            crate::log!("WARP endpoint search found nothing new; keeping {p}");
            log_failure(&format!("tunnel endpoint set {p}"), cmd(&["tunnel", "endpoint", "set", &p]));
        }
        None => {
            cmd(&["tunnel", "endpoint", "reset"]);
        }
    }
    // A stop seen by the wait on the last try ends the loop without passing its top.
    Err(end.unwrap_or(if stop() { SearchEnd::Stopped } else { SearchEnd::NoneWorked(tried) }))
}

// -- The route WARP lands on -------------------------------------------------------------------
//
// On the network this was built on, WARP's traffic takes one of two routes: Cloudflare in
// Singapore (about 85 ms round trips) or in Marseille (about 140 ms, and much further from Asian
// game and web servers). The upstream picks the link from the packets' addresses and ports, so
// the route is fixed for one local port and endpoint. WARP keeps its local port across
// reconnects to the same endpoint, so a plain reconnect lands on the same route every time; a
// change to the endpoint setting gets it a new port. Measured 2026-12-03 on macOS: same port,
// same city on every reconnect; setting another endpoint and straight back (no connect in
// between) gave a new port each time, and the city changed between Marseille and Singapore.
// So after connecting, Splitwire times the tunnel, and while the route is slower than one it
// has seen, it switches the endpoint away and back and reconnects (`reroll`). The endpoint
// the user had stays.

/// Connects WARP makes at most to find a fast route (the first included).
pub const ROUTE_TRIES: usize = 8;
/// Connects before a route can be kept while only one city is known: three alike say a little
/// (all slow 1 time in 8 where two routes are equally likely), two say less. Connects of earlier
/// runs count (`Seen::draws`): on a network with one route, only the first run reconnects.
const ROUTE_SAMPLES: u32 = 3;
/// The route step's time limit: no reconnect starts after this, so the panel's switch (locked
/// while it runs) isn't held for long on a network where connects are slow.
const ROUTE_BUDGET: Duration = Duration::from_secs(30);
/// How long the cities seen are remembered (`warp_routes.txt`): a fresh draw knows at once
/// whether it landed on the fast one.
const ROUTE_MEMORY_S: u64 = 24 * 3600;
/// A route this fast is kept at once: the nearest Cloudflare city, nothing to gain.
const NEAR_MS: u32 = 50;

/// The tunnel's round trip (the fastest of a few TCP connects to Cloudflare's edge through it:
/// WARP answers TCP at the Cloudflare city it exits in) and that city's code ("SIN").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub ms: u32,
    pub colo: Option<String>,
}

/// The city in a Cloudflare reply: the suffix of its "CF-RAY: a644195988a3dc97-SIN" header
/// (plain HTTP to 1.1.1.1 gets a redirect, which carries one too), else the "colo=" line of
/// /cdn-cgi/trace.
fn parse_colo(reply: &str) -> Option<String> {
    let ray = reply.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim().eq_ignore_ascii_case("cf-ray").then(|| value.trim().rsplit_once('-').map(|(_, c)| c.to_string()))?
    });
    ray.or_else(|| reply.lines().find_map(|l| l.strip_prefix("colo=")).map(|c| c.trim().to_string()))
        .filter(|c| !c.is_empty() && c.len() <= 5 && c.chars().all(|ch| ch.is_ascii_alphanumeric()))
}

/// Asks Cloudflare's edge over `s` which city answers.
fn ask_colo(s: &mut std::net::TcpStream) -> Option<String> {
    use std::io::{Read, Write};
    let timeout = Duration::from_secs(2);
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    s.write_all(b"GET /cdn-cgi/trace HTTP/1.1\r\nHost: 1.1.1.1\r\nConnection: close\r\n\r\n").ok()?;
    // What arrived counts even if the read then times out (a kept-alive connection).
    let mut reply = Vec::new();
    let mut buf = [0u8; 2048];
    while reply.len() < 8192 && !reply.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => reply.extend_from_slice(&buf[..n]),
        }
    }
    parse_colo(&String::from_utf8_lossy(&reply))
}

/// Connects of one timing at most, and the pause between their starts: together they outlast
/// the moment after WARP comes up in which connects are slow (up to about 1 s).
const TIMING_CONNECTS: usize = 9;
const TIMING_EVERY: Duration = Duration::from_millis(100);

/// Times the route WARP is on now: None if Cloudflare's edge can't be reached through it.
/// The connects overlap, so this takes about half a second, whatever the round trip.
pub fn measure_route() -> Option<Route> {
    measure_route_at("1.1.1.1:80".parse().ok()?)
}

fn measure_route_at(addr: std::net::SocketAddr) -> Option<Route> {
    use std::sync::mpsc;
    enum Got {
        Time(Duration),
        City(Option<String>),
    }
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    let mut times: Vec<Duration> = Vec::new();
    let mut colo: Option<String> = None;
    // Asked for the city and not answered yet.
    let mut asking = 0;
    let mut launched = 0;
    loop {
        if launched < TIMING_CONNECTS && started.elapsed() >= TIMING_EVERY * launched as u32 {
            let tx = tx.clone();
            let ask = colo.is_none() && matches!(launched, 0 | 3 | 6);
            let timed = move || {
                let t = Instant::now();
                let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else {
                    if ask {
                        let _ = tx.send(Got::City(None));
                    }
                    return;
                };
                let _ = tx.send(Got::Time(t.elapsed()));
                if ask {
                    let _ = tx.send(Got::City(ask_colo(&mut s)));
                }
            };
            if std::thread::Builder::new().name("splitwire-route".into()).spawn(timed).is_ok() && ask {
                asking += 1;
            }
            launched += 1;
        }
        let best = times.iter().min().copied();
        // Four, and another one as fast as the fastest: that is the route, not a slow start.
        let steady = best.is_some_and(|b| times.len() >= 4 && times.iter().filter(|t| **t <= b + b / 8 + Duration::from_millis(3)).count() >= 2);
        let all = launched == TIMING_CONNECTS && times.len() == TIMING_CONNECTS;
        if (steady || all) && (colo.is_some() || (launched > 6 && asking == 0)) {
            break;
        }
        // 1.5 s after the last connect started, whatever is missing stays missing (3 s while
        // nothing has answered).
        let limit = TIMING_EVERY * TIMING_CONNECTS as u32 + Duration::from_millis(if times.is_empty() { 3000 } else { 1500 });
        if started.elapsed() >= limit {
            break;
        }
        let next = if launched < TIMING_CONNECTS { TIMING_EVERY * launched as u32 } else { limit };
        match rx.recv_timeout(next.saturating_sub(started.elapsed()).max(Duration::from_millis(1))) {
            Ok(Got::Time(t)) => times.push(t),
            Ok(Got::City(c)) => {
                asking -= 1;
                colo = colo.or(c);
            }
            Err(_) => {}
        }
    }
    let best = times.into_iter().min()?;
    Some(Route { ms: u32::try_from(best.as_millis()).unwrap_or(u32::MAX), colo })
}

/// As good as the best route seen: within 15 % (and 10 ms, for noise) of its round trip.
fn as_good(ms: u32, best: u32) -> bool {
    u64::from(ms) <= u64::from(best) * 115 / 100 + 10
}

/// A Cloudflare city WARP came out in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct City {
    code: String,
    /// Its fastest round trip (one timing can be noisy: a route measured 84 ms on one connect
    /// and 177 ms on another).
    ms: u32,
    /// Connects since WARP last landed on it.
    missed: u32,
}

/// The cities seen, from this run and remembered ones.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Seen {
    cities: Vec<City>,
    /// The fastest timing with no city known.
    unknown: Option<u32>,
    /// Connects timed, in all.
    draws: u32,
}

/// Connects in a row after which a city never reached counts as gone (another network, say):
/// with two routes equally likely, a city still there is missed 1 time in 32.
const FORGET_AFTER: u32 = 5;

impl Seen {
    fn add(&mut self, r: &Route) {
        self.draws = self.draws.saturating_add(1);
        let Some(c) = &r.colo else {
            self.unknown = Some(self.unknown.map_or(r.ms, |u| u.min(r.ms)));
            return;
        };
        for city in &mut self.cities {
            city.missed = if city.code == *c { 0 } else { city.missed.saturating_add(1) };
        }
        match self.cities.iter_mut().find(|k| k.code == *c) {
            Some(e) => e.ms = e.ms.min(r.ms),
            None => self.cities.push(City { code: c.clone(), ms: r.ms, missed: 0 }),
        }
    }

    fn best(&self) -> Option<u32> {
        self.cities.iter().map(|e| e.ms).chain(self.unknown).min()
    }

    /// How fast `r`'s route is: its city's best, or its own timing if the city is unknown.
    fn speed(&self, r: &Route) -> u32 {
        r.colo.as_ref().and_then(|c| self.cities.iter().find(|k| k.code == *c)).map_or(r.ms, |e| e.ms)
    }

    /// Forget the cities the last `FORGET_AFTER` connects never reached: another network, or
    /// routes gone. (Called when a run ends without the fastest one; not after a stop.)
    fn drop_unreached(&mut self) {
        self.cities.retain(|k| k.missed < FORGET_AFTER);
    }

    /// `warp_routes.txt`: the Unix time and the connects timed ("1766563200 3"), then a line
    /// for each city: its code, round trip and missed connects ("SIN 84 0").
    fn to_text(&self, now: u64) -> String {
        let mut t = format!("{now} {}\n", self.draws);
        for c in &self.cities {
            t.push_str(&format!("{} {} {}\n", c.code, c.ms, c.missed));
        }
        t
    }

    /// What `text` remembers, unless it is older than `ROUTE_MEMORY_S` (or from the future).
    /// Splitwire 0.5.0 and older wrote no counts: they read as 0.
    fn from_text(text: &str, now: u64) -> Seen {
        let mut lines = text.lines();
        let mut head = lines.next().unwrap_or_default().split_whitespace();
        let Some(saved) = head.next().and_then(|t| t.parse::<u64>().ok()) else { return Seen::default() };
        if saved > now || now - saved > ROUTE_MEMORY_S {
            return Seen::default();
        }
        let cities = lines.filter_map(|l| {
            let mut parts = l.split_whitespace();
            let code = parts.next().filter(|c| c.len() <= 5 && c.chars().all(|ch| ch.is_ascii_alphanumeric()))?;
            let ms = parts.next()?.parse().ok()?;
            Some(City { code: code.to_string(), ms, missed: parts.next().and_then(|m| m.parse().ok()).unwrap_or(0) })
        });
        Seen { cities: cities.collect(), unknown: None, draws: head.next().and_then(|d| d.parse().ok()).unwrap_or(0) }
    }

    fn load() -> Seen {
        Seen::from_text(&std::fs::read_to_string(routes_file()).unwrap_or_default(), unix_now())
    }

    fn save(&self) {
        let file = routes_file();
        if let Err(e) = std::fs::write(&file, self.to_text(unix_now())) {
            crate::log!("could not save the WARP routes in {}: {e}", file.display());
        }
    }
}

fn routes_file() -> PathBuf {
    crate::settings::data_dir().join("warp_routes.txt")
}

fn route_text(r: &Route) -> String {
    format!("{} ms via {}", r.ms, r.colo.as_deref().unwrap_or("an unknown city"))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Keep the route `r`, already added to `seen`? When its city is as good as the best seen, and
/// either two cities are known (so it is the faster one) or `ROUTE_SAMPLES` connects were timed.
/// With no city known: when it is a fifth faster than every timing before (`best_before`), or
/// from the `ROUTE_SAMPLES`th connect on, as good as the best.
fn keep_route(r: &Route, seen: &Seen, best_before: Option<u32>) -> bool {
    let best = seen.best().unwrap_or(r.ms);
    let good = as_good(seen.speed(r), best);
    if r.colo.is_none() {
        let clearly = best_before.is_some_and(|b| u64::from(r.ms) * 100 <= u64::from(b) * 80);
        return clearly || (seen.draws >= ROUTE_SAMPLES && good);
    }
    good && (seen.cities.len() >= 2 || seen.draws >= ROUTE_SAMPLES)
}

/// Reconnects WARP on a new route: off, the endpoint setting changed to another candidate and
/// straight back to `endpoint` (WARP then takes a new local port: see above), on. Err if WARP
/// refused to connect, or its endpoint didn't go back (then it stays off: not left on an
/// address the user didn't choose); else how the wait for the connection ended.
fn reroll(endpoint: &str, stop: &dyn Fn() -> bool) -> Result<Waited, String> {
    disconnect_and_wait(5);
    let away = candidates().into_iter().find(|c| c != endpoint).unwrap_or_default();
    log_failure(&format!("tunnel endpoint set {away}"), cmd(&["tunnel", "endpoint", "set", &away]));
    let mut back = None;
    for _ in 0..2 {
        log_failure(&format!("tunnel endpoint set {endpoint}"), cmd(&["tunnel", "endpoint", "set", endpoint]));
        back = endpoint_override();
        if back.as_deref() == Some(endpoint) {
            break;
        }
    }
    if back.as_deref() != Some(endpoint) {
        return Err(format!("WARP's endpoint reads {back:?} after putting back {endpoint}"));
    }
    connect()?;
    let full = Duration::from_secs(30);
    Ok(wait_within(&Limits { quick: &|| full, full, yields: true }, stop))
}

/// A route that is worth reconnecting for: what `check_route` found, for `settle_route`.
pub struct Slow {
    endpoint: String,
    route: Route,
    seen: Seen,
}

/// WARP has connected: times its route. None if that one stays: it is near (`NEAR_MS`),
/// `keep_route` takes it, or there is nothing to choose (or to measure). Changes nothing about
/// WARP, so it runs while WARP is already in use.
pub fn check_route() -> Option<Slow> {
    // Rerolling sets the endpoint, so only where it is already set (by the search: a network
    // that blocks WARP's own addresses). On WARP's own addresses (an open network, often over
    // MASQUE) the route is left as it is.
    let (status, (endpoint, mode)) = both(status, settings);
    let endpoint = endpoint?;
    if status.as_deref() != Some("Connected") || !full_tunnel(mode.as_deref()) {
        return None;
    }
    let Some(route) = measure_route() else {
        crate::log!("WARP route: Cloudflare's edge didn't answer through the tunnel; not measured");
        return None;
    };
    if route.ms <= NEAR_MS {
        crate::log!("WARP route: {} (near; keeping it)", route_text(&route));
        return None;
    }
    let mut seen = Seen::load();
    if !seen.cities.is_empty() {
        let known: Vec<String> = seen.cities.iter().map(|c| format!("{} {} ms", c.code, c.ms)).collect();
        crate::log!("WARP route: remembered {} ({} connects)", known.join(", "), seen.draws);
    }
    let before = seen.best();
    seen.add(&route);
    let kept = keep_route(&route, &seen, before);
    log_route(1, &route, &seen, kept);
    if kept {
        seen.save();
        return None;
    }
    Some(Slow { endpoint, route, seen })
}

fn log_route(i: usize, now: &Route, seen: &Seen, kept: bool) {
    let slower = !as_good(seen.speed(now), seen.best().unwrap_or(now.ms));
    crate::log!("WARP route: {} (connect {i} of {ROUTE_TRIES}){}", route_text(now),
        if kept { "; keeping it" } else if slower { "; slower than one seen, trying again" } else { "; trying another" });
}

/// `check_route` found a slow (or unproven) route: reroll and look again until `keep_route`
/// takes one, at most `ROUTE_TRIES` connects and `ROUTE_BUDGET` in all. The cities seen are
/// remembered for the next time. `progress(i)` (2-based: connect i of `ROUTE_TRIES`) before each
/// reconnect. Ok with the route WARP ends on (None: not measured); Err(what happened) if a
/// reconnect didn't connect.
pub fn settle_route(from: Slow, progress: &mut dyn FnMut(usize), stop: &dyn Fn() -> bool) -> Result<Option<Route>, String> {
    let Slow { endpoint, route: mut now, mut seen } = from;
    // Turned off (or changed) since the check: then nothing here turns it on again.
    let (status, (still, _)) = both(status, settings);
    if status.as_deref() != Some("Connected") || still.as_deref() != Some(endpoint.as_str()) {
        crate::log!("WARP route: WARP changed since the check; leaving it");
        return Ok(None);
    }
    let started = Instant::now();
    let mut kept = false;
    let mut i = 1;
    while i < ROUTE_TRIES && !stop() {
        if started.elapsed() > ROUTE_BUDGET {
            crate::log!("WARP route: out of time after {i} connects");
            break;
        }
        i += 1;
        progress(i);
        // It was connected a moment ago: a reconnect that doesn't come up gets a second go
        // rather than leaving WARP off.
        let mut up = false;
        for _ in 0..2 {
            let waited = reroll(&endpoint, stop)?;
            if waited == Waited::TurnedOff {
                crate::log!("WARP route: WARP was turned off meanwhile; leaving it off");
                seen.save();
                return Ok(None);
            }
            up = waited == Waited::Connected;
            if up || stop() {
                break;
            }
            crate::log!("WARP route: reconnect {i} did not come up (last status: {}); once more", status_detail());
        }
        if stop() {
            break;
        }
        if !up {
            return Err(format!("WARP did not connect again (last status: {})", status_detail()));
        }
        match measure_route() {
            Some(r) => now = r,
            None => {
                crate::log!("WARP route: not measured on connect {i}; keeping it");
                seen.save();
                return Ok(None);
            }
        }
        let before = seen.best();
        seen.add(&now);
        kept = now.ms <= NEAR_MS || keep_route(&now, &seen, before);
        log_route(i, &now, &seen, kept);
        if kept {
            break;
        }
    }
    if !kept {
        crate::log!("WARP route: keeping {} without a faster one", route_text(&now));
        if !stop() {
            seen.drop_unreached();
        }
    }
    seen.save();
    Ok(Some(now))
}

// -- Getting WARP ------------------------------------------------------------------------------

/// Cloudflare's direct link to the current WARP release for Windows (an .msi).
pub const DOWNLOAD_URL: &str = "https://downloads.cloudflareclient.com/v1/download/windows/ga";
/// WARP's page, named (as plain text) in the panel's "What does this mean?".
pub const PAGE_URL: &str = "https://one.one.one.one/";
pub const NOT_CLOUDFLARE: &str = "what came back isn't Cloudflare's installer; the network may have replaced it";

fn system32(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(name)
}

/// Where the installer is saved: the user's Downloads folder, else the temp folder.
pub fn installer_path() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let dir = home.map(|h| PathBuf::from(h).join("Downloads")).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
    dir.join("Cloudflare_WARP.msi")
}

/// curl's error line without the "curl: (28) " in front.
fn curl_error(stderr: &str) -> Option<String> {
    let line = stderr.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let line = line.strip_prefix("curl: ").unwrap_or(line);
    let line = match line.strip_prefix('(').and_then(|r| r.split_once(") ")) {
        Some((code, rest)) if code.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => line,
    };
    Some(line.trim_end_matches('.').to_string())
}

/// Downloads Cloudflare's installer to `dest` with curl.exe (part of Windows since 10 1803),
/// calling `progress` with the megabytes so far about twice a second. Gives up on a stall
/// (under 1 KB/s for a minute) or when `stop` says so. Err: why, for the user.
pub fn download_installer(dest: &Path, progress: &mut dyn FnMut(u64), stop: &dyn Fn() -> bool) -> Result<(), String> {
    // Schannel's certificate revocation check fails when the revocation servers are blocked,
    // as they may be on the networks this is for: best effort. Curl before 7.70 (Windows 10
    // 1803's) doesn't know the option and exits 2: then once more without it.
    match curl_download(dest, true, progress, stop) {
        Err((2, _)) if cfg!(windows) => curl_download(dest, false, progress, stop).map_err(|(_, why)| why),
        other => other.map_err(|(_, why)| why),
    }
}

/// One curl run: Err((curl's exit code, why)).
fn curl_download(dest: &Path, revoke_best_effort: bool, progress: &mut dyn FnMut(u64), stop: &dyn Fn() -> bool) -> Result<(), (i32, String)> {
    use std::io::Read;
    use std::process::Stdio;
    let curl = if cfg!(windows) { system32("curl.exe") } else { PathBuf::from(crate::probe::curl()) };
    let _ = std::fs::remove_file(dest);
    let mut cmd = std::process::Command::new(&curl);
    cmd.args(["-fsSL", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "60"]);
    if revoke_best_effort && cfg!(windows) {
        cmd.arg("--ssl-revoke-best-effort");
    }
    cmd.arg("-o")
        .arg(dest)
        .arg(DOWNLOAD_URL)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| (-1, format!("could not start curl: {e}")))?;
    loop {
        if stop() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(dest);
            return Err((-1, "stopped".into()));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // -s -S: stderr only ever has the one error line, so it can't fill the pipe first.
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                if status.success() {
                    return Ok(());
                }
                let _ = std::fs::remove_file(dest);
                let code = status.code().unwrap_or(-1);
                return Err((code, curl_error(&err).unwrap_or_else(|| format!("curl exit code {code}"))));
            }
            Ok(None) => {}
            Err(e) => return Err((-1, e.to_string())),
        }
        progress(std::fs::metadata(dest).map(|m| m.len() / 1_000_000).unwrap_or(0));
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The file is Cloudflare's installer: an MSI by its first bytes and, on Windows, with a valid
/// Authenticode signature whose signer is "Cloudflare, Inc." (the name on the real MSI). (A network's block page or captive portal also
/// downloads fine.)
pub fn check_installer(path: &Path) -> Result<(), String> {
    use std::io::Read;
    const MSI: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]; // OLE compound file
    let mut head = [0u8; 8];
    let is_msi = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == MSI;
    if !is_msi {
        crate::log!("WARP installer: not an MSI ({:02x?})", head);
        return Err(NOT_CLOUDFLARE.into());
    }
    if cfg!(windows) {
        let ps = system32(r"WindowsPowerShell\v1.0\powershell.exe");
        // No double quotes in the script: they would need escaping on the command line.
        let quoted = path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$ProgressPreference = 'SilentlyContinue'; $s = Get-AuthenticodeSignature -LiteralPath '{quoted}'; [string]$s.Status + '|' + $s.SignerCertificate.GetNameInfo('SimpleName', $false)"
        );
        let (code, out) = crate::run_hidden(&ps.to_string_lossy(), &["-NoProfile", "-NonInteractive", "-Command", &script]);
        // Stderr is mixed in (PowerShell can print progress records there): look for the line.
        let signed = out.lines().any(|l| l.trim() == "Valid|Cloudflare, Inc.");
        let out = out.trim();
        if code != 0 || !signed {
            crate::log!("WARP installer: signature check said {out:?} (exit {code})");
            // An MSI whose signature didn't check out (or the check itself failed): not a
            // network's sign-in page, so not `NOT_CLOUDFLARE`.
            return Err(format!("the installer's signature didn't check out ({}, exit {code})", one_line(out)));
        }
    }
    Ok(())
}

/// Why Cloudflare's installer didn't finish.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum InstallError {
    /// It was closed, or Windows didn't allow it (msiexec's exit code).
    Denied(i32),
    /// Another installation is running (1618).
    Busy,
    /// Anything else: msiexec's exit code, or None if it couldn't start or had no code.
    Other(Option<i32>),
}

impl InstallError {
    /// msiexec's exit code, for "Technical details".
    pub fn code(self) -> Option<i32> {
        match self {
            InstallError::Denied(c) => Some(c),
            InstallError::Busy => Some(1618),
            InstallError::Other(c) => c,
        }
    }
}

/// msiexec's exit code: Ok(true) installed, Ok(false) cancelled.
fn install_result(code: Option<i32>) -> Result<bool, InstallError> {
    match code {
        Some(0) | Some(1641) | Some(3010) => Ok(true), // 1641 and 3010: done, restart needed
        Some(1602) => Ok(false),                         // the user cancelled
        Some(c @ (1603 | 1625)) => Err(InstallError::Denied(c)),
        Some(1618) => Err(InstallError::Busy),
        other => Err(InstallError::Other(other)),
    }
}

/// Runs the installer (msiexec shows Cloudflare's setup, which asks for admin permission) and
/// waits for it to close. Ok(true): installed; Ok(false): cancelled.
pub fn run_installer(path: &Path) -> Result<bool, InstallError> {
    let status = std::process::Command::new(system32("msiexec.exe")).arg("/i").arg(path).status().map_err(|e| {
        crate::log!("could not start the WARP installer: {e}");
        InstallError::Other(None)
    })?;
    install_result(status.code())
}


// -- Linux: installing WARP, its setup, its app ---------------------------------------------

/// The script that installs Cloudflare's package (`linux/get-warp.sh`; install.sh runs the same
/// one). Its exit codes are `GET_*`.
#[cfg(target_os = "linux")]
pub const GET_WARP_SCRIPT: &str = include_str!("../../../linux/get-warp.sh");

/// get-warp.sh: no apt and no dnf/yum.
pub const GET_UNSUPPORTED: i32 = 10;
/// get-warp.sh: Cloudflare has no packages for this release.
pub const GET_NO_PACKAGES: i32 = 11;
/// get-warp.sh: Cloudflare's servers couldn't be reached.
pub const GET_BLOCKED: i32 = 12;
/// get-warp.sh: another installation holds the package manager.
pub const GET_BUSY: i32 = 13;
/// pkexec: the password dialog was closed.
pub const PKEXEC_DISMISSED: i32 = 126;
/// pkexec: not allowed, or no password dialog (polkit agent) to ask with.
pub const PKEXEC_NOT_ALLOWED: i32 = 127;

/// How the Linux install ended, from pkexec's (or the script's) exit code: Ok(true) installed,
/// Ok(false) the password dialog was closed, Err(Ok(..)) the network blocked it, Err(Err(..))
/// anything else.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn linux_install_result(code: Option<i32>) -> Result<bool, Result<(), InstallError>> {
    match code {
        Some(0) => Ok(true),
        Some(PKEXEC_DISMISSED) => Ok(false),
        Some(GET_BLOCKED) => Err(Ok(())),
        Some(GET_BUSY) => Err(Err(InstallError::Busy)),
        Some(c @ PKEXEC_NOT_ALLOWED) => Err(Err(InstallError::Denied(c))),
        other => Err(Err(InstallError::Other(other))),
    }
}

/// Runs get-warp.sh as root through pkexec, which shows the desktop's password dialog, and
/// waits for it. Ok(true): installed; Ok(false): the dialog was closed; Err(Ok(why)): the
/// network blocked Cloudflare; Err(Err(e)): any other failure.
#[cfg(target_os = "linux")]
pub fn install_linux() -> Result<bool, Result<String, InstallError>> {
    use std::process::Stdio;
    let Some(pkexec) = ["/usr/bin/pkexec", "/bin/pkexec"].into_iter().map(PathBuf::from).find(|p| p.is_file()) else {
        crate::log!("pkexec is missing: can't ask for the password to install WARP");
        return Err(Err(InstallError::Denied(PKEXEC_NOT_ALLOWED)));
    };
    let out = std::process::Command::new(pkexec)
        .args(["/bin/sh", "-c", GET_WARP_SCRIPT, "get-warp.sh"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            crate::log!("could not start pkexec: {e}");
            Err(InstallError::Other(None))
        })?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(40) {
        crate::log!("get-warp: {line}");
    }
    let code = out.status.code();
    crate::log!("get-warp.sh ended with {:?}", code);
    match linux_install_result(code) {
        Ok(done) => Ok(done),
        Err(Ok(())) => Err(Ok(text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("Cloudflare's servers couldn't be reached").to_string())),
        Err(Err(e)) => Err(Err(e)),
    }
}

/// The command that sets WARP up on Linux; the user accepts Cloudflare's terms in it.
pub const LINUX_SETUP_COMMAND: &str = "warp-cli registration new";

/// How a terminal emulator takes the command to run.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
#[derive(Clone, Copy)]
enum TermArgs {
    /// These arguments, then the program and its arguments (`sh -c <script>`).
    Rest(&'static [&'static str]),
    /// This option, then the whole command as one string the terminal splits like a shell.
    /// (GNOME Console before 43, as on Ubuntu 22.04, takes only that; tilix joins the rest
    /// into one string itself, with its own quoting.)
    OneString(&'static str),
}

/// Terminal emulators: (program, how it takes a command, the desktops it belongs to).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
const TERMINALS: &[(&str, TermArgs, &[&str])] = &[
    ("xdg-terminal-exec", TermArgs::Rest(&[]), &[]),
    ("ptyxis", TermArgs::Rest(&["--"]), &["GNOME"]),
    ("kgx", TermArgs::OneString("-e"), &["GNOME"]),
    ("gnome-terminal", TermArgs::Rest(&["--"]), &["GNOME", "Unity", "Pantheon", "Budgie"]),
    ("konsole", TermArgs::Rest(&["-e"]), &["KDE"]),
    ("xfce4-terminal", TermArgs::Rest(&["-x"]), &["XFCE"]),
    ("mate-terminal", TermArgs::Rest(&["-x"]), &["MATE"]),
    ("lxterminal", TermArgs::Rest(&["-e"]), &["LXDE"]),
    ("qterminal", TermArgs::Rest(&["-e"]), &["LXQt"]),
    ("x-terminal-emulator", TermArgs::Rest(&["-e"]), &[]),
    ("tilix", TermArgs::OneString("-e"), &[]),
    ("alacritty", TermArgs::Rest(&["-e"]), &[]),
    ("kitty", TermArgs::Rest(&[]), &[]),
    ("foot", TermArgs::Rest(&[]), &[]),
    ("wezterm", TermArgs::Rest(&["start", "--"]), &[]),
    ("xterm", TermArgs::Rest(&["-e"]), &[]),
];

/// `s` quoted for a POSIX shell: in single quotes, each ' written as '\''.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The arguments for a terminal to run `sh -c <script>`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn terminal_args(how: TermArgs, script: &str) -> Vec<String> {
    match how {
        TermArgs::Rest(pre) => pre.iter().map(|a| a.to_string()).chain(["sh".into(), "-c".into(), script.into()]).collect(),
        TermArgs::OneString(opt) => vec![opt.into(), format!("sh -c {}", shell_quote(script))],
    }
}

/// TERMINALS in the order to try: xdg-terminal-exec and x-terminal-emulator (the user's or
/// the system's choice, where set up), the ones of this desktop (XDG_CURRENT_DESKTOP), then
/// the rest as listed.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn terminal_order(current_desktop: &str) -> Vec<(&'static str, TermArgs)> {
    // The user's or the system's choice first: xdg-terminal-exec, and Debian's alternative.
    const CHOSEN: [&str; 2] = ["xdg-terminal-exec", "x-terminal-emulator"];
    let ours = |desks: &[&str]| current_desktop.split(':').any(|d| desks.iter().any(|x| x.eq_ignore_ascii_case(d)));
    let first = CHOSEN.iter().filter_map(|c| TERMINALS.iter().find(|(n, _, _)| n == c));
    let desktop = TERMINALS.iter().filter(|(n, _, d)| !CHOSEN.contains(n) && ours(d));
    let rest = TERMINALS.iter().filter(|(n, _, d)| !CHOSEN.contains(n) && !ours(d));
    first.chain(desktop).chain(rest).map(|(n, how, _)| (*n, *how)).collect()
}

/// The script run in the terminal: the command, then a pause so its last words stay readable.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn terminal_script(command: &str) -> String {
    format!("echo 'Splitwire: setting up Cloudflare WARP. Read its terms and answer y to accept them.'; echo; {command}; echo; printf 'Press Enter to close this window. '; read _")
}

/// A program on PATH (or in the usual bin folders) that can be run.
#[cfg(target_os = "linux")]
fn find_program(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(["/usr/local/bin", "/usr/bin", "/bin", "/snap/bin"].map(PathBuf::from));
    dirs.into_iter()
        .map(|d| d.join(name))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Opens a terminal running `warp-cli registration new`, where the user reads and accepts
/// Cloudflare's terms. False if no terminal could be started.
#[cfg(target_os = "linux")]
pub fn open_setup_terminal() -> bool {
    let script = terminal_script(LINUX_SETUP_COMMAND);
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    // $TERMINAL, the user's own choice, takes `-e program args` (xterm's convention).
    let user = std::env::var("TERMINAL").ok().filter(|t| !t.is_empty() && !t.contains(char::is_whitespace));
    let candidates = user.iter().map(|t| (t.as_str(), TermArgs::Rest(&["-e"]))).chain(terminal_order(&desktop));
    for (name, how) in candidates {
        let Some(path) = (if name.contains('/') { Some(PathBuf::from(name)) } else { find_program(name) }) else { continue };
        let mut c = std::process::Command::new(&path);
        // Splitwire's own WebKit setting isn't the terminal's business.
        // Its own process group: a Ctrl+C in the terminal Splitwire was started from isn't its.
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        c.args(terminal_args(how, &script)).env_remove("WEBKIT_DISABLE_DMABUF_RENDERER");
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(e) => {
                crate::log!("could not open {}: {e}", path.display());
                continue;
            }
        };
        // A terminal that didn't take these arguments exits at once with an error: try the
        // next. Still running, or handed to its server (exit 0): it opened.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        let failed = loop {
            match child.try_wait() {
                Ok(Some(status)) => break (!status.success()).then(|| status.to_string()),
                Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(100)),
                Ok(None) => break None,
                Err(e) => break Some(e.to_string()),
            }
        };
        crate::reap(child);
        match failed {
            None => {
                crate::log!("opened {} for `{LINUX_SETUP_COMMAND}`", path.display());
                return true;
            }
            Some(why) => crate::log!("{} did not open ({why}); trying another terminal", path.display()),
        }
    }
    crate::log!("no terminal app found to run `{LINUX_SETUP_COMMAND}`");
    false
}

/// From the text of a .desktop file: true if it is Cloudflare WARP's own app (not a terminal
/// command, not hidden).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn is_warp_desktop_entry(text: &str) -> bool {
    let get = |key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key)).map(str::trim).unwrap_or("");
    let name = get("Name=").to_ascii_lowercase();
    let exec = get("Exec=");
    (name.contains("warp") || name.contains("cloudflare"))
        && !exec.is_empty()
        && !exec.contains("warp-cli")
        && !get("NoDisplay=").eq_ignore_ascii_case("true")
        && !get("Hidden=").eq_ignore_ascii_case("true")
}

/// The Cloudflare WARP app's desktop entry: (id for `gtk-launch`, file), if its package
/// installed one.
#[cfg(target_os = "linux")]
fn linux_app_entry() -> Option<(String, PathBuf)> {
    let dirs = ["/usr/share/applications", "/usr/local/share/applications"];
    for d in dirs {
        let Ok(entries) = std::fs::read_dir(d) else { continue };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if !(lower.ends_with(".desktop") && (lower.contains("cloudflare") || lower.contains("warp"))) {
                continue;
            }
            if std::fs::read_to_string(e.path()).is_ok_and(|t| is_warp_desktop_entry(&t)) {
                return Some((name.trim_end_matches(".desktop").to_string(), e.path()));
            }
        }
    }
    None
}

/// The Cloudflare WARP app: "Cloudflare WARP.exe" next to warp-cli.exe, else in
/// %ProgramW6432%\Cloudflare\Cloudflare WARP (the folder install.ps1 uses). Unverified name on
/// a real install; None if it isn't there.
pub fn app_exe() -> Option<PathBuf> {
    const EXE: &str = "Cloudflare WARP.exe";
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = cli().and_then(|c| c.parent().map(Path::to_path_buf)) {
        dirs.push(dir);
    }
    for var in ["ProgramW6432", "ProgramFiles"] {
        if let Some(pf) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            dirs.push(PathBuf::from(pf).join("Cloudflare").join("Cloudflare WARP"));
        }
    }
    dirs.into_iter().map(|d| d.join(EXE)).find(|p| p.is_file())
}

/// Opens the Cloudflare WARP app ("Open WARP"). False if it isn't found or doesn't start.
/// On Linux, the app from the cloudflare-warp package (2026.4 and newer have one), through
/// its desktop entry.
#[cfg(target_os = "linux")]
pub fn open_app() -> bool {
    let Some((id, file)) = linux_app_entry() else {
        crate::log!("no Cloudflare WARP app (desktop entry) found");
        return false;
    };
    let launchers: [(&str, Vec<String>); 2] =
        [("gtk-launch", vec![id.clone()]), ("gio", vec!["launch".into(), file.to_string_lossy().into_owned()])];
    for (prog, args) in launchers {
        if let Some(p) = ["/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(prog)).find(|p| p.is_file()) {
            if let Ok(child) = std::process::Command::new(p).args(&args).spawn() {
                crate::reap(child);
                return true;
            }
        }
    }
    crate::log!("could not open the Cloudflare WARP app ({id})");
    false
}

/// Opens the Cloudflare WARP app ("Open WARP"). False if it isn't found or doesn't start.
#[cfg(not(target_os = "linux"))]
pub fn open_app() -> bool {
    let Some(exe) = app_exe() else {
        crate::log!("the Cloudflare WARP app was not found next to warp-cli.exe or in Program Files");
        return false;
    };
    match std::process::Command::new(&exe).spawn() {
        Ok(_) => true,
        Err(e) => {
            crate::log!("could not open {}: {e}", exe.display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_pieces() {
        let trace = "fl=12f\nh=1.1.1.1\nip=104.28.1.2\nts=1.2\nvisit_scheme=http\ncolo=SIN\nsliver=none\nwarp=on\n";
        assert_eq!(parse_colo(trace).as_deref(), Some("SIN"));
        assert_eq!(parse_colo("HTTP/1.1 403 Forbidden\r\n\r\n"), None);
        assert_eq!(parse_colo("colo=\n"), None);
        let redirect = "HTTP/1.1 301 Moved Permanently\r\nServer: cloudflare\r\nLocation: https://1.1.1.1/cdn-cgi/trace\r\nCF-RAY: a644195988a3dc97-CCU\r\n\r\n<html>";
        assert_eq!(parse_colo(redirect).as_deref(), Some("CCU"));
        // Singapore (about 90 ms) after Marseille (about 140 ms): keep it; the other way: retry.
        assert!(as_good(90, 140));
        assert!(!as_good(140, 90));
        assert!(as_good(100, 92) && as_good(110, 100) && !as_good(130, 100));
        let route = |ms: u32, c: &str| Route { ms, colo: (!c.is_empty()).then(|| c.to_string()) };
        let city = |code: &str, ms: u32, missed: u32| City { code: code.to_string(), ms, missed };
        // Feeds connects in order, starting from `memory`; whether each one is kept.
        let run = |memory: &Seen, routes: &[Route]| -> Vec<bool> {
            let mut seen = memory.clone();
            routes.iter().map(|r| {
                let before = seen.best();
                seen.add(r);
                keep_route(r, &seen, before)
            }).collect()
        };
        let none = Seen::default();
        // Nothing remembered: Marseille then Singapore: two cities, the faster one kept.
        assert_eq!(run(&none, &[route(133, "MRS"), route(85, "SIN")]), [false, true]);
        // Three alike: kept on the third.
        assert_eq!(run(&none, &[route(133, "MRS"), route(134, "MRS"), route(135, "MRS")]), [false, false, true]);
        // A noisy timing in the same city is not another route.
        assert_eq!(run(&none, &[route(177, "MRS"), route(135, "MRS")]), [false, false]);
        // Singapore first, then Marseille: back to Singapore, even if that timing is noisy
        // (one Singapore connect measured 129 ms): its city's best counts.
        assert_eq!(run(&none, &[route(84, "SIN"), route(160, "MRS"), route(129, "SIN")]), [false, false, true]);
        // ... and never settles for Marseille once Singapore was seen.
        assert_eq!(run(&none, &[route(88, "SIN"), route(132, "MRS"), route(140, "MRS"), route(135, "MRS")]), [false, false, false, false]);
        // Remembered (as written before 0.6): a Singapore draw is kept on the first connect;
        // Marseille never.
        let text = "1000\nSIN 84\nMRS 133\n";
        let memory = Seen::from_text(text, 1000 + 3600);
        assert_eq!(memory.cities, [city("SIN", 84, 0), city("MRS", 133, 0)]);
        assert_eq!(run(&memory, &[route(97, "SIN")]), [true]);
        assert_eq!(run(&memory, &[route(140, "MRS"), route(150, "MRS"), route(90, "SIN")]), [false, false, true]);
        // A nearer city than any remembered (another network) is kept at once.
        assert_eq!(run(&memory, &[route(60, "BOM")]), [true]);
        // One route only: the first run takes three connects, the next one none.
        let mut one = Seen::default();
        for ms in [133, 134, 135] {
            one.add(&route(ms, "MRS"));
        }
        let one = Seen::from_text(&one.to_text(2000), 2000);
        assert_eq!((one.draws, &one.cities[..]), (3, &[city("MRS", 133, 0)][..]));
        assert_eq!(run(&one, &[route(140, "MRS")]), [true]);
        // Old, future or broken memory is ignored.
        assert!(Seen::from_text(text, 1000 + ROUTE_MEMORY_S + 1).cities.is_empty());
        assert!(Seen::from_text(text, 999).cities.is_empty());
        assert!(Seen::from_text("x\nSIN 84\n", 1000).cities.is_empty());
        assert_eq!(Seen::from_text("", 1000), Seen::default());
        assert_eq!(Seen::from_text("1000\nSIN 84\nbad line\nA-B 3\n", 1000).cities, [city("SIN", 84, 0)]);
        // Saved and read back.
        let mut s = memory.clone();
        s.add(&route(81, "SIN"));
        assert_eq!(Seen::from_text(&s.to_text(5000), 5000).cities, [city("SIN", 81, 0), city("MRS", 133, 1)]);
        // A city the connects no longer reach is dropped, but only after enough of them, counted
        // over runs (one run may have time for two only).
        for _ in 0..FORGET_AFTER - 1 {
            s.drop_unreached();
            assert_eq!(s.cities.len(), 2);
            s = Seen::from_text(&s.to_text(5000), 5000);
            s.add(&route(81, "SIN"));
        }
        s.drop_unreached();
        assert_eq!(s.cities, [city("SIN", 81, 0)]);
        // Unknown cities: timings alone, as good as the best from the third connect.
        assert_eq!(run(&none, &[route(140, ""), route(145, ""), route(138, "")]), [false, false, true]);
        assert_eq!(run(&none, &[route(140, ""), route(100, "")]), [false, true]);
        assert_eq!(run(&none, &[route(90, ""), route(140, ""), route(150, "")]), [false, false, false]);
    }

    #[test]
    fn times_a_route_quickly() {
        use std::io::{Read, Write};
        // Cloudflare's edge, played by this computer.
        let edge = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = edge.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in edge.incoming() {
                let Ok(mut s) = s else { return };
                std::thread::spawn(move || {
                    let mut buf = [0u8; 512];
                    if matches!(s.read(&mut buf), Ok(n) if n > 0) {
                        let _ = s.write_all(b"HTTP/1.1 301 Moved Permanently\r\nCF-RAY: a644195988a3dc97-SIN\r\n\r\n");
                    }
                });
            }
        });
        let t = Instant::now();
        let r = measure_route_at(addr).unwrap();
        assert_eq!(r.colo.as_deref(), Some("SIN"));
        assert!(r.ms < 100, "{r:?}");
        assert!(t.elapsed() < Duration::from_millis(900), "{:?}", t.elapsed());
    }

    /// Against the WARP installed here, which ends connected (and may reconnect):
    /// `cargo test -p splitwire-core route_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn route_live() {
        crate::log::init(); // the "WARP route:" lines, in `crate::log::path()`
        println!("now: {:?}", measure_route());
        match check_route() {
            None => println!("kept"),
            Some(slow) => {
                let r = settle_route(slow, &mut |i| println!("reconnecting ({i} of {ROUTE_TRIES})"), &|| false);
                println!("settled: {r:?}");
            }
        }
    }

    #[test]
    fn search_time_left() {
        let s = Duration::from_secs;
        // 16 addresses for 5 s each, then 3 for 18 s, each 2 s more for the rest of a try.
        assert_eq!(time_left(1, 16, 3, s(5)), s(16 * 7 + 3 * 20));
        assert_eq!(time_left(0, 16, 3, s(5)), s(16 * 7 + 3 * 20));
        assert_eq!(time_left(16, 16, 3, s(5)), s(7 + 3 * 20));
        assert_eq!(time_left(17, 16, 3, s(5)), s(3 * 20));
        assert_eq!(time_left(19, 16, 3, s(5)), s(20));
        // A slow link: one pass, with (almost) all the time there is.
        assert_eq!(time_left(16, 16, 0, s(17)), s(19));
    }

    #[test]
    fn tells_how_far_a_connect_got() {
        let stage = |reason: &str| parse_status(&format!(r#"{{"status":"Connecting","reason":{reason}}}"#)).unwrap();
        assert_eq!(stage(r#""PerformingHappyEyeballs""#), ("Connecting".to_string(), Stage::Waiting));
        assert_eq!(stage(r#""Performing Happy Eyeballs""#).1, Stage::Waiting);
        assert_eq!(stage(r#""CheckingNetwork""#).1, Stage::Waiting);
        assert_eq!(stage(r#"{"HappyEyeballsFailed":{"detail":"AllChecksTimedOut"}}"#).1, Stage::Waiting);
        for r in ["EstablishingConnection", "InitializingTunnelInterface", "SettingRoutes", "ApplyingDnsSettings",
            "PerformingConnectivityChecks", "ValidatingDnsConfiguration"] {
            assert_eq!(stage(&format!("\"{r}\"")).1, Stage::Answered, "{r}");
        }
        assert_eq!(stage(r#""SomethingNew""#).1, Stage::Unknown);
        assert_eq!(parse_status(r#"{"status":"Connecting"}"#).unwrap().1, Stage::Unknown);
        // Turned off by someone, or off for a moment by itself.
        for off in [r#"{"status":"Disconnected","reason":"Manual"}"#, r#"{"status":"Disconnected","reason":null}"#, r#"{"status":"Disconnected"}"#] {
            assert_eq!(parse_status(off).unwrap().1, Stage::TurnedOff, "{off}");
        }
        assert_eq!(parse_status(r#"{"status":"Disconnected","reason":"SettingsChanged"}"#).unwrap().1, Stage::Unknown);
    }

    #[test]
    fn linux_pieces() {
        assert!(terms_pending("NOTICE:\n\nCloudflare only collects... Accept Terms of Service and Privacy Policy? [y/N]\nError: no tty"));
        assert!(!terms_pending("Status update: Disconnected"));
        // What warp-cli prints, with no terminal, until the terms are accepted (every command).
        assert!(terms_pending("Please accept the WARP Terms of Service by running this command in a TTY or by passing the --accept-tos flag.\n"));
        assert!(status_needs_setup(TERMS_STATUS));
        assert_eq!(linux_install_result(Some(0)), Ok(true));
        assert_eq!(linux_install_result(Some(126)), Ok(false));
        assert_eq!(linux_install_result(Some(12)), Err(Ok(())));
        assert_eq!(linux_install_result(Some(13)), Err(Err(InstallError::Busy)));
        assert_eq!(linux_install_result(Some(127)), Err(Err(InstallError::Denied(127))));
        assert_eq!(linux_install_result(Some(10)), Err(Err(InstallError::Other(Some(10)))));
        assert_eq!(linux_install_result(None), Err(Err(InstallError::Other(None))));
        let s = terminal_script(LINUX_SETUP_COMMAND);
        assert!(s.contains("; warp-cli registration new;") && s.ends_with("read _"));
        assert!(!s.contains("accept-tos") && !s.contains("--accept"), "never accepts the terms for the user");
        assert!(TERMINALS.iter().any(|(t, _, _)| *t == "xterm"));
        // Each terminal's command line, as exec sees it.
        let args = |name: &str| {
            let how = TERMINALS.iter().find(|(n, _, _)| *n == name).map(|(_, h, _)| *h).unwrap();
            terminal_args(how, "echo 'hi'; read _")
        };
        assert_eq!(args("ptyxis"), ["--", "sh", "-c", "echo 'hi'; read _"]);
        assert_eq!(args("gnome-terminal"), ["--", "sh", "-c", "echo 'hi'; read _"]);
        assert_eq!(args("konsole"), ["-e", "sh", "-c", "echo 'hi'; read _"]);
        assert_eq!(args("wezterm"), ["start", "--", "sh", "-c", "echo 'hi'; read _"]);
        assert_eq!(args("kitty"), ["sh", "-c", "echo 'hi'; read _"]);
        assert_eq!(args("kgx"), ["-e", r#"sh -c 'echo '\''hi'\''; read _'"#]);
        assert_eq!(args("tilix"), args("kgx"));
        // xdg-terminal-exec first, then this desktop's own, then the rest; xterm last.
        let names = |d: &str| terminal_order(d).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(&names("ubuntu:GNOME")[..5], ["xdg-terminal-exec", "x-terminal-emulator", "ptyxis", "kgx", "gnome-terminal"]);
        assert_eq!(&names("KDE")[..3], ["xdg-terminal-exec", "x-terminal-emulator", "konsole"]);
        assert_eq!(names("X-Cinnamon").last(), Some(&"xterm"));
        assert_eq!(names("").len(), TERMINALS.len());
        assert!(is_warp_desktop_entry("[Desktop Entry]\nName=Cloudflare WARP\nExec=/usr/bin/warp-taskbar\n"));
        assert!(!is_warp_desktop_entry("[Desktop Entry]\nName=Cloudflare WARP\nExec=/usr/bin/warp-taskbar\nNoDisplay=true\n"));
        assert!(!is_warp_desktop_entry("[Desktop Entry]\nName=Files\nExec=nautilus\n"));
    }

    #[test]
    fn parses_status() {
        let status = |out: &str| parse_status(out).map(|s| s.0);
        assert_eq!(status(r#"{"status":"Connected"}"#).as_deref(), Some("Connected"));
        assert_eq!(status("note: x\n{\"status\": \"Disconnected\", \"reason\": \"Manual\"}\n").as_deref(), Some("Disconnected"));
        assert_eq!(parse_status("Error: daemon not running"), None);
        assert_eq!(parse_status(r#"{"other":1}"#), None);
    }

    #[test]
    fn parses_endpoint() {
        let out = "Merged settings:\n(user set)\tOverride WARP endpoint: 188.114.97.1:854\nMode: WarpWithDnsOverHttps\n";
        assert_eq!(parse_endpoint(out).as_deref(), Some("188.114.97.1:854"));
        assert_eq!(parse_endpoint("Mode: Warp\n"), None);
        assert_eq!(parse_endpoint("Override WARP endpoint:   \n"), None);
    }

    #[test]
    fn parses_mode() {
        let out = "Merged settings:\n(user set)\tOverride WARP endpoint: 188.114.97.1:854\n(default)\tMode: WarpWithDnsOverHttps\n";
        assert_eq!(parse_mode(out).as_deref(), Some("WarpWithDnsOverHttps"));
        assert_eq!(parse_mode("Mode: Warp\n").as_deref(), Some("Warp"));
        assert_eq!(parse_mode("Nothing here\n"), None);
        for m in ["Warp", "WarpWithDnsOverHttps", "WarpWithDnsOverTls", "TunnelOnly"] {
            assert!(full_tunnel(Some(m)), "{m}");
        }
        for m in ["DnsOverHttps", "DnsOverTls", "WarpProxy on port 40000"] {
            assert!(!full_tunnel(Some(m)), "{m}");
        }
        assert!(!full_tunnel(None));
    }

    #[test]
    fn reads_the_protocols_warp_dialed() {
        // WARP 2025.9.558 on Windows, set to WireGuard, still dialing MASQUE.
        let old = "2026-12-01T10:39:20.938Z DEBUG firewall::change: Firewall allow tunnel UDP ipv4=[188.114.97.1] ipv6=[]\n\
            2026-12-01T10:39:20.966Z DEBUG main_loop:connect_with_fallback{primary=\"masque\" fallback=\"H2\"}:happy_eyeballs_with_retry{protocol=\"masque\" pq=true}: warp_edge::happy_eyeballs: Attempting Happy Eyeballs to 188.114.97.1:854 / [::]:0\n\
            2026-12-01T10:39:21.972Z DEBUG slog: connection timedout\n";
        assert_eq!(dialed_protocols(old), (true, false));
        // A later Windows WARP, other span names.
        let racing = "2026-12-01T10:53:43.749Z ERROR connect_with_protocol_racing{primary=\"masque\" secondary=\"H2\"}:happy_eyeballs_barebones_with_retry{protocol=\"masque\" pq=false}: warp_edge::happy_eyeballs: Happy eyeballs error AllChecksTimedOut\n";
        assert_eq!(dialed_protocols(racing), (true, false));
        // WARP 2026.9 on macOS, over WireGuard.
        let new = "2026-12-01T10:21:12.700Z DEBUG main_loop:connect_single_protocol{protocol=\"wireguard\"}:happy_eyeballs_with_retry{protocol=\"wireguard\" pq=true}: warp_edge::happy_eyeballs: Attempting\n\
            2026-12-01T10:21:27.087Z DEBUG tunnel_loop{protocol=\"wireguard\"}: warp_edge::connection_provider: Aborted connection driver task\n";
        assert_eq!(dialed_protocols(new), (false, true));
        // Any WireGuard attempt at all means WARP honours the setting: not flagged.
        assert_eq!(dialed_protocols(&format!("{old}{new}")), (true, true));
        assert_eq!(dialed_protocols("DEBUG captive_portal: Running captive portal detections\n"), (false, false));
        assert_eq!(dialed_protocols("tunnel_loop{protocol=\"wiregu"), (false, false));
    }

    #[test]
    fn tells_wireguard_keys_from_masque_keys() {
        // Made-up keys in the shapes `warp-cli registration show` prints.
        let wireguard = "0123456789abcdef".repeat(4);
        // DER header of an ECDSA P-256 public key, then a 65-byte point.
        let masque = format!("3059301306072a8648ce3d020106082a8648ce3d03010703420004{}", "ab".repeat(64));
        let show = |key: &str| format!("Account type: Free\r\nID: x\r\nPublic key: {key}\r\nAccount ID: y\r\n");
        assert_eq!(parse_key_kind(&show(&wireguard)), Some(KeyKind::WireGuard));
        assert_eq!(parse_key_kind(&show(&wireguard.to_uppercase())), Some(KeyKind::WireGuard));
        assert_eq!(parse_key_kind(&show(&masque)), Some(KeyKind::Masque));
        assert_eq!(parse_key_kind(&format!("public KEY:   {masque}\n")), Some(KeyKind::Masque));
        // Unfamiliar shapes: left alone.
        assert_eq!(parse_key_kind(&show("n0tHex+base64/key=")), None);
        assert_eq!(parse_key_kind(&show(&"ab".repeat(40))), None);
        // Starts like one but isn't a P-256 key: never re-keyed for.
        assert_eq!(parse_key_kind(&show(&masque[..120])), None);
        assert_eq!(parse_key_kind(&show(&format!("{masque}00"))), None);
        assert_eq!(parse_key_kind(&show(&format!("3076{}", &masque[4..]))), None);
        assert_eq!(parse_key_kind(&show("")), None);
        assert_eq!(parse_key_kind("Error: Failed to communicate with the WARP API\n"), None);
    }

    #[test]
    fn reads_account_type_and_protocol_source() {
        assert!(is_free_account("Account type: Free\r\nID: x\r\n"));
        assert!(!is_free_account("Account type: Team\r\n"));
        assert!(!is_free_account("Error: not registered\n"));
        // From WARP's own output: set with warp-cli (by the user or Splitwire).
        assert!(protocol_chosen("(default)       Mode: Warp\r\n(consumer overrides)    WARP tunnel protocol: WireGuard\r\n"));
        assert!(protocol_chosen("(user set)\tWARP tunnel protocol: MASQUE\n"));
        // Cloudflare's default, as WARP 2026.9.3927 on Windows shows it after `protocol reset`.
        assert!(!protocol_chosen("(network policy)        WARP tunnel protocol: MASQUE\r\n(not set)       MASQUE Protocol Settings:\r\n"));
        assert!(!protocol_chosen("(default)\tWARP tunnel protocol: MASQUE\n"));
        assert!(!protocol_chosen("(api defaults)\tWARP tunnel protocol: MASQUE\n"));
        assert!(!protocol_chosen("Mode: Warp\n"));
    }

    #[test]
    fn setup_tries_are_capped_and_settle() {
        let dir = std::env::temp_dir().join(format!("splitwire-keyed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("warp_keyed.txt");
        let _ = std::fs::remove_file(&file);
        assert!(setup_tries_left(&file, "a"));
        for _ in 0..SETUP_TRIES {
            assert!(setup_tries_left(&file, "a"));
            assert!(note_keyed(&file, "a"));
        }
        assert!(!setup_tries_left(&file, "a"));
        assert!(setup_tries_left(&file, "b"), "other registrations unaffected");
        assert!(note_keyed(&file, "b"));
        assert!(note_keyed(&file, "b done"));
        assert!(!setup_tries_left(&file, "b"));
        // Unwritable: says so, so nothing is tried.
        assert!(!note_keyed(&dir.join("missing-dir").join("x.txt"), "c"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_device_id() {
        let out = "Account type: Free\r\nID: 11111111-2222-3333-4444-555555555555\r\nDevice ID: 11111111-2222-3333-4444-555555555555\r\nPublic key: ab\r\n";
        assert_eq!(parse_device_id(out).as_deref(), Some("11111111-2222-3333-4444-555555555555"));
        assert_eq!(parse_device_id("Device ID:   \n"), None);
        assert_eq!(parse_device_id("Error: not registered\n"), None);
    }

    #[test]
    fn key_failures_read_short() {
        assert_eq!(key_failure(1, "Error: Failed to communicate with the WARP API.\n"), "Failed to communicate with the WARP API");
        assert_eq!(key_failure(0, "ok"), "WARP kept its MASQUE key");
        assert_eq!(key_failure(3, "  "), "warp-cli exit code 3");
        assert_eq!(key_failure(1, &"x".repeat(300)).chars().count(), 118);
    }

    #[test]
    fn hotspot_need_follows_key_protocol_and_device() {
        let wireguard = "0123456789abcdef".repeat(4);
        let masque = format!("3059301306072a8648ce3d020106082a8648ce3d03010703420004{}", "ab".repeat(64));
        let reg = |key: &str, id: &str| format!("Account type: Free\r\nDevice ID: {id}\r\nPublic key: {key}\r\n");
        let wg = "(user set)\tWARP tunnel protocol: WireGuard\n";
        let mq = "(default)\tWARP tunnel protocol: MASQUE\n";
        assert_eq!(hotspot_needed(Some(&reg(&masque, "a")), wg, Some("a")), Some(true));
        assert_eq!(hotspot_needed(Some(&reg(&masque, "a")), wg, None), Some(true));
        assert_eq!(hotspot_needed(Some(&reg(&wireguard, "a")), wg, Some("a")), Some(false), "re-keyed");
        assert_eq!(hotspot_needed(Some(&reg(&masque, "a")), mq, Some("a")), Some(false), "protocol reset by the user");
        assert_eq!(hotspot_needed(Some(&reg(&masque, "b")), wg, Some("a")), Some(false), "a new registration");
        assert_eq!(hotspot_needed(None, wg, Some("a")), None, "WARP not answering");
        assert_eq!(hotspot_needed(None, mq, Some("a")), Some(false), "protocol reset, registration gone");
        assert_eq!(hotspot_needed(Some(&reg("zz", "a")), wg, Some("a")), None, "unreadable key");
    }

    #[test]
    fn tells_setup_refusals_and_statuses() {
        assert!(refusal_needs_setup("Error: Missing registration. Accept the terms first."));
        assert!(refusal_needs_setup("You must accept the Terms of Service."));
        assert!(refusal_needs_setup("Please accept the WARP Terms of Service by running this command in a TTY or by passing the --accept-tos flag."));
        assert!(!refusal_needs_setup("Error: daemon not running."));
        assert!(status_needs_setup("RegistrationMissing"));
        assert!(status_needs_setup("Registration Missing"));
        for s in ["Connected", "Connecting", "Disconnected", "Unable"] {
            assert!(!status_needs_setup(s), "{s}");
        }
    }

    #[test]
    fn installer_exit_codes() {
        assert_eq!(install_result(Some(0)), Ok(true));
        assert_eq!(install_result(Some(3010)), Ok(true));
        assert_eq!(install_result(Some(1602)), Ok(false));
        assert_eq!(install_result(Some(1603)), Err(InstallError::Denied(1603)));
        assert_eq!(install_result(Some(1618)), Err(InstallError::Busy));
        assert_eq!(install_result(Some(1618)).unwrap_err().code(), Some(1618));
        assert_eq!(install_result(Some(42)), Err(InstallError::Other(Some(42))));
        assert_eq!(install_result(None), Err(InstallError::Other(None)));
    }

    #[test]
    fn parses_protocol() {
        // From WARP 2025.9.558 on Windows.
        let out = "(default)       Mode: Warp\r\n(consumer overrides)    WARP tunnel protocol: WireGuard\r\n(not set)       MASQUE Protocol Settings:\r\n";
        assert_eq!(parse_protocol(out).as_deref(), Some("WireGuard"));
        assert_eq!(parse_protocol("(default)\tWARP tunnel protocol: MASQUE\n").as_deref(), Some("MASQUE"));
        assert_eq!(parse_protocol("Mode: Warp\n"), None);
    }

    #[test]
    fn curl_errors_read_well() {
        assert_eq!(curl_error("curl: (28) Connection timed out after 20001 milliseconds\n").as_deref(),
            Some("Connection timed out after 20001 milliseconds"));
        assert_eq!(curl_error("curl: (22) The requested URL returned error: 403").as_deref(),
            Some("The requested URL returned error: 403"));
        assert_eq!(curl_error("\n").as_deref(), None);
    }

    #[test]
    fn a_block_page_is_not_the_installer() {
        let dir = std::env::temp_dir().join(format!("splitwire-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("Cloudflare_WARP.msi");
        std::fs::write(&page, "<html>This site is blocked</html>").unwrap();
        assert!(check_installer(&page).is_err());
        assert!(check_installer(&dir.join("missing.msi")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
