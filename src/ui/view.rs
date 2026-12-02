//! What is inside the window. One function lays out and draws it, so what is clicked always matches what is
//! shown. Everything that changes glides through `Anims`.

use super::anim::Anims;
use super::canvas::{fade, mix, Canvas, Rect};
use super::font::{Face, UiFont};
use super::prefs::{def, Palette, Prefs, P};
use super::rows::{Ctl, Rid, Row, Section};
use redpoint::machine::Machine;
use std::time::{Duration, Instant};
use swash::zeno::{Command, Transform, Vector};

const TOAST_FOR: Duration = Duration::from_millis(2600);

/// Something that can be pointed at.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hot {
    Nav(Section),
    Search,
    Clear,
    Choice(Rid, usize),
    Toggle(Rid),
    Slider(Rid),
    Swatch(Rid, usize),
    Reset(Rid),
    Range(Rid),
    /// The "75–80% for long life" button.
    Preset(Rid),
}

impl Hot {
    fn rid(self) -> Option<Rid> {
        match self {
            Hot::Choice(r, _)
            | Hot::Toggle(r)
            | Hot::Slider(r)
            | Hot::Swatch(r, _)
            | Hot::Reset(r)
            | Hot::Range(r)
            | Hot::Preset(r) => Some(r),
            Hot::Nav(_) | Hot::Search | Hot::Clear => None,
        }
    }
}

/// A hardware change for the app to apply.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edit {
    Choice(usize),
    Range(i32, i32),
    Value(i32),
    Toggle(bool),
}

pub enum Outcome {
    Nothing,
    Prefs,
    Edit(Rid, Edit),
}

/// Charge limits being dragged: which row, the values now, which knob, and where they started.
#[derive(Clone, Copy)]
struct RangeDrag {
    rid: Rid,
    lo: i32,
    hi: i32,
    knob_hi: bool,
    from: (i32, i32),
}

/// A hardware slider being dragged: its row, the value now, and the value it started at.
#[derive(Clone, Copy)]
struct Slide {
    rid: Rid,
    value: i32,
    from: i32,
}

/// What is happening right now that drawing needs to know.
#[derive(Clone, Copy)]
struct Live {
    drag: Option<Rid>,
    range: Option<(Rid, i32, i32)>,
    slide: Option<(Rid, i32)>,
    /// Seconds since the window opened, for the pulsing dot.
    t: f32,
}

pub struct Ctx<'a> {
    pub rows: &'a [Row],
    pub machine: &'a Machine,
    pub prefs: &'a Prefs,
    pub font: &'a mut UiFont,
    pub anims: &'a mut Anims,
    /// The screen's scale.
    pub dpi: f32,
    pub now: Instant,
}

pub struct View {
    pub section: Section,
    pub query: String,
    pub search_focus: bool,
    scroll: f32,
    max_scroll: f32,
    items: Vec<(Rect, Hot)>,
    pub hover: Option<Hot>,
    drag: Option<Rid>,
    range: Option<RangeDrag>,
    slide: Option<Slide>,
    born: Instant,
    toast: Option<(String, Instant)>,
    switches: u32,
    pal_from: Palette,
    pal_to: Palette,
    pal_changes: u32,
    typed: Instant,
}

impl View {
    pub fn new(prefs: &Prefs, now: Instant) -> View {
        View {
            section: Section::Battery,
            query: String::new(),
            search_focus: false,
            scroll: 0.0,
            max_scroll: 0.0,
            items: vec![],
            hover: None,
            drag: None,
            range: None,
            slide: None,
            born: now,
            toast: None,
            switches: 0,
            pal_from: prefs.palette(),
            pal_to: prefs.palette(),
            pal_changes: 0,
            typed: now,
        }
    }

    /// Shows a short message at the bottom.
    pub fn say(&mut self, text: &str, now: Instant) {
        self.toast = Some((text.to_string(), now));
    }

    /// When the window should draw again even if nothing happens: the caret's blink and the message's end.
    pub fn wake(&self, now: Instant) -> Option<Instant> {
        let blink = self.search_focus.then(|| now + Duration::from_millis(530));
        let toast = self.toast.as_ref().map(|(_, at)| *at + TOAST_FOR).filter(|t| *t > now);
        [blink, toast].into_iter().flatten().min()
    }

    pub fn go(&mut self, s: Section, anims: &mut Anims) {
        if s != self.section || !self.query.is_empty() {
            self.section = s;
            self.query.clear();
            self.switches += 1;
            self.scroll = 0.0;
            anims.set("scroll", 0.0);
        }
    }

    /// Moves to the next or previous section that has rows.
    pub fn step(&mut self, rows: &[Row], by: i32, anims: &mut Anims) {
        let have: Vec<Section> = Section::ALL.into_iter().filter(|s| rows.iter().any(|r| r.section == *s)).collect();
        let at = have.iter().position(|s| *s == self.section).unwrap_or(0) as i32;
        let next = (at + by).rem_euclid(have.len().max(1) as i32) as usize;
        if let Some(&s) = have.get(next) {
            self.go(s, anims);
        }
    }

    pub fn type_text(&mut self, text: &str, now: Instant) {
        self.search_focus = true;
        self.query.push_str(text);
        self.typed = now;
        self.scroll = 0.0;
    }

    pub fn backspace(&mut self, now: Instant) {
        self.query.pop();
        self.typed = now;
    }

    pub fn escape(&mut self) -> bool {
        let had = !self.query.is_empty() || self.search_focus;
        self.query.clear();
        self.search_focus = false;
        had
    }

    pub fn scroll_by(&mut self, px: f32) {
        self.scroll = (self.scroll + px).clamp(0.0, self.max_scroll);
    }

    pub fn hover_at(&mut self, x: i32, y: i32) -> bool {
        let hot = self.items.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h);
        let changed = hot != self.hover;
        self.hover = hot;
        changed
    }

    pub fn pointing(&self) -> bool {
        matches!(self.hover, Some(h) if !matches!(h, Hot::Search))
    }

    pub fn over_text(&self) -> bool {
        self.hover == Some(Hot::Search)
    }

    pub fn press(
        &mut self,
        rows: &[Row],
        prefs: &mut Prefs,
        anims: &mut Anims,
        x: i32,
        y: i32,
        now: Instant,
    ) -> Outcome {
        self.hover_at(x, y);
        self.search_focus = self.hover == Some(Hot::Search) || (self.search_focus && self.hover == Some(Hot::Clear));
        let Some(hot) = self.hover else { return Outcome::Nothing };
        match hot {
            Hot::Nav(s) => self.go(s, anims),
            Hot::Clear => {
                self.query.clear();
                self.typed = now;
            }
            Hot::Search => {}
            _ => {}
        }
        let Some(row) = hot.rid().and_then(|rid| rows.iter().find(|r| r.id == rid)) else { return Outcome::Nothing };
        if let Some(why) = &row.lock {
            self.say(why, now);
            return Outcome::Nothing;
        }
        if row.busy {
            self.say("Still applying the last change.", now);
            return Outcome::Nothing;
        }
        let pref = |o: bool| if o { Outcome::Prefs } else { Outcome::Nothing };
        match (hot, &row.ctl) {
            (Hot::Choice(Rid::Pref(p), i) | Hot::Swatch(Rid::Pref(p), i), _) => pref(prefs.set(p, i as i32)),
            (Hot::Toggle(Rid::Pref(p)), _) => pref(prefs.set(p, !prefs.on(p) as i32)),
            (Hot::Reset(Rid::Pref(p)), _) => pref(prefs.set(p, def(p).default)),
            (Hot::Slider(rid @ Rid::Pref(_)), _) => {
                self.drag = Some(rid);
                pref(self.drag_to(rows, prefs, x))
            }
            (Hot::Choice(rid, i), Ctl::Choice(_, on)) if i != *on => Outcome::Edit(rid, Edit::Choice(i)),
            (Hot::Toggle(rid), Ctl::Toggle(on)) => Outcome::Edit(rid, Edit::Toggle(!on)),
            (Hot::Slider(rid), Ctl::Slider { value, .. }) => {
                self.slide = Some(Slide { rid, value: *value, from: *value });
                self.drag_to(rows, prefs, x);
                Outcome::Nothing
            }
            (Hot::Reset(rid @ Rid::Sensitivity), _) => Outcome::Edit(rid, Edit::Value(128)),
            (Hot::Reset(rid @ Rid::Speed), _) => Outcome::Edit(rid, Edit::Value(97)),
            (Hot::Reset(rid @ Rid::PressToSelect), _) => Outcome::Edit(rid, Edit::Toggle(false)),
            (Hot::Range(rid), Ctl::Range { lo, hi, two, .. }) => {
                // Grab whichever knob is nearer.
                let track = self.track(Hot::Range(rid));
                let v = track.map_or(*hi, |t| value_at(t, x));
                let knob_hi = !two || (v - hi).abs() <= (v - lo).abs();
                self.range = Some(RangeDrag { rid, lo: *lo, hi: *hi, knob_hi, from: (*lo, *hi) });
                self.drag_to(rows, prefs, x);
                Outcome::Nothing
            }
            (Hot::Preset(rid), _) => Outcome::Edit(rid, Edit::Range(75, 80)),
            (Hot::Reset(rid), Ctl::Range { .. }) => Outcome::Edit(rid, Edit::Range(0, 100)),
            (Hot::Reset(rid), Ctl::Choice(..)) => match row.values.iter().skip(1).position(|v| v == "auto") {
                Some(i) => Outcome::Edit(rid, Edit::Choice(i)),
                None => Outcome::Nothing,
            },
            _ => Outcome::Nothing,
        }
    }

    fn track(&self, hot: Hot) -> Option<Rect> {
        self.items.iter().find(|(_, h)| *h == hot).map(|(r, _)| *r)
    }

    /// Returns true when a preference changed.
    pub fn drag_to(&mut self, rows: &[Row], prefs: &mut Prefs, x: i32) -> bool {
        if let Some(mut d) = self.slide {
            let track = self.track(Hot::Slider(d.rid));
            if let (Some(t), Some(Ctl::Slider { min, max, .. })) =
                (track, rows.iter().find(|r| r.id == d.rid).map(|r| &r.ctl))
            {
                let f = ((x - t.x) as f32 / t.w.max(1) as f32).clamp(0.0, 1.0);
                d.value = *min + (f * (*max - *min) as f32).round() as i32;
                self.slide = Some(d);
            }
            return false;
        }
        if let Some(mut d) = self.range {
            if let Some(t) = self.track(Hot::Range(d.rid)) {
                let v = value_at(t, x);
                if d.knob_hi {
                    d.hi = v.clamp(d.lo + 1, 100).max(1);
                } else {
                    d.lo = v.clamp(0, d.hi - 1);
                }
                self.range = Some(d);
            }
            return false;
        }
        let Some(rid @ Rid::Pref(p)) = self.drag else { return false };
        let Some(track) = self.track(Hot::Slider(rid)) else { return false };
        let Some(Ctl::Slider { min, max, .. }) = rows.iter().find(|r| r.id == rid).map(|r| &r.ctl) else {
            return false;
        };
        let t = ((x - track.x) as f32 / track.w.max(1) as f32).clamp(0.0, 1.0);
        prefs.set(p, *min + (t * (*max - *min) as f32).round() as i32)
    }

    /// Letting go of charge limits applies them.
    pub fn release(&mut self) -> Outcome {
        self.drag = None;
        if let Some(d) = self.slide.take() {
            return if d.value != d.from { Outcome::Edit(d.rid, Edit::Value(d.value)) } else { Outcome::Nothing };
        }
        match self.range.take() {
            Some(d) if (d.lo, d.hi) != d.from => Outcome::Edit(d.rid, Edit::Range(d.lo, d.hi)),
            _ => Outcome::Nothing,
        }
    }

    /// Something is being applied, so the dot keeps pulsing.
    pub fn pulsing(rows: &[Row]) -> bool {
        rows.iter().any(|r| r.busy)
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some() || self.range.is_some() || self.slide.is_some()
    }

    pub fn draw(&mut self, c: &mut Canvas, cx: &mut Ctx) {
        let a = &mut *cx.anims;
        // A theme or accent change crossfades every color.
        let want = cx.prefs.palette();
        if want != self.pal_to {
            // Start from wherever the last fade had got to.
            let t = a.paced(("palette", self.pal_changes), 0.0, 1.0, 2.0);
            self.pal_from = Palette::mix(&self.pal_from, &self.pal_to, t);
            self.pal_to = want;
            self.pal_changes += 1;
        }
        let t = if self.pal_changes == 0 { 1.0 } else { a.paced(("palette", self.pal_changes), 0.0, 1.0, 2.0) };
        let pal = Palette::mix(&self.pal_from, &self.pal_to, t);
        // Text size glides too, so the whole window grows smoothly.
        let k = a.slow("scale", cx.prefs.scale(), 1.6) * cx.dpi;
        let open = a.paced("opened", 0.0, 1.0, 2.5);

        let (w, h) = (c.w, c.clip.h);
        c.fill(Rect::new(0, 0, w, h), pal.bg);
        self.items.clear();
        let live = Live {
            drag: self.drag,
            range: self.range.map(|d| (d.rid, d.lo, d.hi)),
            slide: self.slide.map(|d| (d.rid, d.value)),
            t: cx.now.duration_since(self.born).as_secs_f32(),
        };
        let mut p = Painter { c, f: cx.font, a: cx.anims, pal, k, items: &mut self.items, hover: self.hover, live };
        let s = |n: f32| (n * k).round() as i32;

        // Top bar.
        let top = s(50.0);
        let alpha = fade(255, open);
        p.c.dot(s(22.0) as f32, top as f32 / 2.0, 5.0 * k, pal.accent, alpha);
        let x = p.f.draw(p.c, "Redpoint", s(34.0), top / 2 + s(4.5), 13.5 * k, Face::Bold, pal.text, alpha);
        let model = &cx.machine.model.name;
        let search_w = s(210.0).min(w / 3);
        let room = w - x - search_w - s(50.0);
        let model = p.f.fit(if model.is_empty() { "Not a ThinkPad" } else { model }, 13.0 * k, Face::Regular, room);
        p.f.draw(p.c, &model, x + s(10.0), top / 2 + s(4.5), 13.0 * k, Face::Regular, pal.dim, alpha);
        search_box(
            &mut p,
            Rect::new(w - search_w - s(18.0), top / 2 - s(15.0), search_w, s(30.0)),
            cx.now,
            &self.query,
            self.search_focus,
            self.typed,
        );

        // The summary strip folds away when turned off.
        let strip_on = p.a.to("strip", cx.prefs.on(P::Strip) as i32 as f32);
        let strip_h = (s(66.0) as f32 * strip_on).round() as i32;
        p.c.fill(Rect::new(0, top, w, 1), pal.line);
        if strip_h > 0 {
            p.c.clipped(Rect::new(0, top + 1, w, strip_h), |c| {
                let mut q = Painter { c, f: p.f, a: p.a, pal, k, items: p.items, hover: p.hover, live: p.live };
                strip(&mut q, cx.machine, cx.prefs, Rect::new(0, top + 1, w, strip_h), fade(255, strip_on * open));
            });
            p.c.fill(Rect::new(0, top + 1 + strip_h, w, 1), pal.line);
        }
        let body = Rect::new(0, top + 2 + strip_h, w, h - top - 2 - strip_h);

        // Sections down the left.
        let nav_w = s(156.0);
        p.c.fill(Rect::new(nav_w, body.y, 1, body.h), pal.line);
        let searching = !self.query.trim().is_empty();
        let mut y = body.y + s(12.0);
        let mut marker = None;
        for (i, sec) in Section::ALL.into_iter().filter(|sec| cx.rows.iter().any(|r| r.section == *sec)).enumerate() {
            let r = Rect::new(0, y, nav_w, s(34.0));
            let on = !searching && sec == self.section;
            let lit = p.a.to(("nav", sec), on as i32 as f32);
            let hov = p.a.to(("navhover", sec), (self.hover == Some(Hot::Nav(sec))) as i32 as f32);
            p.c.round(Rect::new(s(8.0), y + s(2.0), nav_w - s(16.0), r.h - s(4.0)), s(7.0), pal.text, fade(14, hov));
            // Each item slides in a little after the one above it when the window opens.
            let enter = p.a.paced(("navin", i), 0.0, 1.0, 1.5 + i as f32 * 0.6);
            let dx = ((1.0 - enter) * 12.0 * k) as i32;
            let color = mix(pal.dim, pal.text, lit.max(hov * 0.6));
            p.f.draw(
                p.c,
                sec.name(),
                s(34.0) - dx,
                y + r.h / 2 + s(4.5),
                13.0 * k,
                Face::Regular,
                color,
                fade(255, enter * open),
            );
            if on {
                marker = Some(y + r.h / 2);
            }
            p.items.push((r, Hot::Nav(sec)));
            y += r.h;
        }
        // The marker dot slides between sections and shrinks away while searching.
        let my = p.a.to("marker_y", marker.unwrap_or(body.y + s(29.0)) as f32);
        let mr = p.a.to("marker_r", if marker.is_some() { 3.5 } else { 0.0 });
        p.c.dot(s(22.0) as f32, my, mr * k, pal.accent, alpha);

        // The rows.
        let area = Rect::new(nav_w + 1, body.y, w - nav_w - 1, body.h);
        let content_in = p.a.from(("content", self.switches), 0.0, 1.0);
        let scroll = p.a.slow("scroll", self.scroll, 1.4);
        let shown_h = p.c.clipped(area, |c| {
            let mut q = Painter { c, f: p.f, a: p.a, pal, k, items: p.items, hover: p.hover, live: p.live };
            let pad = s(24.0);
            let dy = ((1.0 - content_in) * 16.0 * k) as i32;
            let r = Rect::new(area.x + pad, area.y + s(4.0) - scroll.round() as i32 + dy, area.w - pad * 2, 0);
            rows(&mut q, cx.rows, cx.prefs, r, self.section, &self.query, fade(255, content_in * open))
        });
        self.max_scroll = (shown_h - area.h + s(24.0)).max(0) as f32;
        self.scroll = self.scroll.min(self.max_scroll);

        // A thin scroll thumb, only while there is somewhere to scroll.
        if self.max_scroll > 0.0 {
            let frac = area.h as f32 / (area.h as f32 + self.max_scroll);
            let th = (area.h as f32 * frac).max(24.0 * k);
            let ty = area.y as f32 + (area.h as f32 - th) * (scroll / self.max_scroll).clamp(0.0, 1.0);
            p.c.round(Rect::new(w - s(6.0), ty as i32 + s(3.0), s(3.0), th as i32 - s(6.0)), s(2.0), pal.faint, 160);
        }

        // The message at the bottom rises and fades.
        let live = self.toast.as_ref().is_some_and(|(_, at)| cx.now.duration_since(*at) < TOAST_FOR);
        let shown = p.a.to("toast", live as i32 as f32);
        if let Some((text, _)) = &self.toast {
            if shown > 0.0 {
                let lines = p.f.wrap(text, 12.5 * k, (w - s(80.0)).min(s(460.0)));
                let tw = lines.iter().map(|l| p.f.width(l, 12.5 * k, Face::Regular)).max().unwrap_or(0) + s(28.0);
                let th = lines.len() as i32 * s(18.0) + s(16.0);
                let ty = h - th - s(16.0) + ((1.0 - shown) * 18.0 * k) as i32;
                let r = Rect::new((w - tw) / 2, ty, tw, th);
                p.c.round(r, s(9.0), pal.text, fade(240, shown));
                for (i, l) in lines.iter().enumerate() {
                    let ly = r.y + s(8.0) + s(13.0) + i as i32 * s(18.0);
                    p.f.draw(p.c, l, r.x + s(14.0), ly, 12.5 * k, Face::Regular, pal.bg, fade(255, shown));
                }
            }
        }
        if !live && shown == 0.0 {
            self.toast = None;
        }
    }
}

fn search_box(p: &mut Painter, r: Rect, now: Instant, query: &str, focus: bool, typed: Instant) {
    let (k, pal) = (p.k, p.pal);
    let s = |n: f32| (n * k).round() as i32;
    let ring = p.a.to("search_focus", focus as i32 as f32);
    let hov = p.a.to("search_hover", (p.hover == Some(Hot::Search)) as i32 as f32);
    p.c.round(r, s(8.0), pal.panel, 255);
    p.c.outline(r, s(8.0), mix(mix(pal.line, pal.faint, hov), pal.accent, ring), 255);
    p.items.push((r, Hot::Search));
    let base = r.y + r.h / 2 + s(4.5);
    let empty = p.a.to("search_empty", query.is_empty() as i32 as f32);
    p.f.draw(
        p.c,
        "Search settings",
        r.x + s(12.0) + ((1.0 - empty) * 8.0 * k) as i32,
        base,
        12.5 * k,
        Face::Regular,
        pal.faint,
        fade(255, empty),
    );
    let room = r.w - s(44.0);
    let mut text = query.to_string();
    while p.f.width(&text, 12.5 * k, Face::Regular) > room {
        text.remove(0);
    }
    let end = p.f.draw(p.c, &text, r.x + s(12.0), base, 12.5 * k, Face::Regular, pal.text, 255);
    // The caret fades in and out rather than blinking hard, and stays solid while typing.
    let phase = (now.duration_since(typed).as_millis() / 530).is_multiple_of(2);
    let caret = p.a.slow("caret", (focus && phase) as i32 as f32, 0.8);
    p.c.tint(Rect::new(end + 1, r.y + s(8.0), s(1.2).max(1), r.h - s(16.0)), pal.accent, fade(255, caret));
    let clear = p.a.to("clear", (!query.is_empty()) as i32 as f32);
    if clear > 0.0 {
        let cr = Rect::new(r.right() - s(28.0), r.y, s(28.0), r.h);
        let ch = p.a.to("clear_hover", (p.hover == Some(Hot::Clear)) as i32 as f32);
        let (cx, cy, d) = (cr.x as f32 + cr.w as f32 / 2.0, cr.y as f32 + cr.h as f32 / 2.0, 3.5 * k * clear);
        let color = mix(pal.dim, pal.text, ch);
        p.stroke(&[(cx - d, cy - d), (cx + d, cy + d)], 1.4 * k, color, fade(255, clear));
        p.stroke(&[(cx - d, cy + d), (cx + d, cy - d)], 1.4 * k, color, fade(255, clear));
        p.items.push((cr, Hot::Clear));
    }
}

struct Painter<'c, 'b, 'x> {
    c: &'x mut Canvas<'c>,
    f: &'x mut UiFont,
    a: &'x mut Anims,
    pal: Palette,
    k: f32,
    items: &'b mut Vec<(Rect, Hot)>,
    hover: Option<Hot>,
    live: Live,
}

impl Painter<'_, '_, '_> {
    fn hot(&mut self, r: Rect, h: Hot) {
        let r = r.intersect(self.c.clip);
        if !r.empty() {
            self.items.push((r, h));
        }
    }

    fn hovered(&mut self, h: Hot) -> f32 {
        self.a.to(("hover", h), (self.hover == Some(h)) as i32 as f32)
    }

    fn stroke(&mut self, points: &[(f32, f32)], width: f32, color: u32, a: u32) {
        let mut cmds = Vec::with_capacity(points.len());
        for (i, &(x, y)) in points.iter().enumerate() {
            let v = Vector::new(x, y);
            cmds.push(if i == 0 { Command::MoveTo(v) } else { Command::LineTo(v) });
        }
        self.c.stroke(&cmds, width, Transform::translation(0.0, 0.0), color, a);
    }
}

/// Battery, health, CPU and fan, with numbers that count to their new values.
fn strip(p: &mut Painter, m: &Machine, prefs: &Prefs, r: Rect, alpha: u32) {
    let (k, pal) = (p.k, p.pal);
    let s = |n: f32| (n * k).round() as i32;
    let b = m.batteries.first();
    let cpu = m.cpu_celsius();
    let ssd = m.temps.iter().find(|t| t.chip == "nvme").map(|t| t.celsius);
    let fan = m.fan.as_ref();
    let stats: [(&str, Option<f32>, String); 4] = [
        (
            "BATTERY",
            b.and_then(|b| b.percent).map(|v| v as f32),
            b.map(|b| {
                let st = b.status.clone().unwrap_or_default().to_lowercase();
                match b.watts {
                    Some(w) if w > 0.05 => format!("{st} · {w:.1} W"),
                    _ => st,
                }
            })
            .unwrap_or_default(),
        ),
        (
            "HEALTH",
            b.and_then(|b| b.health()).map(|v| v as f32),
            b.and_then(|b| b.cycles).map(|c| format!("{c} cycles")).unwrap_or_default(),
        ),
        ("CPU", cpu.map(|v| v as f32), ssd.map(|t| format!("SSD {}", prefs.temp(t))).unwrap_or_default()),
        (
            "FAN",
            fan.and_then(|f| f.rpm).map(|v| v as f32),
            fan.map(|f| format!("RPM · {}", f.level.as_deref().unwrap_or("?"))).unwrap_or_default(),
        ),
    ];
    let cols = stats.len() as i32;
    let face = if prefs.on(P::MonoNumbers) { Face::Mono } else { Face::Regular };
    for (i, (label, value, sub)) in stats.iter().enumerate() {
        let x = r.x + r.w * i as i32 / cols;
        if i > 0 {
            p.c.fill(Rect::new(x, r.y, 1, r.h), pal.line);
        }
        let tx = x + s(18.0);
        p.f.draw(p.c, label, tx, r.y + s(19.0), 10.5 * k, Face::Regular, pal.dim, alpha);
        let big = match value {
            Some(v) => {
                // Counts to the new reading; a change too small to show is not animated.
                let v = p.a.count(("stat", i), *v, 3.0, 1.0);
                match i {
                    0 | 1 => format!("{v:.0}%"),
                    2 => prefs.temp(v as f64),
                    _ => format!("{v:.0}"),
                }
            }
            None => "–".into(),
        };
        p.f.draw(p.c, &big, tx, r.y + s(42.0), 20.0 * k, face, pal.text, alpha);
        let room = r.w / cols - s(30.0);
        let sub = p.f.fit(&sub.to_uppercase(), 10.5 * k, Face::Regular, room);
        p.f.draw(p.c, &sub, tx, r.y + s(58.0), 10.5 * k, Face::Regular, pal.dim, alpha);
    }
}

/// Lays out and draws the rows. Returns their total height.
#[allow(clippy::too_many_arguments)]
fn rows(p: &mut Painter, rows: &[Row], prefs: &Prefs, r: Rect, section: Section, query: &str, alpha: u32) -> i32 {
    let k = p.k;
    let s = |n: f32| (n * k).round() as i32;
    let searching = !query.trim().is_empty();
    let mut y = r.y;
    let mut last_section = None;
    let mut any = false;
    for row in rows.iter().filter(|row| searching || row.section == section) {
        // While searching, rows that stop matching fold away and ones that start matching unfold.
        let want = row.matches(query) as i32 as f32;
        let shown = p.a.from(("shown", row.id), 0.0, want);
        if shown <= 0.001 {
            continue;
        }
        any |= want > 0.0;
        if last_section != Some(row.section) {
            let head = p.a.from(("head", row.section, searching), 0.0, 1.0);
            let hh = (s(38.0) as f32 * head.min(shown.max(head * want))).round() as i32;
            p.f.draw(
                p.c,
                &row.section.name().to_uppercase(),
                r.x,
                y + s(28.0),
                10.5 * k,
                Face::Regular,
                p.pal.dim,
                fade(alpha, head),
            );
            y += hh;
            last_section = Some(row.section);
        }
        let full = row_height(p, row, prefs, r.w);
        let h = (full as f32 * ease(shown)).round() as i32;
        if y + full > p.c.clip.y && y < p.c.clip.bottom() {
            let clip = Rect::new(r.x - s(8.0), y, r.w + s(16.0), h);
            p.c.clipped(clip, |c| {
                let mut q = Painter { c, f: p.f, a: p.a, pal: p.pal, k, items: p.items, hover: p.hover, live: p.live };
                draw_row(&mut q, row, prefs, Rect::new(r.x, y, r.w, full), fade(alpha, shown * shown));
            });
        }
        y += h;
    }
    let none = p.a.to("nothing", (searching && !any) as i32 as f32);
    if none > 0.0 {
        let text = format!("Nothing matches “{}”.", query.trim());
        p.f.draw(p.c, &text, r.x, r.y + s(40.0), 13.0 * k, Face::Regular, p.pal.dim, fade(alpha, none));
    }
    y - r.y
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// The control's size, by kind.
fn ctl_size(p: &mut Painter, row: &Row, prefs: &Prefs) -> (i32, i32) {
    let k = p.k;
    let s = |n: f32| (n * k).round() as i32;
    match &row.ctl {
        Ctl::Value(text, bar) => {
            let tw = value_width(p, text, prefs);
            (tw + if bar.is_some() { s(84.0) } else { 0 }, s(20.0))
        }
        Ctl::Choice(options, _) => {
            (options.iter().map(|o| p.f.width(o, 12.5 * k, Face::Regular) + s(22.0)).sum::<i32>() + 2, s(28.0))
        }
        Ctl::Toggle(_) => (s(34.0), s(20.0)),
        Ctl::Slider { .. } => (s(150.0) + s(12.0) + s(46.0), s(20.0)),
        Ctl::Range { .. } => (s(150.0) + s(12.0) + s(64.0), s(20.0)),
        Ctl::Swatches(colors, _) => (colors.len() as i32 * s(24.0), s(22.0)),
        Ctl::Notice(_) => (0, 0),
    }
}

/// A value's leading number, which may be drawn in monospace, and the words after it.
fn split_value<'t>(text: &'t str, prefs: &Prefs) -> (&'t str, &'t str) {
    let (num, rest) = text.split_at(text.find(' ').unwrap_or(text.len()));
    // Only real numbers such as "75–80%" or "3671", not a code like "20W1S2B31U".
    let numeric =
        num.starts_with(|c: char| c.is_ascii_digit()) && num.chars().all(|c| c.is_ascii_digit() || ".,%–-".contains(c));
    if !prefs.on(P::MonoNumbers) || !numeric {
        return ("", text);
    }
    (num, rest)
}

fn value_width(p: &mut Painter, text: &str, prefs: &Prefs) -> i32 {
    let (num, rest) = split_value(text, prefs);
    p.f.width(num, 13.0 * p.k, Face::Mono) + p.f.width(rest, 13.0 * p.k, Face::Regular)
}

/// Draws a value ending at `right`.
fn draw_value(p: &mut Painter, text: &str, prefs: &Prefs, right: i32, baseline: i32, color: u32, a: u32) {
    let (num, rest) = split_value(text, prefs);
    let x = right - value_width(p, text, prefs);
    let x = p.f.draw(p.c, num, x, baseline, 13.0 * p.k, Face::Mono, color, a);
    p.f.draw(p.c, rest, x, baseline, 13.0 * p.k, Face::Regular, color, a);
}

/// Where the parts of a row go. The control drops below the words when the window is narrow.
struct Layout {
    text_w: i32,
    help: Vec<String>,
    ctl: Rect,
    /// The "75–80% for long life" button, under the help text.
    preset: Option<Rect>,
    h: i32,
}

const PRESET: &str = "75–80% for long life";

/// The value, 0 to 100, under `x` on a charge-limit track.
fn value_at(track: Rect, x: i32) -> i32 {
    (((x - track.x) as f32 / track.w.max(1) as f32).clamp(0.0, 1.0) * 100.0).round() as i32
}

fn layout(p: &mut Painter, row: &Row, prefs: &Prefs, r: Rect) -> Layout {
    let k = p.k;
    let s = |n: f32| (n * k).round() as i32;
    let pad = s(12.0);
    if let Ctl::Notice(_) = row.ctl {
        let help = p.f.wrap(&row.label, 12.5 * k, r.w - s(28.0));
        let h = help.len() as i32 * s(18.0) + s(18.0) + pad;
        return Layout { text_w: r.w, help, ctl: Rect::default(), preset: None, h };
    }
    let (cw, ch) = ctl_size(p, row, prefs);
    let reset = s(26.0);
    let gap = s(16.0);
    let side = r.w - cw - reset - gap * 2;
    let stacked = side < s(170.0).min(r.w / 2);
    let text_w = if stacked { r.w - reset - gap } else { side };
    let help = if row.help.is_empty() { vec![] } else { p.f.wrap(&row.help, 12.0 * k, text_w) };
    let mut text_h = s(18.0) + help.len() as i32 * s(16.5);
    let preset = matches!(row.ctl, Ctl::Range { two: true, .. }).then(|| {
        let chip =
            Rect::new(r.x, r.y + pad + text_h + s(8.0), p.f.width(PRESET, 12.0 * k, Face::Regular) + s(22.0), s(24.0));
        text_h += s(8.0) + chip.h;
        chip
    });
    if stacked {
        let ctl = Rect::new(r.x, r.y + pad + text_h + s(8.0), cw.min(r.w - reset - gap), ch);
        Layout { text_w, help, ctl, preset, h: pad * 2 + text_h + s(8.0) + ch }
    } else {
        let h = pad * 2 + text_h.max(ch);
        let ctl = Rect::new(r.right() - reset - gap - cw, r.y + (h - ch) / 2, cw, ch);
        Layout { text_w, help, ctl, preset, h }
    }
}

fn row_height(p: &mut Painter, row: &Row, prefs: &Prefs, w: i32) -> i32 {
    layout(p, row, prefs, Rect::new(0, 0, w, 0)).h
}

fn draw_row(p: &mut Painter, row: &Row, prefs: &Prefs, r: Rect, alpha: u32) {
    let (k, pal) = (p.k, p.pal);
    let s = |n: f32| (n * k).round() as i32;
    let l = layout(p, row, prefs, r);
    let pad = s(12.0);
    if let Ctl::Notice(warn) = row.ctl {
        let box_r = Rect::new(r.x, r.y + pad / 2 + s(4.0), r.w, l.h - pad);
        p.c.round(box_r, s(6.0), pal.panel, alpha);
        p.c.fill(Rect::new(box_r.x, box_r.y, s(2.5).max(2), box_r.h), if warn { pal.accent } else { pal.faint });
        for (i, line) in l.help.iter().enumerate() {
            p.f.draw(
                p.c,
                line,
                box_r.x + s(14.0),
                box_r.y + s(22.0) + i as i32 * s(18.0),
                12.5 * k,
                Face::Regular,
                mix(pal.dim, pal.text, 0.75),
                alpha,
            );
        }
        return;
    }
    let dim_row = if row.editable() || row.section != Section::Look { 1.0 } else { 0.45 };
    let alpha = fade(alpha, dim_row);
    p.c.fill(Rect::new(r.x, r.y + l.h - 1, r.w, 1), pal.line);
    let label = p.f.fit(&row.label, 13.0 * k, Face::Regular, l.text_w);
    p.f.draw(p.c, &label, r.x, r.y + pad + s(13.5), 13.0 * k, Face::Regular, pal.text, alpha);
    for (i, line) in l.help.iter().enumerate() {
        p.f.draw(
            p.c,
            line,
            r.x,
            r.y + pad + s(18.0) + s(12.5) + i as i32 * s(16.5),
            12.0 * k,
            Face::Regular,
            pal.dim,
            alpha,
        );
    }
    control(p, row, prefs, l.ctl, alpha);
    if let Some(chip) = l.preset {
        preset(p, row, chip, alpha);
    }

    // While a change is applied, a dot pulses where the reset arrow goes.
    let busy = p.a.to(("busy", row.id), row.busy as i32 as f32);
    if busy > 0.0 {
        let pulse = 0.35 + 0.65 * (0.5 + 0.5 * (p.live.t * 6.0).sin());
        let (cx, cy) = ((r.right() - s(13.0)) as f32, (r.y + l.h / 2) as f32);
        p.c.dot(cx, cy, 3.5 * k * busy, pal.accent, fade(fade(alpha, busy), pulse));
    }
    // The reset arrow fades in once a setting differs from its default, and turns when pointed at.
    let reset = Hot::Reset(row.id);
    let shown = p.a.to(("modified", row.id), (row.modified && !row.busy) as i32 as f32);
    if shown > 0.0 && !matches!(row.ctl, Ctl::Value(..)) {
        let rr = Rect::new(r.right() - s(26.0), r.y + (l.h - s(26.0)) / 2, s(26.0), s(26.0));
        let hov = p.hovered(reset);
        p.c.dot(
            rr.x as f32 + rr.w as f32 / 2.0,
            rr.y as f32 + rr.h as f32 / 2.0,
            12.0 * k,
            pal.text,
            fade(fade(alpha, shown), hov * 0.08),
        );
        reset_arrow(p, rr, hov, mix(pal.dim, pal.text, hov), fade(alpha, shown));
        if shown > 0.5 {
            p.hot(rr, reset);
        }
    }
}

/// The preset button. It fills in when the limits already match it.
fn preset(p: &mut Painter, row: &Row, chip: Rect, alpha: u32) {
    let (k, pal) = (p.k, p.pal);
    let s = |n: f32| (n * k).round() as i32;
    let hot = Hot::Preset(row.id);
    let hov = p.hovered(hot);
    let on = matches!(row.ctl, Ctl::Range { lo: 75, hi: 80, .. });
    let lit = p.a.to(("preset", row.id), on as i32 as f32);
    p.c.round(chip, s(7.0), pal.text, fade(alpha, lit + hov * 0.08 * (1.0 - lit)));
    p.c.outline(chip, s(7.0), mix(mix(pal.line, pal.faint, hov), pal.text, lit), alpha);
    let color = mix(mix(pal.dim, pal.text, hov), pal.bg, lit);
    p.f.draw(p.c, PRESET, chip.x + s(11.0), chip.y + chip.h / 2 + s(4.2), 12.0 * k, Face::Regular, color, alpha);
    p.hot(chip, hot);
}

fn reset_arrow(p: &mut Painter, r: Rect, spin: f32, color: u32, a: u32) {
    let k = p.k;
    let (cx, cy, rad) = (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0, 5.5 * k);
    let turn = -spin * std::f32::consts::FRAC_PI_2;
    let pt = |ang: f32, rr: f32| (cx + rr * (ang + turn).cos(), cy + rr * (ang + turn).sin());
    let arc: Vec<(f32, f32)> = (0..=20).map(|i| pt(-0.6 + i as f32 * 0.24, rad)).collect();
    p.stroke(&arc, 1.4 * k, color, a);
    // The arrowhead at the arc's start.
    let tip = pt(-0.6, rad);
    let (bx, by) = pt(-0.95, rad + 2.6 * k);
    let (dx, dy) = pt(-0.2, rad + 3.0 * k);
    p.stroke(&[(bx, by), tip, (dx, dy)], 1.4 * k, color, a);
}

fn control(p: &mut Painter, row: &Row, prefs: &Prefs, r: Rect, alpha: u32) {
    let drag = p.live.drag;
    let (k, pal) = (p.k, p.pal);
    let s = |n: f32| (n * k).round() as i32;
    let id = row.id;
    match &row.ctl {
        Ctl::Value(text, bar) => {
            draw_value(p, text, prefs, r.right(), r.y + r.h / 2 + s(4.5), pal.text, alpha);
            if let Some(v) = bar {
                let br = Rect::new(r.x, r.y + r.h / 2 - s(1.5), s(70.0), s(3.0).max(2));
                p.c.round(br, s(2.0), pal.line, alpha);
                let t = p.a.count(("bar", id), v.clamp(0.0, 1.0), 3.0, 1.0 / br.w.max(1) as f32);
                // Only heat is a warning: a full battery is good news.
                let hot = matches!(id, Rid::Temp(_)) && *v >= 0.8;
                let color = if hot { pal.accent } else { mix(pal.dim, pal.text, 0.55) };
                p.c.round(Rect::new(br.x, br.y, (br.w as f32 * t).round() as i32, br.h), s(2.0), color, alpha);
            }
        }
        Ctl::Choice(options, on) => {
            p.c.outline(r, s(8.0), pal.line, alpha);
            let mut x = r.x + 1;
            let mut spots = vec![];
            for o in options {
                let w = p.f.width(o, 12.5 * k, Face::Regular) + s(22.0);
                spots.push((x, w));
                x += w;
            }
            // The highlight slides to the chosen option and stretches to its width.
            let (ox, ow) = spots.get(*on).copied().unwrap_or((r.x, 0));
            let hx = p.a.to(("pill_x", id), ox as f32);
            let hw = p.a.to(("pill_w", id), ow as f32);
            let pill = Rect::new(hx.round() as i32 + s(2.0), r.y + s(2.0), hw.round() as i32 - s(4.0), r.h - s(4.0));
            p.c.round(pill, s(6.0), pal.text, alpha);
            for (i, (o, (ox, ow))) in options.iter().zip(spots).enumerate() {
                let hot = Hot::Choice(id, i);
                let hov = p.hovered(hot);
                let lit = p.a.to(("lit", id, i), (i == *on) as i32 as f32);
                p.c.round(
                    Rect::new(ox + s(2.0), r.y + s(2.0), ow - s(4.0), r.h - s(4.0)),
                    s(6.0),
                    pal.text,
                    fade(alpha, hov * 0.08 * (1.0 - lit)),
                );
                let color = mix(mix(pal.dim, pal.text, hov), pal.bg, lit);
                p.f.draw(p.c, o, ox + s(11.0), r.y + r.h / 2 + s(4.5), 12.5 * k, Face::Regular, color, alpha);
                p.hot(Rect::new(ox, r.y, ow, r.h), hot);
            }
        }
        Ctl::Toggle(on) => {
            let hot = Hot::Toggle(id);
            let hov = p.hovered(hot);
            let t = p.a.to(("toggle", id), *on as i32 as f32);
            let tr = Rect::new(r.x, r.y + (r.h - s(18.0)) / 2, s(34.0), s(18.0));
            p.c.round(tr, tr.h / 2, pal.accent, fade(alpha, t * 0.18));
            p.c.outline(tr, tr.h / 2, mix(mix(pal.faint, pal.dim, hov), pal.text, t), alpha);
            let knob = 5.5 * k + hov * 0.8 * k;
            let kx = tr.x as f32 + tr.h as f32 / 2.0 + t * (tr.w - tr.h) as f32;
            p.c.dot(kx, tr.y as f32 + tr.h as f32 / 2.0, knob, mix(pal.faint, pal.accent, t), alpha);
            p.hot(r, hot);
        }
        Ctl::Slider { min, max, value, text } => {
            // While dragging, the knob and number follow the pointer; the change applies on letting go.
            let (value, text) = match p.live.slide {
                Some((rid, v)) if rid == id => (&v.clone(), &v.to_string()),
                _ => (value, text),
            };
            let hot = Hot::Slider(id);
            let track = Rect::new(r.x + s(6.0), r.y, s(150.0) - s(12.0), r.h);
            let frac = (*value - *min) as f32 / (*max - *min).max(1) as f32;
            let t = p.a.to(("slider", id), frac);
            slider_track(p, track, 0.0, t, alpha);
            let held = drag == Some(id) || p.live.slide.is_some_and(|(rid, _)| rid == id);
            let hov = p.hovered(hot).max(p.a.to(("held", id), held as i32 as f32));
            knob(p, track, t, hov, alpha);
            draw_value(p, text, prefs, r.right(), r.y + r.h / 2 + s(4.5), pal.dim, alpha);
            // Exactly the track's width, since dragging measures from it.
            p.hot(Rect::new(track.x, r.y - s(4.0), track.w, r.h + s(8.0)), hot);
        }
        Ctl::Range { lo, hi, text, two } => {
            // While dragging, the knobs follow the pointer rather than the hardware.
            let (lo, hi, text) = match p.live.range {
                Some((rid, lo, hi)) if rid == id => (lo, hi, super::rows::range_text(lo, hi)),
                _ => (*lo, *hi, text.clone()),
            };
            let track = Rect::new(r.x + s(6.0), r.y, s(150.0) - s(12.0), r.h);
            let a0 = p.a.to(("lo", id), lo as f32 / 100.0);
            let a1 = p.a.to(("hi", id), hi as f32 / 100.0);
            slider_track(p, track, if *two { a0 } else { 0.0 }, a1, alpha);
            let hot = Hot::Range(id);
            let held = p.a.to(("held", id), p.live.range.is_some_and(|(rid, ..)| rid == id) as i32 as f32);
            let hov = p.hovered(hot).max(held);
            if *two {
                knob(p, track, a0, hov, alpha);
            }
            knob(p, track, a1, hov, alpha);
            draw_value(p, &text, prefs, r.right(), r.y + r.h / 2 + s(4.5), pal.dim, alpha);
            // Exactly the track's width, since dragging measures from it.
            p.hot(Rect::new(track.x, r.y - s(4.0), track.w, r.h + s(8.0)), hot);
        }
        Ctl::Swatches(colors, on) => {
            let y = r.y as f32 + r.h as f32 / 2.0;
            for (i, color) in colors.iter().enumerate() {
                let hot = Hot::Swatch(id, i);
                let hov = p.hovered(hot);
                let cx = r.x as f32 + s(12.0) as f32 + i as f32 * s(24.0) as f32;
                let ring = p.a.to(("ring", id, i), (i == *on) as i32 as f32);
                // The ring around the chosen color grows out from the dot.
                p.c.dot(cx, y, (7.0 + 3.0 * ring) * k, pal.text, fade(alpha, ring));
                p.c.dot(cx, y, (7.0 + 3.0 * ring) * k - 1.5 * k, pal.bg, fade(alpha, ring));
                p.c.dot(cx, y, (6.0 + hov * 1.0) * k, *color, alpha);
                p.hot(Rect::new(cx as i32 - s(11.0), r.y - s(2.0), s(22.0), r.h + s(4.0)), hot);
            }
        }
        Ctl::Notice(_) => {}
    }
}

fn slider_track(p: &mut Painter, track: Rect, from: f32, to: f32, alpha: u32) {
    let s = |n: f32| (n * p.k).round() as i32;
    let y = track.y + track.h / 2 - 1;
    p.c.round(Rect::new(track.x, y, track.w, s(2.0).max(2)), 1, p.pal.line, alpha);
    let (x0, x1) = (track.x + (track.w as f32 * from) as i32, track.x + (track.w as f32 * to) as i32);
    p.c.round(Rect::new(x0, y, x1 - x0, s(2.0).max(2)), 1, p.pal.text, alpha);
}

/// The slider knob: a small accent dot, like a TrackPoint. It swells when pointed at or held.
fn knob(p: &mut Painter, track: Rect, t: f32, hov: f32, alpha: u32) {
    let x = track.x as f32 + track.w as f32 * t;
    let y = track.y as f32 + track.h as f32 / 2.0;
    p.c.dot(x, y, (9.0 + hov * 3.0) * p.k, p.pal.accent, fade(alpha, hov * 0.18));
    p.c.dot(x, y, (6.0 + hov * 1.5) * p.k, p.pal.accent, alpha);
}
