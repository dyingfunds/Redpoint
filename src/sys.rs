//! Every file Redpoint reads goes through `Root`, so tests can point it at a fake machine.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Root {
    base: PathBuf,
}

impl Root {
    pub fn new(base: impl Into<PathBuf>) -> Root {
        Root { base: base.into() }
    }

    /// The real machine.
    pub fn system() -> Root {
        Root::new("/")
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.base.join(rel.trim_start_matches('/'))
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).exists()
    }

    /// The file's text, trimmed. `None` if it is missing or cannot be read. Some sysfs files exist
    /// but fail on read (a sensor that is not fitted gives ENXIO), so that is not an error either.
    pub fn read(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.path(rel)).ok().map(|s| s.trim().to_string())
    }

    pub fn int(&self, rel: &str) -> Option<i64> {
        self.read(rel)?.parse().ok()
    }

    /// Names in a folder, sorted so numbered entries come in order (`temp2` before `temp10`).
    pub fn list(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path(rel))
            .map(|dir| dir.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
            .unwrap_or_default();
        names.sort_by(|a, b| natural(a, b));
        names
    }
}

/// Orders "hwmon2" before "hwmon10".
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (head, tail) = s.split_at(s.len() - digits);
        (head.to_string(), tail.parse::<u64>().unwrap_or(0), s.to_string())
    };
    split(a).cmp(&split(b))
}

/// A sysfs choice list such as `[auto] inhibit-charge force-discharge`.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub current: String,
    pub options: Vec<String>,
}

impl Choice {
    /// Reads the bracketed style, where the current option is in brackets.
    pub fn bracketed(text: &str) -> Option<Choice> {
        let mut current = None;
        let options = text
            .split_whitespace()
            .map(|w| match w.strip_prefix('[').and_then(|w| w.strip_suffix(']')) {
                Some(inner) => {
                    current = Some(inner.to_string());
                    inner.to_string()
                }
                None => w.to_string(),
            })
            .collect();
        Some(Choice { current: current?, options })
    }
}

/// Reads `key: value` lines, the style of `/proc/acpi/ibm/*`.
pub fn proc_field(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["hwmon10", "hwmon2", "hwmon1"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["hwmon1", "hwmon2", "hwmon10"]);
    }

    #[test]
    fn bracketed_choice() {
        let c = Choice::bracketed("[auto] inhibit-charge force-discharge").unwrap();
        assert_eq!(c.current, "auto");
        assert_eq!(c.options, ["auto", "inhibit-charge", "force-discharge"]);
        assert_eq!(Choice::bracketed("auto inhibit-charge"), None);
    }

    #[test]
    fn proc_fields() {
        let text = "status:\t\tenabled\nspeed:\t\t2900\nlevel:\t\tauto\n";
        assert_eq!(proc_field(text, "speed").as_deref(), Some("2900"));
        assert_eq!(proc_field(text, "level").as_deref(), Some("auto"));
        assert_eq!(proc_field(text, "watchdog"), None);
    }
}
