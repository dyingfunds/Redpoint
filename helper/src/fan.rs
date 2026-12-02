//! Fan control: the riskiest part of Redpoint, so it is kept small and separate.
//!
//! Safety rules, all enforced here:
//! - Nothing happens unless thinkpad_acpi was loaded with fan_control=1, which the person turns on themselves.
//! - The curve runs in redpoint-fan.service, never in the window.
//! - The driver's watchdog is set to 10 s and fed every 2 s, so if this stops for any reason the firmware takes the
//!   fan back. Stopping the service also writes `level auto` (ExecStopPost).
//! - At 90 °C or more on any CPU sensor the fan goes to full speed, whatever the curve says.
//! - If no CPU temperature can be read, the fan goes back to the firmware and the loop stops.

use std::fs;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

pub const PROC_FAN: &str = "proc/acpi/ibm/fan";
pub const FAN_CONTROL: &str = "sys/module/thinkpad_acpi/parameters/fan_control";
pub const MODPROBE_CONF: &str = "etc/modprobe.d/redpoint-thinkpad.conf";
const HWMON: &str = "sys/class/hwmon";

/// Always full speed at or above this, in °C.
pub const HARD_LIMIT: f64 = 90.0;
/// How far a temperature must fall below a step before the fan slows down, so it does not hunt up and down.
const HYSTERESIS: f64 = 3.0;
const WATCHDOG_SECS: u32 = 10;
const EVERY: Duration = Duration::from_secs(2);

/// What to ask of the fan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Speed(u8),
    FullSpeed,
    /// The firmware decides.
    Auto,
}

impl Level {
    fn command(self) -> String {
        match self {
            Level::Speed(n) => format!("level {n}"),
            Level::FullSpeed => "level full-speed".into(),
            Level::Auto => "level auto".into(),
        }
    }
}

/// A curve: from each temperature up, the fan runs at least at that level. Below the first step, level 0 (off).
#[derive(Debug, PartialEq)]
pub struct Curve {
    pub name: &'static str,
    pub steps: &'static [(f64, u8)],
}

pub const CURVES: [Curve; 3] = [
    Curve { name: "quiet", steps: &[(55.0, 1), (62.0, 2), (68.0, 3), (74.0, 4), (80.0, 5), (85.0, 7)] },
    Curve { name: "balanced", steps: &[(48.0, 1), (55.0, 2), (60.0, 3), (66.0, 4), (72.0, 5), (78.0, 6), (84.0, 7)] },
    Curve { name: "cool", steps: &[(0.0, 1), (45.0, 2), (50.0, 3), (56.0, 4), (62.0, 5), (68.0, 6), (74.0, 7)] },
];

pub fn curve(name: &str) -> Option<&'static Curve> {
    CURVES.iter().find(|c| c.name == name)
}

/// The level for the hottest CPU sensor, given the level the fan is at now (for hysteresis).
pub fn decide(curve: &Curve, temps: &[f64], now: Option<u8>) -> Level {
    let Some(hottest) = temps.iter().copied().filter(|t| t.is_finite() && *t > 0.0).reduce(f64::max) else {
        return Level::Auto;
    };
    if hottest >= HARD_LIMIT {
        return Level::FullSpeed;
    }
    let level_at = |t: f64| curve.steps.iter().filter(|(from, _)| t >= *from).map(|(_, l)| *l).max().unwrap_or(0);
    let up = level_at(hottest);
    Level::Speed(match now {
        // Speeding up is immediate; slowing down waits until it is clearly cooler.
        Some(current) if up < current => level_at(hottest + HYSTERESIS).min(current),
        _ => up,
    })
}

/// Every CPU temperature, in °C: coretemp and k10temp, and thinkpad's sensor labelled CPU.
pub fn cpu_temps(root: &Path) -> Vec<f64> {
    let mut temps = vec![];
    let Ok(dirs) = fs::read_dir(root.join(HWMON)) else { return temps };
    for dir in dirs.flatten().map(|e| e.path()) {
        let name = fs::read_to_string(dir.join("name")).unwrap_or_default();
        let name = name.trim();
        let Ok(files) = fs::read_dir(&dir) else { continue };
        for f in files.flatten().filter_map(|e| e.file_name().into_string().ok()) {
            let Some(n) = f.strip_prefix("temp").and_then(|f| f.strip_suffix("_input")) else { continue };
            let label = fs::read_to_string(dir.join(format!("temp{n}_label"))).unwrap_or_default();
            if !(name == "coretemp" || name == "k10temp" || (name == "thinkpad" && label.trim() == "CPU")) {
                continue;
            }
            if let Some(milli) = fs::read_to_string(dir.join(&f)).ok().and_then(|t| t.trim().parse::<i64>().ok()) {
                temps.push(milli as f64 / 1000.0);
            }
        }
    }
    temps
}

/// fan_control=1 will still be set after the next restart: Redpoint's own option file, or any other line in
/// /etc/modprobe.d that sets it. Without one, fan control ends at the next restart.
pub fn option_kept(root: &Path) -> bool {
    let Ok(files) = fs::read_dir(root.join("etc/modprobe.d")) else { return false };
    files.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".conf")).any(|e| {
        fs::read_to_string(e.path()).unwrap_or_default().lines().map(str::trim).any(|l| {
            !l.starts_with('#')
                && l.split_whitespace().take(2).eq(["options", "thinkpad_acpi"])
                && l.contains("fan_control=1")
        })
    })
}

/// thinkpad_acpi allows fan commands only when loaded with fan_control=1.
pub fn control_enabled(root: &Path) -> bool {
    matches!(fs::read_to_string(root.join(FAN_CONTROL)).as_deref().map(str::trim), Ok("Y" | "1"))
}

fn write(root: &Path, command: &str) -> Result<(), String> {
    crate::write_existing(&root.join(PROC_FAN), command)
}

pub fn auto(root: &Path) -> Result<(), String> {
    write(root, "level auto")
}

/// The loop redpoint-fan.service runs. Returns when the curve is turned off or temperatures cannot be read.
pub fn run(root: &Path, curve: &Curve) -> Result<(), String> {
    // Not an error: the firmware already has the fan. Failing would make systemd restart this over and over.
    if !control_enabled(root) {
        println!("Fan control is off in the driver, so the firmware keeps the fan. Nothing to do.");
        return Ok(());
    }
    write(root, &format!("watchdog {WATCHDOG_SECS}"))?;
    let mut now = None;
    loop {
        let level = decide(curve, &cpu_temps(root), now);
        if level == Level::Auto {
            auto(root)?;
            return Err("No CPU temperature could be read, so the fan is back with the firmware.".into());
        }
        // Each command also feeds the watchdog.
        write(root, &level.command())?;
        if let Level::Speed(n) = level {
            if now != Some(n) {
                println!("Fan {}", level.command());
            }
            now = Some(n);
        } else {
            if now != Some(8) {
                println!("Fan at full speed: a CPU sensor is at {HARD_LIMIT} °C or more");
            }
            now = Some(8);
        }
        sleep(EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bal() -> &'static Curve {
        curve("balanced").unwrap()
    }

    #[test]
    fn follows_the_curve() {
        assert_eq!(decide(bal(), &[40.0], None), Level::Speed(0));
        assert_eq!(decide(bal(), &[50.0], None), Level::Speed(1));
        assert_eq!(decide(bal(), &[61.0, 45.0], None), Level::Speed(3), "the hottest sensor counts");
        assert_eq!(decide(bal(), &[86.0], None), Level::Speed(7));
    }

    #[test]
    fn full_speed_at_the_hard_limit_whatever_the_curve() {
        for c in &CURVES {
            assert_eq!(decide(c, &[50.0, 90.0], Some(0)), Level::FullSpeed, "{}", c.name);
            assert_eq!(decide(c, &[120.0], None), Level::FullSpeed);
        }
    }

    #[test]
    fn no_temperature_hands_back_to_the_firmware() {
        assert_eq!(decide(bal(), &[], Some(3)), Level::Auto);
        assert_eq!(decide(bal(), &[f64::NAN, 0.0, -5.0], Some(3)), Level::Auto);
    }

    #[test]
    fn slows_down_only_when_clearly_cooler() {
        // At level 3 (from 60 °C), 58 °C is not cool enough to drop: 58 + 3 is still in level 3's range.
        assert_eq!(decide(bal(), &[58.0], Some(3)), Level::Speed(3));
        assert_eq!(decide(bal(), &[56.0], Some(3)), Level::Speed(2));
        assert_eq!(decide(bal(), &[30.0], Some(3)), Level::Speed(0));
        // Speeding up is never held back.
        assert_eq!(decide(bal(), &[73.0], Some(1)), Level::Speed(5));
    }

    #[test]
    fn curves_only_rise() {
        for c in &CURVES {
            assert!(c.steps.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1), "{}", c.name);
            assert!(c.steps.iter().all(|(t, l)| *t < HARD_LIMIT && *l <= 7));
            assert_eq!(c.steps.last().unwrap().1, 7, "every curve reaches full level before the hard limit");
        }
    }

    #[test]
    fn option_kept_reads_any_modprobe_file() {
        let dir = std::env::temp_dir().join(format!("redpoint-fan-option-{}", std::process::id()));
        let conf = dir.join("etc/modprobe.d");
        fs::create_dir_all(&conf).unwrap();
        assert!(!option_kept(&dir));
        fs::write(
            conf.join("mine.conf"),
            "# options thinkpad_acpi fan_control=1\noptions thinkpad_acpi experimental=1\n",
        )
        .unwrap();
        assert!(!option_kept(&dir), "commented out, or another option");
        fs::write(conf.join("thinkfan.conf"), "options thinkpad_acpi experimental=1 fan_control=1\n").unwrap();
        assert!(option_kept(&dir));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn run_without_control_is_not_a_failure() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/t14-gen2i");
        assert_eq!(run(&root, curve("quiet").unwrap()), Ok(()), "fan_control is N there");
    }

    #[test]
    fn reads_only_cpu_sensors() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/t14-gen2i");
        let mut t = cpu_temps(&root);
        t.sort_by(f64::total_cmp);
        assert_eq!(t, [48.0, 51.0, 51.0, 51.0, 51.0, 52.0], "coretemp's five and thinkpad's CPU, not the SSD or Wi-Fi");
        assert!(cpu_temps(Path::new("/nonexistent")).is_empty());
    }
}
