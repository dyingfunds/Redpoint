//! Turns what the laptop has into the rows the window shows. Pure, so it is tested without a screen.

use super::prefs::{Kind, Prefs, DEFS, P};
use redpoint::machine::Machine;
use redpoint::services::Services;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Section {
    Battery,
    Power,
    Fan,
    TrackPoint,
    Lights,
    System,
    Look,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::Battery,
        Section::Power,
        Section::Fan,
        Section::TrackPoint,
        Section::Lights,
        Section::System,
        Section::Look,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Section::Battery => "Battery",
            Section::Power => "Power",
            Section::Fan => "Fan",
            Section::TrackPoint => "TrackPoint",
            Section::Lights => "Lights",
            Section::System => "System",
            Section::Look => "Look",
        }
    }
}

/// Which row, stable across refreshes so its animations carry on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Rid {
    Pref(P),
    Limits(u8),
    Behaviour(u8),
    Health(u8),
    Charge(u8),
    About(u8),
    Profile,
    FanSpeed,
    FanControl,
    FanCurve,
    Temp(u8),
    Sensitivity,
    Speed,
    PressToSelect,
    Led(u8),
    Privacy,
    Info(u8),
    Notice(u8),
    /// Who decides the charge limits when TLP is set up to: TLP, or Redpoint with a TLP drop-in.
    TlpMode,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Ctl {
    /// Text on the right. The bar, 0 to 1, is drawn under it when there is one.
    Value(String, Option<f32>),
    Choice(Vec<String>, usize),
    Toggle(bool),
    Slider {
        min: i32,
        max: i32,
        value: i32,
        text: String,
    },
    /// A start and a stop limit, or only a stop when `two` is false.
    Range {
        lo: i32,
        hi: i32,
        text: String,
        two: bool,
    },
    Swatches(Vec<u32>, usize),
    /// A whole-width note. `true` when it is a warning.
    Notice(bool),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub id: Rid,
    pub section: Section,
    pub label: String,
    pub help: String,
    pub ctl: Ctl,
    /// Why it cannot be changed, if it cannot. Shown when it is clicked.
    pub lock: Option<String>,
    /// What each choice means to the system, such as "inhibit-charge" for "Inhibit charge".
    pub values: Vec<String>,
    /// Differs from the default, so the reset button shows.
    pub modified: bool,
    /// A change is being applied.
    pub busy: bool,
}

/// What decides whether hardware rows can be changed.
#[derive(Clone, Copy, Default)]
pub struct Can {
    /// The root helper is installed.
    pub helper: bool,
}

pub use redpoint::saved::Kept;

/// Why a hardware setting is read-only for now, by phase.
pub const LATER: &str = "Changing this comes in a later version of Redpoint.";
pub const NO_HELPER: &str = "Redpoint's helper is not installed yet. Run ./install.sh in the Redpoint folder.";

/// The System row about updates, filled in by the app as checks finish.
pub fn update_row(status: &super::update::Status) -> Row {
    use super::update::Status;
    let (value, help) = match status {
        Status::Off => ("Not checked".to_string(), "Checking is off under Look.".to_string()),
        Status::NotYet => ("Up to date".to_string(), "Checked within the last day.".to_string()),
        Status::Checking => ("Checking…".to_string(), String::new()),
        Status::UpToDate => ("Up to date".to_string(), format!("Version {} is the newest.", super::update::CURRENT)),
        Status::Available(v) => (
            format!("Version {v} is out"),
            "To update, get the new version from GitHub and run ./install.sh in it. The helper is updated with it."
                .to_string(),
        ),
        Status::Failed(e) => ("Could not check".to_string(), e.clone()),
    };
    Row::new(Rid::Info(7), Section::System, "Updates", help, Ctl::Value(value, None))
}

/// The helper's name for an LED.
pub fn light_name(led: &str) -> Option<&'static str> {
    Some(match led {
        "tpacpi::kbd_backlight" => "kbd-backlight",
        "tpacpi::lid_logo_dot" => "lid-logo",
        "tpacpi::power" => "power-light",
        "tpacpi::thinklight" => "thinklight",
        "platform::mute" => "mute-light",
        "platform::micmute" => "micmute-light",
        _ => return None,
    })
}

/// power-profiles-daemon's names for the platform profiles it can set.
pub fn ppd_name(profile: &str) -> Option<&'static str> {
    match profile {
        "low-power" => Some("power-saver"),
        "balanced" => Some("balanced"),
        "performance" => Some("performance"),
        _ => None,
    }
}

impl Row {
    fn new(id: Rid, section: Section, label: impl Into<String>, help: impl Into<String>, ctl: Ctl) -> Row {
        Row {
            id,
            section,
            label: label.into(),
            help: help.into(),
            ctl,
            lock: Some(LATER.into()),
            values: vec![],
            modified: false,
            busy: false,
        }
    }

    pub fn editable(&self) -> bool {
        self.lock.is_none()
    }

    fn unlock_if(mut self, can: bool, why: &str) -> Row {
        self.lock = (!can).then(|| why.to_string());
        self
    }

    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        q.is_empty()
            || [self.label.as_str(), self.help.as_str(), self.section.name()]
                .iter()
                .any(|t| t.to_lowercase().contains(&q))
    }
}

fn title(s: &str) -> String {
    let s = s.replace('-', " ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// How charge limits read: "Off" when they let the battery charge fully.
pub fn range_text(lo: i32, hi: i32) -> String {
    match (lo, hi) {
        (0, 100) => "Off".into(),
        (0, hi) => format!("Stop at {hi}%"),
        _ => format!("{lo}–{hi}%"),
    }
}

pub fn build(m: &Machine, s: &Services, prefs: &Prefs, can: Can, kept: &Kept) -> Vec<Row> {
    let mut rows = Vec::new();
    let many = m.batteries.len() > 1;
    // When TLP sets limits for any battery, one row decides who manages them all.
    let tlp_batteries: Vec<&str> = m
        .batteries
        .iter()
        .filter(|b| b.end_limit.is_some() && s.tlp_limits(&b.name).is_some())
        .map(|b| b.name.as_str())
        .collect();
    let redpoint_manages = s.redpoint_manages();
    let tlp_owns = tlp_batteries.iter().any(|b| s.tlp_conf_sets_limits(b));
    if !tlp_batteries.is_empty() {
        let help = if tlp_owns {
            "TLP sets the charge limits at boot and when you plug in. They are set in /etc/tlp.conf itself, which TLP \
             reads last, so Redpoint cannot override them. Change them there, or remove them from tlp.conf to let \
             Redpoint manage them."
        } else if redpoint_manages {
            "Redpoint keeps a small TLP file (/etc/tlp.d/99-redpoint.conf) in step with the limits below, so TLP \
             sets the same ones."
        } else {
            "TLP sets the charge limits at boot and when you plug in, and would undo a change here. Choose Redpoint \
             to have TLP follow Redpoint's limits instead. tlp.conf is never edited."
        };
        let mut row = Row::new(
            Rid::TlpMode,
            Section::Battery,
            "Charge limits managed by",
            help,
            Ctl::Choice(vec!["TLP".into(), "Redpoint".into()], redpoint_manages as usize),
        )
        .unlock_if(
            can.helper && !tlp_owns,
            if tlp_owns { "Change the limits in /etc/tlp.conf, or remove them there first." } else { NO_HELPER },
        );
        row.values = vec!["tlp".into(), "redpoint".into()];
        rows.push(row);
    }
    for (i, b) in m.batteries.iter().enumerate() {
        let i = i as u8;
        let name = |label: &str| if many { format!("{label} ({})", b.name) } else { label.to_string() };
        let charge = match (b.percent, &b.status, b.watts) {
            (Some(p), Some(st), Some(w)) if w > 0.05 => format!("{p}% · {} · {w:.1} W", st.to_lowercase()),
            (Some(p), Some(st), _) => format!("{p}% · {}", st.to_lowercase()),
            (Some(p), None, _) => format!("{p}%"),
            _ => "unknown".into(),
        };
        let wh = match (b.now_wh, b.full_wh) {
            (Some(n), Some(f)) => format!("{n:.1} of {f:.1} Wh."),
            _ => String::new(),
        };
        rows.push(Row::new(
            Rid::Charge(i),
            Section::Battery,
            name("Charge"),
            wh,
            Ctl::Value(charge, b.percent.map(|p| p as f32 / 100.0)),
        ));
        if let Some(end) = b.end_limit {
            let start = b.start_limit.unwrap_or(0);
            let text = range_text(start as i32, end as i32);
            let stop_only = b.start_limit.is_none();
            let help = if stop_only {
                "Charging stops at this level."
            } else {
                "Starts charging below the first and stops at the second. 75–80% is kindest to a battery that lives on the charger."
            };
            let under_tlp = tlp_batteries.contains(&b.name.as_str()) && !redpoint_manages;
            let lock = if !can.helper {
                Some(NO_HELPER)
            } else if under_tlp || tlp_owns {
                Some("TLP manages these limits. Choose Redpoint above to set them here.")
            } else {
                None
            };
            let mut row = Row::new(
                Rid::Limits(i),
                Section::Battery,
                name("Charge limits"),
                help,
                Ctl::Range { lo: start as i32, hi: end as i32, text, two: !stop_only },
            );
            row.lock = lock.map(String::from);
            row.values = vec![b.name.clone()];
            row.modified = (start, end) != (0, 100);
            rows.push(row);
        }
        if let Some(c) = &b.behaviour {
            let on = c.options.iter().position(|o| *o == c.current).unwrap_or(0);
            let mut row = Row::new(
                Rid::Behaviour(i),
                Section::Battery,
                name("When plugged in"),
                "Inhibit holds the charge where it is. Force discharge runs the battery down even on AC.",
                Ctl::Choice(c.options.iter().map(|o| title(o)).collect(), on),
            )
            .unlock_if(can.helper, NO_HELPER);
            row.values = vec![b.name.clone()];
            row.values.extend(c.options.iter().cloned());
            row.modified = c.current != "auto";
            rows.push(row);
        }
        if let Some(h) = b.health() {
            let cycles = b.cycles.map(|c| format!(" {c} cycles.")).unwrap_or_default();
            let design = b
                .design_wh
                .map(|d| format!("Holds {:.1} of {d:.1} Wh when full.", b.full_wh.unwrap_or(0.0)))
                .unwrap_or_default();
            rows.push(Row::new(
                Rid::Health(i),
                Section::Battery,
                name("Health"),
                format!("{design}{cycles}"),
                Ctl::Value(format!("{h:.0}%"), Some((h / 100.0) as f32)),
            ));
        }
        let about: Vec<&str> = [&b.maker, &b.model, &b.chemistry].into_iter().flatten().map(String::as_str).collect();
        if !about.is_empty() {
            rows.push(Row::new(
                Rid::About(i),
                Section::Battery,
                name("Battery"),
                "",
                Ctl::Value(about.join(" · "), None),
            ));
        }
    }

    if let Some(p) = &m.profile {
        if s.tlp_sets_profile() {
            rows.push(Row::new(
                Rid::Notice(10),
                Section::Power,
                "TLP sets the power profile when you plug in or unplug.",
                "",
                Ctl::Notice(true),
            ));
        } else if s.ppd {
            rows.push(Row::new(
                Rid::Notice(11),
                Section::Power,
                "power-profiles-daemon is running, so Redpoint will set the profile through it.",
                "",
                Ctl::Notice(false),
            ));
        }
        if s.auto_cpufreq {
            rows.push(Row::new(
                Rid::Notice(12),
                Section::Power,
                "auto-cpufreq is running and may change the profile too.",
                "",
                Ctl::Notice(true),
            ));
        }
        // power-profiles-daemon only knows three profiles, so only those are offered while it runs.
        let through_ppd = s.ppd && s.ppd_tool;
        let options: Vec<String> =
            p.options.iter().filter(|o| !through_ppd || ppd_name(o).is_some()).cloned().collect();
        let on = options.iter().position(|o| *o == p.current).unwrap_or(usize::MAX);
        let mut row = Row::new(
            Rid::Profile,
            Section::Power,
            "Power profile",
            "Low power is cooler and quieter. Performance is faster and louder.",
            Ctl::Choice(options.iter().map(|o| title(o)).collect(), on),
        )
        .unlock_if(through_ppd || can.helper, NO_HELPER);
        row.values = options;
        rows.push(row);
    }

    if let Some(f) = &m.fan {
        rows.push(Row::new(
            Rid::Notice(20),
            Section::Fan,
            "A wrong setting can overheat your laptop. With a curve on, Redpoint still runs the fan at full speed at \
             90 °C, and the firmware takes the fan back within 10 seconds if Redpoint ever stops.",
            "",
            Ctl::Notice(true),
        ));
        let speed = match (f.rpm, &f.level) {
            (Some(0), _) => "Stopped".to_string(),
            (Some(r), _) => format!("{r} RPM"),
            (None, Some(l)) => format!("Level {l}"),
            _ => "unknown".into(),
        };
        let level = f.level.as_deref().map(|l| format!("The fan's level is {l}.")).unwrap_or_default();
        rows.push(Row::new(
            Rid::FanSpeed,
            Section::Fan,
            "Fan",
            level,
            Ctl::Value(speed, f.rpm.map(|r| (r as f32 / 6000.0).min(1.0))),
        ));

        // Four states: off; allowed by Redpoint (or elsewhere); waiting for a restart to start; or turned off but
        // still working until the next restart.
        let ending = f.control_enabled && !kept.fan_option_kept;
        let allowed = (f.control_enabled && !ending) || kept.fan_option;
        let help = if ending {
            "Fan control ends at the next restart, when the driver starts without fan_control=1. Turn it on again to keep it."
        } else {
            match (f.control_enabled, kept.fan_option) {
                (true, true) => {
                    "The ThinkPad driver lets Redpoint set the fan. Turning this off takes effect after a restart."
                }
                (true, false) => "The ThinkPad driver already allows fan control (set outside Redpoint).",
                (false, true) => "Restart the laptop to finish: the driver picks up fan_control=1 when it starts.",
                (false, false) => {
                    "Off, as normal. Turning it on adds the driver option fan_control=1, which needs one restart."
                }
            }
        };
        let outside = f.control_enabled && kept.fan_option_kept && !kept.fan_option;
        let mut row = Row::new(
            Rid::FanControl,
            Section::Fan,
            "Allow fan control",
            help,
            Ctl::Choice(vec!["Off".into(), "On".into()], allowed as usize),
        )
        .unlock_if(can.helper && !outside, if can.helper { "It was turned on outside Redpoint." } else { NO_HELPER });
        row.values = vec!["disallow".into(), "allow".into()];
        rows.push(row);

        let values = ["off", "quiet", "balanced", "cool"];
        let on = kept.fan_curve.as_deref().and_then(|c| values.iter().position(|v| *v == c)).unwrap_or(0);
        let help = match values[on] {
            "quiet" => "Off below 55 °C, then up gently: full level from 85 °C.",
            "balanced" => "Off below 48 °C, then steadily up: full level from 84 °C.",
            "cool" => "Always spinning, and up early: full level from 74 °C.",
            _ => "The laptop's firmware decides, as normal.",
        };
        let lock = if !can.helper {
            Some(NO_HELPER)
        } else if !f.control_enabled {
            Some(if kept.fan_option {
                "Restart the laptop first to finish allowing fan control."
            } else {
                "Allow fan control first."
            })
        } else if ending && on == 0 {
            Some("Fan control ends at the next restart. Turn it on again to use a curve.")
        } else {
            // While ending, a running curve can still be switched back to Firmware; the helper refuses the rest.
            None
        };
        let mut row = Row::new(
            Rid::FanCurve,
            Section::Fan,
            "Fan curve",
            help,
            Ctl::Choice(vec!["Firmware".into(), "Quiet".into(), "Balanced".into(), "Cool".into()], on),
        );
        row.lock = lock.map(String::from);
        row.values = values.map(String::from).to_vec();
        row.modified = on != 0;
        rows.push(row);
    }
    for (i, t) in m.temps.iter().enumerate() {
        rows.push(Row::new(
            Rid::Temp(i as u8),
            Section::Fan,
            t.label.clone(),
            "",
            Ctl::Value(prefs.temp(t.celsius), Some((t.celsius / 100.0) as f32)),
        ));
    }

    if let Some(t) = &m.trackpoint {
        // The driver's defaults, so the reset arrow knows where home is.
        if let Some(v) = t.sensitivity {
            let mut row = Row::new(
                Rid::Sensitivity,
                Section::TrackPoint,
                "Sensitivity",
                "How far the pointer moves for a push. The driver starts at 128.",
                Ctl::Slider { min: 0, max: 255, value: v as i32, text: v.to_string() },
            )
            .unlock_if(can.helper, NO_HELPER);
            row.modified = v != 128;
            rows.push(row);
        }
        if let Some(v) = t.speed {
            let mut row = Row::new(
                Rid::Speed,
                Section::TrackPoint,
                "Speed",
                "How fast the pointer reaches full speed. The driver starts at 97.",
                Ctl::Slider { min: 0, max: 255, value: v as i32, text: v.to_string() },
            )
            .unlock_if(can.helper, NO_HELPER);
            row.modified = v != 97;
            rows.push(row);
        }
        if let Some(v) = t.press_to_select {
            let mut row = Row::new(
                Rid::PressToSelect,
                Section::TrackPoint,
                "Press to select",
                "Tap the TrackPoint to click.",
                Ctl::Toggle(v),
            )
            .unlock_if(can.helper, NO_HELPER);
            row.modified = v;
            rows.push(row);
        }
    }

    for (i, l) in m.leds.iter().enumerate() {
        let Some(name) = light_name(&l.id) else { continue };
        let saved = kept.lights.get(name).map(String::as_str);
        let pick = |values: &[&str], v: Option<&str>| {
            v.and_then(|v| values.iter().position(|o| *o == v)).unwrap_or(usize::MAX)
        };
        let (ctl, values, help, modified): (Ctl, Vec<String>, &str, bool) = match l.id.as_str() {
            "tpacpi::kbd_backlight" => {
                let values: Vec<String> = (0..=l.max).map(|v| v.to_string()).collect();
                let labels = values.iter().map(|v| if v == "0" { "Off".to_string() } else { v.clone() }).collect();
                (Ctl::Choice(labels, l.brightness as usize), values, "Also Fn+Space.", false)
            }
            "tpacpi::lid_logo_dot" | "tpacpi::power" => {
                // These read 0 even when lit, so only what Redpoint set is shown as chosen.
                let values = ["on", "off", "blink"];
                let help = if l.id == "tpacpi::lid_logo_dot" {
                    "The red dot on the ThinkPad logo on the lid. The laptop cannot report it, so none is picked until you choose."
                } else {
                    "The light in the power button. The laptop cannot report it, so none is picked until you choose."
                };
                let ctl = Ctl::Choice(vec!["On".into(), "Off".into(), "Blink".into()], pick(&values, saved));
                (ctl, values.map(String::from).to_vec(), help, false)
            }
            "platform::mute" | "platform::micmute" => {
                let values = ["auto", "on", "off"];
                let now = if l.trigger.as_deref().is_some_and(|t| t.starts_with("audio")) {
                    0
                } else if l.brightness > 0 {
                    1
                } else {
                    2
                };
                let ctl = Ctl::Choice(vec!["Sound settings".into(), "On".into(), "Off".into()], now);
                (
                    ctl,
                    values.map(String::from).to_vec(),
                    "Normally lights up when sound or the microphone is muted.",
                    now != 0,
                )
            }
            _ => (Ctl::Toggle(l.brightness > 0), vec![], "Only on models that have one.", false),
        };
        let mut row = Row::new(Rid::Led(i as u8), Section::Lights, l.label, help, ctl).unlock_if(can.helper, NO_HELPER);
        row.values = std::iter::once(name.to_string()).chain(values).collect();
        row.modified = modified;
        rows.push(row);
    }
    if let Some(on) = m.privacy_screen {
        let row = Row::new(
            Rid::Privacy,
            Section::Lights,
            "Privacy screen",
            "Makes the screen hard to read from the side.",
            Ctl::Toggle(on),
        )
        .unlock_if(can.helper, NO_HELPER);
        rows.push(row);
    }

    let model = format!("{} {}", m.model.vendor, m.model.name).trim().to_string();
    let info = [
        ("Model", if model.is_empty() { "Unknown".into() } else { model }),
        ("Machine type", m.model.machine_type.clone()),
        ("ThinkPad driver", if m.model.thinkpad { "Loaded".into() } else { "Not loaded".into() }),
        (
            "Power services",
            [(s.tlp, "TLP"), (s.ppd, "power-profiles-daemon"), (s.auto_cpufreq, "auto-cpufreq")]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, n)| *n)
                .collect::<Vec<_>>()
                .join(", "),
        ),
    ];
    for (i, (label, value)) in info.into_iter().enumerate() {
        let value = if value.is_empty() { "None".to_string() } else { value };
        rows.push(Row::new(Rid::Info(i as u8), Section::System, label, "", Ctl::Value(value, None)));
    }
    let (value, help) = match (kept.installed, kept.service, kept.items.is_empty()) {
        (false, _, _) => (
            "Not set up".to_string(),
            "redpoint-apply.service is not installed, so changes last until the next restart.".to_string(),
        ),
        (true, false, _) => ("Off".to_string(), "redpoint-apply.service is installed but turned off.".to_string()),
        (true, true, true) => (
            "Nothing yet".to_string(),
            "Settings you change here are applied again at startup and after sleep.".to_string(),
        ),
        (true, true, false) => {
            let n = kept.items.len();
            (
                format!("{n} setting{}", if n == 1 { "" } else { "s" }),
                format!("Applied again at startup and after sleep: {}.", kept.items.join(", ")),
            )
        }
    };
    rows.push(Row::new(Rid::Info(8), Section::System, "Kept after restart", help, Ctl::Value(value, None)));
    rows.push(Row::new(
        Rid::Info(9),
        Section::System,
        "Redpoint",
        format!(
            "Version {}. {}",
            env!("CARGO_PKG_VERSION"),
            if can.helper {
                "The helper is installed."
            } else {
                "The helper is not installed yet, so hardware settings are read-only."
            }
        ),
        Ctl::Value(String::new(), None),
    ));

    for d in &DEFS {
        let v = prefs.get(d.id);
        let ctl = match d.kind {
            Kind::Toggle => Ctl::Toggle(v != 0),
            Kind::Choice(_) if d.id == P::Accent => Ctl::Swatches(prefs.accent_colors(), v as usize),
            Kind::Choice(options) => Ctl::Choice(options.iter().map(|o| o.to_string()).collect(), v as usize),
            Kind::Slider(min, max, _, unit) => Ctl::Slider { min, max, value: v, text: format!("{v}{unit}") },
        };
        let mut row = Row::new(Rid::Pref(d.id), Section::Look, d.label, d.help, ctl);
        row.lock = (d.id == P::Speed && !prefs.on(P::Animations)).then(|| "Turn animations on first.".to_string());
        row.modified = prefs.modified(d.id);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use redpoint::sys::Root;

    fn rows(name: &str, running: &[&str]) -> Vec<Row> {
        let root = Root::new(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR")));
        build(
            &Machine::read(&root),
            &Services::detect(&root, |u| running.contains(&u)),
            &Prefs::default(),
            Can { helper: true },
            &Kept::default(),
        )
    }

    fn sections(rows: &[Row]) -> Vec<Section> {
        let mut s: Vec<Section> = rows.iter().map(|r| r.section).collect();
        s.dedup();
        s
    }

    #[test]
    fn t14_has_every_section() {
        assert_eq!(sections(&rows("t14-gen2i", &[])), Section::ALL);
    }

    #[test]
    fn missing_hardware_hides_its_section() {
        let r = rows("no-trackpoint", &[]);
        assert!(!sections(&r).contains(&Section::TrackPoint));
        let r = rows("privacy-screen", &[]);
        assert!(!sections(&r).contains(&Section::Battery));
        assert!(r.iter().any(|r| r.id == Rid::Privacy && r.ctl == Ctl::Toggle(true)));
    }

    #[test]
    fn tlp_conf_limits_lock_everything() {
        let r = rows("two-batteries", &["tlp"]);
        assert_eq!(r[0].id, Rid::TlpMode);
        assert!(r[0].lock.as_deref().unwrap().contains("tlp.conf"), "tlp.conf wins over drop-ins");
        let limits = r.iter().find(|r| r.id == Rid::Limits(0)).unwrap();
        assert!(!limits.editable());
        assert!(r.iter().any(|r| r.label == "Charge limits (BAT1)"));
    }

    #[test]
    fn no_tlp_row_without_tlp() {
        let r = rows("two-batteries", &[]);
        assert!(r.iter().all(|r| r.id != Rid::TlpMode));
        assert!(r.iter().find(|r| r.id == Rid::Limits(0)).unwrap().editable());
    }

    #[test]
    fn what_can_be_changed_so_far() {
        let editable = |r: &Row| {
            matches!(r.id, Rid::Limits(_) | Rid::Behaviour(_) | Rid::Profile | Rid::FanControl)
                || matches!(r.section, Section::Look | Section::TrackPoint | Section::Lights)
        };
        for r in rows("t14-gen2i", &[]) {
            if matches!(r.ctl, Ctl::Value(..) | Ctl::Notice(_)) {
                continue;
            }
            assert_eq!(r.editable(), editable(&r), "{:?}", r.id);
        }
    }

    #[test]
    fn without_the_helper_only_look_and_ppd_work() {
        let root = Root::new(format!("{}/tests/fixtures/t14-gen2i", env!("CARGO_MANIFEST_DIR")));
        let mut s = Services::detect(&root, |_| false);
        let m = Machine::read(&root);
        let r = build(&m, &s, &Prefs::default(), Can::default(), &Kept::default());
        assert_eq!(r.iter().find(|r| r.id == Rid::Limits(0)).unwrap().lock.as_deref(), Some(NO_HELPER));
        assert!(!r.iter().find(|r| r.id == Rid::Profile).unwrap().editable());
        (s.ppd, s.ppd_tool) = (true, true);
        let r = build(&m, &s, &Prefs::default(), Can::default(), &Kept::default());
        assert!(r.iter().find(|r| r.id == Rid::Profile).unwrap().editable(), "powerprofilesctl needs no root");
    }

    #[test]
    fn ppd_offers_only_its_own_profiles() {
        let root = Root::new(format!("{}/tests/fixtures/no-trackpoint", env!("CARGO_MANIFEST_DIR")));
        let mut s = Services::detect(&root, |_| true);
        s.ppd_tool = true;
        let r = build(&Machine::read(&root), &s, &Prefs::default(), Can { helper: true }, &Kept::default());
        let p = r.iter().find(|r| r.id == Rid::Profile).unwrap();
        assert_eq!(p.values, ["low-power", "balanced", "performance"], "balanced-performance is not one of PPD's");
    }

    #[test]
    fn keyboard_light_levels_become_choices() {
        let r = rows("two-batteries", &[]);
        let kbd = r.iter().find(|r| r.label == "Keyboard backlight").unwrap();
        assert_eq!(kbd.ctl, Ctl::Choice(vec!["Off".into(), "1".into(), "2".into()], 1));
    }

    #[test]
    fn lights() {
        let r = rows("t14-gen2i", &[]);
        let lid = r.iter().find(|r| r.label == "Lid logo dot").unwrap();
        assert_eq!(
            lid.ctl,
            Ctl::Choice(vec!["On".into(), "Off".into(), "Blink".into()], usize::MAX),
            "unknown until chosen"
        );
        assert_eq!(lid.values, ["lid-logo", "on", "off", "blink"]);
        let mute = r.iter().find(|r| r.label == "Mute light").unwrap();
        assert_eq!(mute.values[1], "auto");
        let root = Root::new(format!("{}/tests/fixtures/t14-gen2i", env!("CARGO_MANIFEST_DIR")));
        let mut kept = Kept::default();
        kept.lights.insert("lid-logo".into(), "blink".into());
        let r = build(&Machine::read(&root), &Services::default(), &Prefs::default(), Can { helper: true }, &kept);
        let lid = r.iter().find(|r| r.label == "Lid logo dot").unwrap();
        assert_eq!(
            lid.ctl,
            Ctl::Choice(vec!["On".into(), "Off".into(), "Blink".into()], 2),
            "shows what Redpoint saved"
        );
    }

    #[test]
    fn fan_steps() {
        let root = Root::new(format!("{}/tests/fixtures/t14-gen2i", env!("CARGO_MANIFEST_DIR")));
        let m = Machine::read(&root);
        let fan = |kept: &Kept| {
            let r = build(&m, &Services::default(), &Prefs::default(), Can { helper: true }, kept);
            let get = |id| r.iter().find(|r| r.id == id).unwrap().clone();
            (get(Rid::FanControl), get(Rid::FanCurve))
        };
        let (allow, curve) = fan(&Kept::default());
        assert!(allow.editable() && allow.ctl == Ctl::Choice(vec!["Off".into(), "On".into()], 0));
        assert_eq!(curve.lock.as_deref(), Some("Allow fan control first."));
        let (allow, curve) = fan(&Kept { fan_option: true, fan_option_kept: true, ..Kept::default() });
        assert!(allow.help.starts_with("Restart"));
        assert!(curve.lock.unwrap().contains("Restart"));
        // fan_control is Y in two-batteries, but nothing keeps it for the next restart: fan control is ending.
        let root = Root::new(format!("{}/tests/fixtures/two-batteries", env!("CARGO_MANIFEST_DIR")));
        let m2 = Machine::read(&root);
        let build2 = |kept: &Kept| build(&m2, &Services::default(), &Prefs::default(), Can { helper: true }, kept);
        let r = build2(&Kept::default());
        let get = |r: &[Row], id| r.iter().find(|r| r.id == id).unwrap().clone();
        assert!(get(&r, Rid::FanControl).help.starts_with("Fan control ends"));
        assert_eq!(get(&r, Rid::FanControl).ctl, Ctl::Choice(vec!["Off".into(), "On".into()], 0));
        assert!(!get(&r, Rid::FanCurve).editable(), "no new curve while it is ending");
        let r = build2(&Kept { fan_curve: Some("cool".into()), ..Kept::default() });
        assert!(get(&r, Rid::FanCurve).editable(), "a running curve can still be turned off");
        let r = build2(&Kept { fan_option: true, fan_option_kept: true, ..Kept::default() });
        assert!(get(&r, Rid::FanCurve).editable() && get(&r, Rid::FanControl).editable());
        let r = build2(&Kept { fan_option_kept: true, ..Kept::default() });
        assert_eq!(get(&r, Rid::FanControl).lock.as_deref(), Some("It was turned on outside Redpoint."));
    }

    #[test]
    fn search() {
        let r = rows("t14-gen2i", &[]);
        let hits: Vec<&str> = r.iter().filter(|r| r.matches("TRACKPOINT")).map(|r| r.label.as_str()).collect();
        assert_eq!(hits, ["Sensitivity", "Press to select", "Accent"], "the accent's help mentions the TrackPoint");
        assert!(r.iter().all(|r| r.matches("  ")));
    }
}
