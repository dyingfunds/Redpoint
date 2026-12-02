//! The dashboard as plain text, grouped the way the window groups it. Used by `redpoint --dump`.

use crate::machine::Machine;
use crate::services::Services;
use std::fmt::Write;

pub fn text(m: &Machine, s: &Services) -> String {
    let mut out = String::new();
    let mut section = |name: &str, rows: Vec<(String, String)>| {
        if rows.is_empty() {
            return;
        }
        let _ = writeln!(out, "{name}");
        for (k, v) in rows {
            let _ = writeln!(out, "  {k:<22} {v}");
        }
        out.push('\n');
    };

    let mut battery = Vec::new();
    for b in &m.batteries {
        let n = if m.batteries.len() > 1 { format!("{} ", b.name) } else { String::new() };
        let mut row = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                battery.push((format!("{n}{k}"), v));
            }
        };
        let state = match (b.percent, &b.status, b.watts) {
            (Some(p), Some(st), Some(w)) if w > 0.05 => Some(format!("{p}%, {}, {w:.1} W", st.to_lowercase())),
            (Some(p), Some(st), _) => Some(format!("{p}%, {}", st.to_lowercase())),
            (p, st, _) => p.map(|p| format!("{p}%")).or(st.clone()),
        };
        row("Charge", state);
        row(
            "Health",
            b.health().map(|h| match (b.full_wh, b.design_wh) {
                (Some(f), Some(d)) => format!("{h:.0}% ({f:.1} of {d:.1} Wh)"),
                _ => format!("{h:.0}%"),
            }),
        );
        row("Cycles", b.cycles.map(|c| c.to_string()));
        row(
            "Charge limits",
            match (b.start_limit, b.end_limit) {
                (Some(0), Some(100)) => Some("none (charges to 100%)".into()),
                (Some(a), Some(z)) => Some(format!("starts at {a}%, stops at {z}%")),
                (None, Some(z)) => Some(format!("stops at {z}%")),
                _ => None,
            },
        );
        row("When plugged in", b.behaviour.as_ref().map(|c| c.current.clone()));
        let about: Vec<&str> = [&b.maker, &b.model, &b.chemistry].into_iter().flatten().map(String::as_str).collect();
        row("Battery", (!about.is_empty()).then(|| about.join(", ")));
        if let Some((start, stop)) = s.tlp_limits(&b.name) {
            row("Note", Some(format!("TLP sets these limits ({}/{})", start.unwrap_or("-"), stop.unwrap_or("-"))));
        }
    }
    section("Battery", battery);

    let mut power = Vec::new();
    if let Some(p) = &m.profile {
        power.push(("Power profile".into(), format!("{} (of {})", p.current, p.options.join(", "))));
    }
    if m.profile.is_some() && s.tlp_sets_profile() {
        power.push(("Note".into(), "TLP sets the power profile".into()));
    } else if m.profile.is_some() && s.ppd {
        power.push(("Note".into(), "power-profiles-daemon manages the profile".into()));
    }
    section("Power", power);

    let mut fan = Vec::new();
    if let Some(f) = &m.fan {
        if let Some(rpm) = f.rpm {
            fan.push(("Speed".into(), if rpm == 0 { "stopped".into() } else { format!("{rpm} RPM") }));
        }
        if let Some(level) = &f.level {
            fan.push(("Level".into(), level.clone()));
        }
        fan.push(("Control".into(), if f.control_enabled { "allowed" } else { "off (needs fan_control=1)" }.into()));
    }
    for t in &m.temps {
        fan.push((t.label.clone(), format!("{:.0} °C", t.celsius)));
    }
    section("Fan", fan);

    let mut tp = Vec::new();
    if let Some(t) = &m.trackpoint {
        if let Some(v) = t.sensitivity {
            tp.push(("Sensitivity".into(), format!("{v} of 255")));
        }
        if let Some(v) = t.speed {
            tp.push(("Speed".into(), format!("{v} of 255")));
        }
        if let Some(v) = t.press_to_select {
            tp.push(("Press to select".into(), if v { "on" } else { "off" }.into()));
        }
    }
    section("TrackPoint", tp);

    let lights = m
        .leds
        .iter()
        .map(|l| {
            let v = match (l.brightness, l.max) {
                (0, _) => "off".to_string(),
                (b, max) if max > 1 && max < 10 => format!("{b} of {max}"),
                _ => "on".to_string(),
            };
            (l.label.to_string(), v)
        })
        .chain(m.privacy_screen.map(|on| ("Privacy screen".to_string(), if on { "on" } else { "off" }.to_string())))
        .collect();
    section("Lights", lights);

    let mut system = vec![("Model".into(), format!("{} {}", m.model.vendor, m.model.name).trim().to_string())];
    if !m.model.machine_type.is_empty() {
        system.push(("Machine type".into(), m.model.machine_type.clone()));
    }
    if !m.model.thinkpad {
        system.push(("Note".into(), "thinkpad_acpi is not loaded".into()));
    }
    let running: Vec<&str> = [(s.tlp, "TLP"), (s.ppd, "power-profiles-daemon"), (s.auto_cpufreq, "auto-cpufreq")]
        .into_iter()
        .filter_map(|(on, n)| on.then_some(n))
        .collect();
    system.push(("Power services".into(), if running.is_empty() { "none".into() } else { running.join(", ") }));
    section("System", system);

    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}
