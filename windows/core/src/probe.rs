//! Health checks with curl.exe (built into Windows 10 1803+, hidden window; curl on Linux), same
//! exit-code mapping as macOS (`probe` in `../../Sources/Support.swift`).

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict { Pass, Blocked, Unreachable }

impl Verdict {
    /// "pass", "blocked", "unreachable" (as in the log).
    pub(crate) fn word(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Blocked => "blocked",
            Verdict::Unreachable => "unreachable",
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SiteResult { pub host: String, pub verdict: Verdict, pub detail: String }

/// "https://store.steampowered.com/app/1" -> "store.steampowered.com"; None if not a host name.
pub fn normalize_host(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(i) = s.find("://") {
        s = &s[i + 3..];
    }
    // Like Swift's split: empty pieces are skipped.
    s = s.split(['/', '?', '#']).find(|p| !p.is_empty()).unwrap_or("");
    s = s.split('@').rfind(|p| !p.is_empty()).unwrap_or("");
    s = s.split(':').find(|p| !p.is_empty()).unwrap_or("");
    let lower = s.to_lowercase();
    let host = lower.trim_matches('.');
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-';
    if host.contains('.') && host.chars().all(allowed) {
        Some(host.to_string())
    } else {
        None
    }
}

/// Parses a list typed by the user (newlines, commas, spaces), normalised, de-duplicated, in order.
pub fn parse_hosts(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Whitespace covers "\r\n" and tabs as well as spaces and newlines.
    for piece in text.split(|c: char| c == ',' || c.is_whitespace()) {
        if let Some(h) = normalize_host(piece) {
            if !out.contains(&h) {
                out.push(h);
            }
        }
    }
    out
}

/// Maps curl's exit code (and its `%{http_code}` output) to a verdict: any HTTP answer =
/// pass (also when the rest of it then took too long, on a slow link); reset/timeout after the
/// TLS hello = blocked; DNS or TCP failure = unreachable (an IP block or no network, which
/// splitting can't fix).
fn classify(host: &str, code: i32, out: &str) -> SiteResult {
    let answered = out.trim().parse::<u32>().is_ok_and(|http| http >= 100);
    let (verdict, detail) = match code {
        0 => (Verdict::Pass, format!("HTTP {}", out.trim())),
        28 if answered => (Verdict::Pass, format!("HTTP {} (slow)", out.trim())),
        35 | 56 => (Verdict::Blocked, "connection reset after the TLS hello".to_string()),
        28 => (Verdict::Blocked, "no answer (timed out)".to_string()),
        52 => (Verdict::Blocked, "empty reply".to_string()),
        6 => (Verdict::Unreachable, "DNS lookup failed".to_string()),
        7 => (Verdict::Unreachable, "could not connect".to_string()),
        97 => (Verdict::Unreachable, "proxy could not connect (IP block or no network)".to_string()),
        60 => (Verdict::Pass, "server reached (certificate problem)".to_string()),
        n => (Verdict::Blocked, format!("curl error {n}")),
    };
    SiteResult { host: host.to_string(), verdict, detail }
}

/// Opens https://host/ through 127.0.0.1:socks (curl --socks5-hostname) or directly. Only its
/// headers are asked for (HEAD): that is all the verdict needs, and on a slow link the whole
/// front page of six sites at once is a lot. A server that drops HEAD requests gets a GET.
pub fn probe(host: &str, socks: Option<u16>) -> SiteResult {
    let (code, out) = open_site(host, socks, true);
    let (code, out) = if code == 52 { open_site(host, socks, false) } else { (code, out) };
    classify(host, code, &out)
}

/// curl's (exit code, HTTP status) for https://host/.
fn open_site(host: &str, socks: Option<u16>, head: bool) -> (i32, String) {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut args: Vec<String> = ["-s", "-o", null, "-w", "%{http_code}", "--connect-timeout", "5", "--max-time", "10"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if cfg!(windows) {
        // Schannel's revocation check fails behind DPI filters (and with no network to the
        // CRL servers), which would read as a block.
        args.push("--ssl-no-revoke".into());
    }
    if head {
        args.push("--head".into());
    }
    if let Some(p) = socks {
        args.push("--socks5-hostname".into());
        args.push(format!("127.0.0.1:{p}"));
    }
    args.push(format!("https://{host}/"));
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    crate::run_hidden(curl(), &refs)
}

/// All hosts in parallel (threads), input order kept.
pub fn probe_all(hosts: &[String], socks: Option<u16>) -> Vec<SiteResult> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = hosts.iter().map(|h| (h, scope.spawn(move || probe(h, socks)))).collect();
        handles
            .into_iter()
            .map(|(h, t)| {
                t.join().unwrap_or_else(|_| SiteResult {
                    host: h.clone(),
                    verdict: Verdict::Blocked,
                    detail: "the check failed".to_string(),
                })
            })
            .collect()
    })
}

/// GET a URL (3 s timeout) and return the body, "" on failure. Used to check the PAC is served.
pub fn fetch(url: &str) -> String {
    // --noproxy: an http_proxy environment variable must not intercept a 127.0.0.1 fetch.
    let (code, out) = crate::run_hidden(curl(), &["-s", "--max-time", "3", "--noproxy", "*", url]);
    if code == 0 { out } else { String::new() }
}

/// Path of curl: "curl.exe" from System32 on Windows, /usr/bin/curl elsewhere (on Linux the
/// first of /usr/bin/curl, /bin/curl, /usr/local/bin/curl that exists).
pub fn curl() -> &'static str {
    if cfg!(windows) {
        "curl.exe"
    } else if cfg!(target_os = "linux") {
        static CURL: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
        CURL.get_or_init(|| {
            ["/usr/bin/curl", "/bin/curl", "/usr/local/bin/curl"]
                .into_iter()
                .find(|p| std::path::Path::new(p).is_file())
                .unwrap_or("/usr/bin/curl")
        })
    } else {
        "/usr/bin/curl"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_hosts() {
        let n = |s: &str| normalize_host(s);
        assert_eq!(n("https://store.steampowered.com/app/1").as_deref(), Some("store.steampowered.com"));
        assert_eq!(n("  Discord.COM  ").as_deref(), Some("discord.com"));
        assert_eq!(n("http://user:pw@example.com:8080/x?y#z").as_deref(), Some("example.com"));
        assert_eq!(n("example.com.").as_deref(), Some("example.com"));
        assert_eq!(n(".example.com").as_deref(), Some("example.com"));
        assert_eq!(n("/www.reddit.com/r").as_deref(), Some("www.reddit.com"));
        assert_eq!(n("example.com?q=1").as_deref(), Some("example.com"));
        assert_eq!(n("1.2.3.4").as_deref(), Some("1.2.3.4"));
        assert_eq!(n("localhost"), None);
        assert_eq!(n(""), None);
        assert_eq!(n("bad\"host.com"), None);
        assert_eq!(n("ex ample.com"), None);
        assert_eq!(n("пример.рф"), None);
        assert_eq!(n("under_score.com"), None);
    }

    #[test]
    fn parses_lists() {
        let text = "discord.com, https://www.reddit.com/r/x\r\nDISCORD.com\tgog.com\n\n  ,bogus, epicgames.com ";
        assert_eq!(parse_hosts(text), vec!["discord.com", "www.reddit.com", "gog.com", "epicgames.com"]);
        assert!(parse_hosts("").is_empty());
        assert!(parse_hosts(" , \r\n").is_empty());
    }

    #[test]
    fn exit_codes() {
        let v = |c: i32| classify("h.com", c, if c == 0 { "200" } else { "000" }).verdict;
        // Timed out before an answer, and in the middle of one.
        assert_eq!(classify("h.com", 28, "200"), SiteResult { host: "h.com".into(), verdict: Verdict::Pass, detail: "HTTP 200 (slow)".into() });
        assert_eq!(classify("h.com", 0, "301\n").detail, "HTTP 301");
        assert_eq!(v(0), Verdict::Pass);
        assert_eq!(v(60), Verdict::Pass);
        for c in [35, 56, 28, 52, 23, -1] {
            assert_eq!(v(c), Verdict::Blocked, "{c}");
        }
        for c in [6, 7, 97] {
            assert_eq!(v(c), Verdict::Unreachable, "{c}");
        }
        assert_eq!(classify("h.com", 23, "").detail, "curl error 23");
    }
}
