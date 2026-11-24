use ratatui::style::Style;
use ratatui::text::Span;
use unicode_width::UnicodeWidthChar;

use crate::text;

pub(super) struct WrappedLine {
    pub spans: Vec<Span<'static>>,
    pub links: Vec<(u16, u16, String)>,
}

#[derive(Clone, Copy)]
struct StyledChar {
    ch: char,
    style: Style,
    orig_col: usize,
    orig_w: usize,
    cw: usize,
    breakable: bool,
}

fn flush_line(items: &[StyledChar], links: &[(usize, usize, String)]) -> WrappedLine {
    let mut spans = Vec::new();
    let mut buf = String::new();
    let mut current_style: Option<Style> = None;

    for item in items {
        if current_style == Some(item.style) {
            buf.push(item.ch);
        } else {
            if let Some(style) = current_style {
                if !buf.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut buf), style));
                }
            }
            current_style = Some(item.style);
            buf.push(item.ch);
        }
    }
    if let Some(style) = current_style {
        if !buf.is_empty() {
            spans.push(Span::styled(buf, style));
        }
    }

    let mut out_links = Vec::new();
    if !links.is_empty() && !items.is_empty() {
        let mut rendered_cols: Vec<(usize, usize, usize)> = Vec::with_capacity(items.len());
        let mut col = 0usize;
        for item in items {
            let w = item.orig_w;
            rendered_cols.push((item.orig_col, col, w));
            col += w;
        }
        for (link_start, link_end, url) in links {
            let mut first = None;
            let mut last = None;
            for &(orig_col, r_col, w) in &rendered_cols {
                if w > 0 && orig_col >= *link_start && orig_col <= *link_end {
                    if first.is_none() {
                        first = Some(r_col);
                    }
                    last = Some(r_col + w.saturating_sub(1));
                }
            }
            if let (Some(start), Some(end)) = (first, last) {
                out_links.push((start as u16, end as u16, url.clone()));
            }
        }
    }

    WrappedLine {
        spans,
        links: out_links,
    }
}

/// Wraps already-styled inline spans to `width` display columns while preserving
/// every span's style and remapping clickable link ranges onto wrapped lines.
pub(super) fn wrap_styled_spans(
    spans: Vec<Span<'static>>,
    links: &[(usize, usize, String)],
    width: usize,
) -> Vec<WrappedLine> {
    let width = width.max(1);
    let mut flat = Vec::new();
    let mut orig_col = 0usize;

    for span in spans {
        let style = span.style;
        let has_bg = style.bg.is_some();
        let chars: Vec<char> = span.content.chars().collect();
        let count = chars.len();
        for (idx, ch) in chars.into_iter().enumerate() {
            let orig_w = UnicodeWidthChar::width(ch).unwrap_or(0);
            let cw = text::char_width(ch);
            // Keep leading/trailing padding spaces of background pills (inline code)
            // attached to their pill; interior spaces remain breakable so long spans wrap.
            let breakable = ch == ' ' && (!has_bg || (idx > 0 && idx + 1 < count));
            flat.push(StyledChar {
                ch,
                style,
                orig_col,
                orig_w,
                cw,
                breakable,
            });
            orig_col += orig_w;
        }
    }

    if flat.is_empty() {
        return vec![WrappedLine {
            spans: Vec::new(),
            links: Vec::new(),
        }];
    }

    let mut out = Vec::new();
    let mut line: Vec<StyledChar> = Vec::new();
    let mut col = 0usize;
    let mut last_space: Option<usize> = None;

    for sc in flat {
        if col + sc.cw > width && !line.is_empty() {
            if sc.breakable {
                out.push(flush_line(&line, links));
                line.clear();
                col = 0;
                last_space = None;
                continue;
            }
            if let Some(space_idx) =
                last_space.filter(|&idx| line[..idx].iter().any(|c| !c.breakable))
            {
                let rest = line.split_off(space_idx + 1);
                line.truncate(space_idx);
                out.push(flush_line(&line, links));
                line = rest;
                col = line.iter().map(|c| c.cw).sum();
                last_space = line.iter().rposition(|c| c.breakable);
                if col + sc.cw > width && col > 0 {
                    out.push(flush_line(&line, links));
                    line.clear();
                    col = 0;
                    last_space = None;
                }
            } else {
                out.push(flush_line(&line, links));
                line.clear();
                col = 0;
                last_space = None;
            }
        }
        if sc.breakable {
            last_space = Some(line.len());
        }
        col += sc.cw;
        line.push(sc);
    }

    if !line.is_empty() || out.is_empty() {
        out.push(flush_line(&line, links));
    }
    out
}
