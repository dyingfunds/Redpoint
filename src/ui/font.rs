//! The window's fonts, found with fontconfig and drawn with swash. Adapted from Quill's menu font.

use super::canvas::Canvas;
use std::collections::HashMap;
use std::process::Command;
use swash::scale::{Render, ScaleContext, Source};
use swash::{zeno::Format, FontRef};

pub struct Glyph {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    /// One coverage byte per pixel.
    pub data: Vec<u8>,
}

type Font = FontRef<'static>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Regular,
    Bold,
    /// For numbers, so they do not jiggle as they change.
    Mono,
}

fn load(path: &str, index: usize) -> Option<Font> {
    let data = std::fs::read(path).ok()?;
    FontRef::from_index(&data, index)?;
    // Fonts live as long as the app does.
    FontRef::from_index(Box::leak(data.into_boxed_slice()), index)
}

fn fc_match(pattern: &str) -> Option<Font> {
    let out = Command::new("fc-match").args(["-f", "%{file}\n%{index}", pattern]).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (path, index) = text.split_once('\n')?;
    load(path, index.trim().parse::<usize>().unwrap_or(0) & 0xffff)
}

pub struct UiFont {
    faces: [Option<Font>; 3],
    ctx: ScaleContext,
    cache: HashMap<(char, u16, Face), (f32, Option<Glyph>)>,
}

impl UiFont {
    pub fn new() -> UiFont {
        let regular = fc_match("sans-serif:scalable=true");
        let bold = fc_match("sans-serif:bold:scalable=true").or(regular);
        let mono = fc_match("monospace:scalable=true").or(regular);
        UiFont { faces: [regular, bold, mono], ctx: ScaleContext::new(), cache: HashMap::new() }
    }

    fn get(&mut self, c: char, px: f32, face: Face) -> &(f32, Option<Glyph>) {
        let key = (c, (px * 8.0) as u16, face);
        if self.cache.len() > 4096 {
            self.cache.clear();
        }
        let (faces, ctx) = (&self.faces, &mut self.ctx);
        self.cache.entry(key).or_insert_with(|| {
            let Some(font) = faces[face as usize] else { return (px * 0.5, None) };
            let id = font.charmap().map(c);
            let advance = font.glyph_metrics(&[]).scale(px).advance_width(id);
            let mut scaler = ctx.builder(font).size(px).hint(true).build();
            let image = Render::new(&[Source::Outline]).format(Format::Alpha).render(&mut scaler, id);
            let glyph = image.filter(|i| i.placement.width > 0).map(|i| Glyph {
                left: i.placement.left,
                top: i.placement.top,
                width: i.placement.width as usize,
                height: i.placement.height as usize,
                data: i.data,
            });
            (advance, glyph)
        })
    }

    pub fn width(&mut self, text: &str, px: f32, face: Face) -> i32 {
        text.chars().map(|c| self.get(c, px, face).0).sum::<f32>().ceil() as i32
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        text: &str,
        x: i32,
        baseline: i32,
        px: f32,
        face: Face,
        color: u32,
        a: u32,
    ) -> i32 {
        let mut at = x as f32;
        for ch in text.chars() {
            let (advance, glyph) = self.get(ch, px, face);
            if let (Some(g), true) = (glyph, a > 0) {
                c.glyph(g, at.round() as i32, baseline, color, a);
            }
            at += advance;
        }
        at.ceil() as i32
    }

    /// Shortens text with an ellipsis until it fits.
    pub fn fit(&mut self, text: &str, px: f32, face: Face, max: i32) -> String {
        if self.width(text, px, face) <= max {
            return text.to_string();
        }
        let mut chars: Vec<char> = text.chars().collect();
        while chars.pop().is_some() {
            let short: String = chars.iter().collect::<String>() + "…";
            if self.width(&short, px, face) <= max {
                return short;
            }
        }
        String::new()
    }

    /// Breaks text into lines no wider than `max`.
    pub fn wrap(&mut self, text: &str, px: f32, max: i32) -> Vec<String> {
        let mut lines: Vec<String> = vec![];
        for word in text.split_whitespace() {
            let joined = lines.last().map(|l| format!("{l} {word}"));
            match joined.filter(|l| self.width(l, px, Face::Regular) <= max) {
                Some(l) => *lines.last_mut().unwrap() = l,
                None => lines.push(word.to_string()),
            }
        }
        lines
    }
}
