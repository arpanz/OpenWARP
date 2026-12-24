//! Turning WARP on, searching and healing, from the UI's commands to its state, against a
//! stand-in for Cloudflare's warp-cli (fake-warp-cli.sh) on a "network" that lets only some
//! addresses through. No real WARP, no network. Linux only: elsewhere warp-cli's path is fixed.
#![cfg(target_os = "linux")]

use splitwire_core::controller::{Command, Controller, Problem, State, Step};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The fake WARP's folder (see fake-warp-cli.sh).
struct Fake(PathBuf);

impl Fake {
    fn set(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }
    fn get(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap_or_default()
    }
    fn unset(&self, file: &str) {
        let _ = std::fs::remove_file(self.0.join(file));
    }
    /// Saved by an earlier search: `endpoint`, over WireGuard.
    fn saved(&self, endpoint: &str) {
        self.set("endpoint", endpoint);
        self.set("protocol", "WireGuard");
    }
    fn calls(&self) -> Vec<String> {
        self.get("calls").lines().filter_map(|l| l.split_once(' ')).map(|(_, c)| c.to_string()).collect()
    }
}

/// Runs `body` in a process of its own (this test again), with its own folders: the fakes are
/// found through the environment, and the tests run side by side.
fn alone(test: &str, body: impl FnOnce(&Fake, &Path)) {
    if std::env::var("WARP_FLOW").as_deref() == Ok(test) {
        let dir = |var: &str| PathBuf::from(std::env::var_os(var).unwrap());
        body(&Fake(dir("FAKE_WARP")), &dir("SPLITWIRE_TEST_HOME"));
        return;
    }
    let dir = std::env::temp_dir().join(format!("splitwire-flow-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (warp, home) = (dir.join("warp"), dir.join("home"));
    std::fs::create_dir_all(&warp).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture"])
        .env("WARP_FLOW", test)
        .env("FAKE_WARP", &warp)
        .env("SPLITWIRE_TEST_HOME", &home)
        .env("SPLITWIRE_TEST_WARP_CLI", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-warp-cli.sh"))
        .env("SPLITWIRE_TEST_RTT_MS", "40")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}\nwarp-cli runs:\n{}", std::fs::read_to_string(warp.join("calls")).unwrap_or_default());
    let _ = std::fs::remove_dir_all(&dir);
}

fn start() -> Controller {
    let c = Controller::start(PathBuf::from("/nonexistent/ciadpi"), Box::new(|_| {}));
    wait(&c, 5.0, "the first read", |s| s.warp.loaded && s.warp.full_tunnel);
    c
}

/// Waits until `done` holds; how long it took.
fn wait(c: &Controller, seconds: f32, what: &str, done: impl Fn(&State) -> bool) -> Duration {
    let started = Instant::now();
    loop {
        let s = c.state();
        if done(&s) {
            return started.elapsed();
        }
        assert!(started.elapsed().as_secs_f32() < seconds, "no {what} within {seconds} s: {:?}", s.warp);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn is(s: &State, status: &str) -> bool {
    s.warp.activity.is_none() && s.warp.status.as_deref() == Some(status)
}

fn trying(s: &State) -> bool {
    matches!(s.warp.activity.map(|a| a.step), Some(Step::Trying { i, .. }) if i > 0)
}

/// The address that worked last time still works: on within a moment of WARP being ready (the
/// fake one takes 0.3 s).
#[test]
fn connects_at_once_with_a_saved_address() {
    alone("connects_at_once_with_a_saved_address", |warp, _| {
        warp.set("open", "188.114.97.1:854\n");
        warp.saved("188.114.97.1:854");
        let c = start();
        c.send(Command::WarpConnect);
        let took = wait(&c, 3.0, "connect", |s| is(s, "Connected"));
        assert!(took < Duration::from_millis(1500), "{took:?}");
        assert!(!warp.calls().iter().any(|a| a == "disconnect"), "{:?}", warp.calls());
        c.send(Command::WarpDisconnect);
        let took = wait(&c, 3.0, "disconnect", |s| is(s, "Disconnected"));
        assert!(took < Duration::from_millis(1000), "{took:?}");
        c.shutdown();
    });
}

/// The saved address no longer works, an address that worked before does: it is tried first,
/// and becomes the first one for next time.
#[test]
fn a_dead_address_is_left_quickly_for_one_that_worked() {
    alone("a_dead_address_is_left_quickly_for_one_that_worked", |warp, home| {
        warp.set("open", "188.114.99.1:4500\n");
        warp.saved("188.114.97.1:854");
        let data = home.join("Splitwire");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("warp_endpoints.txt"), "188.114.97.1:854\n188.114.99.1:4500\n").unwrap();
        let c = start();
        c.send(Command::WarpConnect);
        let took = wait(&c, 15.0, "connect", |s| is(s, "Connected"));
        assert!(took < Duration::from_secs(9), "{took:?}");
        assert_eq!(warp.get("endpoint"), "188.114.99.1:4500");
        assert!(std::fs::read_to_string(data.join("warp_endpoints.txt")).unwrap().starts_with("188.114.99.1:4500\n"));
        c.shutdown();
    });
}

/// An address that answers but takes long to connect isn't given up on (WARP says it answered).
#[test]
fn an_address_that_answered_gets_its_time() {
    alone("an_address_that_answered_gets_its_time", |warp, _| {
        warp.set("open", "188.114.97.1:854\n");
        warp.set("answer", "2600");
        warp.set("connect", "9000");
        warp.saved("188.114.97.1:854");
        let c = start();
        c.send(Command::WarpConnect);
        let took = wait(&c, 15.0, "connect", |s| is(s, "Connected"));
        assert!(took >= Duration::from_secs(8), "{took:?}");
        assert!(!warp.calls().iter().any(|a| a == "disconnect"), "{:?}", warp.calls());
        c.shutdown();
    });
}

/// Stop in the middle of a search: WARP is off at once, and back on the address it had.
#[test]
fn stop_ends_a_search() {
    alone("stop_ends_a_search", |warp, _| {
        warp.set("open", "");
        warp.saved("188.114.98.1:500");
        let c = start();
        c.send(Command::WarpFind);
        wait(&c, 5.0, "search", trying);
        std::thread::sleep(Duration::from_millis(500));
        c.send(Command::WarpStop);
        let took = wait(&c, 5.0, "stop", |s| is(s, "Disconnected"));
        assert!(took < Duration::from_millis(1500), "{took:?}");
        assert_eq!(warp.get("endpoint"), "188.114.98.1:500");
        assert_eq!(c.state().warp.problem, None);
        c.shutdown();
    });
}

/// warp-cli hangs (WARP's service does): the panel says WARP isn't responding instead of
/// waiting for ever, and notices when it is back.
#[test]
fn a_hung_warp_does_not_hang_splitwire() {
    alone("a_hung_warp_does_not_hang_splitwire", |warp, _| {
        warp.set("open", "own\n");
        let c = start();
        warp.set("hang", "");
        c.send(Command::PanelVisible(true));
        wait(&c, 20.0, "\"not responding\"", |s| s.warp.status.is_none());
        warp.unset("hang");
        wait(&c, 20.0, "recovery", |s| is(s, "Disconnected"));
        c.shutdown();
    });
}

/// WARP is on, then the network starts to block its address (the laptop moved, say): Splitwire
/// finds one that works by itself, with the panel closed.
#[test]
fn a_stuck_warp_heals() {
    if !splitwire_core::warp::ipv4_route() {
        return; // no network at all here: then it (rightly) waits
    }
    alone("a_stuck_warp_heals", |warp, _| {
        warp.set("open", "188.114.97.1:854\n");
        warp.saved("188.114.97.1:854");
        let c = start();
        c.send(Command::WarpConnect);
        wait(&c, 3.0, "connect", |s| is(s, "Connected"));
        warp.set("open", "188.114.98.1:500\n");
        wait(&c, 15.0, "\"Connecting\"", |s| is(s, "Connecting"));
        let took = wait(&c, 45.0, "healing", |s| is(s, "Connected"));
        assert!(took >= Duration::from_secs(20), "not at once: WARP may manage by itself ({took:?})");
        assert_eq!(warp.get("endpoint"), "188.114.98.1:500");
        assert_eq!(c.state().warp.problem, None);
        c.shutdown();
    });
}

/// WARP refuses to connect: said at once, with no search.
#[test]
fn a_refusal_is_shown_at_once() {
    alone("a_refusal_is_shown_at_once", |warp, _| {
        warp.saved("188.114.97.1:854");
        let c = start();
        warp.set("refuse", "Registration missing");
        c.send(Command::WarpConnect);
        let took = wait(&c, 5.0, "problem", |s| s.warp.activity.is_none() && s.warp.problem.is_some());
        assert!(took < Duration::from_millis(1500), "{took:?}");
        assert!(matches!(c.state().warp.problem, Some(Problem::NotSetUp { .. })), "{:?}", c.state().warp.problem);
        c.shutdown();
    });
}
