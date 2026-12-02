//! How the window looks and behaves. These are the user's own choices, kept in
//! ~/.config/redpoint/settings.conf. Hardware settings are not here: they live in /etc, written by the helper.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum P {
    Theme,
    Accent,
    TextSize,
    Animations,
    Speed,
    Refresh,
    Units,
    Strip,
    MonoNumbers,
    Updates,
}

pub enum Kind {
    Toggle,
    Choice(&'static [&'static str]),
    /// min, max, step, unit
    Slider(i32, i32, i32, &'static str),
}

pub struct Def {
    pub id: P,
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    pub default: i32,
}

pub const THEMES: [&str; 3] = ["Dark", "Black", "Light"];
pub const ACCENTS: [&str; 7] = ["Red", "Orange", "Yellow", "Green", "Blue", "Violet", "Plain"];
const ACCENT_COLORS: [u32; 6] = [0xe1251b, 0xef8a2b, 0xe6c34a, 0x3fb950, 0x3b8eea, 0x9b72f2];

pub const DEFS: [Def; 10] = [
    Def {
        id: P::Theme,
        key: "theme",
        label: "Theme",
        help: "Black suits OLED screens.",
        kind: Kind::Choice(&THEMES),
        default: 0,
    },
    Def {
        id: P::Accent,
        key: "accent",
        label: "Accent",
        help: "The color of the dots and markers. Red is the TrackPoint's.",
        kind: Kind::Choice(&ACCENTS),
        default: 0,
    },
    Def {
        id: P::TextSize,
        key: "text_size",
        label: "Size",
        help: "How big everything in the window is: text, controls and spacing.",
        kind: Kind::Slider(60, 200, 10, "%"),
        default: 100,
    },
    Def {
        id: P::Animations,
        key: "animations",
        label: "Animations",
        help: "Things glide and fade instead of jumping.",
        kind: Kind::Toggle,
        default: 1,
    },
    Def {
        id: P::Speed,
        key: "animation_speed",
        label: "Animation speed",
        help: "How quickly things settle.",
        kind: Kind::Choice(&["Slow", "Normal", "Fast"]),
        default: 1,
    },
    Def {
        id: P::Refresh,
        key: "refresh",
        label: "Refresh every",
        help: "How often readings update while the window is open.",
        kind: Kind::Choice(&["1 s", "2 s", "5 s"]),
        default: 1,
    },
    Def {
        id: P::Units,
        key: "temperature",
        label: "Temperatures",
        help: "Fan control will use Celsius inside, whatever is shown.",
        kind: Kind::Choice(&["°C", "°F"]),
        default: 0,
    },
    Def {
        id: P::Strip,
        key: "summary",
        label: "Summary strip",
        help: "Battery, health, CPU and fan across the top.",
        kind: Kind::Toggle,
        default: 1,
    },
    Def {
        id: P::MonoNumbers,
        key: "mono_numbers",
        label: "Monospace numbers",
        help: "Numbers keep their width as they change.",
        kind: Kind::Toggle,
        default: 1,
    },
    Def {
        id: P::Updates,
        key: "check_for_updates",
        label: "Check for updates",
        help: "Once a day, ask GitHub for the newest version number. Nothing else is sent.",
        kind: Kind::Toggle,
        default: 1,
    },
];

pub fn def(id: P) -> &'static Def {
    &DEFS[id as usize]
}

#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    values: [i32; DEFS.len()],
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { values: DEFS.map(|d| d.default) }
    }
}

/// The window's colors.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
    pub faint: u32,
    pub accent: u32,
}

impl Palette {
    pub fn mix(a: &Palette, b: &Palette, t: f32) -> Palette {
        use super::canvas::mix;
        Palette {
            bg: mix(a.bg, b.bg, t),
            panel: mix(a.panel, b.panel, t),
            line: mix(a.line, b.line, t),
            text: mix(a.text, b.text, t),
            dim: mix(a.dim, b.dim, t),
            faint: mix(a.faint, b.faint, t),
            accent: mix(a.accent, b.accent, t),
        }
    }
}

impl Prefs {
    pub fn get(&self, id: P) -> i32 {
        self.values[id as usize]
    }

    pub fn on(&self, id: P) -> bool {
        self.get(id) != 0
    }

    /// Keeps the value in range. Returns whether anything changed.
    pub fn set(&mut self, id: P, value: i32) -> bool {
        let value = match def(id).kind {
            Kind::Toggle => value.clamp(0, 1),
            Kind::Choice(options) => value.clamp(0, options.len() as i32 - 1),
            Kind::Slider(min, max, step, _) => {
                (min + ((value - min) as f32 / step as f32).round() as i32 * step).clamp(min, max)
            }
        };
        let old = std::mem::replace(&mut self.values[id as usize], value);
        old != value
    }

    pub fn modified(&self, id: P) -> bool {
        self.get(id) != def(id).default
    }

    pub fn palette(&self) -> Palette {
        let mut p = match self.get(P::Theme) {
            1 => Palette {
                bg: 0x000000,
                panel: 0x0c0c0c,
                line: 0x1f1f1f,
                text: 0xf2f2f2,
                dim: 0x868686,
                faint: 0x4a4a4a,
                accent: 0,
            },
            2 => Palette {
                bg: 0xf5f5f3,
                panel: 0xebebe9,
                line: 0xdadad8,
                text: 0x161616,
                dim: 0x666666,
                faint: 0xa6a6a6,
                accent: 0,
            },
            _ => Palette {
                bg: 0x101010,
                panel: 0x171717,
                line: 0x262626,
                text: 0xececec,
                dim: 0x8a8a8a,
                faint: 0x555555,
                accent: 0,
            },
        };
        p.accent = ACCENT_COLORS.get(self.get(P::Accent) as usize).copied().unwrap_or(p.text);
        p
    }

    /// Accent colors in menu order, for the swatches. The last one is the theme's text color.
    pub fn accent_colors(&self) -> Vec<u32> {
        let text = self.palette().text;
        ACCENT_COLORS.iter().copied().chain([text]).collect()
    }

    /// Seconds for a value to get most of the way. 0 when animations are off.
    pub fn tau(&self) -> f32 {
        if !self.on(P::Animations) {
            return 0.0;
        }
        [0.12, 0.07, 0.04][self.get(P::Speed) as usize]
    }

    pub fn refresh_secs(&self) -> u64 {
        [1, 2, 5][self.get(P::Refresh) as usize]
    }

    pub fn scale(&self) -> f32 {
        self.get(P::TextSize) as f32 / 100.0
    }

    /// A temperature in the chosen unit, with its sign.
    pub fn temp(&self, celsius: f64) -> String {
        match self.get(P::Units) {
            1 => format!("{:.0} °F", celsius * 9.0 / 5.0 + 32.0),
            _ => format!("{celsius:.0} °C"),
        }
    }

    pub fn parse(text: &str) -> Prefs {
        let mut prefs = Prefs::default();
        for line in text.lines() {
            let line = line.trim();
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim().trim_matches('"'));
            let Some(d) = DEFS.iter().find(|d| d.key == key) else { continue };
            let parsed = match d.kind {
                Kind::Toggle => match value {
                    "on" | "true" | "yes" => Some(1),
                    "off" | "false" | "no" => Some(0),
                    _ => None,
                },
                Kind::Choice(options) => options.iter().position(|o| o.eq_ignore_ascii_case(value)).map(|i| i as i32),
                Kind::Slider(..) => value.trim_end_matches('%').trim().parse().ok(),
            };
            if let Some(v) = parsed {
                prefs.set(d.id, v);
            }
        }
        prefs
    }

    /// Only what differs from the defaults, so new defaults reach people who never changed them.
    pub fn write(&self) -> String {
        let mut out = String::from("# Redpoint's window settings. Delete a line to go back to the default.\n");
        for d in DEFS.iter().filter(|d| self.modified(d.id)) {
            let v = self.get(d.id);
            let value = match d.kind {
                Kind::Toggle => if v != 0 { "on" } else { "off" }.to_string(),
                Kind::Choice(options) => format!("\"{}\"", options[v as usize].to_lowercase()),
                Kind::Slider(..) => v.to_string(),
            };
            out.push_str(&format!("{} = {value}\n", d.key));
        }
        out
    }

    pub fn load(path: &Path) -> Prefs {
        fs::read_to_string(path).map(|t| Prefs::parse(&t)).unwrap_or_default()
    }

    /// Writes to a temporary file and renames it, so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("conf.tmp");
        fs::write(&tmp, self.write())?;
        fs::rename(tmp, path)
    }
}

pub fn path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("redpoint/settings.conf")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_write_nothing_but_the_header() {
        assert_eq!(Prefs::default().write().lines().count(), 1);
    }

    #[test]
    fn round_trip() {
        let mut p = Prefs::default();
        p.set(P::Theme, 2);
        p.set(P::Accent, 4);
        p.set(P::TextSize, 120);
        p.set(P::Animations, 0);
        p.set(P::Units, 1);
        assert_eq!(Prefs::parse(&p.write()), p);
        assert!(p.write().contains("theme = \"light\""));
    }

    #[test]
    fn bad_lines_are_ignored() {
        let p = Prefs::parse("theme = purple\nnonsense\ntext_size = 9000\nanimations = maybe\n# theme = light");
        assert_eq!(p.get(P::Theme), 0);
        assert_eq!(p.get(P::TextSize), 200, "clamped to the slider's range");
        assert!(p.on(P::Animations));
    }

    #[test]
    fn sliders_snap_to_their_step() {
        let mut p = Prefs::default();
        p.set(P::TextSize, 114);
        assert_eq!(p.get(P::TextSize), 110);
        assert!(!p.set(P::TextSize, 112), "no change");
    }

    #[test]
    fn temperatures() {
        let mut p = Prefs::default();
        assert_eq!(p.temp(65.4), "65 °C");
        p.set(P::Units, 1);
        assert_eq!(p.temp(100.0), "212 °F");
    }

    #[test]
    fn plain_accent_follows_the_theme() {
        let mut p = Prefs::default();
        p.set(P::Accent, 6);
        p.set(P::Theme, 2);
        assert_eq!(p.palette().accent, p.palette().text);
    }
}
