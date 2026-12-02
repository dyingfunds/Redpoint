//! Checking GitHub for a newer release. Only checking: an update also replaces the root helper, so it is installed
//! with ./install.sh, never by the window. One small file is downloaded and nothing about you is sent.
//! Adapted from Quill's updater.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Off,
    NotYet,
    Checking,
    UpToDate,
    Available(String),
    Failed(String),
}

/// Where updates come from, as `owner/name`. Decided when Redpoint is built.
pub fn repository() -> Option<String> {
    slug(option_env!("REDPOINT_REPO").unwrap_or(env!("CARGO_PKG_REPOSITORY")))
}

fn slug(text: &str) -> Option<String> {
    let mut t = text.trim();
    for prefix in ["https://", "http://", "ssh://", "git@", "www."] {
        t = t.strip_prefix(prefix).unwrap_or(t);
    }
    let linked = t.strip_prefix("github.com").and_then(|r| r.strip_prefix(['/', ':']));
    let t = linked.unwrap_or(t);
    let mut parts = t.split(['/', '?', '#']);
    let (owner, name) = (parts.next()?, parts.next()?);
    if linked.is_none() && parts.next().is_some() {
        return None;
    }
    let name = name.strip_suffix(".git").unwrap_or(name);
    let ok = |s: &str, extra: &str| {
        !s.is_empty()
            && s.len() <= 100
            && !s.starts_with(['.', '-'])
            && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    (ok(owner, "-") && ok(name, "-_.")).then(|| format!("{owner}/{name}"))
}

fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut n = text.split('.').map(|p| {
        let plain = !p.is_empty() && p.len() <= 6 && p.chars().all(|c| c.is_ascii_digit());
        plain.then(|| p.parse().ok()).flatten()
    });
    let v = (n.next()??, n.next()??, n.next()??);
    n.next().is_none().then_some(v)
}

/// Asks GitHub for the newest version number. Blocks, so it runs on its own thread.
pub fn check(repo: &str) -> Status {
    let url = format!("https://github.com/{repo}/releases/latest/download/VERSION");
    let out = Command::new("curl")
        .args(["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--tlsv1.2"])
        .args(["--connect-timeout", "15", "--max-time", "30", "--max-filesize", "4096", "-A", "redpoint", "--", &url])
        .stdin(std::process::Stdio::null())
        .output();
    let text = match out {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Status::Failed("Checking needs curl.".into()),
        Err(e) => return Status::Failed(format!("curl could not be started: {e}")),
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Ok(o) => {
            return Status::Failed(match o.status.code() {
                Some(6 | 7) => "GitHub could not be reached.".into(),
                Some(22) => format!("No release was found at github.com/{repo}."),
                Some(28) => "GitHub took too long to answer.".into(),
                _ => "The check did not work.".into(),
            })
        }
    };
    compare(&text)
}

fn compare(text: &str) -> Status {
    match (version(text), version(CURRENT)) {
        (Some(new), Some(now)) if new > now => Status::Available(text.to_string()),
        (Some(_), Some(_)) => Status::UpToDate,
        _ => Status::Failed("The release's version number could not be read.".into()),
    }
}

fn stamp() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    base.join("redpoint/update-checked")
}

/// A day has passed since the last check.
pub fn due() -> bool {
    std::fs::metadata(stamp())
        .and_then(|m| m.modified())
        .map_or(true, |t| SystemTime::now().duration_since(t).unwrap_or(EVERY) >= EVERY)
}

pub fn mark_checked() {
    let path = stamp();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, CURRENT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories() {
        for good in
            ["dyingfunds/Redpoint", "https://github.com/dyingfunds/Redpoint", "git@github.com:dyingfunds/Redpoint.git"]
        {
            assert_eq!(slug(good).as_deref(), Some("dyingfunds/Redpoint"), "{good}");
        }
        for bad in ["", "Redpoint", "../x", "a/b;rm", "https://evil.com/a/b", "github.com.evil.com/a/b"] {
            assert_eq!(slug(bad), None, "{bad}");
        }
        assert!(repository().is_some());
    }

    #[test]
    fn versions() {
        assert!(version("0.10.0") > version("0.9.9"));
        for bad in ["", "1.2", "v1.2.3", "1.2.3-beta", "1.2.3.4", "../../x"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert_eq!(compare("999.0.0"), Status::Available("999.0.0".into()));
        assert_eq!(compare(CURRENT), Status::UpToDate);
        assert_eq!(compare("0.0.1"), Status::UpToDate, "an older release is not offered");
        assert!(matches!(compare("<html>"), Status::Failed(_)));
    }
}
