//! redpoint-helper: the only part of Redpoint that runs as root. The window starts it through pkexec.
//!
//! It takes a short list of named commands, never a path. It checks every value against the machine, works out
//! the real file itself, and writes only to the files below. All commands in one call are checked before any runs.
//!
//!   set battery-limits BAT0 75 80        /sys/class/power_supply/BAT0/charge_control_{start,end}_threshold
//!   set charge-behaviour BAT0 auto       /sys/class/power_supply/BAT0/charge_behaviour
//!   set profile balanced                 /sys/firmware/acpi/platform_profile
//!   set trackpoint sensitivity 180       /sys/bus/serio/devices/serioN/sensitivity, on the serio that has one
//!   set trackpoint speed 97              the same folder's speed (0 to 255), where the model has it
//!   set trackpoint press-to-select 1     the same folder's press_to_select (0 or 1)
//!   set light lid-logo on|off|blink      /sys/class/leds/tpacpi::lid_logo_dot/{brightness,trigger}
//!   set light kbd-backlight 0..2         /sys/class/leds/tpacpi::kbd_backlight/brightness, up to its max
//!   set light mute-light auto|on|off     /sys/class/leds/platform::mute; auto follows the sound settings again
//!   set privacy-screen on|off            /proc/acpi/ibm/lcdshadow, where the laptop has one
//!   fan allow | disallow                 /etc/modprobe.d/redpoint-thinkpad.conf (fan_control=1, after a restart)
//!   fan curve quiet|balanced|cool|off    saves the curve and starts or stops redpoint-fan.service
//!   fan run                              the curve loop itself; redpoint-fan.service runs this (see fan.rs)
//!   fan auto                             hands the fan back to the firmware
//!   tlp keep BAT0 75 80 [BAT1 40 60]     /etc/tlp.d/99-redpoint.conf, so TLP sets the same limits
//!   tlp release                          removes that file and lets TLP apply its own limits again
//!   apply                                applies the saved settings again (redpoint-apply.service runs this)
//!   forget                               deletes the saved settings
//!   reset                                puts every changed setting back to its default, then forgets them all
//!                                        (install.sh --uninstall runs this)
//!
//! Join several with `--`: `set battery-limits BAT0 75 80 -- tlp keep BAT0 75 80`.
//!
//! Every `set` that works is also saved in /etc/redpoint/settings.toml, so it can be applied again after a restart
//! or sleep. Only changed settings are kept: limits back at 0–100% or charging back on auto are removed.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod fan;

const POWER: &str = "sys/class/power_supply";
const PROFILE: &str = "sys/firmware/acpi/platform_profile";
const TLP_DIR: &str = "etc/tlp.d";
const DROPIN: &str = "etc/tlp.d/99-redpoint.conf";
const TLP: &str = "/usr/sbin/tlp";
const SERIO: &str = "sys/bus/serio/devices";
const LEDS: &str = "sys/class/leds";
const LCDSHADOW: &str = "proc/acpi/ibm/lcdshadow";
const MODPROBE: &str = "/usr/sbin/modprobe";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const FAN_SERVICE: &str = "redpoint-fan.service";
const SAVED_DIR: &str = "etc/redpoint";
const SAVED: &str = "etc/redpoint/settings.toml";

#[derive(Debug, PartialEq)]
enum Cmd {
    Limits {
        bat: String,
        start: u8,
        end: u8,
    },
    Behaviour {
        bat: String,
        mode: String,
    },
    Profile(String),
    TrackPoint(Tp, u8),
    Light(&'static Light, Shine),
    Privacy(bool),
    FanAllow(bool),
    /// None turns the curve off.
    FanCurve(Option<&'static fan::Curve>),
    TlpKeep(Vec<(String, u8, u8)>),
    TlpRelease,
}

/// A TrackPoint setting: its file, its largest value, and the driver's default, which is not kept when set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tp {
    Sensitivity,
    Speed,
    PressToSelect,
}

impl Tp {
    const ALL: [Tp; 3] = [Tp::Sensitivity, Tp::Speed, Tp::PressToSelect];

    fn file(self) -> &'static str {
        match self {
            Tp::Sensitivity => "sensitivity",
            Tp::Speed => "speed",
            Tp::PressToSelect => "press_to_select",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Tp::Sensitivity => "sensitivity",
            Tp::Speed => "speed",
            Tp::PressToSelect => "press-to-select",
        }
    }
    fn max(self) -> u8 {
        if self == Tp::PressToSelect {
            1
        } else {
            255
        }
    }
    /// psmouse's defaults (TP_DEF_SENS, TP_DEF_SPEED, TP_DEF_PTSON).
    fn default(self) -> u8 {
        match self {
            Tp::Sensitivity => 128,
            Tp::Speed => 97,
            Tp::PressToSelect => 0,
        }
    }
}

/// The TrackPoint's serio folder: the one with a `sensitivity` file. Its number changes between models.
fn trackpoint(root: &Path) -> Result<PathBuf, String> {
    let mut dirs: Vec<PathBuf> =
        fs::read_dir(root.join(SERIO)).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    dirs.sort();
    dirs.into_iter()
        .find(|d| {
            d.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("serio"))
                && d.join("sensitivity").is_file()
        })
        .ok_or_else(|| "This laptop has no TrackPoint settings.".to_string())
}

/// A light Redpoint may change: its name in commands, its LED, what it can do, and the kernel trigger that
/// drives it normally (so "auto" can hand it back).
#[derive(Debug, PartialEq)]
struct Light {
    name: &'static str,
    led: &'static str,
    levels: bool,
    blink: bool,
    auto: Option<&'static str>,
}

const LIGHTS: [Light; 6] = [
    Light { name: "kbd-backlight", led: "tpacpi::kbd_backlight", levels: true, blink: false, auto: None },
    Light { name: "lid-logo", led: "tpacpi::lid_logo_dot", levels: false, blink: true, auto: None },
    Light { name: "power-light", led: "tpacpi::power", levels: false, blink: true, auto: None },
    Light { name: "thinklight", led: "tpacpi::thinklight", levels: false, blink: false, auto: None },
    Light { name: "mute-light", led: "platform::mute", levels: false, blink: false, auto: Some("audio-mute") },
    Light { name: "micmute-light", led: "platform::micmute", levels: false, blink: false, auto: Some("audio-micmute") },
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shine {
    /// A brightness: 0 is off. "on" becomes the LED's max_brightness when applied.
    Level(u8),
    On,
    Blink,
    Auto,
}

impl Shine {
    fn word(self) -> String {
        match self {
            Shine::Level(n) => n.to_string(),
            Shine::On => "on".into(),
            Shine::Blink => "blink".into(),
            Shine::Auto => "auto".into(),
        }
    }
}

fn parse_light(name: &str, value: &str) -> Result<(&'static Light, Shine), String> {
    let light = LIGHTS.iter().find(|l| l.name == name).ok_or(format!("No light called {name:?}."))?;
    let shine = match value {
        "on" => Shine::On,
        "off" => Shine::Level(0),
        "blink" if light.blink => Shine::Blink,
        "auto" if light.auto.is_some() => Shine::Auto,
        _ if light.levels => Shine::Level(number(value, 255)?),
        _ => return Err(format!("The {name} cannot be set to {value:?}.")),
    };
    Ok((light, shine))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !is_root() {
        eprintln!("redpoint-helper must run as root. Redpoint starts it through pkexec.");
        return ExitCode::from(2);
    }
    match run(Path::new("/"), &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn is_root() -> bool {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    // Real, effective, saved and filesystem IDs must all be 0.
    status.lines().find_map(|l| l.strip_prefix("Uid:")).is_some_and(|ids| ids.split_whitespace().all(|id| id == "0"))
}

/// Parses, checks every command, then applies them in order and saves them. `root` is `/` except in tests.
fn run(root: &Path, args: &[String]) -> Result<(), String> {
    match args {
        [one] if one == "apply" => return apply_saved(root),
        [one] if one == "reset" => return reset(root),
        [one] if one == "forget" => {
            let curve = Saved::load(root).fan_curve.is_some();
            Saved::default().save(root)?;
            if curve {
                fan_service(root, false);
            }
            return Ok(());
        }
        [a, b] if a == "fan" && b == "auto" => return fan::auto(root),
        [a, b] if a == "fan" && b == "run" => {
            let curve = Saved::load(root).fan_curve.and_then(fan::curve);
            return match curve {
                Some(c) => fan::run(root, c),
                // With no curve, or no fan control, the firmware already has the fan.
                None if fan::control_enabled(root) => fan::auto(root),
                None => Ok(()),
            };
        }
        _ => {}
    }
    let cmds = parse(args)?;
    for c in &cmds {
        check(root, c)?;
    }
    for c in &cmds {
        apply(root, c)?;
    }
    let mut saved = Saved::load(root);
    let before = saved.clone();
    cmds.iter().for_each(|c| saved.record(c));
    if saved != before {
        saved.save(root).map_err(|e| format!("Changed, but not saved for after a restart: {e}"))?;
    }
    // The fan service reads the saved curve, so it starts, restarts or stops only once that is written.
    if saved.fan_curve != before.fan_curve {
        fan_service(root, saved.fan_curve.is_some());
    }
    Ok(())
}

/// Starts (or restarts, to pick up a new curve) or stops redpoint-fan.service. Only on the real machine.
fn fan_service(root: &Path, on: bool) {
    if root != Path::new("/") {
        return;
    }
    let args: &[&str] = if on { &["enable", FAN_SERVICE] } else { &["disable", "--now", FAN_SERVICE] };
    let _ = Command::new(SYSTEMCTL).args(args).env_clear().status();
    if on {
        let _ = Command::new(SYSTEMCTL).args(["restart", FAN_SERVICE]).env_clear().status();
    }
}

/// Undoes everything Redpoint changed, as far as it can: each saved setting goes back to its default, TLP gets
/// its limits back, the fan goes back to the firmware and the fan option is removed. Then nothing is kept.
fn reset(root: &Path) -> Result<(), String> {
    let saved = Saved::load(root);
    let mut cmds: Vec<Cmd> = vec![];
    cmds.extend(saved.limits.keys().map(|b| Cmd::Limits { bat: b.clone(), start: 0, end: 100 }));
    cmds.extend(saved.behaviour.keys().map(|b| Cmd::Behaviour { bat: b.clone(), mode: "auto".into() }));
    if saved.profile.is_some() {
        cmds.push(Cmd::Profile("balanced".into()));
    }
    cmds.extend(saved.trackpoint.keys().map(|t| Cmd::TrackPoint(*t, t.default())));
    for name in saved.lights.keys() {
        let normal = match *name {
            "mute-light" | "micmute-light" => "auto",
            "lid-logo" | "power-light" => "on",
            _ => "off",
        };
        if let Ok((l, shine)) = parse_light(name, normal) {
            cmds.push(Cmd::Light(l, shine));
        }
    }
    if saved.privacy {
        cmds.push(Cmd::Privacy(false));
    }
    if saved.fan_curve.is_some() {
        cmds.push(Cmd::FanCurve(None));
    }
    if root.join(fan::MODPROBE_CONF).exists() {
        cmds.push(Cmd::FanAllow(false));
    }
    if root.join(DROPIN).exists() {
        cmds.push(Cmd::TlpRelease);
    }
    let mut failed = vec![];
    for c in &cmds {
        if let Err(e) = check(root, c).and_then(|_| apply(root, c)) {
            failed.push(e);
        } else {
            println!("Reset {}", describe(c));
        }
    }
    if saved.fan_curve.is_some() {
        fan_service(root, false);
    }
    Saved::default().save(root)?;
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("Everything else was reset, but not:\n{}", failed.join("\n")))
    }
}

/// Applies each saved setting that still makes sense on this machine, skipping (and reporting) the rest.
fn apply_saved(root: &Path) -> Result<(), String> {
    let mut failed = vec![];
    for c in Saved::load(root).commands() {
        match check(root, &c).and_then(|_| apply(root, &c)) {
            Ok(()) => println!("Applied {}", describe(&c)),
            Err(e) => failed.push(e),
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("Some saved settings were not applied:\n{}", failed.join("\n")))
    }
}

/// A command as the journal shows it: "BAT0 charge limits 75–80%".
fn describe(c: &Cmd) -> String {
    match c {
        Cmd::Limits { bat, start, end } => format!("{bat} charge limits {start}–{end}%"),
        Cmd::Behaviour { bat, mode } => format!("{bat} charging {mode}"),
        Cmd::Profile(p) => format!("the {p} power profile"),
        Cmd::TrackPoint(t, v) => format!("TrackPoint {} {v}", t.word()),
        Cmd::Light(l, shine) => format!("{} {}", l.name, shine.word()),
        Cmd::Privacy(on) => format!("privacy screen {}", if *on { "on" } else { "off" }),
        Cmd::FanAllow(on) => format!("fan control {}", if *on { "allowed" } else { "not allowed" }),
        Cmd::FanCurve(c) => format!("the {} fan curve", c.map_or("firmware's", |c| c.name)),
        Cmd::TlpKeep(_) => "TLP's limits file".into(),
        Cmd::TlpRelease => "handing limits back to TLP".into(),
    }
}

/// What was changed in Redpoint, kept in /etc/redpoint/settings.toml. A small TOML subset, read strictly: anything
/// unexpected is skipped, and every value is checked again before it is applied.
#[derive(Clone, Default, Debug, PartialEq)]
struct Saved {
    limits: BTreeMap<String, (u8, u8)>,
    behaviour: BTreeMap<String, String>,
    profile: Option<String>,
    trackpoint: BTreeMap<Tp, u8>,
    lights: BTreeMap<&'static str, String>,
    privacy: bool,
    /// Not applied by `apply`: redpoint-fan.service reads it.
    fan_curve: Option<&'static str>,
}

impl Saved {
    fn load(root: &Path) -> Saved {
        let mut saved = Saved::default();
        let text = fs::read_to_string(root.join(SAVED)).unwrap_or_default();
        let mut section = String::new();
        let (mut starts, mut stops) = (BTreeMap::new(), BTreeMap::new());
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim().trim_matches('"'));
            let battery = section.strip_prefix("battery.").and_then(|b| battery_name(b).ok());
            match (battery, section.as_str(), key) {
                (Some(b), _, "start") => _ = number(value, 100).map(|n| starts.insert(b, n)),
                (Some(b), _, "stop") => _ = number(value, 100).map(|n| stops.insert(b, n)),
                (Some(b), _, "behaviour") => _ = word(value).map(|w| saved.behaviour.insert(b, w)),
                (None, "power", "profile") => saved.profile = word(value).ok(),
                (None, "lights", "privacy-screen") => saved.privacy = value == "on",
                (None, "fan", "curve") => saved.fan_curve = fan::curve(value).map(|c| c.name),
                (None, "lights", key) => {
                    if let Ok((l, shine)) = parse_light(key, value) {
                        saved.lights.insert(l.name, shine.word());
                    }
                }
                (None, "trackpoint", key) => {
                    if let Some(t) = Tp::ALL.into_iter().find(|t| t.file() == key) {
                        _ = number(value, t.max()).map(|n| saved.trackpoint.insert(t, n));
                    }
                }
                _ => {}
            }
        }
        for (b, stop) in stops {
            saved.limits.insert(b.clone(), (starts.get(&b).copied().unwrap_or(0), stop));
        }
        saved
    }

    fn record(&mut self, cmd: &Cmd) {
        match cmd {
            Cmd::Limits { bat, start, end } if (*start, *end) == (0, 100) => _ = self.limits.remove(bat),
            Cmd::Limits { bat, start, end } => _ = self.limits.insert(bat.clone(), (*start, *end)),
            // Force discharge is never kept: starting up with the battery draining on its own would be a surprise.
            Cmd::Behaviour { bat, mode } if mode == "auto" || mode == "force-discharge" => {
                _ = self.behaviour.remove(bat)
            }
            Cmd::Behaviour { bat, mode } => _ = self.behaviour.insert(bat.clone(), mode.clone()),
            Cmd::Profile(name) => self.profile = Some(name.clone()),
            Cmd::TrackPoint(t, v) if *v == t.default() => _ = self.trackpoint.remove(t),
            Cmd::TrackPoint(t, v) => _ = self.trackpoint.insert(*t, *v),
            // Handing a light back to its trigger is its default, so nothing is kept.
            Cmd::Light(l, Shine::Auto) => _ = self.lights.remove(l.name),
            Cmd::Light(l, shine) => _ = self.lights.insert(l.name, shine.word()),
            Cmd::Privacy(on) => self.privacy = *on,
            Cmd::FanCurve(c) => self.fan_curve = c.map(|c| c.name),
            Cmd::FanAllow(false) => self.fan_curve = None,
            Cmd::FanAllow(true) => {}
            Cmd::TlpKeep(_) | Cmd::TlpRelease => {}
        }
    }

    fn commands(&self) -> Vec<Cmd> {
        let limits = self.limits.iter().map(|(b, (s, e))| Cmd::Limits { bat: b.clone(), start: *s, end: *e });
        let behaviour = self.behaviour.iter().map(|(b, m)| Cmd::Behaviour { bat: b.clone(), mode: m.clone() });
        let tp = self.trackpoint.iter().map(|(t, v)| Cmd::TrackPoint(*t, *v));
        let lights =
            self.lights.iter().filter_map(|(name, value)| parse_light(name, value).ok()).map(|(l, s)| Cmd::Light(l, s));
        let privacy = self.privacy.then_some(Cmd::Privacy(true));
        limits
            .chain(behaviour)
            .chain(self.profile.iter().map(|p| Cmd::Profile(p.clone())))
            .chain(tp)
            .chain(lights)
            .chain(privacy)
            .collect()
    }

    fn text(&self) -> String {
        let mut out = String::from(
            "# Redpoint's saved settings. redpoint-apply.service applies them at startup and after sleep.\n\
             # Only settings changed in Redpoint are here. Delete a section to stop applying it.\n",
        );
        let batteries: std::collections::BTreeSet<&String> = self.limits.keys().chain(self.behaviour.keys()).collect();
        for b in batteries {
            out.push_str(&format!("\n[battery.{b}]\n"));
            if let Some((start, stop)) = self.limits.get(b) {
                out.push_str(&format!("start = {start}\nstop = {stop}\n"));
            }
            if let Some(mode) = self.behaviour.get(b) {
                out.push_str(&format!("behaviour = \"{mode}\"\n"));
            }
        }
        if let Some(p) = &self.profile {
            out.push_str(&format!("\n[power]\nprofile = \"{p}\"\n"));
        }
        if !self.lights.is_empty() || self.privacy {
            out.push_str("\n[lights]\n");
            for (name, value) in &self.lights {
                out.push_str(&format!("{name} = \"{value}\"\n"));
            }
            if self.privacy {
                out.push_str("privacy-screen = \"on\"\n");
            }
        }
        if let Some(c) = self.fan_curve {
            out.push_str(&format!("\n[fan]\ncurve = \"{c}\"\n"));
        }
        if !self.trackpoint.is_empty() {
            out.push_str("\n[trackpoint]\n");
            for (t, v) in &self.trackpoint {
                out.push_str(&format!("{} = {v}\n", t.file()));
            }
        }
        out
    }

    /// Writes the file whole and renames it into place. With nothing to keep, the file goes.
    fn save(&self, root: &Path) -> Result<(), String> {
        let path = root.join(SAVED);
        if *self == Saved::default() {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("Could not remove {}: {e}", path.display()))
                }
                _ => Ok(()),
            };
        }
        fs::create_dir_all(root.join(SAVED_DIR)).map_err(|e| format!("Could not make /etc/redpoint: {e}"))?;
        write_new(&path, &self.text())
    }
}

fn parse(args: &[String]) -> Result<Vec<Cmd>, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let cmds: Vec<Cmd> = words.split(|w| *w == "--").map(parse_one).collect::<Result<_, _>>()?;
    if cmds.is_empty() || cmds.len() > 8 {
        return Err("Give between one and eight commands.".into());
    }
    Ok(cmds)
}

fn number(word: &str, max: u8) -> Result<u8, String> {
    // Plain digits only: no signs, spaces or hex.
    if word.is_empty() || word.len() > 3 || !word.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("Not a number from 0 to {max}: {word:?}"));
    }
    word.parse::<u8>().ok().filter(|&n| n <= max).ok_or(format!("Not a number from 0 to {max}: {word:?}"))
}

fn parse_one(words: &[&str]) -> Result<Cmd, String> {
    match words {
        ["set", "battery-limits", bat, start, end] => {
            Ok(Cmd::Limits { bat: battery_name(bat)?, start: number(start, 100)?, end: number(end, 100)? })
        }
        ["set", "charge-behaviour", bat, mode] => Ok(Cmd::Behaviour { bat: battery_name(bat)?, mode: word(mode)? }),
        ["set", "profile", name] => Ok(Cmd::Profile(word(name)?)),
        ["set", "light", name, value] => parse_light(name, value).map(|(l, s)| Cmd::Light(l, s)),
        ["fan", "allow"] => Ok(Cmd::FanAllow(true)),
        ["fan", "disallow"] => Ok(Cmd::FanAllow(false)),
        ["fan", "curve", "off"] => Ok(Cmd::FanCurve(None)),
        ["fan", "curve", name] => {
            fan::curve(name).map(|c| Cmd::FanCurve(Some(c))).ok_or(format!("No fan curve called {name:?}."))
        }
        ["set", "privacy-screen", "on"] => Ok(Cmd::Privacy(true)),
        ["set", "privacy-screen", "off"] => Ok(Cmd::Privacy(false)),
        ["set", "trackpoint", what, value] => {
            let t = Tp::ALL
                .into_iter()
                .find(|t| t.word() == *what)
                .ok_or(format!("No TrackPoint setting called {what:?}."))?;
            Ok(Cmd::TrackPoint(t, number(value, t.max())?))
        }
        ["tlp", "keep", rest @ ..] if !rest.is_empty() && rest.len() % 3 == 0 && rest.len() <= 6 => rest
            .chunks(3)
            .map(|c| Ok((battery_name(c[0])?, number(c[1], 100)?, number(c[2], 100)?)))
            .collect::<Result<_, String>>()
            .map(Cmd::TlpKeep),
        ["tlp", "release"] => Ok(Cmd::TlpRelease),
        _ => Err(format!("Unknown command: {}", words.join(" "))),
    }
}

/// BAT0 to BAT99. Anything else could be a path.
fn battery_name(name: &str) -> Result<String, String> {
    let digits = name.strip_prefix("BAT").unwrap_or("");
    if (1..=2).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
        Ok(name.to_string())
    } else {
        Err(format!("Not a battery name: {name:?}"))
    }
}

/// A choice such as "balanced" or "inhibit-charge": lowercase letters and dashes only.
fn word(w: &str) -> Result<String, String> {
    if !w.is_empty() && w.len() <= 32 && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
        Ok(w.to_string())
    } else {
        Err(format!("Not a valid choice: {w:?}"))
    }
}

fn battery_dir(root: &Path, bat: &str) -> Result<PathBuf, String> {
    let dir = root.join(POWER).join(bat);
    match fs::read_to_string(dir.join("type")) {
        Ok(t) if t.trim() == "Battery" => Ok(dir),
        _ => Err(format!("There is no battery called {bat}.")),
    }
}

fn check_limits(root: &Path, bat: &str, start: u8, end: u8) -> Result<(), String> {
    if start >= end {
        return Err(format!("The start limit ({start}%) must be below the stop limit ({end}%)."));
    }
    if end == 0 || start > 99 {
        return Err("The stop limit must be 1 to 100% and the start limit 0 to 99%.".into());
    }
    let dir = battery_dir(root, bat)?;
    if !dir.join("charge_control_end_threshold").exists() {
        return Err(format!("{bat} has no charge limits."));
    }
    if start != 0 && !dir.join("charge_control_start_threshold").exists() {
        return Err(format!("{bat} only has a stop limit, so the start limit must be 0."));
    }
    Ok(())
}

/// The options in a `[current] other other` file.
fn options(text: &str) -> Vec<String> {
    text.split_whitespace().map(|w| w.trim_matches(|c| c == '[' || c == ']').to_string()).collect()
}

fn check(root: &Path, cmd: &Cmd) -> Result<(), String> {
    match cmd {
        Cmd::FanAllow(_) => {
            if root.join(fan::PROC_FAN).exists() && root.join("etc/modprobe.d").is_dir() {
                Ok(())
            } else {
                Err("This laptop has no ThinkPad fan to control.".into())
            }
        }
        Cmd::FanCurve(Some(_)) => {
            if !fan::control_enabled(root) {
                Err("Fan control is not allowed yet. Allow it in Redpoint, then restart.".into())
            } else if !fan::option_kept(root) {
                Err("Fan control ends at the next restart, so a curve would stop working. Allow it again first.".into())
            } else if fan::cpu_temps(root).is_empty() {
                Err("No CPU temperature can be read, so a fan curve would be unsafe.".into())
            } else {
                Ok(())
            }
        }
        Cmd::FanCurve(None) => Ok(()),
        Cmd::Light(l, shine) => {
            let dir = root.join(LEDS).join(l.led);
            if !dir.join("brightness").is_file() {
                return Err(format!("This laptop has no {}.", l.name));
            }
            let max = fs::read_to_string(dir.join("max_brightness"))
                .ok()
                .and_then(|m| m.trim().parse::<u32>().ok())
                .unwrap_or(1);
            match shine {
                Shine::Level(n) if *n as u32 > max => Err(format!("The {} goes up to {max}.", l.name)),
                _ => Ok(()),
            }
        }
        Cmd::Privacy(_) => match fs::read_to_string(root.join(LCDSHADOW)) {
            Ok(t) if !t.contains("not supported") => Ok(()),
            _ => Err("This laptop has no privacy screen.".into()),
        },
        Cmd::TrackPoint(t, _) => {
            if trackpoint(root)?.join(t.file()).is_file() {
                Ok(())
            } else {
                Err(format!("This TrackPoint has no {} setting.", t.word()))
            }
        }
        Cmd::Limits { bat, start, end } => check_limits(root, bat, *start, *end),
        Cmd::Behaviour { bat, mode } => {
            let text = fs::read_to_string(battery_dir(root, bat)?.join("charge_behaviour"))
                .map_err(|_| format!("{bat} cannot change what it does when plugged in."))?;
            if options(&text).contains(mode) {
                Ok(())
            } else {
                Err(format!("{bat} has no {mode:?} mode. It has: {}.", options(&text).join(", ")))
            }
        }
        Cmd::Profile(name) => {
            let choices = fs::read_to_string(root.join(format!("{PROFILE}_choices")))
                .map_err(|_| "This laptop has no power profiles.".to_string())?;
            if options(&choices).contains(name) {
                Ok(())
            } else {
                Err(format!("There is no {name:?} profile. There are: {}.", options(&choices).join(", ")))
            }
        }
        Cmd::TlpKeep(limits) => {
            if !root.join(TLP_DIR).is_dir() {
                return Err("TLP is not installed (there is no /etc/tlp.d).".into());
            }
            let mut seen = vec![];
            for (bat, start, end) in limits {
                if seen.contains(&bat) {
                    return Err(format!("{bat} is given twice."));
                }
                seen.push(bat);
                check_limits(root, bat, *start, *end)?;
            }
            Ok(())
        }
        Cmd::TlpRelease => Ok(()),
    }
}

/// Writes to a file that must already exist, as sysfs files do. Never creates one.
pub(crate) fn write_existing(path: &Path, value: &str) -> Result<(), String> {
    // Truncating is what `echo value > file` does too; sysfs ignores it.
    OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .and_then(|mut f| f.write_all(value.as_bytes()))
        .map_err(|e| format!("Could not write {value:?} to {}: {e}", path.display()))
}

/// Writes a whole file readable by everyone, through a temporary file, so it is never seen half written.
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

fn apply(root: &Path, cmd: &Cmd) -> Result<(), String> {
    match cmd {
        Cmd::Limits { bat, start, end } => {
            let dir = battery_dir(root, bat)?;
            let (start_file, end_file) =
                (dir.join("charge_control_start_threshold"), dir.join("charge_control_end_threshold"));
            // The firmware refuses a start at or above the current stop, so the order matters.
            let current_end: u8 = fs::read_to_string(&end_file).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(100);
            let has_start = start_file.exists();
            if has_start && *start >= current_end {
                write_existing(&end_file, &end.to_string())?;
                write_existing(&start_file, &start.to_string())
            } else {
                if has_start {
                    write_existing(&start_file, &start.to_string())?;
                }
                write_existing(&end_file, &end.to_string())
            }
        }
        Cmd::Behaviour { bat, mode } => write_existing(&battery_dir(root, bat)?.join("charge_behaviour"), mode),
        Cmd::Profile(name) => write_existing(&root.join(PROFILE), name),
        Cmd::TrackPoint(t, v) => write_existing(&trackpoint(root)?.join(t.file()), &v.to_string()),
        Cmd::Light(l, shine) => {
            let dir = root.join(LEDS).join(l.led);
            let trigger = dir.join("trigger");
            match shine {
                Shine::Auto => write_existing(&trigger, l.auto.unwrap_or("none")),
                Shine::Blink => {
                    // thinkpad_acpi blinks in hardware through the timer trigger, whose module may not be loaded yet.
                    let has_timer = |t: &Path| {
                        fs::read_to_string(t)
                            .unwrap_or_default()
                            .split_whitespace()
                            .any(|w| w.trim_matches(|c| c == '[' || c == ']') == "timer")
                    };
                    if !has_timer(&trigger) && root == Path::new("/") {
                        let _ = Command::new(MODPROBE).arg("ledtrig-timer").env_clear().status();
                    }
                    if !has_timer(&trigger) {
                        return Err(format!("The {} cannot blink here: the timer trigger is missing.", l.name));
                    }
                    write_existing(&trigger, "timer")
                }
                Shine::Level(_) | Shine::On => {
                    // A trigger would take the light straight back, so it goes first.
                    if trigger.exists() {
                        write_existing(&trigger, "none")?;
                    }
                    let max = fs::read_to_string(dir.join("max_brightness"))
                        .ok()
                        .and_then(|m| m.trim().parse::<u32>().ok())
                        .unwrap_or(1);
                    let level = if let Shine::Level(n) = shine { (*n as u32).min(max) } else { max };
                    write_existing(&dir.join("brightness"), &level.to_string())
                }
            }
        }
        Cmd::Privacy(on) => write_existing(&root.join(LCDSHADOW), if *on { "1" } else { "0" }),
        Cmd::FanAllow(true) => write_new(
            &root.join(fan::MODPROBE_CONF),
            "# Written by Redpoint so it may control the fan. Takes effect after a restart.\n\
             # Turn fan control off in Redpoint to remove it, or delete this file and restart.\n\
             options thinkpad_acpi fan_control=1\n",
        ),
        Cmd::FanAllow(false) => {
            if fan::control_enabled(root) {
                let _ = fan::auto(root);
            }
            match fs::remove_file(root.join(fan::MODPROBE_CONF)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("Could not remove the fan option: {e}"))
                }
                _ => Ok(()),
            }
        }
        // Turning a curve on is done by the service once the curve is saved. Off hands the fan back now.
        Cmd::FanCurve(Some(_)) => Ok(()),
        Cmd::FanCurve(None) => {
            if fan::control_enabled(root) {
                fan::auto(root)
            } else {
                Ok(())
            }
        }
        Cmd::TlpKeep(limits) => {
            let mut text = String::from(
                "# Written by Redpoint so TLP sets the same battery charge limits.\n\
                 # Choose \"Let TLP manage\" in Redpoint to remove it, or delete this file.\n",
            );
            for (bat, start, end) in limits {
                text.push_str(&format!("START_CHARGE_THRESH_{bat}={start}\nSTOP_CHARGE_THRESH_{bat}={end}\n"));
            }
            write_new(&root.join(DROPIN), &text)
        }
        Cmd::TlpRelease => {
            let path = root.join(DROPIN);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Could not remove {}: {e}", path.display())),
            }
            // Let TLP put its own limits back now rather than at the next boot. Only on the real machine.
            if root == Path::new("/") && Path::new(TLP).exists() {
                let _ = Command::new(TLP).arg("setcharge").env_clear().status();
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of a fake machine from tests/fixtures that the test may write to.
    struct Machine(PathBuf);

    impl Machine {
        fn new(name: &str) -> Machine {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "redpoint-helper-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name), &dir);
            Machine(dir)
        }
        fn read(&self, rel: &str) -> String {
            fs::read_to_string(self.0.join(rel)).unwrap().trim().to_string()
        }
        fn run(&self, line: &str) -> Result<(), String> {
            run(&self.0, &line.split_whitespace().map(String::from).collect::<Vec<_>>())
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let dest = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &dest);
            } else {
                fs::copy(e.path(), dest).unwrap();
            }
        }
    }

    const BAT0: &str = "sys/class/power_supply/BAT0";

    #[test]
    fn sets_limits() {
        let m = Machine::new("t14-gen2i");
        m.run("set battery-limits BAT0 75 80").unwrap();
        assert_eq!(m.read(&format!("{BAT0}/charge_control_start_threshold")), "75");
        assert_eq!(m.read(&format!("{BAT0}/charge_control_end_threshold")), "80");
    }

    #[test]
    fn writes_the_stop_first_when_the_start_would_pass_it() {
        let m = Machine::new("two-batteries");
        // BAT0 is at 40/80. A start of 85 is refused by the firmware while the stop is still 80.
        m.run("set battery-limits BAT0 85 90").unwrap();
        assert_eq!(m.read(&format!("{BAT0}/charge_control_start_threshold")), "85");
        assert_eq!(m.read(&format!("{BAT0}/charge_control_end_threshold")), "90");
    }

    #[test]
    fn refuses_bad_limits() {
        let m = Machine::new("t14-gen2i");
        for bad in [
            "set battery-limits BAT0 80 80",
            "set battery-limits BAT0 90 80",
            "set battery-limits BAT0 0 101",
            "set battery-limits BAT0 -1 80",
            "set battery-limits BAT0 +5 80",
            "set battery-limits BAT0 0x10 80",
            "set battery-limits BAT0 0 0",
            "set battery-limits BAT0 75",
            "set battery-limits BAT1 75 80",
            "set battery-limits BAT 75 80",
            "set battery-limits ../../../etc 75 80",
            "set battery-limits BAT0/../BAT0 75 80",
            "set battery-limits AC 75 80",
        ] {
            assert!(m.run(bad).is_err(), "should refuse: {bad}");
        }
        assert_eq!(m.read(&format!("{BAT0}/charge_control_end_threshold")), "100", "nothing was written");
    }

    #[test]
    fn stop_only_batteries_need_start_zero() {
        let m = Machine::new("no-trackpoint");
        assert!(m.run("set battery-limits BAT0 40 80").is_err());
        m.run("set battery-limits BAT0 0 80").unwrap();
        assert_eq!(m.read(&format!("{BAT0}/charge_control_end_threshold")), "80");
    }

    #[test]
    fn behaviour_must_be_offered() {
        let m = Machine::new("t14-gen2i");
        m.run("set charge-behaviour BAT0 inhibit-charge").unwrap();
        assert_eq!(m.read(&format!("{BAT0}/charge_behaviour")), "inhibit-charge");
        assert!(m.run("set charge-behaviour BAT0 explode").is_err());
        assert!(m.run("set charge-behaviour BAT0 Auto").is_err());
        assert!(m.run("set charge-behaviour BAT0 auto;reboot").is_err());
        let two = Machine::new("two-batteries");
        assert!(two.run("set charge-behaviour BAT0 auto").is_err(), "BAT0 there has no charge_behaviour");
        assert!(
            two.run("set charge-behaviour BAT1 force-discharge").is_err(),
            "BAT1 only offers auto and inhibit-charge"
        );
    }

    #[test]
    fn profile_must_be_in_the_choices() {
        let m = Machine::new("t14-gen2i");
        m.run("set profile performance").unwrap();
        assert_eq!(m.read("sys/firmware/acpi/platform_profile"), "performance");
        for bad in ["set profile turbo", "set profile balanced-performance", "set profile ../x", "set profile"] {
            assert!(m.run(bad).is_err(), "should refuse: {bad}");
        }
        assert!(Machine::new("two-batteries").run("set profile balanced").is_err(), "no platform_profile there");
    }

    #[test]
    fn one_bad_command_stops_them_all() {
        let m = Machine::new("t14-gen2i");
        assert!(m.run("set profile performance -- set battery-limits BAT0 90 10").is_err());
        assert_eq!(m.read("sys/firmware/acpi/platform_profile"), "balanced", "the good one did not run either");
        assert!(m.run("set profile performance --").is_err(), "an empty command is refused");
        let many = ["set profile balanced"; 9].join(" -- ");
        assert!(m.run(&many).is_err());
    }

    #[test]
    fn tlp_dropin() {
        let m = Machine::new("two-batteries");
        m.run("set battery-limits BAT0 75 80 -- tlp keep BAT0 75 80 BAT1 40 60").unwrap();
        let text = m.read(DROPIN);
        assert!(text.contains("START_CHARGE_THRESH_BAT0=75\nSTOP_CHARGE_THRESH_BAT0=80"));
        assert!(text.contains("START_CHARGE_THRESH_BAT1=40\nSTOP_CHARGE_THRESH_BAT1=60"));
        assert!(m.read("etc/tlp.conf").contains("START_CHARGE_THRESH_BAT0=40"), "tlp.conf itself is never touched");
        m.run("tlp release").unwrap();
        assert!(!m.0.join(DROPIN).exists());
        m.run("tlp release").unwrap();
    }

    #[test]
    fn tlp_dropin_refusals() {
        assert!(Machine::new("t14-gen2i").run("tlp keep BAT0 75 80").is_err(), "no /etc/tlp.d without TLP");
        let m = Machine::new("two-batteries");
        for bad in [
            "tlp keep",
            "tlp keep BAT0 75",
            "tlp keep BAT0 80 75",
            "tlp keep BAT0 75 80 BAT0 70 80",
            "tlp keep BAT7 75 80",
            "tlp nuke",
        ] {
            assert!(m.run(bad).is_err(), "should refuse: {bad}");
        }
    }

    fn wipe_limits(m: &Machine) {
        // What a restart does to the limits on laptops that forget them.
        fs::write(m.0.join(format!("{BAT0}/charge_control_start_threshold")), "0").unwrap();
        fs::write(m.0.join(format!("{BAT0}/charge_control_end_threshold")), "100").unwrap();
    }

    #[test]
    fn saves_and_applies_after_a_restart() {
        let m = Machine::new("t14-gen2i");
        m.run("set battery-limits BAT0 75 80 -- set charge-behaviour BAT0 inhibit-charge -- set profile low-power")
            .unwrap();
        let saved = m.read(SAVED);
        assert!(saved.contains("[battery.BAT0]\nstart = 75\nstop = 80\nbehaviour = \"inhibit-charge\""), "{saved}");
        assert!(saved.contains("[power]\nprofile = \"low-power\""));
        wipe_limits(&m);
        fs::write(m.0.join(format!("{BAT0}/charge_behaviour")), "[auto] inhibit-charge force-discharge").unwrap();
        m.run("apply").unwrap();
        assert_eq!(m.read(&format!("{BAT0}/charge_control_start_threshold")), "75");
        assert_eq!(m.read(&format!("{BAT0}/charge_control_end_threshold")), "80");
        assert_eq!(m.read(&format!("{BAT0}/charge_behaviour")), "inhibit-charge");
    }

    #[test]
    fn only_changed_settings_are_kept() {
        let m = Machine::new("t14-gen2i");
        m.run("set battery-limits BAT0 75 80").unwrap();
        m.run("set battery-limits BAT0 0 100").unwrap();
        assert!(!m.0.join(SAVED).exists(), "back to the default, so nothing is kept");
        m.run("set charge-behaviour BAT0 force-discharge").unwrap();
        assert!(!m.0.join(SAVED).exists(), "force discharge is never kept");
        m.run("apply").unwrap();
    }

    #[test]
    fn a_refused_change_saves_nothing() {
        let m = Machine::new("t14-gen2i");
        assert!(m.run("set battery-limits BAT0 90 80").is_err());
        assert!(!m.0.join(SAVED).exists());
    }

    #[test]
    fn apply_skips_what_no_longer_fits() {
        let m = Machine::new("t14-gen2i");
        fs::create_dir_all(m.0.join(SAVED_DIR)).unwrap();
        fs::write(
            m.0.join(SAVED),
            "[battery.BAT9]\nstart = 75\nstop = 80\n\n[battery.BAT0]\nstart = 70\nstop = 85\nbehaviour = \"rm -rf\"\n\n\
             [battery.../../x]\nstop = 50\n\n[power]\nprofile = \"turbo\"\nnonsense\n",
        )
        .unwrap();
        let e = m.run("apply").unwrap_err();
        assert!(e.contains("BAT9") && e.contains("turbo"), "{e}");
        assert_eq!(m.read(&format!("{BAT0}/charge_control_start_threshold")), "70", "the good one still applies");
        assert_eq!(
            m.read(&format!("{BAT0}/charge_behaviour")),
            "[auto] inhibit-charge force-discharge",
            "a bad word is dropped"
        );
    }

    #[test]
    fn forget() {
        let m = Machine::new("t14-gen2i");
        m.run("set battery-limits BAT0 75 80").unwrap();
        m.run("forget").unwrap();
        assert!(!m.0.join(SAVED).exists());
        m.run("forget").unwrap();
        assert!(m.run("apply extra").is_err() && m.run("forget -- apply").is_err());
    }

    const TP: &str = "sys/bus/serio/devices/serio2";

    #[test]
    fn trackpoint() {
        let m = Machine::new("t14-gen2i");
        m.run("set trackpoint sensitivity 180 -- set trackpoint press-to-select 1").unwrap();
        assert_eq!(m.read(&format!("{TP}/sensitivity")), "180");
        assert_eq!(m.read(&format!("{TP}/press_to_select")), "1");
        assert!(m.read("sys/bus/serio/devices/serio1/rate") == "100", "serio1 is not the TrackPoint and is left alone");
        assert!(m.read(SAVED).contains("[trackpoint]\nsensitivity = 180\npress_to_select = 1"));
        fs::write(m.0.join(format!("{TP}/sensitivity")), "128").unwrap();
        m.run("apply").unwrap();
        assert_eq!(m.read(&format!("{TP}/sensitivity")), "180");
        m.run("set trackpoint sensitivity 128 -- set trackpoint press-to-select 0").unwrap();
        assert!(!m.0.join(SAVED).exists(), "back at the driver's defaults, nothing is kept");
    }

    #[test]
    fn trackpoint_refusals() {
        let m = Machine::new("t14-gen2i");
        for bad in [
            "set trackpoint sensitivity 256",
            "set trackpoint sensitivity -1",
            "set trackpoint press-to-select 2",
            "set trackpoint speed 100",
            "set trackpoint rate 100",
            "set trackpoint resolution 200",
            "set trackpoint ../../x 1",
            "set trackpoint sensitivity",
        ] {
            assert!(m.run(bad).is_err(), "should refuse: {bad}");
        }
        assert!(Machine::new("no-trackpoint").run("set trackpoint sensitivity 100").is_err());
        let x1 = Machine::new("privacy-screen");
        x1.run("set trackpoint speed 120").unwrap();
        assert_eq!(x1.read(&format!("{TP}/speed")), "120", "this one has speed");
    }

    #[test]
    fn lights() {
        let m = Machine::new("t14-gen2i");
        let led = |name: &str, f: &str| m.read(&format!("{LEDS}/{name}/{f}"));
        fs::write(m.0.join(format!("{LEDS}/platform::mute/trigger")), "audio-mute").unwrap();
        fs::write(m.0.join(format!("{LEDS}/tpacpi::lid_logo_dot/trigger")), "[none] timer").unwrap();
        m.run("set light kbd-backlight 2 -- set light lid-logo blink -- set light mute-light on").unwrap();
        assert_eq!(led("tpacpi::kbd_backlight", "brightness"), "2");
        assert_eq!(led("tpacpi::lid_logo_dot", "trigger"), "timer");
        assert_eq!(
            (led("platform::mute", "trigger").as_str(), led("platform::mute", "brightness").as_str()),
            ("none", "1")
        );
        assert!(m.read(SAVED).contains("[lights]\nkbd-backlight = \"2\"\nlid-logo = \"blink\"\nmute-light = \"on\""));
        m.run("set light mute-light auto").unwrap();
        assert_eq!(led("platform::mute", "trigger"), "audio-mute", "handed back to the sound settings");
        assert!(!m.read(SAVED).contains("mute-light"));
        m.run("set light lid-logo on").unwrap();
        assert_eq!(led("tpacpi::lid_logo_dot", "brightness"), "255", "on means the LED's max");
    }

    #[test]
    fn light_refusals() {
        let m = Machine::new("t14-gen2i");
        for bad in [
            "set light kbd-backlight 3",
            "set light kbd-backlight blink",
            "set light lid-logo 128",
            "set light lid-logo auto",
            "set light thinklight blink",
            "set light input3::capslock on",
            "set light ../../../x on",
            "set light tpacpi::lid_logo_dot on",
            "set privacy-screen on",
            "set privacy-screen 1",
        ] {
            assert!(m.run(bad).is_err(), "should refuse: {bad}");
        }
        assert!(m.run("set light lid-logo blink").is_err(), "no timer trigger in this fake machine");
        assert!(Machine::new("no-trackpoint").run("set light kbd-backlight 1").is_err(), "no keyboard light there");
    }

    #[test]
    fn privacy_screen() {
        let m = Machine::new("privacy-screen");
        m.run("set privacy-screen off").unwrap();
        assert_eq!(m.read(LCDSHADOW), "0");
        assert!(!m.0.join(SAVED).exists(), "off is the default");
        m.run("set privacy-screen on").unwrap();
        assert!(m.read(SAVED).contains("privacy-screen = \"on\""));
        fs::write(m.0.join(LCDSHADOW), "status:\t\t0\n").unwrap();
        m.run("apply").unwrap();
        assert_eq!(m.read(LCDSHADOW), "1");
    }

    #[test]
    fn fan_needs_permission_first() {
        let m = Machine::new("t14-gen2i");
        fs::create_dir_all(m.0.join("etc/modprobe.d")).unwrap();
        assert!(m.run("fan curve balanced").is_err(), "fan_control is N here");
        m.run("fan allow").unwrap();
        assert!(m.read(fan::MODPROBE_CONF).ends_with("options thinkpad_acpi fan_control=1"));
        m.run("fan disallow").unwrap();
        assert!(!m.0.join(fan::MODPROBE_CONF).exists());
        assert!(m.run("fan curve turbo").is_err() && m.run("fan curve").is_err() && m.run("fan level 7").is_err());
    }

    #[test]
    fn fan_curve_is_saved_not_applied() {
        let m = Machine::new("two-batteries");
        // fan_control is Y in this fake machine. Without the option kept for the next restart, no curve.
        fs::create_dir_all(m.0.join("etc/modprobe.d")).unwrap();
        assert!(m.run("fan curve quiet").unwrap_err().contains("next restart"));
        m.run("fan allow").unwrap();
        m.run("fan curve quiet").unwrap();
        assert!(m.read(SAVED).contains("[fan]\ncurve = \"quiet\""));
        let fan = m.read(fan::PROC_FAN);
        m.run("apply").unwrap();
        assert_eq!(m.read(fan::PROC_FAN), fan, "apply leaves the fan to redpoint-fan.service");
        m.run("fan curve off").unwrap();
        assert_eq!(m.read(fan::PROC_FAN), "level auto", "off hands the fan back at once");
        assert!(!m.0.join(SAVED).exists());
    }

    #[test]
    fn reset_puts_everything_back() {
        let m = Machine::new("t14-gen2i");
        fs::create_dir_all(m.0.join("etc/modprobe.d")).unwrap();
        m.run("set battery-limits BAT0 75 80 -- set charge-behaviour BAT0 inhibit-charge -- set trackpoint sensitivity 200").unwrap();
        m.run("set light kbd-backlight 2 -- fan allow").unwrap();
        // Real sysfs keeps listing every mode; the fake file only holds what was written.
        fs::write(m.0.join(format!("{BAT0}/charge_behaviour")), "auto [inhibit-charge] force-discharge").unwrap();
        m.run("reset").unwrap();
        assert_eq!(m.read(&format!("{BAT0}/charge_control_start_threshold")), "0");
        assert_eq!(m.read(&format!("{BAT0}/charge_control_end_threshold")), "100");
        assert_eq!(m.read(&format!("{BAT0}/charge_behaviour")), "auto");
        assert_eq!(m.read(&format!("{TP}/sensitivity")), "128");
        assert_eq!(m.read(&format!("{LEDS}/tpacpi::kbd_backlight/brightness")), "0");
        assert!(!m.0.join(fan::MODPROBE_CONF).exists());
        assert!(!m.0.join(SAVED).exists());
        m.run("reset").unwrap();
    }

    #[test]
    fn unknown_commands() {
        let m = Machine::new("t14-gen2i");
        for bad in ["", "set", "write /etc/shadow x", "set mouse sensitivity 180", "SET profile balanced"] {
            assert!(m.run(bad).is_err(), "should refuse: {bad:?}");
        }
    }
}
