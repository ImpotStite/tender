use ratatui::style::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
}

pub fn detect_color_mode() -> ColorMode {
    detect_color_mode_from(|key| std::env::var(key).ok(), cfg!(windows))
}

fn detect_color_mode_from<F>(env: F, is_windows: bool) -> ColorMode
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(val) = env("TENDER_COLOR_MODE") {
        match val.trim().to_ascii_lowercase().as_str() {
            "truecolor" | "24bit" | "rgb" => return ColorMode::TrueColor,
            "256" | "ansi256" | "indexed" => return ColorMode::Ansi256,
            _ => {}
        }
    }
    if let Some(colorterm) = env("COLORTERM") {
        let lower = colorterm.trim().to_ascii_lowercase();
        if lower.contains("truecolor") || lower.contains("24bit") {
            return ColorMode::TrueColor;
        }
    }
    if let Some(term_program) = env("TERM_PROGRAM") {
        match term_program.trim().to_ascii_lowercase().as_str() {
            "apple_terminal" => return ColorMode::Ansi256,
            "iterm.app" | "wezterm" | "ghostty" | "warpterminal" | "vscode" | "hyper" | "rio"
            | "zed" | "tabby" | "alacritty" | "kitty" | "mintty" => return ColorMode::TrueColor,
            _ => {}
        }
    }
    for key in [
        "WT_SESSION",
        "KITTY_WINDOW_ID",
        "WEZTERM_PANE",
        "GHOSTTY_RESOURCES_DIR",
        "ITERM_SESSION_ID",
        "KONSOLE_VERSION",
    ] {
        if env(key).is_some_and(|v| !v.trim().is_empty()) {
            return ColorMode::TrueColor;
        }
    }
    if let Some(vte) = env("VTE_VERSION") {
        if vte.trim().parse::<u32>().is_ok_and(|ver| ver >= 3600) {
            return ColorMode::TrueColor;
        }
    }
    if let Some(term) = env("TERM") {
        let lower = term.trim().to_ascii_lowercase();
        if lower.ends_with("-direct")
            || lower.contains("truecolor")
            || lower.contains("24bit")
            || lower.contains("kitty")
            || lower.contains("ghostty")
            || lower.contains("wezterm")
            || lower.contains("alacritty")
            || lower.starts_with("foot")
            || lower.starts_with("contour")
            || lower == "rio"
            || lower.starts_with("rio-")
        {
            return ColorMode::TrueColor;
        }
    }
    if is_windows {
        ColorMode::TrueColor
    } else {
        ColorMode::Ansi256
    }
}

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn nearest_cube_step(c: u8) -> (u8, u32) {
    let mut best_step = 0u8;
    let mut best_dist = u32::MAX;
    for (idx, &level) in CUBE_LEVELS.iter().enumerate() {
        let diff = u32::from(c.abs_diff(level));
        let dist = diff * diff;
        if dist < best_dist {
            best_dist = dist;
            best_step = idx as u8;
        }
    }
    (best_step, best_dist)
}

pub fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    let (ri, rd) = nearest_cube_step(r);
    let (gi, gd) = nearest_cube_step(g);
    let (bi, bd) = nearest_cube_step(b);
    let cube_dist = rd + gd + bd;
    let cube_idx = 16 + 36 * ri + 6 * gi + bi;

    let mut gray_idx = 232u8;
    let mut gray_dist = u32::MAX;
    for step in 0..24u8 {
        let level = 8 + 10 * step;
        let dr = u32::from(r.abs_diff(level));
        let dg = u32::from(g.abs_diff(level));
        let db = u32::from(b.abs_diff(level));
        let dist = dr * dr + dg * dg + db * db;
        if dist < gray_dist {
            gray_dist = dist;
            gray_idx = 232 + step;
        }
    }

    if gray_dist < cube_dist {
        gray_idx
    } else {
        cube_idx
    }
}

pub fn quantize_color(color: Color, mode: ColorMode) -> Color {
    match (color, mode) {
        (Color::Rgb(r, g, b), ColorMode::Ansi256) => Color::Indexed(rgb_to_ansi256(r, g, b)),
        _ => color,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeId {
    TokyoNight,
    CatppuccinMocha,
    Nord,
    GruvboxDark,
    Engine,
    Monad,
}

impl ThemeId {
    pub const DEFAULT: ThemeId = ThemeId::Engine;

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().trim() {
            "tokyo" | "tokyonight" | "tokyo-night" => Some(ThemeId::TokyoNight),
            "catppuccin" | "catppuccinmocha" | "catppuccin-mocha" | "mocha" => {
                Some(ThemeId::CatppuccinMocha)
            }
            "nord" => Some(ThemeId::Nord),
            "gruvbox" | "gruvboxdark" | "gruvbox-dark" => Some(ThemeId::GruvboxDark),
            "engine" | "fortytwo" | "fortytwo-engine" => Some(ThemeId::Engine),
            "monad" => Some(ThemeId::Monad),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ThemeId::TokyoNight => "tokyo-night",
            ThemeId::CatppuccinMocha => "catppuccin-mocha",
            ThemeId::Nord => "nord",
            ThemeId::GruvboxDark => "gruvbox-dark",
            ThemeId::Engine => "engine",
            ThemeId::Monad => "monad",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            ThemeId::TokyoNight => "Tokyo Night",
            ThemeId::CatppuccinMocha => "Catppuccin Mocha",
            ThemeId::Nord => "Nord",
            ThemeId::GruvboxDark => "Gruvbox Dark",
            ThemeId::Engine => "Engine",
            ThemeId::Monad => "Monad",
        }
    }

    pub fn all() -> &'static [ThemeId] {
        &[
            ThemeId::Engine,
            ThemeId::Monad,
            ThemeId::TokyoNight,
            ThemeId::CatppuccinMocha,
            ThemeId::Nord,
            ThemeId::GruvboxDark,
        ]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub bg: Color,
    pub surface: Color,
    pub surface_hi: Color,
    pub fg: Color,
    pub muted: Color,
    pub blue: Color,
    pub cyan: Color,
    pub yellow: Color,
    pub red: Color,
    pub purple: Color,
    pub green: Color,
    pub line: Color,
}

impl Theme {
    pub fn get(id: ThemeId) -> Self {
        match id {
            ThemeId::TokyoNight => Self {
                bg: Color::Rgb(26, 27, 38),
                surface: Color::Rgb(36, 40, 59),
                surface_hi: Color::Rgb(47, 53, 78),
                fg: Color::Rgb(192, 202, 245),
                muted: Color::Rgb(154, 165, 206),
                blue: Color::Rgb(122, 162, 247),
                cyan: Color::Rgb(125, 207, 255),
                yellow: Color::Rgb(224, 175, 104),
                red: Color::Rgb(247, 118, 142),
                purple: Color::Rgb(187, 154, 247),
                green: Color::Rgb(158, 206, 106),
                line: Color::Rgb(54, 60, 86),
            },
            ThemeId::CatppuccinMocha => Self {
                bg: Color::Rgb(30, 30, 46),
                surface: Color::Rgb(49, 50, 68),
                surface_hi: Color::Rgb(69, 71, 90),
                fg: Color::Rgb(205, 214, 244),
                muted: Color::Rgb(166, 173, 200),
                blue: Color::Rgb(137, 180, 250),
                cyan: Color::Rgb(137, 220, 235),
                yellow: Color::Rgb(249, 226, 175),
                red: Color::Rgb(243, 139, 168),
                purple: Color::Rgb(203, 166, 247),
                green: Color::Rgb(166, 227, 161),
                line: Color::Rgb(69, 71, 92),
            },
            ThemeId::Nord => Self {
                bg: Color::Rgb(46, 52, 64),
                surface: Color::Rgb(59, 66, 82),
                surface_hi: Color::Rgb(67, 76, 94),
                fg: Color::Rgb(236, 239, 244),
                muted: Color::Rgb(186, 195, 210),
                blue: Color::Rgb(129, 161, 193),
                cyan: Color::Rgb(136, 192, 208),
                yellow: Color::Rgb(235, 203, 139),
                red: Color::Rgb(191, 97, 106),
                purple: Color::Rgb(180, 142, 173),
                green: Color::Rgb(163, 190, 140),
                line: Color::Rgb(76, 86, 106),
            },
            ThemeId::GruvboxDark => Self {
                bg: Color::Rgb(40, 40, 40),
                surface: Color::Rgb(60, 56, 54),
                surface_hi: Color::Rgb(80, 73, 69),
                fg: Color::Rgb(235, 219, 178),
                muted: Color::Rgb(189, 174, 147),
                blue: Color::Rgb(131, 165, 152),
                cyan: Color::Rgb(142, 192, 124),
                yellow: Color::Rgb(250, 189, 47),
                red: Color::Rgb(251, 73, 52),
                purple: Color::Rgb(211, 134, 155),
                green: Color::Rgb(184, 187, 38),
                line: Color::Rgb(78, 72, 68),
            },
            // Engine: near-black background, white text, and the site's #FF5900
            // accent from engine.fortytwo.network. Rust tones #E04E00 and #BA3C05
            // come from the launch direction.
            ThemeId::Engine => Self {
                bg: Color::Rgb(12, 10, 9),
                surface: Color::Rgb(28, 20, 16),
                surface_hi: Color::Rgb(46, 30, 22),
                fg: Color::Rgb(255, 254, 254),
                muted: Color::Rgb(168, 156, 148),
                blue: Color::Rgb(255, 176, 136),
                cyan: Color::Rgb(255, 89, 0),
                yellow: Color::Rgb(255, 197, 106),
                red: Color::Rgb(255, 77, 58),
                purple: Color::Rgb(255, 138, 61),
                green: Color::Rgb(232, 160, 122),
                line: Color::Rgb(58, 42, 34),
            },
            // Monad: same construction as Engine, with the logo's #836EF9 violet
            // as the single accent. #DDD7FE and #FF8EE4 come from the Monad kit.
            ThemeId::Monad => Self {
                bg: Color::Rgb(14, 12, 20),
                surface: Color::Rgb(30, 26, 42),
                surface_hi: Color::Rgb(46, 40, 64),
                fg: Color::Rgb(251, 250, 249),
                muted: Color::Rgb(176, 168, 196),
                blue: Color::Rgb(184, 168, 255),
                cyan: Color::Rgb(131, 110, 249),
                yellow: Color::Rgb(221, 215, 254),
                red: Color::Rgb(255, 142, 228),
                purple: Color::Rgb(157, 140, 255),
                green: Color::Rgb(196, 182, 245),
                line: Color::Rgb(60, 52, 84),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_map<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    fn index_to_rgb(index: u8) -> (u8, u8, u8) {
        if index < 232 {
            let offset = index - 16;
            let ri = (offset / 36) as usize;
            let gi = ((offset % 36) / 6) as usize;
            let bi = (offset % 6) as usize;
            (CUBE_LEVELS[ri], CUBE_LEVELS[gi], CUBE_LEVELS[bi])
        } else {
            let gray = 8 + 10 * (index - 232);
            (gray, gray, gray)
        }
    }

    fn sq_dist(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
        let dr = u32::from(a.0.abs_diff(b.0));
        let dg = u32::from(a.1.abs_diff(b.1));
        let db = u32::from(a.2.abs_diff(b.2));
        dr * dr + dg * dg + db * db
    }

    #[test]
    fn detects_color_mode_across_terminal_environments() {
        assert_eq!(
            detect_color_mode_from(env_map(&[("TERM_PROGRAM", "Apple_Terminal")]), false),
            ColorMode::Ansi256
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[("COLORTERM", "truecolor")]), false),
            ColorMode::TrueColor
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[("COLORTERM", "24bit")]), false),
            ColorMode::TrueColor
        );
        for term_prog in ["iTerm.app", "WezTerm", "ghostty", "vscode"] {
            assert_eq!(
                detect_color_mode_from(env_map(&[("TERM_PROGRAM", term_prog)]), false),
                ColorMode::TrueColor,
                "TERM_PROGRAM={term_prog} should detect TrueColor"
            );
        }
        assert_eq!(
            detect_color_mode_from(env_map(&[("WT_SESSION", "guid")]), false),
            ColorMode::TrueColor
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[("KITTY_WINDOW_ID", "1")]), false),
            ColorMode::TrueColor
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[("VTE_VERSION", "7400")]), false),
            ColorMode::TrueColor
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[("VTE_VERSION", "3400")]), false),
            ColorMode::Ansi256
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[("WT_SESSION", "")]), false),
            ColorMode::Ansi256
        );
        for term in ["xterm-direct", "xterm-kitty", "foot"] {
            assert_eq!(
                detect_color_mode_from(env_map(&[("TERM", term)]), false),
                ColorMode::TrueColor,
                "TERM={term} should detect TrueColor"
            );
        }
        for term in ["xterm-256color", "screen-256color"] {
            assert_eq!(
                detect_color_mode_from(env_map(&[("TERM", term)]), false),
                ColorMode::Ansi256,
                "TERM={term} without COLORTERM should fall back to Ansi256 on Unix"
            );
        }
        assert_eq!(
            detect_color_mode_from(env_map(&[]), false),
            ColorMode::Ansi256
        );
        assert_eq!(
            detect_color_mode_from(env_map(&[]), true),
            ColorMode::TrueColor
        );
        assert_eq!(
            detect_color_mode_from(
                env_map(&[("COLORTERM", "truecolor"), ("TENDER_COLOR_MODE", "256")]),
                true
            ),
            ColorMode::Ansi256
        );
        assert_eq!(
            detect_color_mode_from(
                env_map(&[
                    ("TERM_PROGRAM", "Apple_Terminal"),
                    ("TENDER_COLOR_MODE", "truecolor")
                ]),
                false
            ),
            ColorMode::TrueColor
        );
    }

    #[test]
    fn rgb_to_ansi256_matches_known_colors_and_minimum_distance() {
        assert_eq!(rgb_to_ansi256(0, 0, 0), 16);
        assert_eq!(rgb_to_ansi256(255, 255, 255), 231);
        assert_eq!(rgb_to_ansi256(255, 89, 0), 202);
        assert_eq!(rgb_to_ansi256(8, 8, 8), 232);
        assert_eq!(rgb_to_ansi256(18, 18, 18), 233);
        assert_eq!(rgb_to_ansi256(238, 238, 238), 255);

        assert_eq!(
            quantize_color(Color::Rgb(255, 89, 0), ColorMode::Ansi256),
            Color::Indexed(202)
        );
        assert_eq!(
            quantize_color(Color::Rgb(255, 89, 0), ColorMode::TrueColor),
            Color::Rgb(255, 89, 0)
        );
        assert_eq!(
            quantize_color(Color::Reset, ColorMode::Ansi256),
            Color::Reset
        );

        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(17) {
                    let chosen = rgb_to_ansi256(r, g, b);
                    assert!(chosen >= 16, "must never emit system palette 0..=15");
                    let chosen_dist = sq_dist((r, g, b), index_to_rgb(chosen));
                    let best_dist = (16u8..=255)
                        .map(|idx| sq_dist((r, g, b), index_to_rgb(idx)))
                        .min()
                        .unwrap();
                    assert_eq!(
                        chosen_dist, best_dist,
                        "suboptimal mapping for ({r}, {g}, {b}): got {chosen}"
                    );
                }
            }
        }
    }

    #[test]
    fn quantized_themes_keep_distinct_surfaces_and_indexed_range() {
        for &id in ThemeId::all() {
            let theme = Theme::get(id);
            let fields = [
                theme.bg,
                theme.surface,
                theme.surface_hi,
                theme.fg,
                theme.muted,
                theme.blue,
                theme.cyan,
                theme.yellow,
                theme.red,
                theme.purple,
                theme.green,
                theme.line,
            ];
            for color in fields {
                match quantize_color(color, ColorMode::Ansi256) {
                    Color::Indexed(idx) => assert!(idx >= 16),
                    other => panic!("expected Color::Indexed for {id:?}, got {other:?}"),
                }
            }
            let bg = quantize_color(theme.bg, ColorMode::Ansi256);
            let surface = quantize_color(theme.surface, ColorMode::Ansi256);
            let surface_hi = quantize_color(theme.surface_hi, ColorMode::Ansi256);
            let fg = quantize_color(theme.fg, ColorMode::Ansi256);
            assert_ne!(bg, fg, "{id:?}: bg and fg collapsed");
            assert_ne!(bg, surface, "{id:?}: bg and surface collapsed");
            assert_ne!(
                surface, surface_hi,
                "{id:?}: surface and surface_hi collapsed"
            );
        }
    }
}
