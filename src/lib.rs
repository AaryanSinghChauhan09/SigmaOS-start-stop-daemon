// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! start-stop-daemon — pidfile-based daemon lifecycle.

use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug)]
pub enum SsdError {
    Io(io::Error),
    Usage(String),
    NotRunning(String),
    AlreadyRunning(String),
}

impl std::fmt::Display for SsdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SsdError::Io(e) => write!(f, "{e}"),
            SsdError::Usage(m) => write!(f, "{m}"),
            SsdError::NotRunning(m) => write!(f, "{m}: not running"),
            SsdError::AlreadyRunning(m) => write!(f, "{m}: already running"),
        }
    }
}
impl std::error::Error for SsdError {}
impl From<io::Error> for SsdError {
    fn from(e: io::Error) -> Self {
        SsdError::Io(e)
    }
}

/// Read a pidfile; returns None if missing/empty/unparseable.
pub fn read_pidfile(path: &Path) -> Option<u32> {
    fs::read_to_string(path)
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Is `pid` alive? Checks /proc/<pid> and excludes zombies.
pub fn pid_alive(pid: u32) -> bool {
    let stat = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(s) => s,
        Err(_) => return false,
    };
    // state is the field after the last ')' — 'Z' means zombie
    stat.rsplit(')')
        .next()
        .map(|s| !s.trim_start().starts_with('Z'))
        .unwrap_or(false)
}

/// Resolve the pid for a name: pidfile if given, else pgrep-style scan
/// of /proc/*/comm.
pub fn find_pid(pidfile: Option<&Path>, name: Option<&str>) -> Option<u32> {
    if let Some(pf) = pidfile {
        if let Some(pid) = read_pidfile(pf) {
            if pid_alive(pid) {
                return Some(pid);
            }
        }
        return None;
    }
    let name = name?;
    let proc = Path::new("/proc");
    let Ok(rd) = fs::read_dir(proc) else {
        return None;
    };
    for e in rd.flatten() {
        let fname = e.file_name();
        let Some(pid) = fname.to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if let Ok(comm) = fs::read_to_string(e.path().join("comm")) {
            if comm.trim() == name {
                return Some(pid);
            }
        }
    }
    None
}

/// Start `argv` detached, writing pidfile. Returns child pid.
pub fn start(argv: &[String], pidfile: Option<&Path>) -> Result<u32, SsdError> {
    if argv.is_empty() {
        return Err(SsdError::Usage("start needs --exec or command".into()));
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0); // own process group like setsid-ish
    }
    let child = cmd.spawn()?;
    let pid = child.id();
    if let Some(pf) = pidfile {
        if let Some(parent) = pf.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(pf, format!("{pid}\n"))?;
    }
    Ok(pid)
}

/// Stop a pid: TERM, wait up to `timeout_ms`, then KILL.
pub fn stop(pid: u32, timeout_ms: u64) -> Result<(), SsdError> {
    if !pid_alive(pid) {
        return Err(SsdError::NotRunning(format!("pid {pid}")));
    }
    signal(pid, "TERM")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    while std::time::Instant::now() < deadline {
        if !pid_alive(pid) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if pid_alive(pid) {
        signal(pid, "KILL")?;
        // brief reap wait
        for _ in 0..20 {
            if !pid_alive(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    if pid_alive(pid) {
        return Err(SsdError::Io(io::Error::other(format!(
            "pid {pid} survived SIGKILL"
        ))));
    }
    Ok(())
}

/// Send a signal via the `kill` utility (no unsafe, no libc dep).
fn signal(pid: u32, sig: &str) -> Result<(), SsdError> {
    let st = Command::new("kill")
        .arg(format!("-{sig}"))
        .arg(pid.to_string())
        .status()?;
    if st.success() {
        Ok(())
    } else {
        Err(SsdError::Io(io::Error::other(format!(
            "kill -{sig} {pid} failed"
        ))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pidfile_roundtrip_aaa() {
        let d = std::env::temp_dir().join(format!("sssd{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let pf = d.join("test.pid");
        fs::write(&pf, "12345\n").unwrap();
        assert_eq!(read_pidfile(&pf), Some(12345));
        assert_eq!(find_pid(Some(&pf), None), None); // 12345 not alive
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn self_pid_alive_aaa() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(u32::MAX - 1));
    }

    #[test]
    fn start_and_stop_aaa() {
        let d = std::env::temp_dir().join(format!("sssd2{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let pf = d.join("daemon.pid");
        // spawn a real sleeper
        let pid = start(&["sleep".into(), "30".into()], Some(&pf)).unwrap();
        assert!(pid_alive(pid));
        assert_eq!(read_pidfile(&pf), Some(pid));
        assert_eq!(find_pid(Some(&pf), None), Some(pid));
        stop(pid, 2000).unwrap();
        assert!(!pid_alive(pid));
        let _ = fs::remove_dir_all(&d);
    }
}
