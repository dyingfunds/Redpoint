<p align="center">
  <img src="assets/icon.svg" width="120" alt="Redpoint's logo, four dark keys with a red TrackPoint nub between them">
</p>

<h1 align="center">Redpoint</h1>

<p align="center">Every ThinkPad hardware setting in one window.</p>

<p align="center">
  <img src="docs/screenshots/battery.png" width="700" alt="Redpoint's Battery section: charge, charge limits at 75–80%, what to do when plugged in, and battery health">
</p>

Linux keeps a ThinkPad's battery limits, fan, TrackPoint and lights in files under `/sys` and `/proc`. Redpoint
puts them in one small window. Changes apply straight away and come back after a restart or sleep.

## Features

- **Battery.** Start and stop charging at the levels you pick, with a 75–80% button for a laptop that lives on
  the charger. Hold the charge where it is, or run the battery down while plugged in. Health and cycle count.
- **Power.** Low power, balanced or performance. Goes through power-profiles-daemon when that is running.
- **Fan.** Every temperature sensor, and an optional fan curve: quiet, balanced or cool. Off unless you turn it
  on, with the safety rules below.
- **TrackPoint.** Sensitivity, press to select, and speed on models that have it.
- **Lights.** Keyboard backlight, the lid's red dot (on, off or blink), the mute lights, the power button light,
  and the privacy screen on models that have one.
- **Only what you have.** A setting only shows up if your ThinkPad has it.
- **Kept after restart.** Only what you changed is saved, and it is applied again at startup and after sleep.
- **Gets along with TLP.** If TLP sets battery limits, Redpoint says so, and can have TLP follow its limits
  with a small file of its own. It never edits `tlp.conf` or turns TLP off.
- **Yours to change.** Dark, black or light, seven accent colors, text size, animation speed, and more. Every
  setting can be searched for, and each one you change has its own reset button.
- **Light.** Drawn on the CPU and idle when nothing moves: about 16 MB of memory.

<p align="center">
  <img src="docs/screenshots/fan.png" width="400" alt="The Fan section, with its warning, the fan control switch and the fan curve choice">
  <img src="docs/screenshots/look-light.png" width="400" alt="The Look section in the light theme with a blue accent">
</p>

## Installing

Redpoint runs on Linux with Wayland or X11, on ThinkPads with the `thinkpad_acpi` driver, which is nearly all
of them. You need [Rust](https://rustup.rs), fontconfig and polkit, which most desktops already have.

```sh
git clone https://github.com/dyingfunds/Redpoint.git
cd Redpoint
./install.sh
```

It asks for your password once, for the helper described below. Then open Redpoint from your app menu.

`./install.sh --uninstall` puts every setting Redpoint changed back to its default and removes all of it.

## How it works

The window runs as you and only reads. Changing anything goes through `redpoint-helper`, a small program that
runs as root. Your desktop asks for your password the first time, and remembers it for a few minutes.

The helper takes a short list of named commands, such as `set battery-limits BAT0 75 80`, never a file path. It
checks every value against your laptop before writing anything, and refuses the rest. It has no dependencies,
so all of it can be read in one sitting: [helper/src](helper/src).

What you change is saved in `/etc/redpoint/settings.toml`. `redpoint-apply.service` applies it at startup and
after every sleep.

## Fan control

A wrong fan setting can overheat your laptop, so this part is careful:

- It is off until you turn it on. That adds the driver option `fan_control=1`, which needs one restart.
- The curve runs in `redpoint-fan.service`, not in the window.
- Any CPU sensor at 90 °C or more means full speed, whatever the curve says.
- The driver's watchdog hands the fan back to the firmware within 10 seconds if Redpoint stops for any reason.
- If no CPU temperature can be read, the fan goes back to the firmware.

## Using it

| | |
| --- | --- |
| Type anything | Search the settings |
| `Esc` | Clear the search, or close |
| `Tab`, `Shift+Tab` | Next or previous section |
| Wheel, arrows, `PageUp`, `PageDown` | Scroll |
| `Ctrl+Q` | Close |
| `redpoint --dump` | Print everything to the terminal |

The window's own settings live in `~/.config/redpoint/settings.conf`.

## Good to know

- Tested on a ThinkPad T14 Gen 2i. Other models should work, and anything they lack stays hidden. Reports from
  other ThinkPads are welcome.
- The lid dot and power button light cannot be read back on most models, so Redpoint shows what it last set them
  to.
- Redpoint collects nothing about you. Once a day it asks GitHub for the newest version number, and tells you if
  there is one. Turn that off under Look. Updating is running `./install.sh` again in a new copy.

## License

[MIT](LICENSE).
