//! Browse a declaration in a window. A prototype: it changes values, and
//! writes the file only when it is told to.
#![warn(clippy::cognitive_complexity)]

mod app;
mod card;
mod document;
mod draft;
mod editor;
mod later;
mod menu;
#[cfg(test)]
mod tests;
mod title_bar;
mod view;

use app::Explorer;
use cpui::{Color, Options, Theme};
use draft::Drafts;

fn main() -> Result<(), cpui::Error> {
    // Panes are lighter than the window, so they need no borders.
    let light = Theme {
        background: Color::hex(0x00ea_ebee),
        muted: Color::hex(0x00f1_f2f4),
        ..Theme::light()
    };
    let dark = Theme {
        background: Color::hex(0x0012_1317),
        surface: Color::hex(0x001c_1d22),
        muted: Color::hex(0x0027_2930),
        ..Theme::dark()
    };
    let options = Options::new("Explorateur DSN").size(1280, 820).min_size(900, 560);
    let options = options.themes(light, dark).integrated_title_bar(true).keymap(menu::keymap());
    let files = std::env::args_os().skip(1).map(Into::into).collect();
    cpui::run(options, Explorer::new(files, Drafts::folder().and_then(Drafts::claim)))
}
