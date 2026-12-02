//! The window: events in, frames out. It sleeps until a reading is due, something moves, or you do something.

use super::anim::Anims;
use super::apply::{self, Job};
use super::canvas::Canvas;
use super::font::UiFont;
use super::prefs::{self, Prefs};
use super::rows::{self, Can, Ctl, Rid, Row};
use super::update;
use super::view::{Ctx, Edit, Outcome, View};
use redpoint::machine::Machine;
use redpoint::services::Services;
use redpoint::sys::Root;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize, Size};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::wayland::{ActiveEventLoopExtWayland, WindowAttributesExtWayland};
use winit::platform::x11::WindowAttributesExtX11;
use winit::window::{CursorIcon, Icon, Window, WindowId};

/// How long to wait between frames while something moves: about 60 a second.
const FRAME: Duration = Duration::from_millis(16);
/// While only readings count to new values, 30 a second is smooth enough and half the work.
const CALM_FRAME: Duration = Duration::from_millis(33);
/// Services are asked about less often than the hardware, since that starts a process.
const SERVICES_EVERY: Duration = Duration::from_secs(10);
/// Settings are written this long after the last change, so dragging a slider does not write fifty times.
const SAVE_AFTER: Duration = Duration::from_millis(600);

/// News from another thread.
pub enum Done {
    /// A change finished applying.
    Applied(Result<(), String>),
    /// An update check finished.
    Update(update::Status),
}

struct Shown {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

pub struct App {
    shown: Option<Shown>,
    root: Root,
    machine: Machine,
    services: Services,
    rows: Vec<Row>,
    prefs: Prefs,
    font: UiFont,
    anims: Anims,
    view: View,
    mouse: PhysicalPosition<f64>,
    mods: ModifiersState,
    read_at: Instant,
    services_at: Instant,
    save_at: Option<Instant>,
    last_frame: Instant,
    dirty: bool,
    proxy: EventLoopProxy<Done>,
    /// The change being applied, and how its row looks meanwhile.
    pending: Option<(Rid, Ctl)>,
    can: Can,
    kept: rows::Kept,
    /// On Wayland the screen's scale is used. On X11 it is always 1, as in Quill: X11's DPI setting made the
    /// window much bigger than the rest of the desktop's apps.
    wayland: bool,
    update: update::Status,
    /// Minimized or covered: no readings, no frames.
    hidden: bool,
}

pub fn run(root: Root) -> Result<(), String> {
    let event_loop = EventLoop::<Done>::with_user_event().build().map_err(|e| e.to_string())?;
    let now = Instant::now();
    let prefs = Prefs::load(&prefs::path());
    let machine = Machine::read(&root);
    let services = Services::system(&root);
    let can = Can { helper: apply::helper_installed() };
    let kept = redpoint::saved::read(&root);
    let rows = rows::build(&machine, &services, &prefs, can, &kept);
    let mut anims = Anims::new(now);
    anims.tau = prefs.tau();
    let mut app = App {
        wayland: false,
        update: if prefs.on(super::prefs::P::Updates) { update::Status::NotYet } else { update::Status::Off },
        kept,
        proxy: event_loop.create_proxy(),
        pending: None,
        can,
        shown: None,
        view: View::new(&prefs, now),
        root,
        machine,
        services,
        rows,
        prefs,
        font: UiFont::new(),
        anims,
        mouse: PhysicalPosition::new(-1.0, -1.0),
        mods: ModifiersState::empty(),
        read_at: now,
        services_at: now,
        save_at: None,
        last_frame: now,
        dirty: true,
        hidden: false,
    };
    if let Some(first) = app.rows.first() {
        app.view.section = first.section;
    }
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

impl App {
    fn rebuild(&mut self) {
        self.rows = rows::build(&self.machine, &self.services, &self.prefs, self.can, &self.kept);
        // The update row goes just before Redpoint's own row at the end of System.
        let at = self.rows.iter().position(|r| r.id == Rid::Info(9)).unwrap_or(self.rows.len());
        self.rows.insert(at, rows::update_row(&self.update));
        // Show a change as made while it is applied, so the control does not jump back.
        if let Some((rid, ctl)) = &self.pending {
            if let Some(row) = self.rows.iter_mut().find(|r| r.id == *rid) {
                row.ctl = ctl.clone();
                row.busy = true;
            }
        }
        self.dirty = true;
    }

    fn outcome(&mut self, o: Outcome, now: Instant) {
        match o {
            Outcome::Nothing => {}
            Outcome::Prefs => self.prefs_changed(now),
            Outcome::Edit(rid, edit) => self.change(rid, edit, now),
        }
    }

    /// Applies a hardware change on its own thread. The row shows it straight away and pulses until done.
    fn change(&mut self, rid: Rid, edit: Edit, now: Instant) {
        if self.pending.is_some() {
            return self.view.say("Still applying the last change.", now);
        }
        let Some(row) = self.rows.iter().find(|r| r.id == rid) else { return };
        let Some((job, ctl)) = apply::plan(row, edit, &self.machine, &self.services) else { return };
        if matches!(job, Job::Helper(_)) && !apply::helper_installed() {
            return self.view.say(rows::NO_HELPER, now);
        }
        self.pending = Some((rid, ctl));
        self.rebuild();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(Done::Applied(apply::run(&job)));
        });
    }

    /// Reads everything again, now rather than at the next refresh.
    fn reread(&mut self, now: Instant) {
        self.read_at = now;
        self.services_at = now;
        self.machine = Machine::read(&self.root);
        self.services = Services::system(&self.root);
        self.can = Can { helper: apply::helper_installed() };
        self.kept = redpoint::saved::read(&self.root);
        self.rebuild();
    }

    /// Checks for an update on its own thread, if checking is on and a day has passed.
    fn maybe_check(&mut self) {
        if !self.prefs.on(super::prefs::P::Updates) {
            self.update = update::Status::Off;
            return;
        }
        if matches!(self.update, update::Status::Off) {
            self.update = update::Status::NotYet;
        }
        let Some(repo) = update::repository() else { return };
        if !update::due() || matches!(self.update, update::Status::Checking) {
            return;
        }
        self.update = update::Status::Checking;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(Done::Update(update::check(&repo)));
        });
    }

    fn prefs_changed(&mut self, now: Instant) {
        self.anims.tau = self.prefs.tau();
        self.save_at = Some(now + SAVE_AFTER);
        self.maybe_check();
        self.rebuild();
    }

    fn save(&mut self) {
        self.save_at = None;
        if let Err(e) = self.prefs.save(&prefs::path()) {
            eprintln!("redpoint: could not save settings: {e}");
        }
    }

    fn cursor(&self) {
        if let Some(s) = &self.shown {
            let icon = if self.view.over_text() {
                CursorIcon::Text
            } else if self.view.pointing() || self.view.dragging() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            };
            s.window.set_cursor(icon);
        }
    }

    fn draw(&mut self) {
        let Some(s) = &mut self.shown else { return };
        let size = s.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        if s.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = s.surface.buffer_mut() else { return };
        let now = Instant::now();
        self.anims.begin(now);
        {
            let mut canvas = Canvas::new(&mut buf, size.width as usize, size.height as usize);
            let mut cx = Ctx {
                rows: &self.rows,
                machine: &self.machine,
                prefs: &self.prefs,
                font: &mut self.font,
                anims: &mut self.anims,
                dpi: if self.wayland { s.window.scale_factor() as f32 } else { 1.0 },
                now,
            };
            self.view.draw(&mut canvas, &mut cx);
        }
        if let Err(e) = buf.present() {
            eprintln!("redpoint: could not show a frame: {e}");
        }
        self.last_frame = now;
        self.dirty = false;
        // The view may have moved under a still pointer.
        if self.view.hover_at(self.mouse.x as i32, self.mouse.y as i32) {
            self.dirty = true;
            self.cursor();
        }
    }

    fn key(&mut self, key: Key, text: Option<String>, now: Instant, el: &ActiveEventLoop) {
        let ctrl = self.mods.control_key();
        match key.as_ref() {
            Key::Character("q" | "w") if ctrl => el.exit(),
            Key::Character("f") if ctrl => self.view.search_focus = true,
            Key::Named(NamedKey::Escape) => {
                if !self.view.escape() {
                    el.exit();
                }
            }
            Key::Named(NamedKey::Backspace) => self.view.backspace(now),
            Key::Named(NamedKey::Tab) if self.mods.shift_key() => self.view.step(&self.rows, -1, &mut self.anims),
            Key::Named(NamedKey::Tab) => self.view.step(&self.rows, 1, &mut self.anims),
            Key::Named(NamedKey::ArrowDown) => self.view.scroll_by(60.0),
            Key::Named(NamedKey::ArrowUp) => self.view.scroll_by(-60.0),
            Key::Named(NamedKey::PageDown) | Key::Named(NamedKey::Space) if !self.view.search_focus => {
                self.view.scroll_by(400.0)
            }
            Key::Named(NamedKey::PageUp) => self.view.scroll_by(-400.0),
            Key::Named(NamedKey::Home) => self.view.scroll_by(-1e9),
            Key::Named(NamedKey::End) => self.view.scroll_by(1e9),
            _ if !ctrl => {
                // Typing anywhere searches.
                if let Some(t) = text.filter(|t| t.chars().all(|c| !c.is_control()) && !t.is_empty()) {
                    self.view.type_text(&t, now);
                }
            }
            _ => {}
        }
        self.dirty = true;
    }
}

impl ApplicationHandler<Done> for App {
    fn user_event(&mut self, _: &ActiveEventLoop, done: Done) {
        let now = Instant::now();
        match done {
            Done::Applied(result) => {
                self.pending = None;
                if let Err(e) = result {
                    self.view.say(&e, now);
                }
                self.reread(now);
            }
            Done::Update(status) => {
                if matches!(status, update::Status::UpToDate | update::Status::Available(_)) {
                    update::mark_checked();
                }
                self.update = status;
                self.rebuild();
            }
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.shown.is_some() {
            return;
        }
        self.wayland = el.is_wayland();
        // The window opens at a size to match its contents. On Wayland the compositor scales logical sizes; on
        // X11 Redpoint draws at 1x, so the size is in real pixels.
        let k = self.prefs.scale() as f64;
        let px = |w: f64, h: f64| -> Size {
            if self.wayland {
                LogicalSize::new(w * k, h * k).into()
            } else {
                PhysicalSize::new((w * k).round() as u32, (h * k).round() as u32).into()
            }
        };
        let attrs = Window::default_attributes()
            .with_title("Redpoint")
            .with_inner_size(px(820.0, 640.0))
            .with_min_inner_size(px(480.0, 380.0))
            .with_window_icon(Icon::from_rgba(super::logo::rgba(64), 64, 64).ok());
        // The name the desktop groups windows and finds the icon by, on either display system.
        let attrs = WindowAttributesExtX11::with_name(attrs, "redpoint", "redpoint");
        let attrs = WindowAttributesExtWayland::with_name(attrs, "redpoint", "redpoint");
        let made = el.create_window(attrs).map_err(|e| e.to_string()).and_then(|window| {
            let window = Rc::new(window);
            let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
            let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
            Ok(Shown { window, surface })
        });
        match made {
            Ok(shown) => {
                shown.window.request_redraw();
                self.shown = Some(shown);
                self.maybe_check();
                self.rebuild();
            }
            Err(e) => {
                eprintln!("redpoint: could not open a window: {e}");
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let now = Instant::now();
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.dirty = true,
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Occluded(hidden) => {
                self.hidden = hidden;
                // Catch up straight away when it shows again.
                self.read_at = now - Duration::from_secs(60);
                self.dirty = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = position;
                if self.view.dragging() && self.view.drag_to(&self.rows, &mut self.prefs, position.x as i32) {
                    self.prefs_changed(now);
                }
                if self.view.hover_at(position.x as i32, position.y as i32) || self.view.dragging() {
                    self.dirty = true;
                    self.cursor();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.mouse = PhysicalPosition::new(-1.0, -1.0);
                self.dirty |= self.view.hover_at(-1, -1);
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let (x, y) = (self.mouse.x as i32, self.mouse.y as i32);
                let o = self.view.press(&self.rows, &mut self.prefs, &mut self.anims, x, y, now);
                self.outcome(o, now);
                self.dirty = true;
                self.cursor();
            }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
                let o = self.view.release();
                self.outcome(o, now);
                self.dirty = true;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let px = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 60.0,
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                };
                self.view.scroll_by(px);
                self.dirty = true;
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key(event.logical_key, event.text.map(|t| t.to_string()), now, el);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if self.save_at.is_some_and(|t| now >= t) {
            self.save();
        }
        if self.hidden {
            el.set_control_flow(self.save_at.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
            return;
        }
        let every = Duration::from_secs(self.prefs.refresh_secs());
        if now >= self.read_at + every {
            self.read_at = now;
            self.machine = Machine::read(&self.root);
            if now >= self.services_at + SERVICES_EVERY {
                self.services_at = now;
                self.services = Services::system(&self.root);
                self.can = Can { helper: apply::helper_installed() };
                self.kept = redpoint::saved::read(&self.root);
            }
            self.rebuild();
        }
        let moving = self.anims.busy() || self.anims.counting() || View::pulsing(&self.rows);
        let frame = if self.anims.busy() || self.dirty { FRAME } else { CALM_FRAME };
        if self.view.wake(now).is_some_and(|t| t <= now) {
            self.dirty = true;
        }
        if (self.dirty || moving) && now >= self.last_frame + frame {
            if let Some(s) = &self.shown {
                s.window.request_redraw();
            }
        }
        // Sleep until the next thing that needs doing.
        let mut next = self.read_at + every;
        if let Some(t) = self.save_at {
            next = next.min(t);
        }
        if let Some(t) = self.view.wake(now) {
            next = next.min(t);
        }
        if self.dirty || moving {
            next = next.min(self.last_frame + frame);
        }
        el.set_control_flow(ControlFlow::WaitUntil(next.max(now + Duration::from_millis(1))));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if self.save_at.is_some() {
            self.save();
        }
        self.shown = None;
    }
}

/// What `--snapshot` draws.
pub struct Shot {
    pub path: String,
    pub size: (usize, usize),
    pub section: Option<String>,
    pub search: Option<String>,
    /// How far into the window's life, in milliseconds. Small values catch transitions halfway.
    pub at_ms: u64,
    /// `key = value` lines, as in the settings file. Your own settings file is not read.
    pub prefs: String,
}

/// Draws the window into a PNG without opening it, stepping time on 16 ms at a time.
pub fn snapshot(root: Root, shot: Shot) -> Result<(), String> {
    let start = Instant::now();
    let prefs = Prefs::parse(&shot.prefs);
    let machine = Machine::read(&root);
    let services = Services::system(&root);
    let rows = rows::build(
        &machine,
        &services,
        &prefs,
        Can { helper: apply::helper_installed() },
        &redpoint::saved::read(&root),
    );
    let mut anims = Anims::new(start);
    anims.tau = prefs.tau();
    let mut view = View::new(&prefs, start);
    let mut font = UiFont::new();
    if let Some(first) = rows.first() {
        view.section = first.section;
    }
    if let Some(name) = &shot.section {
        let found = rows::Section::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name));
        view.go(found.ok_or(format!("no section called {name}"))?, &mut anims);
    }
    if let Some(q) = &shot.search {
        view.type_text(q, start);
    }
    let (w, h) = shot.size;
    let mut buf = vec![0u32; w * h];
    for frame in 0..=shot.at_ms / 16 {
        let now = start + Duration::from_millis(frame * 16);
        anims.begin(now);
        let mut canvas = Canvas::new(&mut buf, w, h);
        let mut cx =
            Ctx { rows: &rows, machine: &machine, prefs: &prefs, font: &mut font, anims: &mut anims, dpi: 1.0, now };
        view.draw(&mut canvas, &mut cx);
    }
    super::png::write(&shot.path, &buf, None, w, h).map_err(|e| e.to_string())
}
