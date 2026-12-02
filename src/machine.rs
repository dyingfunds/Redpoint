//! What the laptop has and what it reads right now. Only reading; nothing here needs root.
//! Each feature is `None` (or empty) when its file is missing, so the window shows only what exists.

use crate::sys::{file_name, proc_field, Choice, Root};

const BATTERIES: &str = "/sys/class/power_supply";
const HWMON: &str = "/sys/class/hwmon";
const PROFILE: &str = "/sys/firmware/acpi/platform_profile";
const SERIO: &str = "/sys/bus/serio/devices";
const LEDS: &str = "/sys/class/leds";
const FAN: &str = "/proc/acpi/ibm/fan";
const FAN_CONTROL: &str = "/sys/module/thinkpad_acpi/parameters/fan_control";
const LCDSHADOW: &str = "/proc/acpi/ibm/lcdshadow";

/// LEDs worth offering, with the names shown for them.
pub const KNOWN_LEDS: [(&str, &str); 6] = [
    ("tpacpi::kbd_backlight", "Keyboard backlight"),
    ("tpacpi::lid_logo_dot", "Lid logo dot"),
    ("platform::mute", "Mute light"),
    ("platform::micmute", "Mic mute light"),
    ("tpacpi::power", "Power button light"),
    ("tpacpi::thinklight", "ThinkLight"),
];

#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub model: Model,
    pub batteries: Vec<Battery>,
    pub profile: Option<Choice>,
    pub temps: Vec<Sensor>,
    pub fan: Option<Fan>,
    pub trackpoint: Option<TrackPoint>,
    pub leds: Vec<Led>,
    /// `Some(on)` only when the laptop has a privacy screen.
    pub privacy_screen: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub vendor: String,
    /// "ThinkPad T14 Gen 2i".
    pub name: String,
    /// Lenovo's machine type, such as "20W000Q4US".
    pub machine_type: String,
    /// The thinkpad_acpi driver is loaded.
    pub thinkpad: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Battery {
    /// "BAT0".
    pub name: String,
    pub status: Option<String>,
    pub percent: Option<i64>,
    /// Watt-hours now, when full, and when new.
    pub now_wh: Option<f64>,
    pub full_wh: Option<f64>,
    pub design_wh: Option<f64>,
    /// Watts going in or out, always positive. See `status` for which way.
    pub watts: Option<f64>,
    pub volts: Option<f64>,
    pub cycles: Option<i64>,
    pub start_limit: Option<i64>,
    pub end_limit: Option<i64>,
    pub behaviour: Option<Choice>,
    pub maker: Option<String>,
    pub model: Option<String>,
    pub chemistry: Option<String>,
}

impl Battery {
    /// How much it holds compared with new, in percent.
    pub fn health(&self) -> Option<f64> {
        match (self.full_wh, self.design_wh) {
            (Some(full), Some(design)) if design > 0.0 => Some(full / design * 100.0),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    /// The hwmon `name`, such as "coretemp".
    pub chip: String,
    pub label: String,
    pub celsius: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Fan {
    pub rpm: Option<i64>,
    /// "auto", "0" to "7", "full-speed" or "disengaged".
    pub level: Option<String>,
    /// thinkpad_acpi was loaded with `fan_control=1`.
    pub control_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TrackPoint {
    /// The serio folder, such as "serio2". It changes between models, so it is found, never assumed.
    pub device: String,
    pub sensitivity: Option<i64>,
    pub speed: Option<i64>,
    pub press_to_select: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct Led {
    pub id: String,
    pub label: &'static str,
    pub brightness: i64,
    pub max: i64,
    /// The kernel trigger driving it, such as "audio-mute", or None for "none".
    pub trigger: Option<String>,
}

impl Machine {
    pub fn read(root: &Root) -> Machine {
        Machine {
            model: read_model(root),
            batteries: read_batteries(root),
            profile: read_profile(root),
            temps: read_temps(root),
            fan: read_fan(root),
            trackpoint: read_trackpoint(root),
            leds: read_leds(root),
            privacy_screen: read_privacy_screen(root),
        }
    }

    /// The hottest CPU sensor, for the fan's hard limit later and the summary now.
    pub fn cpu_celsius(&self) -> Option<f64> {
        let cpu = |s: &&Sensor| s.chip == "coretemp" || s.chip == "k10temp" || s.label == "CPU (ThinkPad)";
        self.temps.iter().filter(cpu).map(|s| s.celsius).reduce(f64::max)
    }
}

fn read_model(root: &Root) -> Model {
    let dmi = |f: &str| root.read(&format!("/sys/class/dmi/id/{f}")).unwrap_or_default();
    Model {
        vendor: dmi("sys_vendor"),
        name: dmi("product_version"),
        machine_type: dmi("product_name"),
        thinkpad: root.exists("/sys/devices/platform/thinkpad_acpi") || root.exists("/proc/acpi/ibm"),
    }
}

fn read_batteries(root: &Root) -> Vec<Battery> {
    root.list(BATTERIES)
        .into_iter()
        .filter(|name| root.read(&format!("{BATTERIES}/{name}/type")).as_deref() == Some("Battery"))
        .map(|name| read_battery(root, name))
        .collect()
}

fn read_battery(root: &Root, name: String) -> Battery {
    let dir = format!("{BATTERIES}/{name}");
    let int = |f: &str| root.int(&format!("{dir}/{f}"));
    let text = |f: &str| root.read(&format!("{dir}/{f}")).filter(|s| !s.is_empty());
    let micro = |f: &str| int(f).map(|v| v as f64 / 1e6);
    let volts = micro("voltage_now");
    // Some batteries count charge (µAh) instead of energy (µWh). Times the design voltage it is the same thing.
    let design_volts = micro("voltage_min_design").or(volts);
    let energy = |e: &str, c: &str| micro(e).or_else(|| Some(micro(c)? * design_volts?));
    let watts = micro("power_now").or_else(|| Some(micro("current_now")? * volts?)).map(f64::abs);
    Battery {
        status: text("status"),
        percent: int("capacity"),
        now_wh: energy("energy_now", "charge_now"),
        full_wh: energy("energy_full", "charge_full"),
        design_wh: energy("energy_full_design", "charge_full_design"),
        watts,
        volts,
        cycles: int("cycle_count").filter(|&c| c > 0),
        start_limit: int("charge_control_start_threshold"),
        end_limit: int("charge_control_end_threshold"),
        behaviour: text("charge_behaviour").and_then(|t| Choice::bracketed(&t)),
        maker: text("manufacturer"),
        model: text("model_name"),
        chemistry: text("technology"),
        name,
    }
}

fn read_profile(root: &Root) -> Option<Choice> {
    let current = root.read(PROFILE)?;
    let options = root.read(&format!("{PROFILE}_choices"))?.split_whitespace().map(String::from).collect();
    Some(Choice { current, options })
}

fn read_temps(root: &Root) -> Vec<Sensor> {
    let mut sensors = Vec::new();
    for dir in root.list(HWMON) {
        let dir = format!("{HWMON}/{dir}");
        let Some(chip) = root.read(&format!("{dir}/name")) else { continue };
        let mut inputs: Vec<u32> = root
            .list(&dir)
            .iter()
            .filter_map(|f| f.strip_prefix("temp")?.strip_suffix("_input")?.parse().ok())
            .collect();
        inputs.sort();
        for n in inputs {
            // Unfitted sensors fail to read or read 0. Neither is a temperature.
            let Some(milli) = root.int(&format!("{dir}/temp{n}_input")).filter(|&m| m > 0) else { continue };
            let label = root.read(&format!("{dir}/temp{n}_label")).filter(|l| !l.is_empty());
            let label = friendly(&chip, n, label.as_deref());
            sensors.push(Sensor { chip: chip.clone(), label, celsius: milli as f64 / 1000.0 });
        }
    }
    sensors
}

/// A sensor name people can read: "CPU core 2" rather than coretemp's "Core 2".
fn friendly(chip: &str, n: u32, label: Option<&str>) -> String {
    let numbered = |base: &str| if n == 1 { base.to_string() } else { format!("{base} {n}") };
    match (chip, label) {
        ("coretemp", Some(l)) if l.starts_with("Package") => "CPU".to_string(),
        ("coretemp", Some(l)) => format!("CPU {}", l.to_lowercase()),
        ("k10temp", Some("Tctl" | "Tdie")) => "CPU".to_string(),
        ("nvme", Some("Composite")) | ("nvme", None) => "SSD".to_string(),
        ("nvme", Some(l)) => format!("SSD {}", l.to_lowercase()),
        ("thinkpad", Some(l)) => format!("{l} (ThinkPad)"),
        ("thinkpad", None) => format!("ThinkPad sensor {n}"),
        (c, None) if c.starts_with("iwlwifi") => numbered("Wi-Fi"),
        ("acpitz", None) => numbered("ACPI zone"),
        (_, Some(l)) => l.to_string(),
        (c, None) => numbered(c),
    }
}

/// The hwmon folder whose `name` is this. hwmon numbers change between boots, so this is the only safe way.
fn hwmon_named(root: &Root, name: &str) -> Option<String> {
    root.list(HWMON)
        .into_iter()
        .map(|d| format!("{HWMON}/{d}"))
        .find(|d| root.read(&format!("{d}/name")).as_deref() == Some(name))
}

fn read_fan(root: &Root) -> Option<Fan> {
    let proc = root.read(FAN);
    let hwmon = hwmon_named(root, "thinkpad").filter(|d| root.exists(&format!("{d}/fan1_input")));
    if proc.is_none() && hwmon.is_none() {
        return None;
    }
    let rpm = hwmon
        .and_then(|d| root.int(&format!("{d}/fan1_input")))
        .or_else(|| proc_field(proc.as_deref()?, "speed")?.parse().ok());
    Some(Fan {
        rpm,
        level: proc.as_deref().and_then(|p| proc_field(p, "level")),
        control_enabled: matches!(root.read(FAN_CONTROL).as_deref(), Some("Y" | "1")),
    })
}

fn read_trackpoint(root: &Root) -> Option<TrackPoint> {
    let dir = root.list(SERIO).into_iter().find(|d| root.exists(&format!("{SERIO}/{d}/sensitivity")))?;
    let int = |f: &str| root.int(&format!("{SERIO}/{dir}/{f}"));
    Some(TrackPoint {
        sensitivity: int("sensitivity"),
        speed: int("speed"),
        press_to_select: int("press_to_select").map(|v| v != 0),
        device: file_name(&root.path(&format!("{SERIO}/{dir}"))),
    })
}

fn read_leds(root: &Root) -> Vec<Led> {
    KNOWN_LEDS
        .iter()
        .filter_map(|&(id, label)| {
            let int = |f: &str| root.int(&format!("{LEDS}/{id}/{f}"));
            let trigger = root
                .read(&format!("{LEDS}/{id}/trigger"))
                .and_then(|t| Choice::bracketed(&t))
                .map(|c| c.current)
                .filter(|c| c != "none");
            Some(Led {
                id: id.to_string(),
                label,
                brightness: int("brightness")?,
                max: int("max_brightness")?,
                trigger,
            })
        })
        .collect()
}

fn read_privacy_screen(root: &Root) -> Option<bool> {
    let status = proc_field(&root.read(LCDSHADOW)?, "status")?;
    match status.as_str() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}
