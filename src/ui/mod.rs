//! The window. Only the `redpoint` program uses this; the root helper never will.

mod anim;
mod app;
mod apply;
mod canvas;
mod font;
mod logo;
mod png;
mod prefs;
mod rows;
mod update;
mod view;

pub use app::{run, snapshot, Shot};

/// Writes the logo as a PNG, for assets/icon.png.
pub fn write_icon(path: &str, size: usize) -> std::io::Result<()> {
    let (px, alpha) = logo::draw(size);
    png::write(path, &px, Some(&alpha), size, size)
}
