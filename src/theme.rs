use ratatui::style::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    pub ok: Color,
    pub err: Color,
    pub primary: Color,
    pub warn: Color,
    pub accent: Color,
    pub muted: Color,
    pub highlight_bg: Color,
    pub bg: Color,
    pub fg: Color,
}

/// Fixed TempleOS VGA cyan palette: classic VGA cyan (#00AAAA), bright yellow (#FFFF55),
/// light cyan (#55FFFF), pure white (#FFFFFF), and royal blue selection (#0000AA).
pub const TEMPLE_OS: Theme = Theme {
    name: "TempleOS",
    ok: Color::Rgb(85, 255, 85),
    err: Color::Rgb(255, 85, 85),
    primary: Color::Rgb(255, 255, 85),
    warn: Color::Rgb(255, 255, 85),
    accent: Color::Rgb(85, 255, 255),
    muted: Color::Rgb(205, 255, 255),
    highlight_bg: Color::Rgb(0, 0, 170),
    bg: Color::Rgb(0, 170, 170),
    fg: Color::Rgb(255, 255, 255),
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templeos_uses_vga_logo_palette() {
        assert_eq!(TEMPLE_OS.name, "TempleOS");
        assert_eq!(TEMPLE_OS.bg, Color::Rgb(0, 170, 170));
        assert_eq!(TEMPLE_OS.highlight_bg, Color::Rgb(0, 0, 170));
        assert_eq!(TEMPLE_OS.primary, Color::Rgb(255, 255, 85));
        assert_eq!(TEMPLE_OS.accent, Color::Rgb(85, 255, 255));
        assert_eq!(TEMPLE_OS.fg, Color::Rgb(255, 255, 255));
    }
}
