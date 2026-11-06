use ratatui::style::Color;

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
#[allow(dead_code)]
pub struct Theme {
    pub id: ThemeId,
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
                id,
                bg: Color::Rgb(26, 27, 38),
                surface: Color::Rgb(36, 40, 59),
                surface_hi: Color::Rgb(47, 53, 78),
                fg: Color::Rgb(192, 202, 245),
                muted: Color::Rgb(86, 95, 137),
                blue: Color::Rgb(122, 162, 247),
                cyan: Color::Rgb(125, 207, 255),
                yellow: Color::Rgb(224, 175, 104),
                red: Color::Rgb(247, 118, 142),
                purple: Color::Rgb(187, 154, 247),
                green: Color::Rgb(158, 206, 106),
                line: Color::Rgb(41, 46, 66),
            },
            ThemeId::CatppuccinMocha => Self {
                id,
                bg: Color::Rgb(30, 30, 46),
                surface: Color::Rgb(49, 50, 68),
                surface_hi: Color::Rgb(69, 71, 90),
                fg: Color::Rgb(205, 214, 244),
                muted: Color::Rgb(108, 112, 134),
                blue: Color::Rgb(137, 180, 250),
                cyan: Color::Rgb(137, 220, 235),
                yellow: Color::Rgb(249, 226, 175),
                red: Color::Rgb(243, 139, 168),
                purple: Color::Rgb(203, 166, 247),
                green: Color::Rgb(166, 227, 161),
                line: Color::Rgb(58, 60, 80),
            },
            ThemeId::Nord => Self {
                id,
                bg: Color::Rgb(46, 52, 64),
                surface: Color::Rgb(59, 66, 82),
                surface_hi: Color::Rgb(67, 76, 94),
                fg: Color::Rgb(236, 239, 244),
                muted: Color::Rgb(129, 138, 156),
                blue: Color::Rgb(129, 161, 193),
                cyan: Color::Rgb(136, 192, 208),
                yellow: Color::Rgb(235, 203, 139),
                red: Color::Rgb(191, 97, 106),
                purple: Color::Rgb(180, 142, 173),
                green: Color::Rgb(163, 190, 140),
                line: Color::Rgb(76, 86, 106),
            },
            ThemeId::GruvboxDark => Self {
                id,
                bg: Color::Rgb(40, 40, 40),
                surface: Color::Rgb(60, 56, 54),
                surface_hi: Color::Rgb(80, 73, 69),
                fg: Color::Rgb(235, 219, 178),
                muted: Color::Rgb(146, 131, 116),
                blue: Color::Rgb(131, 165, 152),
                cyan: Color::Rgb(142, 192, 124),
                yellow: Color::Rgb(250, 189, 47),
                red: Color::Rgb(251, 73, 52),
                purple: Color::Rgb(211, 134, 155),
                green: Color::Rgb(184, 187, 38),
                line: Color::Rgb(68, 62, 60),
            },
            // Engine: near-black background, white text, and the site's #FF5900
            // accent from engine.fortytwo.network. Rust tones #E04E00 and #BA3C05
            // come from the launch direction.
            ThemeId::Engine => Self {
                id,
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
            // Monad, même construction qu'Engine : fond presque noir, un seul
            // accent. Ici le violet du logo #836EF9 tient le rôle du #FF5900.
            // #6E54FF, #DDD7FE et #FF8EE4 viennent du kit Monad.
            ThemeId::Monad => Self {
                id,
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
