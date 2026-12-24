//! Which WARP addresses to try, and in what order: the ones that worked on this computer
//! before, the two known to work on the network Splitwire was built on, then others that change
//! both the address and the port at every step.
//!
//! The order is what makes a search short. A network that blocks WARP blocks it by address, by
//! port, or both; trying four addresses on one port and then the next port (as Splitwire did
//! before 0.6) spent 16 tries on 4 ports. Changing both each time, 16 tries cover 16 ports and
//! every address four times.

use std::path::{Path, PathBuf};

/// Worked on the network Splitwire was built on.
const KNOWN_GOOD: [&str; 2] = ["188.114.97.1:854", "188.114.98.1:500"];
/// One address in each /24 of 188.114.96.0/22, which carries ordinary Cloudflare traffic too.
pub const IPS: [&str; 4] = ["188.114.97.1", "188.114.98.1", "188.114.99.1", "188.114.96.1"];
/// UDP ports Cloudflare serves WireGuard on; the ones most often open first.
const PORTS: [u16; 18] = [854, 500, 2408, 1701, 4500, 880, 894, 908, 939, 987, 1018, 1074, 2371, 3138, 4177, 5279, 7103, 8742];

/// Addresses remembered at most, and how many of them a search starts with.
const REMEMBER: usize = 8;
const REMEMBERED_FIRST: usize = 4;

/// Every address Splitwire knows, best first: each step changes the port and the address.
pub fn candidates() -> Vec<String> {
    let mut list: Vec<String> = KNOWN_GOOD.map(String::from).to_vec();
    for round in 0..IPS.len() {
        for (p, port) in PORTS.iter().enumerate() {
            let ep = format!("{}:{port}", IPS[(p + round) % IPS.len()]);
            if !list.contains(&ep) {
                list.push(ep);
            }
        }
    }
    list
}

/// "188.114.97.1" of "188.114.97.1:854".
fn ip_of(endpoint: &str) -> &str {
    endpoint.rsplit_once(':').map_or(endpoint, |(ip, _)| ip)
}

/// The addresses one search tries, `max` at most: `remembered` ones first, then `candidates`.
/// `silent` are addresses that didn't answer plain TCP where others did, so this network
/// probably blocks them whatever the port: they go last (not out: a guess). `just_failed`, the
/// address WARP was on when the search started, is left out.
pub fn search_order(remembered: &[String], silent: &[&str], just_failed: Option<&str>, max: usize) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    let known = remembered.iter().take(REMEMBERED_FIRST).cloned().chain(candidates());
    for ep in known {
        if Some(ep.as_str()) != just_failed && !list.contains(&ep) {
            list.push(ep);
        }
    }
    list.sort_by_key(|ep| silent.contains(&ip_of(ep))); // stable: the order stays otherwise
    list.truncate(max);
    list
}

/// `warp_endpoints.txt`: the addresses WARP connected through, the last one first.
fn file() -> PathBuf {
    crate::settings::data_dir().join("warp_endpoints.txt")
}

/// An "IPv4:port", so nothing else in the file reaches warp-cli's command line.
fn is_endpoint(s: &str) -> bool {
    s.parse::<std::net::SocketAddrV4>().is_ok()
}

fn read(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| is_endpoint(l)).take(REMEMBER).map(str::to_string).collect()
}

/// The addresses that worked on this computer, the last one first.
pub fn remembered() -> Vec<String> {
    read(&file())
}

/// WARP connected through `endpoint`: the first one to try next time.
pub fn remember(endpoint: &str) {
    remember_in(&file(), endpoint);
}

fn remember_in(path: &Path, endpoint: &str) {
    if !is_endpoint(endpoint) {
        return;
    }
    let mut list = read(path);
    if list.first().map(String::as_str) == Some(endpoint) {
        return;
    }
    list.retain(|e| e != endpoint);
    list.insert(0, endpoint.to_string());
    list.truncate(REMEMBER);
    if let Err(e) = std::fs::write(path, list.join("\n") + "\n") {
        crate::log!("could not save the WARP addresses in {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn candidates_change_address_and_port_each_time() {
        let c = candidates();
        assert_eq!(&c[..5], ["188.114.97.1:854", "188.114.98.1:500", "188.114.99.1:2408", "188.114.96.1:1701", "188.114.97.1:4500"]);
        assert_eq!(c.len(), IPS.len() * PORTS.len(), "every address on every port, once");
        assert_eq!(c.iter().collect::<HashSet<_>>().len(), c.len());
        let first = &c[..16];
        assert_eq!(first.iter().map(|e| e.rsplit_once(':').unwrap().1).collect::<HashSet<_>>().len(), 16, "16 tries, 16 ports");
        for ip in IPS {
            assert_eq!(first.iter().filter(|e| ip_of(e) == ip).count(), 4, "{ip}");
        }
    }

    #[test]
    fn what_worked_before_comes_first() {
        let seen = ["188.114.99.1:4500".to_string(), "188.114.98.1:500".to_string()];
        let o = search_order(&seen, &[], None, 16);
        assert_eq!(&o[..4], ["188.114.99.1:4500", "188.114.98.1:500", "188.114.97.1:854", "188.114.99.1:2408"]);
        assert_eq!(o.len(), 16);
        assert_eq!(o.iter().collect::<HashSet<_>>().len(), 16);
        // The one that just failed isn't tried again.
        assert_eq!(search_order(&seen, &[], Some("188.114.99.1:4500"), 16)[0], "188.114.98.1:500");
        // Addresses that don't answer TCP go last, and still get their turn.
        let o = search_order(&[], &["188.114.97.1", "188.114.98.1"], None, 72);
        assert_eq!(&o[..2], ["188.114.99.1:2408", "188.114.96.1:1701"]);
        assert_eq!(o.len(), 72);
        assert_eq!(ip_of(&o[36]), "188.114.97.1");
    }

    #[test]
    fn remembers_the_last_ones() {
        let dir = std::env::temp_dir().join(format!("splitwire-endpoints-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("warp_endpoints.txt");
        assert!(read(&f).is_empty());
        remember_in(&f, "188.114.97.1:854");
        remember_in(&f, "188.114.98.1:500");
        remember_in(&f, "188.114.97.1:854");
        assert_eq!(read(&f), ["188.114.97.1:854", "188.114.98.1:500"]);
        for port in 1..20 {
            remember_in(&f, &format!("188.114.96.1:{port}"));
        }
        assert_eq!(read(&f).len(), REMEMBER);
        assert_eq!(read(&f)[0], "188.114.96.1:19");
        // Nothing that isn't an address gets in, from us or from the file.
        remember_in(&f, "--help");
        std::fs::write(&f, "junk\n--accept-tos\n188.114.97.1:854\n1.2.3.4:99999\n").unwrap();
        assert_eq!(read(&f), ["188.114.97.1:854"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
