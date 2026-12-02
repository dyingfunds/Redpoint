//! Reads each fake machine in tests/fixtures (built by scripts/fixtures.sh) and checks what Redpoint finds.

use redpoint::machine::Machine;
use redpoint::report;
use redpoint::services::Services;
use redpoint::sys::Root;

fn root(name: &str) -> Root {
    Root::new(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR")))
}

fn machine(name: &str) -> Machine {
    Machine::read(&root(name))
}

/// Services with the given units running, and config files from the fixture.
fn services(name: &str, running: &[&str]) -> Services {
    Services::detect(&root(name), |unit| running.contains(&unit))
}

fn close(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 0.05)
}

#[test]
fn t14_gen2i_model() {
    let m = machine("t14-gen2i");
    assert_eq!(m.model.vendor, "LENOVO");
    assert_eq!(m.model.name, "ThinkPad T14 Gen 2i");
    assert!(m.model.thinkpad);
}

#[test]
fn t14_gen2i_battery() {
    let m = machine("t14-gen2i");
    assert_eq!(m.batteries.len(), 1, "AC and USB-C supplies are not batteries");
    let b = &m.batteries[0];
    assert_eq!(b.name, "BAT0");
    assert!(close(b.health(), 89.77));
    assert_eq!(b.cycles, Some(644));
    assert_eq!((b.start_limit, b.end_limit), (Some(0), Some(100)));
    assert!(close(b.watts, 15.706));
    assert!(close(b.full_wh, 45.29));
    assert_eq!(b.behaviour.as_ref().unwrap().current, "auto");
    assert_eq!(b.status.as_deref(), Some("Discharging"));
}

#[test]
fn t14_gen2i_profile() {
    let p = machine("t14-gen2i").profile.unwrap();
    assert_eq!(p.current, "balanced");
    assert_eq!(p.options, ["low-power", "balanced", "performance"]);
}

#[test]
fn t14_gen2i_temps_skip_unfitted_sensors() {
    let m = machine("t14-gen2i");
    let thinkpad: Vec<&str> = m.temps.iter().filter(|t| t.chip == "thinkpad").map(|t| t.label.as_str()).collect();
    // temp2 and temp8 fail to read, temp4 reads 0. None are real.
    assert_eq!(
        thinkpad,
        ["CPU (ThinkPad)", "ThinkPad sensor 3", "ThinkPad sensor 5", "ThinkPad sensor 6", "ThinkPad sensor 7"]
    );
    assert!(m.temps.iter().any(|t| t.label == "CPU core 3" && t.celsius == 48.0));
    assert!(m.temps.iter().any(|t| t.label == "SSD"));
    assert_eq!(m.cpu_celsius(), Some(52.0));
}

#[test]
fn t14_gen2i_fan() {
    let f = machine("t14-gen2i").fan.unwrap();
    assert_eq!(f.rpm, Some(0));
    assert_eq!(f.level.as_deref(), Some("auto"));
    assert!(!f.control_enabled);
}

#[test]
fn t14_gen2i_trackpoint_found_by_its_files() {
    let t = machine("t14-gen2i").trackpoint.unwrap();
    assert_eq!(t.device, "serio2", "serio1 has rate and resolution but is not the TrackPoint");
    assert_eq!(t.sensitivity, Some(128));
    assert_eq!(t.speed, None);
    assert_eq!(t.press_to_select, Some(false));
}

#[test]
fn t14_gen2i_lights_and_no_privacy_screen() {
    let m = machine("t14-gen2i");
    let ids: Vec<&str> = m.leds.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids.len(), 6);
    assert!(!ids.contains(&"input3::capslock"));
    assert_eq!(m.leds[0].max, 2);
    assert_eq!(m.privacy_screen, None, "status: not supported must hide it");
}

#[test]
fn two_batteries() {
    let m = machine("two-batteries");
    let names: Vec<&str> = m.batteries.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["BAT0", "BAT1"]);
    assert_eq!((m.batteries[0].start_limit, m.batteries[0].end_limit), (Some(40), Some(80)));
    let b1 = &m.batteries[1];
    // Counted in µAh: 2.05 Ah and 2.1 Ah at 11.1 V.
    assert!(close(b1.full_wh, 22.755));
    assert!(close(b1.health(), 97.62));
    assert_eq!(b1.cycles, None, "0 cycles means the battery does not count them");
    assert_eq!(b1.behaviour.as_ref().unwrap().current, "inhibit-charge");
    assert!(m.profile.is_none());
}

#[test]
fn two_batteries_fan_and_trackpoint() {
    let m = machine("two-batteries");
    let f = m.fan.unwrap();
    assert_eq!((f.rpm, f.level.as_deref(), f.control_enabled), (Some(2240), Some("3"), true));
    let t = m.trackpoint.unwrap();
    assert_eq!((t.device.as_str(), t.speed, t.press_to_select), ("serio1", Some(97), Some(true)));
}

#[test]
fn tlp_conf_wins_over_dropins() {
    let s = services("two-batteries", &["tlp"]);
    assert_eq!(s.tlp_limits("BAT0"), Some((Some("40"), Some("80"))));
    assert_eq!(s.tlp_limits("BAT1"), None, "a commented-out line does not count");
    assert!(s.tlp_sets_profile());
}

#[test]
fn tlp_settings_ignored_when_tlp_is_not_running() {
    let s = services("two-batteries", &["power-profiles-daemon"]);
    assert_eq!(s.tlp_limits("BAT0"), None);
    assert!(!s.tlp_sets_profile());
    assert!(s.ppd && !s.tlp && !s.auto_cpufreq);
}

#[test]
fn no_trackpoint() {
    let m = machine("no-trackpoint");
    assert!(m.trackpoint.is_none());
    assert!(m.leds.iter().all(|l| l.id != "tpacpi::kbd_backlight"));
    assert_eq!(m.privacy_screen, None, "no lcdshadow file");
    let f = m.fan.as_ref().unwrap();
    assert_eq!(f.rpm, Some(3100), "read from /proc when hwmon has no fan");
    assert_eq!(m.batteries[0].start_limit, None);
    assert_eq!(m.cpu_celsius(), Some(55.125));
    assert_eq!(m.profile.unwrap().options.len(), 4);
}

#[test]
fn privacy_screen() {
    let m = machine("privacy-screen");
    assert_eq!(m.privacy_screen, Some(true));
    assert!(m.batteries.is_empty());
    assert_eq!(m.trackpoint.unwrap().speed, Some(0));
    assert_eq!(m.fan.unwrap().level.as_deref(), Some("full-speed"));
}

#[test]
fn empty_machine_reads_nothing() {
    let dir = std::env::temp_dir().join(format!("redpoint-empty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let m = Machine::read(&Root::new(&dir));
    assert!(!m.model.thinkpad);
    assert!(m.batteries.is_empty() && m.temps.is_empty() && m.leds.is_empty());
    assert!(m.profile.is_none() && m.fan.is_none() && m.trackpoint.is_none() && m.privacy_screen.is_none());
    let text = report::text(&m, &Services::default());
    assert!(text.starts_with("System"), "only System shows: {text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn report_shows_only_what_exists() {
    let text = report::text(&machine("no-trackpoint"), &Services::default());
    assert!(!text.contains("TrackPoint"));
    assert!(!text.contains("Privacy"));
    let text = report::text(&machine("two-batteries"), &services("two-batteries", &["tlp"]));
    assert!(text.contains("BAT1 Charge"));
    assert!(text.contains("TLP sets these limits (40/80)"));
    assert!(!text.contains("Power profile"));
}

#[test]
fn tlp_sources() {
    let s = services("two-batteries", &["tlp"]);
    assert!(s.tlp_conf_sets_limits("BAT0"), "tlp.conf's 40/80 wins over the drop-in's 60/70");
    assert!(!s.tlp_conf_sets_limits("BAT1"));
    assert!(!s.redpoint_manages());
}

#[test]
fn redpoint_dropin_is_noticed() {
    let dir = std::env::temp_dir().join(format!("redpoint-dropin-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("etc/tlp.d")).unwrap();
    std::fs::write(dir.join("etc/tlp.d/99-redpoint.conf"), "START_CHARGE_THRESH_BAT0=75\nSTOP_CHARGE_THRESH_BAT0=80\n")
        .unwrap();
    std::fs::write(dir.join("etc/tlp.conf"), "TLP_ENABLE=1\n").unwrap();
    let s = Services::detect(&Root::new(&dir), |u| u == "tlp");
    assert!(s.redpoint_manages());
    assert!(!s.tlp_conf_sets_limits("BAT0"));
    assert_eq!(s.tlp_limits("BAT0"), Some((Some("75"), Some("80"))));
    std::fs::remove_dir_all(dir).unwrap();
}
