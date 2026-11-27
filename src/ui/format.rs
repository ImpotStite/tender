use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::Frame;

use crate::theme::Theme;

/// Maximum readable content column width on wide/ultrawide terminals.
pub(super) const MAX_CONTENT_COLS: usize = 96;

/// Formats an unsigned integer with comma thousands separators (`48,200`, `262,144`).
pub(crate) fn format_int(n: u32) -> String {
    let raw = n.to_string();
    let len = raw.len();
    if len <= 3 {
        return raw;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (idx, ch) in raw.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Returns a grammatically pluralized count (`"1 match"` vs `"4 matches"`).
pub(crate) fn plural(n: usize, singular: &str, plural: &str) -> String {
    if n == 1 {
        format!("{n} {singular}")
    } else {
        format!("{n} {plural}")
    }
}

/// Single consistent token readout used across transcript metadata and footers.
pub(crate) fn format_token_usage(tokens_in: u32, cached: u32, tokens_out: u32) -> String {
    if cached > 0 {
        format!(
            "{} · {} cached → {}",
            format_int(tokens_in),
            format_int(cached),
            format_int(tokens_out)
        )
    } else {
        format!("{} → {}", format_int(tokens_in), format_int(tokens_out))
    }
}

/// Returns a symmetrically inset content column, capped for comfortable reading on wide screens.
pub(super) fn content_column(area: Rect) -> Rect {
    let max_w = MAX_CONTENT_COLS as u16;
    if area.width > max_w + 4 {
        let margin = (area.width - max_w) / 2;
        return Rect::new(area.x + margin, area.y, max_w, area.height);
    }
    if area.width >= 60 {
        return Rect::new(area.x + 2, area.y, area.width - 4, area.height);
    }
    if area.width >= 44 {
        return Rect::new(area.x + 1, area.y, area.width - 2, area.height);
    }
    area
}

/// Builds a thin horizontal progress meter (`━`/`─`) with threshold-based semantic color.
pub(super) fn meter_parts(pct: u32, width: usize, theme: Theme) -> (String, String, Color) {
    let clamped = pct.min(100) as usize;
    let filled = ((clamped * width) / 100).min(width);
    let color = if pct >= 90 {
        theme.red
    } else if pct >= 70 {
        theme.yellow
    } else {
        theme.green
    };
    ("━".repeat(filled), "─".repeat(width - filled), color)
}

/// Blends an RGB color toward `toward` by `keep` (0.0 = `toward`, 1.0 = original).
fn blend_rgb(color: Color, toward: Color, keep: f32) -> Color {
    match (color, toward) {
        (Color::Rgb(r, g, b), Color::Rgb(tr, tg, tb)) => {
            let mix = |a: u8, b: u8| -> u8 {
                (f32::from(a) * keep + f32::from(b) * (1.0 - keep))
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            Color::Rgb(mix(r, tr), mix(g, tg), mix(b, tb))
        }
        _ => color,
    }
}

/// Dims every rendered cell in `area` toward `toward` so floating modals command focus.
pub(super) fn dim_backdrop(frame: &mut Frame, area: Rect, toward: Color) {
    let buffer = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buffer[(x, y)];
            cell.fg = blend_rgb(cell.fg, toward, 0.38);
            cell.bg = blend_rgb(cell.bg, toward, 0.45);
        }
    }
}

/// True when the user requests reduced motion via `TENDER_REDUCED_MOTION` or `REDUCED_MOTION`.
pub(super) fn reduced_motion() -> bool {
    for key in ["TENDER_REDUCED_MOTION", "REDUCED_MOTION"] {
        if let Ok(val) = std::env::var(key) {
            let v = val.trim().to_ascii_lowercase();
            if !v.is_empty() && !matches!(v.as_str(), "0" | "false" | "no" | "off") {
                return true;
            }
        }
    }
    false
}

/// Computes the WCAG 2.1 contrast ratio between two RGB colors (1.0 to 21.0).
#[cfg(test)]
pub(crate) fn contrast_ratio(a: Color, b: Color) -> f64 {
    fn channel(v: u8) -> f64 {
        let s = f64::from(v) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    fn lum(c: Color) -> f64 {
        match c {
            Color::Rgb(r, g, b) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b),
            _ => 0.0,
        }
    }
    let l1 = lum(a);
    let l2 = lum(b);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}
