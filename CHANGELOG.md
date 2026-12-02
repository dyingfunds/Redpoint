# Changelog

What changed in each version of Redpoint, newest first.

## [0.1.1] - 2026-12-02

### Changed

- The window is smaller on X11. It now draws at the same size as other apps, as Quill does, instead of
  growing with the screen's DPI setting.
- "Text size" is now "Size", from 60% to 200%, and changes text, controls and spacing together.

### Fixed

- After turning fan control off, a fan curve could still be chosen until the next restart, and then its service
  failed over and over. Redpoint now says fan control is ending, offers no new curve, and the service stops
  quietly when the driver does not allow fan control.

## [0.1.0] - 2026-12-02

The first version.

### Added

- One window for a ThinkPad's battery, power profile, fan, TrackPoint and lights. Only what the laptop has shows.
- Battery start and stop limits, with a 75–80% button, and what to do while plugged in.
- Power profiles, through power-profiles-daemon when it runs.
- TLP support: a notice when TLP sets the limits, and a choice to have TLP follow Redpoint's.
- TrackPoint sensitivity, speed and press to select.
- Keyboard backlight, lid dot, mute lights, power button light and privacy screen.
- An optional fan curve, with a 90 °C full-speed limit and the driver's watchdog.
- Settings kept after a restart and sleep, applying only what was changed.
- Themes, accent colors, text size, animation speed and search.
- A daily check for a newer version on GitHub.
