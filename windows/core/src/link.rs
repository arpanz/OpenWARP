//! How slow this network is, and which of WARP's addresses it lets through at all, from plain
//! TCP connects to them (port 443: they serve ordinary HTTPS too). Tells a connect how long an
//! address is worth waiting for: a working one answers within a few round trips, so on a
//! 50 ms link a silent address is given up on in 5 s, not 18; on a link with 1.3 s round trips
//! it still gets the time it needs.

use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::endpoints::IPS;

/// A connect that takes longer than this counts as no answer.
const CONNECT_LIMIT: Duration = Duration::from_millis(2500);

/// The least and the most an address that doesn't answer is given, and what it is given while
/// the round trip isn't known.
const QUICK_MIN: Duration = Duration::from_secs(5);
pub const QUICK_UNKNOWN: Duration = Duration::from_secs(10);
const QUICK_MAX: Duration = Duration::from_secs(18);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Link {
    /// The middle one of the answers' round trips; None if nothing answered.
    pub rtt: Option<Duration>,
    /// WARP addresses that didn't answer although others did.
    pub silent: Vec<&'static str>,
}

impl Link {
    fn from(answers: &[(&'static str, Option<Duration>)]) -> Link {
        let mut times: Vec<Duration> = answers.iter().filter_map(|a| a.1).collect();
        times.sort();
        if times.is_empty() {
            return Link::default();
        }
        let silent = answers.iter().filter(|a| a.1.is_none() && IPS.contains(&a.0)).map(|a| a.0).collect::<Vec<_>>();
        // All of WARP's silent and only the reference answering says nothing about which to try.
        let silent = if silent.len() == IPS.len() { Vec::new() } else { silent };
        Link { rtt: Some(times[times.len() / 2]), silent }
    }

    /// How long an address may stay silent before it is given up on: 4 s and ten round trips.
    pub fn quick(&self) -> Duration {
        self.rtt.map_or(QUICK_UNKNOWN, |rtt| (Duration::from_secs(4) + rtt * 10).clamp(QUICK_MIN, QUICK_MAX))
    }

    /// Fast enough that an address silent for all of `quick` won't answer later either.
    pub fn fast(&self) -> bool {
        self.rtt.is_some_and(|rtt| rtt <= Duration::from_millis(250))
    }
}

/// Connects to `targets` at once. Waits for the first answer, then a moment more for the rest:
/// a blocked address doesn't hold up the result.
fn measure(targets: &[(&'static str, SocketAddr)]) -> Link {
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    for &(name, addr) in targets {
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("splitwire-link".into()).spawn(move || {
            let t = Instant::now();
            let took = TcpStream::connect_timeout(&addr, CONNECT_LIMIT).ok().map(|_| t.elapsed());
            let _ = tx.send((name, took));
        });
    }
    drop(tx);
    let mut answers: Vec<(&'static str, Option<Duration>)> = targets.iter().map(|t| (t.0, None)).collect();
    let mut until = started + CONNECT_LIMIT + Duration::from_millis(200);
    while let Ok((name, took)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        let Some(took) = took else { continue };
        until = until.min(Instant::now() + took * 2 + Duration::from_millis(300));
        if let Some(a) = answers.iter_mut().find(|a| a.0 == name) {
            a.1 = Some(took);
        }
    }
    Link::from(&answers)
}

fn targets() -> Vec<(&'static str, SocketAddr)> {
    // 1.1.1.1 is only the reference for the round trip, where all of WARP's are blocked.
    IPS.into_iter().chain(["1.1.1.1"]).filter_map(|ip| Some((ip, SocketAddr::new(ip.parse().ok()?, 443)))).collect()
}

/// A measurement running next to something else.
#[derive(Clone, Default)]
pub struct Measuring(Arc<Mutex<Option<Link>>>);

impl Measuring {
    /// The result, or None while it runs.
    pub fn get(&self) -> Option<Link> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Measures this network in the background, with WARP off (or not on yet): with WARP on, the
/// connects would go through it.
pub fn start() -> Measuring {
    let m = Measuring::default();
    let to = m.clone();
    let _ = std::thread::Builder::new().name("splitwire-link".into()).spawn(move || {
        let link = now();
        *to.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(link);
    });
    m
}

/// Measures this network and waits for the result (one round trip, usually; 3 s at most).
pub fn now() -> Link {
    // The tests' network (tests/warp_flow.rs), only together with their own settings folder.
    #[cfg(target_os = "linux")]
    if crate::settings::test_dir().is_some() {
        if let Some(ms) = std::env::var("SPLITWIRE_TEST_RTT_MS").ok().and_then(|ms| ms.parse().ok()) {
            return Link { rtt: Some(Duration::from_millis(ms)), silent: Vec::new() };
        }
    }
    let link = measure(&targets());
    crate::log!("network: round trip {}{}; an address gets {:.0} s to answer",
        link.rtt.map_or("unknown (no answer)".to_string(), |r| format!("{} ms", r.as_millis())),
        if link.silent.is_empty() { String::new() } else { format!(", no answer from {}", link.silent.join(", ")) },
        link.quick().as_secs_f32());
    link
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn waits_follow_the_round_trip() {
        let link = |ms: u64| Link { rtt: Some(Duration::from_millis(ms)), silent: vec![] };
        assert_eq!(link(20).quick(), QUICK_MIN);
        assert_eq!(link(300).quick(), Duration::from_secs(7));
        assert_eq!(link(1300).quick(), Duration::from_secs(17), "the campus link Splitwire was built on");
        assert_eq!(link(2400).quick(), QUICK_MAX);
        assert_eq!(Link::default().quick(), QUICK_UNKNOWN);
        assert!(link(85).fast() && !link(1300).fast() && !Link::default().fast());
    }

    #[test]
    fn silent_addresses_are_the_ones_others_outdid() {
        let ms = |n: u64| Some(Duration::from_millis(n));
        let l = Link::from(&[(IPS[0], ms(80)), (IPS[1], None), (IPS[2], ms(90)), (IPS[3], ms(1080)), ("1.1.1.1", None)]);
        assert_eq!(l, Link { rtt: ms(90), silent: vec![IPS[1]] }, "one resent packet doesn't make the link slow");
        let l = Link::from(&[(IPS[0], None), (IPS[1], None), (IPS[2], None), (IPS[3], None), ("1.1.1.1", ms(30))]);
        assert_eq!(l, Link { rtt: ms(30), silent: vec![] });
        assert_eq!(Link::from(&[(IPS[0], None)]), Link::default());
    }

    #[test]
    fn measures_without_waiting_for_the_blocked_ones() {
        let open = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = open.local_addr().unwrap();
        // TEST-NET-1: nothing answers there.
        let hole: SocketAddr = "192.0.2.1:443".parse().unwrap();
        let t = Instant::now();
        let l = measure(&[(IPS[0], addr), (IPS[1], hole)]);
        assert!(l.rtt.is_some());
        assert_eq!(l.silent, [IPS[1]]);
        assert!(t.elapsed() < Duration::from_millis(1500), "{:?}", t.elapsed());
    }
}
