//! Splitwire for Windows, minus the UI.
//!
//! Same design as the macOS app (see `../../Sources/Controller.swift`): ByeDPI's ciadpi runs
//! as a SOCKS proxy on 127.0.0.1, Windows is pointed at it with a PAC served on 127.0.0.1
//! that fails open, the user's previous proxy settings are saved *before* any change and
//! restored on off, quit, ciadpi death, session end and the next launch after a crash.
//!
//! Module owners (parallel build): `log`, `settings`, `proxy`, `autostart`, `engine` are the
//! Win32 system layer; `pac`, `probe`, `warp`, `controller` are the logic layer. Public
//! signatures in these files are the contract between them and the Tauri shell in `../app`:
//! change a signature only if unavoidable, and say so.
//!
//! Everything compiles on macOS too (stubs where Win32 is needed) so the UI can be run there
//! in demo mode and the logic can be unit-tested.

pub mod autostart;
pub mod controller;
pub mod endpoints;
pub mod engine;
pub mod link;
pub mod log;
pub mod pac;
pub mod probe;
pub mod proxy;
pub mod settings;
pub mod update;
pub mod warp;

/// Opens a file (or an http(s) URL) with its default app.
pub fn open_path(path: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer.exe opens a file with its default app, a URL in the default browser; no
        // console window.
        let _ = std::process::Command::new("explorer.exe").arg(path).creation_flags(0x0800_0000).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(child) = std::process::Command::new("xdg-open").arg(path).spawn() {
            reap(child);
        }
    }
}

/// Waits for a started program on a thread of its own, so it leaves no zombie behind (a tray
/// app runs for days).
#[cfg(all(unix, not(target_os = "macos")))]
pub fn reap(mut child: std::process::Child) {
    let _ = std::thread::Builder::new().name("reap".into()).spawn(move || {
        let _ = child.wait();
    });
}

/// Runs `program` with no console window (CREATE_NO_WINDOW on Windows) and returns
/// (exit code, stdout+stderr). Exit code -1 if it could not be started, or was ended after two
/// minutes without finishing.
pub fn run_hidden(program: &str, args: &[&str]) -> (i32, String) {
    run_limited(program, args, std::time::Duration::from_secs(120))
}

/// `run_hidden`, ended after `limit`: a program whose service hangs (warp-cli waits on WARP's)
/// must not hold up whoever asked, or nothing would be read again until Splitwire restarts.
pub fn run_limited(program: &str, args: &[&str], limit: std::time::Duration) -> (i32, String) {
    use std::io::Read;
    use std::process::Stdio;
    let mut cmd = std::process::Command::new(program);
    // No stdin: a tool that asks a question (warp-cli wants its terms accepted) gets EOF and
    // fails at once, instead of waiting on, or reading, the terminal Splitwire was started from.
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Linux: a session of its own, with no controlling terminal, so nothing it runs can open
    // /dev/tty and ask there either.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid(2) is async-signal-safe; nothing else runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (-1, e.to_string()),
    };
    // Each pipe is read on a thread of its own to its end, which is when the program exits: no
    // polling, so a quick command is answered as soon as it is done.
    let (tx, rx) = std::sync::mpsc::channel();
    let mut readers = 0;
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ];
    for (i, pipe) in pipes.into_iter().enumerate() {
        let Some(mut pipe) = pipe else { continue };
        let tx = tx.clone();
        let read = move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            let _ = tx.send((i, bytes));
        };
        if std::thread::Builder::new().name("splitwire-read".into()).spawn(read).is_ok() {
            readers += 1;
        }
    }
    drop(tx);
    let deadline = std::time::Instant::now() + limit;
    let mut out = [Vec::new(), Vec::new()];
    for _ in 0..readers {
        match rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            Ok((i, bytes)) => out[i] = bytes,
            Err(_) => {
                // On Linux its whole session (see above): what it started may hold the pipes.
                #[cfg(target_os = "linux")]
                if let Ok(pid) = i32::try_from(child.id()) {
                    // SAFETY: only signals the process group this child leads.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
                let _ = child.kill();
                let _ = child.wait();
                return (-1, format!("no answer within {} s", limit.as_secs()));
            }
        }
    }
    // Both pipes are closed, so it has exited or is just about to (or it closed them itself and
    // goes on: the limit holds for that too).
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(1)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break -1;
            }
        }
    };
    let mut s = String::from_utf8_lossy(&out[0]).into_owned();
    s.push_str(&String::from_utf8_lossy(&out[1]));
    (code, s)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn runs_and_reads_both_pipes() {
        assert_eq!(run_hidden("/bin/sh", &["-c", "echo out; echo err >&2; exit 3"]), (3, "out\nerr\n".to_string()));
        assert_eq!(run_hidden("/nonexistent/program", &[]).0, -1);
        // More than a pipe holds, on both at once.
        let (code, out) = run_hidden("/bin/sh", &["-c", "head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2"]);
        assert_eq!((code, out.len()), (0, 600_000));
    }

    #[test]
    fn a_hung_program_is_ended() {
        let t = Instant::now();
        let (code, out) = run_limited("/bin/sh", &["-c", "exec sleep 30"], Duration::from_millis(200));
        assert_eq!(code, -1);
        assert!(out.contains("no answer"), "{out}");
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
