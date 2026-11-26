//! Colours. Two palettes taken from the Claude desktop app, a light one and a dark one, so that
//! vaglio in the app's Terminal panel reads as part of the app.
//!
//! The panel has no background of vaglio's own to match: text sits on the terminal's background,
//! and only selections, pills and diff lines paint one. The panel also enforces a minimum contrast
//! of 4.5 between a glyph and its background, and moves any colour below it: every text colour
//! here clears 4.5 on its background, so what is drawn is what is written. Box-drawing characters
//! are exempt, which is why the rules can stay faint.

use std::sync::atomic::{AtomicU8, Ordering};

use ratatui::style::Color;

use crate::claude_app;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Light,
    Dark,
}

pub struct Palette {
    /// Titles, file names, the text of a message.
    pub text: Color,
    /// Branch names, key hints, PR titles.
    pub text2: Color,
    /// Directories, counts, hints' labels: everything that should step back.
    pub muted: Color,
    /// Rules between parts of the pane.
    pub rule: Color,
    /// The popup's border.
    pub border: Color,
    /// Claude's clay, as text.
    pub accent: Color,
    /// Claude's clay behind white text, for buttons.
    pub button: Color,
    pub on_button: Color,
    /// The selected row, and neutral pills.
    pub selected: Color,
    pub green: Color,
    pub red: Color,
    pub yellow: Color,
    pub blue: Color,
    pub purple: Color,
    /// Pill backgrounds behind the colour of the same name.
    pub green_bg: Color,
    pub red_bg: Color,
    pub yellow_bg: Color,
    pub blue_bg: Color,
    pub purple_bg: Color,
    /// Diff lines, and the words that changed in them.
    pub plus_bg: Color,
    pub plus_emph: Color,
    pub minus_bg: Color,
    pub minus_emph: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// On the panel's white.
const LIGHT: Palette = Palette {
    text: rgb(0x141413),
    text2: rgb(0x3d3d3a),
    muted: rgb(0x6b6a63),
    rule: rgb(0xe8e6dc),
    border: rgb(0xd1cfc5),
    accent: rgb(0xad4f2d),
    button: rgb(0xad4f2d),
    on_button: rgb(0xffffff),
    selected: rgb(0xf0eee6),
    green: rgb(0x2c7a39),
    red: rgb(0xb3261e),
    yellow: rgb(0x8a5d00),
    blue: rgb(0x3a64c8),
    purple: rgb(0x7c4dbd),
    green_bg: rgb(0xe6f2e3),
    red_bg: rgb(0xfbe9e7),
    yellow_bg: rgb(0xf8eed9),
    blue_bg: rgb(0xe8eefa),
    purple_bg: rgb(0xf0eafa),
    plus_bg: rgb(0xe9f5e6),
    plus_emph: rgb(0xc8e8c1),
    minus_bg: rgb(0xfcecea),
    minus_emph: rgb(0xf6cdca),
};

/// On a dark panel, from #171717 to the app's #262624.
const DARK: Palette = Palette {
    text: rgb(0xfaf9f5),
    text2: rgb(0xc2c0b6),
    muted: rgb(0x9c9a92),
    rule: rgb(0x3a3936),
    border: rgb(0x4a4944),
    accent: rgb(0xe08a6d),
    button: rgb(0xb5532f),
    on_button: rgb(0xffffff),
    selected: rgb(0x30302e),
    green: rgb(0x4eba65),
    red: rgb(0xff6b80),
    yellow: rgb(0xe5b454),
    blue: rgb(0x8fb3ff),
    purple: rgb(0xb9a0f5),
    green_bg: rgb(0x1e3a24),
    red_bg: rgb(0x45222a),
    yellow_bg: rgb(0x3d3220),
    blue_bg: rgb(0x23304a),
    purple_bg: rgb(0x33294a),
    plus_bg: rgb(0x1e3a24),
    plus_emph: rgb(0x2c5a34),
    minus_bg: rgb(0x3f1f24),
    minus_emph: rgb(0x6a2c35),
};

static MODE: AtomicU8 = AtomicU8::new(0);

fn mode_from(v: u8) -> Mode {
    if v == 1 { Mode::Light } else { Mode::Dark }
}

pub fn mode() -> Mode {
    mode_from(MODE.load(Ordering::Relaxed))
}

/// The palette of the current mode.
pub fn p() -> &'static Palette {
    match mode() {
        Mode::Light => &LIGHT,
        Mode::Dark => &DARK,
    }
}

/// Sets the mode; true when it changed.
pub fn set(m: Mode) -> bool {
    let v = if m == Mode::Light { 1 } else { 0 };
    MODE.swap(v, Ordering::Relaxed) != v
}

/// `VAGLIO_THEME=light|dark` wins. In the app's Terminal the panel follows the app's theme
/// (Settings → Appearance), and "system" follows macOS. Anywhere else: dark, as vaglio always was.
pub fn detect() -> Mode {
    match std::env::var("VAGLIO_THEME").map(|v| v.to_lowercase()).as_deref() {
        Ok("light") => return Mode::Light,
        Ok("dark") => return Mode::Dark,
        _ => {}
    }
    if !claude_app::inside() {
        return Mode::Dark;
    }
    match claude_app::theme_setting().map(|v| v.to_lowercase()).as_deref() {
        Some("light") => Mode::Light,
        Some("dark") => Mode::Dark,
        _ => macos(),
    }
}

/// `defaults read -g AppleInterfaceStyle` says "Dark" in dark mode, and fails in light mode.
fn macos() -> Mode {
    match std::process::Command::new("defaults").args(["read", "-g", "AppleInterfaceStyle"]).output() {
        Ok(out) if String::from_utf8_lossy(&out.stdout).trim() == "Dark" => Mode::Dark,
        Ok(_) => Mode::Light,
        Err(_) => Mode::Dark,
    }
}

/// Follows a theme switch while vaglio runs (the app's setting, or macOS at sunset).
pub fn watch() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            set(detect());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color) -> f64 {
        let Color::Rgb(r, g, b) = c else { panic!("not rgb") };
        let lin = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// The app's Terminal moves any glyph under 4.5:1 against its background: a colour that
    /// fails here would not be the colour on screen.
    #[test]
    fn text_clears_the_panel_minimum_contrast() {
        for (pal, bgs) in [(&LIGHT, vec![rgb(0xffffff)]), (&DARK, vec![rgb(0x171717), rgb(0x262624)])] {
            for bg in bgs {
                for fg in [pal.text, pal.text2, pal.muted, pal.accent, pal.green, pal.red, pal.yellow, pal.blue, pal.purple] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {:.2}", contrast(fg, bg));
                }
            }
            assert!(contrast(pal.on_button, pal.button) >= 4.5);
            for (fg, bg) in [
                (pal.text2, pal.selected),
                (pal.muted, pal.selected),
                (pal.accent, pal.selected),
                (pal.green, pal.green_bg),
                (pal.red, pal.red_bg),
                (pal.yellow, pal.yellow_bg),
                (pal.blue, pal.blue_bg),
                (pal.purple, pal.purple_bg),
            ] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}: {:.2}", contrast(fg, bg));
            }
        }
    }
}
