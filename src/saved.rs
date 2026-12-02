//! What the helper has saved to apply again after a restart or sleep, read for showing in the window.
//! The file is the helper's; this only reads it.

use crate::sys::Root;

pub const FILE: &str = "/etc/redpoint/settings.toml";
const WANTS: &str = "/etc/systemd/system/multi-user.target.wants/redpoint-apply.service";
const UNIT: &str = "/etc/systemd/system/redpoint-apply.service";
const FAN_OPTION: &str = "/etc/modprobe.d/redpoint-thinkpad.conf";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    /// redpoint-apply.service is installed and turned on.
    pub service: bool,
    pub installed: bool,
    /// Each saved setting, as people read it: "BAT0 limits 75–80%".
    pub items: Vec<String>,
    /// Saved lights by their helper name, such as "lid-logo" = "blink". Some LEDs cannot be read back, so
    /// this is the only way to know what they were set to.
    pub lights: std::collections::BTreeMap<String, String>,
    /// The chosen fan curve, which redpoint-fan.service runs.
    pub fan_curve: Option<String>,
    /// Redpoint's fan_control=1 option is in place (it works after the next restart).
    pub fan_option: bool,
    /// Some file in /etc/modprobe.d sets fan_control=1, Redpoint's or another. Without one, fan control ends at
    /// the next restart.
    pub fan_option_kept: bool,
}

pub fn read(root: &Root) -> Kept {
    let mut items = vec![];
    let mut lights = std::collections::BTreeMap::new();
    let mut fan_curve = None;
    let mut section = String::new();
    let (mut start, mut stop) = (None, None);
    let flush = |section: &str, start: &mut Option<String>, stop: &mut Option<String>, items: &mut Vec<String>| {
        if let (Some(b), Some(e)) = (section.strip_prefix("battery."), stop.take()) {
            items.push(format!("{b} limits {}–{e}%", start.take().unwrap_or_else(|| "0".into())));
        }
        *start = None;
    };
    for line in root.read(FILE).unwrap_or_default().lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            flush(&section, &mut start, &mut stop, &mut items);
            section = name.to_string();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim().trim_matches('"').to_string());
        match (section.strip_prefix("battery."), k) {
            (Some(_), "start") => start = Some(v),
            (Some(_), "stop") => stop = Some(v),
            (Some(b), "behaviour") => items.push(format!("{b} {}", v.replace('-', " "))),
            (None, "profile") if section == "power" => items.push(format!("{v} profile")),
            (None, k) if section == "trackpoint" => items.push(format!("TrackPoint {} {v}", k.replace('_', " "))),
            (None, "curve") if section == "fan" => {
                items.push(format!("{v} fan curve"));
                fan_curve = Some(v);
            }
            (None, k) if section == "lights" => {
                items.push(format!("{} {v}", k.replace('-', " ")));
                lights.insert(k.to_string(), v);
            }
            _ => {}
        }
    }
    flush(&section, &mut start, &mut stop, &mut items);
    Kept {
        service: root.exists(WANTS),
        installed: root.exists(UNIT),
        items,
        lights,
        fan_curve,
        fan_option: root.exists(FAN_OPTION),
        fan_option_kept: fan_option_kept(root),
    }
}

/// The same test the helper makes: an uncommented `options thinkpad_acpi ... fan_control=1` in any .conf file.
fn fan_option_kept(root: &Root) -> bool {
    root.list("/etc/modprobe.d").iter().filter(|f| f.ends_with(".conf")).any(|f| {
        root.read(&format!("/etc/modprobe.d/{f}")).unwrap_or_default().lines().map(str::trim).any(|l| {
            !l.starts_with('#')
                && l.split_whitespace().take(2).eq(["options", "thinkpad_acpi"])
                && l.contains("fan_control=1")
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_helpers_file() {
        let dir = std::env::temp_dir().join(format!("redpoint-saved-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("etc/redpoint")).unwrap();
        std::fs::write(
            dir.join("etc/redpoint/settings.toml"),
            "# x\n\n[battery.BAT0]\nstart = 75\nstop = 80\nbehaviour = \"inhibit-charge\"\n\n[battery.BAT1]\nstop = 60\n\n[power]\nprofile = \"low-power\"\n\n[trackpoint]\nsensitivity = 180\n",
        )
        .unwrap();
        let k = read(&Root::new(&dir));
        assert_eq!(
            k.items,
            [
                "BAT0 inhibit charge",
                "BAT0 limits 75–80%",
                "BAT1 limits 0–60%",
                "low-power profile",
                "TrackPoint sensitivity 180"
            ]
        );
        assert!(!k.service);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(read(&Root::new("/nonexistent")), Kept::default());
    }
}
