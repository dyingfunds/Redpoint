//! Other programs that set the same things: TLP, power-profiles-daemon and auto-cpufreq.

use crate::sys::Root;
use std::collections::BTreeMap;
use std::process::Command;

const TLP_CONF: &str = "/etc/tlp.conf";
const TLP_DROPINS: &str = "/etc/tlp.d";
/// The drop-in Redpoint writes when it manages battery limits alongside TLP.
pub const REDPOINT_DROPIN: &str = "/etc/tlp.d/99-redpoint.conf";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Services {
    pub tlp: bool,
    pub ppd: bool,
    pub auto_cpufreq: bool,
    /// TLP's settings after reading its drop-ins and then tlp.conf, which wins. Only keys that are set.
    pub tlp_settings: BTreeMap<String, String>,
    /// The file each of those settings came from.
    pub tlp_sources: BTreeMap<String, String>,
    pub ppd_tool: bool,
}

impl Services {
    /// Reads the config files under `root` and asks `active` whether each systemd unit is running.
    pub fn detect(root: &Root, active: impl Fn(&str) -> bool) -> Services {
        Services {
            tlp: active("tlp"),
            ppd: active("power-profiles-daemon"),
            auto_cpufreq: active("auto-cpufreq"),
            ppd_tool: root.exists("/usr/bin/powerprofilesctl"),
            ..tlp_settings(root)
        }
    }

    /// Asks systemd about the real machine.
    pub fn system(root: &Root) -> Services {
        Services::detect(root, systemd_active)
    }

    /// The battery charge limits TLP sets for this battery, if TLP is running and sets any.
    pub fn tlp_limits(&self, battery: &str) -> Option<(Option<&str>, Option<&str>)> {
        let get = |what: &str| self.tlp_settings.get(&format!("{what}_CHARGE_THRESH_{battery}")).map(String::as_str);
        let limits = (get("START"), get("STOP"));
        (self.tlp && limits != (None, None)).then_some(limits)
    }

    /// Redpoint's drop-in is there, so Redpoint decides the limits and TLP follows.
    pub fn redpoint_manages(&self) -> bool {
        self.tlp_sources.values().any(|f| f == REDPOINT_DROPIN)
    }

    /// tlp.conf itself sets this battery's limits. It is read last, so a drop-in cannot override it.
    pub fn tlp_conf_sets_limits(&self, battery: &str) -> bool {
        ["START", "STOP"]
            .iter()
            .any(|w| self.tlp_sources.get(&format!("{w}_CHARGE_THRESH_{battery}")).is_some_and(|f| f == TLP_CONF))
    }

    /// TLP running and setting the platform profile.
    pub fn tlp_sets_profile(&self) -> bool {
        self.tlp && self.tlp_settings.keys().any(|k| k.starts_with("PLATFORM_PROFILE_ON_"))
    }
}

fn systemd_active(unit: &str) -> bool {
    Command::new("systemctl").args(["is-active", "--quiet", unit]).status().is_ok_and(|s| s.success())
}

fn tlp_settings(root: &Root) -> Services {
    let mut files: Vec<String> = root
        .list(TLP_DROPINS)
        .into_iter()
        .filter(|f| f.ends_with(".conf"))
        .map(|f| format!("{TLP_DROPINS}/{f}"))
        .collect();
    files.push(TLP_CONF.to_string());
    let (mut settings, mut sources) = (BTreeMap::new(), BTreeMap::new());
    for (file, text) in files.iter().filter_map(|f| Some((f, root.read(f)?))) {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let value = value.trim().trim_matches('"').to_string();
                settings.insert(key.trim().to_string(), value);
                sources.insert(key.trim().to_string(), file.clone());
            }
        }
    }
    Services { tlp_settings: settings, tlp_sources: sources, ..Services::default() }
}
