//! Turning a change in the window into a command, and running it away from the main thread, since pkexec waits
//! for a password.

use super::rows::{ppd_name, range_text, Ctl, Rid, Row};
use super::view::Edit;
use redpoint::machine::Machine;
use redpoint::services::Services;
use std::path::Path;
use std::process::Command;

/// Where install.sh puts the helper. The polkit policy names this exact path.
pub const HELPER: &str = "/usr/local/libexec/redpoint-helper";

pub fn helper_installed() -> bool {
    Path::new(HELPER).is_file()
}

/// A command to run: the helper through pkexec, or a program that needs no root.
#[derive(Debug, PartialEq)]
pub enum Job {
    Helper(Vec<String>),
    /// `powerprofilesctl set NAME`, which power-profiles-daemon allows for the person at the screen.
    Ppd(String),
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| s.to_string()).collect()
}

/// What the helper should run for this change, and how the row looks until it is done.
pub fn plan(row: &Row, edit: Edit, m: &Machine, s: &Services) -> Option<(Job, Ctl)> {
    match (row.id, edit, &row.ctl) {
        (Rid::Limits(i), Edit::Range(lo, hi), Ctl::Range { two, .. }) => {
            let b = m.batteries.get(i as usize)?;
            let lo = if *two { lo } else { 0 };
            let mut args = words(&["set", "battery-limits", &b.name, &lo.to_string(), &hi.to_string()]);
            // While Redpoint manages limits alongside TLP, TLP's file follows every change.
            if s.tlp && s.redpoint_manages() {
                args.extend(words(&["--", "tlp", "keep"]));
                args.extend(keep(m, Some((&b.name, lo, hi))));
            }
            Some((Job::Helper(args), Ctl::Range { lo, hi, text: range_text(lo, hi), two: *two }))
        }
        (Rid::Behaviour(_), Edit::Choice(c), Ctl::Choice(labels, _)) => {
            let (bat, mode) = (row.values.first()?, row.values.get(1 + c)?);
            Some((Job::Helper(words(&["set", "charge-behaviour", bat, mode])), Ctl::Choice(labels.clone(), c)))
        }
        (Rid::Profile, Edit::Choice(c), Ctl::Choice(labels, _)) => {
            let name = row.values.get(c)?;
            let job = match (s.ppd && s.ppd_tool, ppd_name(name)) {
                (true, Some(ppd)) => Job::Ppd(ppd.to_string()),
                _ => Job::Helper(words(&["set", "profile", name])),
            };
            Some((job, Ctl::Choice(labels.clone(), c)))
        }
        (Rid::Sensitivity | Rid::Speed, Edit::Value(v), Ctl::Slider { min, max, .. }) => {
            let v = v.clamp(*min, *max);
            let what = if row.id == Rid::Speed { "speed" } else { "sensitivity" };
            let ctl = Ctl::Slider { min: *min, max: *max, value: v, text: v.to_string() };
            Some((Job::Helper(words(&["set", "trackpoint", what, &v.to_string()])), ctl))
        }
        (Rid::PressToSelect, Edit::Toggle(on), Ctl::Toggle(_)) => Some((
            Job::Helper(words(&["set", "trackpoint", "press-to-select", if on { "1" } else { "0" }])),
            Ctl::Toggle(on),
        )),
        (Rid::Led(_), Edit::Choice(c), Ctl::Choice(labels, _)) => {
            let (name, value) = (row.values.first()?, row.values.get(1 + c)?);
            Some((Job::Helper(words(&["set", "light", name, value])), Ctl::Choice(labels.clone(), c)))
        }
        (Rid::Led(_), Edit::Toggle(on), Ctl::Toggle(_)) => Some((
            Job::Helper(words(&["set", "light", row.values.first()?, if on { "on" } else { "off" }])),
            Ctl::Toggle(on),
        )),
        (Rid::Privacy, Edit::Toggle(on), Ctl::Toggle(_)) => {
            Some((Job::Helper(words(&["set", "privacy-screen", if on { "on" } else { "off" }])), Ctl::Toggle(on)))
        }
        (Rid::FanControl | Rid::FanCurve, Edit::Choice(c), Ctl::Choice(labels, _)) => {
            let value = row.values.get(c)?;
            let args = if row.id == Rid::FanControl { words(&["fan", value]) } else { words(&["fan", "curve", value]) };
            Some((Job::Helper(args), Ctl::Choice(labels.clone(), c)))
        }
        (Rid::TlpMode, Edit::Choice(c), Ctl::Choice(labels, _)) => {
            let args = if row.values.get(c)? == "redpoint" {
                // Start TLP's file from the limits the batteries have now, so nothing changes yet.
                let mut a = words(&["tlp", "keep"]);
                a.extend(keep(m, None));
                a
            } else {
                words(&["tlp", "release"])
            };
            Some((Job::Helper(args), Ctl::Choice(labels.clone(), c)))
        }
        _ => None,
    }
}

/// `BAT0 75 80 BAT1 40 60` for every battery with limits, with one battery's new limits swapped in.
fn keep(m: &Machine, new: Option<(&str, i32, i32)>) -> Vec<String> {
    m.batteries
        .iter()
        .filter_map(|b| {
            let end = b.end_limit?;
            let (lo, hi) = match new {
                Some((name, lo, hi)) if name == b.name => (lo as i64, hi as i64),
                _ => (b.start_limit.unwrap_or(0), end),
            };
            Some([b.name.clone(), lo.to_string(), hi.to_string()])
        })
        .flatten()
        .collect()
}

/// Runs the job and waits. The error is ready to show.
pub fn run(job: &Job) -> Result<(), String> {
    let out = match job {
        Job::Helper(args) => Command::new("pkexec").arg(HELPER).args(args).output(),
        Job::Ppd(name) => Command::new("powerprofilesctl").args(["set", name]).output(),
    }
    .map_err(|e| {
        format!("Could not start {}: {e}", if matches!(job, Job::Helper(_)) { "pkexec" } else { "powerprofilesctl" })
    })?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(match (job, out.status.code()) {
        // pkexec's codes for a dismissed or refused password dialog.
        (Job::Helper(_), Some(126)) => "Cancelled. Nothing was changed.".into(),
        (Job::Helper(_), Some(127)) => "Not allowed. Nothing was changed.".into(),
        _ if said.is_empty() => "That did not work, and no reason was given.".into(),
        _ => said,
    })
}

#[cfg(test)]
mod tests {
    use super::super::prefs::Prefs;
    use super::super::rows::{build, Can, Kept};
    use super::*;
    use redpoint::sys::Root;

    fn setup(name: &str, running: &[&str]) -> (Machine, Services, Vec<Row>) {
        let root = Root::new(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR")));
        let (m, s) = (Machine::read(&root), Services::detect(&root, |u| running.contains(&u)));
        let rows = build(&m, &s, &Prefs::default(), Can { helper: true }, &Kept::default());
        (m, s, rows)
    }

    fn row(rows: &[Row], id: Rid) -> &Row {
        rows.iter().find(|r| r.id == id).unwrap()
    }

    #[test]
    fn limits() {
        let (m, s, rows) = setup("t14-gen2i", &[]);
        let (job, ctl) = plan(row(&rows, Rid::Limits(0)), Edit::Range(75, 80), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "battery-limits", "BAT0", "75", "80"])));
        assert_eq!(ctl, Ctl::Range { lo: 75, hi: 80, text: "75–80%".into(), two: true });
    }

    #[test]
    fn stop_only_limits_send_a_zero_start() {
        let (m, s, rows) = setup("no-trackpoint", &[]);
        let (job, _) = plan(row(&rows, Rid::Limits(0)), Edit::Range(40, 80), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "battery-limits", "BAT0", "0", "80"])));
    }

    #[test]
    fn behaviour_uses_the_system_name() {
        let (m, s, rows) = setup("t14-gen2i", &[]);
        let (job, _) = plan(row(&rows, Rid::Behaviour(0)), Edit::Choice(1), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "charge-behaviour", "BAT0", "inhibit-charge"])));
    }

    #[test]
    fn profile_goes_through_ppd_when_it_runs() {
        let (m, mut s, _) = setup("t14-gen2i", &["power-profiles-daemon"]);
        s.ppd_tool = true;
        let rows = build(&m, &s, &Prefs::default(), Can { helper: true }, &Kept::default());
        let (job, _) = plan(row(&rows, Rid::Profile), Edit::Choice(0), &m, &s).unwrap();
        assert_eq!(job, Job::Ppd("power-saver".into()));
        let (m, s, rows) = setup("t14-gen2i", &[]);
        let (job, _) = plan(row(&rows, Rid::Profile), Edit::Choice(2), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "profile", "performance"])));
    }

    #[test]
    fn trackpoint() {
        let (m, s, rows) = setup("t14-gen2i", &[]);
        let (job, ctl) = plan(row(&rows, Rid::Sensitivity), Edit::Value(300), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "trackpoint", "sensitivity", "255"])), "kept in range");
        assert_eq!(ctl, Ctl::Slider { min: 0, max: 255, value: 255, text: "255".into() });
        let (job, _) = plan(row(&rows, Rid::PressToSelect), Edit::Toggle(true), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "trackpoint", "press-to-select", "1"])));
    }

    #[test]
    fn lights() {
        let (m, s, rows) = setup("t14-gen2i", &[]);
        let lid = rows.iter().find(|r| r.label == "Lid logo dot").unwrap();
        let (job, _) = plan(lid, Edit::Choice(2), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "light", "lid-logo", "blink"])));
        let kbd = rows.iter().find(|r| r.label == "Keyboard backlight").unwrap();
        let (job, _) = plan(kbd, Edit::Choice(2), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "light", "kbd-backlight", "2"])));
        let (m, s, rows) = setup("privacy-screen", &[]);
        let (job, _) = plan(row(&rows, Rid::Privacy), Edit::Toggle(false), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["set", "privacy-screen", "off"])));
    }

    #[test]
    fn fan() {
        let (m, s, rows) = setup("two-batteries", &[]);
        let (job, _) = plan(row(&rows, Rid::FanCurve), Edit::Choice(2), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["fan", "curve", "balanced"])));
        let (job, _) = plan(row(&rows, Rid::FanControl), Edit::Choice(1), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["fan", "allow"])));
    }

    #[test]
    fn handing_limits_to_redpoint_keeps_the_current_ones() {
        let (m, s, rows) = setup("two-batteries", &["tlp"]);
        let mode = Row { lock: None, ..row(&rows, Rid::TlpMode).clone() };
        let (job, _) = plan(&mode, Edit::Choice(1), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["tlp", "keep", "BAT0", "40", "80", "BAT1", "0", "100"])));
        let (job, _) = plan(&mode, Edit::Choice(0), &m, &s).unwrap();
        assert_eq!(job, Job::Helper(words(&["tlp", "release"])));
    }

    #[test]
    fn limits_update_tlps_file_while_redpoint_manages() {
        let (m, mut s, rows) = setup("two-batteries", &["tlp"]);
        s.tlp_sources.insert("START_CHARGE_THRESH_BAT0".into(), redpoint::services::REDPOINT_DROPIN.into());
        let (job, _) = plan(row(&rows, Rid::Limits(1)), Edit::Range(50, 90), &m, &s).unwrap();
        assert_eq!(
            job,
            Job::Helper(words(&[
                "set",
                "battery-limits",
                "BAT1",
                "50",
                "90",
                "--",
                "tlp",
                "keep",
                "BAT0",
                "40",
                "80",
                "BAT1",
                "50",
                "90"
            ]))
        );
    }
}
